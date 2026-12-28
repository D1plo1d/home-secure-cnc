// SPDX-License-Identifier: AGPL-3.0-or-later

//! Saying something again until it is heard.
//!
//! Packets between devices can be lost. What everybody waits for (who gets the next job, who
//! has some of it, how all printers stand) goes with a number (`Packet::wants`), and whoever
//! hears it says so (`Got`). If nobody does, it is said again, a few times. Nothing here has to
//! work for the queue to be right: all that is said can be lost for good, or come twice.

use crate::lend::Far;
use crate::queue::Member;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use hs_wire::{self as w, PacketWhat};

/// Milliseconds until something is said again, to a device of this group and to one of
/// another. After every second time twice as long.
const AGAIN: (u32, u32) = (250, 500);
/// How often.
const TIMES: u32 = 6;
/// The most that is kept, and how many numbers are known that came already.
const MOST: usize = 256;
const HEARD: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum To {
    Mate(Member),
    Far(Far),
}

#[derive(Clone, Debug)]
struct Said {
    number: u32,
    to: To,
    what: PacketWhat,
    /// When it is said again. `None`: it is only just being said.
    due: Option<u32>,
    times: u32,
}

/// What has been said and not been heard yet, as far as this device knows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sure {
    next: u32,
    said: Vec<Said>,
    heard: VecDeque<(Member, u32)>,
}

/// Whether it matters that something is heard, and soon.
fn matters(to: To, what: &PacketWhat) -> bool {
    // Who hears that is not known, and there are many.
    if matches!(to, To::Far(Far::Near | Far::Anyone)) {
        return false;
    }
    match what {
        PacketWhat::Idle(_)
        | PacketWhat::Offer(_)
        | PacketWhat::Take(_)
        | PacketWhat::Taken(_)
        | PacketWhat::Holds(_)
        | PacketWhat::Listed(_)
        | PacketWhat::Lacks(_)
        | PacketWhat::PassedOver(_)
        | PacketWhat::JobChange(_)
        | PacketWhat::Survey(_)
        | PacketWhat::Surveyed(_) => true,
        // Those have questions of their own, or come again anyway.
        _ => false,
    }
}

/// Whether what is said now stands in for what was said before to the same.
fn replaces(new: &PacketWhat, old: &PacketWhat) -> bool {
    match (new, old) {
        (PacketWhat::Holds(new), PacketWhat::Holds(old)) => {
            (new.group, &new.job) == (old.group, &old.job)
        }
        (PacketWhat::Listed(new), PacketWhat::Listed(old)) => {
            // What it can be made with goes in several.
            new.key == old.key && old.ways.is_empty()
        }
        (PacketWhat::Surveyed(new), PacketWhat::Surveyed(old)) => new.number == old.number,
        (PacketWhat::Idle(new), PacketWhat::Idle(old)) => new.device == old.device,
        (PacketWhat::Take(new), PacketWhat::Take(old)) => new.token == old.token,
        (PacketWhat::Taken(new), PacketWhat::Taken(old)) => new.token == old.token,
        _ => false,
    }
}

impl Sure {
    /// `random`: so that numbers from before a restart do not come again.
    pub(crate) fn start(&mut self, random: u32) {
        self.next = random;
    }

    /// The packet to say something with.
    pub(crate) fn packet(&mut self, to: To, what: PacketWhat) -> w::Packet {
        let mut wants = 0;
        if matters(to, &what) {
            self.said
                .retain(|said| said.to != to || !replaces(&what, &said.what));
            if self.said.len() < MOST {
                self.next = self.next.wrapping_add(1).max(1);
                wants = self.next;
                self.said.push(Said {
                    number: wants,
                    to,
                    what: what.clone(),
                    due: None,
                    times: 0,
                });
            }
        }
        w::Packet {
            what: Some(what),
            wants,
        }
    }

    /// Somebody has heard it.
    pub(crate) fn got(&mut self, number: u32) {
        self.said.retain(|said| said.number != number);
    }

    /// Whether something comes for the first time.
    pub(crate) fn is_new(&mut self, from: Member, number: u32) -> bool {
        if self.heard.contains(&(from, number)) {
            return false;
        }
        if self.heard.len() >= HEARD {
            self.heard.pop_front();
        }
        self.heard.push_back((from, number));
        true
    }

    /// The next thing to say again.
    pub(crate) fn again(&mut self, now: u32) -> Option<(To, w::Packet)> {
        for said in &mut self.said {
            let first = match said.to {
                To::Mate(_) => AGAIN.0,
                To::Far(_) => AGAIN.1,
            };
            let due = *said.due.get_or_insert(now.wrapping_add(first));
            if due.wrapping_sub(now) as i32 > 0 {
                continue;
            }
            said.times += 1;
            said.due = Some(now.wrapping_add(first << (said.times / 2).min(8)));
            let packet = w::Packet {
                what: Some(said.what.clone()),
                wants: said.number,
            };
            let (to, number, last) = (said.to, said.number, said.times >= TIMES);
            if last {
                self.got(number);
            }
            return Some((to, packet));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(group: u32) -> PacketWhat {
        PacketWhat::Holds(w::Holds {
            group,
            ..w::Holds::default()
        })
    }

    #[test]
    fn what_nobody_has_heard_is_said_again_and_not_for_ever() {
        let mut sure = Sure::default();
        let to = To::Far(Far::Group(3));
        let first = sure.packet(to, holds(1));
        assert_ne!(first.wants, 0);
        let mut times = 0;
        for now in 0..60_000 {
            if let Some((again, packet)) = sure.again(now) {
                assert_eq!((again, &packet), (to, &first));
                times += 1;
            }
        }
        assert_eq!(times, TIMES);
        let second = sure.packet(to, holds(1));
        assert!(sure.again(0).is_none());
        sure.got(second.wants);
        assert!(sure.again(10_000).is_none());
    }

    #[test]
    fn what_is_said_later_stands_in_for_what_was_said_before() {
        let mut sure = Sure::default();
        let to = To::Mate([1; 8]);
        sure.packet(to, holds(1));
        let new = sure.packet(to, holds(1));
        let other = sure.packet(to, holds(2));
        assert!(sure.again(0).is_none());
        let said: Vec<_> = core::iter::from_fn(|| sure.again(1_000)).collect();
        assert_eq!(said, [(to, new), (to, other)]);
    }

    #[test]
    fn what_comes_twice_is_known() {
        let mut sure = Sure::default();
        assert!(sure.is_new([1; 8], 5));
        assert!(!sure.is_new([1; 8], 5));
        assert!(sure.is_new([2; 8], 5));
    }

    /// Nobody knows how many hear that.
    #[test]
    fn what_goes_to_many_wants_no_answer() {
        let mut sure = Sure::default();
        let packet = sure.packet(To::Far(Far::Near), holds(1));
        assert_eq!(packet.wants, 0);
    }
}
