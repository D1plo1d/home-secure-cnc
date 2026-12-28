// SPDX-License-Identifier: AGPL-3.0-or-later

//! The second core: everything that cannot wait.
//!
//! It does one thing after another, for ever, with no scheduler and no
//! interrupts of its own: fill the pulse buffer, read a line or two of the job,
//! see to the heaters. Each takes well under the time the buffer lasts. The
//! buffer is played by DMA through the display controller's parallel bus, whose
//! eight lines are the step and direction pins, one byte a microsecond. A laser's light is on the
//! line of the extruder's steps, and a pin of its own is connected to that line instead while it
//! is the laser that works.

use esp_hal::Blocking;
use esp_hal::analog::adc::{Adc, AdcConfig, AdcPin, Attenuation, FULL_SCALE, ZERO_DIFF_CODE};
use esp_hal::canfd::{self, CanFd, StandardId};
use esp_hal::dma::DmaTxStreamBuf;
use esp_hal::dma_tx_stream_buffer;
use esp_hal::gpio::{AnyPin, Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::lcd_cam::LcdCam;
use esp_hal::lcd_cam::lcd::i8080::{Command as BusCommand, Config, I8080, I8080Transfer};
use esp_hal::peripherals::{
    ADC2, CPU_CTRL, DMA_AXI_CH0, GPIO50, GPIO51, GPIO52, GPIO53, LCD_CAM, RMT, RMT_CH0, TIMG1,
    TWAI0,
};
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig};
use esp_hal::system::Stack;
use esp_hal::time::{Duration, Instant, Rate};
use esp_hal::timer::timg::{MwdtStage, TimerGroup, Wdt};
use esp_rtos::CurrentThreadHandle;
use hs_cnc::{
    Controller, HeadConfig, Inputs, Outputs, Profile, Refusal, Scale, Share, State, TICK_MS,
    Thermistor,
};
use hs_head::{Frame, Head, Power};
use hs_motion::SLOT_HZ;
use static_cell::StaticCell;

use crate::link::{Link, PIECE};

/// Pulse words rendered at a time: a millisecond.
const CHUNK: usize = 1000;
/// Milliseconds of pulses ahead: as long as anything on this core may take.
const AHEAD: usize = 12;
/// A buffer that has not made room for this long is not being played.
const STUCK: Duration = Duration::from_millis(2 * AHEAD as u64);
/// What is hot is switched on for a share of so many microseconds, and a fan of as many as with
/// Klipper: it would be heard to stutter.
const SLOW: u32 = 100_000;
const QUICK: u32 = 10_000;
/// The highest there is.
const PRIORITY: usize = 31;
/// The chip restarts if this core stops for this long. Restarting turns every
/// pin off.
const WATCHDOG: Duration = Duration::from_millis(500);

/// The chip restarts too if the core with the network has not looked in for this
/// long: nobody could stop the machine from the app any more. Klipper turns its
/// heaters off after as long without its host.
const ALONE: Duration = Duration::from_secs(5);
/// Readings that make one, a millisecond apart, as Klipper takes them.
const SAMPLES: u16 = 8;

/// What tells a BLTouch to put its pin out, and to take it in: a pulse this long, in
/// microseconds, fifty times a second. Klipper's.
const PIN_OUT: u16 = 650;
const PIN_IN: u16 = 1475;
/// How long it is told so. The machine stands still meanwhile, for longer than this.
const TELL_PIN: Duration = Duration::from_millis(400);

