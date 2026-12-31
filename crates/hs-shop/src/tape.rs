// SPDX-License-Identifier: AGPL-3.0-or-later

//! What accelerometers and angle sensors have measured, sample by sample, for somebody to look at on another computer:
//! what Klipper writes to `/tmp` for `ACCELEROMETER_MEASURE` and `TEST_RESONANCES OUTPUT=raw_data`.
//!
//! A file on the card has to be begun with its length, so each recording is in several files of the same length, its
//! *reels*. In them are the samples as the sensor says them, six bytes each, or two of an angle. The app fetches them,
//! and makes of them the tables that Klipper has. As in Klipper's `/tmp` they are gone once the device restarts.
//!
//! Where some got lost there is one whose three numbers are all [`GAP`], and one more that has in its first two how many.

use crate::shop::{Drive, Files, Keeps, Shop};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{ANGLE_TAPE, Shaken, Shaking, TAPES, Taped};
use hs_macro::Records;

/// Bytes in a reel, and written at a time.
const REEL: u32 = 256 << 10;
const PIECE: usize = 4096;
/// The most of these, and the most of all together, in bytes: on a card, and in memory, where the files that are to be
/// made are as well.
const MOST: usize = 20;
const ROOM: [u32; 2] = [64 << 20, 3 << 20];
/// More than this that waits to be written is too much, in bytes.
const LATE: usize = 256 << 10;
/// What stands for something that got lost.
const GAP: i16 = i16::MIN;

/// One of them.
#[derive(Debug)]
pub(crate) struct Recording {
    /// The first of its reels, which stands for all.
    pub(crate) reels: Vec<u32>,
    /// By which number people know it.
    pub(crate) id: u32,
    /// Which machine, by its number, and which of its sensors.
    machine: u8,
    which: u8,
    pub(crate) name: String,
    pub(crate) of: Records,
    /// How much of it is written, in bytes, and what is still to be.
    pub(crate) len: u32,
    rest: Vec<u8>,
    /// How many samples there were, also of those that got lost.
    pub(crate) count: u32,
    /// How many there were in a second, and when the first was, in microseconds. Nothing while it goes on.
    pub(crate) ends: Option<(f32, u64)>,
    /// There was no room for more.
    pub(crate) is_cut: bool,
    /// How much of its last reel is filled up: a file can be read once it is whole.
    filled: u32,
    /// Whether nobody has asked for it: all tests are recorded, if there is a card.
    is_extra: bool,
}

impl Recording {
    /// How many bytes one sample takes.
    fn size(&self) -> usize {
        if self.which < ANGLE_TAPE { 6 } else { 2 }
    }

    /// Whether it can be fetched.
    pub(crate) fn is_ready(&self) -> bool {
        self.ends.is_some() && self.rest.is_empty() && self.filled >= self.reels.len() as u32 * REEL
    }

    fn put(&mut self, sample: [i16; 3]) {
        let parts = self.size() / 2;
        let bytes = sample[..parts].iter().flat_map(|part| part.to_le_bytes());
        self.rest.extend(bytes);
    }
}

impl<F: Files> Shop<F> {
    /// Takes what the sensors of a machine have measured since the last time.
    pub(crate) fn see_to_tapes(&mut self, i: usize, drive: &mut dyn Drive) {
        let machine = self.stations[i].no;
        let mut told: Vec<(u8, Taped)> = Vec::new();
        let mut test: Option<Shaking> = None;
        let station = &mut self.stations[i];
        drive.shaken(&mut |shaken| {
            match shaken {
                Shaken::Tape(which, taped) => told.push((*which, *taped)),
                Shaken::Begins(how) => test = Some(*how),
                _ => {}
            }
            station.finder.hear(shaken);
        });
        for (which, taped) in told {
            self.tape(i, which, taped);
        }
        if let Some(how) = test
            && let Some(tape) = self.taping(machine, how.chip)
            && !self.stations[i].macros.is_taped(how.chip)
        {
            let (name, is_asked) = self.stations[i].macros.taped_test(&how);
            (self.tapes[tape].name, self.tapes[tape].is_extra) = (name, !is_asked);
        }
        self.write_tapes();
    }

    /// The one that is being recorded of this.
    fn taping(&self, machine: u8, which: u8) -> Option<usize> {
        let is_it = |tape: &Recording| {
            tape.ends.is_none() && tape.machine == machine && tape.which == which
        };
        self.tapes.iter().position(is_it)
    }

