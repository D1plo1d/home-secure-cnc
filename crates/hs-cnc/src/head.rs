// SPDX-License-Identifier: AGPL-3.0-or-later

//! A print head with a board of its own, on a CAN bus: what is wired to it.
//!
//! In a `printer.cfg` that is an `[mcu name]` with a `canbus_uuid`, and the pins that are
//! called `name:PB3`. `hs-head` talks to it, in Klipper's own words, so the board keeps the
//! Klipper that it has.

/// The longest name of a pin.
const NAME: usize = 7;

/// A pin of the head's board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadPin {
    name: [u8; NAME],
    len: u8,
    /// Klipper's `^` (1) and `~` (-1): a resistor to its supply, or to ground.
    pub pull: i8,
    /// Klipper's `!`.
    pub inverted: bool,
}

impl HeadPin {
    /// From what is behind the board's name: `PB3`. `None` if that is no name of a pin.
    pub fn new(name: &str, pull: i8, inverted: bool) -> Option<Self> {
        let is_name = |b: u8| b.is_ascii_alphanumeric() || b"_.-".contains(&b);
        if name.is_empty() || name.len() > NAME || !name.bytes().all(is_name) {
            return None;
        }
        let mut pin = Self {
            name: [0; NAME],
            len: name.len() as u8,
            pull,
            inverted,
        };
        pin.name[..name.len()].copy_from_slice(name.as_bytes());
        Some(pin)
    }

    /// Its name on the board.
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.len)]).unwrap_or("")
    }
}

/// How a TMC2208 or TMC2209 is to be set, which drives the extruder's motor: Klipper's
/// `[tmc2209 extruder]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriverConfig {
    /// The pin that it answers on, and the one that it is told on, if that is another.
    pub uart: HeadPin,
    /// See `uart`.
    pub tx: Option<HeadPin>,
    /// Which of those on the same wire it is.
    pub address: u8,
    /// `run_current`, in amperes.
    pub run: f32,
    /// `hold_current`, in amperes.
    pub hold: f32,
    /// `sense_resistor`, in ohms.
    pub sense: f32,
    /// Steps that it makes of a whole one: a power of two, up to 256.
    pub microsteps: u16,
    /// Whether it makes 256 out of those by itself.
    pub interpolate: bool,
    /// Below so many millimetres a second it is quiet. `None` for never.
    pub quiet_below: Option<f32>,
    /// Steps for each millimetre of filament.
    pub steps_per_mm: f32,
}

/// The nozzle's heater, and what says how hot it is. Both have to be on the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadHeater {
    /// What switches the heater.
    pub heater: HeadPin,
    /// Where the thermistor is.
    pub sensor: HeadPin,
    /// The share of its supply that the sensor's pin has at the highest temperature that is
    /// allowed, and at the lowest. The board stops by itself outside of them.
    pub shares: [f32; 2],
}

/// The switches that may be on the head, in the order of [`HeadConfig::switches`].
pub const HEAD_SWITCHES: usize = 5;

/// What is on the print head's board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadConfig {
    /// Which board it is: Klipper's `canbus_uuid`.
    pub uuid: [u8; 6],
    /// The extruder's motor: step, direction, and what switches it on.
    pub step: HeadPin,
    /// See `step`.
    pub dir: HeadPin,
    /// See `step`.
    pub enable: Option<HeadPin>,
    /// What drives it, if it has to be told how.
    pub driver: Option<DriverConfig>,
    /// The nozzle's heater, if it is there.
    pub heater: Option<HeadHeater>,
    /// The part's fan, which may be two.
    pub fan: [Option<HeadPin>; 2],
    /// The nozzle's own, which may be two.
    pub nozzle_fan: [Option<HeadPin>; 2],
    /// The switches of X, Y and Z, the probe and the filament's.
    pub switches: [Option<HeadPin>; HEAD_SWITCHES],
}

impl HeadConfig {
    /// Every pin that it has, by what it is for.
    pub fn pins(&self) -> [Option<HeadPin>; HEAD_PINS] {
        let driver = self.driver;
        let heater = self.heater;
        let [x, y, z, probe, filament] = self.switches;
        [
            Some(self.step),
            Some(self.dir),
            self.enable,
            driver.map(|d| d.uart),
            driver.map(|d| d.tx.unwrap_or(d.uart)),
            heater.map(|h| h.heater),
            heater.map(|h| h.sensor),
            self.fan[0],
            self.fan[1],
            self.nozzle_fan[0],
            self.nozzle_fan[1],
            x,
            y,
            z,
            probe,
            filament,
        ]
    }
}

/// How many pins [`HeadConfig::pins`] has.
pub const HEAD_PINS: usize = 11 + HEAD_SWITCHES;

/// How the print head's board is, if the machine has one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Head {
    /// It has none: everything is wired to this chip.
    #[default]
    None,
    /// It is being looked for, or got ready. If some other board has answered, its
    /// `canbus_uuid`.
    Missing(Option<[u8; 6]>),
    /// It does as it is told.
    Ready,
}

/// What is wrong with the print head's board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadFault {
    /// It does not answer any more.
    Lost,
    /// It has stopped by itself, as the nozzle's sensor read what it never should.
    Sensor,
    /// It has stopped by itself, as something came too late.
    Late,
    /// It has stopped by itself for some other reason.
    Stopped,
    /// Its Klipper is too old or too new, or it does not have one of the pins.
    Program,
    /// What drives the extruder's motor does not answer, or has given up.
    Driver,
}
