// SPDX-License-Identifier: AGPL-3.0-or-later

//! How all printers of all groups stand, for the app: `docs/fleet.md`, "All printers".
//!
//! No device knows that. When somebody wants to see it, their device asks all: whoever hears the
//! question for the first time passes it on, and says how it stands itself to whom it has it
//! from, together with all that it hears from those that it passed it on to. So every device is
//! counted once, and what goes from one to the next stays small: how many printers there are of
//! each sort, and the names of the first few that were asked for.
//!
//! What the app then asks of one of them goes there through any device of its group (`Relay`).

use crate::group::hex;
use crate::json::Json;
use crate::lend::Far;
use crate::line::{From, Listed};
use crate::queue::{Member, Share};
use crate::shop::{Files, Shop, Work};
use crate::sizes::Sizes;
use crate::talk::{Heard, Talk};
use crate::wire;
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Ended, Reason, State, Status};
use hs_wire::{self as w, How, Message, PacketWhat};

/// How many ways there are for a machine to stand.
const HOWS: usize = 7;
/// Milliseconds until what was gathered is said, for more to come in.
const GATHER: u32 = 150;
/// How long a question is known.
const KNOWN_FOR: u32 = 20_000;
/// Nothing more is coming: this long after the last news, if all have answered that are known,
/// and if not, as something may be said again. And at the latest.
const QUIET: (u32, u32) = (1_000, 3_000);
const LONGEST: u32 = 10_000;
/// How long a group that is not heard any more is missed.
const MISSED: u32 = 24 * 3_600_000;
/// The most questions at a time.
const MOST: usize = 12;
/// Bytes that names may take in a packet.
const ROOM: usize = 900;
/// The longest name.
const NAME: usize = 28;
/// How long the way to a device far away is known.
const WAY: u32 = 120_000;

/// A question that is being answered.
#[derive(Clone, Debug)]
struct Round {
    number: u32,
    /// Who asked this device, or its own app.
    asked_by: From,
    about: w::Survey,
    since: u32,
    /// What each of those said that it asked, the last time.
    heard: Vec<(Member, w::Surveyed)>,
    /// When there is something to say, and what was said last.
    due: Option<u32>,
    news: u32,
    /// How often something was said.
    turn: u32,
}

/// What has to do with devices of other groups that somebody looks at.
#[derive(Clone, Debug)]
pub(crate) struct Farm {
    rounds: Vec<Round>,
    talk: Talk<u32>,
    /// Where to say something to a device, and until when that is known.
    ways: Vec<(Member, Way, u32)>,
    /// How many devices with machines other groups have, and when that was heard.
    sizes: Vec<(u16, u8, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Any device of its group.
    Group(u16),
    /// This one has a link with it, or knows who has.
    Through(From),
}

impl Default for Farm {
    fn default() -> Self {
        Self {
            rounds: Vec::new(),
            talk: Talk::new(0),
            ways: Vec::new(),
            sizes: Vec::new(),
        }
    }
}

impl Farm {
    pub(crate) fn start(&mut self, random: u32) {
        self.talk = Talk::new(random);
    }

    pub(crate) fn remember(&mut self, now: u32, group: u16, devices: u32) {
        self.sizes
            .retain(|(known, _, at)| *known != group && now.wrapping_sub(*at) < MISSED);
        if let Ok(devices @ 1..) = devices.try_into() {
            self.sizes.push((group, devices, now));
        }
    }

    fn learn(&mut self, now: u32, device: Member, way: Way) {
        self.ways
            .retain(|(known, _, since)| *known != device && now.wrapping_sub(*since) < WAY);
        if self.ways.len() >= 64 {
            self.ways.remove(0);
        }
        self.ways.push((device, way, now));
    }

