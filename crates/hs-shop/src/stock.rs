// SPDX-License-Identifier: AGPL-3.0-or-later

//! What boards of Prusa's want of the printer's own firmware even if that is no longer the one that runs.
//!
//! The one that heats the bed of a CORE One L from the mains is only listened to after somebody has shown that they
//! know what firmware it has, and so is the coil of an INDX that finds out where a nozzle is: the SHA-256 of some salt and all of that. It is in the file that Prusa's firmware
//! comes in, which its owner puts on the card: `PRUSA/FIRMWARE.BBF`, of the same version that the printer had last.

use crate::shop::Files;
use hs_boards::{Print, Salt};
use sha2::{Digest, Sha256};

/// Where on the card that file is.
const PLACE: (&str, &str) = ("PRUSA", "FIRMWARE.BBF");
/// What comes before the printer's own firmware in it, and where it says how long that is and how new its form is.
const HEAD: u32 = 576;
const LENGTH: usize = 96;
const FORM: usize = 112;
/// Behind that come parts, each with what it is and how long: this one is a `tar` with everything else.
const REST: u8 = 9;
/// A `tar` is made of these.
const BLOCK: u32 = 512;
/// How much is looked at each time, so that nothing else has to wait for long: files, and bytes.
const LOOKS: usize = 16;
const PIECE: usize = 8192;
/// More than that no such firmware is.
const MOST: u32 = 1 << 20;

#[derive(Clone, Debug)]
enum Step {
    /// Through the `tar`, whose rest is here.
    Finds(u32, u32),
    /// Through the file itself.
    Reads(Sha256, u32, u32),
}

/// Somebody at that.
#[derive(Clone, Debug)]
pub(crate) struct Stock {
    /// Which it is, and for which salt.
    pub salt: Salt,
    step: Option<Step>,
}

impl Stock {
    /// For this one.
    pub fn new(salt: Salt, files: &mut dyn Files) -> Self {
        Self {
            salt,
            step: rest(files).map(|(at, end)| Step::Finds(at, end)),
        }
    }

    /// Goes on with that. What has come of it once it is done: nothing if that file is not there, or not what it
    /// should be.
    pub fn work(&mut self, files: &mut dyn Files) -> Option<Option<Print>> {
        let Some(step) = self.step.take() else {
            return Some(None);
        };
        self.step = match step {
            Step::Finds(at, end) => match self.finds(at, end, files) {
                None => return Some(None),
                step => step,
            },
            Step::Reads(mut sum, at, end) => {
                let mut piece = alloc::vec![0; PIECE.min((end - at) as usize)];
                if read(files, at, &mut piece).is_none() {
                    return Some(None);
                }
                sum.update(&piece);
                match at + piece.len() as u32 {
                    at if at == end => return Some(Some(sum.finalize().into())),
                    at => Some(Step::Reads(sum, at, end)),
                }
            }
        };
        None
    }

    fn finds(&self, mut at: u32, end: u32, files: &mut dyn Files) -> Option<Step> {
        for _ in 0..LOOKS {
            let mut head = [0; BLOCK as usize];
            if at + BLOCK > end {
                return None;
            }
            read(files, at, &mut head)?;
            let name = head[..100].split(|byte| *byte == 0).next()?;
            let len = head[124..136].iter().filter(|b| (b'0'..=b'7').contains(b));
            let len = len.fold(0u64, |all, digit| all * 8 + u64::from(digit - b'0'));
            let len = u32::try_from(len).ok()?;
            at += BLOCK;
            if name.ends_with(self.salt.name().as_bytes()) {
                let is_right = (1..=MOST).contains(&len) && len <= end - at;
                let mut sum = Sha256::new();
                sum.update(self.salt.salt.to_le_bytes());
                return is_right.then(|| Step::Reads(sum, at, at + len));
            }
            at = at.checked_add(len.checked_next_multiple_of(BLOCK)?)?;
        }
        Some(Step::Finds(at, end))
    }
}

