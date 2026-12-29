// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a command wants to know that only one of the machine's boards can say. The job waits until
//! that is known: [`Controller::question`](crate::Controller::question).

/// The most load cells that a machine has.
pub const SCALES: usize = 4;

/// What is wanted. Numbers of registers and what is in them are small enough for that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    /// What a load cell says from now on, for so many samples and so many seconds: which of
    /// [`scales`](crate::scales) it is.
    Weigh(u8, u32, f32),
    /// That something pushes the nozzle, for so many seconds at most.
    Tap(f32),
}

impl Want {
    /// As a line of a job says it: `ASK_BOARD`.
    pub fn numbers(self) -> [f32; 4] {
        match self {
            Self::Tap(seconds) => [1.0, seconds, 0.0, 0.0],
            Self::Weigh(which, count, seconds) => [0.0, which.into(), count as f32, seconds],
        }
    }

    /// The same the other way round.
    pub fn read([kind, a, b, c]: [f32; 4]) -> Option<Self> {
        Some(match kind as u8 {
            0 => Self::Weigh(a as u8, b as u32, c),
            1 => Self::Tap(a),
            _ => return None,
        })
    }

    /// How long it may take at most, in milliseconds.
    pub fn takes(self) -> u32 {
        if let Self::Tap(seconds) = self {
            return (seconds * 1000.0) as u32;
        }
        5000 + match self {
            Self::Tap(_) => 0,
            Self::Weigh(_, count, seconds) => {
                // The slowest takes ten a second.
                (seconds.max(count as f32 / 10.0) * 1000.0) as u32
            }
        }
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
