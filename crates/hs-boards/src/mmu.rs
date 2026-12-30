// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// What is said to an MMU3, and when, is as Prusa-Firmware-Buddy 9.2.0 has it (src/puppies/mmu.cpp,
// src/puppy/xbuddy_extension/mmu.cpp and lib/Marlin/Marlin/src/feature/prusa/MMU2/protocol_logic.cpp,
// https://github.com/prusa3d/Prusa-Firmware-Buddy), rewritten in Rust.

//! Prusa's MMU3, which puts one of five filaments into the print head: `[stock_mmu]`. It hangs on the extension board,
//! which passes on what is said to it, and has motors, sensors and a firmware of its own. It is told which filament is
//! wanted, and whether there is any in the print head. How it does that is its own doing, and it says when something is
//! wrong and waits for one of three buttons then.

use crate::behind::Says;
use alloc::vec::Vec;
use hs_cnc::{Mmu as Is, MmuDo};

/// Where it is on the wire.
const MMU: u8 = 0xdc;
/// Its registers: the last four are the extension board's doing.
const FINDA: u8 = 8;
const FILAMENT: u8 = 9;
const EXTRA: u8 = 11;
const SLOWLY: u8 = 20;
const BUTTON: u8 = 252;
const COMMAND: u8 = 253;
const HEARD: u8 = 254;
/// What it is told at first: how much further it pushes once there is filament in the print head, in millimetres, and
/// how fast it goes there, in mm/s.
const BEGINS: [(u8, u16); 2] = [(EXTRA, 5), (SLOWLY, 20)];
/// The oldest firmware that does as this expects.
const OLDEST: [u16; 3] = [3, 0, 4];

/// How often it is asked how things are, in microseconds, while it does something and while not.
const LOOKS: [u64; 2] = [300_000, 1_000_000];
/// How long it may take until the first of its answer: it is asked by the extension board meanwhile.
const PATIENT: u32 = 24_000;
/// So often without an answer, and it is looked for anew; so long after each.
const SILENT: u8 = 5;
const AGAIN: u64 = 500_000;

/// What is said to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Talk {
    /// Which firmware it has: three numbers.
    Version(u8),
    Set(u8, u16),
    Command(u16),
    /// Whether it has taken that.
    Heard(u16),
    /// What it is about to do, how that goes, and what is wrong.
    Query,
    /// Whether its own sensor has filament.
    Finda,
}

/// How far it has got.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Version(u8),
    Begins(u8),
    Ready,
}

/// All that is known of it.
pub(crate) struct Mmu {
    step: Step,
    silent: u8,
    from: u64,
    /// What it is to be told next.
    waits: Vec<Talk>,
    /// Whether there is filament in the print head, and what it was told of that.
    pub filament: bool,
    told: Option<bool>,
    looked: u64,
    /// It is asked for its own sensor next.
    turn: bool,
    /// What it does.
    does: Option<u16>,
    pub is: Is,
}

impl Mmu {
    pub fn new() -> Self {
        Self {
            step: Step::Version(0),
            silent: 0,
            from: 0,
            waits: Vec::new(),
            filament: false,
            told: None,
            looked: 0,
            turn: false,
            does: None,
            is: Is::default(),
        }
    }

    /// Has it do something. `false` if it is not there.
    pub fn wants(&mut self, what: MmuDo) -> bool {
        self.waits.push(match what {
            _ if !self.is.is_there => return false,
            MmuDo::Command(what, slot) => {
                (self.is.is, self.is.code) = (b'A', 0);
                Talk::Command(u16::from_le_bytes([what, slot]))
            }
            MmuDo::Set(at, to) => Talk::Set(at, to),
            MmuDo::Button(which) => {
                // What was wrong is not, until it says so again.
                self.is.is = b'P';
                Talk::Set(BUTTON, which.into())
            }
        });
        true
    }

    /// Whether it has heard all that it is to do.
    pub fn has_heard(&self) -> bool {
        !self.is.is_there || self.waits.is_empty()
    }

    /// Whether it does nothing more by itself: it is done, or waits for somebody.
    pub fn rests(&self) -> bool {
        self.has_heard() && !matches!(self.is.is, b'A' | b'P')
    }

