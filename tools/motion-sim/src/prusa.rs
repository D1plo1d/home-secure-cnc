// SPDX-License-Identifier: AGPL-3.0-or-later

//! Prusa's boards that hang behind the printer's own, made up out of what Prusa's code for them does with what it is
//! told (Prusa-Firmware-Buddy 9.2.0, `src/puppy/xbuddy_extension` and `src/module/modbus`): the one for the
//! chamber, and the one that heats the bed of a CORE One L from the mains. What is inside of the second nobody
//! outside of Prusa has seen: how it heats is made up, too.

use crate::indx::Indx;
use hs_cnc::Block;

/// How warm the room is, °C.
const ROOM: f32 = 22.0;
/// Which firmware the second has.
pub const FIRMWARE: &[u8] = b"what heats the bed";

/// Both.
pub struct Prusa {
    /// Whether they are plugged in at all.
    pub there: bool,
    /// Whether the first runs its firmware, or still its bootloader.
    pub runs: bool,
    /// What the first was told last: Prusa's registers from 0x9000 on.
    pub config: [u16; 13],
    /// How warm the chamber is, °C.
    pub chamber: f32,
    /// Its sensors for filament: Prusa's numbers. The one by itself, and those of eight tools.
    pub filament: [u16; 9],
    /// How fast its fans go when all is given to them, in turns a minute.
    pub fans: [u16; 3],
    /// Whether the second is there, and whether it has been shown what its firmware is.
    pub has_bed: bool,
    proven: bool,
    /// What it was told last: how hot to be, in tenths of a degree, and its fans.
    pub bed_config: [u16; 3],
    /// What its lights were told.
    pub light: [u16; 10],
    /// Its faults, as Prusa's bits.
    pub faults: u32,
    /// The bed, and whether it gets any power.
    pub bed: Block,
    /// See [`Self::bed`].
    pub heats: bool,
    /// The head of an INDX, which gets its power through the first.
    pub head: Option<Indx>,
    /// An MMU3, and whether that has taken what it was told last.
    pub mmu: Option<crate::mmu::Mmu>,
    is_taken: bool,
    /// What reads the tags of spools.
    pub reader: crate::tag::Reader,
    /// The coil that finds out where a nozzle is, if one is there.
    pub coil: Option<Coil>,
    /// Where the nozzle is.
    pub(crate) over: [f64; 3],
    /// Since when the first has not heard anything new, in milliseconds, and what that was.
    quiet: u32,
    activity: u16,
    ms: u32,
    says: Option<(f64, Vec<u8>)>,
}

/// The coil beside the bed: `src/puppies/tool_offset_sensor.cpp` and what hyiger has seen of one.
pub struct Coil {
    /// Where its middle is, and how high it is.
    pub at: [f64; 3],
    /// How much later it says something than it is so, in milliseconds.
    pub late: usize,
    /// Which of its two coils measure.
    on: [bool; 2],
    proven: bool,
    was: std::collections::VecDeque<f64>,
    samples: Vec<i32>,
    number: u8,
    /// What waits in the first until somebody fetches it. If that is more than it has room for it stops for good.
    waits: Vec<u8>,
    /// It has.
    pub full: bool,
}

/// Microseconds between its samples.
const EVERY: u32 = 2_000;
const ROOM_FOR: usize = 512;

impl Default for Coil {
    fn default() -> Self {
        Self {
            at: [257.0, 9.0, 0.0],
            late: 12,
            on: [false; 2],
            proven: false,
            was: std::collections::VecDeque::new(),
            samples: Vec::new(),
            number: 0,
            waits: Vec::new(),
            full: false,
        }
    }
}

impl Coil {
    /// Goes on by a millisecond.
    fn run(&mut self, ms: u32, over: [f64; 3]) {
        let [x, y, z] = [0, 1, 2].map(|i| over[i] - self.at[i]);
        // The nearer the metal, the more.
        let far = (x * x + y * y + z * z).sqrt();
        self.was.push_back(1.0 / (1.0 + (far / 1.6).powi(4)));
        if self.was.len() > self.late {
            self.was.pop_front();
        }
        if !self.on[1] || !(ms * 1000).is_multiple_of(EVERY) {
            return;
        }
        let noise = (ms.wrapping_mul(2_654_435_761) >> 24) as i32 - 128;
        let is = 43_000_000 + (90_000.0 * self.was[0]) as i32 + noise;
        self.samples.push(is);
        if self.samples.len() == 28 {
            self.sends();
        }
    }