    fn way(&self, device: Member) -> Option<Way> {
        let mut ways = self.ways.iter();
        ways.find(|(known, ..)| *known == device)
            .map(|(_, way, _)| *way)
    }
}

fn cut(name: &str) -> String {
    name[..name.floor_char_boundary(NAME)].into()
}

/// By what machines are sorted.
fn place(row: &w::Row) -> (String, &[u8], u32) {
    (row.name.to_lowercase(), &row.device, row.number)
}

impl<F: Files> Shop<F> {
    /// How a machine stands, in one word, how much of what it makes is done, and how long that
    /// takes still.
    pub(crate) fn how(&self, i: usize, status: &Status, away: bool) -> (How, u8, u32) {
        let station = &self.stations[i];
        let share = match status.len {
            0 => 0.0,
            len => status.at as f32 / len as f32,
        };
        let making = |job| {
            let seconds = self.names(&job).seconds as f32;
            let left = match status.minutes_left {
                Some(minutes) => minutes as f32 * 60.0,
                None => seconds * (1.0 - share),
            };
            ((share * 100.0) as u8, left as u32)
        };
        // What it is about otherwise nobody can say.
        if away {
            return (How::TROUBLE, 0, 0);
        }
        let how = match (status.state, station.work) {
            (State::Stopped(_), _) => How::TROUBLE,
            (State::Waiting(reason), _) => match reason {
                Reason::RanOut
                | Reason::Stuck
                | Reason::Low
                | Reason::Filament
                | Reason::Feed(_) => How::FILAMENT,
                _ => How::ASKS,
            },
            (_, Work::Done(_, Ended::Done)) => How::EMPTY,
            (_, Work::Done(..)) => How::TROUBLE,
            (_, Work::Making(job)) => {
                let (done, left) = making(job);
                return (How::WORKS, done, left);
            }
            (_, Work::Fetching(_)) => How::WORKS,
            (_, Work::SetUp(_) | Work::Unknown) => How::ASKS,
            (_, Work::Clear) if station.guide.is_some() || station.wants.is_some() => How::FILAMENT,
            (_, Work::Clear) if station.resting => How::RESTS,
            (_, Work::Clear) if station.config.unchecked || station.next.is_some() => How::ASKS,
            (_, Work::Clear) => How::FREE,
        };
        (how, 0, 0)
    }

    /// This device's own machines, as an answer.
    fn ours(&self, about: &w::Survey) -> w::Surveyed {
        let mut out = w::Surveyed {
            number: about.number,
            counts: alloc::vec![0; HOWS],
            devices: 1,
            ..w::Surveyed::default()
        };
        for station in &self.stations {
            let (how, done, seconds) = station.how;
            out.counts[how.0 as usize] += 1;
            let is_asked_for = about.states & (1 << how.0) != 0
                && (about.text.is_empty()
                    || station.config.name.to_lowercase().contains(&about.text));
            if !is_asked_for {
                continue;
            }
            out.found += 1;
            let what = station.work.job().map(|job| match &station.guest {
                Some(names) => names.clone(),
                None => self.names(&job),
            });
            let what = what.map(|names| match names.part.is_empty() {
                true => names.package,
                false => names.part,
            });
            out.rows.push(w::Row {
                name: cut(&station.config.name),
                device: self.group.me.into(),
                number: station.no.into(),
                group: self.group.lending.number().unwrap_or_default().into(),
                how: how.0,
                what: cut(&what.unwrap_or_default()),
                done: done.into(),
                seconds,
            });
        }
        out
    }

    /// All that is known to a question.
    fn gathered(&self, round: &Round) -> w::Surveyed {
        let mut all = self.ours(&round.about);
        for (_, heard) in &round.heard {
            for (sum, more) in all.counts.iter_mut().zip(&heard.counts) {
                *sum = sum.saturating_add(*more);
            }
            all.found = all.found.saturating_add(heard.found);
            all.devices = all.devices.saturating_add(heard.devices);
            all.rows.extend(heard.rows.iter().cloned());
        }
        // Names take the room of that.
        if round.about.states == 0 {
            (all.sizes, all.few_sizes) = self.sizes(round).to_wire();
        }
        if let Some(behind) = &round.about.behind {
            let behind = place(behind);
            all.rows.retain(|row| place(row) > behind);
        }
        all.rows.sort_by(|a, b| place(a).cmp(&place(b)));
        let mut room = ROOM;
        let fits = all.rows.iter().take_while(|row| {
            let len = row.to_bytes().len() + 3;
            let fits = len <= room;
            room = room.saturating_sub(len);
            fits
        });
        let count = fits.count();
        all.rows.truncate(count);
        all
    }

    /// How many devices there are, as far as this one and those that it has asked know.
    fn sizes(&self, round: &Round) -> Sizes {
        let mut sizes = Sizes::default();
        // One of a group says it for all, and others remember it if that is lost.
        if self.speaks()
            && let Some(number) = self.group.lending.number()
        {
            sizes.says(number, self.group.others.len() + 1);
        }
        if self.speaks() || round.asked_by == From::Here {
            for (group, devices, _) in &self.group.farm.sizes {
                sizes.remember(*group, *devices);
            }
        }
        for (_, heard) in &round.heard {
            sizes.add(&Sizes::from_wire(&heard.sizes, &heard.few_sizes));
        }
        sizes
    }

    /// Asks all devices how they stand. The number to ask for what has come of it with.
    pub(crate) fn survey(&mut self, about: w::Survey) -> u32 {
        let number = self.dice().max(1);
        let about = w::Survey {
            group: self.group.lending.number().unwrap_or_default().into(),
            number,
            text: cut(&about.text).to_lowercase(),
            ..about
        };
        self.pass_survey_on(From::Here, about);
        number
    }

