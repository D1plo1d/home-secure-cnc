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
//!
//! What not every machine has shares a pool of pins (`Spare`): the settings say what each does.

use alloc::boxed::Box;

use esp_hal::Blocking;
use esp_hal::delay::Delay;
use esp_hal::analog::adc::{Adc, AdcConfig, AdcPin, Attenuation, FULL_SCALE, ZERO_DIFF_CODE};
use esp_hal::canfd::{self, CanFd, StandardId};
use esp_hal::dma::DmaTxStreamBuf;
use esp_hal::dma_tx_stream_buffer;
use esp_hal::gpio::{
    AnyPin, DriveMode, Flex, Input, InputConfig, Level, Output, OutputConfig, OutputSignal, Pull, interconnect,
};
use esp_hal::lcd_cam::LcdCam;
use esp_hal::lcd_cam::lcd::i8080::{Command as BusCommand, Config, I8080, I8080Transfer};
use esp_hal::peripherals::{
    ADC2, CPU_CTRL, DMA_AXI_CH0, FROM_CPU_INTR2, GPIO50, GPIO51, GPIO52, GPIO53, GPIO54, GPIO55,
    LCD_CAM, TIMG1, TSENS, TWAI0, UART1, UART2,
};
use esp_hal::rmt::{LoopMode, PulseCode, TxChannel};
use esp_hal::system::Stack;
use esp_hal::time::{Duration, Instant, Rate};
use esp_hal::timer::timg::{MwdtStage, TimerGroup, Wdt};
use esp_hal::tsens::TemperatureSensor;
use esp_hal::uart::{self, AnyUart, Uart};
use esp_rtos::CurrentThreadHandle;
use hs_boards::{Board, Boards, Frame, Moves};
use hs_cnc::{
    BUTTONS, CHIP, Controller, Driven, FEELERS, FIRST_SWITCHES, HEATERS, Inputs, MORE_MOTORS,
    MORE_SWITCHES, Motor, NOTES, Notes, Ohms, Outputs, PinSays, Profile, Refusal, Rule, SENSE_PINS,
    SENSORS, SLOTS, SPARE_PINS, Scale, Settings, Share, Slot, Space, State, TICK_MS, Thermistor,
    What, Wires as Sensing,
};
use hs_motion::{Along, FOLLOWED, Motors, Owns, Plans, SLOT_HZ};
use static_cell::{ConstStaticCell, StaticCell};

use crate::link::{Link, PIECE, micros};
use crate::usb::{self, Beside};

/// Pulse words rendered at a time: a millisecond.
const CHUNK: usize = 1000;
/// Moves that there is room for in the queue.
const MOVES: usize = 128;
/// Milliseconds of pulses ahead: as long as anything on this core may take. Half as many with
/// motors here that go by further lines, as each microsecond takes two bytes then.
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
/// The most that lights on a board are told at a time.
const COLOURS: usize = 16;
/// Readings that make one, a millisecond apart, as Klipper takes them.
const SAMPLES: u16 = 8;

/// How long a BLTouch is told something, fifty times a second. The machine stands still meanwhile, for longer than this.
const TELL_PIN: Duration = Duration::from_millis(400);

