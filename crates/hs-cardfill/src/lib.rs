// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fills the SD card in a printer over its USB cable, as `flash-it.sh` does.
//!
//! What goes on the card is too large for the printer's firmware, and the firmware takes
//! nothing over the cable. So a small program is flashed first (`firmware/card`), with the files
//! beside it in the part of the flash where the firmware will be: a [`stage`]. It copies them to
//! the card with [`fill`], and then the firmware itself is flashed over both. The printer's own
//! settings, further back in the flash, stay as they are.
//!
//! ```text
//! stage = "PSC1" ‖ how many[4] ‖ entry × n, to a whole sector ‖ (file, to a whole sector) × n
//! entry = name[12], filled up with zeros ‖ length[4] ‖ SHA-256[32]
//! ```
//!
//! The numbers have the lowest byte first. The files are put in the directory [`DIRECTORY`]
//! of the card's root. What is there already is left alone, and nothing else is touched.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use embedded_sdmmc::{
    BlockDevice, Error, Mode, RawDirectory, TimeSource, Timestamp, VolumeIdx, VolumeManager,
};
use sha2::{Digest, Sha256};

/// Where the files go, and where the printer looks for them: `hs_shop::BESIDE`.
pub const DIRECTORY: &str = "PRINTSPL";

/// Where a stage is in the flash: a megabyte is left for the program before it.
pub const STAGE_AT: u32 = 0x11_0000;
/// Where it has to end: there the printer's own data begins (`firmware/partitions/16mb.csv`).
pub const STAGE_END: u32 = 0xe1_0000;

const SECTOR: usize = 4096;
const MAGIC: [u8; 4] = *b"PSC1";
const NAME: usize = 12;
const ENTRY: usize = NAME + 4 + 32;
/// Files that there may be.
const MOST: usize = (SECTOR - 8) / ENTRY;

/// One of the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What it is called on the card, as FAT's short names are: `NAME.EXT`.
    pub name: String,
    /// How long it is.
    pub len: u32,
    /// Its SHA-256.
    pub sha: [u8; 32],
}

/// Why the card is not filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// What was flashed cannot be read, or is not what it was.
    Stage,
    /// No card answers.
    NoCard,
    /// The card is not formatted as FAT16 or FAT32.
    Format,
    /// There is no room on it, or none can be taken.
    Full,
    /// It cannot be written to, or gives back something else than was written.
    Card,
}

impl Trouble {
    /// What to do about it.
    pub fn advice(self) -> &'static str {
        match self {
            Self::Stage => "The files did not get to the chip whole. Run the script again.",
            Self::NoCard => {
                "No SD card answers. Is one in the holder, and is that wired as firmware/README.md says?"
            }
            Self::Format => {
                "The SD card is not formatted as FAT32. Format it on a computer (cards over 32 GB are sold as exFAT), and run the script again."
            }
            Self::Full | Self::Card => {
                "The SD card cannot be written to. Is its switch on “lock”, or has it less than 5 MB free? Otherwise try another card."
            }
        }
    }
}

impl<E: core::error::Error> From<Error<E>> for Trouble {
    fn from(error: Error<E>) -> Self {
        match error {
            Error::DiskFull | Error::NotEnoughSpace => Self::Full,
            Error::FormatError(_) | Error::NoSuchVolume | Error::Unsupported => Self::Format,
            _ => Self::Card,
        }
    }
}

/// Puts files together for the flash. `None` if they do not fit, or have names that FAT has not.
pub fn stage(files: &[(&str, &[u8])]) -> Option<Vec<u8>> {
    let mut head = MAGIC.to_vec();
    head.extend((files.len() as u32).to_le_bytes());
    let mut rest = Vec::new();
    for (name, bytes) in files {
        if name.is_empty() || name.len() > NAME {
            return None;
        }
        let mut called = [0; NAME];
        called[..name.len()].copy_from_slice(name.as_bytes());
        head.extend(called);
        head.extend(u32::try_from(bytes.len()).ok()?.to_le_bytes());
        head.extend::<[u8; 32]>(Sha256::digest(bytes).into());
        rest.extend_from_slice(bytes);
        rest.resize(rest.len().next_multiple_of(SECTOR), 0xff);
    }
    if files.len() > MOST {
        return None;
    }
    head.resize(SECTOR, 0xff);
    head.extend(rest);
    (head.len() <= (STAGE_END - STAGE_AT) as usize).then_some(head)
}

