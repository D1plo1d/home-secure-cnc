// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cards of a computer's making are filled, and read with another implementation of FAT.

use embedded_sdmmc::{Block, BlockCount, BlockDevice, BlockIdx};
use hs_cardfill::{DIRECTORY, STAGE_AT, STAGE_END, Trouble, fill, stage};
use std::cell::{Cell, RefCell};
use std::io::{Cursor, Read, Write};

/// Where the partition begins, in bytes.
const START: usize = 2048 * 512;

/// A card, and after how many more written sectors it takes no more.
struct Card(RefCell<Vec<u8>>, Cell<u64>);

#[derive(Debug)]
struct Stuck;
impl std::fmt::Display for Stuck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stuck")
    }
}
impl std::error::Error for Stuck {}

impl BlockDevice for &Card {
    type Error = Stuck;
    fn read(&self, blocks: &mut [Block], start: BlockIdx) -> Result<(), Stuck> {
        let bytes = self.0.borrow();
        for (i, block) in blocks.iter_mut().enumerate() {
            let at = (start.0 as usize + i) * 512;
            block
                .contents
                .copy_from_slice(bytes.get(at..at + 512).ok_or(Stuck)?);
        }
        Ok(())
    }
    fn write(&self, blocks: &[Block], start: BlockIdx) -> Result<(), Stuck> {
        for (i, block) in blocks.iter().enumerate() {
            self.1.set(self.1.get().checked_sub(1).ok_or(Stuck)?);
            let at = (start.0 as usize + i) * 512;
            self.0.borrow_mut()[at..at + 512].copy_from_slice(&block.contents);
        }
        Ok(())
    }
    fn num_blocks(&self) -> Result<BlockCount, Stuck> {
        Ok(BlockCount((self.0.borrow().len() / 512) as u32))
    }
}

type Fat<'a> = fatfs::FileSystem<Cursor<&'a mut [u8]>>;

impl Card {
    /// A card of so many MB, with somebody's photo on it.
    fn new(megabytes: usize, kind: fatfs::FatType) -> Self {
        let mut bytes = vec![0; START + (megabytes << 20)];
        let sectors = ((bytes.len() - START) / 512) as u32;
        let is_32 = kind == fatfs::FatType::Fat32;
        let entry = &mut bytes[446..462];
        entry[4] = if is_32 { 0x0c } else { 0x0e };
        entry[8..12].copy_from_slice(&2048u32.to_le_bytes());
        entry[12..].copy_from_slice(&sectors.to_le_bytes());
        bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
        let options = fatfs::FormatVolumeOptions::new().fat_type(kind);
        let options = if is_32 {
            options.bytes_per_cluster(512)
        } else {
            options
        };
        fatfs::format_volume(Cursor::new(&mut bytes[START..]), options).unwrap();
        let card = Self(RefCell::new(bytes), Cell::new(u64::MAX));
        card.with(|fs| {
            let mut photo = fs.root_dir().create_file("photo of the cat.jpg").unwrap();
            photo.write_all(&[7; 100_000]).unwrap();
        });
        card
    }

    fn with<R>(&self, f: impl FnOnce(&Fat<'_>) -> R) -> R {
        let mut bytes = self.0.borrow_mut();
        let disk = Cursor::new(&mut bytes[START..]);
        f(&fatfs::FileSystem::new(disk, fatfs::FsOptions::new()).unwrap())
    }

    /// What another implementation finds in a file of the directory.
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.with(|fs| {
            let mut out = Vec::new();
            let path = format!("{DIRECTORY}/{name}");
            fs.root_dir()
                .open_file(&path)
                .ok()?
                .read_to_end(&mut out)
                .ok()?;
            Some(out)
        })
    }
}

fn some(len: usize, of: u32) -> Vec<u8> {
    (0..len as u32)
        .map(|i| (i.wrapping_mul(0x9e37_79b9).rotate_left(7) ^ of) as u8)
        .collect()
}

fn from(stage: &[u8]) -> impl FnMut(u32, &mut [u8]) -> bool {
    |at, out| {
        let Some(bytes) = stage.get(at as usize..at as usize + out.len()) else {
            return false;
        };
        out.copy_from_slice(bytes);
        true
    }
}

fn run(card: &Card, stage: &[u8]) -> (Result<usize, Trouble>, Vec<(String, bool)>) {
    let mut said = Vec::new();
    let done = fill(card, from(stage), |name, was| said.push((name.into(), was)));
    (done, said)
}

