// SPDX-License-Identifier: GPL-3.0-only
//
// What is told to the display to wake it up, in which order and how long it takes then, is from Prusa-Firmware-Buddy 9.2.0
// (GPLv3): src/guiapi/src/ili9488.cpp. So are where a finger is said to be (src/hw/touchscreen/touchscreen_gt911.cpp) and what
// counts as a click of the knob (src/guiapi/src/Jogwheel.cpp). How the board is told to draw, and that no more than fits its
// memory may be on its way, is from github.com/hyiger/coreone-indx-klipper (GPLv3): src/stm32/display_dma.c. Rewritten in Rust.

//! What a printer of Prusa's has at its front, on the main board: a display, a knob, and what feels a finger. It draws only
//! while nothing else is to be said to the board, and waits while something is about to stop its motors.
//!
//! A printer prints without it: whatever is wrong with it, nothing is done about that but to begin anew with the board.

use alloc::vec::Vec;

use crate::wiring::{Pair, Pin};

/// Pixels across and down.
pub const FRONT: [u16; 2] = [480, 320];

/// Where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Fronts {
    /// What it is spoken to by.
    pub bus: Option<alloc::string::String>,
    /// How many bits a second.
    pub speed: u32,
    /// The pin that says that it is meant.
    pub cs: Pin,
    /// The one that is low for a command, and high for what belongs to one.
    pub dc: Pin,
    /// The one that has it begin anew.
    pub reset: Pin,
    /// The two of a knob and that it is pressed.
    pub knob: Option<[Pin; 3]>,
    /// What feels a finger answers at one of two addresses.
    pub finger: Option<[Pair; 2]>,
}

/// Something to draw, at so many pixels from the left and from above, so wide and so high.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// See [`Self`].
    pub at: [u16; 4],
    /// Red, green and blue.
    pub ground: [u8; 3],
    /// Without it all of it is the ground's colour. Else what else there is, and row by row how much of that: the upper four
    /// bits, for one more pixel than the lower four.
    pub ink: Option<([u8; 3], Vec<u8>)>,
}

/// What is known of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Front {
    /// How often it has begun, all in one colour that nobody knows. Zero until it has.
    pub begun: u32,
    /// Whether all that it was told is drawn.
    pub is_done: bool,
    /// How many clicks the knob was turned to the right, all in all.
    pub turns: i32,
    /// How often it was pressed.
    pub presses: u32,
    /// Where a finger is.
    pub finger: Option<(u16, u16)>,
}

/// Some bytes, without memory of their own: the core with the motors asks nobody for any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Few([u8; PIECE], u8);

impl Few {
    fn new(bytes: &[u8]) -> Self {
        let mut all = [0; PIECE];
        let len = bytes.len().min(PIECE);
        all[..len].copy_from_slice(&bytes[..len]);
        Self(all, len as u8)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0[..usize::from(self.1)]
    }
}

/// What to do next with the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Next {
    Reset(bool),
    /// Bytes for the display: whether it is selected, and whether they belong to a command. None have it let go of.
    Bytes(bool, bool, Few),
    Fill([u16; 4], u32),
    /// The ground and the ink.
    Letters([u16; 4], [u32; 2]),
    More(Few),
}