    fn sends(&mut self) {
        let Some(first) = self.samples.first().copied() else {
            return;
        };
        let mut out = vec![self.number];
        out.extend(&EVERY.to_le_bytes()[..3]);
        out.extend(first.to_le_bytes());
        out.push(self.samples.len() as u8 - 1);
        for two in self.samples.windows(2) {
            out.extend(((two[1] - two[0]) as i16).to_le_bytes());
        }
        // Zeros at the end are left out.
        while out.last() == Some(&0) {
            out.pop();
        }
        self.number = self.number.wrapping_add(1);
        self.samples.clear();
        self.waits.push(out.len() as u8);
        self.waits.extend(902u16.to_le_bytes());
        self.waits.extend(out);
        self.full |= self.waits.len() > ROOM_FOR;
    }

    /// As much of what waits as goes into an answer, whole messages only.
    fn fetched(&mut self) -> Vec<u16> {
        let mut end = 0;
        while let Some(len) = self.waits.get(end) {
            let next = end + 3 + usize::from(*len);
            if next > 240 {
                break;
            }
            end = next;
        }
        let mut said: Vec<u8> = self.waits.drain(..end).collect();
        said.resize(240, 0);
        let mut out = vec![self.waits.len() as u16, end as u16];
        out.extend(
            said.as_chunks::<2>()
                .0
                .iter()
                .map(|two| u16::from_le_bytes(*two)),
        );
        out
    }
}

/// What everything on this wire ends with.
pub(crate) fn sealed(mut bytes: Vec<u8>) -> Vec<u8> {
    let crc = bytes.iter().fold(0xffffu16, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte), |crc, _| match crc & 1 {
            0 => crc >> 1,
            _ => crc >> 1 ^ 0xa001,
        })
    });
    bytes.extend(crc.to_le_bytes());
    bytes
}

impl Prusa {
    /// A printer that has just been switched on. `has_bed` for a CORE One L.
    pub fn new(has_bed: bool) -> Self {
        Self {
            there: true,
            runs: false,
            config: [0; 13],
            chamber: ROOM,
            // There is some, and nobody has anything to do with several tools.
            filament: [2, 0, 0, 0, 0, 0, 0, 0, 0],
            fans: [3000; 3],
            has_bed,
            proven: false,
            bed_config: [0; 3],
            light: [0; 10],
            faults: 0,
            bed: Block::new(1.1, 0.006),
            heats: false,
            head: None,
            coil: None,
            mmu: None,
            is_taken: true,
            reader: crate::tag::Reader::default(),
            over: [0.0, 0.0, 1000.0],
            quiet: 0,
            activity: 0,
            ms: 0,
            says: None,
        }
    }

    /// Goes on by a millisecond from so many microseconds on, in which a load cell says first this and then that.
    pub(crate) fn run(&mut self, us: f64, weighs: [f64; 2]) {
        self.ms += 1;
        let gives = self.there && self.runs && self.config[9] != 0;
        if let Some(head) = &mut self.head {
            head.run(us, gives, weighs);
        }
        if let Some(coil) = &mut self.coil {
            coil.run(self.ms, self.over);
            // It is stuck, and says nothing any more.
            self.runs &= !coil.full;
        }
        if self.ms.is_multiple_of(100) {
            self.reader.run();
        }
        // Once a second it says whether it has heard anything new; and the second takes that seriously.
        if self.ms.is_multiple_of(1000) {
            self.quiet = match self.runs && self.config[12] != self.activity {
                true => 0,
                false => self.quiet + 1000,
            };
            self.activity = self.config[12];
        }
        let target = f32::from(self.bed_config[0]) / 10.0;
        let hears = self.runs && self.proven && self.quiet < 3000;
        if self.proven && !hears {
            self.faults |= 1 << 30;
            self.bed_config = [0; 3];
        }
        self.heats = hears && self.faults == 0 && self.bed.now < target;
        self.bed.step(f32::from(u8::from(self.heats)), 0.001);
    }

