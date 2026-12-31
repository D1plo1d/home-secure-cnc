// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is at the front of one of Prusa's that is not there: its display, its knob and a finger. The board draws into a file
//! that this one reads, and reads where the finger is there.

use hs_boards::{FRONT, Fronts};
use std::collections::VecDeque;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

const PICTURE: u64 = FRONT[0] as u64 * FRONT[1] as u64 * 3;

/// See the top.
pub struct Front {
    file: File,
    path: PathBuf,
    /// The pins of the knob: how they are, and how they will be, each for some milliseconds.
    pub(crate) pins: [u8; 3],
    is: u8,
    turns: VecDeque<u8>,
    since: u8,
}

impl Front {
    /// With what the board is told of it.
    pub(crate) fn new(front: &Fronts, number: impl Fn(&str) -> u8) -> (Self, String) {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let which = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("front-{}-{which}", std::process::id()));
        let options = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path);
        let file = options.expect("there is room for a picture");
        file.set_len(PICTURE + 20).expect("there is room for it");
        file.write_all_at(&1u16.to_le_bytes(), PICTURE + 12)
            .expect("there is room");
        let two = front
            .finger
            .as_ref()
            .and_then(|[pair, _]| pair.soft.as_ref());
        let two = two.map_or([255; 2], |soft| [0, 1].map(|i| number(&soft[i].name)));
        let argument = format!(
            "front={},{},{},{},{},{}",
            number(&front.cs.name),
            number(&front.dc.name),
            number(&front.reset.name),
            two[0],
            two[1],
            path.display()
        );
        let pins = front.knob.as_ref();
        let pins = pins.map_or([255; 3], |pins| [0, 1, 2].map(|i| number(&pins[i].name)));
        let new = Self {
            file,
            path,
            pins,
            is: 7,
            turns: VecDeque::new(),
            since: 0,
        };
        (new, argument)
    }

    fn get(&self, at: u64) -> u16 {
        let mut bytes = [0; 2];
        self.file
            .read_exact_at(&mut bytes, PICTURE + at)
            .expect("it is there");
        u16::from_le_bytes(bytes)
    }

    fn put(&self, at: u64, value: u16) {
        self.file
            .write_all_at(&value.to_le_bytes(), PICTURE + at)
            .expect("it is there");
    }

    /// Red, green and blue of each pixel, row by row.
    pub fn picture(&self) -> Vec<u8> {
        let mut out = vec![0; PICTURE as usize];
        self.file.read_exact_at(&mut out, 0).expect("it is there");
        out
    }

    /// How bright it is, or zero if it is off.
    pub fn light(&self) -> u8 {
        let [is_on, light] = self.get(0).to_le_bytes();
        light * is_on
    }

    /// What was done wrong with it: anything at all.
    pub fn wrong(&self) -> u16 {
        self.get(2)
    }

    /// How much was on its way to it at most: there is room for 512.
    pub fn most(&self) -> u16 {
        self.get(4)
    }

    /// Puts a finger there, or takes it away.
    pub fn touch(&self, at: Option<(u16, u16)>) {
        if let Some((x, y)) = at {
            self.put(8, x);
            self.put(10, y);
        }
        self.put(6, u16::from(at.is_some()));
    }

    /// Whether anything feels a finger.
    pub fn feels(&self, is_there: bool) {
        self.put(12, u16::from(is_there));
    }

    /// Turns the knob by so many clicks to the right.
    pub fn turn(&mut self, clicks: i32) {
        for _ in 0..clicks.abs() {
            let last = self.turns.back().copied().unwrap_or(self.is);
            // The second of them goes first to the right.
            let first = if clicks > 0 { 2 } else { 1 };
            self.turns.extend([last ^ first, last ^ 3]);
        }
    }

    /// Presses the knob for a moment.
    pub fn press(&mut self) {
        let last = self.turns.back().copied().unwrap_or(self.is);
        self.turns.extend([last & 3, last | 4]);
    }

    /// A millisecond later: how its pins are.
    pub(crate) fn step(&mut self) -> u8 {
        self.since += 1;
        if self.since >= 12 {
            self.since = 0;
            self.is = self.turns.pop_front().unwrap_or(self.is);
        }
        self.is
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
