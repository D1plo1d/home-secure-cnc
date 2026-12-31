// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which boards a printer has of its own, and what is wired to them: read from its
//! `printer.cfg`, by the core with the network.

use crate::behind::{Behinds, Set};
use crate::bosch::Bosch;
use crate::cell::Is;
use crate::eddy::{Drift, Eddy};
use crate::lights::Shines;
use crate::scale::{self, Chip, Filter};
use crate::talk::{How, Measures};
use crate::tmc::{self, Registers};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{
    Config, Does, Kind, Ohms, Order, PRESSED, SWITCHES, Settings, Thermistor, Why, Words, Wrong,
};

/// The most boards. Each has a number on a CAN bus, and memory of its own.
pub const BOARDS: usize = 8;
/// The most that a chain of drivers for one wire has.
const CHAIN: f32 = 8.0;

/// How a board is reached.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// Over a CAN bus, where this is its `canbus_uuid`.
    Can([u8; 6]),
    /// Over this one of two serial wires, 0 or 1, at so many bits a second.
    Serial(u8, u32),
    /// Over USB: one whose serial number has this in it, or the only one.
    Usb(Option<String>),
}

/// A pin of a board.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// Its name there: `PB3`.
    pub name: String,
    /// Klipper's `^` (1) and `~` (-1): a resistor to its supply, or to ground.
    pub pull: i8,
    /// Klipper's `!`.
    pub inverted: bool,
}

/// How what drives a motor is spoken to.
#[derive(Clone, Debug, PartialEq)]
pub enum Wires {
    /// By one wire, on which it answers too, or on another, and by which address.
    Uart {
        /// Where it answers.
        rx: Pin,
        /// Where it is told.
        tx: Pin,
        /// Which of those on the wire it is.
        address: u8,
        /// Pins that connect the wire to this one, where several take turns: high, or low if
        /// that is `inverted`.
        select: Vec<Pin>,
    },
    /// By four.
    Spi {
        /// What picks it out.
        cs: Pin,
        /// What it answers on, what it is told on, and their clock, if the board has to do that
        /// by itself, bit for bit.
        soft: Option<[Pin; 3]>,
        /// Otherwise the board's name for them, if it has several.
        bus: Option<String>,
        /// Bits a second.
        speed: u32,
        /// Which way round its clock goes, and when what is said counts: 0 to 3.
        mode: u8,
        /// How many there are behind each other, and which of them it is, from 1.
        chain: [u8; 2],
    },
}

/// What drives a motor.
#[derive(Clone, Debug, PartialEq)]
pub struct Driver {
    /// How it is spoken to.
    pub wires: Wires,
    /// What it is told.
    pub registers: Registers,
}

/// A motor.
#[derive(Clone, Debug, PartialEq)]
pub struct Motor {
    /// Whose steps it makes: those of X, Y, Z or the filament.
    pub axis: u8,
    /// Which of the machine's it is: those of the four lines first, and then
    /// `Profile::motors`.
    pub number: u8,
    /// Its pins.
    pub step: Pin,
    /// See `step`.
    pub dir: Pin,
    /// What switches it on, if anything does.
    pub enable: Option<Pin>,
    /// What drives it, if it has to be told how.
    pub driver: Option<Driver>,
    /// How long a pulse is, in seconds.
    pub pulse: f32,
}

/// What another pin is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// That.
    pub does: Does,
    /// The pin.
    pub pin: Pin,
    /// How long one round takes in which it is on for a share of the time, in seconds.
    pub cycle: f32,
    /// Whether the board's chip shares that out by itself.
    pub hard: bool,
    /// What a sensor reads.
    pub sensor: Thermistor,
    /// It is a switch that says by its voltage whether it is pressed: between these shares of the supply.
    pub range: Option<[f32; 2]>,
    /// The pin that has to be on for this one to say how fast this fan turns, and off for the other that it says it of.
    pub select: Option<Pin>,
    /// How it is spoken to if that is a chip, which says it in numbers, and what that is told
    /// first.
    pub chip: Option<(Wires, Vec<u8>)>,
    /// The pins that read the most and the least that this one can, and over how many seconds
    /// that is smoothed, if it does not go by its board's supply.
    pub scaled: Option<([Pin; 2], f32)>,
    /// Which of [`hs_cnc::PAIRED`] it is, if it is one, what it is told of how to measure, and how
    /// it is spoken to.
    pub paired: Option<(u8, How, Pair)>,
    /// In which order each light of a chain wants its colours, if they are not all alike.
    pub orders: Vec<Order>,
    /// The chip that a sensor is on, if it is on one.
    pub converter: Option<Converter>,
    /// The button that this is on a wire that several share.
    pub ohms: Option<Ohms>,
    /// Whether it is on if the board stops by itself: a fan that cools what may be hot.
    pub stays: bool,
    /// What a chip's own sensor is known to say: how warm it was, °C, and what share of its supply
    /// that was.
    pub known: [Option<(f32, f32)>; 2],
}

/// An accelerometer, which says how the head shakes, or the bed.
#[derive(Clone, Debug, PartialEq)]
pub struct Accelerometer {
    /// Which of [`hs_cnc::accelerometers`] it is.
    pub which: u8,
    /// Whether it is asked about X, and about Y.
    /// Which of [`hs_cnc::ACCELEROMETERS`] it is.
    pub kind: u8,
    /// How it is spoken to: by four wires, or by two.
    pub wires: Result<Wires, Pair>,
}

/// What says how far a motor has turned.
#[derive(Clone, Debug, PartialEq)]
pub struct Angle {
    /// Which of [`hs_cnc::angles`] it is.
    pub which: u8,
    /// Which of [`hs_cnc::ANGLES`].
    pub kind: u8,
    /// Which motor, if that is said.
    pub motor: Option<u8>,
    /// How often it is asked while it is recorded, in seconds.
    pub every: f32,
    /// How it is spoken to.
    pub wires: Wires,
}

/// A load cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Which of [`hs_cnc::scales`] it is.
    pub which: u8,
    /// What reads it.
    pub chip: Chip,
    /// Samples a second.
    pub hertz: f32,
    /// What the board makes of what it says before it looks whether that is a push.
    pub filter: Filter,
    /// What it counts more for a gram.
    pub per_gram: f32,
    /// How hard the nozzle is pushed, in grams, for the board to stop.
    pub force: f32,
    /// And how hard is too hard.
    pub limit: f32,
    /// From what on that counts, or from what it says at rest each time.
    pub rest: Option<i32>,
    /// For how long that is made out, in seconds.
    pub tare: f32,
    /// What the other channel of an HX717 is for.
    pub second: Option<Second>,
}

/// What Prusa's print heads have beside the load cell, on the same chip: how a magnet stands that filament moves
/// out of the way. Both channels are measured in turn then, unless the nozzle feels something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Second {
    /// What that says with no filament there, and with some, if somebody has found out.
    pub knows: Option<[i32; 2]>,
    /// By how much what the load cell says has to jump while filament is pushed for that to be stuck, and which
    /// way. Zero if nobody is to look.
    pub jump: f32,
}

/// What is told once how much motors get, on boards that have such a thing in place of a screw:
/// an AD5206, or one of Microchip's.
#[derive(Clone, Debug, PartialEq)]
pub struct Pot {
    /// Which of [`hs_cnc::digipots`] it is, if it can be told something else later.
    pub which: Option<u8>,
    /// By four wires, or by two.
    pub wires: Result<Wires, Pair>,
    /// What it is told, one after the other.
    pub says: Vec<Vec<u8>>,
}

/// A chip with more pins: an SX1509.
#[derive(Clone, Debug, PartialEq)]
pub struct Expands {
    /// What comes before the names of its pins, with a colon.
    pub name: String,
    /// How it is spoken to.
    pub pair: Pair,
}

/// A chip that measures the voltage of a sensor, how, and how it is spoken to: an ADS1115 or its
/// kin.
#[derive(Clone, Debug, PartialEq)]
pub struct Converter {
    /// How it is spoken to.
    pub pair: Pair,
    /// How it is told to measure that one.
    pub how: Measures,
}

/// Lights that are told by two wires: `[dotstar]`, `[pca9533]` or `[pca9632]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    /// Which of the machine's things they are.
    pub which: u8,
    /// How they are told.
    pub how: Shines,
    /// How they are spoken to.
    pub wires: Result<Wires, Pair>,
    /// How many there are.
    pub count: u16,
    /// Which of its colours a chip gives each.
    pub orders: Vec<Order>,
}

/// Two wires, on which each has an address.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// Their clock and what is said, if the board has to do that by itself.
    pub soft: Option<[Pin; 2]>,
    /// Otherwise the board's name for them.
    pub bus: Option<String>,
    /// Bits a second.
    pub speed: u32,
    /// Who is meant.
    pub address: u8,
}

/// Klipper's names for them, the addresses that they can have, and the usual one.
const POTS: [(&str, [f32; 2], f32); 5] = [
    ("ad5206", [0.0, 0.0], 0.0),
    ("dac084S085", [0.0, 0.0], 0.0),
    ("mcp4451", [44.0, 47.0], -1.0),
    ("mcp4728", [0.0, 127.0], 96.0),
    ("mcp4018", [0.0, 127.0], 47.0),
];

/// Which of [`KINDS`](crate::tmc::KINDS) can be told currents by a Klipper that does phase stepping: a TMC2130.
const PHASED: usize = 0;