/// Commands, what belongs to them, and how many milliseconds it takes then.
const WAKE: [(u8, &[u8], u16); 15] = [
    (0xf7, &[0xa9, 0x51, 0x2c, 0x82], 2),
    (0x36, &[0xe0], 2),
    (0x3a, &[0x66], 2),
    (0xb1, &[0xa0, 0x11], 2),
    (0xb4, &[0x02], 2),
    (0xc0, &[0x0f, 0x0f], 2),
    (0xc1, &[0x41], 2),
    (0xc2, &[0x22], 2),
    (0xc5, &[0x00, 0x53, 0x80], 2),
    (0xb7, &[0xc6], 2),
    (
        0xe0,
        &[
            0x00, 0x08, 0x0c, 0x02, 0x0e, 0x04, 0x30, 0x45, 0x47, 0x04, 0x0c, 0x0a, 0x2e, 0x34,
            0x0f,
        ],
        2,
    ),
    (
        0xe1,
        &[
            0x00, 0x11, 0x0d, 0x01, 0x0f, 0x05, 0x39, 0x36, 0x51, 0x06, 0x0f, 0x0d, 0x33, 0x37,
            0x0f,
        ],
        2,
    ),
    (0x21, &[], 2),
    (0x11, &[], 125),
    (0x29, &[], 20),
];
/// The light behind it, that it is set by a number, which way round that is, and whether anything is shown at all.
const LIGHT: [[(u8, &[u8], u16); 4]; 2] = [
    [
        (0x53, &[0x24], 0),
        (0xc8, &[0xb1], 0),
        (0x51, &[0], 0),
        (0x28, &[], 0),
    ],
    [
        (0x53, &[0x24], 0),
        (0xc8, &[0xb1], 0),
        (0x51, &[255], 0),
        (0x29, &[], 0),
    ],
];

/// No more pixels than this in one go, so that something else is said in between: some 10 ms.
const MOST: u32 = 8000;
/// As many bytes about letters as fit a block with what is in front of them.
const PIECE: usize = 44;
/// As much of what it was told may still be on its way from the board to the display, in microseconds. It has room for some 10 ms.
const AHEAD: u64 = 2_000;
/// How often a finger is looked for, and how long it is waited for an answer, or after there was none, in microseconds.
const LOOKS: u64 = 40_000;
const WAITS: u64 = 200_000;
const RESTS: u64 = 5_000_000;
/// What it is, how many fingers there are, and where the first is.
const PRODUCT: u16 = 0x8140;
const STATUS: u16 = 0x814e;

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Off,
    Resets,
    Wakes(usize),
    /// All of it black, from this row on.
    Clears(u16),
    Runs,
}

/// What was asked of what feels a finger.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asked {
    What,
    Status,
    Where,
    Seen,
}

#[derive(Debug)]
struct Finger {
    oids: [u32; 2],
    /// Which of them answers.
    is: Option<usize>,
    tries: usize,
    asked: Option<(Asked, u64)>,
    next: Asked,
    /// Not before this.
    due: u64,
    count: u8,
}

/// One that is on a board.
#[derive(Debug)]
pub(crate) struct Display {
    pub oid: u32,
    pub reset: u32,
    pub knob: Option<u32>,
    speed: u32,
    step: Step,
    /// Not before this, and when the display has got all that the board was told.
    due: u64,
    busy: u64,
    strokes: Vec<Stroke>,
    /// Which of them is next, and how many rows, or bytes, of it are done.
    at: usize,
    done: usize,
    /// What the display is told of itself, the next of it last.
    says: [Option<Next>; 12],
    light: (bool, Option<bool>),
    /// Whether the board has been told to look at the knob, and how it is: the last two times.
    pub looks: bool,
    pins: [u8; 2],
    /// How many reports it has been told that they have come.
    heard: u8,
    finger: Option<Finger>,
    pub is: Front,
}

fn packed([r, g, b]: [u8; 3]) -> u32 {
    // The display has blue first.
    u32::from(b) << 16 | u32::from(g) << 8 | u32::from(r)
}

impl Display {
    pub fn new(
        oid: u32,
        reset: u32,
        knob: Option<u32>,
        speed: u32,
        oids: Option<[u32; 2]>,
    ) -> Self {
        Self {
            oid,
            reset,
            knob,
            speed,
            step: Step::Off,
            due: 0,
            busy: 0,
            strokes: Vec::new(),
            at: 0,
            done: 0,
            says: [None; 12],
            light: (true, None),
            looks: false,
            pins: [3; 2],
            heard: 0,
            finger: oids.map(|oids| Finger {
                oids,
                is: None,
                tries: 0,
                asked: None,
                next: Asked::What,
                due: 0,
                count: 0,
            }),
            is: Front::default(),
        }
    }

