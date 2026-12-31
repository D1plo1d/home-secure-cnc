// SPDX-License-Identifier: GPL-3.0-only

//! The head of Prusa's INDX, made up out of what Prusa's code for it does with what it is told
//! (Prusa-Firmware-Buddy 9.2.0, `src/puppy/indx_head`, `src/module/indx_head`), and, for how a nozzle gets hot, out of
//! hyiger's (<https://github.com/hyiger/coreone-indx-klipper>, `coreone/test/indx/head_sim.py`).

use crate::prusa::sealed;
use std::collections::VecDeque;

/// How warm the room is, °C.
const ROOM: f64 = 25.0;
/// How often its load cell's chip says something, by its own clock, in microseconds.
const EVERY: f64 = 1e6 / 366.0;
/// Its clock goes so much too fast.
const DRIFT: f64 = 200e-6;
/// What of that waits until somebody asks.
const WAITS: usize = 32;
/// Milliseconds without hearing anything, and it starts anew.
const QUIET: u32 = 900;
const PRINT: [u8; 32] = [0xa5; 32];
/// Prusa's numbers for what was wrong.
const WATCHDOG: u16 = 1 << 8;
const PIN: u16 = 1 << 9;
const POWER: u16 = 1 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    Loader,
    /// Its firmware starts, for so many milliseconds more.
    Starts(u32),
    Runs,
}

/// It.
pub struct Indx {
    /// It answers.
    pub there: bool,
    /// Whether there is a nozzle in it.
    pub nozzle: bool,
    /// How hot that is, °C.
    pub temp: f64,
    /// How much of what is put in heats it.
    pub gain: f64,
    /// How much of how much hotter it is than the room it sees.
    pub shows: f64,
    /// How fast filament goes through, in mm/s.
    pub feeds: f64,
    /// What is wrong with it, by Prusa's numbers.
    pub faults: u16,
    /// Its fans do not turn.
    pub stands: [bool; 2],
    /// What it was told last: Prusa's registers from 0xe000 on.
    pub config: [u16; 13],
    /// How often its firmware has been started.
    pub starts: u32,
    is: Is,
    held: bool,
    powered: bool,
    address: u8,
    /// Until when it makes out what its firmware is.
    busy: u32,
    has_print: bool,
    ms: u32,
    quiet: u32,
    /// What it takes off from how hot the nozzle looks, °C.
    offset: f64,
    was: f64,
    rate: f64,
    power: f64,
    energy: f64,
    /// When it was told last to look for a nozzle anew.
    asked: u32,
    /// When the next sample is due, by its own clock, and those that wait.
    next: f64,
    samples: VecDeque<(u32, i32)>,
    /// What its accelerometer has measured that nobody has asked for yet, as it sends that.
    shook: VecDeque<u32>,
    /// It takes 1600 a second: `SAMPLE_RATE` of `klippy/extras/indx_accelerometer.py`. That is half of what there is.
    skips: bool,
    /// What gets lost as nobody has asked for it.
    pub lost: u32,
}

impl Default for Indx {
    fn default() -> Self {
        Self {
            there: true,
            nozzle: true,
            temp: ROOM,
            gain: 0.94,
            shows: 1.0,
            feeds: 0.0,
            faults: POWER,
            stands: [false; 2],
            config: [0; 13],
            starts: 0,
            is: Is::Loader,
            held: false,
            powered: false,
            address: 0,
            busy: 0,
            has_print: false,
            ms: 0,
            quiet: 0,
            offset: 0.0,
            was: ROOM,
            rate: 0.0,
            power: 0.0,
            energy: 0.0,
            asked: 0,
            next: 0.0,
            samples: VecDeque::new(),
            shook: VecDeque::new(),
            skips: false,
            lost: 0,
        }
    }
}

impl Indx {
    /// How it is shaken, along X, Y and Z of the printer, in thousandths of what falls.
    pub(crate) fn shook(&mut self, all: &[[f64; 3]]) {
        if !self.runs() || self.config[10] & 1 == 0 {
            return self.shook.clear();
        }
        for [x, y, z] in all {
            self.skips = !self.skips;
            if self.skips {
                continue;
            }
            // The chip stands upright in it.
            let ten = |is: f64| (is / 3.906).clamp(-512.0, 511.0) as i32 as u32 & 0x3ff;
            self.shook
                .push_back(ten(*x) | ten(-z) << 10 | ten(*y) << 20);
        }
        while self.shook.len() > 64 {
            self.shook.pop_front();
            if let Some(next) = self.shook.front_mut() {
                *next |= 1 << 30;
            }
        }
    }

