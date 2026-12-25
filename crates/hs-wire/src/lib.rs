// SPDX-License-Identifier: AGPL-3.0-or-later

//! What printers, their app and a group of them say to each other, and what a device keeps:
//! `proto/shop.proto`, as Rust. `docs/wire.md` has the rules for changing it.
//!
//! `build.rs` makes the messages. What reads and writes them is here, once for all of them,
//! which takes a third of the flash that `prost` does (38 kB, not 118): that has code of its
//! own for each. The tests hold it against `prost`, for every message there is.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// Bytes that are not that message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

/// Messages within messages, at most.
const DEEPEST: u8 = 16;

/// Where what is read of a field goes.
#[doc(hidden)]
pub enum Slot<'a> {
    U32(&'a mut u32),
    U64(&'a mut u64),
    Signed(&'a mut i32),
    Enum(&'a mut i32),
    Bool(&'a mut bool),
    F32(&'a mut f32),
    Fixed(&'a mut u32),
    Text(&'a mut String),
    Bytes(&'a mut Vec<u8>),
    U32s(&'a mut Vec<u32>),
    F32s(&'a mut Vec<f32>),
    Message(&'a mut dyn Fields),
}

/// Which field has which number: `build.rs` writes this for each message.
#[doc(hidden)]
pub trait Fields {
    /// Where that goes, or `None` for one that is not known.
    fn field(&mut self, number: u32) -> Option<Slot<'_>>;
    fn write(&self, out: &mut Writer<'_>);
}

/// A message of `proto/shop.proto`.
pub trait Message: Fields + Default {
    /// Reads one. Fields that it does not know are passed over.
    fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut message = Self::default();
        read(&mut message, bytes, DEEPEST).ok_or(DecodeError)?;
        Ok(message)
    }

    /// Reads one with its length in front. What is behind it is left alone.
    fn decode_length_delimited(mut bytes: &[u8]) -> Result<Self, DecodeError> {
        let len = varint(&mut bytes).ok_or(DecodeError)?;
        Self::decode(take(&mut bytes, len).ok_or(DecodeError)?)
    }

    /// Writes it.
    fn encode_to_vec(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut Writer(&mut out));
        out
    }

    /// Writes it with its length in front.
    fn encode_length_delimited_to_vec(&self) -> Vec<u8> {
        let mut out = Vec::new();
        Writer(&mut out).with_length(self);
        out
    }
}

#[allow(missing_docs, unreachable_code, clippy::all)]
mod schema {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/schema.rs"));

    #[cfg(test)]
    pub(crate) fn any(name: &str, bytes: &[u8]) -> Option<Vec<u8>> {
        again(name, bytes)
    }
}
pub use schema::*;

// ---- Reading ----

fn take<'a>(bytes: &mut &'a [u8], count: u64) -> Option<&'a [u8]> {
    let (taken, rest) = bytes.split_at_checked(usize::try_from(count).ok()?)?;
    *bytes = rest;
    Some(taken)
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for (i, byte) in bytes.iter().enumerate().take(10) {
        number |= u64::from(byte & 127) << (7 * i);
        if *byte < 128 {
            *bytes = &bytes[i + 1..];
            // The tenth has room for one bit.
            return (i < 9 || *byte < 2).then_some(number);
        }
    }
    None
}

/// What there is of one field, as it is written.
enum Raw<'a> {
    Varint(u64),
    Four([u8; 4]),
    Eight,
    Bytes(&'a [u8]),
}

fn next<'a>(bytes: &mut &'a [u8]) -> Option<(u32, Raw<'a>)> {
    let key = u32::try_from(varint(bytes)?).ok()?;
    let raw = match key & 7 {
        0 => Raw::Varint(varint(bytes)?),
        1 => take(bytes, 8).map(|_| Raw::Eight)?,
        2 => {
            let len = varint(bytes)?;
            Raw::Bytes(take(bytes, len)?)
        }
        5 => Raw::Four(take(bytes, 4)?.try_into().ok()?),
        _ => return None,
    };
    (key >= 8).then_some((key >> 3, raw))
}

fn read(message: &mut dyn Fields, mut bytes: &[u8], deep: u8) -> Option<()> {
    while !bytes.is_empty() {
        let (number, raw) = next(&mut bytes)?;
        let Some(slot) = message.field(number) else {
            continue;
        };
        match (slot, raw) {
            (Slot::U32(to), Raw::Varint(it)) => *to = it as u32,
            (Slot::U64(to), Raw::Varint(it)) => *to = it,
            (Slot::Enum(to), Raw::Varint(it)) => *to = it as i32,
            (Slot::Signed(to), Raw::Varint(it)) => {
                *to = (it as u32 >> 1) as i32 ^ -((it & 1) as i32);
            }
            (Slot::Bool(to), Raw::Varint(it)) => *to = it != 0,
            (Slot::F32(to), Raw::Four(it)) => *to = f32::from_le_bytes(it),
            (Slot::Fixed(to), Raw::Four(it)) => *to = u32::from_le_bytes(it),
            (Slot::Text(to), Raw::Bytes(it)) => *to = core::str::from_utf8(it).ok()?.into(),
            (Slot::Bytes(to), Raw::Bytes(it)) => *to = it.into(),
            (Slot::Message(to), Raw::Bytes(it)) => read(to, it, deep.checked_sub(1)?)?,
            // Many come one by one, or all in one.
            (Slot::U32s(to), Raw::Varint(it)) => to.push(it as u32),
            (Slot::U32s(to), Raw::Bytes(mut it)) => {
                while !it.is_empty() {
                    to.push(varint(&mut it)? as u32);
                }
            }
            (Slot::F32s(to), Raw::Four(it)) => to.push(f32::from_le_bytes(it)),
            (Slot::F32s(to), Raw::Bytes(it)) => {
                let (all, []) = it.as_chunks() else {
                    return None;
                };
                to.extend(all.iter().map(|four| f32::from_le_bytes(*four)));
            }
            _ => return None,
        }
    }
    Some(())
}

/// The fields of a message with a higher number than any that is `known` here, as they
/// were written: whoever writes the message again puts them behind it, so that nothing is
/// lost of what a newer device has said.
pub fn unknown(message: &[u8], known: u32) -> Vec<u8> {
    let (mut rest, mut out) = (message, Vec::new());
    while !rest.is_empty() {
        let field = rest;
        let Some((number, _)) = next(&mut rest) else {
            break;
        };
        if number > known {
            out.extend_from_slice(&field[..field.len() - rest.len()]);
        }
    }
    out
}

// ---- Writing ----

/// Writes fields, each with its number, whether or not they say anything.
#[doc(hidden)]
pub struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    fn varint(&mut self, mut number: u64) {
        while number > 127 {
            self.0.push(number as u8 | 128);
            number >>= 7;
        }
        self.0.push(number as u8);
    }

    fn key(&mut self, number: u32, how: u32) {
        self.varint(u64::from(number << 3 | how));
    }

    fn u64(&mut self, number: u32, it: u64) {
        self.key(number, 0);
        self.varint(it);
    }

    fn u32(&mut self, number: u32, it: u32) {
        self.u64(number, it.into());
    }

    fn signed(&mut self, number: u32, it: i32) {
        self.u32(number, (it << 1 ^ it >> 31) as u32);
    }

    fn one_of(&mut self, number: u32, it: i32) {
        self.u64(number, i64::from(it) as u64);
    }

    fn bool(&mut self, number: u32, it: bool) {
        self.u32(number, it.into());
    }

    fn fixed(&mut self, number: u32, it: u32) {
        self.key(number, 5);
        self.0.extend_from_slice(&it.to_le_bytes());
    }

    fn f32(&mut self, number: u32, it: f32) {
        self.fixed(number, it.to_bits());
    }

    fn bytes(&mut self, number: u32, it: &[u8]) {
        self.key(number, 2);
        self.varint(it.len() as u64);
        self.0.extend_from_slice(it);
    }

    fn text(&mut self, number: u32, it: &str) {
        self.bytes(number, it.as_bytes());
    }

    fn u32s(&mut self, number: u32, them: &[u32]) {
        if !them.is_empty() {
            let mut all = Vec::new();
            them.iter()
                .for_each(|it| Writer(&mut all).varint((*it).into()));
            self.bytes(number, &all);
        }
    }

    fn f32s(&mut self, number: u32, them: &[f32]) {
        if !them.is_empty() {
            self.key(number, 2);
            self.varint(4 * them.len() as u64);
            them.iter()
                .for_each(|it| self.0.extend_from_slice(&it.to_le_bytes()));
        }
    }

    fn message(&mut self, number: u32, it: &dyn Fields) {
        self.key(number, 2);
        self.with_length(it);
    }

    /// The length is only known once it is written, and then goes in front of it.
    fn with_length(&mut self, it: &dyn Fields) {
        let at = self.0.len();
        it.write(self);
        let end = self.0.len();
        self.varint((end - at) as u64);
        let len = self.0.len() - end;
        self.0[at..].rotate_right(len);
    }
}

#[cfg(test)]
mod tests;
