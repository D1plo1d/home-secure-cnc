// SPDX-License-Identifier: AGPL-3.0-or-later

//! Boards that a printer has of its own: what is said of their pins, and how they are.
//!
//! In a `printer.cfg` that is an `[mcu]` or an `[mcu name]` that says how to reach it, and the
//! pins `PB3` and `name:PB3`. `hs-boards` talks to them, in Klipper's own words, so they keep
//! the Klipper that they have.

use crate::MORE_MOTORS;

/// A pin of such a board, as it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin<'a> {
    /// The board's name: `mcu`, or what is behind that.
    pub board: &'a str,
    /// Its name there.
    pub name: &'a str,
    /// It is a switch that says by its voltage whether it is pressed, as a share of the board's supply: Klipper's
    /// `analog_range`.
    pub range: Option<[f32; 2]>,
    /// Klipper's `^` (1) and `~` (-1): a resistor to its supply, or to ground.
    pub pull: i8,
    /// Klipper's `!`.
    pub inverted: bool,
    /// How long a round of it takes that is on for a share of the time, in seconds, if that is
    /// said.
    pub cycle: Option<f32>,
    /// The board's chip shares that out by itself (`hardware_pwm`), which it can with some of
    /// its pins.
    pub hard: bool,
}

/// Boards of Prusa's that keep the firmware that they have, and hang on one of the machine's own by a wire of
/// their own (`[puppybus]`): the one for the chamber, behind that the one that heats a bed from the mains, and the
/// head of an INDX. Their pins are written `stock_extension:fan1`, and that is what [`Pin::name`] is then.
pub const BEHIND: [&str; 3] = ["stock_extension", "stock_ac_controller", "indx_head"];

/// It does not start, or does not answer.
pub const BEHIND_LOST: u8 = 255;
/// What heats the bed waits until somebody knows what firmware it has, and nobody does.
pub const BEHIND_UNKNOWN: u8 = 254;
/// The head of an INDX does not start, or does not answer.
pub const HEAD_LOST: u8 = 253;
/// It has put far more into its nozzle than that shows: it does not see how hot that is.
pub const HEAD_BLIND: u8 = 252;
/// It has switched itself off: this, and which of its faults it says, by Prusa's numbers.
pub const HEAD_FAULT: u8 = 64;

/// What a pin of such a board is for, but for those of the motors and of what drives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    /// Switches this heater: `Outputs::heat`, or the slot of one that not every machine has.
    Heats(u8),
    /// Reads this one of the sensors. The share of its supply that the pin has at the highest
    /// temperature that is allowed, and at the lowest: the board stops by itself outside of them.
    Reads(u8, [f32; 2]),
    /// Reads how warm the board's chip is, for this one of the sensors, which may be so hot, °C.
    Warms(u8, [f32; 2]),
    /// A chip that says by two wires how warm it is, for this one of the sensors, which may be so
    /// hot, °C: one of [`crate::PAIRED`]. It has no pin. Or one of [`BEHIND`] says it.
    Speaks(u8, [f32; 2]),
    /// The part's fan.
    Fan,
    /// The nozzle's own.
    NozzleFan,
    /// Tells a BLTouch to put its pin out, or in: `Outputs::probe_out`.
    ProbePin,
    /// Does what this one of [`Extras::slots`](crate::Extras) does.
    Slot {
        /// Which it is.
        at: u8,
        /// If the board stops by itself it stays on, or goes on.
        stays: bool,
        /// It is a heater, so it has to go off if nobody says for long that it is to be on.
        heats: bool,
    },
    /// Tells so many lights in a chain their colours, in this order.
    Chain(u8, u16, crate::Order),
    /// Is this one of the [`SWITCHES`].
    Feels(u8),
    /// Says how fast a fan turns, of [`FANS`](crate::FANS): so many pulses each turn.
    Turns(u8, u8),
    /// Is on for the pin before to say it of that fan, and off for another.
    Selects(u8),
    /// Says how hard the nozzle is pushed, or how near the bed is: what [`Probe::weighs`](crate::Probe),
    /// which stands for Z's switch (2) or the probe (3). The pin is what a load cell says that on.
    Weighs(u8),
    /// Measures how thick filament is: the first pin for that, or the second.
    Gauges(u8),
}

/// The switches of X, Y and Z, the probe, the filament's, and the one that the nozzle presses. Then come those of
/// [`Profile::motors`](crate::Profile).
pub const SWITCHES: usize = FIRST_SWITCHES + MORE_SWITCHES;
/// The last of those: what further motors have, then [`Profile::buttons`](crate::Profile), and
/// [`Profile::feelers`](crate::Profile).
pub const MORE_SWITCHES: usize = MORE_MOTORS + BUTTONS + FEELERS;
/// The most things that feel filament, besides the first: [`Profile::feelers`](crate::Profile).
pub const FEELERS: usize = 3;
/// The most buttons. The last two are none: the door (`[door_sensor]`), and what says that the power goes
/// (`[power_panic]`).
pub const BUTTONS: usize = CUT + 1;
/// See [`BUTTONS`].
pub const DOOR: usize = 6;
/// See [`BUTTONS`].
pub const CUT: usize = 7;

/// Buttons that share a wire, each with a resistor of its own to ground: `analog_range`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ohms {
    /// Which of [`SENSE_PINS`](crate::SENSE_PINS) that is, if it is one.
    pub pin: Option<u8>,
    /// Between which two it is pressed.
    pub is: [f32; 2],
    /// What there is to the supply.
    pub pullup: f32,
}

impl Ohms {
    /// Whether this one is pressed, by what share of its supply the wire has.
    pub fn is_pressed(&self, share: f32) -> bool {
        let share = share.clamp(0.00001, 0.99999);
        let ohms = self.pullup * share / (1.0 - share);
        self.is[0] < ohms && ohms < self.is[1]
    }
}
/// See [`SWITCHES`].
pub const FIRST_SWITCHES: usize = 6;
/// The last of those: what feels the nozzle pressing on it, somewhere beside the bed. Those that
/// lift the nozzle stop by themselves then.
pub const PRESSED: u8 = 5;

/// How the boards are that the machine has of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Boards {
    /// It has none: everything is wired to this chip.
    #[default]
    None,
    /// This one is being looked for, or got ready. If some other board has answered in its
    /// place, its `canbus_uuid`.
    Missing(u8, Option<[u8; 6]>),
    /// They do as they are told.
    Ready,
}

/// What is wrong with such a board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardFault {
    /// It does not answer any more.
    Lost,
    /// It has stopped by itself, as a sensor read what it never should.
    Sensor,
    /// It has stopped by itself, as something came too late.
    Late,
    /// It has stopped by itself for some other reason.
    Stopped,
    /// Its Klipper is too old or too new, or it does not have one of the pins.
    Program,
    /// What drives one of its motors does not answer, or has given up.
    Driver,
    /// A load cell on it says nothing, or that the nozzle is pushed far too hard.
    Cell,
    /// One of [`BEHIND`] is not right: [`BEHIND_LOST`], [`BEHIND_UNKNOWN`], [`HEAD_LOST`], [`HEAD_FAULT`] and a
    /// little more, or which fault what heats the bed
    /// says that it has, by Prusa's numbers.
    Behind(u8),
}