    /// The board has begun anew.
    pub fn forget(&mut self) {
        let oids = self.finger.as_ref().map(|finger| finger.oids);
        let mut new = Self::new(self.oid, self.reset, self.knob, self.speed, oids);
        let (is, light) = (self.is, self.light.0);
        core::mem::swap(&mut new.strokes, &mut self.strokes);
        new.at = new.strokes.len();
        // Neither has any memory to give back but that.
        *self = new;
        self.is = Front {
            is_done: false,
            finger: None,
            ..is
        };
        self.light.0 = light;
    }

    /// Draws this, if it was meant for how it is now, and nothing is still to be drawn. Gives back what is not needed any
    /// more, for whoever may take its time to forget it.
    pub fn draw(&mut self, strokes: Vec<Stroke>, begun: u32) -> Vec<Stroke> {
        // If it has begun anew meanwhile, all of it has to be drawn.
        if begun != self.is.begun || self.step != Step::Runs || !self.is.is_done {
            return strokes;
        }
        (self.at, self.done) = (0, 0);
        self.is.is_done = strokes.is_empty();
        core::mem::replace(&mut self.strokes, strokes)
    }

    pub fn light(&mut self, on: bool) {
        self.light.0 = on;
    }

    /// Bytes take so long to get to the display.
    fn takes(&mut self, now: u64, bytes: u64) {
        let speed = u64::from(self.speed.max(1));
        self.busy = self.busy.max(now) + 8_000_000 * bytes / speed + 20;
    }

    /// These commands are next.
    fn say(&mut self, all: &[(u8, &[u8], u16)]) {
        let each = all.iter().flat_map(|(command, with, _)| {
            let with = (!with.is_empty()).then(|| Next::Bytes(true, true, Few::new(with)));
            let command = Next::Bytes(true, false, Few::new(&[*command]));
            let ends = Next::Bytes(false, true, Few::new(&[]));
            [Some(command), with, Some(ends)].into_iter().flatten()
        });
        self.says = [None; 12];
        for (to, says) in self.says.iter_mut().zip(each) {
            *to = Some(says);
        }
        let len = self.says.iter().flatten().count();
        self.says[..len].reverse();
    }

    /// What to tell the board now, if anything.
    pub fn next(&mut self, now: u64) -> Option<Next> {
        if now < self.due || self.busy > now + AHEAD {
            return None;
        }
        if let Some(last) = self.says.iter().rposition(Option::is_some)
            && let Some(says) = self.says[last].take()
        {
            if let Next::Bytes(_, _, bytes) = &says {
                self.takes(now, bytes.bytes().len() as u64);
            }
            if last == 0
                && let Step::Wakes(at) = self.step
            {
                // It takes a moment for that.
                self.due = now + u64::from(WAKE[at - 1].2) * 1000;
            }
            return Some(says);
        }
        match self.step {
            Step::Off => {
                (self.step, self.due) = (Step::Resets, now + 20_000);
                Some(Next::Reset(false))
            }
            Step::Resets => {
                (self.step, self.due) = (Step::Wakes(0), now + 150_000);
                Some(Next::Reset(true))
            }
            Step::Wakes(at) => {
                match WAKE.get(at) {
                    Some(wake) => {
                        self.say(&[*wake]);
                        self.step = Step::Wakes(at + 1);
                    }
                    None => self.step = Step::Clears(0),
                }
                None
            }
            Step::Clears(row) => {
                let [wide, high] = FRONT;
                let rows = (MOST / u32::from(wide)) as u16;
                let rows = rows.min(high - row);
                self.step = match row + rows == high {
                    true => Step::Runs,
                    false => Step::Clears(row + rows),
                };
                if self.step == Step::Runs {
                    self.is.begun = self.is.begun.wrapping_add(1).max(1);
                    self.is.is_done = true;
                }
                self.takes(now, 3 * u64::from(wide) * u64::from(rows));
                Some(Next::Fill([0, row, wide, rows], 0))
            }
            Step::Runs => self.stroke(now),
        }
    }