/// All of that, or nothing.
fn read(files: &mut dyn Files, at: u32, out: &mut [u8]) -> Option<()> {
    let (directory, name) = PLACE;
    (files.read_beside(directory, name, at, out) == out.len()).then_some(())
}

/// Where the `tar` in it begins and ends.
fn rest(files: &mut dyn Files) -> Option<(u32, u32)> {
    let mut head = [0; HEAD as usize];
    read(files, 0, &mut head)?;
    // Before that there were no parts.
    (head[FORM] >= 2).then_some(())?;
    let number = |bytes: &[u8]| Some(u32::from_le_bytes(*bytes.first_chunk()?));
    let mut at = HEAD.checked_add(number(&head[LENGTH..])?)?;
    for _ in 0..32 {
        let mut part = [0; 5];
        read(files, at, &mut part)?;
        let len = number(&part[1..])?;
        at += 5;
        match part[0] {
            0 => return None,
            REST => return Some((at, at.checked_add(len)?)),
            _ => at = at.checked_add(len)?,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    struct Card(Vec<u8>);

    impl Files for Card {
        fn create(&mut self, _: u32, _: u32) -> bool {
            false
        }
        fn write(&mut self, _: u32, _: u32, _: &[u8]) -> bool {
            false
        }
        fn read(&mut self, _: u32, _: u32, _: &mut [u8]) -> usize {
            0
        }
        fn remove(&mut self, _: u32) {}
        fn read_beside(&mut self, _: &str, name: &str, at: u32, out: &mut [u8]) -> usize {
            assert_eq!(name, "FIRMWARE.BBF");
            let rest = self.0.get(at as usize..).unwrap_or(&[]);
            let count = rest.len().min(out.len());
            out[..count].copy_from_slice(&rest[..count]);
            count
        }
    }

    /// As `utils/pack_fw.py` of Prusa's makes them.
    fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, bytes) in files {
            let mut head = [0; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            let len = alloc::format!("{:011o}\0", bytes.len());
            head[124..136].copy_from_slice(len.as_bytes());
            tar.extend(head);
            tar.extend(*bytes);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        tar.extend([0; 1024]);
        let mut out = alloc::vec![0; 576];
        out[96..100].copy_from_slice(&1000u32.to_le_bytes());
        out[112] = 2;
        out.extend([7; 1000]);
        for (kind, bytes) in [(11, &[1, 2, 3][..]), (9, &tar)] {
            out.push(kind);
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        }
        out.extend([0; 5]);
        out
    }

    fn made_out(card: Vec<u8>, salt: u32) -> Option<Print> {
        let mut card = Card(card);
        let mut stock = Stock::new(Salt::bed(salt), &mut card);
        (0..100).find_map(|_| stock.work(&mut card)).unwrap()
    }

    #[test]
    fn it_finds_the_firmware_and_makes_it_out() {
        let firmware: Vec<u8> = (0..70_001u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let mut files: Vec<(&str, &[u8])> = alloc::vec![("lang/cs.mo", &[5; 600]); 40];
        files.push(("./puppies/fw-ac_controller.bin", &firmware));
        files.push(("puppies/fw-anfc.bin", &[1]));
        let whole = packed(&files);
        let wanted = Sha256::new()
            .chain_update([0x78, 0x56, 0x34, 0x12])
            .chain_update(&firmware)
            .finalize();
        assert_eq!(made_out(whole.clone(), 0x1234_5678), Some(wanted.into()));
        // One that is cut off, without it, of old, or not there at all.
        assert_eq!(made_out(whole[..60_000].to_vec(), 1), None);
        assert_eq!(made_out(packed(&files[..40]), 1), None);
        let mut old = whole;
        old[112] = 1;
        assert_eq!(made_out(old, 1), None);
        assert_eq!(made_out(Vec::new(), 1), None);
    }
}
