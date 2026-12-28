// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a power cut leaves as it is: where a machine's head is, and what is on its bed. It is
//! written down all the time, as nobody says before it goes: this program is killed.

use crate::bed::Bed;
use motion_sim::machine::Machine;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// How hot something is now that the power has been gone for `SHOP_OFF` seconds, and that was at
/// `was` °C: as a nozzle does it. An hour, if nothing is said.
pub fn cooled(was: f32) -> f32 {
    let off = std::env::var("SHOP_OFF").map_or(3600.0, |off| off.parse().expect("SHOP_OFF"));
    22.0 + (was - 22.0) * f32::exp(-0.012 * off)
}

/// Where the head was, how hot the nozzle and the bed are by now, and what lay on the bed.
pub type Left = ([f64; 3], [f32; 2], Vec<[f32; 5]>);

/// Files for one machine: `head-0` and `bed-0`.
pub struct Leaves {
    head: File,
    bed: File,
    place: PathBuf,
    /// How much of the bed is written.
    lines: usize,
    begun: u32,
}

fn names(dir: &Path, i: usize) -> [PathBuf; 2] {
    ["head", "bed"].map(|name| dir.join(format!("{name}-{i}")))
}

/// What there was, if anything.
pub fn left(dir: &Path, i: usize) -> Option<Left> {
    let [head, bed] = names(dir, i).map(fs::read);
    let (head, bed) = (head.ok()?, bed.ok()?);
    let numbers = |i: usize| {
        Some(f64::from_le_bytes(
            head.get(8 * i..8 * i + 8)?.try_into().ok()?,
        ))
    };
    let lines = bed.as_chunks::<20>().0.iter().map(|line| {
        [0, 1, 2, 3, 4].map(|i| f32::from_le_bytes([0, 1, 2, 3].map(|k| line[4 * i + k])))
    });
    let head = [numbers(0)?, numbers(1)?, numbers(2)?];
    let heat = [numbers(3)?, numbers(4)?].map(|was| cooled(was as f32));
    Some((head, heat, lines.collect()))
}

impl Leaves {
    pub fn new(dir: &Path, i: usize) -> std::io::Result<Self> {
        let [head, place] = names(dir, i);
        let open = |path: &Path| {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(false).open(path)
        };
        Ok(Self {
            head: open(&head)?,
            bed: open(&place)?,
            place,
            lines: usize::MAX,
            begun: 0,
        })
    }

    pub fn write(&mut self, machine: &Machine, bed: &Bed) -> std::io::Result<()> {
        let ([x, y, z, _], [nozzle, plate, ..]) = (machine.position(), machine.blocks);
        let numbers = [x, y, z, nozzle.now.into(), plate.now.into()];
        let bytes: Vec<u8> = numbers.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.head.seek(SeekFrom::Start(0))?;
        self.head.write_all(&bytes)?;
        if self.lines == usize::MAX || self.begun != bed.begun {
            self.bed = File::create(&self.place)?;
            (self.lines, self.begun) = (0, bed.begun);
        }
        let new = bed.since(self.lines);
        self.lines += new.len();
        let bytes: Vec<u8> = new.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        self.bed.write_all(&bytes)
    }
}
