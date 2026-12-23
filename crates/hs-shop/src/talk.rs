// SPDX-License-Identifier: AGPL-3.0-or-later

//! Questions and answers between devices, over packets that can be lost.
//!
//! ```text
//! 01 ‖ number[4] ‖ piece[1] ‖ pieces[1] ‖ bytes    a question
//! 02 ‖ number[4] ‖ piece[1] ‖ pieces[1] ‖ bytes    its answer
//! ```
//!
//! A question is asked again until the whole answer is there, or for so long that
//! there will be none. A device answers a question it has answered already with
//! the same answer, and does nothing twice.

use crate::Member;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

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

const QUESTION: u8 = 1;
const ANSWER: u8 = 2;

/// Something said in pieces.
#[derive(Clone, Debug, Default)]
struct Whole(Vec<Option<Vec<u8>>>);

impl Whole {
    /// Takes a piece, and gives all of it once it is there.
    fn take(&mut self, piece: u8, count: u8, bytes: &[u8]) -> Option<Vec<u8>> {
        let (piece, count) = (usize::from(piece), usize::from(count));
        if piece >= count || count * PIECE > LONGEST + PIECE {
            return None;
        }
        if self.0.len() != count {
            self.0 = alloc::vec![None; count];
        }
        self.0[piece] = Some(bytes.to_vec());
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
    Answer(Member, T, Option<Vec<u8>>),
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
    pub(crate) fn tell(&mut self, to: Member, message: Vec<u8>) {
        self.out.push_back((to, message));
    }

    /// The next packet to send.
    pub(crate) fn poll(&mut self) -> Option<(Member, Vec<u8>)> {
        self.out.pop_front()
    }

    /// Whether little is waiting to be sent, so that more may be asked for.
    pub(crate) fn is_quiet(&self) -> bool {
        self.out.len() < 16
    }

    pub(crate) fn ask(&mut self, now: u32, to: Member, about: T, question: Vec<u8>) {
        self.next = self.next.wrapping_add(1);
        send(&mut self.out, to, QUESTION, self.next, &question);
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
        send(&mut self.out, to, ANSWER, number, &answer);
        if answer.len() <= KEPT.1 {
            if self.answered.len() == KEPT.0 {
                self.answered.pop_front();
            }
            self.answered.push_back((to, number, now, answer));
        }
    }

    /// Whether something is being asked of a device, or of any.
    pub(crate) fn is_asking(&self, of: Option<Member>, about: &T) -> bool
    where
        T: PartialEq,
    {
        self.asked
            .iter()
            .any(|asked| asked.about == *about && of.is_none_or(|of| of == asked.to))
    }

    /// Asks again what has no answer yet. Gives a question that will have none.
    pub(crate) fn tick(&mut self, now: u32) -> Option<Heard<T>> {
        let since = |then: u32| now.wrapping_sub(then);
        self.hearing.retain(|heard| since(heard.2) < GIVE_UP);
        self.answered.retain(|answer| since(answer.2) < REMEMBER);
        if let Some(at) = self.asked.iter().position(|a| since(a.since) >= GIVE_UP) {
            let asked = self.asked.swap_remove(at);
            return Some(Heard::Answer(asked.to, asked.about, None));
        }
        for asked in &mut self.asked {
            if since(asked.sent) >= asked.wait && self.out.len() < 64 {
                asked.sent = now;
                asked.wait = (asked.wait * 2).min(AGAIN.1);
                send(
                    &mut self.out,
                    asked.to,
                    QUESTION,
                    asked.number,
                    &asked.question,
                );
            }
        }
        None
    }

    /// Takes a packet, if it is part of a question or an answer.
    pub(crate) fn hear(&mut self, now: u32, from: Member, packet: &[u8]) -> Option<Heard<T>> {
        let [
            kind @ (QUESTION | ANSWER),
            a,
            b,
            c,
            d,
            piece,
            count,
            bytes @ ..,
        ] = packet
        else {
            return None;
        };
        let number = u32::from_be_bytes([*a, *b, *c, *d]);
        if *kind == ANSWER {
            let at = self
                .asked
                .iter()
                .position(|asked| asked.to == from && asked.number == number)?;
            // It is coming: no need to ask again yet.
            self.asked[at].sent = now;
            self.asked[at].wait = AGAIN.0;
            let whole = self.asked[at].answer.take(*piece, *count, bytes)?;
            let asked = self.asked.swap_remove(at);
            return Some(Heard::Answer(from, asked.about, Some(whole)));
        }
        if let Some((_, _, _, answer)) = self
            .answered
            .iter()
            .find(|(to, answered, _, _)| *to == from && *answered == number)
        {
            if *piece == 0 {
                let answer = answer.clone();
                send(&mut self.out, from, ANSWER, number, &answer);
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
        let whole = self.hearing[at].3.take(*piece, *count, bytes)?;
        self.hearing.remove(at);
        Some(Heard::Question(number, whole))
    }
}

fn send(out: &mut VecDeque<(Member, Vec<u8>)>, to: Member, kind: u8, number: u32, all: &[u8]) {
    let count = all.len().div_ceil(PIECE).max(1);
    for piece in 0..count {
        let bytes = &all[piece * PIECE..all.len().min((piece + 1) * PIECE)];
        let mut packet = Vec::with_capacity(7 + bytes.len());
        packet.push(kind);
        packet.extend_from_slice(&number.to_be_bytes());
        packet.extend_from_slice(&[piece as u8, count as u8]);
        packet.extend_from_slice(bytes);
        out.push_back((to, packet));
    }
}
