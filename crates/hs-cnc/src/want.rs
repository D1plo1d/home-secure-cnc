// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a command wants to know that only one of the machine's boards can say. The job waits until
//! that is known: [`Controller::question`](crate::Controller::question).

/// The most load cells that a machine has.
pub const SCALES: usize = 6;

/// What is wanted. Numbers of registers and what is in them are small enough for that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    /// What a load cell says from now on, for so many samples and so many seconds: which of
    /// [`scales`](crate::scales) it is.
    Weigh(u8, u32, f32),
    /// That something pushes the nozzle, for so many seconds at most.
    Tap(f32),
    /// What is in a register of what drives a motor: which motor, and the register's address.
    Register(u8, u8),
    /// What it was told that is in the register that it was told this many before of.
    Written(u8, u8),
    /// What a wire has of its supply that says which buttons are pressed: which of
    /// [`Profile::buttons`](crate::Profile).
    Share(u8),
    /// That what says how much motors get is at so much, of 127: which of [`digipots`](crate::digipots).
    Pot(u8, u8),
    /// That a Smart Effector feels the bed as easily as this says, or as it did when it was new.
    Effector(Option<u8>),
    /// How hard the coil that feels the bed is best driven.
    Current,
    /// What an accelerometer says for so many seconds: which of
    /// [`accelerometers`](crate::accelerometers) it is.
    Shakes(u8, f32),
    /// What is in one of its registers, and with a value, that this is in there from now on.
    Shaker(u8, u8, Option<u8>),
    /// That the coil measures which finds out where a nozzle is, for so many seconds at most.
    Coil(f32),
    /// What it has said since, which is a while longer than so many seconds.
    Nozzle(f32),
    /// Where in a round of its magnets a motor stands.
    Turned(u8),
    /// How far what says that says that its motor has turned, for so many seconds: which of [`angles`].
    Angle(u8, f32),
    /// What is in a register of that, and with a value, that this is in there from now on.
    Angler(u8, u16, Option<u16>),
    /// That an MMU3 has heard what it is to do.
    Mmu(MmuDo),
    /// How it stands once it does nothing more by itself, or after so many seconds.
    MmuEnds(f32),
}

/// What an MMU3 can be told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MmuDo {
    /// A command, by its letter, and with which of its filaments.
    Command(u8, u8),
    /// One of its registers is set to that.
    Set(u8, u16),
    /// One of its buttons is pressed: from the right, counted from 0.
    Button(u8),
}

/// How an MMU3 is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mmu {
    /// It answers, and has a firmware that is known.
    pub is_there: bool,
    /// By its own letters: `F` if it has done all, `P` while it does something, `E` if something is wrong, `B` if somebody has
    /// pressed a button on it. `R` if it would not take what it was told, and `I` if it has forgotten that. 0 before all.
    pub is: u8,
    /// What it is at, or what is wrong, by its own numbers.
    pub code: u16,
    /// The letter of what it does, and with which filament.
    pub does: [u8; 2],
    /// Whether there is filament behind its own sensor.
    pub finda: bool,
    /// Which firmware it has.
    pub version: [u16; 3],
}

impl Mmu {
    /// Nobody has asked.
    pub const NONE: Self = Self {
        is_there: false,
        is: 0,
        code: 0,
        does: [0; 2],
        finda: false,
        version: [0; 3],
    };
}

/// The chips that say how far a motor has turned: `sensor_type` of an `[angle]`.
pub const ANGLES: [&str; 5] = ["a1333", "as5047d", "tle5012b", "mt6816", "mt6826s"];

/// Every one of them that a board of the printer's own can ask, in the order of the settings, and which of [`ANGLES`]
/// it is.
pub fn angles<'a>(config: &crate::Config<'a>) -> impl Iterator<Item = (&'a str, u8)> {
    config.sections().filter_map(|name| {
        name.strip_prefix("angle ")?;
        let is = config.get(name, "sensor_type")?.trim();
        let kind = ANGLES.iter().position(|kind| *kind == is)?;
        let is_there = config.is_on_board(config.get(name, "cs_pin")?);
        is_there.then_some((name, kind as u8))
    })
}

impl Want {
    /// As a line of a job says it: `ASK_BOARD`.
    pub fn numbers(self) -> [f32; 4] {
        match self {
            Self::Tap(seconds) => [1.0, seconds, 0.0, 0.0],
            Self::Weigh(which, count, seconds) => [0.0, which.into(), count as f32, seconds],
            Self::Register(motor, at) => [2.0, motor.into(), at.into(), 0.0],
            Self::Written(motor, at) => [3.0, motor.into(), at.into(), 0.0],
            Self::Share(button) => [4.0, button.into(), 0.0, 0.0],
            Self::Pot(which, to) => [5.0, which.into(), to.into(), 0.0],
            Self::Effector(to) => [6.0, to.map_or(-1.0, f32::from), 0.0, 0.0],
            Self::Current => [7.0, 0.0, 0.0, 0.0],
            Self::Shakes(which, seconds) => [8.0, which.into(), seconds, 0.0],
            Self::Shaker(which, at, to) => {
                [9.0, which.into(), at.into(), to.map_or(-1.0, f32::from)]
            }
            Self::Turned(motor) => [10.0, motor.into(), 0.0, 0.0],
            Self::Angle(which, seconds) => [11.0, which.into(), seconds, 0.0],
            Self::Angler(which, at, to) => {
                [12.0, which.into(), at.into(), to.map_or(-1.0, f32::from)]
            }
            Self::Coil(seconds) => [13.0, seconds, 0.0, 0.0],
            Self::Nozzle(seconds) => [14.0, seconds, 0.0, 0.0],
            Self::Mmu(MmuDo::Command(what, with)) => [15.0, what.into(), with.into(), 0.0],
            Self::Mmu(MmuDo::Set(at, to)) => [16.0, at.into(), to.into(), 0.0],
            Self::Mmu(MmuDo::Button(which)) => [17.0, which.into(), 0.0, 0.0],
            Self::MmuEnds(seconds) => [18.0, seconds, 0.0, 0.0],
        }
    }