    fn stroke(&mut self, now: u64) -> Option<Next> {
        if self.done == 0 && self.light.1 != Some(self.light.0) {
            self.say(&LIGHT[usize::from(self.light.0)]);
            self.light.1 = Some(self.light.0);
            return None;
        }
        let Some(stroke) = self.strokes.get(self.at) else {
            self.is.is_done = true;
            return None;
        };
        let [x, y, wide, high] = stroke.at;
        let (ground, done) = (packed(stroke.ground), self.done);
        let Some((ink, bytes)) = &stroke.ink else {
            let rows = (MOST / u32::from(wide.max(1))).clamp(1, u32::from(high) - done as u32);
            let at = [x, y + done as u16, wide, rows as u16];
            self.done += rows as usize;
            if self.done >= usize::from(high) {
                (self.at, self.done) = (self.at + 1, 0);
            }
            self.takes(now, 3 * u64::from(wide) * u64::from(rows));
            return Some(Next::Fill(at, ground));
        };
        if done == 0 {
            self.done = 1;
            let says = Next::Letters(stroke.at, [ground, packed(*ink)]);
            self.takes(now, 11);
            return Some(says);
        }
        let from = done - 1;
        let piece = Few::new(&bytes[from..]);
        let (len, whole) = (piece.bytes().len(), bytes.len());
        let pixels: u64 = piece
            .bytes()
            .iter()
            .map(|byte| u64::from(byte & 15) + 1)
            .sum();
        self.done += len;
        if from + len >= whole {
            (self.at, self.done) = (self.at + 1, 0);
        }
        self.takes(now, 3 * pixels);
        Some(Next::More(piece))
    }

    /// The board says how the knob's pins were, one after the other, and how many reports it knows to have come. Answers with
    /// how many of these are new.
    pub fn hear_knob(&mut self, known: u8, pins: &[u8]) -> u8 {
        // Counted in eight bits.
        let first = known.wrapping_sub(self.heard) as i8;
        let new = (i32::from(first) + pins.len() as i32).clamp(0, pins.len() as i32) as usize;
        for pins in &pins[pins.len() - new..] {
            let [last, before] = self.pins;
            let changed = (pins ^ last) & 3;
            // It rests with both high, or both low.
            if changed != 0 && matches!(pins & 3, 0 | 3) {
                match (changed, (last ^ before) & 3) {
                    (1, 2) => self.is.turns = self.is.turns.wrapping_add(1),
                    (2, 1) => self.is.turns = self.is.turns.wrapping_sub(1),
                    _ => {}
                }
            }
            if pins & 4 == 0 && last & 4 != 0 {
                self.is.presses = self.is.presses.wrapping_add(1);
            }
            if pins & 3 != last & 3 {
                self.pins = [*pins, last];
            } else {
                self.pins[0] = *pins;
            }
        }
        self.heard = self.heard.wrapping_add(new as u8);
        new as u8
    }

    /// What to ask what feels a finger now: which it is, what is written there, and how many bytes are read.
    pub fn ask(&mut self, now: u64) -> Option<(u32, Few, u32)> {
        // It is reset with the display.
        if matches!(self.step, Step::Off | Step::Resets) {
            return None;
        }
        let finger = self.finger.as_mut()?;
        if let Some((_, since)) = finger.asked
            && now.saturating_sub(since) < WAITS
        {
            return None;
        }
        if now < finger.due {
            return None;
        }
        let (place, bytes): (u16, u32) = match finger.next {
            Asked::What => (PRODUCT, 4),
            Asked::Status => (STATUS, 1),
            Asked::Where => (STATUS + 1, 8),
            Asked::Seen => (STATUS, 0),
        };
        let [high, low] = place.to_be_bytes();
        let len = if finger.next == Asked::Seen { 3 } else { 2 };
        let says = Few::new(&[high, low, 0][..len]);
        finger.asked = Some((finger.next, now));
        let oid = finger.oids[finger.is.unwrap_or(finger.tries % 2)];
        Some((oid, says, bytes))
    }