/// What the motion uses of the chip.
pub struct MotionParts {
    pub bus: LCD_CAM<'static>,
    pub dma: DMA_AXI_CH0<'static>,
    pub pulses: [AnyPin<'static>; 6],
    pub extruder: [AnyPin<'static>; 2],
    pub can: TWAI0<'static>,
    pub enable: AnyPin<'static>,
    pub laser: LaserParts,
    pub switches: [AnyPin<'static>; 4],
    pub probe: AnyPin<'static>,
    pub probe_pin: AnyPin<'static>,
    pub servo: RMT<'static>,
    pub servo_channel: RMT_CH0<'static>,
    pub heaters: [AnyPin<'static>; 2],
    pub fan: AnyPin<'static>,
    pub nozzle_fan: AnyPin<'static>,
    pub adc: ADC2<'static>,
    pub nozzle_sensor: GPIO50<'static>,
    pub bed_sensor: GPIO51<'static>,
    pub ground: GPIO52<'static>,
    pub half: GPIO53<'static>,
    pub watchdog: TIMG1<'static>,
}

/// A laser's pins.
pub struct LaserParts {
    /// How much light there is, in the pulses.
    pub pulses: AnyPin<'static>,
    /// Whether there may be any.
    pub gate: AnyPin<'static>,
    pub lid: AnyPin<'static>,
    pub cooling: AnyPin<'static>,
    pub air: AnyPin<'static>,
    pub exhaust: AnyPin<'static>,
}

/// Bits of the extruder's step and direction in a word of pulses.
const EXTRUDER: [u16; 2] = [1 << 6, 1 << 7];

/// What works at the end of the pulses' last two lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// The extruder's motor.
    Motor,
    /// A laser.
    Laser,
    /// The extruder's motor is on a board that is on a CAN bus, and is told by that. With a
    /// laser beside it that is here.
    Board { laser: bool },
}

/// What the pulses leave by, and the bus of a print head's board.
struct Bus {
    lcd: LCD_CAM<'static>,
    dma: DMA_AXI_CH0<'static>,
    pins: [AnyPin<'static>; 6],
    extruder: [AnyPin<'static>; 2],
    light: AnyPin<'static>,
    can: TWAI0<'static>,
}

type Pulses<'a> = I8080Transfer<'a, DmaTxStreamBuf, Blocking>;

impl Bus {
    /// Starts to play the pulses, beginning with nothing, and with the extruder's motor or the
    /// laser connected, or its pins on the CAN bus. What is not is low, whatever the pulses say.
    /// `None` if the chip will not.
    fn play(
        &mut self,
        mut ahead: DmaTxStreamBuf,
        last: Last,
    ) -> Option<(Pulses<'_>, Option<Can<'_>>)> {
        ahead.push_with(|all| {
            all.fill(0);
            all.len()
        });
        let config = Config::default().with_frequency(Rate::from_hz(SLOT_HZ));
        // A display that is not there: its data lines are the motors' pins.
        let lcd = LcdCam::new(self.lcd.reborrow()).lcd;
        let bus = I8080::new(lcd, self.dma.reborrow(), config).ok()?;
        let off = |pin| {
            Output::new(pin, Level::Low, OutputConfig::default());
        };
        let [x_step, x_dir, y_step, y_dir, z_step, z_dir] = &mut self.pins;
        let [e_step, e_dir] = &mut self.extruder;
        let bus = bus
            .with_data0(x_step.reborrow())
            .with_data1(x_dir.reborrow())
            .with_data2(y_step.reborrow())
            .with_data3(y_dir.reborrow())
            .with_data4(z_step.reborrow())
            .with_data5(z_dir.reborrow());
        let bus = match last {
            Last::Laser | Last::Board { laser: true } => bus.with_data6(self.light.reborrow()),
            Last::Motor | Last::Board { laser: false } => {
                off(self.light.reborrow());
                bus
            }
        };
        let (bus, can) = match last {
            Last::Motor => {
                let bus = bus
                    .with_data6(e_step.reborrow())
                    .with_data7(e_dir.reborrow());
                (bus, None)
            }
            Last::Laser => {
                off(e_step.reborrow());
                off(e_dir.reborrow());
                (bus, None)
            }
            Last::Board { .. } => {
                let can = CanFd::new(self.can.reborrow(), canfd::Config::default()).ok()?;
                let can = can.with_tx(e_step.reborrow()).with_rx(e_dir.reborrow());
                (bus, Some(Can { can, rate: 0 }))
            }
        };
        Some((bus.send(BusCommand::<u8>::None, 0, ahead).ok()?, can))
    }
}

/// The bus that a print head's board is on.
struct Can<'a> {
    can: CanFd<'a, Blocking>,
    /// Bits a second, once it is on.
    rate: u32,
}

impl Can<'_> {
    /// Takes what has come to `head`, and sends what that says. To be called every millisecond
    /// or so: the chip keeps some twenty frames, which take two and a half to come.
    fn tend(&mut self, head: &mut Head) {
        if self.rate != head.rate() {
            self.rate = head.rate();
            // Sixteen parts of a bit, of which the last three come after it is looked at.
            let config = canfd::Config::default();
            let timing = canfd::Timing {
                baud_rate_prescaler: (5_000_000 / self.rate) as u8,
                ..config.nominal_timing()
            };
            // Should the bus be held low it does not start, and nobody answers.
            let _ = self.can.apply_config(&config.with_nominal_timing(timing));
            let _ = self.can.start();
        }
        while self.can.rx_frame_count() > 0 {
            let Ok(frame) = self.can.receive() else { break };
            let canfd::Id::Standard(id) = frame.id() else {
                continue;
            };
            let bytes = frame.payload();
            if bytes.len() > 8 || frame.is_request() {
                continue;
            }
            let mut data = [0; 8];
            data[..bytes.len()].copy_from_slice(bytes);
            let frame = Frame {
                id: id.as_raw(),
                data,
                len: bytes.len() as u8,
            };
            head.hear(micros(), &frame);
        }
        // Of those that wait the chip sends the one in its first buffer first. So they stay in
        // order as long as all are put in together, which takes less time than sending one.
        let buffers = self.can.tx_buffer_count();
        if !(0..buffers).all(|i| self.can.tx_buffer_state(i).is_writable()) {
            return;
        }
        for _ in 0..buffers {
            let Some(frame) = head.say(micros()) else {
                break;
            };
            let id = StandardId::new(frame.id).unwrap_or(StandardId::ZERO);
            let frame = canfd::Frame::new(id, &frame.data[..usize::from(frame.len)]);
            // One that does not go out is said again.
            let _ = frame.map(|frame| self.can.transmit(&frame));
        }
    }
}

/// Microseconds since the chip started.
fn micros() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

/// Starts the motion on the second core. The scheduler has to be running.
/// `head` is where what is known of a print head's board is kept.
pub fn start(
    parts: MotionParts,
    core: CPU_CTRL<'static>,
    link: &'static Link,
    head: &'static mut Option<Head>,
) {
    // The controller is 40 kB, and putting it together takes twice that again.
    static STACK: StaticCell<Stack<{ 128 * 1024 }>> = StaticCell::new();
    esp_rtos::start_second_core(core, STACK.init(Stack::new()), move || {
        run(parts, link, head);
    });
}

/// Reads the two thermistors.
///
/// The chip's converter has no calibration that software can read, and gives
/// about half its scale for ground. So two more pins are read that are known:
/// ground, and half the thermistors' supply, from two equal resistors. If they
/// are not about where they should be, there is no reading, and no heat.
struct Sensors {
    adc: Adc<'static, ADC2<'static>, Blocking>,
    nozzle: AdcPin<GPIO50<'static>, ADC2<'static>>,
    bed: AdcPin<GPIO51<'static>, ADC2<'static>>,
    ground: AdcPin<GPIO52<'static>, ADC2<'static>>,
    half: AdcPin<GPIO53<'static>, ADC2<'static>>,
    thermistors: [Thermistor; 2],
    /// Of the nozzle, the bed, ground and half. `None` once one has failed.
    sums: [Option<f32>; 4],
    taken: u16,
    last: Instant,
}

impl Sensors {
    /// Takes a sample if it is time. To be called every millisecond or so.
    fn tend(&mut self) {
        if self.taken == SAMPLES || self.last.elapsed() < Duration::from_millis(1) {
            return;
        }
        self.last = Instant::now();
        self.taken += 1;
        let raw = [
            self.adc.read_blocking(&mut self.nozzle).ok(),
            self.adc.read_blocking(&mut self.bed).ok(),
            self.adc.read_blocking(&mut self.ground).ok(),
            self.adc.read_blocking(&mut self.half).ok(),
        ];
        for (sum, raw) in self.sums.iter_mut().zip(raw) {
            *sum = sum.zip(raw).map(|(sum, raw)| sum + f32::from(raw));
        }
    }

    /// What the samples since the last call come to, °C. `None` is as good as no
    /// sensor.
    fn read(&mut self) -> [Option<f32>; 2] {
        let taken = core::mem::take(&mut self.taken);
        let sums = core::mem::replace(&mut self.sums, [Some(0.0); 4]);
        let [nozzle, bed, ground, half] =
            sums.map(|sum| sum.filter(|_| taken > 0).map(|sum| sum / f32::from(taken)));
        let scale = ground.zip(half).and_then(|(ground, half)| {
            Scale::new(
                ground,
                half,
                f32::from(ZERO_DIFF_CODE),
                f32::from(FULL_SCALE),
            )
        });
        [(nozzle, 0), (bed, 1)].map(|(raw, i)| Some(self.thermistors[i].read(scale?.share(raw?))))
    }
}

/// Everything that is switched on for a share of the time.
struct Powers {
    /// The nozzle, the bed, the part's fan, the nozzle's own and a laser's air, with how each is
    /// shared out.
    shared: [(Output<'static>, Share); 5],
    exhaust: Output<'static>,
    wanted: Outputs,
    since: Instant,
}

impl Powers {
    /// To be called every millisecond or so.
    fn tend(&mut self) {
        let passed = self.since.elapsed().as_micros() as u32;
        self.since += Duration::from_micros(u64::from(passed));
        let wanted = &self.wanted;
        let [nozzle, bed] = wanted.heat;
        let shares = [nozzle, bed, wanted.fan, wanted.nozzle_fan, wanted.air];
        for ((pin, share), wanted) in self.shared.iter_mut().zip(shares) {
            pin.set_level(Level::from(share.look(passed, wanted)));
        }
        self.exhaust.set_level(Level::from(wanted.exhaust));
    }
}

/// The control wire of a BLTouch, which listens as a model's servo does.
struct Pin<'a> {
    wire: TxChannel<'a, Blocking>,
    out: Option<bool>,
    since: Instant,
    last: Instant,
}

impl Pin<'_> {
    /// To be called every millisecond or so. The few pulses that it takes to be heard
    /// hold everything up for a millisecond and a half each, which there is time for
    /// with the machine at rest.
    fn tend(&mut self, wanted: Option<bool>) {
        if self.out != wanted {
            (self.out, self.since) = (wanted, Instant::now());
        }
        let Some(out) = wanted else { return };
        if self.since.elapsed() > TELL_PIN || self.last.elapsed() < Duration::from_millis(20) {
            return;
        }
        self.last = Instant::now();
        let long = if out { PIN_OUT } else { PIN_IN };
        let pulse = PulseCode::new_clamped(Level::High, long, Level::Low, 1);
        // One that fails is one of twenty.
        let _ = self.wire.transmit(&[pulse, PulseCode::end_marker()]);
    }
}

/// Makes the controller another machine's. On its own, for the stack that it
/// takes.
#[inline(never)]
fn renew(controller: &mut Controller<128>, profile: &Profile, delay: f32) -> bool {
    match Controller::new(profile, delay) {
        Some(new) => {
            *controller = new;
            true
        }
        None => false,
    }
}

fn run(parts: MotionParts, link: &'static Link, head: &'static mut Option<Head>) {
    // The scheduler puts the radio's tasks on whichever core is doing less. It is
    // never this one.
    CurrentThreadHandle::get().set_priority(PRIORITY);

    let off = |pin| Output::new(pin, Level::Low, OutputConfig::default());
    let mut powers = Powers {
        shared: {
            let [nozzle, bed] = parts.heaters;
            [
                (off(nozzle), Share::new(SLOW)),
                (off(bed), Share::new(SLOW)),
                (off(parts.fan), Share::new(QUICK)),
                (off(parts.nozzle_fan), Share::new(QUICK)),
                (off(parts.laser.air), Share::new(SLOW)),
            ]
        },
        exhaust: off(parts.laser.exhaust),
        wanted: Outputs::default(),
        since: Instant::now(),
    };
    let mut enable = Output::new(parts.enable, Level::High, OutputConfig::default());
    // Whether a laser may light at all. How much it does is in the pulses, but if those stand
    // still their pins do too, whatever they are at.
    let mut laser = off(parts.laser.gate);
    let input = |pin| Input::new(pin, InputConfig::default().with_pull(Pull::Up));
    let switches = parts.switches.map(input);
    let (lid, cooling) = (input(parts.laser.lid), input(parts.laser.cooling));

    let probe = input(parts.probe);
    let rmt = Rmt::new(parts.servo, RmtConfig::default()).ok();
    // Counts microseconds.
    let config = TxConfig::default().with_tick_rate(Rate::from_mhz(1));
    let mut pin = rmt
        .as_ref()
        .and_then(|rmt| rmt.tx_channel(parts.servo_channel, config).ok())
        .map(|wire| Pin {
            wire: wire.with_pin(parts.probe_pin),
            out: None,
            since: Instant::now(),
            last: Instant::now(),
        });

    let mut adc = AdcConfig::new();
    let mut sensors = Sensors {
        nozzle: adc.enable_pin(parts.nozzle_sensor, Attenuation::_11dB),
        bed: adc.enable_pin(parts.bed_sensor, Attenuation::_11dB),
        ground: adc.enable_pin(parts.ground, Attenuation::_11dB),
        half: adc.enable_pin(parts.half, Attenuation::_11dB),
        thermistors: [Thermistor::epcos(); 2],
        sums: [Some(0.0); 4],
        taken: 0,
        last: Instant::now(),
        adc: Adc::new(parts.adc, adc).expect("a valid converter"),
    };

    let mut watchdog: Wdt<TIMG1<'static>> = TimerGroup::new(parts.watchdog).wdt;
    watchdog.set_timeout(MwdtStage::Stage0, WATCHDOG);
    watchdog.enable();

    let mut bus = Bus {
        lcd: parts.bus,
        dma: parts.dma,
        pins: parts.pulses,
        extruder: parts.extruder,
        can: parts.can,
        light: parts.laser.pulses,
    };
    let ahead = dma_tx_stream_buffer!(CHUNK * AHEAD, CHUNK);
    let mut last = Last::Motor;
    let Some((mut pulses, mut can)) = bus.play(ahead, last) else {
        return;
    };
    // When the next word of the pulses is on the pins. They are counted by the same crystal as
    // time is.
    let ahead_us = (AHEAD * CHUNK) as u64;
    let mut plays = micros() + ahead_us;

    let delay = (AHEAD * CHUNK) as f32 / SLOT_HZ as f32;
    // No machine, and so no heat, until somebody has said what this drives.
    let mut controller =
        Controller::<128>::new(&Profile::nothing(), delay).expect("tested in hs-cnc");
    // Whether each switch, a probe that is not Z's, and the filament connects its pin to ground
    // when it is pressed; and whether the probe is Z's switch.
    let mut closes = [true; 5];
    let mut probe_is_z = false;
    // What is wired to a board on the print head.
    let mut on_head: Option<HeadConfig> = None;
    let started = Instant::now();
    let step = Duration::from_millis(u64::from(TICK_MS));
    // Once there is a first reading.
    let mut next_look = started + step;
    let mut filled = started;
    let mut met = started;
    let mut words = [0u16; CHUNK];
    let mut piece = [0u8; PIECE];
    // The fewest milliseconds of pulses that were ready since the job began.
    let mut least = AHEAD as u8;
    let mut had_job = false;
    // What the other core has been asked last.
    let mut asked = None;

    loop {
        // The machine rests, but its last steps may still be on their way.
        let wanted = match (head.is_some(), controller.lights()) {
            (true, laser) => Last::Board { laser },
            (false, true) => Last::Laser,
            (false, false) => Last::Motor,
        };
        if wanted != last {
            laser.set_low();
            let since = Instant::now();
            while pulses.available_bytes() < CHUNK * AHEAD && since.elapsed() < STUCK {
                powers.tend();
            }
            // The last few are on their way out of the chip.
            while !pulses.is_done() && since.elapsed() < STUCK {}
            last = wanted;
            let (_, ahead) = pulses.cancel();
            drop(can);
            let Some(again) = bus.play(ahead, last) else {
                // As when the pulses run dry.
                powers.wanted = Outputs::default();
                powers.tend();
                enable.set_high();
                loop {
                    core::hint::spin_loop();
                }
            };
            (pulses, can) = again;
            plays = micros() + ahead_us;
            filled = Instant::now();
        }
        // Pulses come first. An empty buffer, or one that nothing leaves any more,
        // has run dry: this core was held up for longer than it lasts, and where
        // the motors are is anybody's guess. Everything stops, and the watchdog
        // restarts the chip.
        if pulses.available_bytes() >= CHUNK * AHEAD || filled.elapsed() > STUCK {
            laser.set_low();
            powers.wanted = Outputs::default();
            powers.tend();
            enable.set_high();
            loop {
                core::hint::spin_loop();
            }
        }
        let ready = AHEAD - (pulses.available_bytes() / CHUNK).min(AHEAD);
        least = least.min(ready as u8);
        if let (Some(head), Some(can)) = (&mut *head, &mut can) {
            can.tend(head);
        }
        while pulses.available_bytes() >= CHUNK {
            filled = Instant::now();
            let low = [0, 1, 2, 3].map(|i| switches[i].is_low());
            let felt = probe.is_low();
            let z = if probe_is_z { felt } else { low[2] };
            let mut inputs = Inputs {
                home: [low[0] == closes[0], low[1] == closes[1], z == closes[2]],
                probe: felt == closes[3],
                no_filament: low[3] != closes[4],
                wheel: low[3],
                // A laser's lid and its cooling connect their pins to ground while all is
                // well, so that a wire that has come off is not.
                open: lid.is_high(),
                uncooled: cooling.is_high(),
                late: [0.0; 4],
            };
            if let Some(head) = &*head {
                head.look(micros(), closes, probe_is_z, &mut inputs);
            }
            controller.render(&mut words, inputs);
            if let Some(head) = head.as_mut().filter(|_| !controller.lights()) {
                head.play(micros(), plays, &words, EXTRUDER);
            }
            plays += CHUNK as u64;
            laser.set_level(Level::from(controller.may_light()));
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
        if let Some(head) = &mut *head {
            let now = micros();
            if let Some((at, bytes)) = head.piece() {
                link.list(at, bytes);
                head.took();
            }
            link.words(|words| head.set_words(now, words));
            head.set_near(now, controller.is_seeking());
            head.tend(now);
            controller.set_head(head.stands());
            if let Some(fault) = head.fault() {
                controller.head_fails(fault);
            }
        }
        if let Some(settings) = link.settings() {
            // Only from rest, when every pulse is out and nothing is hot on
            // purpose for a job.
            let status = controller.status();
            let resting = matches!(status.state, State::Idle | State::Stopped(_));
            let answer = if resting && !status.moving && !status.job {
                match renew(&mut controller, &settings.profile, delay) {
                    true => {
                        controller.set_names(&settings.names);
                        powers.wanted = Outputs::default();
                        sensors.thermistors = settings.sensors;
                        closes = settings.closes;
                        probe_is_z = settings.profile.probe.is_some_and(|probe| probe.homes);
                        // One that is wired as it was goes on as it did.
                        if on_head != settings.head {
                            let sensor = &settings.sensors[0];
                            *head = settings.head.map(|on| Head::new(&on, sensor, micros()));
                            on_head = settings.head;
                        }
                        controller.set_head(match &*head {
                            Some(head) => head.stands(),
                            None => hs_cnc::Head::None,
                        });
                        Ok(())
                    }
                    false => Err(Refusal::CannotDo),
                }
            } else {
                Err(Refusal::Busy)
            };
            link.answer(answer, controller.status());
        }
        if let Some(command) = link.command() {
            let answer = controller.command(command);
            laser.set_level(Level::from(controller.may_light()));
            link.answer(answer, controller.status());
        }
        if let Some((place, warm)) = link.back_to() {
            let answer = match warm {
                None => controller.return_to(&place),
                Some(warm) => controller.put_aside(&place, warm),
            };
            link.answer(answer, controller.status());
        }
        if let Some((at, room)) = controller.wants() {
            let len = link.piece(at, &mut piece[..room.min(PIECE)]);
            controller.feed(at, &piece[..len]);
        }
        // A few lines at most between two looks at the buffer.
        for _ in 0..4 {
            if !controller.work() {
                break;
            }
        }
        // What a macro comes to the other core works out.
        match controller.asks() {
            Some(ask) if asked != Some(ask.id) => {
                asked = Some(ask.id);
                link.ask(ask);
            }
            Some(ask) => link.answered(ask.id, |answer| controller.answer(ask.id, answer)),
            None => asked = None,
        }
        sensors.tend();
        if next_look <= Instant::now() {
            next_look += step;
            let ms = started.elapsed().as_millis() as u32;
            let mut readings = sensors.read();
            if let (Some(on), Some(head)) = (&on_head, &*head)
                && on.heater.is_some()
            {
                readings[0] = head.nozzle(micros());
            }
            let mut wanted = controller.tick(ms, readings);
            if let (Some(on), Some(head)) = (&on_head, &mut *head) {
                head.set(Power {
                    heat: wanted.heat[0],
                    fan: wanted.fan,
                    nozzle_fan: wanted.nozzle_fan,
                    holds: controller.status().holds,
                });
                // What is there is not here, whatever may be connected to these pins.
                if on.heater.is_some() {
                    wanted.heat[0] = 0.0;
                }
                if on.fan[0].is_some() {
                    wanted.fan = 0.0;
                }
                if on.nozzle_fan[0].is_some() {
                    wanted.nozzle_fan = 0.0;
                }
            }
            powers.wanted = wanted;
            link.say_place(controller.place());
            enable.set_level(Level::from(!controller.status().holds));
            if link.is_other_alive() {
                met = Instant::now();
            }
            if met.elapsed() < ALONE {
                watchdog.feed();
            }
        }
        powers.tend();
        if let Some(pin) = &mut pin {
            pin.tend(powers.wanted.probe_out);
        }
        let mut status = controller.status();
        if status.job && !had_job {
            least = AHEAD as u8;
        }
        had_job = status.job;
        status.least = Some(least);
        link.say(status);
    }
}
