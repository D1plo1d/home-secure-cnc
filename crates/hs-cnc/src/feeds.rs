// SPDX-License-Identifier: AGPL-3.0-or-later

//! A slicer numbers the filaments of a print, and the printer has them wherever somebody has put
//! them. So the numbers in a job's lines are changed as they are read: `T0` in the file may be
//! the third print head. Lines of macros mean the machine's own, and are left as they are.

use crate::command;

/// The most filaments that a job may have.
pub const FEEDS: usize = 16;

/// Where the filaments of a job come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feeds {
    /// For each number that the file may have for one, the print head or the place in a changer.
    pub from: [u8; FEEDS],
    /// The one that the job begins with, by the file's number.
    pub first: u8,
    /// The file never says so.
    pub opens: bool,
    /// There is one place for all of them, and at each change the job waits until a person has
    /// put the next one in: [`Reason::Feed`](crate::Reason::Feed). It does not for one that has
    /// the same behind it in `from`.
    pub by_hand: bool,
}

impl Default for Feeds {
    /// As the file has it.
    fn default() -> Self {
        Self {
            from: core::array::from_fn(|i| i as u8),
            first: 0,
            opens: false,
            by_hand: false,
        }
    }
}

/// What a line of a job says about its filaments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Says {
    /// Nothing.
    Nothing,
    /// This one is next.
    Takes(u8),
    /// How hot the nozzle is to be for this one, and where in the line that is said.
    Heats(u8, usize, usize),
}

/// Words that name a print head with one of these: `EXTRUDER=extruder1`.
const NAMED: [&[u8]; 6] = [
    b"ACTIVATE_EXTRUDER",
    b"SET_HEATER_TEMPERATURE",
    b"TEMPERATURE_WAIT",
    b"SET_PRESSURE_ADVANCE",
    b"SET_EXTRUDER_ROTATION_DISTANCE",
    b"SYNC_EXTRUDER_MOTION",
];
const HEAD: &[u8] = b"extruder";

/// The digits from there on: where they end, and which number that is.
fn number(text: &[u8], at: usize) -> Option<(usize, u8)> {
    let digits = text[at..].iter().take_while(|byte| byte.is_ascii_digit());
    let count = digits.count();
    let value = text.get(at..at + count)?.iter();
    let value = value.fold(0usize, |all, digit| {
        all.saturating_mul(10) + usize::from(digit - b'0')
    });
    (count > 0 && value < FEEDS).then_some((at + count, value as u8))
}

/// What a line without spaces around it says, and which digits of it name a filament. Those of
/// the first print head have none: `extruder`.
fn find(text: &[u8]) -> (Says, Option<(usize, usize, u8)>) {
    let none = (Says::Nothing, None);
    let ends = |at: usize| {
        text.get(at)
            .is_none_or(|byte| byte.is_ascii_whitespace() || *byte == b';')
    };
    let first = command(text);
    if matches!(text.first(), Some(b'T' | b't')) {
        return match number(text, 1) {
            Some((to, which)) if ends(to) => (Says::Takes(which), Some((1, to, which))),
            _ => none,
        };
    }
    let is = |word: &[u8]| first.eq_ignore_ascii_case(word);
    let code = is(b"M104") || is(b"M109");
    let named = NAMED.iter().any(|word| is(word));
    if !code && !named {
        return none;
    }
    let said = text.iter().position(|byte| *byte == b';');
    let said = &text[..said.unwrap_or(text.len())];
    let mut at = first.len();
    while at < said.len() {
        if code && matches!(said[at], b'T' | b't') {
            let end = said[at..].iter().position(u8::is_ascii_whitespace);
            let end = end.map_or(said.len(), |len| at + len);
            return match number(said, at + 1) {
                Some((to, which)) => (Says::Heats(which, at, end), Some((at + 1, to, which))),
                None => none,
            };
        }
        if named && said[at] == b'=' {
            let name = said[at + 1..].get(..HEAD.len());
            if name.is_some_and(|name| name.eq_ignore_ascii_case(HEAD)) {
                let from = at + 1 + HEAD.len();
                let (to, which) = number(said, from).unwrap_or((from, 0));
                if ends(to) {
                    let says = match is(NAMED[0]) {
                        true => Says::Takes(which),
                        false => Says::Nothing,
                    };
                    return (says, Some((from, to, which)));
                }
            }
        }
        at += 1;
    }
    none
}