    /// It has answered, or nobody has. Whether that was meant for it.
    pub fn hear_finger(&mut self, now: u64, oid: u32, is_there: bool, bytes: &[u8]) -> bool {
        let Some(finger) = self.finger.as_mut().filter(|it| it.oids.contains(&oid)) else {
            return false;
        };
        let Some((asked, _)) = finger.asked.take() else {
            return true;
        };
        if !is_there {
            finger.tries += 1;
            // One that has answered before may have been disturbed.
            if finger.is.is_none() || finger.tries >= 8 {
                (finger.is, finger.next) = (None, Asked::What);
                finger.due = if finger.tries % 2 == 0 {
                    now + RESTS
                } else {
                    now
                };
            } else {
                (finger.next, finger.due) = (Asked::Status, now + LOOKS);
            }
            self.is.finger = None;
            return true;
        }
        let was = finger.tries;
        (finger.tries, finger.due) = (0, now);
        finger.next = match (asked, bytes) {
            (Asked::What, _) => {
                finger.is = Some(was % 2);
                Asked::Seen
            }
            // It only says something if that is new: a finger that stays where it is, stays.
            (Asked::Status, [status, ..]) if status & 0x80 != 0 => {
                finger.count = status & 15;
                match finger.count {
                    1.. => Asked::Where,
                    0 => {
                        self.is.finger = None;
                        Asked::Seen
                    }
                }
            }
            (Asked::Where, [_, y, y_high, x, x_high, ..]) => {
                let at =
                    |low: u8, high: u8, most: u16| u16::from_le_bytes([low, high]).min(most - 1);
                // Several are no finger that presses something.
                self.is.finger = (finger.count == 1)
                    .then(|| (at(*x, *x_high, FRONT[0]), at(*y, *y_high, FRONT[1])));
                Asked::Seen
            }
            _ => {
                finger.due = now + LOOKS;
                Asked::Status
            }
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn display() -> Display {
        Display::new(1, 2, Some(3), 10_000_000, Some([4, 5]))
    }

    /// All that it says until it has nothing more to say, and how long that takes.
    fn all(display: &mut Display, now: &mut u64) -> Vec<Next> {
        let (mut out, since) = (Vec::new(), *now);
        while *now < since + 3_000_000 {
            out.extend(display.next(*now));
            *now += 1000;
        }
        out
    }

    #[test]
    fn it_wakes_up_and_draws_what_it_is_told() {
        let (mut display, mut now) = (display(), 0);
        display.draw(vec![], 0);
        let said = all(&mut display, &mut now);
        assert_eq!(said[0], Next::Reset(false));
        assert_eq!(said[1], Next::Reset(true));
        assert_eq!(said[2], Next::Bytes(true, false, Few::new(&[0xf7])));
        let rows = |next: &Next| match next {
            Next::Fill(at, 0) => at[3],
            _ => 0,
        };
        assert_eq!(said.iter().map(rows).sum::<u16>(), 320);
        assert_eq!((display.is.begun, display.is.is_done), (1, true));
        // What was meant for how it was before is not drawn.
        let stroke = |ink| Stroke {
            at: [10, 20, 100, 200],
            ground: [1, 2, 3],
            ink,
        };
        display.draw(vec![stroke(None)], 0);
        assert_eq!(all(&mut display, &mut now), []);
        display.draw(
            vec![stroke(None), stroke(Some(([255, 0, 0], vec![0xff; 1250])))],
            1,
        );
        assert!(!display.is.is_done);
        let said = all(&mut display, &mut now);
        assert_eq!(said[0], Next::Fill([10, 20, 100, 80], 0x030201));
        assert_eq!(said[1], Next::Fill([10, 100, 100, 80], 0x030201));
        assert_eq!(said[2], Next::Fill([10, 180, 100, 40], 0x030201));
        assert_eq!(said[3], Next::Letters([10, 20, 100, 200], [0x030201, 0xff]));
        let more = said[4..].iter().map(|next| match next {
            Next::More(bytes) => bytes.bytes().len(),
            other => panic!("{other:?}"),
        });
        assert_eq!(more.sum::<usize>(), 1250);
        assert!(display.is.is_done);
        display.light(false);
        assert_eq!(
            all(&mut display, &mut now).last(),
            Some(&Next::Bytes(false, true, Few::new(&[])))
        );
    }

    #[test]
    fn no_more_is_on_its_way_than_the_board_has_room_for() {
        let (mut display, mut now) = (display(), 0);
        all(&mut display, &mut now);
        let strokes = vec![
            Stroke {
                at: [0, 0, 480, 320],
                ground: [0; 3],
                ink: Some(([255; 3], vec![0x1f; 9600])),
            };
            2
        ];
        display.draw(strokes, 1);
        let (since, mut pixels) = (now, 0u64);
        while !display.is.is_done {
            if let Some(Next::More(bytes)) = display.next(now) {
                pixels += 16 * bytes.bytes().len() as u64;
            }
            // Three bytes for each at 10 Mbit a second is 2.4 us, and it has room for 24 kB.
            let sent = (now - since) * 10 / 24;
            assert!(3 * pixels.saturating_sub(sent) < 20_000, "{pixels} {sent}");
            now += 100;
        }
        assert_eq!(pixels, 2 * 480 * 320);
    }

    #[test]
    fn a_knob_is_turned_and_pressed() {
        let mut display = display();
        // From rest to rest is a click. The board says some of it again until it is told that it has come.
        assert_eq!(display.hear_knob(0, &[0b101, 0b100]), 2);
        assert_eq!(display.is.turns, 1);
        assert_eq!(display.hear_knob(0, &[0b101, 0b100, 0b110]), 1);
        assert_eq!(display.hear_knob(3, &[0b111]), 1);
        assert_eq!(display.is.turns, 2);
        assert_eq!(display.hear_knob(4, &[0b110, 0b100]), 2);
        assert_eq!(display.is.turns, 1);
        // Half a click and back is none.
        assert_eq!(display.hear_knob(6, &[0b101, 0b100]), 2);
        assert_eq!(display.is.turns, 1);
        assert_eq!(display.hear_knob(8, &[0b000, 0b100, 0b000]), 3);
        assert_eq!(display.is.presses, 2);
        assert_eq!(display.is.turns, 1);
        // Said a second time, all of it, as what was answered got lost.
        assert_eq!(display.hear_knob(8, &[0b000, 0b100, 0b000]), 0);
        assert_eq!(display.is.presses, 2);
    }

    #[test]
    fn a_finger_is_felt_at_either_address() {
        let (mut display, mut now) = (display(), 0);
        assert_eq!(display.ask(now), None);
        all(&mut display, &mut now);
        let (oid, says, bytes) = display.ask(now).unwrap();
        assert_eq!((oid, says.bytes(), bytes), (4, &[0x81, 0x40][..], 4));
        assert!(!display.hear_finger(now, 9, true, &[]));
        assert!(display.hear_finger(now, 4, false, &[]));
        let (oid, ..) = display.ask(now).unwrap();
        assert_eq!(oid, 5);
        display.hear_finger(now, 5, true, b"911\0");
        assert_eq!(display.ask(now), Some((5, Few::new(&[0x81, 0x4e, 0]), 0)));
        display.hear_finger(now, 5, true, &[]);
        assert_eq!(display.ask(now), None);
        now += LOOKS;
        assert_eq!(display.ask(now), Some((5, Few::new(&[0x81, 0x4e]), 1)));
        display.hear_finger(now, 5, true, &[0x81]);
        assert_eq!(display.ask(now), Some((5, Few::new(&[0x81, 0x4f]), 8)));
        display.hear_finger(now, 5, true, &[0, 100, 0, 0x2c, 1, 0, 0, 0]);
        assert_eq!(display.is.finger, Some((300, 100)));
        // Nothing new: it is still there.
        for says in [&[][..], &[0], &[0x80]] {
            now += LOOKS;
            assert_eq!(display.is.finger, Some((300, 100)));
            assert!(display.ask(now).is_some());
            display.hear_finger(now, 5, true, says);
        }
        assert_eq!(display.is.finger, None);
        // It is gone, and looked for again after a while.
        for _ in 0..12 {
            now += RESTS;
            let (oid, ..) = display.ask(now).unwrap();
            display.hear_finger(now, oid, false, &[]);
        }
        assert_eq!(display.finger.as_ref().unwrap().is, None);
    }
}
