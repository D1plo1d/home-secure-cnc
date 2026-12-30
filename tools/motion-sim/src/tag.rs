// SPDX-License-Identifier: AGPL-3.0-or-later

//! What reads the tags of spools in a CORE One, made up out of what Prusa's code for it does with what it is told
//! (Prusa-Firmware-Buddy 9.2.0, `src/puppy/anfc`, `src/module/nfc` and `src/can/data_types/prusa3d/nfc`).

use std::collections::{BTreeMap, VecDeque};

/// What is in a field of a tag.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum Field {
    Int(i32),
    Float(f32),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<u16>),
}

/// A tag: what its maker says (1), and what has become of it (2), by the numbers of the fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tag {
    /// The number of its chip.
    pub uid: [u8; 8],
    /// What is on it.
    pub fields: BTreeMap<(u8, u16), Field>,
    /// Nobody can write on it.
    pub is_locked: bool,
}

impl Tag {
    /// One of a spool of PETG, of which so many grams are gone.
    pub fn petg(uid: u8, used: f32) -> Self {
        let text = |text: &str| Field::Text(text.into());
        let fields = [
            ((1, 8), Field::Int(0)),
            ((1, 9), Field::Int(1)),
            ((1, 52), text("PETG")),
            ((1, 10), text("PETG Jet Black")),
            ((1, 11), text("Prusament")),
            ((1, 19), Field::Bytes(vec![0x24, 0x24, 0x26, 0xff])),
            ((1, 28), Field::List(vec![4, 16])),
            ((1, 16), Field::Float(1000.0)),
            ((1, 17), Field::Float(1012.0)),
            ((1, 29), Field::Float(1.27)),
            ((1, 34), Field::Int(240)),
            ((1, 35), Field::Int(260)),
            ((2, 0), Field::Float(used)),
        ];
        Self {
            uid: [uid, 2, 3, 4, 5, 6, 4, 0xe0],
            fields: fields.into(),
            is_locked: false,
        }
    }
}

/// The reader.
#[derive(Debug, Default)]
pub struct Reader {
    /// Whether there is one.
    pub there: bool,
    /// What is in front of it.
    pub tag: Option<Tag>,
    /// What it takes that for, by its own number, and those that it has not been told to forget.
    seen: Option<(u8, [u8; 8])>,
    kept: Vec<u8>,
    is_on: bool,
    events: VecDeque<Vec<u8>>,
    number: u16,
    /// How often it was read.
    pub reads: usize,
    /// So often nothing comes of it.
    pub fails: usize,
}

impl Reader {
    fn says(&mut self, what: &[u8]) {
        self.number += 1;
        let mut out = self.number.to_le_bytes().to_vec();
        out.extend(what);
        self.events.push_back(out);
    }

    /// Goes on.
    pub fn run(&mut self) {
        if !self.is_on {
            return;
        }
        let uid = self.tag.as_ref().map(|tag| tag.uid);
        if let Some((number, seen)) = self.seen
            && uid != Some(seen)
        {
            self.seen = None;
            self.kept.push(number);
            self.says(&[2, number]);
        }
        if let (Some(uid), None) = (uid, self.seen) {
            // It has room for some, and none for more until it is told to forget one.
            if let Some(number) = (3..7).find(|it| !self.kept.contains(it)) {
                self.seen = Some((number, uid));
                let mut out = vec![1, number, 0];
                out.extend(uid);
                self.says(&out);
            }
        }
    }

    /// The registers that it is read by: what it says for as long as nobody has said that they know.
    pub fn event(&self) -> Vec<u16> {
        let event = self.events.front().cloned().unwrap_or_default();
        let mut out = vec![event.len() as u16];
        for i in 0..62 {
            let at = |i: usize| event.get(i).copied().unwrap_or(0);
            out.push(u16::from_le_bytes([at(2 * i), at(2 * i + 1)]));
        }
        out
    }

    /// Told something. Whether that was as it should be.
    pub fn told(&mut self, at: u16, values: &[u16]) -> bool {
        let all: Vec<u8> = values[1..]
            .iter()
            .flat_map(|two| two.to_le_bytes())
            .collect();
        let all = &all[..usize::from(values[0])];
        match (at, values.len()) {
            (0x9000, 2) => {
                let is_it = |event: &Vec<u8>| event[..2] == all[..2];
                if self.events.front().is_some_and(is_it) {
                    self.events.pop_front();
                }
                true
            }
            (0x9100, 63) => {
                let mut out = vec![0, all[0], all[1]];
                out.extend(self.does(&all[2..]));
                self.says(&out);
                true
            }
            _ => false,
        }
    }

    fn does(&mut self, what: &[u8]) -> Vec<u8> {
        match *what {
            [2] => {
                (self.seen, self.is_on) = (None, false);
                self.events.clear();
                self.kept.clear();
                vec![0]
            }
            [10] => {
                self.is_on = true;
                vec![0]
            }
            [4, number] => {
                self.kept.retain(|kept| *kept != number);
                vec![0]
            }
            [0, number, part, low, high, kind] => {
                self.reads += 1;
                let mut out = vec![1];
                out.extend(self.reads_field(number, (part, u16::from_le_bytes([low, high])), kind));
                out
            }
            [1, number, part, low, high, 3, a, b, c, d] => {
                let is_it = self.seen.is_some_and(|(seen, _)| seen == number);
                let field = (part, u16::from_le_bytes([low, high]));
                let is = Field::Float(f32::from_le_bytes([a, b, c, d]));
                vec![
                    2,
                    match &mut self.tag {
                        _ if core::mem::take(&mut self.fails) > 0 => 6,
                        Some(tag) if tag.is_locked => 2,
                        Some(tag) if is_it => {
                            tag.fields.insert(field, is);
                            255
                        }
                        _ => 6,
                    },
                ]
            }
            _ => panic!("nothing says {what:?}"),
        }
    }

    fn reads_field(&mut self, number: u8, field: (u8, u16), kind: u8) -> Vec<u8> {
        let is_it = self.seen.is_some_and(|(seen, _)| seen == number);
        let Some(tag) = self.tag.as_ref().filter(|_| is_it) else {
            return vec![1, 6];
        };
        if self.fails > 0 {
            self.fails -= 1;
            return vec![1, 6];
        }
        if tag.fields.is_empty() {
            return vec![1, 4];
        }
        let mut out = vec![0];
        match (tag.fields.get(&field), kind) {
            (None, _) => return vec![1, 0],
            (Some(Field::Int(is)), 1) => {
                out.push(1);
                out.extend(is.to_le_bytes());
            }
            (Some(Field::Float(is)), 3) => {
                out.push(3);
                out.extend(is.to_le_bytes());
            }
            (Some(Field::Text(is)), 5) => {
                out.extend([4, is.len() as u8]);
                out.extend(is.bytes());
            }
            (Some(Field::Bytes(is)), 6) => {
                out.extend([5, is.len() as u8]);
                out.extend(is);
            }
            (Some(Field::List(is)), 7) => {
                out.extend([6, is.len() as u8]);
                is.iter().for_each(|two| out.extend(two.to_le_bytes()));
            }
            _ => return vec![1, 1],
        }
        out
    }
}
