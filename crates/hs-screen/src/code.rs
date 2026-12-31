// SPDX-License-Identifier: AGPL-3.0-or-later

//! The QR code that a phone sets the printer up with, while nobody owns it.

use crate::font::Size;
use alloc::vec::Vec;
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

/// How wide a square of the code is, in pixels: half a millimetre on a screen of 2.8 inches,
/// which phones read from a hand's length away. A large screen has 3.5 inches, and pixels a little smaller.
const fn square(size: Size) -> i32 {
    match size {
        Size::Small => 3,
        Size::Large => 4,
    }
}
/// White squares around it, which readers need to find it by.
const BORDER: i32 = 4;
/// The largest code that fits the screen's height, with 425 bytes in it. A printer's link has
/// some 250.
const LARGEST: Version = Version::new(13);

/// A QR code, as squares.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Code {
    /// How many squares it has in a row, without the border.
    size: i32,
    /// Row by row, eight in a byte: whether each is black.
    black: Vec<u8>,
}

impl core::fmt::Debug for Code {
    /// Without what is in it, which is a secret.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Code({0} by {0})", self.size)
    }
}

impl Code {
    /// `None` if there is no room for that much.
    pub(crate) fn new(text: &str) -> Option<Self> {
        let (mut work, mut out) = ([0; LARGEST.buffer_len()], [0; LARGEST.buffer_len()]);
        // Nothing gets dirty or torn on a screen, so there is little to put right.
        let (ecc, least) = (QrCodeEcc::Low, Version::MIN);
        let code =
            QrCode::encode_text(text, &mut work, &mut out, ecc, least, LARGEST, None, true).ok()?;
        let size = code.size();
        let mut black = alloc::vec![0; (size * size) as usize / 8 + 1];
        for (i, at) in (0..size * size).enumerate() {
            if code.get_module(at % size, at / size) {
                black[i / 8] |= 1 << (i % 8);
            }
        }
        Some(Self { size, black })
    }

    /// How wide and high it is in pixels, with its border.
    pub(crate) fn wide(&self, on: Size) -> i32 {
        (self.size + 2 * BORDER) * square(on)
    }

    /// Whether this pixel is black, counted from the border's corner.
    pub(crate) fn is_black(&self, on: Size, x: i32, y: i32) -> bool {
        let (x, y) = (x / square(on) - BORDER, y / square(on) - BORDER);
        let within = |v: i32| (0..self.size).contains(&v);
        let at = (y * self.size + x) as usize;
        within(x) && within(y) && self.black[at / 8] >> (at % 8) & 1 == 1
    }
}