    /// Its firmware runs.
    pub fn runs(&self) -> bool {
        self.is == Is::Runs
    }

    /// How hot its nozzle looks, °C.
    fn looks(&self) -> f64 {
        ROOM + (self.temp - ROOM) * self.shows
    }

    /// Whether it heats.
    pub fn heats(&self) -> bool {
        self.power > 0.0
    }

    /// It starts anew, for that reason.
    pub fn starts_anew(&mut self, why: u16) {
        (self.is, self.address, self.has_print) = (Is::Loader, 0, false);
        (self.config, self.power, self.quiet) = ([0; 13], 0.0, 0);
        self.samples.clear();
        self.faults |= why;
    }

    /// The pin that holds it in reset.
    pub(crate) fn hold(&mut self, held: bool) {
        if held && !self.held {
            self.starts_anew(PIN);
        }
        self.held = held;
    }

    /// What its clock says at so many microseconds.
    fn clock(us: f64) -> f64 {
        4.29e9 + us * (1.0 + DRIFT)
    }

    /// Goes on by a millisecond from so many microseconds on. In the one before that its load cell has said first this and
    /// then that.
    pub(crate) fn run(&mut self, us: f64, powered: bool, [before, now]: [f64; 2]) {
        self.ms += 1;
        if powered && !self.powered {
            self.starts_anew(POWER);
        }
        self.powered = powered;
        self.quiet += 1;
        match self.is {
            Is::Starts(0) => {
                (self.is, self.quiet) = (Is::Runs, 0);
                self.starts += 1;
                self.asked = self.ms;
            }
            Is::Starts(ms) => self.is = Is::Starts(ms - 1),
            Is::Runs if self.quiet > QUIET => self.starts_anew(WATCHDOG),
            _ => {}
        }
        let target = f64::from(self.config[0]).min(300.0);
        let fan = f64::from(self.config[1] & 0xff) / 255.0;
        let want = f64::from(self.config[7] as i16) * 0.01;
        self.offset += (want - self.offset) / 6000.0;
        let on = self.runs() && powered && !self.held && self.nozzle && target > 0.0;
        self.power = match on {
            true => ((target - (self.looks() - self.offset)) * 100.0 / 255.0).clamp(0.0, 1.0),
            false => 0.0,
        };
        self.energy += self.power * 60.0 * 1000.0;
        let loses = 1.0 / 30.0 + fan.sqrt() / 145.0 + 6.1 * self.feeds * 0.001;
        let gets = self.power * 60.0 * self.gain - loses * (self.temp - ROOM);
        self.temp += gets / 1.68 * 0.001;
        if self.ms.is_multiple_of(100) {
            self.rate = (self.looks() - self.was) * 10.0;
            self.was = self.looks();
        }
        let [start, end] = [us - 1000.0, us].map(Self::clock);
        self.next = self.next.max(start);
        while self.next < end {
            let counts = before + (now - before) * (self.next - start) / 1000.0;
            // It is never quite the same.
            let noise = f64::from(self.ms.wrapping_mul(2_654_435_761) >> 27) - 15.5;
            let which = (self.next % 4_294_967_296.0) as u32;
            self.next += EVERY;
            if !self.runs() || self.config[9] == 0 {
                continue;
            }
            if self.samples.len() == WAITS {
                self.lost += 1;
                continue;
            }
            self.samples.push_back((which, (counts + noise) as i32));
        }
    }

