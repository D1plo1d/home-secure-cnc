// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2024  Kevin O'Connor <kevin@koconnor.net>
//
// Klipper's blocks and numbers, from src/command.c and klippy/chelper/msgblock.c
// (https://www.klipper3d.org), rewritten in Rust.

/// The longest that a block may be, and what is around its content.
pub const BLOCK: usize = 64;
const AROUND: usize = 5;
/// The most that goes into one.
pub const CONTENT: usize = BLOCK - AROUND;
/// The last byte of each.
pub const SYNC: u8 = 0x7e;
/// The upper half of the byte with a block's number.
const DEST: u8 = 0x10;

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |crc, byte| {
        let mut data = byte ^ crc as u8;
        data ^= data << 4;
        ((u16::from(data) << 8) | (crc >> 8)) ^ u16::from(data >> 4) ^ (u16::from(data) << 3)
    })
}

/// Puts a block with this content together, and says how long it is.
pub fn block(number: u8, content: &[u8], out: &mut [u8; BLOCK]) -> usize {
    let len = content.len() + AROUND;
    out[0] = len as u8;
    out[1] = DEST | (number & 15);
    out[2..2 + content.len()].copy_from_slice(content);
    let crc = crc16(&out[..len - 3]);
    out[len - 3..len].copy_from_slice(&[(crc >> 8) as u8, crc as u8, SYNC]);
    len
}

/// Something to say, or a part of it.
#[derive(Clone, Copy, Debug)]
pub struct Text {
    bytes: [u8; CONTENT],
    len: usize,
}

impl Text {
    pub fn new() -> Self {
        Self {
            bytes: [0; CONTENT],
            len: 0,
        }
    }

    fn put(&mut self, byte: u8) {
        if let Some(to) = self.bytes.get_mut(self.len) {
            *to = byte;
        }
        self.len += 1;
    }

    /// A number: the closer to zero, the shorter.
    pub fn number(&mut self, value: u32) {
        let signed = value as i32;
        for shift in [28, 21, 14, 7] {
            let low = 1 << (shift - 2);
            if !(-low..3 * low).contains(&signed) {
                self.put((value >> shift) as u8 & 0x7f | 0x80);
            }
        }
        self.put(value as u8 & 0x7f);
    }

    /// Bytes, with how many there are.
    pub fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u32);
        for byte in bytes {
            self.put(*byte);
        }
    }

    /// What has been put together. `None` if it is too long for a block.
    pub fn done(&self) -> Option<&[u8]> {
        self.bytes.get(..self.len)
    }
}

/// Reads what [`Text`] writes.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    pub fn number(&mut self) -> Option<u32> {
        let mut byte = self.byte()?;
        let mut value = u32::from(byte & 0x7f);
        if byte & 0x60 == 0x60 {
            value |= 0x20u32.wrapping_neg();
        }
        while byte & 0x80 != 0 {
            byte = self.byte()?;
            value = (value << 7) | u32::from(byte & 0x7f);
        }
        Some(value)
    }

    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.number()? as usize;
        let (bytes, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(bytes)
    }
}

/// Finds the blocks in what comes in.
pub struct Blocks {
    held: [u8; 2 * BLOCK],
    len: usize,
    /// Something was wrong: on to the end of a block.
    lost: bool,
}

impl Blocks {
    pub fn new() -> Self {
        Self {
            held: [0; 2 * BLOCK],
            len: 0,
            lost: false,
        }
    }

    pub fn put(&mut self, bytes: &[u8]) {
        if self.len + bytes.len() > self.held.len() {
            (self.len, self.lost) = (0, true);
        }
        self.held[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }

    fn drop(&mut self, count: usize) {
        self.held.copy_within(count..self.len, 0);
        self.len -= count;
    }

    /// The next whole one: its number and its content.
    pub fn next(&mut self, out: &mut [u8; CONTENT]) -> Option<(u8, usize)> {
        loop {
            if self.lost {
                let end = self.held[..self.len].iter().position(|b| *b == SYNC);
                self.drop(end.map_or(self.len, |end| end + 1));
                self.lost = end.is_none();
            }
            match self.held[..self.len] {
                // One too many does no harm.
                [SYNC, ..] => {
                    self.drop(1);
                    continue;
                }
                [_, _, ..] => {}
                _ => return None,
            }
            let (len, number) = (usize::from(self.held[0]), self.held[1]);
            if !(AROUND..=BLOCK).contains(&len) || number & !15 != DEST {
                self.lost = true;
                continue;
            }
            if self.len < len {
                return None;
            }
            let crc = crc16(&self.held[..len - 3]);
            if self.held[len - 3..len] != [(crc >> 8) as u8, crc as u8, SYNC] {
                self.lost = true;
                continue;
            }
            let content = len - AROUND;
            out[..content].copy_from_slice(&self.held[2..2 + content]);
            self.drop(len);
            return Some((number & 15, content));
        }
    }
}
