// SPDX-License-Identifier: AGPL-3.0-or-later

//! The part of a job that has been read from its file and that the motion has not come to.
//!
//! The controller holds a fraction of a second of a job made of short lines. What reads the
//! file is a core with much else to do: a picture to encrypt, a card that stops to think, a
//! browser that connects. This lies between the two, and lasts for as long as any of that
//! takes, so that the motion never has to slow down for want of the next line.

/// Memory for the next bytes of a job, used in a circle.
#[derive(Debug, Default)]
pub struct Ahead<'a> {
    room: &'a mut [u8],
    /// Where in the job the bytes here begin and end.
    from: u32,
    to: u32,
    /// How long the job is.
    len: u32,
}

impl<'a> Ahead<'a> {
    /// Without any memory, and so of no use yet.
    pub const fn none() -> Self {
        Self::new(&mut [])
    }

    /// With this much.
    pub const fn new(room: &'a mut [u8]) -> Self {
        Self {
            room,
            from: 0,
            to: 0,
            len: 0,
        }
    }

    /// A job of so many bytes begins. What is here of another is gone.
    pub const fn begin(&mut self, len: u32) {
        (self.from, self.to, self.len) = (0, 0, len);
    }

    /// Where in the job the next bytes to [`Self::put`] are, and how many fit. `None` when it
    /// needs no more.
    pub fn wants(&self) -> Option<(u32, usize)> {
        let room = self.room.len() - self.holds();
        let left = (self.len - self.to) as usize;
        (left > 0 && room > 0).then(|| (self.to, room.min(left)))
    }

    /// Puts bytes behind those that are here. Takes what fits, and says how much that was.
    pub fn put(&mut self, at: u32, bytes: &[u8]) -> usize {
        let Some((_, room)) = self.wants().filter(|(to, _)| *to == at) else {
            return 0;
        };
        let bytes = &bytes[..room.min(bytes.len())];
        let start = at as usize % self.room.len();
        let (first, rest) = bytes.split_at(bytes.len().min(self.room.len() - start));
        self.room[start..start + first.len()].copy_from_slice(first);
        self.room[..rest.len()].copy_from_slice(rest);
        self.to += bytes.len() as u32;
        bytes.len()
    }

    /// Takes the next bytes, which are at `at`, and says how many there were. If that is before
    /// those that are here, the job goes round in a loop, and wants them again.
    pub fn take(&mut self, at: u32, out: &mut [u8]) -> usize {
        if at < self.from {
            (self.from, self.to) = (at, at);
        }
        if at != self.from || self.holds() == 0 {
            return 0;
        }
        let count = self.holds().min(out.len());
        let start = at as usize % self.room.len();
        let (first, rest) = out[..count].split_at_mut(count.min(self.room.len() - start));
        first.copy_from_slice(&self.room[start..start + first.len()]);
        rest.copy_from_slice(&self.room[..rest.len()]);
        self.from += count as u32;
        count
    }

    /// How many bytes are here.
    pub const fn holds(&self) -> usize {
        (self.to - self.from) as usize
    }

    /// Whether it should have more before anything else that can wait is done: there is more
    /// of the job, and less than a quarter of what fits is here.
    pub fn is_short(&self) -> bool {
        self.to < self.len && self.holds() < self.room.len() / 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_comes_out_as_it_went_in() {
        let job: [u8; 1000] = core::array::from_fn(|i| (i * 7 + i / 256) as u8);
        for size in [1, 7, 64, 999, 1000, 5000] {
            let mut memory = [0; 5000];
            let mut ahead = Ahead::new(&mut memory[..size]);
            assert_eq!((ahead.wants(), ahead.is_short()), (None, false));
            // One that was given up on.
            ahead.begin(300);
            ahead.put(0, &job[..300]);
            ahead.begin(1000);
            assert_eq!(ahead.wants(), Some((0, size.min(1000))));
            let (mut out, mut at, mut random) = ([0; 1000], 0, 1u32);
            while at < 1000 {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let count = (random >> 16) as usize % 90;
                if let Some((from, room)) = ahead.wants() {
                    let from = from as usize;
                    // More than fits is offered, and what is not asked for is not taken.
                    let offered = &job[from..(from + count).min(1000)];
                    assert_eq!(ahead.put(from as u32 + 1, offered), 0);
                    assert_eq!(ahead.put(from as u32, offered), offered.len().min(room));
                }
                let end = (at + (random >> 24) as usize % 90).min(1000);
                assert_eq!(ahead.take(at as u32 + 1, &mut [0; 9]), 0);
                at += ahead.take(at as u32, &mut out[at..end]);
                assert!(ahead.holds() <= size);
            }
            assert!(out == job, "{size}");
            assert_eq!((ahead.wants(), ahead.is_short()), (None, false));
        }
        assert_eq!(Ahead::none().put(0, &[1]), 0);
    }

    #[test]
    fn it_says_when_it_runs_short() {
        let mut memory = [0; 400];
        let mut ahead = Ahead::new(&mut memory);
        ahead.begin(1000);
        assert!(ahead.is_short());
        ahead.put(0, &[0; 400]);
        assert!(!ahead.is_short());
        ahead.take(0, &mut [0; 301]);
        assert!(ahead.is_short());
        // The rest of a job is all that there is.
        ahead.begin(50);
        ahead.put(0, &[0; 50]);
        assert!(!ahead.is_short());
    }
}