/// Has the first `len` bytes of a line name the filaments as the machine has them, and says what
/// that is about. The numbers in there are the file's. `None` if there is no room for it.
pub(crate) fn renumber(line: &mut [u8], len: usize, feeds: &Feeds) -> Option<(usize, Says)> {
    let (says, place) = find(&line[..len]);
    let Some((from, to, which)) = place else {
        return Some((len, says));
    };
    let new = feeds.from[usize::from(which)];
    if new == which {
        return Some((len, says));
    }
    // The first print head has no number behind its name.
    let is_name = from > HEAD.len() && line[..from].ends_with_ignoring_case(HEAD);
    let digits = [b'0' + new / 10 % 10, b'0' + new % 10];
    let digits = match new {
        0 if is_name => &[][..],
        10.. => &digits[..],
        _ => &digits[1..],
    };
    let end = from + digits.len() + (len - to);
    if end > line.len() {
        return None;
    }
    line.copy_within(to..len, from + digits.len());
    line[from..from + digits.len()].copy_from_slice(digits);
    let says = match says {
        Says::Heats(which, at, till) => Says::Heats(which, at, till + digits.len() + from - to),
        says => says,
    };
    Some((end, says))
}

/// The same for a line without its end on its way to a machine that does not do that itself:
/// `line` has to have some room behind the first `len` bytes. How long it is then, and which
/// filament comes from now on, by the machine's number, if it says that. `None` if there is no
/// room. `first` of `feeds` is then the one that is in use.
///
/// Two filaments of the file may come from one print head. That stays as hot as the one that is
/// in use wants it, so what is said of the other meanwhile is only a comment.
pub fn renumbered(line: &mut [u8], len: usize, feeds: &mut Feeds) -> Option<(usize, Option<u8>)> {
    let from = line[..len].len() - line[..len].trim_ascii_start().len();
    let text = line[from..len].trim_ascii_end().len();
    let rest = len - from - text;
    // What is behind it has to stay there.
    let end = from + text;
    let (new, says) = {
        let mut own = [0; 256];
        let room = (text + 8).min(own.len());
        own.get_mut(..text)?.copy_from_slice(&line[from..end]);
        let (new, says) = renumber(&mut own[..room], text, feeds)?;
        if from + new + rest > line.len() {
            return None;
        }
        line.copy_within(end..len, from + new);
        line[from..from + new].copy_from_slice(&own[..new]);
        (new, says)
    };
    let place = |which: u8| feeds.from[usize::from(which)];
    let takes = match says {
        Says::Takes(which) => {
            feeds.first = which;
            Some(feeds.from[usize::from(which)])
        }
        Says::Heats(which, ..) if which != feeds.first && place(which) == place(feeds.first) => {
            line[from] = b';';
            None
        }
        _ => None,
    };
    Some((from + new + rest, takes))
}

trait Ends {
    fn ends_with_ignoring_case(&self, end: &[u8]) -> bool;
}