/// What the motion uses of the chip.
pub struct MotionParts {
    pub bus: LCD_CAM<'static>,
    pub dma: DMA_AXI_CH0<'static>,
    pub pulses: [[AnyPin<'static>; 2]; 4],
    pub can: TWAI0<'static>,
    pub uarts: (UART1<'static>, UART2<'static>),
    /// What has a task run on the core with the motors.
    pub beside: FROM_CPU_INTR2<'static>,
    pub enable: AnyPin<'static>,
    pub switches: [AnyPin<'static>; 3],
    pub pin_wire: Option<TxChannel<'static, Blocking>>,
    pub servos: [Option<TxChannel<'static, Blocking>>; 2],
    pub twins: (GPIO55<'static>, GPIO54<'static>),
    pub spare: [AnyPin<'static>; SPARE_PINS.len() - TWINS],
    pub chip_sensor: TSENS<'static>,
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

/// The step and the direction of each line, of the sixteen that the pulses have.
const LINES: [[OutputSignal; 2]; 8] = [
    [OutputSignal::LCD_DATA_0, OutputSignal::LCD_DATA_1],
    [OutputSignal::LCD_DATA_2, OutputSignal::LCD_DATA_3],
    [OutputSignal::LCD_DATA_4, OutputSignal::LCD_DATA_5],
    [OutputSignal::LCD_DATA_6, OutputSignal::LCD_DATA_7],
    [OutputSignal::LCD_DATA_8, OutputSignal::LCD_DATA_9],
    [OutputSignal::LCD_DATA_10, OutputSignal::LCD_DATA_11],
    [OutputSignal::LCD_DATA_12, OutputSignal::LCD_DATA_13],
    [OutputSignal::LCD_DATA_14, OutputSignal::LCD_DATA_15],
];

/// What the pins of motors are connected to.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ways {
    /// The motors that go. Those of the four lines have their pins here.
    driven: Driven,
    /// It is a laser that works, which has the line of the extruder's steps. What its pin is
    /// connected to `Spare::shine` sees to, and those of further motors `Spare::turn`.
    lights: bool,
    /// The extruder's are the CAN bus of a board that its motor is on.
    can: bool,
    /// If X's motor and Y's are on boards of the printer's own, theirs may be serial wires to
    /// one, with so many bits a second.
    serial: [Option<u32>; 2],
    /// Whether a motor with pins here goes by a line after the first four.
    wide: bool,
}

impl Ways {
    /// Bytes that a microsecond takes.
    fn width(&self) -> usize {
        1 + usize::from(self.wide)
    }

    /// Milliseconds of pulses that there is room for.
    fn ahead(&self) -> usize {
        AHEAD / self.width()
    }
}

/// What the pulses leave by, and the wires to boards of the printer's own.
struct Bus {
    lcd: LCD_CAM<'static>,
    dma: DMA_AXI_CH0<'static>,
    /// The step and the direction pin of X, Y, Z and the extruder.
    pins: [[AnyPin<'static>; 2]; 4],
    can: TWAI0<'static>,
    uarts: (UART1<'static>, UART2<'static>),
}

/// The wires that go to boards of the printer's own now.
#[derive(Default)]
struct Wires<'a> {
    can: Option<Can<'a>>,
    serial: [Option<Serial<'a>>; 2],
}

type Pulses<'a> = I8080Transfer<'a, DmaTxStreamBuf, Blocking>;

/// A pin that is low.
fn off(pin: AnyPin<'_>) -> Output<'_> {
    Output::new(pin, Level::Low, OutputConfig::default())
}

/// A pin that a signal comes out of the other way round, if it is to.
fn turned_round<'d>(
    pin: impl Into<interconnect::OutputSignal<'d>>,
    turned: bool,
) -> interconnect::OutputSignal<'d> {
    pin.into().with_output_inverter(turned)
}

impl Bus {
    /// Starts to play the pulses, beginning with nothing. `None` if the chip will not.
    fn play(&mut self, mut ahead: DmaTxStreamBuf, ways: Ways) -> Option<(Pulses<'_>, Wires<'_>)> {
        ahead.push_with(|all| {
            all.fill(0);
            all.len()
        });
        let config = Config::default().with_frequency(Rate::from_hz(SLOT_HZ));
        // A display that is not there: its data lines are the motors' pins.
        let lcd = LcdCam::new(self.lcd.reborrow()).lcd;
        let bus = I8080::new(lcd, self.dma.reborrow(), config).ok()?;
        let config = |baud| uart::Config::default().with_baudrate(baud);
        let mut wires = Wires::default();
        let mut uarts = [
            ways.serial[0].map(|baud| (AnyUart::from(self.uarts.0.reborrow()), baud)),
            ways.serial[1].map(|baud| (AnyUart::from(self.uarts.1.reborrow()), baud)),
        ];
        let mut can = Some(self.can.reborrow()).filter(|_| ways.can);
        for (line, [step, dir]) in self.pins.iter_mut().enumerate() {
            // Both are low to begin with, whatever they were connected to.
            off(step.reborrow());
            off(dir.reborrow());
            if let Some((uart, baud)) = uarts.get_mut(line).and_then(Option::take) {
                let uart = Uart::new(uart, config(baud)).ok()?;
                let uart = uart.with_tx(step.reborrow()).with_rx(dir.reborrow());
                wires.serial[line] = Some(Serial::new(uart, baud));
            } else if line == 3
                && let Some(can) = can.take()
            {
                let can = CanFd::new(can, canfd::Config::default()).ok()?;
                let can = can.with_tx(step.reborrow()).with_rx(dir.reborrow());
                wires.can = Some(Can { can, rate: 0 });
            } else if ways.driven.has(line) && !(line == 3 && ways.lights) {
                let turned = ways.driven.turned >> line & 1 != 0;
                LINES[line][0].connect_to(&off(step.reborrow()));
                LINES[line][1].connect_to(&turned_round(off(dir.reborrow()), turned));
            }
        }
        let pulses = match ways.wide {
            true => bus.send(BusCommand::<u16>::None, 0, ahead).ok()?,
            false => bus.send(BusCommand::<u8>::None, 0, ahead).ok()?,
        };
        Some((pulses, wires))
    }
}

impl Wires<'_> {
    /// Takes what has come to the boards, and sends what they are to be told. To be called every
    /// millisecond or so.
    fn tend(&mut self, boards: &mut Boards) {
        if let Some(can) = &mut self.can {
            can.tend(boards);
        }
        for (wire, serial) in (0..).zip(&mut self.serial) {
            if let Some(serial) = serial
                && let Some((i, _)) = boards.serial(wire)
                && let Some(board) = boards.board(i)
            {
                serial.tend(board);
            }
        }
    }
}

/// A serial wire to a board.
struct Serial<'a> {
    uart: Uart<'a, Blocking>,
    /// What there was no room for yet, and how much of that has gone.
    left: ([u8; 8], usize, usize),
    /// Nanoseconds that a byte takes, and when all that was sent is out, in microseconds.
    takes: u64,
    out_at: u64,
}

/// Microseconds that what waits in the chip may take to go out: longer than this core is busy
/// with anything, and not much more, as what it is told of when has to be true.
const WAITS: u64 = 1500;

impl<'a> Serial<'a> {
    fn new(uart: Uart<'a, Blocking>, baud: u32) -> Self {
        Self {
            uart,
            left: ([0; 8], 0, 0),
            takes: 10_000_000_000 / u64::from(baud.max(1)),
            out_at: 0,
        }
    }

    fn tend(&mut self, board: &mut Board) {
        let mut bytes = [0; 128];
        // What came wrong is said again.
        if let Ok(count) = self.uart.read_buffered(&mut bytes)
            && count > 0
        {
            board.hear(micros(), &bytes[..count]);
        }
        loop {
            let (bytes, at, len) = &mut self.left;
            while *at < *len && self.uart.write_ready() {
                let Ok(count) = self.uart.write(&bytes[*at..*len]) else {
                    break;
                };
                *at += count;
            }
            let now = micros();
            let from = self.out_at.max(now);
            if *at < *len || from > now + WAITS {
                return;
            }
            // Eight at most, and as good as any.
            let Some((data, count)) = board.say(from + 8 * self.takes / 1000) else {
                return;
            };
            self.left = (data, 0, count);
            self.out_at = from + count as u64 * self.takes / 1000;
        }
    }
}

/// The bus that boards are on.
struct Can<'a> {
    can: CanFd<'a, Blocking>,
    /// Bits a second, once it is on.
    rate: u32,
}

impl Can<'_> {
    /// Takes what has come to `boards`, and sends what those say. To be called every millisecond
    /// or so: the chip keeps some twenty frames, which take two and a half to come.
    fn tend(&mut self, boards: &mut Boards) {
        let Some(rate) = boards.rate_of_pins() else {
            return;
        };
        if self.rate != rate {
            self.rate = rate;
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
            boards.hear(micros(), &frame);
        }
        // Of those that wait the chip sends the one in its first buffer first. So they stay in
        // order as long as all are put in together, which takes less time than sending one.
        let buffers = self.can.tx_buffer_count();
        if !(0..buffers).all(|i| self.can.tx_buffer_state(i).is_writable()) {
            return;
        }
        for _ in 0..buffers {
            let Some(frame) = boards.say(micros()) else {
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
/// Starts the motion on the second core. The scheduler has to be running.
pub fn start(parts: MotionParts, core: CPU_CTRL<'static>, link: &'static Link) {
    // What is large is in `SPACE`. `check-stack.py` adds up how deep it gets.
    static STACK: StaticCell<Stack<{ 70 * 1024 }>> = StaticCell::new();
    // To read even that takes more of a stack than all that comes after it.
    let nothing = &outside(core::iter::once(Profile::nothing()))[0];
    esp_rtos::start_second_core(core, STACK.init(Stack::new()), move || {
        run(parts, link, nothing)
    });
}

/// So many of something in the memory outside the chip, for good.
fn outside<T>(all: impl ExactSizeIterator<Item = T>) -> &'static mut [T] {
    let mut room = allocator_api2::vec::Vec::with_capacity_in(all.len(), esp_alloc::ExternalMemory);
    room.extend(all);
    room.leak()
}

/// Room for motors that go by themselves, as few machines have.
#[inline(never)]
fn owns() -> Owns {
    let past = core::array::from_fn(|_| outside((0..Owns::PAST).map(|_| 0)));
    let along = outside((0..MOVES).map(|_| Along::NONE));
    Owns::new(
        outside(core::iter::once(Plans::new(along))),
        outside(core::iter::once(Motors::new(past))),
        outside((0..FOLLOWED).map(|_| 0.0)),
    )
}

/// Room for what is noted while the nozzle feels the bed.
#[inline(never)]
fn notes() -> Notes {
    let [at, felt, heard, bed] = NOTES;
    (
        outside((0..at).map(|_| 0.0)),
        outside((0..felt).map(|_| (0.0, 0.0))),
        outside((0..heard).map(|_| (0, 0.0, 0.0))),
        outside((0..bed).map(|_| 0.0)),
    )
}

/// Reads the thermistors, and how warm the chip is.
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
    chip: Option<TemperatureSensor<'static>>,
    thermistors: [Thermistor; HEATERS],
    /// The buttons that share one of those wires, what that had of its supply last, and which were
    /// pressed.
    ohms: [Option<Ohms>; BUTTONS],
    shares: [Option<f32>; HEATERS],
    pressed: [bool; BUTTONS],
    /// Which of those wires say how thick filament is, and what they had of their supply.
    gauge: [Option<u8>; 2],
    gauges: [Option<f32>; 2],
    /// Of the thermistors, ground and half. `None` once one has failed.
    sums: [Option<f32>; HEATERS + 2],
    taken: u16,
    last: Instant,
}

impl Sensors {
    /// Takes a sample if it is time. To be called every millisecond or so. What a pin says that
    /// is not for measuring now nobody asks for.
    fn tend(&mut self, twins: &mut Twins) {
        if self.taken == SAMPLES || self.last.elapsed() < Duration::from_millis(1) {
            return;
        }
        self.last = Instant::now();
        self.taken += 1;
        let raw = [
            self.adc.read_blocking(&mut self.nozzle).ok(),
            self.adc.read_blocking(&mut self.bed).ok(),
            self.adc.read_blocking(&mut twins.1).ok(),
            self.adc.read_blocking(&mut twins.0).ok(),
            self.adc.read_blocking(&mut self.ground).ok(),
            self.adc.read_blocking(&mut self.half).ok(),
        ];
        for (sum, raw) in self.sums.iter_mut().zip(raw) {
            *sum = sum.zip(raw).map(|(sum, raw)| sum + f32::from(raw));
        }
    }

    /// What the samples since the last call come to, °C. `None` is as good as no
    /// sensor.
    fn read(&mut self) -> [Option<f32>; SENSORS] {
        let taken = core::mem::take(&mut self.taken);
        let sums = core::mem::replace(&mut self.sums, [Some(0.0); HEATERS + 2]);
        let read = sums.map(|sum| sum.filter(|_| taken > 0).map(|sum| sum / f32::from(taken)));
        let scale = read[HEATERS]
            .zip(read[HEATERS + 1])
            .and_then(|(ground, half)| {
                Scale::new(
                    ground,
                    half,
                    f32::from(ZERO_DIFF_CODE),
                    f32::from(FULL_SCALE),
                )
            });
        let before = self.shares;
        self.shares = core::array::from_fn(|i| Some(scale?.share(read[i]?)));
        // The nozzle's and the bed's come first.
        self.gauges = self.gauge.map(|pin| self.shares[2 + usize::from(pin?)]);
        for (pressed, ohms) in self.pressed.iter_mut().zip(&self.ohms) {
            let Some(ohms) = ohms else { continue };
            let is = |shares: &[Option<f32>; HEATERS]| {
                // The nozzle's and the bed's come first.
                let at = 2 + usize::from(ohms.pin?);
                Some(ohms.is_pressed(shares[at]?))
            };
            // It has to be so twice.
            if let (Some(was), Some(is)) = (is(&before), is(&self.shares))
                && was == is
            {
                *pressed = is;
            }
        }
        core::array::from_fn(|i| match i {
            CHIP => {
                let temp = self.chip.as_mut()?.get_temperature();
                Some(temp.to_celsius().unwrap_or(temp.to_uncalibrated_celsius()))
            }
            _ => Some(self.thermistors[i].read(self.shares[i]?)),
        })
    }
}

/// The sensors that say over one wire how warm it is.
struct Warmth {
    wires: Sensing,
    /// When something was done with one of them last.
    since: Instant,
}

impl Warmth {
    /// Has those pins be theirs: low is pulled, and high is let go of, with a resistor to the supply.
    fn new(wires: Sensing, spare: &mut Spare<'_>) -> Self {
        for (at, number) in SPARE_PINS.iter().enumerate() {
            if wires.pins() >> number & 1 == 0 {
                continue;
            }
            spare.with(at, |pin| {
                let open = OutputConfig::default().with_drive_mode(DriveMode::OpenDrain);
                pin.apply_output_config(&open.with_pull(Pull::Up));
                pin.set_high();
                pin.set_input_enable(true);
                pin.set_output_enable(true);
            });
        }
        Self {
            wires,
            since: Instant::now(),
        }
    }

    /// Goes on by a bit, if it is time to. That takes 70 µs at the most.
    fn tend(&mut self, spare: &mut Spare<'_>) {
        const BIT: Duration = Duration::from_micros(1000);
        let passed = self.since.elapsed();
        if passed < BIT {
            return;
        }
        self.since += passed;
        let wait = |micros| Delay::new().delay_micros(micros);
        self.wires.tend(passed.as_micros() as u32, |number, does| {
            let mut says = false;
            let Some(at) = SPARE_PINS.iter().position(|pin| *pin == number) else {
                return says;
            };
            spare.with(at, |pin| {
                // They go by when exactly it changes.
                riscv::interrupt::free(|| match does {
                    hs_cnc::Pull::Low => pin.set_low(),
                    hs_cnc::Pull::Listen => {
                        pin.set_high();
                        wait(70);
                        says = pin.is_low();
                    }
                    hs_cnc::Pull::Zero => {
                        pin.set_low();
                        wait(62);
                        pin.set_high();
                    }
                    hs_cnc::Pull::One => {
                        pin.set_low();
                        wait(3);
                        pin.set_high();
                    }
                    hs_cnc::Pull::Read => {
                        pin.set_low();
                        wait(2);
                        pin.set_high();
                        wait(9);
                        says = pin.is_high();
                    }
                });
            });
            says
        });
    }
}

/// Everything that is switched on for a share of the time.
struct Powers<'p> {
    /// The nozzle, the bed, the part's fan and the nozzle's own, with how each is shared out.
    shared: [(Output<'static>, Share); 4],
    spare: Spare<'p>,
    wanted: Outputs,
    since: Instant,
}

impl Powers<'_> {
    /// To be called every millisecond or so.
    fn tend(&mut self) {
        let passed = self.since.elapsed().as_micros() as u32;
        self.since += Duration::from_micros(u64::from(passed));
        let wanted = &self.wanted;
        let [nozzle, bed] = wanted.heat;
        let shares = [nozzle, bed, wanted.fan, wanted.nozzle_fan];
        for ((pin, share), wanted) in self.shared.iter_mut().zip(shares) {
            pin.set_level(Level::from(share.look(passed, wanted)));
        }
        self.spare.tend(passed, wanted);
    }

    /// Everything off, now.
    fn off(&mut self) {
        self.wanted = Outputs::default();
        self.tend();
    }
}

/// Two pins that can be switched, and measured with: `hs_cnc::SENSE_PINS`, the last of those
/// first, as [`SPARE_PINS`] has them.
type Twins = (
    AdcPin<GPIO55<'static>, ADC2<'static>>,
    AdcPin<GPIO54<'static>, ADC2<'static>>,
);
/// How many those are.
const TWINS: usize = 2;

/// The pins that not every machine needs: [`SPARE_PINS`]. The settings say what for.
struct Spare<'p> {
    twins: Twins,
    /// What the twins are at, unless they measure.
    levels: [Option<Level>; TWINS],
    /// All others.
    pins: [Pin<'p>; SPARE_PINS.len() - TWINS],
    /// Further motors, and which of them each has a switch.
    motors: [Option<Motor>; MORE_MOTORS],
    /// [`Profile::buttons`].
    buttons: [Option<(Option<u8>, bool)>; BUTTONS],
    /// [`Profile::feelers`].
    feelers: [Option<(Option<u8>, bool)>; FEELERS],
    slots: [Option<Slot>; SLOTS],
    shares: [(Share, u32); SLOTS],
    is_laser: bool,
    air: Share,
    /// What tells servos where to go, and how long their pulses are, in microseconds.
    servos: [Option<TxChannel<'static, Blocking>>; 2],
    told: [u16; 2],
}

/// One of them.
enum Pin<'p> {
    /// It is switched, or listens.
    Any(Flex<'p>),
    /// It tells a motor something, straight from the pulses.
    Turns(interconnect::OutputSignal<'p>),
}

/// The signals that `Spare::servos` make, and the one that a BLTouch hears.
const SERVOS: [OutputSignal; 2] = [OutputSignal::RMT_SIG_1, OutputSignal::RMT_SIG_2];
const TELLS_PIN: OutputSignal = OutputSignal::RMT_SIG_0;
/// The line of the pulses that a laser's light is on.
const SHINES: OutputSignal = OutputSignal::LCD_DATA_6;
/// What the spare pins are for, by their places in [`SPARE_PINS`]. The first six are a laser's.
const AIR: usize = 0;
const EXHAUST: usize = 1;
const LID: usize = 2;
const COOLING: usize = 3;
const GATE: usize = 4;
const LIGHT: usize = 5;
const PROBE_WIRE: usize = 6;
const PROBE: usize = 7;
const FILAMENT: usize = 8;

impl<'p> Spare<'p> {
    /// Has them do what a machine needs.
    fn new(
        twins: Twins,
        pins: &'p mut [AnyPin<'static>; SPARE_PINS.len() - TWINS],
        servos: [Option<TxChannel<'static, Blocking>>; 2],
        profile: &Profile,
    ) -> Self {
        let mut new = Self {
            twins,
            levels: [None; TWINS],
            pins: pins
                .each_mut()
                .map(|pin| Pin::Any(Flex::new(pin.reborrow()))),
            motors: profile.motors,
            buttons: profile.buttons,
            feelers: profile.feelers.map(|feeler| feeler.map(|it| it.pin)),
            slots: profile.extras.slots,
            shares: [(Share::new(SLOW), SLOW); SLOTS],
            is_laser: profile.laser.is_some(),
            air: Share::new(SLOW),
            servos,
            told: [0; 2],
        };
        for told in 0..SERVOS.len() {
            new.pulse(told, 0);
        }
        let mut measures = 0;
        for extra in profile.extras.all.iter().flatten() {
            let at = match extra.what {
                What::Heater(at, _) | What::Sensor(at, _) => at,
                What::Fan(.., Rule::Cools(cooling)) => cooling.sensor,
                _ => continue,
            };
            if let Some(pin) = SENSE_PINS.get(usize::from(at).wrapping_sub(2)) {
                measures |= 1u64 << pin;
            }
        }
        new.lay_out(measures);
        // From now on these are the pulses' alone.
        for number in new
            .motors
            .into_iter()
            .flatten()
            .flat_map(|m| m.pins)
            .flatten()
        {
            let at = SPARE_PINS.iter().position(|pin| *pin == number);
            let pin = at.and_then(|at| new.pins.get_mut(at.checked_sub(TWINS)?));
            if let Some(pin) = pin {
                let nothing = Pin::Turns(Level::Low.into());
                *pin = match core::mem::replace(pin, nothing) {
                    Pin::Any(pin) => Pin::Turns(pin.into_peripheral_output()),
                    turns => turns,
                };
            }
        }
        new
    }

    /// Whether there are no more servos than can be told.
    fn can(profile: &Profile) -> bool {
        let slots = profile.extras.slots.iter().flatten();
        slots.filter(|slot| slot.servo).count() <= SERVOS.len()
    }

    /// Whether one of those that go by further lines is here.
    fn is_wide(&self, driven: Driven) -> bool {
        self.motors.iter().enumerate().any(|(i, motor)| {
            motor.is_some_and(|motor| {
                driven.has(4 + i) && usize::from(motor.line) >= 4 && motor.pins.is_some()
            })
        })
    }

    /// Connects the motors that go to their lines, and has the others stand still.
    fn turn(&mut self, driven: Driven) {
        for i in 0..MORE_MOTORS {
            let Some((motor, pins)) = self.motors[i].and_then(|motor| Some((motor, motor.pins?)))
            else {
                continue;
            };
            let which = 4 + i;
            for (kind, number) in pins.into_iter().enumerate() {
                let turned = motor.turned != (driven.turned >> which & 1 != 0);
                let goes = driven.has(which).then_some(turned && kind == 1);
                let signal = LINES[usize::from(motor.line)][kind];
                let at = SPARE_PINS.iter().position(|pin| *pin == number);
                match at {
                    Some(0) => drop(connect(self.twins.0.pin.reborrow().into(), signal, goes)),
                    Some(1) => drop(connect(self.twins.1.pin.reborrow().into(), signal, goes)),
                    Some(at) => {
                        if let Pin::Turns(pin) = &mut self.pins[at - TWINS] {
                            let was = core::mem::replace(pin, Level::Low.into());
                            *pin = connect(was, signal, goes);
                        }
                    }
                    None => continue,
                };
            }
        }
    }

    /// Has each pin be what it is for, and off, `measures` being those with a thermistor.
    fn lay_out(&mut self, measures: u64) {
        let of_slots = |pin: u8| {
            let slots = self.slots.iter().flatten();
            slots.map(|slot| slot.pins).any(|pins| pins >> pin & 1 != 0)
        };
        let of_motors = |pin: u8| {
            let mut motors = self.motors.iter().flatten();
            motors.any(|motor| motor.pins.is_some_and(|pins| pins.contains(&pin)))
        };
        let switches = |pin: u8| {
            let mut motors = self.motors.iter().flatten();
            motors.any(|motor| motor.switch.is_some_and(|(is, _)| is == Some(pin)))
                || self
                    .buttons
                    .iter()
                    .chain(&self.feelers)
                    .flatten()
                    .any(|(is, _)| *is == Some(pin))
        };
        let taken = SPARE_PINS.map(|pin| of_slots(pin) || of_motors(pin));
        let felt = SPARE_PINS.map(switches);
        for at in 0..SPARE_PINS.len() {
            let listens = felt[at]
                || !taken[at]
                    && match at {
                        LID | COOLING => self.is_laser,
                        PROBE | FILAMENT => true,
                        _ => false,
                    };
            let measures = measures >> SPARE_PINS[at] & 1 != 0;
            // Off is high for one that works the other way round.
            let mut slots = self.slots.iter().flatten();
            let off = Level::from(slots.any(|slot| slot.inverted >> SPARE_PINS[at] & 1 != 0));
            if at < TWINS {
                self.levels[at] = Some(off);
            }
            self.with(at, |pin| {
                for signal in SERVOS.into_iter().chain([TELLS_PIN, SHINES]) {
                    signal.disconnect_from(pin);
                }
                pin.apply_output_config(&OutputConfig::default());
                pin.set_level(off);
                pin.set_output_enable(!listens && !measures);
                let pull = if listens { Pull::Up } else { Pull::None };
                pin.apply_input_config(&InputConfig::default().with_pull(pull));
                pin.set_input_enable(listens);
            });
        }
        if !taken[PROBE_WIRE] {
            self.with(PROBE_WIRE, |pin| TELLS_PIN.connect_to(pin));
        }
        let mut signals = SERVOS.into_iter();
        for i in 0..SLOTS {
            let Some(slot) = self.slots[i].filter(|slot| slot.servo) else {
                continue;
            };
            let Some(signal) = signals.next() else {
                continue;
            };
            for at in 0..SPARE_PINS.len() {
                if slot.pins >> SPARE_PINS[at] & 1 != 0 {
                    self.with(at, |pin| signal.connect_to(pin));
                }
            }
        }
    }

    /// Does something with a pin. One of the twins floats for a moment.
    fn with(&mut self, at: usize, does: impl FnOnce(&mut Flex<'_>)) {
        match at {
            0 => does(&mut Flex::new(self.twins.0.pin.reborrow())),
            1 => does(&mut Flex::new(self.twins.1.pin.reborrow())),
            _ => {
                if let Pin::Any(pin) = &mut self.pins[at - TWINS] {
                    does(pin);
                }
            }
        }
    }

    fn set(&mut self, at: usize, on: bool) {
        let level = Level::from(on);
        if at >= TWINS {
            if let Pin::Any(pin) = &mut self.pins[at - TWINS] {
                pin.set_level(level);
            }
        } else if self.levels[at] != Some(level) {
            self.levels[at] = Some(level);
            self.with(at, |pin| {
                pin.set_level(level);
                pin.set_output_enable(true);
            });
        }
    }

    /// Whether a pin that listens is connected to ground.
    fn is_low(&self, at: usize) -> bool {
        matches!(&self.pins[at - TWINS], Pin::Any(pin) if pin.is_low())
    }

    /// Whether the switches of further motors are pressed, those that are here.
    fn pressed(&mut self) -> [bool; MORE_MOTORS] {
        core::array::from_fn(|i| {
            let switch = self.motors[i].and_then(|motor| motor.switch);
            self.is_pressed(switch)
        })
    }

    /// Whether somebody presses the buttons that are here.
    fn buttons(&mut self) -> [bool; BUTTONS] {
        let all = self.buttons;
        all.map(|button| self.is_pressed(button))
    }

    /// Whether what else feels filament does, of those that are here.
    fn feels(&mut self) -> [bool; FEELERS] {
        let all = self.feelers;
        all.map(|feeler| self.is_pressed(feeler))
    }

    fn is_pressed(&mut self, switch: Option<(Option<u8>, bool)>) -> bool {
        let Some((Some(number), closes)) = switch else {
            return false;
        };
        let at = SPARE_PINS.iter().position(|pin| *pin == number);
        // The twins measure, and cannot listen.
        at.filter(|at| *at >= TWINS)
            .is_some_and(|at| self.is_low(at) == closes)
    }

    /// Lets a laser have its power, or not. How much it does is in the pulses, but if those
    /// stand still their pin does too, whatever it is at.
    fn gate(&mut self, on: bool) {
        if self.is_laser {
            self.set(GATE, on);
        }
    }

    /// Connects a laser's light to the pulses, or has it low whatever they say.
    fn shine(&mut self, lights: bool) {
        if self.is_laser {
            self.with(LIGHT, |pin| match lights {
                true => SHINES.connect_to(pin),
                false => {
                    SHINES.disconnect_from(pin);
                    pin.set_level(Level::Low);
                }
            });
        }
    }

    /// Has a servo told again and again to go to where a pulse of so many microseconds means,
    /// or nothing any more, which takes nobody's time.
    fn pulse(&mut self, servo: usize, long: u16) {
        self.told[servo] = long;
        let Some(wire) = &mut self.servos[servo] else {
            return;
        };
        let rest = 20_000 - long.min(19_000);
        let pulse = PulseCode::new_clamped(Level::High, long, Level::Low, rest);
        if let Ok(playing) = wire.transmit_loop(&[pulse], LoopMode::Infinite)
            && long > 0
        {
            // It is to go on.
            core::mem::forget(playing);
        }
    }

    fn tend(&mut self, passed: u32, wanted: &Outputs) {
        if self.is_laser {
            let air = self.air.look(passed, wanted.air);
            self.set(AIR, air);
            self.set(EXHAUST, wanted.exhaust);
        }
        let mut servo = 0;
        for i in 0..SLOTS {
            let (Some(slot), wanted) = (self.slots[i], wanted.slots[i]) else {
                continue;
            };
            if slot.servo {
                let long = (wanted.share * wanted.cycle as f32) as u16;
                if long != self.told[servo] {
                    self.pulse(servo, long);
                }
                servo += 1;
                continue;
            }
            // No shorter than can be shared out by looking every millisecond.
            let cycle = wanted.cycle.max(QUICK);
            let (share, before) = &mut self.shares[i];
            if *before != cycle {
                (*share, *before) = (Share::new(cycle), cycle);
            }
            let on = share.look(passed, wanted.share);
            for (at, number) in SPARE_PINS.into_iter().enumerate() {
                if slot.pins >> number & 1 != 0 {
                    self.set(at, on != (slot.inverted >> number & 1 != 0));
                }
            }
        }
    }

    /// Whether a laser's lid is open, or it is not cooled: those connect their pins to ground
    /// while all is well, so that a wire that has come off is not.
    fn is_open(&self) -> [bool; 2] {
        [LID, COOLING].map(|at| !self.is_laser || !self.is_low(at))
    }
}

/// Connects a pin to a line of the pulses, turned round or not, or has it stand still.
fn connect<'p>(
    pin: interconnect::OutputSignal<'p>,
    signal: OutputSignal,
    goes: Option<bool>,
) -> interconnect::OutputSignal<'p> {
    // What it was connected to before is of no interest.
    signal.disconnect_from(&pin);
    let pin = pin.with_output_inverter(goes == Some(true));
    if goes.is_some() {
        signal.connect_to(&pin);
    }
    pin
}

/// The control wire of a BLTouch, which listens as a model's servo does.
struct ProbePin {
    wire: TxChannel<'static, Blocking>,
    says: Option<PinSays>,
    since: Instant,
    last: Instant,
}

impl ProbePin {
    /// To be called every millisecond or so. The few pulses that it takes to be heard
    /// hold everything up for a millisecond and a half each, which there is time for
    /// with the machine at rest.
    fn tend(&mut self, wanted: Option<PinSays>) {
        if self.says != wanted {
            (self.says, self.since) = (wanted, Instant::now());
        }
        let Some(says) = wanted else { return };
        if self.since.elapsed() > TELL_PIN || self.last.elapsed() < Duration::from_millis(20) {
            return;
        }
        self.last = Instant::now();
        let pulse = PulseCode::new_clamped(Level::High, says.pulse(), Level::Low, 1);
        // One that fails is one of twenty.
        let _ = self.wire.transmit(&[pulse, PulseCode::end_marker()]);
    }
}

/// Makes the controller another machine's. On its own, for the stack that it
/// takes.
#[inline(never)]
fn become_another(controller: &mut Controller<128>, settings: &Settings) -> bool {
    if !Spare::can(&settings.profile) || !controller.become_another(&settings.profile) {
        return false;
    }
    controller.set_names(&settings.names);
    true
}

fn run(parts: MotionParts, link: &'static Link, nothing: &'static Profile) {
    // The scheduler puts the radio's tasks on whichever core is doing less. It is
    // never this one.
    CurrentThreadHandle::get().set_priority(PRIORITY);

    let mut adc = AdcConfig::new();
    let twins = (
        adc.enable_pin(parts.twins.0, Attenuation::_11dB),
        adc.enable_pin(parts.twins.1, Attenuation::_11dB),
    );
    let mut spare = parts.spare;
    let mut powers = Powers {
        shared: {
            let [nozzle, bed] = parts.heaters;
            [
                (off(nozzle), Share::new(SLOW)),
                (off(bed), Share::new(SLOW)),
                (off(parts.fan), Share::new(QUICK)),
                (off(parts.nozzle_fan), Share::new(QUICK)),
            ]
        },
        spare: Spare::new(twins, &mut spare, parts.servos, nothing),
        wanted: Outputs::default(),
        since: Instant::now(),
    };
    let mut warmth = Warmth::new(Sensing::default(), &mut powers.spare);
    let mut enable = Output::new(parts.enable, Level::High, OutputConfig::default());
    let input = |pin| Input::new(pin, InputConfig::default().with_pull(Pull::Up));
    let switches = parts.switches.map(input);
    let mut pin = parts.pin_wire.map(|wire| ProbePin {
        wire,
        says: None,
        since: Instant::now(),
        last: Instant::now(),
    });

    let mut sensors = Sensors {
        nozzle: adc.enable_pin(parts.nozzle_sensor, Attenuation::_11dB),
        bed: adc.enable_pin(parts.bed_sensor, Attenuation::_11dB),
        ground: adc.enable_pin(parts.ground, Attenuation::_11dB),
        half: adc.enable_pin(parts.half, Attenuation::_11dB),
        chip: TemperatureSensor::new(parts.chip_sensor, Default::default()).ok(),
        thermistors: [Thermistor::epcos(); HEATERS],
        ohms: [None; BUTTONS],
        shares: [None; HEATERS],
        pressed: [false; BUTTONS],
        gauge: [None; 2],
        gauges: [None; 2],
        sums: [Some(0.0); HEATERS + 2],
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
        can: parts.can,
        uarts: parts.uarts,
    };
    let ahead = dma_tx_stream_buffer!(CHUNK * AHEAD, CHUNK);
    let beside = Beside::new(parts.beside);
    let mut port = usb::Wire::default();
    let mut ways = Ways {
        driven: Driven::FIRST,
        lights: false,
        can: false,
        serial: [None; 2],
        wide: false,
    };
    let Some((mut pulses, mut wires)) = bus.play(ahead, ways) else {
        return;
    };
    // When the next word of the pulses is on the pins. They are counted by the same crystal as
    // time is.
    let ahead_us = |ways: &Ways| (ways.ahead() * CHUNK) as u64;
    let mut plays = micros() + ahead_us(&ways);

    let delay = |ways: &Ways| (ways.ahead() * CHUNK) as f32 / SLOT_HZ as f32;
    // No machine, and so no heat, until somebody has said what this drives.
    static SPACE: ConstStaticCell<Space<MOVES>> = ConstStaticCell::new(Space::NEW);
    let rooms = SPACE.take().lend().and(owns(), notes());
    let mut controller = Controller::with(rooms, nothing, delay(&ways));
    controller.wake();
    // Whether each switch, a probe that is not Z's, and the filament connects its pin to ground
    // when it is pressed; and whether the probe is Z's switch.
    let mut closes = [true; FIRST_SWITCHES];
    let mut closes_more = [false; MORE_SWITCHES];
    let mut probe_is_z = false;
    // The boards that it has of its own. The memory for them is the other core's.
    let mut boards: Option<Box<Boards>> = None;
    let mut is_cut = false;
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
    let mut said_bed = None;
    // Whether an accelerometer on a board of its own measures.
    let mut shakes = false;

    loop {
        // The machine rests, but its last steps may still be on their way.
        let own = boards.as_deref();
        let wanted = Ways {
            driven: controller.driven(),
            lights: controller.lights(),
            can: own.is_some_and(|boards| boards.rate_of_pins().is_some()),
            serial: [0, 1].map(|wire| Some(own?.serial(wire)?.1)),
            wide: powers.spare.is_wide(controller.driven()),
        };
        if wanted != ways {
            powers.spare.gate(false);
            let since = Instant::now();
            while pulses.available_bytes() < CHUNK * AHEAD && since.elapsed() < STUCK {
                powers.tend();
            }
            // The last few are on their way out of the chip.
            while !pulses.is_done() && since.elapsed() < STUCK {}
            ways = wanted;
            let (_, ahead) = pulses.cancel();
            drop(wires);
            powers.spare.shine(false);
            powers.spare.turn(ways.driven);
            let Some(again) = bus.play(ahead, ways) else {
                // As when the pulses run dry.
                powers.off();
                enable.set_high();
                loop {
                    core::hint::spin_loop();
                }
            };
            (pulses, wires) = again;
            plays = micros() + ahead_us(&ways);
            controller.set_delay(delay(&ways));
            least = least.min(ways.ahead() as u8);
            powers.spare.shine(ways.lights);
            filled = Instant::now();
        }
        // Pulses come first. An empty buffer, or one that nothing leaves any more,
        // has run dry: this core was held up for longer than it lasts, and where
        // the motors are is anybody's guess. Everything stops, and the watchdog
        // restarts the chip.
        if pulses.available_bytes() >= CHUNK * AHEAD || filled.elapsed() > STUCK {
            powers.spare.gate(false);
            powers.off();
            enable.set_high();
            loop {
                core::hint::spin_loop();
            }
        }
        let bytes = CHUNK * ways.width();
        let ready = ways.ahead() - (pulses.available_bytes() / bytes).min(ways.ahead());
        least = least.min(ready as u8);
        if let Some(port) = link.port() {
            // Without one the boards on it do not answer, and the app says so.
            let _ = beside.start(port);
        }
        if let Some(boards) = &mut boards {
            wires.tend(boards);
            if boards.wiring().is_bus_on_usb {
                port.tend_bus(boards, micros());
            } else {
                let wiring = boards.wiring().clone();
                if let Some((i, which)) = wiring.usb()
                    && let Some(board) = boards.board(i)
                {
                    port.tend(board, which, micros());
                }
            }
        }
        while pulses.available_bytes() >= bytes {
            filled = Instant::now();
            let low = [0, 1, 2].map(|i| switches[i].is_low());
            let felt = powers.spare.is_low(PROBE);
            let filament = powers.spare.is_low(FILAMENT);
            let [open, uncooled] = powers.spare.is_open();
            let z = if probe_is_z { felt } else { low[2] };
            let mut inputs = Inputs {
                home: [low[0] == closes[0], low[1] == closes[1], z == closes[2]],
                probe: felt == closes[3],
                no_filament: filament != closes[4],
                wheel: filament,
                open,
                uncooled,
                late: [0.0; 4],
                more: powers.spare.pressed(),
                more_late: [0.0; MORE_MOTORS],
                buttons: {
                    let own = powers.spare.buttons();
                    core::array::from_fn(|i| own[i] || sensors.pressed[i])
                },
                feels: powers.spare.feels(),
                presses: (false, 0.0),
                armed: None,
                shakes,
                weighs: None,
                jumped: None,
                hall: None,
                rounds: None,
                crash: None,
                phased: None,
            };
            if let Some(boards) = &mut boards {
                boards.look(micros(), (closes, &closes_more), probe_is_z, &mut inputs);
                inputs.weighs = boards.weighs(micros());
                inputs.jumped = boards.jumped(micros());
                inputs.rounds = boards.rounds(controller.rounds());
                inputs.crash = boards.crash(micros());
                inputs.phased = boards.is_phased();
            }
            controller.render(&mut words, inputs);
            if let Some(boards) = &mut boards {
                let (fine, steps) = controller.fine();
                let moves = Moves {
                    fine,
                    steps,
                    driven: controller.driven(),
                    counts: controller.counts(),
                    lights: controller.lights(),
                    limp: controller.limp(),
                };
                let when = plays + 1000 * u64::from(controller.is_ahead());
                boards.set_phase(controller.phased());
                boards.play(micros(), when, &words, moves);
            }
            plays += CHUNK as u64;
            powers.spare.gate(controller.may_light());
            let mut done = 0;
            while done < bytes {
                let took = pulses.push_with(|out| {
                    let count = out.len().min(bytes - done);
                    let out = &mut out[..count];
                    if ways.wide {
                        for (at, out) in (done..).zip(out) {
                            *out = (words[at / 2] >> (8 * (at % 2))) as u8;
                        }
                    } else {
                        for (out, word) in out.iter_mut().zip(&words[done..]) {
                            *out = *word as u8;
                        }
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
        if let Some(boards) = &mut boards {
            let now = micros();
            for i in 0..hs_boards::BOARDS {
                if let Some(board) = boards.board(i)
                    && let Some((at, bytes)) = board.piece()
                {
                    link.list(i, at, bytes);
                    board.took();
                }
            }
            link.programs(|i, program| boards.set_program(now, i, program));
            if let Some((salt, print)) = link.say_salt(boards.wants()) {
                boards.made_out(salt, print);
            }
            if let Some((uid, grams)) = link.say_tag(boards.tag()) {
                boards.is_used(uid, grams);
            }
            if let Some((strokes, begun, light)) = link.say_front(boards.front()) {
                link.say_drawn(boards.draw(strokes, begun, light));
            }
            if let Some(samples) = boards.coil() {
                link.say_coil(samples);
            }
            let near = controller.is_seeking();
            boards.tend(now, near, controller.arms(), controller.coil());
            if let Some(got) = boards.want(controller.question()) {
                controller.gets(got);
            }
            shakes = link.shaken(|has_room, tell| {
                let says = boards.shake(now, controller.shakes(), &mut *tell);
                // Until there is they keep it, and count what gets lost.
                if has_room {
                    boards.record(controller.tapes(), tell);
                }
                says
            });
            controller.set_boards(boards.stands());
            controller.set_far(boards.far());
            if let Some((board, fault)) = boards.fault() {
                controller.board_fails(board, fault);
            }
        }
        if let Some(settings) = link.settings() {
            // Only from rest, when every pulse is out and nothing is hot on
            // purpose for a job.
            let status = controller.status();
            let resting = matches!(status.state, State::Idle | State::Stopped(_));
            let answer = if resting && !status.moving && !status.job {
                match become_another(&mut controller, &settings) {
                    true => {
                        let chain = settings.profile.extras.chain();
                        link.say_chain(chain.map_or(0, |(count, _)| count));
                        sensors.thermistors = settings.sensors;
                        (sensors.ohms, sensors.pressed) = (settings.ohms, [false; BUTTONS]);
                        let gauge = settings.profile.more.gauge;
                        sensors.gauge = gauge.map_or([None; 2], |gauge| gauge.pins);
                        closes = settings.closes;
                        closes_more = settings.profile.closes_more();
                        probe_is_z = settings.profile.probe_is_z();
                        // Every spare pin is let go, and gets its new use.
                        let Powers {
                            shared,
                            spare: Spare { twins, servos, .. },
                            since,
                            ..
                        } = powers;
                        powers = Powers {
                            shared,
                            spare: Spare::new(twins, &mut spare, servos, &settings.profile),
                            wanted: Outputs::default(),
                            since,
                        };
                        powers.spare.shine(ways.lights);
                        powers.spare.turn(ways.driven);
                        warmth = Warmth::new(Sensing::new(settings.wires), &mut powers.spare);
                        // Boards that are wired as they were go on as they did.
                        link.boards(&mut boards);
                        controller.set_boards(match &boards {
                            Some(boards) => boards.stands(),
                            None => hs_cnc::Boards::None,
                        });
                        Ok(())
                    }
                    false => Err(Refusal::CannotDo),
                }
            } else {
                Err(Refusal::Busy)
            };
            link.settled(settings);
            link.answer(answer, controller.status());
        }
        if let Some(command) = link.command() {
            let answer = controller.command(command);
            powers.spare.gate(controller.may_light());
            link.answer(answer, controller.status());
        }
        if let Some((place, warm)) = link.back_to(controller.bed_heights()) {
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
        // It is to know that before it works out what a macro comes to.
        if let Some((no, bed, heights)) = controller.bed_measured()
            && said_bed != Some(no)
        {
            said_bed = Some(no);
            link.say_bed(no, &bed, heights);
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
        sensors.tend(&mut powers.spare.twins);
        if core::mem::replace(&mut is_cut, controller.is_cut()) != controller.is_cut()
            && is_cut
            && let Some(boards) = &mut boards
        {
            // There may be a tenth of a second left.
            boards.set(micros(), &Outputs::default(), true);
        }
        if next_look <= Instant::now() {
            next_look += step;
            let ms = started.elapsed().as_millis() as u32;
            let mut readings = sensors.read();
            warmth.wires.read(&mut readings);
            if let Some(boards) = &boards {
                boards.read(micros(), &mut readings);
                for (sensor, air) in boards.airs() {
                    controller.hear_air(sensor, air);
                }
                for (scale, weight) in boards.weights() {
                    controller.hear_scale(scale, weight);
                }
                controller.set_turns(&boards.turns(micros()));
            }
            controller.hear_thickness(match &boards {
                Some(boards) => {
                    let (far, own) = (boards.gauges(micros()), sensors.gauges);
                    [0, 1].map(|i| far[i].or(own[i]))
                }
                None => sensors.gauges,
            });
            let mut wanted = controller.tick(ms, readings);
            if let Some(boards) = &mut boards {
                boards.set(micros(), &wanted, controller.status().holds);
                // What is there is not here, whatever may be connected to these pins.
                boards.leave(&mut wanted);
                while let Some(drive) = controller.drive() {
                    boards.set_drive(&drive);
                }
                if boards.takes().lights {
                    for _ in 0..COLOURS {
                        let Some(colour) = controller.colour(false) else {
                            break;
                        };
                        boards.set_light(&colour);
                    }
                }
            }
            powers.wanted = wanted;
            link.say_colours(|| controller.colour(true));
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
        warmth.tend(&mut powers.spare);
        if let Some(pin) = &mut pin {
            pin.tend(powers.wanted.pin_says);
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
