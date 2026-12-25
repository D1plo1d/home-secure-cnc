// SPDX-License-Identifier: AGPL-3.0-or-later

//! Questions and answers between devices, over packets that can be lost.
//!
//! Each goes in as many packets as it takes, of `Said` in `proto/shop.proto`.
//!
//! A question is asked again until the whole answer is there, or for so long that
//! there will be none. A device answers a question it has answered already with
//! the same answer, and does nothing twice.

use crate::Member;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use hs_wire::{Message, Packet, Said, packet::What};

/// The most that fits in one packet, with what goes in front.
const PIECE: usize = 1080;
/// The longest question or answer.
const LONGEST: usize = 200 * 1024;
/// Milliseconds until a question is asked again, at first and at most.
const AGAIN: (u32, u32) = (250, 2000);
/// Milliseconds after which there will be no answer.
const GIVE_UP: u32 = 8000;
/// How long an answer is kept in case it did not arrive.
const REMEMBER: u32 = 20_000;
/// The most answers kept, and the longest worth it: a longer one is a piece of a
/// file, and to read it again does no harm.
const KEPT: (usize, usize) = (12, 2000);

/// Something said in pieces.
#[derive(Clone, Debug, Default)]
struct Whole(Vec<Option<Vec<u8>>>);

impl Whole {
    /// Takes a piece, and gives all of it once it is there.
    fn take(&mut self, said: Said) -> Option<Vec<u8>> {
        let (piece, count) = (said.at as usize, said.of as usize);
        if piece >= count || count > LONGEST.div_ceil(PIECE) {
            return None;
        }
        if self.0.len() != count {
            self.0 = alloc::vec![None; count];
        }
        self.0[piece] = Some(said.data);
        self.0
            .iter()
            .all(Option::is_some)
            .then(|| self.0.drain(..).flatten().flatten().collect())
    }
}

#[derive(Clone, Debug)]
struct Asked<T> {
    to: Member,
    number: u32,
    about: T,
    question: Vec<u8>,
    since: u32,
    sent: u32,
    wait: u32,
    answer: Whole,
}

/// Something that has come in.
pub(crate) enum Heard<T> {
    /// A question, to be answered with [`Talk::answer`].
    Question(u32, Vec<u8>),
    /// The answer to one of this device's, or `None`: there will be none.
    Answer(T, Option<Vec<u8>>),
}

/// Questions under way, each about a `T`.
#[derive(Clone, Debug)]
pub(crate) struct Talk<T> {
    next: u32,
    asked: Vec<Asked<T>>,
    hearing: Vec<(Member, u32, u32, Whole)>,
    answered: VecDeque<(Member, u32, u32, Vec<u8>)>,
    out: VecDeque<(Member, Vec<u8>)>,
}

impl<T> Talk<T> {
    /// `random`: so that numbers from before a restart do not come again.
    pub(crate) fn new(random: u32) -> Self {
        Self {
            next: random,
            asked: Vec::new(),
            hearing: Vec::new(),
            answered: VecDeque::new(),
            out: VecDeque::new(),
        }
    }

    /// Sends something as it is, that may be lost.
    pub(crate) fn tell(&mut self, to: Member, what: What) {
        let packet = Packet { what: Some(what) };
        self.out.push_back((to, packet.encode_to_vec()));
    }

    /// The next packet to send.
    pub(crate) fn poll(&mut self) -> Option<(Member, Vec<u8>)> {
        self.out.pop_front()
    }

    pub(crate) fn ask(&mut self, now: u32, to: Member, about: T, question: Vec<u8>) {
        self.next = self.next.wrapping_add(1);
        send(&mut self.out, to, What::Question, self.next, &question);
        self.asked.push(Asked {
            to,
            number: self.next,
            about,
            question,
            since: now,
            sent: now,
            wait: AGAIN.0,
            answer: Whole::default(),
        });
    }