    /// What there is to say, if it is time for that.
    pub fn next(&mut self, now: u64) -> Option<(Talk, Says)> {
        if now < self.from {
            return None;
        }
        let talk = match self.step {
            Step::Version(which) => Talk::Version(which),
            Step::Begins(which) => {
                let (at, to) = BEGINS[usize::from(which)];
                Talk::Set(at, to)
            }
            Step::Ready if self.told != Some(self.filament) => {
                Talk::Set(FILAMENT, self.filament.into())
            }
            Step::Ready if !self.waits.is_empty() => self.waits[0],
            Step::Ready => {
                let every = LOOKS[usize::from(self.rests())];
                if now.saturating_sub(self.looked) < every {
                    return None;
                }
                self.turn = !self.turn;
                match self.turn {
                    true => Talk::Query,
                    false => Talk::Finda,
                }
            }
        };
        let mut says = match talk {
            Talk::Version(which) => Says::asks((MMU, 3), which.into(), 1),
            Talk::Set(at, to) => Says::writes(MMU, at.into(), &[to]),
            Talk::Command(what) => Says::writes(MMU, COMMAND.into(), &[what]),
            Talk::Heard(_) => Says::asks((MMU, 3), HEARD.into(), 1),
            Talk::Query => Says::asks((MMU, 4), COMMAND.into(), 3),
            Talk::Finda => Says::asks((MMU, 3), FINDA.into(), 1),
        };
        says.waits[0] = PATIENT;
        Some((talk, says))
    }

    /// What has come back.
    pub fn takes(&mut self, now: u64, talk: Talk, bytes: &[u8]) -> Option<()> {
        use crate::behind::{is_written, values};
        let written = |at: u8| is_written(MMU, at.into(), 1, bytes).then_some(());
        let holds = || values::<1>((MMU, 3), bytes).map(|[is]| is);
        match talk {
            Talk::Version(which) => {
                self.is.version[usize::from(which)] = holds()?;
                self.step = match which {
                    0 | 1 => Step::Version(which + 1),
                    // Nobody knows what another one would do.
                    _ if self.is.version >= OLDEST && self.is.version[0] == OLDEST[0] => {
                        Step::Begins(0)
                    }
                    _ => {
                        // It is looked at again in a while: it may get another.
                        self.from = now + 10 * AGAIN;
                        Step::Version(0)
                    }
                };
            }
            Talk::Set(at, to) => {
                written(at)?;
                match self.step {
                    Step::Begins(0) => self.step = Step::Begins(1),
                    Step::Begins(_) => {
                        self.step = Step::Ready;
                        if !core::mem::replace(&mut self.is.is_there, true) {
                            self.is.is = b'F';
                        }
                    }
                    _ if at == FILAMENT && self.waits.first() != Some(&talk) => {
                        self.told = Some(to != 0);
                    }
                    _ => {
                        self.waits.remove(0);
                    }
                }
            }
            Talk::Command(what) => {
                written(COMMAND)?;
                self.waits[0] = Talk::Heard(what);
            }
            Talk::Heard(what) => {
                let is_taken = holds()? == b'A'.into();
                self.waits.remove(0);
                self.does = is_taken.then_some(what);
                self.is.is = if is_taken { b'P' } else { b'R' };
            }
            Talk::Query => {
                let [does, is, code] = values::<3>((MMU, 4), bytes)?;
                self.looked = now;
                self.is.does = does.to_le_bytes();
                (self.is.is, self.is.code) = match (is as u8, self.does) {
                    // It has begun anew meanwhile, and knows nothing of that.
                    (b'F', Some(mine)) if mine != does => (b'I', 0),
                    (is, _) => (is, code),
                };
                if matches!(self.is.is, b'F' | b'I') {
                    self.does = None;
                }
                if self.is.is == b'I' {
                    (self.step, self.told) = (Step::Begins(0), None);
                }
            }
            Talk::Finda => {
                self.is.finda = holds()? != 0;
                self.looked = now;
            }
        }
        self.silent = 0;
        Some(())
    }

