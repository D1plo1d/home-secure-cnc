// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `firmware/card` does on the chip, on a computer, for `tools/flash-test.sh`:
//! `board <what is in the flash> <the card, a new one if it is not there>`.

use embedded_sdmmc::{Block, BlockCount, BlockDevice, BlockIdx};
use hs_cardfill::{STAGE_AT, fill};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::{env, path::Path};

/// Where the card's partition begins, and how long it is, in sectors.
const START: u32 = 2048;
const LONG: u32 = 2 << 20;

struct Card(RefCell<File>);

impl BlockDevice for Card {
    type Error = io::Error;
    fn read(&self, blocks: &mut [Block], start: BlockIdx) -> io::Result<()> {
        let mut file = self.0.borrow_mut();
        file.seek(SeekFrom::Start(u64::from(start.0) * 512))?;
        blocks
            .iter_mut()
            .try_for_each(|block| file.read_exact(&mut block.contents))
    }
    fn write(&self, blocks: &[Block], start: BlockIdx) -> io::Result<()> {
        let mut file = self.0.borrow_mut();
        file.seek(SeekFrom::Start(u64::from(start.0) * 512))?;
        blocks
            .iter()
            .try_for_each(|block| file.write_all(&block.contents))
    }
    fn num_blocks(&self) -> io::Result<BlockCount> {
        Ok(BlockCount((self.0.borrow().metadata()?.len() / 512) as u32))
    }
}

/// Only what is in the partition.
struct Partition(File);

impl Read for Partition {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}
impl Write for Partition {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
impl Seek for Partition {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let start = u64::from(START) * 512;
        let to = match to {
            SeekFrom::Start(at) => SeekFrom::Start(start + at),
            other => other,
        };
        Ok(self.0.seek(to)? - start)
    }
}

/// A card of 1 GB, as it is sold.
fn new(path: &Path) -> io::Result<()> {
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    file.set_len(u64::from(START + LONG) * 512)?;
    let mut first = [0; 512];
    first[446 + 4] = 0x0c;
    first[446 + 8..446 + 12].copy_from_slice(&START.to_le_bytes());
    first[446 + 12..446 + 16].copy_from_slice(&LONG.to_le_bytes());
    first[510..].copy_from_slice(&[0x55, 0xaa]);
    file.write_all(&first)?;
    let options = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_sector(512)
        .total_sectors(LONG);
    let mut partition = Partition(file);
    partition.seek(SeekFrom::Start(0))?;
    fatfs::format_volume(partition, options)
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    let flash = File::open(&args[1])?;
    let path = Path::new(&args[2]);
    if !path.exists() {
        new(path)?;
    }
    let card = Card(RefCell::new(
        File::options().read(true).write(true).open(path)?,
    ));
    let read = |at: u32, out: &mut [u8]| flash.read_exact_at(out, u64::from(STAGE_AT + at)).is_ok();
    // As `firmware/card/src/main.rs` says it.
    let done = fill(card, read, |name, was| match was {
        true => println!("card: {name} was there"),
        false => println!("card: {name} is on it"),
    });
    match done {
        Ok(_) => println!("card: done"),
        Err(trouble) => println!("card: failed: {}", trouble.advice()),
    }
    Ok(())
}