    pub(crate) fn answer(&mut self, now: u32, to: Member, number: u32, answer: Vec<u8>) {
        send(&mut self.out, to, What::Answer, number, &answer);
        if answer.len() <= KEPT.1 {
            if self.answered.len() == KEPT.0 {
                self.answered.pop_front();
            }
            self.answered.push_back((to, number, now, answer));
        }
    }

    /// Asks again what has no answer yet. Gives a question that will have none.
    pub(crate) fn tick(&mut self, now: u32) -> Option<Heard<T>> {
        let since = |then: u32| now.wrapping_sub(then);
        self.hearing.retain(|heard| since(heard.2) < GIVE_UP);
        self.answered.retain(|answer| since(answer.2) < REMEMBER);
        if let Some(at) = self.asked.iter().position(|a| since(a.since) >= GIVE_UP) {
            let asked = self.asked.swap_remove(at);
            return Some(Heard::Answer(asked.about, None));
        }
        for asked in &mut self.asked {
            if since(asked.sent) >= asked.wait && self.out.len() < 64 {
                asked.sent = now;
                asked.wait = (asked.wait * 2).min(AGAIN.1);
                send(
                    &mut self.out,
                    asked.to,
                    What::Question,
                    asked.number,
                    &asked.question,
                );
            }
        }
        None
    }

    /// Takes a piece of an answer to one of this device's questions.
    pub(crate) fn hear_answer(&mut self, now: u32, from: Member, said: Said) -> Option<Heard<T>> {
        let at = self
            .asked
            .iter()
            .position(|asked| asked.to == from && asked.number == said.number)?;
        // It is coming: no need to ask again yet.
        self.asked[at].sent = now;
        self.asked[at].wait = AGAIN.0;
        let whole = self.asked[at].answer.take(said)?;
        let asked = self.asked.swap_remove(at);
        Some(Heard::Answer(asked.about, Some(whole)))
    }

    /// Takes a piece of a question.
    pub(crate) fn hear_question(&mut self, now: u32, from: Member, said: Said) -> Option<Heard<T>> {
        let number = said.number;
        if let Some((_, _, _, answer)) = self
            .answered
            .iter()
            .find(|(to, answered, _, _)| *to == from && *answered == number)
        {
            if said.at == 0 {
                let answer = answer.clone();
                send(&mut self.out, from, What::Answer, number, &answer);
            }
            return None;
        }
        let at = self
            .hearing
            .iter()
            .position(|(who, heard, _, _)| *who == from && *heard == number)
            .unwrap_or_else(|| {
                if self.hearing.len() >= 32 {
                    self.hearing.remove(0);
                }
                self.hearing.push((from, number, now, Whole::default()));
                self.hearing.len() - 1
            });
        let whole = self.hearing[at].3.take(said)?;
        self.hearing.remove(at);
        Some(Heard::Question(number, whole))
    }
}

fn send(
    out: &mut VecDeque<(Member, Vec<u8>)>,
    to: Member,
    what: fn(Said) -> What,
    number: u32,
    all: &[u8],
) {
    let count = all.len().div_ceil(PIECE).max(1);
    for piece in 0..count {
        let bytes = &all[piece * PIECE..all.len().min((piece + 1) * PIECE)];
        let said = Said {
            number,
            at: piece as u32,
            of: count as u32,
            data: bytes.into(),
        };
        let packet = Packet {
            what: Some(what(said)),
        };
        out.push_back((to, packet.encode_to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_packet_fits() {
        let mut out = VecDeque::new();
        let all = alloc::vec![1; LONGEST];
        send(&mut out, [1; 8], What::Question, u32::MAX, &all);
        assert_eq!(out.len(), LONGEST.div_ceil(PIECE));
        // `hs_device::MAX_MACHINE_MESSAGE`.
        assert!(out.iter().all(|(_, packet)| packet.len() <= 1100));
        let mut whole = Whole::default();
        let mut got = None;
        for (_, packet) in out {
            let Some(What::Question(said)) = Packet::decode(&packet[..]).unwrap().what else {
                panic!("it is a question");
            };
            got = whole.take(said);
        }
        assert_eq!(got, Some(all));
    }
}