#[test]
fn what_was_flashed_is_on_the_card() {
    let files = [
        ("ONE.SLI", some(700_001, 1)),
        ("TWO.SLI", some(4096, 2)),
        ("LONGNAME.SLI", some(1, 3)),
        ("NONE.SLI", Vec::new()),
    ];
    let of = |files: &[(&'static str, Vec<u8>)]| {
        let files: Vec<_> = files.iter().map(|(n, b)| (*n, &b[..])).collect();
        stage(&files).unwrap()
    };
    let first = of(&files);
    for kind in [fatfs::FatType::Fat16, fatfs::FatType::Fat32] {
        let card = Card::new(40, kind);
        let (done, said) = run(&card, &first);
        assert_eq!(done, Ok(4));
        assert!(said.iter().all(|(_, was)| !was));
        for (name, bytes) in &files {
            assert!(card.get(name).as_ref() == Some(bytes), "{name}");
        }
        // Again: nothing is written but how much room there is. And a newer one takes the old one's place, longer or
        // shorter, whichever has gone wrong.
        card.1.set(2);
        assert_eq!(run(&card, &first).0, Ok(4));
        card.1.set(u64::MAX);
        let mut newer = files.clone();
        newer[0].1 = some(300_000, 9);
        newer[1].1 = some(9000, 9);
        let (done, said) = run(&card, &of(&newer));
        assert_eq!(done, Ok(4));
        let was: Vec<bool> = said.iter().map(|(_, was)| *was).collect();
        assert_eq!(was, [false, false, true, true]);
        for (name, bytes) in &newer {
            assert!(card.get(name).as_ref() == Some(bytes), "{name}");
        }
        let photo = card.with(|fs| {
            let mut out = Vec::new();
            let mut file = fs.root_dir().open_file("photo of the cat.jpg").unwrap();
            file.read_to_end(&mut out).unwrap();
            out
        });
        assert!(photo == [7; 100_000]);
    }
}

#[test]
fn it_says_what_is_wrong() {
    let (long, short) = (some(3_000_000, 1), some(10, 2));
    let good = stage(&[("ONE.SLI", &long), ("TWO.SLI", &short)]).unwrap();
    let small = Card::new(8, fatfs::FatType::Fat16);
    small.with(|fs| {
        let mut film = fs.root_dir().create_file("film").unwrap();
        film.write_all(&vec![1; 6 << 20]).unwrap();
    });
    assert_eq!(run(&small, &good).0, Err(Trouble::Full));
    let card = Card::new(40, fatfs::FatType::Fat32);
    card.1.set(500);
    assert!(matches!(
        run(&card, &good).0,
        Err(Trouble::Card | Trouble::Full)
    ));
    // Which is made good by trying again.
    card.1.set(u64::MAX);
    assert_eq!(run(&card, &good).0, Ok(2));
    assert!(card.get("ONE.SLI") == Some(long));

    // One bit is wrong in the flash, and so none of that file is on the card.
    let card = Card::new(40, fatfs::FatType::Fat32);
    let mut wrong = good.clone();
    wrong[4096 + 2_000_000] ^= 4;
    assert_eq!(run(&card, &wrong).0, Err(Trouble::Stage));
    assert_eq!(card.get("ONE.SLI"), None);
    // Nothing was flashed, or not all of it.
    assert_eq!(run(&card, &[0xff; 8192]).0, Err(Trouble::Stage));
    assert_eq!(run(&card, &good[..100_000]).0, Err(Trouble::Stage));
    assert_eq!(run(&card, &[]).0, Err(Trouble::Stage));
    // A card for a camera, and one that is new.
    let blank = Card(RefCell::new(vec![0; 1 << 20]), Cell::new(u64::MAX));
    assert_eq!(run(&blank, &good).0, Err(Trouble::Format));
    let exfat = Card::new(40, fatfs::FatType::Fat32);
    exfat.0.borrow_mut()[450] = 7;
    assert_eq!(run(&exfat, &good).0, Err(Trouble::Format));

    let room = (STAGE_END - STAGE_AT) as usize;
    assert!(stage(&[("A.SLI", &vec![0; room - 4096])]).is_some());
    assert!(stage(&[("A.SLI", &vec![0; room - 4095])]).is_none());
    assert!(stage(&[("TOO_LONG.SLIC", &[])]).is_none());
}

/// All that a printer needs fits beside the program that writes it.
#[test]
fn all_that_there_is_fits() {
    assert_eq!(DIRECTORY, hs_shop::BESIDE);
    let files: Vec<_> = hs_slicer::FILES
        .iter()
        .map(|file| ("A.SLI", *file))
        .collect();
    let len = stage(&files).expect("room").len();
    assert!(len < (STAGE_END - STAGE_AT) as usize * 4 / 5, "{len}");
}
