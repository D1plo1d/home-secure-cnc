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
                    if letter == b'M' && line.len == 0 && text[start..at] == *b"117" {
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

#[cfg(test)]
mod tests {
    use super::*;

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