    /// Something has been said to them, at so many microseconds.
    pub(crate) fn hear(&mut self, us: f64, bytes: &[u8]) {
        let answer = match self.there {
            true => self.answers(us, bytes),
            false => Vec::new(),
        };
        // There, back, and until nothing more comes; or as long as it is waited for.
        let takes = match answer.len() {
            0 => 20_000.0,
            // The board waits only for what is of a certain length then.
            back if self.head.as_ref().is_some_and(Indx::runs) => {
                (bytes.len() + back) as f64 * 43.4 + 100.0
            }
            back => (bytes.len() + back) as f64 * 43.4 + 2_300.0,
        };
        self.says = Some((us + takes, answer));
    }

    /// What has come back by now, if anything has been asked.
    pub(crate) fn says(&mut self, us: f64) -> Option<Vec<u8>> {
        self.says.take_if(|(at, _)| *at <= us).map(|(_, says)| says)
    }

    fn answers(&mut self, us: f64, bytes: &[u8]) -> Vec<u8> {
        let Some((all, _)) = bytes.split_at_checked(bytes.len().saturating_sub(2)) else {
            return Vec::new();
        };
        if sealed(all.to_vec()) != bytes {
            return Vec::new();
        }
        if let Some(answer) = self.head.as_mut().and_then(|head| head.hears(us, all)) {
            return answer;
        }
        let two = |i: usize| u16::from_be_bytes([all[i], all[i + 1]]);
        let registers = |all: &[u16]| {
            let mut out = vec![bytes[0], 4, 2 * all.len() as u8];
            all.iter().for_each(|one| out.extend(one.to_be_bytes()));
            sealed(out)
        };
        let loader = |all: &[u8]| {
            let mut out = vec![0x11, 0, all.len() as u8];
            out.extend(all);
            sealed(out)
        };
        const PRINT: [u8; 32] = [0x5a; 32];
        match (all[0], all[1], self.runs) {
            (0x11, 0x00, false) => loader(&[3, 2]),
            (0x11, 0x03, false) => loader(&[44, 0, 37, 0, 3, 0, 3, 0, 1, 0x40, 0]),
            // It is busy with that.
            (0x11, 0x0f, false) => Vec::new(),
            (0x11, 0x0e, false) => loader(&PRINT),
            (0x11, 0x05, false) => {
                self.runs = all[6..] == PRINT;
                loader(&[u8::from(self.runs)])
            }
            (0x21, 4, true) if two(2) == 0x8000 => {
                let mut out = [0; 15];
                for (i, fan) in out[..3].iter_mut().enumerate() {
                    *fan = (u32::from(self.fans[i]) * u32::from(self.config[i]) / 255) as u16;
                }
                out[3] = (self.chamber * 10.0) as u16;
                out[4] = self.filament[0];
                let tools = self.filament[1..].iter().enumerate();
                out[5] = tools.fold(0, |all, (i, is)| all | is << (2 * i));
                if self.has_bed && !self.proven {
                    out[9..12].copy_from_slice(&[1, 0x5678, 0x1234]);
                }
                if let Some(coil) = self.coil.as_ref().filter(|it| !it.proven && out[9] == 0) {
                    let _ = coil;
                    out[9..12].copy_from_slice(&[3, 0x5678, 0x1234]);
                }
                out[14] = self.list();
                registers(&out)
            }
            (0x21, 4, true) if two(2) == 0x8200 => {
                let mut out = [0; 17];
                out[0] = self.list();
                if let Some(coil) = &self.coil {
                    out[6] = 0x300 | if coil.proven { 3 } else { 1 };
                }
                if self.reader.there {
                    out[4] = 0x203;
                }
                if self.has_bed {
                    out[2] = 0x100 | if self.proven { 3 } else { 1 };
                }
                registers(&out)
            }
            (0xdb, 4, true) if self.proven => {
                let mut out = [350, (self.bed.now * 10.0) as u16, 0, 0, 0, 0, 0, 0];
                out[3..5].fill(self.bed_config[1] * 10);
                (out[6], out[7]) = (self.faults as u16, (self.faults >> 16) as u16);
                registers(&out)
            }
            (0x21, 4, true) if two(2) == 0x8100 => {
                let said = self.coil.as_mut().map_or(vec![0; 122], Coil::fetched);
                registers(&said)
            }
            (0xdf, 4, true) if self.coil.as_ref().is_some_and(|it| it.proven) => {
                let on = self.coil.as_ref().map_or([false; 2], |it| it.on);
                registers(&[u16::from(on[0]) | u16::from(on[1]) << 1, 0])
            }
            (0xdc, kind @ (3 | 4), true) => {
                let taken = core::mem::replace(&mut self.is_taken, true);
                let Some(mmu) = self
                    .mmu
                    .as_mut()
                    .filter(|it| it.there && self.config[9] != 0 && self.config[10] != 0)
                else {
                    return Vec::new();
                };
                let all = (two(2)..two(2) + two(4)).map(|at| match (at, kind) {
                    (254, 3) => u16::from(if taken { b'A' } else { b'R' }),
                    _ => mmu.reads(at),
                });
                let all: Vec<u16> = all.collect();
                let mut out = vec![0xdc, kind, 2 * all.len() as u8];
                all.iter().for_each(|one| out.extend(one.to_be_bytes()));
                sealed(out)
            }
            (0xdc, 16, true) => {
                let Some(mmu) = self
                    .mmu
                    .as_mut()
                    .filter(|it| it.there && self.config[9] != 0 && self.config[10] != 0)
                else {
                    return Vec::new();
                };
                self.is_taken = mmu.writes(two(2), two(7));
                sealed(all[..6].to_vec())
            }
            (0xdd, 4, true) if two(2) == 0x8000 && two(4) == 63 && self.reader.there => {
                let mut out = vec![0xdd, 4, 126];
                let event = self.reader.event();
                event.iter().for_each(|one| out.extend(one.to_be_bytes()));
                sealed(out)
            }
            (0xdd, 16, true) if self.reader.there => {
                let values: Vec<u16> = (0..usize::from(two(4))).map(|i| two(7 + 2 * i)).collect();
                match self.reader.told(two(2), &values) {
                    true => sealed(all[..6].to_vec()),
                    false => Vec::new(),
                }
            }
            (at @ (0x21 | 0xdb | 0xdf), 16, true) => {
                let count = usize::from(two(4));
                let values: Vec<u16> = (0..count).map(|i| two(7 + 2 * i)).collect();
                match (at, two(2)) {
                    (0x21, 0x9000) => self.config.copy_from_slice(&values),
                    (0x21, 0x9200) if values[0] == 3 => {
                        let is_it = values[..4] == [3, 0x5678, 0x1234, 0] && values[4..] == print();
                        self.coil.as_mut().expect("it asked").proven = is_it;
                    }
                    (0xdf, 0x9000) if self.coil.as_ref().is_some_and(|it| it.proven) => {
                        let coil = self.coil.as_mut().expect("it is there");
                        coil.on = [values[0] != 0, values[1] != 0];
                        if !coil.on[1] {
                            coil.sends();
                        }
                    }
                    (0x21, 0x9200) => {
                        let is_it = values[..4] == [1, 0x5678, 0x1234, 0] && values[4..] == print();
                        self.proven = is_it;
                        self.quiet = 0;
                    }
                    (0xdb, 0x9000) if self.proven => self.bed_config.copy_from_slice(&values),
                    (0xdb, 0x9100) if self.proven => self.light.copy_from_slice(&values),
                    _ => return Vec::new(),
                }
                sealed(all[..6].to_vec())
            }
            _ => Vec::new(),
        }
    }
}

impl Prusa {
    /// Another number whenever what is there is another.
    fn list(&self) -> u16 {
        1 + u16::from(self.proven)
            + 4 * u16::from(self.reader.there)
            + 2 * u16::from(self.coil.as_ref().is_some_and(|it| it.proven))
    }
}

/// What [`FIRMWARE`] is made out to be with the salt that is always the same here.
pub fn made_out(salt: u32) -> [u8; 32] {
    // No SHA-256, which `hs-shop` tests: only that what one says gets to the other.
    let mut out = [0; 32];
    for (i, to) in out.iter_mut().enumerate() {
        *to = FIRMWARE[i % FIRMWARE.len()] ^ salt.to_le_bytes()[i % 4];
    }
    out
}

fn print() -> Vec<u16> {
    let two = |two: &[u8; 2]| u16::from_le_bytes(*two);
    made_out(0x1234_5678)
        .as_chunks::<2>()
        .0
        .iter()
        .map(two)
        .collect()
}