/// A board, and all that is wired to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// What the settings call it.
    pub name: String,
    /// How it is reached.
    pub at: At,
    /// Its motors.
    pub motors: Vec<Motor>,
    /// Everything else.
    pub jobs: Vec<Job>,
    /// Which of its motors feels that X, Y and Z are at their end, if there is no switch. If one
    /// does, those that move it stop by themselves.
    pub stalls: [Option<u8>; 3],
    /// Its accelerometers.
    pub shakes: Vec<Accelerometer>,
    /// What says how far motors have turned.
    pub angles: Vec<Angle>,
    /// Whether those of X and Y stop by themselves if one of them is held up in a print.
    pub crash: bool,
    /// Whether those of X and Y go by currents, if its Klipper can do that: `[phase_stepping]`.
    pub phase: bool,
    /// What says how hard the nozzle is pushed, or how near the bed is.
    pub cell: Option<Is>,
    /// Its other load cells.
    pub balances: Vec<Cell>,
    /// What says how much its motors get.
    pub pots: Vec<Pot>,
    /// Its lights that are not in a chain on one wire.
    pub glows: Vec<Glow>,
    /// Its chips with more pins.
    pub expanders: Vec<Expands>,
    /// Which of its pins are the wires of which bus, for chips that have to be told, as Atmel's:
    /// what is said there, its clock, and what is heard.
    pub sercoms: Vec<(String, [Option<Pin>; 3])>,
    /// Pins that give others a clock, and how often a second.
    pub clocks: Vec<(Pin, f32)>,
    /// What hangs behind it.
    pub behind: Option<Behinds>,
    /// The head of an INDX, on the same wire: the pin that holds it in reset. How much filament a step is, in
    /// millimetres, and whether that goes forwards while its pin is low.
    pub head: Option<(Pin, (f32, bool))>,
    /// Which of [`hs_cnc::accelerometers`] is in that.
    pub head_shakes: Option<u8>,
    /// The pin by which a Smart Effector is told how easily it is to feel the bed.
    pub effector: Option<Pin>,
    /// The display, the knob and what feels a finger at the front of one of Prusa's.
    pub front: Option<crate::front::Fronts>,
}

/// All boards that a printer has of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wiring {
    /// In the order in which the settings have them.
    pub boards: Vec<Board>,
    /// Nothing goes by the pulses of this chip, neither a motor nor a beam:
    /// [`Controller::set_far`](hs_cnc::Controller::set_far).
    pub goes_far: bool,
    /// Which of the first three motors have to turn for X, Y and Z each, as bits:
    /// [`hs_cnc::Profile::pulls`].
    pub pulls: [u8; 3],
    /// Whether the CAN bus is behind an adapter on the USB port, or behind one of the boards that
    /// is one, and not on the pins of the extruder's motor.
    pub is_bus_on_usb: bool,
    /// Whether a Palette 2 is on the USB port.
    pub has_palette: bool,
    /// In which order each light of the chain on this chip's own pin wants its colours, or all
    /// alike.
    pub chain: Vec<Order>,
}

impl From<hs_cnc::Pin<'_>> for Pin {
    fn from(pin: hs_cnc::Pin<'_>) -> Self {
        Self {
            name: pin.name.into(),
            pull: pin.pull,
            inverted: pin.inverted,
        }
    }
}

fn wrong(section: &'static str, key: &'static str, why: Why) -> Wrong {
    Wrong { section, key, why }
}

/// What a motor is called if something is wrong with it, whose steps it makes, and which of the
/// machine's it is.
fn motor(settings: &Settings, section: &str) -> Option<(&'static str, u8, u8)> {
    const ALL: [&str; 20] = [
        "extruder_stepper",
        "manual_stepper",
        "dual_carriage",
        "stepper_x",
        "stepper_y",
        "stepper_z",
        "stepper_a",
        "stepper_bed",
        "stepper_b",
        "stepper_c",
        "stepper_d",
        "stepper_e",
        "stepper_f",
        "stepper_g",
        "stepper_left",
        "stepper_right",
        "stepper_arm",
        "stepper",
        "extruder",
        "",
    ];
    let known = ALL.into_iter().find(|name| section.starts_with(name))?;
    let mark = Words::mark(section.as_bytes());
    let firsts = &settings.profile.firsts;
    if let Some(axis) = firsts.iter().position(|marks| marks[0] == mark) {
        return Some((known, axis as u8, axis as u8));
    }
    let motors = settings.profile.motors.iter().enumerate();
    let (i, axis) = motors
        .filter_map(|(i, motor)| Some((i, motor.as_ref()?)))
        .find_map(|(i, motor)| (motor.marks[0] == mark).then_some((i, motor.line)))?;
    Some((known, axis, (ALL_LINES + i) as u8))
}

/// How many lines every machine has, each with a first motor.
const ALL_LINES: usize = 4;
/// How many there are at most: what a word of pulses has room for.
pub(crate) const LINES: usize = 8;

