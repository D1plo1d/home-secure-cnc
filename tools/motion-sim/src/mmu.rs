// SPDX-License-Identifier: GPL-3.0-only

//! An MMU3 made up out of what Prusa's code for the printer expects of one (Prusa-Firmware-Buddy 9.2.0,
//! `lib/Marlin/Marlin/src/feature/prusa/MMU2` and `lib/Prusa-Firmware-MMU`), and the filament that it moves.

/// How far it is from its own sensor to the gears of the print head, in millimetres.
const TUBE: f64 = 400.0;
/// So far from those what melts it is: `MMU2_EXTRUDER_HEATBREAK_LENGTH`, and some of the nozzle.
const MELTS: f64 = 80.0;
/// How fast it pushes, in mm/s.
const PUSHES: f64 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Rests,
    /// So many milliseconds more until its idler has the filament.
    Engages(u32),
    /// It pulls that out, once the print head has let go of it.
    Unloads(u32),
    Selects(u32),
    Loads(u32),
    /// So much further behind the sensor of the print head.
    Pushes(f64),
    /// By its number.
    Wrong(u16),
}

/// It.
#[derive(Clone, Debug)]
pub struct Mmu {
    /// It answers.
    pub there: bool,
    /// Which firmware it has.
    pub version: [u16; 3],
    /// Its registers.
    pub registers: [u16; 36],
    /// Which filament is out of it, and where the end of that is, counted from the gears of the print head.
    pub out: Option<u8>,
    /// See `out`.
    pub end: f64,
    /// So often the filament gets stuck on its way in, and does not come any further than its own sensor.
    pub sticks: u32,
    /// What it has been told to do, and is done.
    pub done: Vec<(char, u8)>,
    /// How often somebody has pressed one of its buttons.
    pub pressed: u32,
    does: [u8; 2],
    at: At,
    before: f64,
}

impl Default for Mmu {
    fn default() -> Self {
        Self {
            there: true,
            version: [3, 0, 4],
            registers: [0; 36],
            out: None,
            end: -TUBE,
            sticks: 0,
            done: Vec::new(),
            pressed: 0,
            does: [b'X', 0],
            at: At::Rests,
            before: 0.0,
        }
    }
}

impl Mmu {
    /// Whether there is filament at the gears of the print head.
    pub fn is_in_head(&self) -> bool {
        self.out.is_some() && self.end > 0.0
    }

    /// Goes on by a millisecond. `fed`: how far the gears of the print head have turned by now.
    pub(crate) fn run(&mut self, fed: f64) {
        let by = fed - core::mem::replace(&mut self.before, fed);
        if self.is_in_head() {
            self.end = (self.end + by).min(MELTS);
        }
        let told = self.registers[9] != 0;
        self.at = match self.at {
            At::Engages(0) if self.out.is_some() => At::Unloads(4000),
            At::Engages(0) => At::Selects(400),
            At::Engages(ms) => At::Engages(ms - 1),
            At::Unloads(0) => At::Wrong(0x8004),
            At::Unloads(ms) if told => At::Unloads(ms - 1),
            At::Unloads(ms) => {
                self.end -= PUSHES * 0.001;
                if self.end < -TUBE {
                    self.out = None;
                    At::Selects(400)
                } else {
                    At::Unloads(ms)
                }
            }
            At::Selects(0) if self.does[0] == b'T' => {
                (self.out, self.end) = (Some(self.does[1]), -TUBE);
                At::Loads(6000)
            }
            At::Selects(0) => self.ends(),
            At::Selects(ms) => At::Selects(ms - 1),
            At::Loads(0) => At::Wrong(0x8003),
            At::Loads(_) if told => At::Pushes(self.registers[11].into()),
            At::Loads(ms) => {
                if self.sticks == 0 && self.end < 3.0 {
                    self.end += PUSHES * 0.001;
                }
                At::Loads(ms - 1)
            }
            At::Pushes(left) if left <= 0.0 => self.ends(),
            At::Pushes(left) => {
                self.end += 0.02;
                At::Pushes(left - 0.02)
            }
            at => at,
        };
    }

    fn ends(&mut self) -> At {
        self.done.push((self.does[0].into(), self.does[1]));
        At::Rests
    }

    /// What is in one of the registers that the extension board makes of it.
    pub(crate) fn reads(&mut self, at: u16) -> u16 {
        match (at, self.at) {
            (0..=2, _) => self.version[usize::from(at)],
            (8, _) => (self.out.is_some() && self.end > -TUBE).into(),
            (253, _) => u16::from_le_bytes(self.does),
            (254, At::Rests) => b'F'.into(),
            (254, At::Wrong(_)) => b'E'.into(),
            (254, _) => b'P'.into(),
            (255, At::Wrong(why)) => why,
            (255, At::Rests) => 0,
            (255, _) => 5,
            (at, _) => self.registers.get(usize::from(at)).copied().unwrap_or(0),
        }
    }

    /// Whether it takes that, which is said first when it is asked for its registers next.
    pub(crate) fn writes(&mut self, at: u16, to: u16) -> bool {
        match at {
            252 => {
                self.pressed += 1;
                if let At::Wrong(why) = self.at {
                    // It tries once more.
                    self.sticks = self.sticks.saturating_sub(1);
                    self.at = match why {
                        0x8004 => At::Unloads(4000),
                        _ => At::Loads(6000),
                    };
                    self.end = if why == 0x8003 { -TUBE } else { self.end };
                }
            }
            253 => {
                if self.at != At::Rests {
                    return false;
                }
                self.does = to.to_le_bytes();
                self.at = At::Engages(1000);
            }
            _ => match self.registers.get_mut(usize::from(at)) {
                Some(is) => *is = to,
                None => return false,
            },
        }
        true
    }

    /// It has begun anew, as after a reset.
    pub fn starts_anew(&mut self) {
        (self.does, self.at) = ([b'X', 0], At::Rests);
        self.registers = [0; 36];
    }
}