    fn pass_survey_on(&mut self, from: From, about: w::Survey) {
        let now = self.group.now;
        let rounds = &mut self.group.farm.rounds;
        rounds.retain(|round| now.wrapping_sub(round.since) < KNOWN_FOR);
        if rounds.len() >= MOST {
            rounds.remove(0);
        }
        rounds.push(Round {
            number: about.number,
            asked_by: from,
            about: about.clone(),
            since: now,
            heard: Vec::new(),
            due: Some(now.wrapping_add(GATHER)),
            news: now,
            turn: 0,
        });
        self.spread(&PacketWhat::Survey(about), from, true);
    }

    pub(crate) fn hear_survey(&mut self, from: From, about: w::Survey) {
        let rounds = &self.group.farm.rounds;
        if !rounds.iter().any(|round| round.number == about.number) {
            self.pass_survey_on(from, about);
        }
    }

    pub(crate) fn hear_surveyed(&mut self, from: Member, heard: w::Surveyed) {
        let now = self.group.now;
        let rounds = &mut self.group.farm.rounds;
        let Some(round) = rounds.iter_mut().find(|r| r.number == heard.number) else {
            return;
        };
        match round.heard.iter_mut().find(|(id, _)| *id == from) {
            // What it said since has come before this.
            Some((_, known)) if heard.turn <= known.turn => return,
            Some((_, known)) => *known = heard,
            None => round.heard.push((from, heard)),
        }
        round.news = now;
        round.due.get_or_insert(now.wrapping_add(GATHER));
    }

    /// Says what has been gathered, and goes on with what is asked of devices far away.
    #[inline(never)]
    pub(crate) fn tend_farm(&mut self) {
        let now = self.group.now;
        let is_due = |round: &Round| round.due.is_some_and(|at| at.wrapping_sub(now) as i32 <= 0);
        for at in 0..self.group.farm.rounds.len() {
            let round = &self.group.farm.rounds[at];
            if !is_due(round) {
                continue;
            }
            let asked_by = round.asked_by;
            if asked_by != From::Here {
                let turn = round.turn + 1;
                let what = PacketWhat::Surveyed(w::Surveyed {
                    turn,
                    ..self.gathered(round)
                });
                self.group.farm.rounds[at].turn = turn;
                match asked_by {
                    From::Mate(id) => self.group.tell(id, what),
                    From::Far(id) => self.group.lending.tell(Far::Device(id), what),
                    From::Here => {}
                }
            }
            self.group.farm.rounds[at].due = None;
        }
        while let Some(heard) = self.group.farm.talk.tick(now) {
            if let Heard::Answer(ticket, answer) = heard {
                // Perhaps whoever was on the way is off.
                self.group.farm.ways.clear();
                self.answered(ticket, answer);
            }
        }
        while let Some((to, packet)) = self.group.farm.talk.poll() {
            let what = w::Packet::decode(&packet).and_then(|packet| packet.what);
            let (question, answer) = match what {
                Some(PacketWhat::Question(said)) => (Some(said), None),
                Some(PacketWhat::Answer(said)) => (None, Some(said)),
                _ => continue,
            };
            let relay = w::Relay {
                group: self.group.lending.number().unwrap_or_default().into(),
                to: to.into(),
                from: self.group.me.into(),
                question,
                answer,
            };
            self.send(to, relay);
        }
    }

    fn send(&mut self, to: Member, relay: w::Relay) {
        let what = PacketWhat::Relay(relay);
        match self.group.farm.way(to) {
            Some(Way::Group(group)) => self.group.lending.tell(Far::Group(group), what),
            Some(Way::Through(From::Far(id))) => {
                self.group.lending.tell(Far::Device(id), what);
            }
            Some(Way::Through(From::Mate(id))) => self.group.tell(id, what),
            _ if self.group.is_there(to) => self.group.tell(to, what),
            _ => {}
        }
    }

    /// Asks a device of another group something for the app.
    pub(crate) fn ask_far(&mut self, to: Member, group: u16, ticket: u32, question: Vec<u8>) {
        let now = self.group.now;
        // Whoever has passed the last answer on will do it again.
        if self.group.farm.way(to).is_none() {
            self.group.farm.learn(now, to, Way::Group(group));
        }
        self.group.farm.talk.ask(now, to, ticket, question);
    }

