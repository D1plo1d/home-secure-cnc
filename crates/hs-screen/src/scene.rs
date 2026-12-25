// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is on the screen, as a few boxes and words, and how that becomes pixels.

use crate::code::Code;
use crate::font::Font;
use crate::panel::Act;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::hash::{Hash, Hasher};

/// Pixels across.
pub const WIDE: usize = 320;
/// Pixels down.
pub const HIGH: usize = 240;
/// Rows that are drawn, and sent, at once.
pub const BAND: usize = 4;
/// How many times that is all of them.
pub const BANDS: usize = HIGH / BAND;
/// What a band is in bytes: two a pixel, five bits of red, six of green and five of blue,
/// the high byte first, as displays take them.
pub const BAND_BYTES: usize = WIDE * BAND * 2;

/// What each band shows, as a number that is another if it shows something else.
pub type Marks = [u32; BANDS];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colour(pub u8, pub u8, pub u8);

/// The app's colours for the dark: a screen that is on all night should not light the room.
pub mod colour {
    use super::Colour;
    pub const GROUND: Colour = Colour(0x10, 0x16, 0x14);
    pub const SUNK: Colour = Colour(0x22, 0x2d, 0x29);
    pub const PRESSED: Colour = Colour(0x3a, 0x4a, 0x44);
    pub const INK: Colour = Colour(0xe8, 0xee, 0xea);
    pub const MUTED: Colour = Colour(0x9a, 0xa8, 0xa0);
    pub const SPRUCE: Colour = Colour(0x7f, 0xcf, 0xae);
    pub const SPRUCE_PRESSED: Colour = Colour(0xb8, 0xe8, 0xd3);
    pub const ON_SPRUCE: Colour = Colour(0x0c, 0x1a, 0x14);
    pub const BRASS: Colour = Colour(0xe3, 0xb7, 0x5b);
    pub const BRICK: Colour = Colour(0xef, 0x9a, 0x86);
    pub const BRICK_WASH: Colour = Colour(0x5a, 0x2a, 0x20);
}

/// A place on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum What {
    /// With corners as round as this.
    Box(i32),
    /// In one line, from the left.
    Text(Font, String),
    /// A QR code, black on white whatever its colour is.
    Code(Arc<Code>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Item {
    pub(crate) at: Rect,
    colour: Colour,
    pub(crate) what: What,
}

/// Something to press.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    /// Where it is.
    pub(crate) at: Rect,
    /// What it does.
    pub(crate) act: Act,
    /// What it says.
    pub label: String,
}

impl Button {
    /// The middle of it, for a test to press.
    pub fn middle(&self) -> (u16, u16) {
        let Rect { x, y, w, h } = self.at;
        ((x + w / 2) as u16, (y + h / 2) as u16)
    }
}

/// How a button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// What one most likely wants.
    Main,
    Side,
    /// Turns everything off.
    Stop,
}

/// Everything that is on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub(crate) items: Vec<Item>,
    /// What can be pressed.
    pub buttons: Vec<Button>,
    /// What a finger is on.
    pub(crate) pressed: Option<Act>,
}

impl Scene {
    pub(crate) fn block(&mut self, at: Rect, round: i32, colour: Colour) {
        if at.w > 0 && at.h > 0 {
            let what = What::Box(round.min(at.w / 2).min(at.h / 2));
            self.items.push(Item { at, colour, what });
        }
    }

    /// One line of text, cut off with dots if it is wider than `wide`. Returns how wide it is.
    pub(crate) fn text(
        &mut self,
        x: i32,
        y: i32,
        wide: i32,
        font: Font,
        colour: Colour,
        text: &str,
    ) -> i32 {
        let text = fitting(font, text, wide);
        let w = font.wide(&text);
        let at = Rect::new(x, y, w, font.line());
        let what = What::Text(font, text);
        self.items.push(Item { at, colour, what });
        w
    }