    fn tape(&mut self, i: usize, which: u8, taped: Taped) {
        let machine = self.stations[i].no;
        let is_new = matches!(taped, Taped::Begins) && self.taping(machine, which).is_none();
        if is_new && usize::from(which) < TAPES {
            let Some(of) = self.stations[i].macros.records_of(which) else {
                return;
            };
            while self.tapes.len() >= MOST {
                self.drop_tape(0);
            }
            let id = self.queue.new_id();
            self.tapes.push(Recording {
                reels: Vec::new(),
                id,
                machine,
                which,
                name: of.section.replace(' ', "-"),
                of,
                len: 0,
                rest: Vec::new(),
                count: 0,
                ends: None,
                is_cut: false,
                filled: 0,
                is_extra: false,
            });
            return self.changed();
        }
        let Some(at) = self.taping(machine, which) else {
            return;
        };
        let tape = &mut self.tapes[at];
        match taped {
            Taped::Begins => {}
            Taped::Sample(_) | Taped::Skips(_) if tape.is_cut => {}
            Taped::Sample(sample) => {
                tape.count += 1;
                // The only one that would be taken for something else.
                let is_gap = sample == [GAP; 3] || tape.size() == 2 && sample[0] == GAP;
                tape.put(match is_gap {
                    true => [GAP + 1, sample[1], sample[2]],
                    false => sample,
                });
            }
            Taped::Skips(lost) => {
                tape.count += u32::from(lost);
                tape.put([GAP; 3]);
                tape.put([lost as i16, 0, 0]);
            }
            Taped::Ends(hertz, from) => {
                if let Some(name) = self.stations[i].macros.taped(which) {
                    tape.name = name;
                }
                tape.ends = Some((hertz, from));
                if tape.count == 0 && !tape.is_extra {
                    let text = format!(
                        "Nothing came from {}, so there is no recording. Its wires may be loose, or its board needs a newer Klipper",
                        tape.of.section
                    );
                    self.stations[i].macros.say(&text);
                }
                // One that nobody has asked for would be in the way without a card.
                let is_kept = !tape.is_extra || self.files.keeps() == Keeps::Lasting;
                if tape.count == 0 || !is_kept {
                    return self.drop_tape(at);
                }
                self.changed();
            }
        }
    }

    /// Writes a few kilobytes of what has come. What there is no room for is left out.
    fn write_tapes(&mut self) {
        for at in 0..self.tapes.len() {
            let tape = &self.tapes[at];
            let rest = tape.rest.len();
            if rest >= PIECE || rest > 0 && tape.ends.is_some() {
                if rest > LATE || !self.write_tape(at) {
                    let tape = &mut self.tapes[at];
                    (tape.is_cut, tape.rest) = (true, Vec::new());
                    self.changed();
                }
                // It may have taken the place of another.
                return;
            }
            if tape.ends.is_some() && !tape.is_ready() {
                return self.fill_tape(at);
            }
        }
    }

    fn write_tape(&mut self, mut at: usize) -> bool {
        let into = self.tapes[at].len % REEL;
        if into == 0 {
            let room = match self.files.keeps() {
                Keeps::Lasting => ROOM[0],
                _ => ROOM[1],
            };
            let reel = self.queue.new_id();
            loop {
                let used: usize = self.tapes.iter().map(|tape| tape.reels.len()).sum();
                if (used as u32 + 1) * REEL <= room && self.files.create(reel, REEL) {
                    break;
                }
                // The oldest goes, if there is one.
                let is_old = |(i, tape): (usize, &Recording)| i != at && tape.ends.is_some();
                let Some(old) = self.tapes.iter().enumerate().position(is_old) else {
                    return false;
                };
                self.drop_tape(old);
                at -= usize::from(old < at);
            }
            self.tapes[at].reels.push(reel);
        }
        let tape = &mut self.tapes[at];
        let count = tape.rest.len().min(PIECE).min((REEL - into) as usize);
        let reel = tape.reels.last().copied().unwrap_or(0);
        let is_done = self.files.write(reel, into, &tape.rest[..count]);
        if is_done {
            tape.rest.drain(..count);
            tape.len += count as u32;
            tape.filled = tape.len;
        }
        if tape.is_ready() {
            self.changed();
        }
        is_done
    }

    /// Fills the last of its reels up, a few kilobytes at a time.
    fn fill_tape(&mut self, at: usize) {
        let tape = &mut self.tapes[at];
        let into = tape.filled % REEL;
        let count = (PIECE as u32 - into % PIECE as u32).min(REEL - into);
        let reel = tape.reels.last().copied().unwrap_or(0);
        if !self.files.write(reel, into, &[0; PIECE][..count as usize]) {
            // Nobody will ever read it.
            return self.drop_tape(at);
        }
        tape.filled += count;
        if tape.is_ready() {
            self.changed();
        }
    }

    fn drop_tape(&mut self, at: usize) {
        let tape = self.tapes.remove(at);
        tape.reels.iter().for_each(|reel| self.files.remove(*reel));
        self.changed();
    }

    /// Nobody wants to have this one any more.
    pub(crate) fn forget_tape(&mut self, id: u32) -> bool {
        let is_it = |tape: &Recording| tape.id == id && tape.ends.is_some();
        let at = self.tapes.iter().position(is_it);
        at.map(|at| self.drop_tape(at)).is_some()
    }

    /// Those of a machine that is another one from now on, or gone, do not go on.
    pub(crate) fn end_tapes(&mut self, machine: u8) {
        for at in (0..self.tapes.len()).rev() {
            if self.tapes[at].machine == machine && self.tapes[at].ends.is_none() {
                self.drop_tape(at);
            }
        }
    }

    /// The name of the machine that one is of.
    pub(crate) fn taped_on(&self, tape: &Recording) -> &str {
        let of = self.stations.iter().find(|s| s.no == tape.machine);
        of.map_or("", |station| &station.config.name)
    }
}