    /// Something for this device, or for another one of its group, or from there.
    pub(crate) fn relay(&mut self, from: From, relay: w::Relay) {
        let (Some(to), Some(whom)) = (wire::member(&relay.to), wire::member(&relay.from)) else {
            return;
        };
        let now = self.group.now;
        let way = match from {
            From::Mate(id) if id == whom => None,
            from => Some(Way::Through(from)),
        };
        if let Some(way) = way {
            self.group.farm.learn(now, whom, way);
        }
        if to != self.group.me {
            // Once within the group, and once out of it, and that is all.
            return self.send(to, relay);
        }
        let farm = &mut self.group.farm;
        let heard = match (relay.question, relay.answer) {
            (Some(said), _) => farm.talk.hear_question(now, whom, said),
            (None, Some(said)) => farm.talk.hear_answer(now, whom, said),
            _ => None,
        };
        match heard {
            // It is answered as soon as the machines are at hand.
            Some(Heard::Question(number, question)) => {
                self.group.asked.push((whom, number, question));
            }
            Some(Heard::Answer(ticket, answer)) => self.answered(ticket, answer),
            None => {}
        }
    }

    pub(crate) fn answer_far(&mut self, to: Member, number: u32, answer: Vec<u8>) {
        let now = self.group.now;
        self.group.farm.talk.answer(now, to, number, answer);
    }

    /// What has come of a question so far, for the app. `None`: it is not known any more.
    pub(crate) fn surveyed(&self, number: u32) -> Option<String> {
        let mut rounds = self.group.farm.rounds.iter();
        let round = rounds.find(|r| r.number == number && r.asked_by == From::Here)?;
        let now = self.group.now;
        let age = now.wrapping_sub(round.since);
        let all = self.gathered(round);
        let missing = self.sizes(round).sum().saturating_sub(all.devices);
        let quiet = now.wrapping_sub(round.news);
        let quiet = quiet >= if missing == 0 { QUIET.0 } else { QUIET.1 };
        let mut json = Json::new();
        json.object("", |j| {
            j.yes("over", quiet || age >= LONGEST);
            // Those that are known, and have not answered.
            j.count("missing", missing);
            j.list("counts", |j| {
                all.counts.iter().for_each(|n| j.count("", *n))
            });
            j.count("found", all.found);
            j.list("rows", |j| {
                for row in &all.rows {
                    j.object("", |j| {
                        j.text("name", &row.name);
                        j.text("device", &hex(&row.device));
                        j.count("no", row.number);
                        j.count("group", row.group);
                        j.count("how", row.how);
                        j.text("what", &row.what);
                        j.count("done", row.done);
                        j.count("seconds", row.seconds);
                    });
                }
            });
        });
        Some(json.end())
    }

    /// The jobs of all groups in their order, for the app.
    /// Another one whenever something in the line may look different.
    pub(crate) fn line_rev(&self) -> u32 {
        self.group.line.rev.wrapping_add(self.group.view)
    }

    pub(crate) fn line_list(&self, skip: usize, most: usize, made: bool) -> String {
        let mut json = Json::new();
        let jobs = self.group.line.jobs();
        // Of this group's own it is known here at once how they stand.
        let jobs = jobs.map(|job| {
            let ours = Some(job.group) == self.group.lending.number() && self.is_sure();
            let mut packages = self.queue.packages.iter();
            let package = packages.find(|package| package.share == Share::Shared(job.key));
            let now = package.filter(|_| ours);
            let now = now.and_then(|package| self.stands_now(package, job.key));
            now.map_or(Cow::Borrowed(job), Cow::Owned)
        });
        let jobs: Vec<Cow<'_, Listed>> = jobs.filter(|job| job.is_made() == made).collect();
        json.object("", |j| {
            j.count("rev", self.line_rev());
            j.count("total", jobs.len() as u32);
            j.list("jobs", |j| {
                for job in jobs.iter().skip(skip).take(most) {
                    let copies = u32::from(job.copies);
                    let wanted = job.parts.iter().map(|p| p.copies * copies).sum();
                    let made = job.parts.iter().map(|p| p.made.min(p.copies * copies));
                    j.object("", |j| {
                        let home = hex(&job.key.home);
                        j.text("key", &alloc::format!("{home}-{:010}", job.key.no));
                        j.text("name", &job.name);
                        j.whole("rank", job.rank);
                        j.count("copies", copies);
                        j.count("wanted", wanted);
                        j.count("made", made.sum());
                        j.count("making", job.parts.iter().map(|p| p.making).sum());
                        j.count("left", job.parts.iter().map(|p| p.left).sum());
                        j.yes("held", job.held);
                        // Something did not come out, and waits for somebody to say what now.
                        j.yes("stuck", job.parts.iter().any(|part| part.held));
                        j.yes("changing", self.is_changing(job.key));
                        let mut kinds: Vec<&str> = job.materials().collect();
                        kinds.sort_unstable();
                        kinds.dedup();
                        j.list("kinds", |j| kinds.iter().for_each(|kind| j.text("", kind)));
                    });
                }
            });
        });
        json.end()
    }
}
