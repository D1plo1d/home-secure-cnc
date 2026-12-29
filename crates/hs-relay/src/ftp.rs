// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a file gets onto a Bambu Lab printer's card: FTP, sealed from the first byte on, with
//! a second connection for the file, which has to go on with the first one's session.

use alloc::format;
use alloc::string::{String, ToString};

use crate::Wires;
use crate::link::Link;
use crate::pack::Pack;
use crate::tls::Trust;

const PORT: u16 = 990;
/// The connections.
const CONTROL: usize = 1;
const DATA: usize = 2;
/// How long nothing at all may happen, in milliseconds.
const PATIENCE: u64 = 60_000;
/// As much as waits here.
const WAITING: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Its greeting is to come, then an answer to each of [`WORDS`].
    Word(usize),
    /// Where the file goes to is to come.
    Where,
    /// It is told about the file.
    Store,
    /// The file goes there.
    File,
    /// All of it has gone, and the printer has to say that it has it.
    Whole,
}

/// A file on its way to the printer.
pub(crate) struct Upload {
    pub(crate) name: String,
    pub(crate) pack: Pack,
    control: Link,
    data: Link,
    step: Step,
    since: u64,
    trust: Option<Trust>,
}

/// What is said first, and which answers are fine.
fn word(i: usize, code: &str) -> Option<String> {
    Some(match i {
        0 => "USER bblp".into(),
        1 => format!("PASS {code}"),
        2 => "PBSZ 0".into(),
        3 => "PROT P".into(),
        4 => "TYPE I".into(),
        _ => return None,
    })
}

/// The port in `227 Entering Passive Mode (192,168,1,2,200,10).` The address it gives is not
/// looked at: the file goes to the printer and nowhere else.
fn port(answer: &str) -> Option<u16> {
    let (_, rest) = answer.split_once('(')?;
    let (inside, _) = rest.split_once(')')?;
    let mut numbers = inside.split(',').skip(4).map(|n| n.trim().parse::<u8>());
    let (high, low) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
    Some(u16::from_be_bytes([high, low])).filter(|port| *port >= 1024)
}

/// The next whole answer: its number and its words. One over several lines ends with a line
/// that has a space after the number.
fn answer(heard: &mut alloc::vec::Vec<u8>) -> Option<(u16, String)> {
    loop {
        let end = heard.iter().position(|b| *b == b'\n')?;
        let line = String::from_utf8_lossy(&heard[..end])
            .trim_end()
            .to_string();
        heard.drain(..=end);
        let number = line.get(..3).and_then(|n| n.parse().ok());
        if let Some(number) = number
            && line.as_bytes().get(3) != Some(&b'-')
        {
            return Some((number, line.get(4..).unwrap_or("").into()));
        }
    }
}

impl Upload {
    pub(crate) fn new(name: &str, len: u32, trust: Option<Trust>) -> Self {
        Self {
            name: name.into(),
            pack: Pack::new(len),
            control: Link::new(CONTROL),
            data: Link::new(DATA),
            step: Step::Word(0),
            since: 0,
            trust,
        }
    }

    pub(crate) fn room(&self) -> usize {
        if self.step != Step::File {
            return 0;
        }
        let waits = self.pack.out.len() + self.data.waits();
        WAITING.saturating_sub(waits).min(self.pack.left as usize)
    }

    /// Goes on. `true` once the printer has the file, or why it has not.
    pub(crate) fn tick(
        &mut self,
        now: u64,
        host: &str,
        code: &str,
        wires: &mut dyn Wires,
    ) -> Result<bool, String> {
        let Some(trust) = self.trust.clone() else {
            return Err("No serial number looks like that.".into());
        };
        if self.since == 0 {
            self.since = now;
            self.control.open(wires, host, PORT);
        }
        let before = (self.step, self.data.waits(), self.pack.left);
        self.control.pump(wires)?;
        self.data.pump(wires)?;
        if self.control.connected {
            self.control.seal(&trust)?;
        }
        let said = self.control.heard().and_then(answer);
        if let Some((number, words)) = said {
            self.since = now;
            if self.heard(number, &words, host, code, wires)? {
                return Ok(true);
            }
        } else if self.control.closed {
            return Err("The connection was lost while the file was sent.".into());
        }
        if self.pack.which.are_several() {
            return Err(crate::SEVERAL.into());
        }
        if self.step == Step::File {
            if self.data.connected {
                self.data.seal(&trust)?;
            }
            if self.data.is_open() && !self.pack.out.is_empty() {
                let out = core::mem::take(&mut self.pack.out);
                self.data.say(&out)?;
            }
            if self.data.is_open() && self.pack.left == 0 {
                self.data.end()?;
                self.step = Step::Whole;
            }
        }
        self.control.pump(wires)?;
        self.data.pump(wires)?;
        if (self.step, self.data.waits(), self.pack.left) != before {
            self.since = now;
        }
        match now.saturating_sub(self.since) > PATIENCE {
            true => Err("The file did not get there.".into()),
            false => Ok(false),
        }
    }

    fn heard(
        &mut self,
        number: u16,
        words: &str,
        host: &str,
        code: &str,
        wires: &mut dyn Wires,
    ) -> Result<bool, String> {
        let odd = || {
            Err(match number {
                530 => "It does not accept the access code.".to_string(),
                452 | 552 | 553 | 550 => {
                    format!(
                        "It does not take the file. Is there a card in it, with room? ({words})"
                    )
                }
                _ => format!("It does not take the file: {number} {words}"),
            })
        };
        match (self.step, number) {
            (Step::Word(i), 200..=399) => {
                let next = word(i, code);
                self.step = match next {
                    Some(_) => Step::Word(i + 1),
                    None => Step::Where,
                };
                let next = next.unwrap_or("PASV".into());
                self.control.say(format!("{next}\r\n").as_bytes())?;
            }
            (Step::Where, 227) => {
                let Some(port) = port(words) else {
                    return odd();
                };
                self.data.open(wires, host, port);
                let store = format!("STOR /{}.gcode.3mf\r\n", self.name);
                self.control.say(store.as_bytes())?;
                self.step = Step::Store;
            }
            (Step::Store, 100..=199) => self.step = Step::File,
            (Step::Whole, 200..=299) => return Ok(true),
            _ => return odd(),
        }
        Ok(false)
    }

    /// Gives the connections up.
    pub(crate) fn hang_up(&mut self, wires: &mut dyn Wires) {
        self.control.hang_up(wires);
        self.data.hang_up(wires);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_line_by_line() {
        let mut heard = b"220-Hello\r\n 220 not yet\r\n220 there\r\n227 Entering Passive Mode (10,0,0,9,195,80).\r\n2".to_vec();
        assert_eq!(answer(&mut heard), Some((220, "there".into())));
        let (number, words) = answer(&mut heard).unwrap();
        assert_eq!((number, port(&words)), (227, Some(50_000)));
        assert_eq!(answer(&mut heard), None);
        assert_eq!(port("(1,2,3,4,0,22)"), None);
        assert_eq!(port("(1,2,3,4,5)"), None);
    }
}
