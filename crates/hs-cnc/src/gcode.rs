// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading lines of G-code.

/// The most words read of a line. No sensible line has more.
const WORDS: usize = 16;

/// A line of G-code, taken apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    words: [(u8, f64); WORDS],
    len: usize,
}

/// A line that cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable;

impl Line {
    /// Takes a line apart. Comments, line numbers and checksums are left out;
    /// a line with nothing else has no words.
    pub fn read(text: &[u8]) -> Result<Self, Unreadable> {
        let mut line = Self {
            words: [(0, 0.0); WORDS],
            len: 0,
        };
        let mut at = 0;
        while let Some(&byte) = text.get(at) {
            at += 1;
            match byte {
                b';' | b'*' | b'%' => break,
                b'(' => {
                    while text.get(at).is_some_and(|&b| b != b')') {
                        at += 1;
                    }
                    at += 1;
                }
                b' ' | b'\t' | b'\r' | b'/' => {}
                b'a'..=b'z' | b'A'..=b'Z' => {
                    let letter = byte.to_ascii_uppercase();
                    while text.get(at) == Some(&b' ') {
                        at += 1;
                    }
                    let start = at;
                    while text
                        .get(at)
                        .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
                    {
                        at += 1;
                    }
                    let says = matches!(&text[start..at], b"23" | b"117" | b"118");
                    if letter == b'M' && line.len == 0 && says {
                        // A message: whatever follows is words for people.
                        break;
                    }
                    let value = if start == at {
                        // `G28 X` and the like.
                        f64::NAN
                    } else {
                        core::str::from_utf8(&text[start..at])
                            .ok()
                            .and_then(|text| text.parse().ok())
                            .ok_or(Unreadable)?
                    };
                    if letter == b'N' && line.len == 0 {
                        continue;
                    }
                    *line.words.get_mut(line.len).ok_or(Unreadable)? = (letter, value);
                    line.len += 1;
                }
                // Something that is not G-code, such as Klipper's own commands.
                _ => return Err(Unreadable),
            }
        }
        Ok(line)
    }

    /// Its words.
    pub fn words(&self) -> &[(u8, f64)] {
        &self.words[..self.len]
    }

    /// The number after `letter`, if there is one.
    pub fn number(&self, letter: u8) -> Option<f64> {
        self.words()
            .iter()
            .find(|(l, value)| *l == letter && value.is_finite())
            .map(|(_, value)| *value)
    }

    /// Whether `letter` is there at all.
    pub fn has(&self, letter: u8) -> bool {
        self.words().iter().any(|(l, _)| *l == letter)
    }
}

pub(crate) fn mark(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |mark, byte| {
        (mark ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// One of Klipper's own commands: a word, and what it is told, as `KEY=value`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words<'a> {
    /// The word.
    pub name: &'a [u8],
    rest: &'a [u8],
}

impl<'a> Words<'a> {
    /// Such a line, if it is one: two letters in a row have no meaning in other G-code.
    pub fn read(text: &'a [u8]) -> Option<Self> {
        let text = text.trim_ascii();
        let is_word = |b: &u8| b.is_ascii_alphabetic() || *b == b'_';
        if !(text.first().is_some_and(u8::is_ascii_alphabetic) && text.get(1).is_some_and(is_word))
        {
            return None;
        }
        let ends = |b: &u8| b.is_ascii_whitespace() || matches!(*b, b';' | b'*');
        let end = text.iter().position(ends).unwrap_or(text.len());
        let (name, rest) = text.split_at(end);
        Some(Self { name, rest })
    }

    /// The [`Value::mark`] of a value that is written like this.
    pub fn mark(name: &[u8]) -> u64 {
        mark(name.iter().copied())
    }

    /// Whether this is the command, in capitals or not.
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name.as_bytes())
    }

    /// What it is told, in order. A piece that makes no sense comes as an error.
    pub fn told(&self) -> impl Iterator<Item = Result<(&'a [u8], Value<'a>), Unreadable>> {
        let mut rest = self.rest;
        core::iter::from_fn(move || {
            rest = rest.trim_ascii_start();
            if rest.is_empty() || matches!(rest[0], b'#' | b';') {
                return None;
            }
            let Some(end) = end_of(rest) else {
                rest = &[];
                return Some(Err(Unreadable));
            };
            let (piece, after) = rest.split_at(end);
            rest = after;
            let Some(at) = piece.iter().position(|b| *b == b'=') else {
                return Some(Err(Unreadable));
            };
            Some(Ok((&piece[..at], Value(&piece[at + 1..]))))
        })
    }

    /// Whether all that it is told makes sense.
    pub fn check(&self) -> Result<(), Unreadable> {
        self.told().try_for_each(|told| told.map(|_| ()))
    }

    /// What it is told of `key`. The last one counts.
    pub fn value(&self, key: &str) -> Option<Value<'a>> {
        let told = self.told().filter_map(Result::ok);
        let same = |found: &[u8]| found.eq_ignore_ascii_case(key.as_bytes());
        told.filter(|(found, _)| same(found)).last().map(|(_, v)| v)
    }

    /// The same as a number, if it is there.
    pub fn number(&self, key: &str) -> Result<Option<f64>, Unreadable> {
        self.value(key).map(|value| value.number()).transpose()
    }
}

/// Where a piece with quotes in it ends. `None` if the quotes do not.
fn end_of(text: &[u8]) -> Option<usize> {
    let mut quote = None;
    let mut skip = false;
    for (i, &byte) in text.iter().enumerate() {
        match (quote, byte) {
            _ if skip => skip = false,
            (None | Some(b'"'), b'\\') => skip = true,
            (Some(open), _) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'#' | b';') => return Some(i),
            (None, _) if byte.is_ascii_whitespace() => return Some(i),
            _ => {}
        }
    }
    (quote.is_none() && !skip).then_some(text.len())
}