    /// Something was said on the wire, and is whole. What it answers.
    pub(crate) fn hears(&mut self, us: f64, all: &[u8]) -> Option<Vec<u8>> {
        if !self.there || !self.powered || self.held {
            return None;
        }
        self.quiet = 0;
        let two = |i: usize| u16::from_be_bytes([all[i], all[i + 1]]);
        let loader = |bytes: &[u8]| {
            let mut out = vec![all[0], 0, bytes.len() as u8];
            out.extend(bytes);
            Some(sealed(out))
        };
        if self.is == Is::Loader {
            if all[..2] == [0, 1] && self.address == 0 {
                self.address = all[2];
                return None;
            }
            if self.address == 0 || all[0] != self.address || self.ms < self.busy {
                return None;
            }
            return match all[1] {
                0x00 => loader(&[3, 2]),
                0x03 => loader(&[45, 0, 7, 0, 3, 0, 3, 0, 0, 0x90, 0]),
                0x0f => {
                    (self.busy, self.has_print) = (self.ms + 600, true);
                    None
                }
                0x0e if self.has_print => loader(&PRINT),
                0x05 => {
                    let is_it = self.has_print && all[6..] == PRINT;
                    if is_it {
                        self.is = Is::Starts(30);
                    }
                    loader(&[u8::from(is_it)])
                }
                _ => None,
            };
        }
        if self.is != Is::Runs || all[0] != 0x22 {
            return None;
        }
        match all[1] {
            4 if two(2) == 0x8060 => {
                // It has heard all of that only then.
                let registers = self.says(us + (all.len() + 2) as f64 * 43.4);
                let count = usize::from(two(4));
                let mut out = vec![0x22, 4, 2 * count as u8];
                registers[..count]
                    .iter()
                    .for_each(|one| out.extend(one.to_be_bytes()));
                Some(sealed(out))
            }
            16 if two(2) == 0xe000 && two(4) == 13 => {
                let was = self.config;
                self.config = std::array::from_fn(|i| two(7 + 2 * i));
                if was[8] != self.config[8] {
                    self.asked = self.ms;
                }
                self.faults &= !self.config[11];
                Some(sealed(all[..6].to_vec()))
            }
            24 => {
                let mut stream = Vec::new();
                while stream.len() + 9 <= 62
                    && let Some((when, counts)) = self.samples.pop_front()
                {
                    stream.push(2);
                    stream.extend(when.to_le_bytes());
                    stream.extend(counts.to_le_bytes());
                }
                while stream.len() + 9 <= 62 && self.shook.len() > 1 {
                    stream.push(4);
                    let two = self.shook.drain(..2);
                    two.for_each(|one| stream.extend(one.to_le_bytes()));
                }
                if stream.len() % 2 == 1 {
                    stream.push(0);
                }
                let registers = stream.len() as u16 / 2;
                let mut out = vec![0x22, 24];
                out.extend((2 + 2 * registers).to_be_bytes());
                out.extend(registers.to_be_bytes());
                out.extend(stream.chunks(2).flat_map(|two| [two[1], two[0]]));
                Some(sealed(out))
            }
            _ => Some(sealed(vec![0x22, all[1] | 0x80, 2])),
        }
    }

    fn says(&self, us: f64) -> [u16; 26] {
        let mut out = [0; 26];
        let hundredths = |temp: f64| (temp * 100.0) as i16 as u16;
        let fan = self.config[1] & 0xff;
        let clock = (Self::clock(us) % 4_294_967_296.0) as u32;
        let energy = self.energy as u64 as u32;
        out[0] = self.faults;
        out[1] = hundredths(self.looks());
        out[2] = hundredths(self.looks() - self.offset);
        out[3] = hundredths(self.rate.clamp(-300.0, 300.0));
        out[4] = (self.power * 255.0) as u16;
        (out[5], out[6]) = (energy as u16, (energy >> 16) as u16);
        out[7] = hundredths(ROOM);
        (out[8], out[9]) = (38, 41);
        let full = fan >= 250;
        out[10] = if full && !self.stands[0] { fan * 30 } else { 0 };
        out[11] = fan;
        out[13] = u16::from(!(full && self.stands[0]));
        let cools = self.config[0] > 0 || self.temp > 50.0;
        out[14] = if cools && !self.stands[1] { 10_200 } else { 0 };
        out[15] = if cools { 255 } else { 0 };
        out[17] = u16::from(!(cools && self.stands[1]));
        out[18] = 24_100;
        (out[19], out[20]) = (clock as u16, (clock >> 16) as u16);
        out[21] = match self.ms > self.asked + 150 {
            true => 2 - u16::from(self.nozzle),
            false => 0,
        };
        out[22] = self.config[8];
        out[23] = 1;
        out[24] = if self.nozzle { 80 } else { 0 };
        out[25] = (self.power * 2100.0) as u16;
        out
    }
}