    /// Text in up to `most` lines. Returns where the next would be.
    pub(crate) fn lines(
        &mut self,
        at: (i32, i32),
        wide: i32,
        most: usize,
        font: Font,
        colour: Colour,
        text: &str,
    ) -> i32 {
        let (x, mut y) = at;
        let mut rest = text.trim();
        for i in 0..most {
            if rest.is_empty() {
                break;
            }
            // The last line has all that is left, cut off if need be.
            let end = match i + 1 == most {
                true => rest.len(),
                false => line_end(font, rest, wide),
            };
            self.text(x, y, wide, font, colour, rest[..end].trim_end());
            rest = rest[end..].trim_start();
            y += font.line();
        }
        y
    }

    /// A QR code, with its white border.
    pub(crate) fn code(&mut self, x: i32, y: i32, code: Arc<Code>) {
        let at = Rect::new(x, y, code.wide(), code.wide());
        let (colour, what) = (Colour(255, 255, 255), What::Code(code));
        self.items.push(Item { at, colour, what });
    }

    /// How far along something is, from 0 to 1.
    pub(crate) fn bar(&mut self, at: Rect, done: f32) {
        self.block(at, at.h / 2, colour::SUNK);
        let w = (at.w as f32 * done.clamp(0.0, 1.0)) as i32;
        if w > 0 {
            let at = Rect {
                w: w.max(at.h),
                ..at
            };
            self.block(at, at.h / 2, colour::SPRUCE);
        }
    }

    pub(crate) fn button(&mut self, at: Rect, look: Look, label: &str, act: Act) {
        let pressed = self.pressed.as_ref() == Some(&act);
        let (ground, ink) = match (look, pressed) {
            (Look::Main, false) => (colour::SPRUCE, colour::ON_SPRUCE),
            (Look::Main, true) => (colour::SPRUCE_PRESSED, colour::ON_SPRUCE),
            (Look::Side, false) => (colour::SUNK, colour::INK),
            (Look::Side, true) => (colour::PRESSED, colour::INK),
            (Look::Stop, false) => (colour::BRICK_WASH, colour::INK),
            (Look::Stop, true) => (colour::BRICK, colour::ON_SPRUCE),
        };
        self.block(at, 10, ground);
        // Smaller letters if it would not fit otherwise.
        let room = at.w - 12;
        let font = match Font::Strong.wide(label) <= room {
            true => Font::Strong,
            false => Font::Small,
        };
        let w = font.wide(label).min(room);
        let (x, y) = (at.x + (at.w - w) / 2, at.y + (at.h - font.line()) / 2);
        self.text(x, y, room, font, ink, label);
        self.press(at, label, act);
    }

    /// Only the place of a button, for one that looks like something of its own.
    pub(crate) fn press(&mut self, at: Rect, label: &str, act: Act) {
        let label = label.into();
        self.buttons.push(Button { at, act, label });
    }

    /// The words on it, for tests.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|item| match &item.what {
            What::Text(_, text) => Some(text.as_str()),
            What::Box(_) | What::Code(_) => None,
        })
    }

    /// See [`Marks`].
    pub fn marks(&self) -> Marks {
        core::array::from_fn(|band| {
            let (from, to) = ((band * BAND) as i32, ((band + 1) * BAND) as i32);
            let mut mark = Mark(0x811c_9dc5);
            for item in &self.items {
                if item.at.y < to && item.at.y + item.at.h > from {
                    item.hash(&mut mark);
                }
            }
            mark.0
        })
    }

    /// Draws the band with this number.
    pub fn band(&self, band: usize, out: &mut [u8; BAND_BYTES]) {
        let mut row = [colour::GROUND; WIDE];
        for (i, out) in out.as_chunks_mut::<{ 2 * WIDE }>().0.iter_mut().enumerate() {
            row.fill(colour::GROUND);
            let y = (band * BAND + i) as i32;
            for item in &self.items {
                if (item.at.y..item.at.y + item.at.h).contains(&y) {
                    item.draw(y, &mut row);
                }
            }
            for (Colour(r, g, b), out) in row.iter().zip(out.as_chunks_mut::<2>().0) {
                let [r, g, b] = [*r >> 3, *g >> 2, *b >> 3].map(u16::from);
                *out = (r << 11 | g << 5 | b).to_be_bytes();
            }
        }
    }
}