    /// The same the other way round.
    pub fn read([kind, a, b, c]: [f32; 4]) -> Option<Self> {
        Some(match kind as u8 {
            0 => Self::Weigh(a as u8, b as u32, c),
            1 => Self::Tap(a),
            2 => Self::Register(a as u8, b as u8),
            3 => Self::Written(a as u8, b as u8),
            4 => Self::Share(a as u8),
            5 => Self::Pot(a as u8, b as u8),
            6 => Self::Effector((a >= 0.0).then_some(a as u8)),
            7 => Self::Current,
            8 => Self::Shakes(a as u8, b),
            9 => Self::Shaker(a as u8, b as u8, (c >= 0.0).then_some(c as u8)),
            10 => Self::Turned(a as u8),
            11 => Self::Angle(a as u8, b),
            12 => Self::Angler(a as u8, b as u16, (c >= 0.0).then_some(c as u16)),
            13 => Self::Coil(a),
            14 => Self::Nozzle(a),
            15 => Self::Mmu(MmuDo::Command(a as u8, b as u8)),
            16 => Self::Mmu(MmuDo::Set(a as u8, b as u16)),
            17 => Self::Mmu(MmuDo::Button(a as u8)),
            18 => Self::MmuEnds(a),
            _ => return None,
        })
    }

    /// How long it may take at most, in milliseconds.
    pub fn takes(self) -> u32 {
        let seconds = match self {
            Self::Tap(seconds) => seconds,
            // The slowest takes ten a second.
            Self::Weigh(_, count, seconds) => 5.0 + seconds.max(count as f32 / 10.0),
            Self::Shakes(_, seconds) | Self::Angle(_, seconds) | Self::MmuEnds(seconds) => {
                5.0 + seconds
            }
            _ => 5.0,
        };
        (seconds * 1000.0) as u32
    }
}

/// What came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Got {
    /// Nobody has said anything.
    #[default]
    Nothing,
    /// What a load cell has said.
    Weighed(Gathered),
    /// It has, or it is.
    Yes,
    /// So much.
    Is(f32),
    /// The address of a register, and what is in it.
    Holds(u8, u32),
    /// What an accelerometer has said.
    Shook(Shook),
    /// How many seconds are between what the coil has said, and how long before this was asked for the first of it was.
    Heard(f32, f32),
    /// Where in a round, and how many steps that has.
    Turned(u16, u16),
    /// How far a motor has turned.
    Angles(Angles),
    /// What is in a register of what says that.
    Word(u32),
    /// How an MMU3 is.
    Mmu(Mmu),
}

/// What says how far a motor has turned has said for a while, of 65536.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angles {
    /// How often.
    pub count: u32,
    /// What it comes to on average. It can be beyond a turn.
    pub average: f32,
    /// How much it strays from that, squared.
    pub strays: f32,
    /// How warm the chip is, °C, if it says that.
    pub warm: Option<f32>,
}

/// What an accelerometer has said for a while, as it counts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shook {
    /// How often.
    pub count: u32,
    /// The last of it.
    pub last: [i16; 3],
    /// What it comes to on average, and by how much it strays from that.
    pub average: [f32; 3],
    /// See `average`.
    pub strays: [f32; 3],
}

/// Many samples of a load cell.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gathered {
    /// How many, how many of them were at its end, and how many differ from each other, as far as
    /// anybody has counted: up to 999.
    pub count: u32,
    /// See `count`.
    pub full: u32,
    /// See `count`.
    pub differ: u16,
    /// What it counts, on average, and at least and at most.
    pub average: f32,
    /// See `average`.
    pub least: i32,
    /// See `average`.
    pub most: i32,
    /// How often it was wrong meanwhile, and how many samples got lost.
    pub errors: [u32; 2],
    /// How many it took in a second, and how many it should.
    pub hertz: [f32; 2],
}

/// What a load cell has said in the last half of a second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight {
    /// What it counts, on average, and at least and at most.
    pub counts: [f32; 3],
    /// What it counted at rest before the nozzle touched something last, if it is that one, and
    /// zero if not.
    pub rest: f32,
    /// How often it was wrong, and how many samples got lost, since it was switched on.
    pub errors: [u16; 2],
    /// How many samples it takes a second. None if it has not said anything.
    pub hertz: f32,
}

impl Weight {
    /// It has not said anything.
    pub const NONE: Self = Self {
        counts: [0.0; 3],
        rest: 0.0,
        errors: [0; 2],
        hertz: 0.0,
    };
}