/// What is in a stage, by its first sector.
fn entries(head: &[u8]) -> Option<Vec<Entry>> {
    let (magic, rest) = head.split_first_chunk::<4>()?;
    let (count, rest) = rest.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count) as usize;
    if *magic != MAGIC || count > MOST {
        return None;
    }
    let read = |entry: &[u8; ENTRY]| {
        let (name, rest) = entry.split_at(NAME);
        let end = name.iter().position(|b| *b == 0).unwrap_or(NAME);
        Some(Entry {
            name: core::str::from_utf8(&name[..end]).ok()?.into(),
            len: u32::from_le_bytes(rest[..4].try_into().ok()?),
            sha: rest[4..].try_into().ok()?,
        })
    };
    rest.as_chunks::<ENTRY>()
        .0
        .iter()
        .take(count)
        .map(read)
        .collect()
}

/// Files are dated the first of January 1980, FAT's beginning.
struct NoClock;

impl TimeSource for NoClock {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp {
            year_since_1970: 10,
            zero_indexed_month: 0,
            zero_indexed_day: 0,
            hours: 0,
            minutes: 0,
            seconds: 0,
        }
    }
}

type Files<B> = VolumeManager<B, NoClock, 2, 1, 1>;

/// Copies what is in a stage to a card, and reads it back. `read` fills a buffer with what is
/// at a place of the stage, and says whether it could; `said` hears the name of each file and
/// whether it was there before. How many files are on the card.
pub fn fill<B: BlockDevice>(
    card: B,
    mut read: impl FnMut(u32, &mut [u8]) -> bool,
    mut said: impl FnMut(&str, bool),
) -> Result<usize, Trouble> {
    let mut buffer = vec![0; SECTOR];
    if !read(0, &mut buffer) {
        return Err(Trouble::Stage);
    }
    let entries = entries(&buffer).ok_or(Trouble::Stage)?;
    let files: Files<B> = VolumeManager::new_with_limits(card, NoClock, 0);
    let volume = files.open_raw_volume(VolumeIdx(0))?;
    let root = files.open_root_dir(volume)?;
    let directory = match files.open_dir(root, DIRECTORY) {
        Err(Error::NotFound) => {
            files.make_dir_in_dir(root, DIRECTORY)?;
            files.open_dir(root, DIRECTORY)?
        }
        found => found?,
    };
    let mut start = SECTOR as u32;
    for entry in &entries {
        // Is what was flashed whole? Nothing half is to be on the card.
        let mut sum = Sha256::new();
        for at in (0..entry.len).step_by(SECTOR) {
            let piece = &mut buffer[..SECTOR.min((entry.len - at) as usize)];
            if !read(start + at, piece) {
                return Err(Trouble::Stage);
            }
            sum.update(piece);
        }
        if sum.finalize()[..] != entry.sha {
            return Err(Trouble::Stage);
        }
        let there = is_there(&files, directory, entry, &mut buffer)?;
        if !there {
            let name = entry.name.as_str();
            let file = files.open_file_in_dir(directory, name, Mode::ReadWriteCreateOrTruncate)?;
            for at in (0..entry.len).step_by(SECTOR) {
                let piece = &mut buffer[..SECTOR.min((entry.len - at) as usize)];
                if !read(start + at, piece) {
                    return Err(Trouble::Stage);
                }
                files.write(file, piece)?;
            }
            files.close_file(file)?;
            if !is_there(&files, directory, entry, &mut buffer)? {
                return Err(Trouble::Card);
            }
        }
        said(&entry.name, there);
        start += entry.len.next_multiple_of(SECTOR as u32);
    }
    files.close_dir(directory)?;
    files.close_dir(root)?;
    files.close_volume(volume)?;
    Ok(entries.len())
}

/// Whether a file is on the card, all of it.
fn is_there<B: BlockDevice>(
    files: &Files<B>,
    directory: RawDirectory,
    entry: &Entry,
    buffer: &mut [u8],
) -> Result<bool, Trouble> {
    let file = match files.open_file_in_dir(directory, entry.name.as_str(), Mode::ReadOnly) {
        Err(Error::NotFound) => return Ok(false),
        file => file?,
    };
    let mut same = files.file_length(file)? == entry.len;
    let mut sum = Sha256::new();
    let mut left = if same { entry.len as usize } else { 0 };
    while left > 0 {
        let count = left.min(buffer.len());
        match files.read(file, &mut buffer[..count]) {
            Ok(0) | Err(Error::EndOfFile | Error::BadCluster) => break,
            Ok(count) => {
                sum.update(&buffer[..count]);
                left -= count;
            }
            Err(error) => return Err(error.into()),
        }
    }
    same &= left == 0 && sum.finalize()[..] == entry.sha;
    files.close_file(file)?;
    Ok(same)
}