/// What a command is told of something. It may have quotes, as in a shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value<'a>(&'a [u8]);

impl<'a> Value<'a> {
    /// Without its quotes.
    pub fn bytes(self) -> impl Iterator<Item = u8> + use<'a> {
        let mut quote = None;
        let mut at = 0;
        core::iter::from_fn(move || {
            loop {
                let byte = *self.0.get(at)?;
                at += 1;
                match (quote, byte) {
                    (None, b'\\') => {}
                    (Some(b'"'), b'\\') if !matches!(self.0.get(at)?, b'"' | b'\\') => {
                        return Some(byte);
                    }
                    (Some(b'"'), b'\\') => {}
                    (Some(open), _) if byte == open => {
                        quote = None;
                        continue;
                    }
                    (None, b'"' | b'\'') => {
                        quote = Some(byte);
                        continue;
                    }
                    _ => return Some(byte),
                }
                at += 1;
                return self.0.get(at - 1).copied();
            }
        })
    }

    /// Whether it is this, in capitals or not.
    pub fn is(self, what: &str) -> bool {
        let mut bytes = self.bytes();
        what.bytes().all(|b| {
            bytes
                .next()
                .is_some_and(|found| found.eq_ignore_ascii_case(&b))
        }) && bytes.next().is_none()
    }

    /// As text, as long as it fits.
    pub fn text(self, room: &mut [u8]) -> Result<&str, Unreadable> {
        let mut len = 0;
        for byte in self.bytes() {
            *room.get_mut(len).ok_or(Unreadable)? = byte;
            len += 1;
        }
        core::str::from_utf8(&room[..len]).map_err(|_| Unreadable)
    }

    /// As a number.
    pub fn number(self) -> Result<f64, Unreadable> {
        let mut room = [0; 40];
        let number = self.text(&mut room)?.trim().parse::<f64>();
        number.ok().filter(|n| n.is_finite()).ok_or(Unreadable)
    }

    /// As so many numbers with commas in between.
    pub fn numbers<const N: usize>(self) -> Option<[f64; N]> {
        let (out, count) = self.up_to::<N>()?;
        (count == N).then_some(out)
    }

    /// The same with up to so many, and how many there are.
    pub fn up_to<const N: usize>(self) -> Option<([f64; N], usize)> {
        let mut room = [0; 100];
        let pieces = self.text(&mut room).ok()?.split(',');
        let (mut out, mut count) = ([0.0; N], 0);
        for piece in pieces {
            let number = piece.trim().parse::<f64>().ok();
            *out.get_mut(count)? = number.filter(|n| n.is_finite())?;
            count += 1;
        }
        Some((out, count))
    }

    /// A number that stands for it, and as good as surely for nothing else (FNV-1a).
    pub fn mark(self) -> u64 {
        mark(self.bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_klippers_commands_apart() {
        let words = Words::read(br#"set_it NAME="my state" x_adjust=.5 A='b "c'd\ e Z="\"\n" # Q"#)
            .unwrap();
        assert!(words.is("SET_IT") && words.check().is_ok());
        let text = |key| -> std::vec::Vec<u8> { words.value(key).unwrap().bytes().collect() };
        assert_eq!(text("name"), b"my state");
        assert_eq!(text("A"), b"b \"cd e");
        assert_eq!(text("Z"), b"\"\\n");
        assert_eq!(words.number("X_ADJUST"), Ok(Some(0.5)));
        assert_eq!(words.number("Y"), Ok(None));
        assert_eq!(words.number("NAME"), Err(Unreadable));
        assert!(words.value("NAME").unwrap().is("MY STATE"));
        assert!(!words.value("NAME").unwrap().is("MY"));
        for wrong in ["PAUSE now", "PAUSE X=\"1", "PAUSE X=1\\"] {
            assert!(Words::read(wrong.as_bytes()).unwrap().check().is_err());
        }
        for other in ["G1 X10", "M104", "T0", "", "x"] {
            assert_eq!(Words::read(other.as_bytes()), None, "{other}");
        }
        // The last one counts.
        let twice = Words::read(b"SET X=1 X=2").unwrap();
        assert_eq!(twice.number("X"), Ok(Some(2.0)));
    }

    #[test]
    fn takes_lines_apart() {
        let line = Line::read(b"N12 g1 X10.5Y-3 E.04 F1800*37 ; go").unwrap();
        assert_eq!(
            line.words(),
            [
                (b'G', 1.0),
                (b'X', 10.5),
                (b'Y', -3.0),
                (b'E', 0.04),
                (b'F', 1800.0)
            ]
        );
        // As Cura writes them.
        let back = Line::read(b"G1 F2700 E-.583").unwrap();
        assert_eq!(back.number(b'E'), Some(-0.583));
        assert!(Line::read(b"; only a comment").unwrap().words().is_empty());
        assert!(Line::read(b"").unwrap().words().is_empty());
        let home = Line::read(b"G28 X Y").unwrap();
        assert!(home.has(b'X') && !home.has(b'Z') && home.number(b'X').is_none());
        assert_eq!(Line::read(b"(feeds in G21) G21").unwrap().words().len(), 1);
        assert!(
            Line::read(b"M117 Printing: layer 3!")
                .unwrap()
                .words()
                .is_empty()
        );
        assert_eq!(
            Line::read(b"SET_PRESSURE_ADVANCE ADVANCE=0.04"),
            Err(Unreadable)
        );
        assert_eq!(Line::read(b"G1 X1.2.3"), Err(Unreadable));
    }
}