impl Ends for [u8] {
    fn ends_with_ignoring_case(&self, end: &[u8]) -> bool {
        let last = self.len().checked_sub(end.len());
        last.is_some_and(|at| self[at..].eq_ignore_ascii_case(end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::{String, ToString};

    fn told(text: &str, from: &[(usize, u8)]) -> (String, Says) {
        let mut feeds = Feeds::default();
        for (file, machine) in from {
            feeds.from[*file] = *machine;
        }
        let mut line = [0; 80];
        line[..text.len()].copy_from_slice(text.as_bytes());
        let (len, says) = renumber(&mut line, text.len(), &feeds).unwrap();
        (std::str::from_utf8(&line[..len]).unwrap().to_string(), says)
    }

    #[test]
    fn numbers_are_those_of_the_machine() {
        let map = &[(0, 2), (1, 0), (2, 12)];
        for (text, new, says) in [
            ("T0", "T2", Says::Takes(0)),
            ("t2 ; blue", "t12 ; blue", Says::Takes(2)),
            ("T3", "T3", Says::Takes(3)),
            ("M104 T0 S210", "M104 T2 S210", Says::Heats(0, 5, 7)),
            ("M109 S210 T2", "M109 S210 T12", Says::Heats(2, 10, 13)),
            ("M104 S200 ; T1", "M104 S200 ; T1", Says::Nothing),
            (
                "ACTIVATE_EXTRUDER EXTRUDER=extruder1",
                "ACTIVATE_EXTRUDER EXTRUDER=extruder",
                Says::Takes(1),
            ),
            (
                "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=200",
                "SET_HEATER_TEMPERATURE HEATER=extruder2 TARGET=200",
                Says::Nothing,
            ),
            (
                "SET_HEATER_TEMPERATURE HEATER=extruder_fan TARGET=2",
                "SET_HEATER_TEMPERATURE HEATER=extruder_fan TARGET=2",
                Says::Nothing,
            ),
            ("G1 X1 E1", "G1 X1 E1", Says::Nothing),
            ("; T0", "; T0", Says::Nothing),
            // Bambu Lab's have those for something else.
            ("T1000", "T1000", Says::Nothing),
            ("TOOL T0", "TOOL T0", Says::Nothing),
            ("", "", Says::Nothing),
        ] {
            assert_eq!(told(text, map), (new.to_string(), says), "{text}");
        }
    }

    #[test]
    fn a_line_for_another_machine_keeps_what_is_around_it() {
        let mut feeds = Feeds::default();
        (feeds.from[0], feeds.from[1]) = (12, 0);
        for (text, new, takes) in [
            ("  T0 ; red\r", "  T12 ; red\r", Some(12)),
            (
                "ACTIVATE_EXTRUDER EXTRUDER=extruder1\r",
                "ACTIVATE_EXTRUDER EXTRUDER=extruder\r",
                Some(0),
            ),
            ("M104 T1 S200", "M104 T0 S200", None),
            ("START_PRINT TOOL=1", "START_PRINT TOOL=1", None),
            ("", "", None),
            ("\r", "\r", None),
        ] {
            let mut line = [b'x'; 60];
            line[..text.len()].copy_from_slice(text.as_bytes());
            let (len, found) = renumbered(&mut line, text.len(), &mut feeds).unwrap();
            assert_eq!(std::str::from_utf8(&line[..len]).unwrap(), new);
            assert_eq!(found, takes, "{text}");
        }
        assert_eq!(renumbered(&mut b"T0".clone(), 2, &mut feeds), None);
    }

    #[test]
    fn a_head_for_two_filaments_stays_as_hot_as_one_wants_it() {
        let (mut feeds, mut all) = (Feeds::default(), String::new());
        (feeds.from[0], feeds.from[1]) = (3, 3);
        for text in [
            "M104 S200",
            "M104 T1 S100",
            "T1",
            "M109 T1 S190",
            "M104 T0 S100",
            "M104 T2 S9",
        ] {
            let mut line = [0; 40];
            line[..text.len()].copy_from_slice(text.as_bytes());
            let (len, _) = renumbered(&mut line, text.len(), &mut feeds).unwrap();
            all += std::str::from_utf8(&line[..len]).unwrap();
            all += "\n";
        }
        assert_eq!(
            all,
            "M104 S200\n;104 T3 S100\nT3\nM109 T3 S190\n;104 T3 S100\nM104 T2 S9\n"
        );
    }

    #[test]
    fn a_line_without_room_is_not_cut_short() {
        let mut feeds = Feeds::default();
        feeds.from[1] = 10;
        assert_eq!(renumber(&mut b"T1".clone(), 2, &feeds), None);
        feeds.from[1] = 9;
        assert!(renumber(&mut b"T1".clone(), 2, &feeds).is_some());
    }
}