    /// Nothing that makes sense has.
    pub fn fails(&mut self, now: u64) {
        self.silent = self.silent.saturating_add(1);
        self.from = now + AGAIN / 5;
        if self.silent >= SILENT || self.step != Step::Ready {
            let (filament, is_there) = (self.filament, self.is.is_there);
            *self = Self {
                filament,
                from: now + AGAIN,
                ..Self::new()
            };
            if is_there {
                self.is.is = b'I';
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behind::crc;
    use alloc::vec;

    /// One that answers with what is in its registers.
    struct Made {
        holds: [u16; 256],
        told: Vec<(u8, u16)>,
    }

    impl Made {
        fn new(version: [u16; 3]) -> Self {
            let mut holds = [0; 256];
            holds[..3].copy_from_slice(&version);
            holds[usize::from(COMMAND)] = b'U'.into();
            holds[usize::from(HEARD)] = b'F'.into();
            Self {
                holds,
                told: vec![],
            }
        }

        fn says(&mut self, asked: &[u8]) -> Vec<u8> {
            let (at, count) = (usize::from(asked[3]), usize::from(asked[5]));
            let mut out = match asked[1] {
                16 => {
                    let to = u16::from_be_bytes([asked[7], asked[8]]);
                    self.told.push((asked[3], to));
                    if asked[3] == COMMAND {
                        self.holds[at] = to;
                        self.holds[usize::from(HEARD)] = b'A'.into();
                    }
                    asked[..6].to_vec()
                }
                kind => {
                    let mut out = vec![MMU, kind, 2 * count as u8];
                    for value in &self.holds[at..at + count] {
                        out.extend(value.to_be_bytes());
                    }
                    out
                }
            };
            out.extend(crc(&out).to_le_bytes());
            out
        }
    }

    /// Both for so many milliseconds. Without `made` nobody answers.
    fn runs(it: &mut Mmu, mut made: Option<&mut Made>, now: &mut u64, ms: u32) {
        for _ in 0..ms {
            *now += 1000;
            let Some((talk, says)) = it.next(*now) else {
                continue;
            };
            let answer = made.as_mut().map(|made| made.says(says.bytes()));
            if answer.and_then(|is| it.takes(*now, talk, &is)).is_none() {
                it.fails(*now);
            }
        }
    }

    #[test]
    fn it_does_what_it_is_told() {
        let (mut it, mut made, mut now) = (Mmu::new(), Made::new([3, 0, 4]), 0);
        assert!(!it.wants(MmuDo::Command(b'T', 3)));
        runs(&mut it, Some(&mut made), &mut now, 2000);
        assert!(it.is.is_there && it.rests());
        assert_eq!(made.told, [(EXTRA, 5), (SLOWLY, 20), (FILAMENT, 0)]);
        assert!(it.wants(MmuDo::Command(b'T', 3)) && !it.has_heard());
        runs(&mut it, Some(&mut made), &mut now, 1000);
        assert!(it.has_heard() && !it.rests());
        // It goes on, and has done it then.
        made.holds[usize::from(HEARD)] = b'P'.into();
        runs(&mut it, Some(&mut made), &mut now, 1000);
        assert!(!it.rests() && it.is.does == [b'T', 3]);
        made.holds[usize::from(HEARD)] = b'F'.into();
        runs(&mut it, Some(&mut made), &mut now, 1000);
        assert!(it.rests() && it.is.is == b'F');
    }

    #[test]
    fn it_is_told_all_again_if_it_begins_anew() {
        let (mut it, mut made, mut now) = (Mmu::new(), Made::new([3, 1, 0]), 0);
        it.filament = true;
        runs(&mut it, Some(&mut made), &mut now, 2000);
        it.wants(MmuDo::Command(b'T', 2));
        runs(&mut it, Some(&mut made), &mut now, 100);
        // It knows nothing of that now.
        made = Made::new([3, 1, 0]);
        runs(&mut it, Some(&mut made), &mut now, 2000);
        assert!(it.rests() && it.is.is_there);
        assert_eq!(it.is.is, b'I');
        assert_eq!(made.told[..3], [(EXTRA, 5), (SLOWLY, 20), (FILAMENT, 1)]);
        // Nobody is told that it did it if it is gone, either.
        runs(&mut it, None, &mut now, 3000);
        assert!(it.rests() && !it.is.is_there);
    }

    #[test]
    fn one_that_is_too_old_is_not_there() {
        for version in [[3, 0, 3], [2, 9, 9], [4, 0, 0]] {
            let (mut it, mut made, mut now) = (Mmu::new(), Made::new(version), 0);
            runs(&mut it, Some(&mut made), &mut now, 9000);
            assert!(!it.is.is_there && it.is.version == version);
            assert!(made.told.is_empty());
        }
    }
}
