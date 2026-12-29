// SPDX-License-Identifier: AGPL-3.0-or-later

//! Room for what is large: queues and what the filters remember.
//!
//! An [`Engine`](crate::Engine) with all of that inside is 30 kB, and one is moved a few times
//! while it is put together, which no chip has the stack for. So with the feature `lent` it only
//! borrows it, for good, from a `static` with a [`Space`] in it. Without, it is on the heap, and
//! nobody has to think about it.

use crate::filter::{HALF_WINDOW, KEPT};
use crate::plan::{EMPTY, Queued};

/// So many of something, somewhere else.
#[cfg(feature = "lent")]
pub type Room<T> = &'static mut [T];
/// So many of something, somewhere else.
#[cfg(not(feature = "lent"))]
pub type Room<T> = alloc::boxed::Box<[T]>;

/// Room for moves made aside, less one.
pub(crate) const ASIDE: usize = 8;

/// All that an [`Engine`](crate::Engine) needs.
#[derive(Debug, Default)]
pub struct Rooms {
    pub(crate) queue: Room<Queued>,
    pub(crate) aside: Room<Queued>,
    pub(crate) filters: Filters,
    /// For motors that go by themselves, if the machine has any: see [`Self::and`].
    pub(crate) owns: crate::Owns,
}

impl Rooms {
    /// The same with room for motors that go by themselves.
    pub fn and(self, owns: crate::Owns) -> Self {
        Self { owns, ..self }
    }
}

/// What the filters of the axes and the extruder need.
#[derive(Debug, Default)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Filters {
    pub(crate) axes: [Room<i32>; 3],
    pub(crate) extruder: [Room<i32>; 2],
}

/// Memory for [`Rooms`], for an engine with room for `N` moves. Nothing but zeros, so it takes
/// no room in a program's file.
#[cfg(feature = "lent")]
#[derive(Debug)]
pub struct Space<const N: usize> {
    queue: [Queued; N],
    aside: [Queued; ASIDE],
    axes: [[i32; KEPT]; 3],
    past: [i32; KEPT],
    middle: [i32; HALF_WINDOW],
}

#[cfg(feature = "lent")]
impl<const N: usize> Space<N> {
    /// That.
    pub const NEW: Self = Self {
        queue: [EMPTY; N],
        aside: [EMPTY; ASIDE],
        axes: [[0; KEPT]; 3],
        past: [0; KEPT],
        middle: [0; HALF_WINDOW],
    };

    /// Lends it all.
    pub fn lend(&'static mut self) -> Rooms {
        Rooms {
            queue: &mut self.queue,
            aside: &mut self.aside,
            filters: Filters {
                axes: self.axes.each_mut().map(|axis| &mut axis[..]),
                extruder: [&mut self.past, &mut self.middle],
            },
            owns: crate::Owns::default(),
        }
    }
}

#[cfg(not(feature = "lent"))]
impl Rooms {
    /// Room for `count` moves.
    pub fn new(count: usize) -> Self {
        Self {
            queue: alloc::vec![EMPTY; count].into(),
            aside: alloc::vec![EMPTY; ASIDE].into(),
            filters: Filters::new(),
            owns: crate::Owns::on_heap(count),
        }
    }
}

#[cfg(not(feature = "lent"))]
impl Filters {
    /// Enough.
    pub fn new() -> Self {
        let zeros = |count: usize| -> Room<i32> { alloc::vec![0; count].into() };
        Self {
            axes: [zeros(KEPT), zeros(KEPT), zeros(KEPT)],
            extruder: [zeros(KEPT), zeros(HALF_WINDOW)],
        }
    }
}