/// Twelve digits, as Klipper writes them.
fn uuid(text: &str) -> Option<[u8; 6]> {
    let mut out = [0; 6];
    if text.len() != 12 || !text.is_ascii() {
        return None;
    }
    for (i, out) in out.iter_mut().enumerate() {
        *out = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// How a board is reached, from its `canbus_uuid` or its `serial`.
fn at(config: &Config<'_>, name: &str, wire: Option<&str>) -> Result<At, Wrong> {
    let wire = wire.ok_or(wrong("mcu", "canbus_uuid", Why::Missing))?;
    let is_its = |section: &&str| section.strip_prefix("mcu").map(str::trim_start) == Some(name);
    let section = match name {
        "mcu" => Some("mcu"),
        _ => config.sections().find(is_its),
    };
    let serial = |number| -> Result<At, Wrong> {
        let section = section.unwrap_or("mcu");
        let baud = config.number_in(section, "mcu", "baud", 250_000.0, 2400.0..=2_000_000.0)?;
        Ok(At::Serial(number, baud as u32))
    };
    match wire {
        "uart1" => serial(0),
        "uart2" => serial(1),
        "usb" => Ok(At::Usb(None)),
        _ => match wire.strip_prefix("usb:") {
            Some(which) => Ok(At::Usb(Some(which.into()))),
            None => uuid(wire)
                .map(At::Can)
                .ok_or(wrong("mcu", "canbus_uuid", Why::Number)),
        },
    }
}

/// Reads what drives this motor, if it has to be told how.
fn driver(
    config: &Config<'_>,
    (motor, known): (&str, &'static str),
    board: &str,
) -> Result<Option<Driver>, Wrong> {
    let Some((section, at)) = tmc::section(config, motor) else {
        return Ok(None);
    };
    let kind = tmc::KINDS[at];
    let parts = config.number_in(motor, known, "microsteps", 16.0, 1.0..=256.0)? as u32;
    if !parts.is_power_of_two() {
        return Err(wrong(known, "microsteps", Why::Number));
    }
    // One with the same steps as another has what is not said from that.
    let steps = match config.get(motor, "rotation_distance") {
        Some(_) => hs_cnc::steps_per_mm(config, motor, known)?,
        None => hs_cnc::steps_per_mm(config, known, known)?,
    };
    let registers = tmc::read(config, (section, at), parts, steps)?;
    let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
        let Some(text) = config.get(section, key) else {
            return Ok(None);
        };
        match config.pin(text).filter(|pin| pin.board == board) {
            Some(pin) => Ok(Some(pin.into())),
            None => Err(wrong(kind, key, Why::Clash)),
        }
    };
    let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
    let text = config.get(section, "select_pins").unwrap_or("");
    let names = text.split(',').filter(|name| !name.trim().is_empty());
    let select = names.map(|name| {
        let pin = config.pin(name.trim()).filter(|pin| pin.board == board);
        pin.map(Pin::from)
            .ok_or(wrong(kind, "select_pins", Why::Clash))
    });
    let select = select.collect::<Result<Vec<Pin>, Wrong>>()?;
    let wires = match (tmc::wire(at), pin("uart_pin")?) {
        (tmc::Wire::Uart(most) | tmc::Wire::Either(most), Some(rx)) => Wires::Uart {
            tx: pin("tx_pin")?.unwrap_or(rx.clone()),
            rx,
            select,
            address: or("uart_address", 0.0, 0.0..=f32::from(most))? as u8,
        },
        (tmc::Wire::Uart(_), None) => return Err(wrong(kind, "uart_pin", Why::Missing)),
        (tmc::Wire::Short, _) => four(config, (section, kind), &pin, (4e6, 0), [1, 1])?,
        _ => {
            let long = or("chain_length", 1.0, 1.0..=CHAIN)?;
            let chain = [long as u8, or("chain_position", 1.0, 1.0..=long)? as u8];
            four(config, (section, kind), &pin, (4e6, 3), chain)?
        }
    };
    Ok(Some(Driver { wires, registers }))
}

/// Reads how something is spoken to by four wires.
pub(crate) fn four(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    pin: &dyn Fn(&'static str) -> Result<Option<Pin>, Wrong>,
    (speed, mode): (f32, u8),
    chain: [u8; 2],
) -> Result<Wires, Wrong> {
    let needs = |key| pin(key)?.ok_or(wrong(kind, key, Why::Missing));
    let soft = match pin("spi_software_sclk_pin")? {
        None => None,
        Some(clock) => Some([
            needs("spi_software_miso_pin")?,
            needs("spi_software_mosi_pin")?,
            clock,
        ]),
    };
    Ok(Wires::Spi {
        cs: match pin("cs_pin")? {
            None if config.get(section, "sensor_pin").is_some() => needs("sensor_pin")?,
            None if config.get(section, "enable_pin").is_some() => needs("enable_pin")?,
            cs => cs.ok_or(wrong(kind, "cs_pin", Why::Missing))?,
        },
        soft,
        bus: config.get(section, "spi_bus").map(Into::into),
        speed: config.number_in(section, kind, "spi_speed", speed, 1e5..=2e7)? as u32,
        mode,
        chain,
    })
}

/// Reads how something is spoken to by two wires, the usual address of which and how many bits a
/// second are these.
fn two(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    pin: &dyn Fn(&'static str) -> Result<Option<Pin>, Wrong>,
    (address, speed): (u8, f32),
) -> Result<Pair, Wrong> {
    let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
    Ok(Pair {
        address: or("i2c_address", address.into(), 0.0..=127.0)? as u8,
        speed: or("i2c_speed", speed, 1e5..=1e6)? as u32,
        bus: config.get(section, "i2c_bus").map(Into::into),
        soft: match pin("i2c_software_scl_pin")? {
            None => None,
            Some(clock) => {
                let key = "i2c_software_sda_pin";
                Some([clock, pin(key)?.ok_or(wrong(kind, key, Why::Missing))?])
            }
        },
    })
}

/// Which of the machine's load cells one is.
fn scale_number(config: &Config<'_>, section: &str) -> u8 {
    let at = hs_cnc::scales(config).position(|name| name == section);
    at.unwrap_or(0) as u8
}

/// What reads a load cell, which board that is on, and how often a second.
fn scale_of<'a>(
    config: &Config<'a>,
    (section, kind): (&str, &'static str),
) -> Result<(&'a str, Chip, f32), Wrong> {
    let key = hs_cnc::scale_pin(config, section);
    let text = config
        .get(section, key)
        .ok_or(wrong(kind, key, Why::Missing))?;
    let pin = config.pin(text).ok_or(wrong(kind, key, Why::Unsupported))?;
    let pins = pins_of(config, (section, kind), pin.board);
    let (chip, hertz) = scale::read(config, (section, kind), &pins)?;
    Ok((pin.board, chip, hertz))
}

/// The pins that the settings of something name that is on this board.
fn pins_of(
    config: &Config<'_>,
    (section, kind): (&str, &'static str),
    board: &str,
) -> impl Fn(&'static str) -> Result<Option<Pin>, Wrong> {
    move |key| match config.get(section, key) {
        None => Ok(None),
        Some(text) => match config.pin(text).filter(|pin| pin.board == board) {
            Some(pin) => Ok(Some(pin.into())),
            None => Err(wrong(kind, key, Why::Clash)),
        },
    }
}

/// What a MAX31856 has to know: how it measures, of how many it takes the average and which kind
/// of thermocouple it has, and that one that is off, or has a wire at a supply, is wrong.
fn chip_31856(config: &Config<'_>, section: &str, kind: &'static str) -> Result<Vec<u8>, Wrong> {
    const KINDS: [&str; 8] = ["B", "E", "J", "K", "N", "R", "S", "T"];
    let is = config.get(section, "tc_type").unwrap_or("K");
    let is = KINDS
        .iter()
        .position(|known| is.eq_ignore_ascii_case(known));
    let is = is.ok_or(wrong(kind, "tc_type", Why::Unsupported))? as u8;
    let count = config.number_in(section, kind, "tc_averaging_count", 1.0, 1.0..=16.0)?;
    let average = [
        (1.0, 0x00),
        (2.0, 0x10),
        (4.0, 0x20),
        (8.0, 0x30),
        (16.0, 0x70),
    ];
    let average = average.into_iter().find(|(known, _)| *known == count);
    let (_, average) = average.ok_or(wrong(kind, "tc_averaging_count", Why::Number))?;
    let filter = u8::from(config.is_yes(section, "tc_use_50Hz_filter"));
    Ok(Vec::from([0x80, 0x80 | filter, average | is, 0x03]))
}

/// What becomes of how fast a coil swings as it gets warmer, if somebody has found that out:
/// Klipper's `[temperature_probe]` of the same name.
fn drift(config: &Config<'_>, coil: &str) -> Result<Option<Drift>, Wrong> {
    const S: &str = "temperature_probe";
    let own = coil.split_once(' ').map_or("", |(_, own)| own.trim());
    let is_it = |name: &&str| hs_cnc::is_extra(name) == Some((S, own));
    let Some(section) = config.sections().find(is_it) else {
        return Ok(None);
    };
    let warm = config.number_in(section, S, "calibration_temp", 0.0, -50.0..=300.0)?;
    let no = wrong(S, "drift_calibration", Why::Number);
    let numbers = config.pieces(section, "drift_calibration");
    let numbers: Result<Vec<f64>, _> = numbers.map(str::parse).collect();
    let numbers = numbers.map_err(|_| no)?;
    let (curves, rest) = numbers.as_chunks::<3>();
    if !rest.is_empty() {
        return Err(no);
    }
    // Without either of them nobody knows what to make of it.
    if curves.is_empty() || warm < 1e-6 {
        return Ok(None);
    }
    let sensor = hs_cnc::sensor_of(config, section, S)? as u8;
    Ok(Some(Drift::new(sensor, warm.into(), curves.to_vec())))
}

impl Wiring {
    /// The one that is on the USB port itself, and what its serial number has to have in it.
    pub fn usb(&self) -> Option<(usize, Option<&str>)> {
        let mut boards = self.boards.iter().enumerate();
        boards.find_map(|(i, board)| match &board.at {
            At::Usb(which) => Some((i, which.as_deref())),
            _ => None,
        })
    }

    /// Whether any of it needs the USB port, which a camera cannot have then.
    pub fn needs_usb(&self) -> bool {
        self.is_bus_on_usb && !self.boards.is_empty() || self.usb().is_some() || self.has_palette
    }

    /// Reads a `printer.cfg`: the machine that it is, and what is wired to boards of its own.
    /// [`Settings::read_to`] has more of how.
    pub fn read<'o>(
        text: &str,
        out: &'o mut Option<Settings>,
    ) -> Result<(&'o mut Settings, Self), Wrong> {
        let found = core::cell::RefCell::new(Vec::new());
        let settings = Settings::read_pins(text, out, &|does, pin| {
            found.borrow_mut().push((
                does,
                String::from(pin.board),
                Pin::from(pin),
                (pin.cycle, pin.hard, pin.range),
            ));
        })?;
        let config = Config::new(text);
        let mut boards = Vec::new();
        for (name, wire) in config.boards() {
            if boards.len() >= BOARDS {
                return Err(wrong("mcu", "canbus_uuid", Why::Unsupported));
            }
            boards.push(Board {
                name: name.into(),
                at: at(&config, name, wire)?,
                motors: Vec::new(),
                jobs: Vec::new(),
                stalls: [None; 3],
                shakes: Vec::new(),
                angles: Vec::new(),
                crash: false,
                phase: false,
                cell: None,
                balances: Vec::new(),
                pots: Vec::new(),
                glows: Vec::new(),
                expanders: Vec::new(),
                sercoms: Vec::new(),
                clocks: Vec::new(),
                behind: None,
                head: None,
                head_shakes: None,
                effector: None,
                front: None,
            });
        }
        let mut wiring = Self {
            boards,
            goes_far: false,
            pulls: [0, 1, 2].map(|i| settings.profile.pulls(i)),
            chain: Vec::new(),
            has_palette: false,
            is_bus_on_usb: match config.get("home_secure", "canbus") {
                None | Some("pins") => false,
                Some("usb") => true,
                Some(_) => return Err(wrong("home_secure", "canbus", Why::Unsupported)),
            },
        };
        wiring.has_palette = config.get("palette2", "serial").is_some();
        // Two at one place are one too many.
        for (i, board) in wiring.boards.iter().enumerate() {
            if wiring.boards[..i].iter().any(|other| other.at == board.at) {
                return Err(wrong("mcu", "serial", Why::Clash));
            }
        }
        // There is one USB port, and nothing here to share it out.
        let on_usb = wiring.boards.iter();
        let on_usb = on_usb
            .filter(|board| matches!(board.at, At::Usb(_)))
            .count();
        if on_usb + usize::from(wiring.is_bus_on_usb) > 1 {
            return Err(wrong("mcu", "serial", Why::Unsupported));
        }
        if on_usb + usize::from(wiring.is_bus_on_usb && !wiring.boards.is_empty()) > 0
            && wiring.has_palette
        {
            return Err(wrong("palette2", "serial", Why::Clash));
        }
        wiring.add_motors(&config, settings)?;
        for (does, board, pin, how) in found.into_inner() {
            wiring.add(settings, does, &board, pin, how);
        }
        wiring.add_cell(&config, settings)?;
        wiring.add_balances(&config)?;
        wiring.add_stalls(&config, settings)?;
        wiring.add_shakes(&config)?;
        wiring.add_angles(&config, settings)?;
        wiring.add_chips(&config)?;
        wiring.add_paired(&config)?;
        wiring.add_pots(&config)?;
        let effector = config.get("smart_effector", "control_pin");
        if let Some(pin) = effector.and_then(|pin| config.pin(pin)) {
            let mut boards = wiring.boards.iter_mut();
            if let Some(board) = boards.find(|board| board.name == pin.board) {
                board.effector = Some(pin.into());
            }
        }
        wiring.add_lights(&config)?;
        wiring.add_expanders(&config)?;
        wiring.add_sercoms(&config)?;
        wiring.add_clocks(&config)?;
        wiring.add_converters(&config)?;
        wiring.check_chips(&config)?;
        wiring.add_scales(&config)?;
        wiring.add_known(&config)?;
        wiring.add_behind(&config)?;
        wiring.add_front(&config)?;
        // The wires to them are where the motors would be that are on them.
        let motors = wiring.takes().motors;
        for board in &wiring.boards {
            let needs = match board.at {
                At::Can(_) if wiring.is_bus_on_usb => continue,
                At::Can(_) => 3,
                At::Serial(wire, _) => usize::from(wire),
                At::Usb(_) => continue,
            };
            // Nothing is wired to the pins of a motor that it does not have.
            let is_free = match needs {
                3 => settings.profile.more.headless,
                _ => settings.profile.more.still,
            };
            if !motors[needs] && !is_free {
                let key = if needs == 3 { "canbus_uuid" } else { "serial" };
                return Err(wrong("mcu", key, Why::Clash));
            }
        }
        let tools = &settings.profile.tools;
        let more = &settings.profile.more;
        let lines = match tools.has(Kind::Printer) {
            _ if more.still => 0,
            true if !more.headless => 4,
            _ => 3,
        };
        let more = settings.profile.engine.machine.more.iter();
        let more = more.zip(&motors[ALL_LINES..]);
        let far = more.fold(true, |all, (line, there)| all && (line.is_none() || *there));
        wiring.goes_far =
            !tools.has(Kind::Laser) && far && motors[..lines].iter().all(|there| *there);
        // One with nothing on it needs no looking after.
        wiring.boards.retain(|board| {
            !board.motors.is_empty()
                || !board.jobs.is_empty()
                || !board.shakes.is_empty()
                || !board.angles.is_empty()
                || !board.glows.is_empty()
        });
        Ok((settings, wiring))
    }

    fn add_motors(&mut self, config: &Config<'_>, settings: &Settings) -> Result<(), Wrong> {
        for section in config.sections() {
            let Some((known, axis, number)) = motor(settings, section) else {
                continue;
            };
            let Some(step) = config
                .get(section, "step_pin")
                .and_then(|pin| config.pin(pin))
            else {
                continue;
            };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                let Some(text) = config.get(section, key) else {
                    return Ok(None);
                };
                let pin = config.pin(text).filter(|pin| pin.board == step.board);
                pin.map(|pin| Some(pin.into()))
                    .ok_or(wrong(known, key, Why::Clash))
            };
            let dir = pin("dir_pin")?.ok_or(wrong(known, "dir_pin", Why::Missing))?;
            let driver = driver(config, (section, known), step.board)?;
            // Those that are told what to do take a short one, and others may not.
            let usual = if driver.is_some() { 1e-7 } else { 2e-6 };
            let new = Motor {
                axis,
                number,
                step: step.into(),
                dir,
                enable: pin("enable_pin")?,
                driver,
                pulse: config.number_in(
                    section,
                    known,
                    "step_pulse_duration",
                    usual,
                    0.0..=1e-3,
                )?,
            };
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == step.board) {
                board.motors.push(new);
            }
        }
        // All that make the same steps have to be there, or none.
        for section in config.sections() {
            let Some((known, axis, _)) = motor(settings, section) else {
                continue;
            };
            let mut motors = self.boards.iter().flat_map(|board| &board.motors);
            let is_here = config
                .get(section, "step_pin")
                .is_some_and(|pin| config.pin(pin).is_some());
            if motors.any(|motor| motor.axis == axis) && !is_here {
                return Err(wrong(known, "step_pin", Why::Clash));
            }
        }
        Ok(())
    }

    fn add(
        &mut self,
        settings: &Settings,
        does: Does,
        board: &str,
        pin: Pin,
        (cycle, hard, range): (Option<f32>, bool, Option<[f32; 2]>),
    ) {
        let usual = match does {
            Does::Heats(_) => 0.1,
            // Fifty times a second, as models' servos are told.
            Does::ProbePin => 0.02,
            Does::Slot { at, .. } => {
                let slot = settings.profile.extras.slots[usize::from(at)];
                slot.map_or(0.01, |slot| slot.cycle as f32 * 1e-6)
            }
            _ => 0.01,
        };
        let sensor = match does {
            Does::Reads(at, _) => settings.sensors[usize::from(at)],
            _ => Thermistor::epcos(),
        };
        const FIRST: usize = hs_cnc::FIRST_SWITCHES + hs_cnc::MORE_MOTORS;
        let ohms = match does {
            Does::Feels(at) => usize::from(at).checked_sub(FIRST),
            _ => None,
        };
        let ohms = ohms.and_then(|button| *settings.ohms.get(button)?);
        if let Some(board) = self.boards.iter_mut().find(|it| it.name == board) {
            if let Does::Selects(fan) = does {
                // It comes right after the pin that it is for.
                let is_it = |job: &&mut Job| matches!(job.does, Does::Turns(of, _) if of == fan);
                if let Some(job) = board.jobs.iter_mut().find(is_it) {
                    job.select = Some(pin);
                }
                return;
            }
            let stopped = |fan: &hs_cnc::FanConfig, usual| fan.stopped.map_or(usual, |to| to > 0.5);
            let stays = match does {
                Does::Fan => stopped(&settings.profile.fan, false),
                Does::NozzleFan => stopped(&settings.profile.nozzle_fan.fan, true),
                Does::Slot { stays, .. } => stays,
                _ => false,
            };
            board.jobs.push(Job {
                stays,
                known: [None; 2],
                range: range.filter(|_| matches!(does, Does::Feels(_))),
                select: None,
                does,
                pin,
                cycle: cycle.unwrap_or(usual),
                hard,
                sensor,
                chip: None,
                scaled: None,
                paired: None,
                orders: Vec::new(),
                converter: None,
                ohms,
            });
        }
    }

    /// What somebody has measured of the sensors in the boards' own chips: `sensor_temperature1`.
    fn add_known(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "temperature_sensor";
        let is_it = |section: &&str| config.get(section, "sensor_type") == Some("temperature_mcu");
        for section in config.sections().filter(is_it) {
            let mut known = [None; 2];
            let keys = [
                ("sensor_temperature1", "sensor_adc1"),
                ("sensor_temperature2", "sensor_adc2"),
            ];
            for (to, (warm, share)) in known.iter_mut().zip(keys) {
                if config.get(section, warm).is_none() {
                    break;
                }
                if config.get(section, share).is_none() {
                    return Err(wrong(KIND, share, Why::Missing));
                }
                *to = Some((
                    config.number_in(section, KIND, warm, 0.0, -300.0..=1000.0)?,
                    config.number_in(section, KIND, share, 0.0, 0.0..=1.0)?,
                ));
            }
            let Ok(at) = hs_cnc::sensor_of(config, section, KIND) else {
                continue;
            };
            let mut jobs = self.boards.iter_mut().flat_map(|board| &mut board.jobs);
            let is_it =
                |job: &&mut Job| matches!(job.does, Does::Warms(is, _) if usize::from(is) == at);
            if let Some(job) = jobs.find(is_it) {
                job.known = known;
            }
        }
        Ok(())
    }

    /// Finds the sensors that go by what two other pins read: `[adc_scaled]`.
    fn add_scales(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "adc_scaled";
        for section in config.sections() {
            let pin = config.get(section, "sensor_pin");
            let by = pin.and_then(|pin| pin.split_once(':')).map(|(by, _)| by);
            let by = by.and_then(|by| config.scaled(by));
            let (Some(by), Some(pin)) = (by, pin.and_then(|pin| config.pin(pin))) else {
                continue;
            };
            let mut jobs = self.boards.iter_mut();
            let board = jobs.find(|board| board.name == pin.board);
            let mut jobs = board.into_iter().flat_map(|board| &mut board.jobs);
            let is_it =
                |job: &&mut Job| job.pin.name == pin.name && matches!(job.does, Does::Reads(..));
            let Some(job) = jobs.find(is_it) else {
                continue;
            };
            let on = |key: &'static str| {
                let missing = wrong(KIND, key, Why::Missing);
                let text = config.get(by, key).ok_or(missing)?;
                let on = config.pin(text).filter(|on| on.board == pin.board);
                on.map(Pin::from).ok_or(wrong(KIND, key, Why::Clash))
            };
            let smooth = config.number_in(by, KIND, "smooth_time", 2.0, 0.001..=1e6)?;
            job.scaled = Some(([on("vref_pin")?, on("vssa_pin")?], smooth));
        }
        Ok(())
    }

    /// Finds how the chips are spoken to that say how warm it is.
    fn add_paired(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        for section in config.sections() {
            let Some((kind, _)) = hs_cnc::is_extra(section) else {
                continue;
            };
            let named = config.get(section, "sensor_type");
            let which = hs_cnc::PAIRED.iter().position(|it| Some(*it) == named);
            let name = config.get(section, "i2c_mcu").unwrap_or("mcu").trim();
            let mut boards = self.boards.iter_mut();
            let board = boards.find(|board| board.name == name);
            let (Some(which), Some(board)) = (which, board) else {
                continue;
            };
            // They come in the order in which they are written down.
            let mut jobs = board.jobs.iter_mut();
            let is_it = |job: &&mut Job| {
                matches!(job.does, Does::Speaks(..))
                    && job.paired.is_none()
                    && !job.pin.name.contains(':')
            };
            let Some(job) = jobs.find(is_it) else {
                continue;
            };
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == name) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong(kind, key, Why::Clash)),
                    },
                }
            };
            let usual = match hs_cnc::PAIRED[which] {
                "BME280" => 0x76,
                "SHT3X" => 0x44,
                "LM75" => 0x48,
                "AHT10" | "AHT1X" | "AHT2X" | "AHT3X" => 0x38,
                "SGP40" => 0x59,
                _ => 0x40,
            };
            let or = |key, usual, most| config.number_in(section, kind, key, usual, 0.0..=most);
            let how = match hs_cnc::PAIRED[which] {
                "BME280" => How::Bosch(Bosch {
                    temp: or("bme280_oversample_temp", 2.0, 5.0)? as u8,
                    damp: or("bme280_oversample_hum", 2.0, 5.0)? as u8,
                    press: or("bme280_oversample_pressure", 2.0, 5.0)? as u8,
                    filter: or("bme280_iir_filter", 1.0, 7.0)? as u8,
                    heats: [
                        or("bme280_gas_target_temp", 320.0, 400.0)? as u16,
                        or("bme280_gas_heat_duration", 150.0, 4032.0)? as u16,
                    ],
                }),
                "SGP40" => {
                    let mut which = [None; 2];
                    let keys = ["sgp40_ref_temp_sensor", "sgp40_ref_humidity_sensor"];
                    for (which, key) in which.iter_mut().zip(keys) {
                        let Some(named) = config.get(section, key) else {
                            continue;
                        };
                        // Such a chip can be called by its kind too.
                        let is_it = |other: &&str| {
                            let of =
                                |name: &str| name.split_ascii_whitespace().last().map(str::len);
                            *other == named
                                || hs_cnc::is_extra(named).is_none()
                                    && of(other).map(|n| &other[other.len() - n..])
                                        == of(named).map(|n| &named[named.len() - n..])
                                    && config.get(other, "sensor_type").is_some()
                        };
                        let other = config.extras().find(is_it);
                        let other = other.ok_or(wrong(kind, key, Why::Missing))?;
                        // The same board has to know what it says.
                        let at = config
                            .get(other, "sensor_pin")
                            .and_then(|pin| config.pin(pin));
                        let at = match at {
                            Some(pin) => pin.board,
                            None => config.get(other, "i2c_mcu").unwrap_or("mcu").trim(),
                        };
                        if at != name {
                            return Err(wrong(kind, key, Why::Unsupported));
                        }
                        *which = Some(hs_cnc::sensor_of(config, other, kind)? as u8);
                    }
                    How::Air(which)
                }
                _ => How::Usual,
            };
            let pair = two(config, (section, kind), &pin, (usual, 1e5))?;
            job.paired = Some((which as u8, how, pair));
        }
        Ok(())
    }

    /// Finds what says how much motors get. What is on this chip's own pins is left out: it has
    /// no motors that would need it.
    fn add_pots(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        for section in config.sections() {
            let kind = section.split_once(' ').map_or("", |(kind, _)| kind);
            let Some((kind, ends, usual)) = POTS.into_iter().find(|(known, ..)| *known == kind)
            else {
                continue;
            };
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            let name = match kind {
                "ad5206" | "dac084S085" => on("enable_pin").map(|pin| pin.board),
                _ => Some(config.get(section, "i2c_mcu").unwrap_or("mcu").trim()),
            };
            let mut boards = self.boards.iter_mut();
            let Some(board) = name.and_then(|name| boards.find(|board| board.name == name)) else {
                continue;
            };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == board.name) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong(kind, key, Why::Clash)),
                    },
                }
            };
            let or = |key, usual, range| config.number_in(section, kind, key, usual, range);
            let scale = or("scale", 1.0, f32::MIN_POSITIVE..=1e9)?;
            // So much of `most`, if it says anything of that.
            let is = |key: &'static str, most: f32| -> Result<Option<u16>, Wrong> {
                let Some(_) = config.get(section, key) else {
                    return Ok(None);
                };
                let share = or(key, 0.0, 0.0..=scale)? / scale;
                Ok(Some((share * most + 0.5) as u16))
            };
            let mut says: Vec<Vec<u8>> = Vec::new();
            match kind {
                "ad5206" => {
                    const KEYS: [&str; 6] = [
                        "channel_1",
                        "channel_2",
                        "channel_3",
                        "channel_4",
                        "channel_5",
                        "channel_6",
                    ];
                    for (i, key) in KEYS.into_iter().enumerate() {
                        // Klipper's sum comes to one more than there is.
                        let to = is(key, 256.0)?.map(|to| to.min(255) as u8);
                        says.extend(to.map(|to| Vec::from([i as u8, to])));
                    }
                }
                "dac084S085" => {
                    let keys = ["channel_A", "channel_B", "channel_C", "channel_D"];
                    for (i, key) in keys.into_iter().enumerate() {
                        if config.get(section, key).is_some() {
                            let to = (or(key, 0.0, 0.0..=scale)? * 255.0 / scale) as u8;
                            says.push(Vec::from([(i as u8) << 6 | 0x10 | to >> 4, to << 4]));
                        }
                    }
                }
                "mcp4451" => {
                    // All of its parts are connected.
                    says.extend([Vec::from([0x40, 0xff]), Vec::from([0xa0, 0xff])]);
                    let keys = [
                        ("wiper_0", 0),
                        ("wiper_1", 1),
                        ("wiper_2", 6),
                        ("wiper_3", 7),
                    ];
                    for (key, at) in keys {
                        let to = is(key, 255.0)?;
                        says.extend(to.map(|to| Vec::from([at << 4, to as u8])));
                    }
                }
                "mcp4728" => {
                    let keys = ["channel_a", "channel_b", "channel_c", "channel_d"];
                    for (i, key) in keys.into_iter().enumerate() {
                        let to = is(key, 4095.0)?.map(u16::to_be_bytes);
                        let say = |[a, b]: [u8; 2]| Vec::from([0x40 | (i as u8) << 1, a | 0x80, b]);
                        says.extend(to.map(say));
                    }
                }
                _ => {
                    let to = is("wiper", 127.0)?.ok_or(wrong(kind, "wiper", Why::Missing))?;
                    says.push(Vec::from([to as u8]));
                }
            }
            let wires = if ends == [0.0; 2] {
                let how = if kind == "ad5206" { (2e7, 0) } else { (1e7, 1) };
                Ok(four(config, (section, kind), &pin, how, [1, 1])?)
            } else {
                let [least, most] = ends;
                if usual < 0.0 && config.get(section, "i2c_address").is_none() {
                    return Err(wrong(kind, "i2c_address", Why::Missing));
                }
                or("i2c_address", usual.max(least), least..=most)?;
                Err(two(config, (section, kind), &pin, (usual as u8, 1e5))?)
            };
            let which = hs_cnc::digipots(config).position(|it| it == section);
            let which = which.map(|which| which as u8);
            board.pots.push(Pot { which, wires, says });
        }
        Ok(())
    }

    /// `[samd_sercom]`.
    fn add_sercoms(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "samd_sercom";
        let all = config
            .sections()
            .filter(|section| section.split_ascii_whitespace().next() == Some(KIND));
        for section in all {
            let missing = |key| wrong(KIND, key, Why::Missing);
            let sercom = config.get(section, "sercom").ok_or(missing("sercom"))?;
            let tx = config.get(section, "tx_pin").ok_or(missing("tx_pin"))?;
            let Some(on) = config.pin(tx) else { continue };
            let pin = pins_of(config, (section, KIND), on.board);
            let clock = pin("clk_pin")?.ok_or(missing("clk_pin"))?;
            let pins = [pin("tx_pin")?, Some(clock), pin("rx_pin")?];
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == on.board) {
                board.sercoms.push((sercom.into(), pins));
            }
        }
        Ok(())
    }

    /// `[static_pwm_clock]`.
    fn add_clocks(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "static_pwm_clock";
        let all = config
            .sections()
            .filter(|section| section.split_ascii_whitespace().next() == Some(KIND));
        for section in all {
            let pin = config.get(section, "pin");
            let pin = pin.ok_or(wrong(KIND, "pin", Why::Missing))?;
            let hertz = config.number_in(section, KIND, "frequency", 100.0, 3.34..=5.2e8)?;
            let on = config
                .pin(pin)
                .ok_or(wrong(KIND, "pin", Why::Unsupported))?;
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == on.board) {
                board.clocks.push((on.into(), hertz));
            }
        }
        Ok(())
    }

    /// Finds how the chips are spoken to that have more pins, if anything is on them.
    fn add_expanders(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "sx1509";
        for board in &mut self.boards {
            for section in config.sections() {
                let Some((KIND, name)) = section.split_once(' ') else {
                    continue;
                };
                let name = alloc::format!("sx1509_{}:", name.trim());
                let on_it = |job: &Job| job.pin.name.starts_with(&name);
                if !board.jobs.iter().any(on_it) {
                    continue;
                }
                let pin = pins_of(config, (section, KIND), &board.name);
                let pair = two(config, (section, KIND), &pin, (62, 4e5))?;
                board.expanders.push(Expands { name, pair });
            }
        }
        // Without its own way to share out the time a pin of it can only be on or off.
        for section in config.extras() {
            let kind = hs_cnc::is_extra(section).map_or("", |(kind, _)| kind);
            let only = kind == "output_pin" && !config.is_yes(section, "pwm");
            for key in ["pin", "red_pin", "green_pin", "blue_pin", "white_pin"] {
                let pin = config.get(section, key).and_then(|pin| config.pin(pin));
                let is_it = pin.is_some_and(|pin| pin.name.starts_with("sx1509_"));
                if is_it && !only && !config.is_yes(section, "hardware_pwm") {
                    return Err(wrong(kind, "hardware_pwm", Why::Missing));
                }
            }
        }
        Ok(())
    }

    /// Finds how the chips are spoken to that measure the voltage of a sensor.
    fn add_converters(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const KIND: &str = "ads1x1x";
        const PINS: [&str; 8] = [
            "DIFF01", "DIFF03", "DIFF13", "DIFF23", "AIN0", "AIN1", "AIN2", "AIN3",
        ];
        const MOST: [(&str, f32); 6] = [
            ("6.144V", 6.144),
            ("4.096V", 4.096),
            ("2.048V", 2.048),
            ("1.024V", 1.024),
            ("0.512V", 0.512),
            ("0.256V", 0.256),
        ];
        for board in &mut self.boards {
            for section in config.sections() {
                let Some((KIND, name)) = section.split_once(' ') else {
                    continue;
                };
                let name = alloc::format!("{}:", name.trim());
                let mut own = board.jobs.iter_mut();
                let own = own.by_ref().filter(|job| {
                    matches!(job.does, Does::Reads(..)) && job.pin.name.starts_with(&name)
                });
                let own: Vec<&mut Job> = own.collect();
                if own.is_empty() {
                    continue;
                }
                let is_short = match config.get(section, "chip") {
                    Some("ADS1013" | "ADS1014" | "ADS1015") => true,
                    Some("ADS1113" | "ADS1114" | "ADS1115") => false,
                    Some(_) => return Err(wrong(KIND, "chip", Why::Unsupported)),
                    None => return Err(wrong(KIND, "chip", Why::Missing)),
                };
                let usual = match config.get(section, "address_pin") {
                    None | Some("GND") => 0x48,
                    Some("VCC") => 0x49,
                    Some("SDA") => 0x4a,
                    Some("SCL") => 0x4b,
                    Some(_) => return Err(wrong(KIND, "address_pin", Why::Unsupported)),
                };
                let gain = config.get(section, "pga").unwrap_or("4.096V");
                let gain = MOST.iter().position(|(known, _)| *known == gain);
                let gain = gain.ok_or(wrong(KIND, "pga", Why::Unsupported))?;
                let supply = config.number_in(section, KIND, "adc_voltage", 3.3, 0.1..=100.0)?;
                let pin = pins_of(config, (section, KIND), &board.name);
                let pair = two(config, (section, KIND), &pin, (usual, 1e5))?;
                let count = own.len() as u8;
                for (i, job) in own.into_iter().enumerate() {
                    let which = &job.pin.name[name.len()..];
                    let which = PINS.iter().position(|known| *known == which);
                    let which = which.ok_or(wrong(KIND, "sensor_pin", Why::Unsupported))?;
                    // One measurement, 128 of which it could do in a second.
                    let speed = if is_short { 0x0000 } else { 0x0080 };
                    let whole = if is_short { 2047.0 } else { 32767.0 };
                    job.converter = Some(Converter {
                        pair: pair.clone(),
                        how: Measures {
                            how: 0x8103 | (which as u16) << 12 | (gain as u16) << 9 | speed,
                            share: MOST[gain].1 / supply / whole,
                            is_short,
                            turn: [i as u8, count],
                        },
                    });
                }
            }
        }
        Ok(())
    }

    /// Nothing else can be on such chips.
    fn check_chips(&self, config: &Config<'_>) -> Result<(), Wrong> {
        for board in &self.boards {
            let motors = board.motors.iter();
            let steps = motors.flat_map(|m| [Some(&m.step), Some(&m.dir), m.enable.as_ref()]);
            if steps.flatten().any(|pin| pin.name.contains(':')) {
                return Err(wrong("sx1509", "step_pin", Why::Unsupported));
            }
            for job in &board.jobs {
                let Some((chip, _)) = job.pin.name.split_once(':') else {
                    continue;
                };
                let can = match job.does {
                    Does::Slot { heats: false, .. } if chip.starts_with("sx1509_") => true,
                    Does::Reads(..) => job.converter.is_some(),
                    // What hangs behind a board: `add_behind` sees to those.
                    _ => hs_cnc::BEHIND.contains(&chip),
                };
                if !can {
                    let kind = match config.chip(chip) {
                        Some(section) if section.starts_with("ads1x1x") => "ads1x1x",
                        _ => "sx1509",
                    };
                    return Err(wrong(kind, "pin", Why::Unsupported));
                }
            }
        }
        Ok(())
    }

    /// Finds the lights that are told by two wires, and in which order those in a chain on one want
    /// their colours.
    fn add_lights(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        for (i, section) in config.extras().enumerate() {
            let Some((kind, _)) = hs_cnc::is_extra(section) else {
                continue;
            };
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            if kind == "neopixel" && on("pin").is_none() {
                let count = config.number_in(section, kind, "chain_count", 1.0, 1.0..=300.0)?;
                let orders = (0..count as usize).filter_map(|k| config.order(section, k));
                self.chain = orders.collect();
                continue;
            }
            if kind == "neopixel" {
                let mut jobs = self.boards.iter_mut().flat_map(|board| &mut board.jobs);
                let is_it = |job: &&mut Job| matches!(job.does, Does::Chain(which, ..) if usize::from(which) == i);
                if let Some(job) = jobs.find(is_it)
                    && let Does::Chain(_, count, _) = job.does
                {
                    let orders = (0..count.into()).filter_map(|k| config.order(section, k));
                    job.orders = orders.collect();
                }
                continue;
            }
            let how = match kind {
                "dotstar" => Shines::Dots,
                "pca9533" => Shines::Pca9533,
                "pca9632" => Shines::Pca9632,
                _ => continue,
            };
            let name = match how {
                Shines::Dots => on("data_pin").map(|pin| pin.board),
                _ => Some(config.get(section, "i2c_mcu").unwrap_or("mcu").trim()),
            };
            let mut boards = self.boards.iter_mut();
            let Some(board) = name.and_then(|name| boards.find(|board| board.name == name)) else {
                continue;
            };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == board.name) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong(kind, key, Why::Clash)),
                    },
                }
            };
            let wires = match how {
                Shines::Dots => {
                    let needs = |key| pin(key)?.ok_or(wrong(kind, key, Why::Missing));
                    let (data, clock) = (needs("data_pin")?, needs("clock_pin")?);
                    Ok(Wires::Spi {
                        cs: data.clone(),
                        soft: Some([data.clone(), data, clock]),
                        bus: None,
                        speed: 500_000,
                        mode: 0,
                        chain: [1, 1],
                    })
                }
                _ => Err(two(config, (section, kind), &pin, (98, 1e5))?),
            };
            let count = config.number_in(section, kind, "chain_count", 1.0, 1.0..=300.0)?;
            board.glows.push(Glow {
                which: i as u8,
                how,
                wires,
                count: if how == Shines::Dots { count as u16 } else { 1 },
                orders: config.order(section, 0).into_iter().collect(),
            });
        }
        Ok(())
    }

    /// Finds how the chips are spoken to that read a sensor.
    fn add_chips(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        for section in config.sections() {
            let kind = match section {
                "extruder" => "extruder",
                "heater_bed" => "heater_bed",
                _ => hs_cnc::is_extra(section).map_or("", |(kind, _)| kind),
            };
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            let Some(select) = on("sensor_pin").filter(|_| !kind.is_empty()) else {
                continue;
            };
            let mut jobs = self.boards.iter_mut();
            let board = jobs.find(|board| board.name == select.board);
            let mut jobs = board.into_iter().flat_map(|board| &mut board.jobs);
            let job = jobs.find(|job| {
                job.pin.name == select.name
                    && matches!(job.does, Does::Reads(..))
                    && job.sensor.is_chip().is_some()
            });
            let Some(job) = job else { continue };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == select.board) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong(kind, key, Why::Clash)),
                    },
                }
            };
            let chip = job.sensor.is_chip().unwrap_or(0);
            // Which way round its clock goes, and what it has to know.
            let (mode, first) = match hs_cnc::CHIPS[usize::from(chip)] {
                "MAX31856" => (1, chip_31856(config, section, kind)?),
                "MAX31865" => {
                    let wires = config.number_in(section, kind, "rtd_num_of_wires", 2.0, 2.0..=4.0);
                    let mut is = 0xc2;
                    is |= u8::from(config.is_yes(section, "rtd_use_50Hz_filter"));
                    is |= u8::from(wires? == 3.0) << 4;
                    (1, Vec::from([0x80, is]))
                }
                _ => (0, Vec::new()),
            };
            let wires = four(config, (section, kind), &pin, (4e6, mode), [1, 1])?;
            job.chip = Some((wires, first));
        }
        Ok(())
    }

    /// Finds the accelerometers that somebody is going to ask.
    fn add_shakes(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        for (number, section) in hs_cnc::accelerometers(config).enumerate() {
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            let named = section.split_ascii_whitespace().next();
            let mut kinds = hs_cnc::ACCELEROMETERS.into_iter().enumerate();
            let Some((of, kind)) = kinds.find(|(_, kind)| Some(*kind) == named) else {
                continue;
            };
            // What it is wired to is found out later.
            if of as u8 == crate::shakes::IN_HEAD {
                let board = self.boards.iter_mut().find(|board| board.name == "mcu");
                board
                    .ok_or(wrong("indx_head", "", Why::Missing))?
                    .head_shakes = Some(number as u8);
                continue;
            }
            let four_wires = config.get(section, "cs_pin").is_some();
            let board = match four_wires {
                true => on("cs_pin").map(|pin| pin.board),
                false => Some(config.get(section, "i2c_mcu").unwrap_or("mcu").trim()),
            };
            let Some(board) = board else { continue };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == board) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong(kind, key, Why::Clash)),
                    },
                }
            };
            let new = Accelerometer {
                which: number as u8,
                kind: of as u8,
                wires: match four_wires {
                    true => {
                        let how = if kind == "bmi160" { (1e6, 0) } else { (5e6, 3) };
                        Ok(four(config, (section, kind), &pin, how, [1, 1])?)
                    }
                    false => {
                        let usual = match kind {
                            "lis2dw" | "lis3dh" => 0x19,
                            "bmi160" => 0x69,
                            _ => 0x68,
                        };
                        Err(two(config, (section, kind), &pin, (usual, 4e5))?)
                    }
                },
            };
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == board) {
                board.shakes.push(new);
            }
        }
        Ok(())
    }

    fn add_angles(&mut self, config: &Config<'_>, settings: &Settings) -> Result<(), Wrong> {
        for (number, (section, kind)) in hs_cnc::angles(config).enumerate() {
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            let Some(board) = on("cs_pin").map(|pin| pin.board) else {
                continue;
            };
            let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
                match config.get(section, key) {
                    None => Ok(None),
                    Some(_) => match on(key).filter(|pin| pin.board == board) {
                        Some(pin) => Ok(Some(pin.into())),
                        None => Err(wrong("angle", key, Why::Clash)),
                    },
                }
            };
            let how = crate::angle::how(kind);
            let wires = four(config, (section, "angle"), &pin, how, [1, 1])?;
            let motor = match config.get(section, "stepper") {
                None => None,
                Some(name) => {
                    let known = motor(settings, name.trim());
                    Some(known.ok_or(wrong("angle", "stepper", Why::Clash))?.2)
                }
            };
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == board) {
                board.angles.push(Angle {
                    which: number as u8,
                    kind,
                    motor,
                    every: config.number_in(
                        section,
                        "angle",
                        "sample_period",
                        0.0004,
                        0.0001..=1.0,
                    )?,
                    wires,
                });
            }
        }
        Ok(())
    }

    /// Finds what weighs, if the nozzle feels the bed by that.
    fn add_cell(&mut self, config: &Config<'_>, settings: &Settings) -> Result<(), Wrong> {
        const S: &str = hs_cnc::LOAD_CELL;
        let Some(probe) = settings.profile.probe.filter(|probe| probe.weighs) else {
            return Ok(());
        };
        if probe.eddy.is_some() {
            return self.add_coil(config, probe.height);
        }
        let (name, chip, hertz) = scale_of(config, (S, S))?;
        let filter = scale::filter(config, (S, S), hertz)?;
        let from_rest = matches!(
            config.get(S, "force_safety_limit_from_tare"),
            Some("True" | "true" | "1" | "yes" | "on")
        );
        let rest = match config.get(S, "reference_tare_counts") {
            _ if from_rest => None,
            // Nothing is felt with it before that is known: `Probe::is_known`.
            None => None,
            Some(_) => {
                let most = 8_388_607.0;
                Some(config.number_or(S, "reference_tare_counts", 0.0, -most..=most)? as i32)
            }
        };
        let sensor = config
            .sections()
            .find(|name| name.split_ascii_whitespace().next() == Some(hs_cnc::HALL));
        let looks = config.has(hs_cnc::STUCK);
        let second = match (sensor, looks) {
            (None, false) => None,
            _ if config.get(S, "sensor_type") != Some("hx717") => {
                return Err(wrong(S, "sensor_type", Why::Unsupported));
            }
            _ => {
                let jump = match looks {
                    true => {
                        const KEY: &str = "detection_threshold";
                        let jump = config.number_or(hs_cnc::STUCK, KEY, 700_000.0, 1000.0..=1e7)?;
                        match config.get(hs_cnc::STUCK, "invert") {
                            Some("True" | "true" | "1" | "yes" | "on") => -jump,
                            _ => jump,
                        }
                    }
                    false => 0.0,
                };
                let knows = sensor.and_then(|name| config.hall(name));
                Some(Second { knows, jump })
            }
        };
        let cell = Cell {
            which: scale_number(config, S),
            chip,
            second,
            hertz,
            filter,
            per_gram: config.number_or(S, "counts_per_gram", 1.0, 1.0..=100_000.0)?,
            force: config.number_or(S, "trigger_force", 75.0, 10.0..=250.0)?,
            limit: config.number_or(S, "force_safety_limit", 2000.0, 100.0..=10_000.0)?,
            rest,
            tare: config.number_or(S, "tare_time", 4.0 / 60.0, 0.01..=1.0)?,
        };
        self.has_cell(name, Is::Load(cell))
            .ok_or(wrong(S, "dout_pin", Why::Clash))
    }

    /// Finds the load cells that nothing is felt with: `[load_cell name]`.
    fn add_balances(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const S: &str = "load_cell";
        for section in hs_cnc::scales(config).filter(|name| *name != hs_cnc::LOAD_CELL) {
            let (name, chip, hertz) = scale_of(config, (section, S))?;
            let cell = Cell {
                which: scale_number(config, section),
                chip,
                second: None,
                hertz,
                filter: Filter::default(),
                per_gram: 1.0,
                force: 0.0,
                limit: 0.0,
                rest: None,
                tare: 0.0,
            };
            if usize::from(cell.which) >= hs_cnc::SCALES {
                return Err(wrong(S, "sensor_type", Why::Unsupported));
            }
            let mut boards = self.boards.iter_mut();
            let board = boards.find(|board| board.name == name);
            let board = board.ok_or(wrong(S, "sensor_type", Why::Unsupported))?;
            board.balances.push(cell);
        }
        Ok(())
    }

    /// A board has what feels the bed. `None` if it cannot stop what it has to: only what is on it.
    fn has_cell(&mut self, name: &str, is: Is) -> Option<()> {
        let lifts = |board: &&Board| board.motors.iter().any(|motor| motor.axis == 2);
        let mut lifting = self.boards.iter().filter(lifts);
        let is_alone = lifting.next().map(|board| board.name.as_str()) == Some(name);
        (is_alone && lifting.next().is_none()).then_some(())?;
        let mut boards = self.boards.iter_mut();
        boards.find(|it| it.name == name)?.cell = Some(is);
        Some(())
    }

    /// Finds the coil that measures how near the bed is, and what is known of it.
    fn add_coil(&mut self, config: &Config<'_>, low: f32) -> Result<(), Wrong> {
        const S: &str = hs_cnc::EDDY;
        let Some(section) = hs_cnc::eddy(config) else {
            return Ok(());
        };
        let name = config.get(section, "i2c_mcu").unwrap_or("mcu").trim();
        let pin = |key: &'static str| -> Result<Option<Pin>, Wrong> {
            let on = |key| config.get(section, key).and_then(|pin| config.pin(pin));
            match config.get(section, key) {
                None => Ok(None),
                Some(_) => match on(key).filter(|pin| pin.board == name) {
                    Some(pin) => Ok(Some(pin.into())),
                    None => Err(wrong(S, key, Why::Clash)),
                },
            }
        };
        let or = |key, usual, range| config.number_in(section, S, key, usual, range);
        let no = wrong(S, "calibrate", Why::Number);
        // How high it was, and how fast it swung then.
        let mut curve = Vec::new();
        for pair in config.pieces(section, "calibrate") {
            let (height, hertz) = pair.split_once(':').ok_or(no)?;
            let number = |text: &str| text.trim().parse::<f64>().map_err(|_| no);
            curve.push((number(hertz)?, number(height)?));
        }
        curve.sort_by(|a: &(f64, f64), b| a.0.total_cmp(&b.0));
        // Two at once would be no place at all.
        curve.dedup_by(|a, b| a.0 == b.0);
        let coil = Eddy {
            pair: two(config, (section, S), &pin, (0x2a, 4e5))?,
            ready: pin("intb_pin")?,
            clock: or("frequency", 12e6, 2e6..=40e6)?,
            fastest: or("max_sensor_hz", 5e6, 3e6..=2e7)?,
            current: or("reg_drive_current", 15.0, 0.0..=31.0)? as u8,
            curve,
            low,
            drift: drift(config, section)?,
        };
        self.has_cell(name, Is::Coil(coil))
            .ok_or(wrong(S, "i2c_mcu", Why::Clash))
    }

    /// Finds the wire for what hangs behind one of the boards, and that everything that is wanted of that is
    /// there.
    fn add_behind(&mut self, config: &Config<'_>) -> Result<(), Wrong> {
        const BUS: &str = "puppybus";
        const COIL: &str = "stock_tool_offset_sensor";
        let [first, second, head] = hs_cnc::BEHIND;
        let is_there = |name| config.behind(name).is_some();
        for name in hs_cnc::BEHIND {
            if config.has(name) && !is_there(name) {
                return Err(wrong(name, "puppybus", Why::Missing));
            }
        }
        if let Some(name) = config.behind(first) {
            // The board would switch off what they get their power through.
            if config
                .get(BUS, "port_control")
                .is_none_or(|it| it != "False")
            {
                return Err(wrong(BUS, "port_control", Why::Unsupported));
            }
            let pin = config.get(BUS, "de_pin").and_then(|pin| config.pin(pin));
            let pin = pin.ok_or(wrong(BUS, "de_pin", Why::Missing))?;
            let level = config.number_or(BUS, "de_tx_level", 1.0, 0.0..=1.0)?;
            let behind = Behinds {
                speaks: (pin.into(), level > 0.5),
                baud: config.number_or(BUS, "baud", 230_400.0, 9600.0..=1e6)? as u32,
                set: Set {
                    power: config
                        .get(first, "head_power")
                        .is_none_or(|it| it != "False"),
                    bed: is_there(second),
                    coil: config.has(COIL),
                    mmu: config.has("stock_mmu"),
                    // Nobody could say of which of the five that would be, and Prusa's has it off then, too. Nor is there
                    // one beside an INDX.
                    tags: config.has("stock_tag_reader")
                        && !config.has("stock_mmu")
                        && config.behind(head).is_none(),
                },
            };
            if let Some(board) = self.boards.iter_mut().find(|it| it.name == name) {
                board.behind = Some(behind);
            }
        }
        // What is said on the wire of an INDX is passed on by something else, and Prusa has none with that.
        if config.has("stock_mmu")
            && (config.behind(first).is_none() || config.behind(head).is_some())
        {
            return Err(wrong("stock_mmu", "extension", Why::Unsupported));
        }
        if config.has(COIL) && config.behind(head).is_none() {
            return Err(wrong(COIL, "extension", Why::Unsupported));
        }
        if let Some(name) = config.behind(head) {
            const KEY: &str = "reset_pin";
            let pin = config
                .get(head, KEY)
                .ok_or(wrong(head, KEY, Why::Missing))?;
            let pin = config.pin(pin).filter(|pin| pin.board == name);
            let pin = pin.ok_or(wrong(head, KEY, Why::Unsupported))?;
            let mut boards = self.boards.iter_mut();
            let board = boards.find(|it| it.name == name && it.behind.is_some());
            let board = board.ok_or(wrong(head, "puppybus", Why::Missing))?;
            // It gets its power through the first.
            if !board.behind.as_ref().is_some_and(|it| it.set.power) {
                return Err(wrong(first, "head_power", Why::Unsupported));
            }
            const MOTOR: &str = "extruder";
            let steps = hs_cnc::steps_per_mm(config, MOTOR, MOTOR)?;
            let is_low = config.pin(config.get(MOTOR, "dir_pin").unwrap_or(""));
            let is_low = is_low.is_some_and(|pin| pin.inverted);
            board.head = Some((pin.into(), ((1.0 / steps) as f32, is_low)));
        }
        for job in self.boards.iter().flat_map(|board| &board.jobs) {
            let name = &job.pin.name;
            let chip = name.split_once(':').map(|(chip, _)| chip);
            let is_behind = chip.is_some_and(|chip| hs_cnc::BEHIND.contains(&chip));
            let is_known = crate::behind::place(&job.does, name).is_some()
                || crate::head::place(&job.does, name).is_some();
            if is_behind && !is_known {
                let is = hs_cnc::BEHIND.into_iter().find(|it| chip == Some(*it));
                return Err(wrong(is.unwrap_or(first), "pin", Why::Unsupported));
            }
        }
        Ok(())
    }

    /// Finds what one of Prusa's has at its front: `[display]` with `lcd_type: ili9488`, and `[gt911_touch]`. The settings are
    /// those of the Klipper of github.com/hyiger/coreone-indx-klipper. Any other display is not this one's to draw on.
    fn add_front<'a>(&mut self, config: &Config<'a>) -> Result<(), Wrong> {
        const DISPLAY: &str = "display";
        const TOUCH: &str = "gt911_touch";
        if config.get(DISPLAY, "lcd_type") != Some("ili9488") {
            return Ok(());
        }
        let read = |section, key, text: &'a str| {
            let pin = config.pin(text.trim());
            pin.ok_or(wrong(section, key, Why::Unsupported))
        };
        let of = |section: &'static str, key: &'static str, usual: &'static str| {
            read(section, key, config.get(section, key).unwrap_or(usual))
        };
        let cs = of(DISPLAY, "cs_pin", "PD11")?;
        let board = cs.board;
        let same = |section: &'static str, key: &'static str, pin: hs_cnc::Pin<'_>| {
            let is_same = pin.board == board;
            is_same
                .then(|| Pin::from(pin))
                .ok_or(wrong(section, key, Why::Clash))
        };
        let knob = match config.get(DISPLAY, "encoder_pins") {
            None => None,
            Some(both) => {
                const KEY: &str = "encoder_pins";
                let (first, second) =
                    both.split_once(',')
                        .ok_or(wrong(DISPLAY, KEY, Why::Missing))?;
                Some([
                    // As Prusa's counts them, which is the other way round.
                    same(DISPLAY, KEY, read(DISPLAY, KEY, second)?)?,
                    same(DISPLAY, KEY, read(DISPLAY, KEY, first)?)?,
                    same(DISPLAY, "click_pin", of(DISPLAY, "click_pin", "^!PG3")?)?,
                ])
            }
        };
        let finger = match config.has(TOUCH) {
            false => None,
            true => {
                let speed = config.number_or(TOUCH, "i2c_speed", 1e5, 1e4..=4e5)? as u32;
                let soft = [
                    same(
                        TOUCH,
                        "i2c_software_scl_pin",
                        of(TOUCH, "i2c_software_scl_pin", "PA8")?,
                    )?,
                    same(
                        TOUCH,
                        "i2c_software_sda_pin",
                        of(TOUCH, "i2c_software_sda_pin", "PC9")?,
                    )?,
                ];
                Some([0x5d, 0x14].map(|address| Pair {
                    address,
                    speed,
                    bus: None,
                    soft: Some(soft.clone()),
                }))
            }
        };
        let front = crate::front::Fronts {
            bus: Some(
                config
                    .get(DISPLAY, "spi_bus")
                    .unwrap_or("spi6_PG12_PG14_PG13")
                    .into(),
            ),
            speed: config.number_or(DISPLAY, "spi_speed", 2e7, 1e5..=4.2e7)? as u32,
            dc: same(DISPLAY, "dc_pin", of(DISPLAY, "dc_pin", "PD15")?)?,
            reset: same(DISPLAY, "rst_pin", of(DISPLAY, "rst_pin", "PG4")?)?,
            cs: cs.into(),
            knob,
            finger,
        };
        let board = self.boards.iter_mut().find(|it| it.name == board);
        board
            .ok_or(wrong(DISPLAY, "cs_pin", Why::Unsupported))?
            .front = Some(front);
        Ok(())
    }

    /// Finds the motors that feel for themselves that they are at their end.
    fn add_stalls(&mut self, config: &Config<'_>, settings: &Settings) -> Result<(), Wrong> {
        const AXES: [&str; 3] = ["stepper_x", "stepper_y", "stepper_z"];
        let ends = hs_cnc::ends_of(config);
        for (i, (section, own)) in AXES.into_iter().zip(ends).enumerate() {
            let weighs = i == 2 && settings.profile.probe.is_some_and(|probe| probe.weighs);
            if !settings.profile.home[i].stalls || weighs {
                continue;
            }
            let no = wrong(section, "endstop_pin", Why::NoSwitch);
            let pin = config.get(own, "endstop_pin").ok_or(no)?;
            let of = hs_cnc::feels_itself(config, pin).ok_or(no)?;
            let (_, _, number) = motor(settings, of).ok_or(no)?;
            let feels = |motor: &Motor| motor.number == number;
            let pulls = self.pulls[i];
            let moves = |motor: &Motor| pulls >> motor.axis & 1 != 0;
            for board in &mut self.boards {
                let Some(at) = board.motors.iter().position(feels) else {
                    continue;
                };
                board.stalls[i] = Some(at as u8);
            }
            // Every motor that moves it has to be on the board that feels it.
            let apart = self
                .boards
                .iter()
                .any(|board| board.stalls[i].is_none() && board.motors.iter().any(moves));
            let feels = self.boards.iter().any(|board| {
                board.stalls[i].is_some()
                    && board
                        .jobs
                        .iter()
                        .any(|job| job.does == Does::Feels(i as u8))
            });
            if apart || !feels {
                return Err(no);
            }
        }
        // Both have to be felt for one to be told from the other, and by one board to stop them.
        if settings.profile.more.crashes {
            for board in &mut self.boards {
                let feels = |motor: &Option<u8>| {
                    let motor = motor.and_then(|at| board.motors.get(usize::from(at)));
                    let driver = motor.and_then(|motor| motor.driver.as_ref());
                    driver.is_some_and(|driver| !driver.registers.crash.is_empty())
                };
                board.crash = board.stalls[..2].iter().all(feels);
            }
            if !self.boards.iter().any(|board| board.crash) {
                return Err(wrong("crash_detect", "crash_sgt", Why::NoSwitch));
            }
        }
        if settings.profile.more.phase.is_some() {
            // Each belt has one motor, and a TMC2130, that hears of nobody else's.
            let goes = |board: &Board, axis: u8| {
                let mut all = board.motors.iter().filter(|motor| motor.axis == axis);
                let driver = all.next().and_then(|motor| motor.driver.as_ref());
                let is_it = driver.is_some_and(|driver| {
                    usize::from(driver.registers.kind) == PHASED
                        && matches!(
                            &driver.wires,
                            Wires::Spi {
                                soft: None,
                                chain: [1, 1],
                                ..
                            }
                        )
                });
                is_it && all.next().is_none()
            };
            for board in &mut self.boards {
                board.phase = goes(board, 0) && goes(board, 1);
            }
            if !self.boards.iter().any(|board| board.phase) {
                return Err(wrong("phase_stepping", "enabled", Why::Unsupported));
            }
        }
        // So do those that lift the nozzle, if it presses on something.
        for board in &self.boards {
            let presses = |job: &Job| job.does == Does::Feels(PRESSED);
            let lifts = |board: &Board| board.motors.iter().filter(|m| m.axis == 2).count();
            let all: usize = self.boards.iter().map(lifts).sum();
            if board.jobs.iter().any(presses) && (lifts(board) == 0 || lifts(board) != all) {
                return Err(wrong("probe_pressure", "pin", Why::Clash));
            }
        }
        Ok(())
    }

    /// Whether everything is wired to this chip.
    pub fn is_empty(&self) -> bool {
        self.boards.is_empty()
    }

    fn does(&self, what: impl Fn(&Does) -> bool) -> bool {
        let mut jobs = self.boards.iter().flat_map(|board| &board.jobs);
        jobs.any(|job| what(&job.does))
    }

    /// What is on boards of the printer's own, and so nothing for this chip.
    pub fn takes(&self) -> Takes {
        let heats = (0..16).filter(|i| self.does(|does| *does == Does::Heats(*i)));
        let reads = (0..16).filter(|i| {
            self.does(|does| matches!(does, Does::Reads(at, _) | Does::Warms(at, _) | Does::Speaks(at, _) if at == i))
        });
        Takes {
            motors: self.boards.iter().flat_map(|board| &board.motors).fold(
                [false; LINES],
                |mut all, motor| {
                    all[usize::from(motor.axis)] = true;
                    all
                },
            ),
            heats: heats.fold(0, |all, i| all | 1 << i),
            reads: reads.fold(0, |all, i| all | 1 << i),
            fan: self.does(|does| *does == Does::Fan),
            nozzle_fan: self.does(|does| *does == Does::NozzleFan),
            probe_pin: self.does(|does| *does == Does::ProbePin),
            feels: (0..SWITCHES as u8)
                .filter(|i| self.does(|does| [Does::Weighs(*i), Does::Feels(*i)].contains(does)))
                .fold(0, |all, i| all | 1 << i),
            lights: self.does(|does| matches!(does, Does::Chain(..)))
                || self.boards.iter().any(|board| !board.glows.is_empty()),
        }
    }
}

/// What is on boards of the printer's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Takes {
    /// The motors of X, Y, Z and the filament, and those of further lines.
    pub motors: [bool; LINES],
    /// The heaters and the sensors, as bits.
    pub heats: u16,
    /// See `heats`.
    pub reads: u16,
    /// The part's fan.
    pub fan: bool,
    /// The nozzle's own.
    pub nozzle_fan: bool,
    /// What tells a BLTouch where its pin is to be.
    pub probe_pin: bool,
    /// The lights in a chain.
    pub lights: bool,
    /// The switches, as bits.
    pub feels: u32,
}
