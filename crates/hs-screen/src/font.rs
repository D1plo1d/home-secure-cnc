// SPDX-License-Identifier: AGPL-3.0-or-later

//! Letters, as `font/make.py` has made them of Inter, and for Japanese of Noto Sans CJK.

/// A size and weight of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    /// What there is to read.
    Small,
    /// Headings, buttons and figures.
    Strong,
    /// Figures to be read from across the room, and nothing else.
    Large,
}

/// How many pixels a screen has. What is on it is laid out as for the small one, of which the large one shows some more at
/// the side, and all of it a third larger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Size {
    /// 320 by 240.
    #[default]
    Small,
    /// 480 by 320, as on Prusa's printers.
    Large,
}

impl Size {
    /// Pixels across and down.
    pub const fn pixels(self) -> (usize, usize) {
        match self {
            Self::Small => (320, 240),
            Self::Large => (480, 320),
        }
    }

    /// How wide it is as it is laid out. It is 240 high then, whichever it is.
    pub(crate) const fn wide(self) -> i32 {
        match self {
            Self::Small => 320,
            Self::Large => 360,
        }
    }

    /// Where something is in pixels.
    pub(crate) const fn at(self, place: i32) -> i32 {
        match self {
            Self::Small => place,
            Self::Large => (4 * place + 1).div_euclid(3),
        }
    }

    /// How much so many pixels take, as it is laid out.
    pub(crate) const fn takes(self, pixels: i32) -> i32 {
        match self {
            Self::Small => pixels,
            Self::Large => (3 * pixels + 3) / 4,
        }
    }
}

static SMALL: &[u8] = include_bytes!("../font/small.bin");
static STRONG: &[u8] = include_bytes!("../font/strong.bin");
static LARGE: &[u8] = include_bytes!("../font/large.bin");
static SMALL_ON_LARGE: &[u8] = include_bytes!("../font/small-480.bin");
static STRONG_ON_LARGE: &[u8] = include_bytes!("../font/strong-480.bin");
static LARGE_ON_LARGE: &[u8] = include_bytes!("../font/large-480.bin");

/// What stands in front of the table, and what is in it for each letter.
const HEAD: usize = 4;
const ENTRY: usize = 10;

/// One letter.
#[derive(Clone, Copy, Debug)]
pub struct Letter {
    pub wide: i32,
    pub high: i32,
    /// Where its picture begins, from the place on the base.
    pub left: i32,
    pub top: i32,
    /// How far it is to the next one.
    pub on: i32,
    picture: &'static [u8],
}

impl Letter {
    /// How much of a place is ink, from 0 to 15.
    pub fn ink(&self, x: i32, y: i32) -> u8 {
        let row = (y * ((self.wide + 1) / 2)) as usize;
        let two = self.picture.get(row + x as usize / 2).copied();
        let two = two.unwrap_or(0);
        if x % 2 == 0 { two >> 4 } else { two & 15 }
    }
}

impl Font {
    fn bytes(self, on: Size) -> &'static [u8] {
        match (self, on) {
            (Self::Small, Size::Small) => SMALL,
            (Self::Strong, Size::Small) => STRONG,
            (Self::Large, Size::Small) => LARGE,
            (Self::Small, Size::Large) => SMALL_ON_LARGE,
            (Self::Strong, Size::Large) => STRONG_ON_LARGE,
            (Self::Large, Size::Large) => LARGE_ON_LARGE,
        }
    }

    /// How far it is from one line to the next, as it is laid out.
    pub fn line(self) -> i32 {
        self.bytes(Size::Small)[2].into()
    }

    /// The same in pixels.
    pub fn pixels(self, on: Size) -> i32 {
        self.bytes(on)[2].into()
    }

    /// How far below the top of a line its letters stand, in pixels.
    pub fn base(self, on: Size) -> i32 {
        self.bytes(on)[3].into()
    }

    /// A letter, or a circle for one that it does not have.
    pub fn letter(self, on: Size, letter: char) -> Option<Letter> {
        self.find(on, letter).or_else(|| self.find(on, '◌'))
    }

    fn find(self, on: Size, letter: char) -> Option<Letter> {
        let bytes = self.bytes(on);
        let count = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        let (table, pictures) = bytes[HEAD..].split_at(count * ENTRY);
        let of = |i: usize| -> &'static [u8] { &table[i * ENTRY..][..ENTRY] };
        let which = |i: usize| u32::from(u16::from_le_bytes([of(i)[0], of(i)[1]]));
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if which(middle) < u32::from(letter) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low == count || which(low) != u32::from(letter) {
            return None;
        }
        let it = of(low);
        let at = 4 * usize::from(u16::from_le_bytes([it[8], it[9]]));
        Some(Letter {
            wide: it[2].into(),
            high: it[3].into(),
            left: (it[4] as i8).into(),
            top: (it[5] as i8).into(),
            on: it[6].into(),
            picture: &pictures[at..],
        })
    }

    /// How wide a text is, in pixels.
    pub fn wide(self, size: Size, text: &str) -> i32 {
        let on = |letter| self.letter(size, letter).map_or(0, |letter| letter.on);
        text.chars().map(on).sum()
    }
}
