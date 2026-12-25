// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every message there is, held against `prost`.

use super::*;
use prost::Message as _;
use prost_reflect::{
    DescriptorPool, DynamicMessage, Kind, MessageDescriptor, ReflectMessage, Value,
};

struct Dice(u32);

impl Dice {
    fn next(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % most
    }

    fn number(&mut self) -> u32 {
        // Of every length.
        let bits = self.next(33);
        (u64::from(self.next(u32::MAX)) & ((1 << bits) - 1)) as u32
    }

    fn value(&mut self, kind: &Kind) -> Value {
        match kind {
            Kind::Uint32 | Kind::Fixed32 => Value::U32(self.number()),
            Kind::Uint64 => Value::U64(u64::from(self.number()) << 32 | u64::from(self.number())),
            Kind::Sint32 => Value::I32(self.number() as i32),
            // One that nobody had thought of yet, too.
            Kind::Enum(_) => Value::EnumNumber(self.next(6) as i32),
            Kind::Bool => Value::Bool(self.next(2) == 1),
            Kind::Float => Value::F32(self.next(2000) as f32 / 8.0 - 100.0),
            Kind::String => Value::String("Grün ist".chars().take(self.next(9) as usize).collect()),
            Kind::Bytes => {
                let count = [0, 1, 8, 68, 300][self.next(5) as usize];
                Value::Bytes(alloc::vec![self.next(256) as u8; count].into())
            }
            Kind::Message(inner) => Value::Message(self.message(inner)),
            other => panic!("{other:?}"),
        }
    }

    fn message(&mut self, of: &MessageDescriptor) -> DynamicMessage {
        let mut message = DynamicMessage::new(of.clone());
        for field in of.fields() {
            if self.next(3) == 0 {
                continue;
            }
            let kind = field.kind();
            let value = if field.is_list() {
                Value::List((0..self.next(4)).map(|_| self.value(&kind)).collect())
            } else {
                self.value(&kind)
            };
            message.set_field(&field, value);
        }
        message
    }
}

fn messages() -> impl Iterator<Item = MessageDescriptor> {
    let set = protobuf_parse::Parser::new()
        .pure()
        .include("../../proto")
        .input("../../proto/shop.proto")
        .file_descriptor_set()
        .unwrap();
    let set = protobuf::Message::write_to_bytes(&set).unwrap();
    let pool = DescriptorPool::decode(&set[..]).unwrap();
    pool.all_messages().collect::<Vec<_>>().into_iter()
}

#[test]
fn reads_and_writes_as_others_do() {
    let (mut dice, mut count) = (Dice(7), 0);
    for of in messages() {
        for _ in 0..400 {
            let message = dice.message(&of);
            let theirs = message.encode_to_vec();
            let ours = schema::any(of.name(), &theirs).expect("it can be read");
            assert_eq!(ours.len(), theirs.len(), "{message}");
            // Which leaves open in what order the fields are.
            let read = |bytes: &[u8]| DynamicMessage::decode(of.clone(), bytes).unwrap();
            assert!(read(&ours) == read(&theirs), "{message}");
            count += 1;
        }
    }
    assert!(count > 20_000, "{count}");
}

#[test]
fn nothing_that_makes_no_sense_breaks_it() {
    let mut dice = Dice(11);
    let mut same = 0;
    for of in messages() {
        for _ in 0..400 {
            let mut bytes = dice.message(&of).encode_to_vec();
            for _ in 0..dice.next(4) {
                if let Some(at) = (!bytes.is_empty()).then(|| dice.next(bytes.len() as u32)) {
                    bytes[at as usize] = dice.next(256) as u8;
                }
            }
            bytes.truncate(
                bytes
                    .len()
                    .saturating_sub(dice.next(8).saturating_sub(5) as usize),
            );
            let theirs = DynamicMessage::decode(of.clone(), &bytes[..]);
            let ours = schema::any(of.name(), &bytes);
            // `prost` takes groups, which are not used any more, and we do not; and a number
            // that is longer than its type it takes as we do.
            if let (Ok(theirs), Some(ours)) = (&theirs, &ours) {
                let ours = DynamicMessage::decode(of.clone(), &ours[..]).unwrap();
                let mut known = DynamicMessage::new(of.clone());
                for (field, value) in theirs.fields() {
                    known.set_field(&field, value.clone());
                }
                // Not a number is not the same as itself.
                assert_eq!(ours.encode_to_vec().len(), again_len(&known), "{bytes:?}");
                same += 1;
            }
        }
    }
    assert!(same > 5_000, "{same}");
}

fn again_len(message: &DynamicMessage) -> usize {
    let bytes = message.encode_to_vec();
    schema::any(message.descriptor().name(), &bytes).map_or(0, |bytes| bytes.len())
}

#[test]
fn with_its_length_in_front_it_is_whole_or_nothing() {
    let name = "x".repeat(300);
    let part = Part {
        name: name.clone(),
        copies: 3,
        ..Part::default()
    };
    let bytes = part.encode_length_delimited_to_vec();
    assert_eq!(Part::decode_length_delimited(&bytes), Ok(part));
    for cut in 0..bytes.len() {
        assert_eq!(
            Part::decode_length_delimited(&bytes[..cut]),
            Err(DecodeError)
        );
    }
}

#[test]
fn what_a_newer_device_has_said_is_not_lost() {
    let sheet = Sheet {
        rank: -3,
        copies: 2,
        held: true,
        list: alloc::vec![7; 68],
    };
    let mut newer = sheet.encode_to_vec();
    assert!(unknown(&newer, SHEET).is_empty());
    // A number, a text and four bytes, by numbers that are not used yet.
    let more = [
        0x48, 0x96, 0x01, 0x52, 2, b'h', b'i', 0xfd, 0x01, 1, 2, 3, 4,
    ];
    newer.splice(0..0, more[..3].iter().copied());
    newer.extend_from_slice(&more[3..]);
    assert_eq!(Sheet::decode(&newer[..]), Ok(sheet));
    assert_eq!(unknown(&newer, SHEET), more);
    // What makes no sense is not passed on.
    assert_eq!(unknown(&newer[..newer.len() - 1], SHEET), more[..7]);
    assert!(unknown(&[0x0b, 0xff, 0xff], SHEET).is_empty());
}