/// Lays a colour over another: `much` of 255.
fn over(place: &mut Colour, colour: Colour, much: u32) {
    let mix = |was: u8, now: u8| {
        ((u32::from(was) * (255 - much) + u32::from(now) * much + 127) / 255) as u8
    };
    *place = Colour(
        mix(place.0, colour.0),
        mix(place.1, colour.1),
        mix(place.2, colour.2),
    );
}

impl Item {
    fn draw(&self, y: i32, row: &mut [Colour; WIDE]) {
        let Rect { x, y: top, w, h } = self.at;
        match &self.what {
            What::Box(round) => {
                // How far into a corner this row is, if it is in one.
                let round = *round;
                let down = (round - (y - top)).max(round - (top + h - 1 - y)).max(0);
                for at in x.max(0)..(x + w).min(WIDE as i32) {
                    let side = (round - (at - x)).max(round - (x + w - 1 - at)).max(0);
                    let much = match down > 0 && side > 0 {
                        true => corner(round, side, down),
                        false => 255,
                    };
                    over(&mut row[at as usize], self.colour, much);
                }
            }
            What::Code(code) => {
                for at in x.max(0)..(x + w).min(WIDE as i32) {
                    row[at as usize] = match code.is_black(at - x, y - top) {
                        true => Colour(0, 0, 0),
                        false => self.colour,
                    };
                }
            }
            What::Text(font, text) => {
                let mut pen = x;
                for letter in text.chars().filter_map(|letter| font.letter(letter)) {
                    let down = y - top - font.base() - letter.top;
                    if (0..letter.high).contains(&down) {
                        for k in 0..letter.wide {
                            let ink = letter.ink(k, down);
                            let place = usize::try_from(pen + letter.left + k).ok();
                            if ink > 0
                                && let Some(place) = place.and_then(|at| row.get_mut(at))
                            {
                                over(place, self.colour, u32::from(ink) * 17);
                            }
                        }
                    }
                    pen += letter.on;
                }
            }
        }
    }
}

/// How much of a pixel is within a round corner, counted at sixteen places in it. The pixel is
/// so many to the side of the corner's middle, and down from it.
fn corner(round: i32, side: i32, down: i32) -> u32 {
    let mut within = 0;
    for i in 0..16 {
        // In eighths of a pixel.
        let (a, b) = (8 * side - 1 - 2 * (i % 4), 8 * down - 1 - 2 * (i / 4));
        within += u32::from(a * a + b * b <= 64 * round * round);
    }
    (within * 255).div_ceil(16)
}

/// A text that is no wider than this, with dots where it was cut off.
fn fitting(font: Font, text: &str, wide: i32) -> String {
    if font.wide(text) <= wide {
        return text.into();
    }
    let mut room = wide - font.wide("…");
    let fits = |letter: &char| {
        room -= font.wide(letter.encode_utf8(&mut [0; 4]));
        room >= 0
    };
    let cut: String = text.chars().take_while(fits).collect();
    let mut cut: String = cut.trim_end().into();
    cut.push('…');
    cut
}

/// Where a line of this text has to end: at a space, or within a word that is wider.
fn line_end(font: Font, text: &str, wide: i32) -> usize {
    let (mut on, mut space) = (0, None);
    let first = text.chars().next().map_or(0, char::len_utf8);
    for (at, letter) in text.char_indices() {
        if letter == ' ' {
            space = Some(at);
        }
        on += font.wide(letter.encode_utf8(&mut [0; 4]));
        if on > wide {
            return space.unwrap_or(at).max(first);
        }
    }
    text.len()
}

/// FNV-1a.
struct Mark(u32);

impl Hasher for Mark {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
        }
    }
    fn finish(&self) -> u64 {
        self.0.into()
    }
}
