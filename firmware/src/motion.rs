// SPDX-License-Identifier: GPL-3.0-or-later

//! The second core: everything that cannot wait.
//!
//! It does one thing after another, for ever, with no scheduler and no
//! interrupts of its own: fill the pulse buffer, read a line or two of the job,
//! see to the heaters. Each takes well under the time the buffer lasts. The
//! buffer is played by DMA through the display controller's parallel bus, whose
//! eight lines are the step and direction pins, one byte a microsecond.

use esp_hal::Blocking;
use esp_hal::analog::adc::{Adc, AdcConfig, AdcPin, Attenuation, FULL_SCALE};
use esp_hal::dma_tx_stream_buffer;
use esp_hal::gpio::{AnyPin, Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::lcd_cam::LcdCam;
use esp_hal::lcd_cam::lcd::i8080::{Command as BusCommand, Config, I8080};
use esp_hal::peripherals::{ADC2, CPU_CTRL, DMA_AXI_CH0, GPIO50, GPIO51, LCD_CAM, TIMG1};
use esp_hal::system::Stack;
use esp_hal::time::{Duration, Instant, Rate};
use esp_hal::timer::timg::{MwdtStage, TimerGroup, Wdt};
use esp_rtos::CurrentThreadHandle;
use hs_cnc::{Controller, HEAT_STEP, Inputs, Outputs};
use hs_motion::SLOT_HZ;
use static_cell::StaticCell;

use crate::board::{THERMISTORS, profile};
use crate::link::{Link, PIECE};

/// Pulse words rendered at a time: a millisecond.
const CHUNK: usize = 1000;
/// Milliseconds of pulses ahead: as long as anything on this core may take.
const AHEAD: usize = 12;
/// A buffer that has not made room for this long is not being played.
const STUCK: Duration = Duration::from_millis(2 * AHEAD as u64);
/// The heaters and the fan are switched on for a share of this long.
const PWM: Duration = Duration::from_millis(100);
/// The highest there is.
const PRIORITY: usize = 31;
/// The chip restarts if this core stops for this long. Restarting turns every
/// pin off.
const WATCHDOG: Duration = Duration::from_millis(500);

/// The chip restarts too if the core with the network has not looked in for this
/// long: nobody could stop the machine from the app any more.
const ALONE: Duration = Duration::from_secs(10);

/// What the motion uses of the chip.
pub struct MotionParts {
    pub bus: LCD_CAM<'static>,
    pub dma: DMA_AXI_CH0<'static>,
    pub pulses: [AnyPin<'static>; 8],
    pub enable: AnyPin<'static>,
    pub switches: [AnyPin<'static>; 4],
    pub heaters: [AnyPin<'static>; 2],
    pub fan: AnyPin<'static>,
    pub adc: ADC2<'static>,
    pub nozzle_sensor: GPIO50<'static>,
    pub bed_sensor: GPIO51<'static>,
    pub watchdog: TIMG1<'static>,
}

/// Starts the motion on the second core. The scheduler has to be running.
pub fn start(parts: MotionParts, core: CPU_CTRL<'static>, link: &'static Link) {
    // The controller is 40 kB, and putting it together takes twice that again.
    static STACK: StaticCell<Stack<{ 128 * 1024 }>> = StaticCell::new();
    esp_rtos::start_second_core(core, STACK.init(Stack::new()), move || run(parts, link));
}

/// Reads the two thermistors.
struct Sensors {
    adc: Adc<'static, ADC2<'static>, Blocking>,
    nozzle: AdcPin<GPIO50<'static>, ADC2<'static>>,
    bed: AdcPin<GPIO51<'static>, ADC2<'static>>,
}

impl Sensors {
    fn read(&mut self) -> [Option<f32>; 2] {
        // A reading that fails is as good as no sensor.
        let raw = [
            self.adc.read_blocking(&mut self.nozzle).ok(),
            self.adc.read_blocking(&mut self.bed).ok(),
        ];
        [0, 1].map(|i| THERMISTORS[i].read(f32::from(raw[i]?) / f32::from(FULL_SCALE)))
    }
}

/// Everything that is switched on for a share of the time.
struct Powers {
    heaters: [Output<'static>; 2],
    fan: Output<'static>,
    wanted: Outputs,
    since: Instant,
}

impl Powers {
    /// To be called every millisecond or so.
    fn tend(&mut self) {
        let gone = self.since.elapsed();
        if gone >= PWM {
            self.since = Instant::now();
        }
        let share = gone.as_micros() as f32 / PWM.as_micros() as f32;
        let on = |wanted: f32| Level::from(cfg!(feature = "heaters") && share < wanted);
        self.heaters[0].set_level(on(self.wanted.heat[0]));
        self.heaters[1].set_level(on(self.wanted.heat[1]));
        self.fan.set_level(Level::from(share < self.wanted.fan));
    }
}

fn run(parts: MotionParts, link: &'static Link) {
    // The scheduler puts the radio's tasks on whichever core is doing less. It is
    // never this one.
    CurrentThreadHandle::get().set_priority(PRIORITY);

    let off = |pin| Output::new(pin, Level::Low, OutputConfig::default());
    let mut powers = Powers {
        heaters: parts.heaters.map(off),
        fan: off(parts.fan),
        wanted: Outputs::default(),
        since: Instant::now(),
    };
    let mut enable = Output::new(parts.enable, Level::High, OutputConfig::default());
    let switches = parts
        .switches
        .map(|pin| Input::new(pin, InputConfig::default().with_pull(Pull::Up)));

    let mut adc = AdcConfig::new();
    let mut sensors = Sensors {
        nozzle: adc.enable_pin(parts.nozzle_sensor, Attenuation::_11dB),
        bed: adc.enable_pin(parts.bed_sensor, Attenuation::_11dB),
        adc: Adc::new(parts.adc, adc).expect("a valid converter"),
    };

    let mut watchdog: Wdt<TIMG1<'static>> = TimerGroup::new(parts.watchdog).wdt;
    watchdog.set_timeout(MwdtStage::Stage0, WATCHDOG);
    watchdog.enable();

    // A display that is not there: its data lines are the motors' pins.
    let mut bus = I8080::new(
        LcdCam::new(parts.bus).lcd,
        parts.dma,
        Config::default().with_frequency(Rate::from_hz(SLOT_HZ)),
    )
    .expect("a clock of a megahertz");
    let [x_step, x_dir, y_step, y_dir, z_step, z_dir, e_step, e_dir] = parts.pulses;
    bus = bus
        .with_data0(x_step)
        .with_data1(x_dir)
        .with_data2(y_step)
        .with_data3(y_dir)
        .with_data4(z_step)
        .with_data5(z_dir)
        .with_data6(e_step)
        .with_data7(e_dir);
    let ahead = dma_tx_stream_buffer!(CHUNK * AHEAD, CHUNK);
    let Ok(mut pulses) = bus.send(BusCommand::<u8>::None, 0, ahead) else {
        return;
    };

    let delay = (AHEAD * CHUNK) as f32 / SLOT_HZ as f32;
    let mut controller =
        Controller::<128>::new(&profile(), delay).expect("the profile makes sense");
    let started = Instant::now();
    let step = Duration::from_micros((HEAT_STEP * 1e6) as u64);
    let mut next_look = started;
    let mut filled = started;
    let mut met = started;
    let mut words = [0u16; CHUNK];
    let mut piece = [0u8; PIECE];

    loop {
        // Pulses come first. An empty buffer, or one that nothing leaves any more,
        // has run dry: this core was held up for longer than it lasts, and where
        // the motors are is anybody's guess. Everything stops, and the watchdog
        // restarts the chip.
        if pulses.available_bytes() >= CHUNK * AHEAD || filled.elapsed() > STUCK {
            powers.wanted = Outputs::default();
            powers.tend();
            enable.set_high();
            loop {
                core::hint::spin_loop();
            }
        }
        while pulses.available_bytes() >= CHUNK {
            filled = Instant::now();
            let pressed = [0, 1, 2, 3].map(|i| switches[i].is_low());
            controller.render(
                &mut words,
                Inputs {
                    home: [pressed[0], pressed[1], pressed[2]],
                    probe: false,
                    // Closed while there is filament.
                    no_filament: !pressed[3],
                },
            );
            let mut done = 0;
            while done < CHUNK {
                let took = pulses.push_with(|out| {
                    let count = out.len().min(CHUNK - done);
                    for (out, word) in out[..count].iter_mut().zip(&words[done..]) {
                        *out = *word as u8;
                    }
                    count
                });
                if took == 0 {
                    break;
                }
                done += took;
            }
            powers.tend();
        }
        if let Some(command) = link.command() {
            let answer = controller.command(command);
            link.answer(answer, controller.status());
        }
        if let Some((at, len)) = link.piece(&mut piece) {
            controller.feed(at, &piece[..len]);
        }
        // A few lines at most between two looks at the buffer.
        for _ in 0..4 {
            if !controller.work() {
                break;
            }
        }
        if next_look <= Instant::now() {
            next_look += step;
            let ms = started.elapsed().as_millis() as u32;
            powers.wanted = controller.tick(ms, sensors.read());
            // The motors are let go once nobody knows where they are.
            let status = controller.status();
            let holding = status.moving || status.homed.contains(&true) || status.job;
            enable.set_level(Level::from(!holding));
            if link.is_other_alive() {
                met = Instant::now();
            }
            if met.elapsed() < ALONE {
                watchdog.feed();
            }
        }
        powers.tend();
        link.say(controller.status(), controller.wants());
    }
}
