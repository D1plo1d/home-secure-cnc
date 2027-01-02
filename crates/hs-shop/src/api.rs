// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the web app asks of the shop: `Request` in `proto/shop.proto`.

use crate::access::Caller;
use crate::agree::What as Change;
use crate::group::{Apart, hex};
use crate::json::Json;
use crate::line::Listed;
use crate::share::number_of;
use crate::shop::{AS_PRINTED, Drive, Files, Keeps, NotSetUp, NotTaken, WORDS, Work};
use crate::slicer::{Release, Role};
use crate::{
    Beyond, By, Can, Fit, HERE, Holds, Job, Key, Material, Names, Needs, Never, NewRoll, Package,
    Part, Roll, RollId, Sees, Shape, Share, Shop, Speaks, Spot, Station, StationConfig, Step, Want,
    Way, Which, Wish, roll_id, roll_name, wire,
};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{
    BED, BoardFault, Boards, Command, Ended, Fault, HeatFault, Hot, Kind, Reason, Refusal, Source,
    State, Status, Told, Trouble, Why, Wrong,
};
use hs_wire::{self as w, AnswerWhat as Said, Message, RequestWhat as What};

/// Milliseconds between two events about the same machine.
const EVENT_EVERY: u32 = 500;

/// The longest piece of a file read at once.
const READ: usize = 32 * 1024;

type Answer = Result<Said, &'static str>;

fn number(number: u32) -> Said {
    Said::Number(number)
}

/// JSON, of an object.
fn object(inside: impl FnOnce(&mut Json)) -> Said {
    let mut json = Json::new();
    json.object("", inside);
    Said::Json(json.end())
}

const DONE: Said = Said::Done;

/// For what makes no sense, or is newer than this.
pub(crate) fn not_understood() -> Vec<u8> {
    let what = Some(Said::NotUnderstood);
    w::Answer { what }.to_bytes()
}

impl<F: Files> Shop<F> {
    /// Answers a request of the web app: a `Request` of `proto/shop.proto`, with an
    /// `Answer`. `owner`: whoever asks owns the device.
    pub fn request(
        &mut self,
        owner: bool,
        request: &[u8],
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        self.request_by(
            &if owner {
                Caller::Owner
            } else {
                Caller::Someone
            },
            request,
            drives,
        )
    }

    /// The same, for whoever the fleet's admins have said something about.
    pub fn request_from(
        &mut self,
        asker: &hs_access::Asker<'_>,
        request: &[u8],
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        self.request_by(&Caller::Asker(asker), request, drives)
    }

    fn request_by(
        &mut self,
        by: &Caller<'_>,
        request: &[u8],
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        match w::Request::decode(request).and_then(|r| r.what) {
            Some(what) => self.answer(by, what, drives),
            None => not_understood(),
        }
    }

    /// Does what somebody at the machine itself has pressed on its screen. What can only be
    /// answered with something to look at is of no use there.
    pub fn press(&mut self, what: What, drives: &mut [&mut dyn Drive]) -> Result<(), &'static str> {
        match self.answer_to(&Caller::Someone, what, drives) {
            Some(answer) => answer.map(|_| ()),
            None => Err("not now"),
        }
    }

    pub(crate) fn answer(
        &mut self,
        by: &Caller<'_>,
        what: What,
        drives: &mut [&mut dyn Drive],
    ) -> Vec<u8> {
        let what = match self.answer_to(by, what, drives) {
            Some(Ok(said)) => said,
            Some(Err(why)) => Said::Refused(why.into()),
            None => return not_understood(),
        };
        w::Answer { what: Some(what) }.to_bytes()
    }

    /// `None`: it makes no sense.
    fn answer_to(
        &mut self,
        by: &Caller<'_>,
        what: What,
        drives: &mut [&mut dyn Drive],
    ) -> Option<Answer> {
        if !by.may_ask(&what) {
            return Some(Err("may not"));
        }
        let no = |done: bool, why| {
            Some(match done {
                true => Ok(DONE),
                false => Err(why),
            })
        };
        match what {
            What::Look => Some(Ok(Said::Json(match by.thing() {
                Some(thing) => self.one_print(thing, drives),
                None => self.everything(by, drives),
            }))),
            What::BeginFile(file) => {
                let name = wire::short(file.name)?;
                let only = wire::all(file.only, |which| self.read_which(&which))?;
                let only = Some(only).filter(|only| !only.is_empty());
                let begun = match file.book {
                    true => self.begin_book(&name, file.len),
                    false => self.begin_file(&name, file.len, only),
                };
                Some(begun.map(number).map_err(not_taken))
            }
            What::FilePiece(piece) => {
                let taken = self.piece(piece.file, piece.at, &piece.data);
                Some(taken.map(|()| DONE).map_err(not_taken))
            }
            What::EndFile(end) => Some(match self.end_file(end.file) {
                Some(file) => Ok(object(|j| write_needs(j, &file.needs))),
                None => Err("incomplete"),
            }),
            What::Add(package) => {
                let mut package = crate::keep::package(package)?;
                (package.id, package.held, package.rank) = (0, false, 0);
                for part in &mut package.parts {
                    (part.id, part.made, part.held) = (0, 0, false);
                    part.wish = self.relative_wish(core::mem::take(&mut part.wish));
                }
                Some(self.add(package).map(number).map_err(not_taken))
            }
            What::ChangePackage(change) => {
                use w::ChangePackageWhat as What;
                let (id, what) = (change.package, change.what?);
                if !matches!(what, What::PutBack) && !self.may_change(id) {
                    return Some(Err("apart"));
                }
                match what {
                    What::Remove => return no(self.remove(id), "busy"),
                    What::PutBack => return no(self.restore(id), "gone"),
                    What::MoveTo(to) => {
                        self.move_package(id, usize::try_from(to).ok()?)?;
                    }
                    What::Copies(copies) => {
                        let copies = wire::u16_of(copies).max(1);
                        self.queue.package(id)?;
                        if !self.change_package(id, Change::Copies(copies)) {
                            self.queue.package(id)?.copies = copies;
                        }
                    }
                    What::Hold(held) => {
                        self.queue.package(id)?;
                        if !self.change_package(id, Change::Hold(held)) {
                            self.queue.package(id)?.held = held;
                        }
                    }
                }
                self.changed();
                Some(Ok(DONE))
            }
            What::ChangePart(change) => {
                use w::ChangePartWhat as What;
                let id = change.package;
                let parts = &self.queue.package(id)?.parts;
                let at = parts.iter().position(|p| p.id == change.part)?;
                if !self.may_change(id) {
                    return Some(Err("apart"));
                }
                let what = match change.what? {
                    // Go on with it after something went wrong.
                    What::GoOn => Change::Hold(false),
                    What::Copies(copies) => Change::Copies(wire::u16_of(copies).max(1)),
                    What::Wish(wish) => {
                        let wish = self.relative_wish(wire::wish(wish)?);
                        if wish.words() > WORDS || !self.has_room(wish.words()) {
                            return Some(Err(not_taken(NotTaken::QueueFull)));
                        }
                        Change::Wish(wish)
                    }
                    // One more, as one of those made was no good after all.
                    What::OneMore => {
                        self.one_more(id, at, None);
                        self.changed();
                        return Some(Ok(DONE));
                    }
                    // The same, and which one of the package it was for.
                    What::OneMoreFor(set) => {
                        self.one_more(id, at, Some(wire::u16_of(set)));
                        self.changed();
                        return Some(Ok(DONE));
                    }
                    // It is not being made on a device that is gone.
                    What::NotBeingMade => return no(self.forget_gone(id, at), "not now"),
                    What::TakeBack => return no(self.take_back(id, at), "not now"),
                };
                let absolute = match &what {
                    Change::Wish(wish) => Change::Wish(self.absolute_wish(wish)),
                    what => what.clone(),
                };
                if !self.change_part(id, at, absolute) {
                    let part = &mut self.queue.package(id)?.parts[at];
                    match what {
                        Change::Hold(held) => part.held = held,
                        Change::Copies(copies) => part.copies = copies,
                        Change::Wish(wish) => part.wish = wish,
                        _ => {}
                    }
                }
                self.changed();
                Some(Ok(DONE))
            }
            What::Clear(clear) => {
                let i = clear.machine as usize;
                let there = matches!(self.stations.get(i)?.work, Work::Done(..));
                let cleared = self.clear(i, clear.good);
                if cleared && there {
                    self.sweep(i, &mut **drives.get_mut(i)?);
                }
                no(cleared, "busy")
            }
            What::Command(command) => {
                let i = command.machine as usize;
                self.stations.get(i)?;
                let drive = &mut **drives.get_mut(i)?;
                let command = match command.what? {
                    w::CommandWhat::IsSetUp => {
                        return Some(self.set_up(i, drive).map_or_else(refused, done));
                    }
                    w::CommandWhat::Frame => {
                        return Some(self.frame(i, drive).map_or_else(refused, done));
                    }
                    w::CommandWhat::GoOn => {
                        return Some(self.take_up(i, drive).map_or_else(refused, done));
                    }
                    w::CommandWhat::Say(lines) => {
                        return Some(self.tell(i, &lines, drive).map_or_else(refused, done));
                    }
                    // Its macros have a way of their own.
                    w::CommandWhat::Home(_) if self.stations[i].macros.homes() => {
                        return Some(self.tell(i, "G28", drive).map_or_else(refused, done));
                    }
                    what => read_command(what)?,
                };
                // While a guide is under way the machine is the guide's, but for
                // stopping it.
                if command == Command::Resume && self.has_none(i, drive) {
                    return Some(Err("no filament"));
                }
                // It may stick to what is on the bed, or run into it.
                let moves = matches!(
                    command,
                    Command::Home(_) | Command::Level | Command::Extrude(..) | Command::Nudge(..)
                );
                if moves && self.can_go_on(i) {
                    return Some(Err("unfinished"));
                }
                // Each tool has a zero of its own.
                if matches!(command, Command::Zero(_) | Command::TouchOff(_))
                    && let Err(why) = self.take_tool(i, drive)
                {
                    return Some(refused(why));
                }
                let guided = self.stations[i].guide.is_some();
                if guided && !matches!(command, Command::Stop | Command::Cancel) {
                    return Some(Err("busy"));
                }
                let answer = drive.command(command);
                if answer.is_ok() && command == Command::Heat(BED, 0.0) && self.can_go_on(i) {
                    self.let_cool(i);
                }
                Some(answer.map_or_else(refused, done))
            }
            What::Filament(filament) => {
                let i = filament.machine as usize;
                self.filament(i, filament.what?, &mut **drives.get_mut(i)?)
            }
            What::ReadFile(read) => {
                let mut data = alloc::vec![0; READ];
                let count = self.files.read(read.file, read.at, &mut data);
                data.truncate(count);
                Some(Ok(Said::Piece(w::Piece { data, size: 0 })))
            }
            What::ReadPart(read) if read.name.ends_with(".pack") => {
                let mut all = Role::ALL.into_iter();
                let role = all.find(|role| role.pack() == read.name);
                let Some(pack) = role.and_then(|r| self.release_here(r)).map(|r| r.pack) else {
                    return Some(Err("gone"));
                };
                let mut data = alloc::vec![0; READ];
                let count = self.files.read(number_of(&pack), read.at, &mut data);
                data.truncate(count);
                let size = crate::share::length(&pack);
                Some(Ok(Said::Piece(w::Piece { data, size })))
            }
            What::ReadPart(read) => {
                let file = self.slicer.and_then(|slicer| (slicer.part)(&read.name));
                let Some(file) = file else {
                    return Some(Err("gone"));
                };
                let rest = file.get(read.at as usize..).unwrap_or_default();
                Some(Ok(Said::Piece(w::Piece {
                    data: rest[..rest.len().min(READ)].into(),
                    size: file.len() as u32,
                })))
            }
            What::ForgetAway => no(self.forget_away(), "gone"),
            // A request is not as long as settings may be.
            What::SetUp(it) if it.more => {
                if it.before == 0 {
                    self.typed.clear();
                }
                let len = self.typed.len();
                if len != it.before as usize || len + it.settings.len() > crate::LONGEST_SETTINGS {
                    return None;
                }
                self.typed.push_str(&it.settings);
                Some(Ok(DONE))
            }
            What::SetUp(mut it) => {
                let before = core::mem::take(&mut self.typed);
                if it.before > 0 {
                    if before.len() != it.before as usize {
                        return None;
                    }
                    it.settings.insert_str(0, &before);
                }
                let (name, model) = (wire::short(it.name)?, wire::short(it.model)?);
                let cura = wire::short(it.cura)?;
                if name.trim().is_empty()
                    || it.settings.is_empty()
                    || it.settings.len() > crate::LONGEST_SETTINGS
                    || it.slicing.len() > crate::LONGEST
                {
                    return None;
                }
                if let Err(why) = hs_macro::Macros::read(&it.settings) {
                    return Some(Ok(Said::Wrong(w::Wrong {
                        section: "gcode_macro".into(),
                        key: why.0,
                        why: "macro".into(),
                    })));
                }
                let machine = StationConfig::read(name, model, cura, it.slicing, it.settings);
                let machine = match machine {
                    Ok(machine) => machine,
                    Err(why) => return Some(Ok(write_wrong(why))),
                };
                let i = it.machine.map(|i| i as usize);
                Some(match self.set_up_machine(i, machine, drives) {
                    Ok(i) => Ok(number(i as u32)),
                    Err(NotSetUp::Wrong(why)) => Ok(write_wrong(why)),
                    Err(why) => Err(not_set_up(why)),
                })
            }
            What::TakeAway(of) => {
                let done = self.remove_machine(of.machine as usize, drives);
                Some(done.map(|()| DONE).map_err(not_set_up))
            }
            What::Settings(of) => {
                let station = self.stations.get(of.machine as usize)?;
                Some(Ok(Said::Text((&*station.config.settings).into())))
            }
            What::Barcode(barcode) => match barcode.material {
                None => Some(match self.code(barcode.code) {
                    Some((material, size)) => Ok(object(|j| {
                        write_material(j, material);
                        j.number("full", size.full);
                        j.number("weight", size.weight);
                    })),
                    None => Err("gone"),
                }),
                Some(material) => {
                    let material = wire::material(material)?;
                    self.learn_code(barcode.code, material, wire::size(barcode.size));
                    Some(Ok(DONE))
                }
            },
            // For another device of the group: a number to ask for the answer with.
            What::PassOn(on) => {
                let group = on.group.map(wire::u16_of);
                let ticket = self.pass_on(wire::member(&on.device)?, group, on.request, by.who());
                Some(ticket.map(number).ok_or("away"))
            }
            What::AnswerOf(ticket) => Some(match self.passed_on(ticket.number) {
                None => Err("gone"),
                Some(None) => Err("not yet"),
                Some(Some(answer)) if answer.is_empty() => Err("away"),
                Some(Some(answer)) => Ok(Said::PassedOn(answer)),
            }),
            What::OfferSlicer(offer) => {
                // Only the owner may have one that nobody has signed: `docs/slicer.md`.
                if offer.approved && !by.is_admin() {
                    return Some(Err("owner"));
                }
                if self.is_copying() {
                    // From the card, and it may well be this one.
                    return Some(Err("busy"));
                }
                let wanted = self.offer_slicer(&offer.release, &offer.signature, offer.approved);
                Some(wanted.map(|wanted| number(wanted.into())))
            }
            What::GetSlicer(role) => {
                let role = Role::ALL.get(role as usize)?;
                no(self.ask_for(*role), "gone")
            }
            What::GiveSlicer(piece) => Some(self.give_pack(piece.at, &piece.data).map(|()| DONE)),
            What::ChangeJob(change) => no(self.change_job(change)?, "not now"),
            What::Line(page) => {
                let most = page.most.min(100) as usize;
                Some(Ok(Said::Json(self.line_list(
                    page.skip as usize,
                    most,
                    page.made,
                ))))
            }
            What::Survey(survey) => Some(Ok(number(self.survey(survey)))),
            What::Surveyed(number) => Some(match self.surveyed(number) {
                Some(json) => Ok(Said::Json(json)),
                None => Err("gone"),
            }),
            What::Rolls => {
                let mut json = Json::new();
                json.list("", |j| {
                    for roll in &self.rolls {
                        j.object("", |j| {
                            write_roll(j, roll);
                            if self.is_on(roll.id) {
                                j.yes("on", true);
                            }
                        });
                    }
                });
                Some(Ok(Said::Json(json.end())))
            }
            What::ForgetRoll(of) => no(self.forget_roll(roll_id(&of.id)?), "busy"),
            What::RollLeft(of) => {
                let left = of.left.filter(|left| *left >= 0.0);
                no(self.set_left(roll_id(&of.id)?, left), "gone")
            }
            What::Recordings => Some(Ok(Said::Json(self.recordings()))),
            What::ForgetRecording(id) => no(self.forget_tape(id), "gone"),
            What::Lapses => Some(Ok(Said::Json(self.lapse_list()))),
            What::ForgetLapse(id) => no(self.forget_lapse(id), "gone"),
            What::ForgetLapsesOf(device) => {
                no(self.forget_lapses_of(wire::member(&device)?), "not now")
            }
            What::FetchLapse(id) => no(self.want_lapse(id), "gone"),
            What::FetchFile(id) => no(self.look_for(id), "gone"),
            What::LookThrough(through) => {
                let none = through.camera.is_empty();
                self.look_through(if none {
                    None
                } else {
                    Some(wire::through(through)?)
                });
                Some(Ok(DONE))
            }
            What::Sight(sight) => Some(self.sight(sight, drives)?.map(|()| DONE)),
            What::LockScreen(locked) => {
                if !self.has_screen {
                    return Some(Err("cannot"));
                }
                self.screen_locked = locked;
                self.changed();
                Some(Ok(DONE))
            }
            What::Tongue(w::Tongue { code, seen }) => {
                // One that this software does not know is English on the screen.
                let is_code = code.len() <= 8 && code.bytes().all(|b| b.is_ascii_lowercase());
                if !is_code {
                    return Some(Err("cannot"));
                }
                (self.tongue, self.tongue_seen) = (code, seen);
                self.changed();
                Some(Ok(DONE))
            }
            What::Label(label) => {
                let label = [label.width, label.height].map(wire::u8_of);
                if label != [0; 2] && !label.iter().all(|mm| (10..=200).contains(mm)) {
                    return Some(Err("cannot"));
                }
                self.label = Some(label).filter(|label| *label != [0; 2]);
                self.changed();
                Some(Ok(DONE))
            }
        }
    }

    fn filament(
        &mut self,
        i: usize,
        what: w::FilamentWhat,
        drive: &mut dyn Drive,
    ) -> Option<Answer> {
        use w::FilamentWhat as What;
        let done = match what {
            What::Change(to) => {
                if self.stations.get(i)?.config.unmeasured {
                    return Some(Err("not measured"));
                }
                let spot = to.spot as usize;
                return self.put_on(to, |shop, to| shop.change_roll(i, spot, to, drive));
            }
            What::IsLoaded(to) => {
                let spot = to.spot as usize;
                return self.put_on(to, |shop, to| shop.is_loaded(i, spot, to));
            }
            What::Next => self.change_to_next(i, drive),
            What::Done => self.guide_done(i, drive),
            What::TakenAway(empty) => self.taken_away(i, empty, drive),
            What::More => self.guide_more(i),
            What::LeaveIt => self.guide_stop(i, drive),
            What::StartAnyway => self.start_anyway(i),
            What::CarryOn => self.carry_on(i, drive),
            What::OffSeen(empty) => self.off_seen(i, empty),
            What::Go => self.go(i),
            What::Resting(resting) => {
                self.stations.get_mut(i)?.resting = resting;
                self.changed();
                true
            }
            What::Swaps(swaps) => {
                self.stations.get_mut(i)?.swaps = swaps;
                self.changed();
                true
            }
            What::ByHand(by_hand) => {
                let station = self.stations.get_mut(i)?;
                (station.by_hand, station.go) = (by_hand, false);
                self.changed();
                true
            }
            What::Films(films) => {
                self.stations.get_mut(i)?.films = films;
                self.changed();
                true
            }
            What::Parks(within) => {
                // More than this makes no sense: it does nothing below what melts plastic.
                if !(0.0..=100.0).contains(&within) {
                    return Some(Err("not now"));
                }
                self.stations.get_mut(i)?.parks = within;
                self.changed();
                true
            }
            What::BedRests(to) => {
                let station = self.stations.get_mut(i)?;
                if to != AS_PRINTED && !(0.0..=station.config.can.heat[1]).contains(&to) {
                    return Some(Err("too hot"));
                }
                station.bed_rests = to;
                self.changed();
                true
            }
        };
        Some(if done { Ok(DONE) } else { Err("not now") })
    }

    /// Does something with what is to be put on, which may be nothing.
    fn put_on(
        &mut self,
        to: w::PutOn,
        with: impl FnOnce(&mut Self, Option<RollId>) -> bool,
    ) -> Option<Answer> {
        let material = wire::material(to.material.unwrap_or_default())?;
        let to = match to.roll {
            Some(w::PutOnRoll::Known(id)) => {
                let id = roll_id(&id)?;
                if self.roll(id).is_none() {
                    return Some(Err("gone"));
                }
                Some(id)
            }
            _ if material.kind.is_empty() => None,
            None => Some(self.add_roll(material, NewRoll::default())),
            Some(w::PutOnRoll::New(new)) => {
                let new = NewRoll {
                    id: roll_id(&new.id),
                    name: wire::short(new.name)?,
                    size: wire::size(new.size),
                    left: new.left.filter(|left| *left >= 0.0),
                    tag: wire::tag(&new.tag),
                    hot: wire::hot(new.hot),
                };
                Some(self.add_roll(material, new))
            }
        };
        if !with(self, to) {
            self.leave_roll(to);
            return Some(Err("busy"));
        }
        Some(Ok(Said::Text(wire::from_roll_id(to))))
    }

    /// What there is of [`crate::tape`], the latest first.
    fn recordings(&self) -> String {
        let mut json = Json::new();
        json.list("", |j| {
            for tape in self.tapes.iter().rev() {
                j.object("", |j| {
                    j.count("id", tape.id);
                    j.text("name", &tape.name);
                    j.text("machine", self.taped_on(tape));
                    j.text("of", &tape.of.section);
                    j.count("count", tape.count);
                    j.count("len", tape.len);
                    j.list("files", |j| {
                        tape.reels.iter().for_each(|id| j.count("", *id))
                    });
                    j.yes("cut", tape.is_cut);
                    j.yes("ready", tape.is_ready());
                    if let Some((hertz, from)) = tape.ends {
                        // As text, as both are longer than a number may be here.
                        j.text("hertz", &format!("{hertz}"));
                        j.text(
                            "from",
                            &format!("{}.{:06}", from / 1_000_000, from % 1_000_000),
                        );
                    }
                    if let Some(calibrate) = &tape.of.calibrate {
                        j.text("calibrate", calibrate);
                    }
                    if let Some(map) = tape.of.map {
                        j.list("map", |j| {
                            for (at, step) in map {
                                j.count("", at.into());
                                j.text("", &format!("{step}"));
                            }
                        });
                    }
                });
            }
        });
        json.end()
    }

    /// All that can be seen, the latest of each device first.
    fn lapse_list(&self) -> String {
        let mut json = Json::new();
        json.list("", |j| {
            let all: Vec<_> = self.lapses.all().collect();
            for (device, lapse) in all.into_iter().rev() {
                let (id, here) = self.lapse_stands(device, lapse);
                j.object("", |j| {
                    j.count("id", id);
                    j.text("name", &lapse.name);
                    j.text("machine", &lapse.machine);
                    j.count("pictures", lapse.pictures);
                    j.count("len", crate::share::length(&lapse.shared));
                    j.yes("here", here);
                    if device != HERE {
                        j.text("device", &hex(&device));
                        j.yes("up", self.group.is_there(device));
                        // What that device calls it.
                        j.count("there", lapse.file);
                    }
                    if let Some(got) = self.group.got(id) {
                        j.count("got", got);
                    } else if self.lapses.wanted == Some(lapse.shared) {
                        // Nobody who can be reached has it, or it is about to come.
                        j.yes("missing", self.group.is_missing(&lapse.shared));
                    }
                });
            }
        });
        json.end()
    }

    /// Puts a package in another place among those here: 0 is before everything of every
    /// device.
    pub(crate) fn move_package(&mut self, id: u32, to: usize) -> Option<()> {
        let packages = &self.queue.packages;
        let called = |package: &Package| {
            let job = Self::job_of(package);
            let (home, no) = package.called();
            let home = self.group.absolute(home);
            wire::from_key(job.unwrap_or(Key { home, no }))
        };
        let package = packages.iter().find(|p| p.id == id)?;
        let mut others = packages.iter().filter(|p| p.id != id);
        let what = match to {
            0 => w::ChangeJobWhat::First,
            to => match others.nth(to) {
                Some(before) => w::ChangeJobWhat::Before(called(before)),
                None => w::ChangeJobWhat::Last,
            },
        };
        let change = w::ChangeJob {
            job: Some(called(package)),
            what: Some(what),
        };
        self.change_job(change).map(|_| ())
    }

    /// A machine, by the name its device has for the app.
    fn read_which(&self, which: &w::Machine) -> Option<Which> {
        wire::which(which).map(|which| self.relative(which))
    }

    fn relative(&self, which: Which) -> Which {
        Which {
            device: self.group.relative(which.device),
            ..which
        }
    }

    fn relative_wish(&self, wish: Wish) -> Wish {
        Wish {
            station: wish.station.map(|which| self.relative(which)),
            ..wish
        }
    }

    /// Goes up whenever anything changes that others see: what [`Self::revision`]
    /// counts, and what the group has.
    pub fn seen(&self) -> u32 {
        self.revision.wrapping_add(self.group.view)
    }

    /// Something for every browser to hear now, if anything: how one of the
    /// machines stands, and which revision everything else is at.
    pub fn event(&mut self, drives: &[&mut dyn Drive]) -> Option<Vec<u8>> {
        if let Some(event) = self.others_event() {
            return Some(event);
        }
        self.said.resize(drives.len(), 0);
        let count = drives.len().min(self.stations.len());
        for _ in 0..count {
            let i = self.next_event % count;
            self.next_event = i + 1;
            let due = self.now.wrapping_sub(self.said[i]) >= EVENT_EVERY;
            if due {
                self.said[i] = self.now;
                let mut json = Json::new();
                json.object("", |j| {
                    j.count("rev", self.seen());
                    j.count("i", i as u32);
                    let station = &self.stations[i];
                    j.object("live", |j| self.write_live(j, station, &*drives[i]));
                });
                let event = json.end();
                self.show_others(&event);
                return Some(event.into_bytes());
            }
        }
        None
    }

    /// How one thing in the queue stands, for whoever may watch that and nothing else: they
    /// learn nothing of what else there is.
    fn one_print(&self, key: &[u8], drives: &mut [&mut dyn Drive]) -> String {
        let mut json = Json::new();
        json.object("", |j| {
            j.yes("guest", true);
            let Some(package) = self.package_by(key) else {
                return;
            };
            j.object("print", |j| {
                j.text("name", &package.name);
                j.count("copies", package.copies.into());
                j.count("whole", package.whole().into());
                j.yes("made", package.is_made());
                j.yes("held", package.held);
            });
            j.list("on", |j| {
                for (i, station) in self.stations.iter().enumerate() {
                    if !self.is_making(station, key) {
                        continue;
                    }
                    let Some(status) = drives.get(i).map(|drive| drive.status()) else {
                        continue;
                    };
                    j.object("", |j| {
                        j.text("name", &station.config.name);
                        j.yes("goes", status.state == State::Running);
                        j.count("at", status.at);
                        j.count("len", status.len);
                        if let Some(minutes) = status.minutes_left {
                            j.count("left", minutes.into());
                        }
                        // The only one that whoever watches can be shown from here.
                        let there = i == 0 && self.camera.is_some();
                        match &self.through {
                            // A device of its own: that one shows itself.
                            Some(through) if there => j.text("through", &hex(&through.camera)),
                            _ => j.yes("seen", there),
                        }
                    });
                }
            });
            j.list("elsewhere", |j| {
                for (at, _) in package.parts.iter().enumerate() {
                    for (claim, there) in self.elsewhere(package, at) {
                        j.object("", |j| {
                            j.text("name", &claim.name);
                            j.text("device", &hex(&claim.by.device));
                            j.yes("up", there);
                        });
                    }
                }
            });
        });
        json.end()
    }

    fn everything(&mut self, by: &Caller<'_>, drives: &mut [&mut dyn Drive]) -> String {
        let mut json = Json::new();
        json.object("", |j| {
            if by.shares() {
                j.yes("shares", true);
            }
            // Not there: everything.
            if let Some(may) = by.has() {
                j.list("may", |j| may.for_each(|what| j.text("", what)));
            }
            j.count("rev", self.seen());
            self.write_group(j);
            // There are more printers than those of this group.
            if self.has_others() {
                j.object("line", |j| {
                    j.count("rev", self.line_rev());
                    let (made, open): (Vec<bool>, Vec<bool>) = self
                        .group
                        .line
                        .jobs()
                        .map(Listed::is_made)
                        .partition(|made| *made);
                    j.count("total", open.len() as u32);
                    j.count("made", made.len() as u32);
                    j.text("me", &hex(&self.group.me));
                });
            }
            if self.slicer.is_some() {
                j.yes("slicer", true);
                j.list("interfaces", |j| {
                    self.interfaces().for_each(|version| j.text("", &version));
                });
            }
            if let Some(label) = self.label {
                j.list("label", |j| {
                    label.iter().for_each(|mm| j.count("", (*mm).into()))
                });
            }
            if self.has_screen {
                let locked = self.screen_locked;
                j.text("screen", if locked { "locked" } else { "open" });
            }
            if !self.tongue.is_empty() {
                j.text("tongue", &self.tongue);
            }
            if let Some(camera) = self.camera {
                j.object("camera", |j| {
                    j.count("width", camera.width.into());
                    j.count("height", camera.height.into());
                    j.yes("film", camera.is_film);
                    // Whether what it sees can be kept.
                    j.yes("keeps", self.files.keeps() == Keeps::Lasting);
                });
            }
            if self.usb.is_some() {
                j.yes("webcam", true);
            }
            if let Some(through) = &self.through {
                j.object("through", |j| {
                    j.text("id", &hex(&through.camera));
                    j.text("name", &through.name);
                    j.text("sees", sees(through.sees));
                    j.yes("keeps", self.files.keeps() == Keeps::Lasting);
                });
            }
            j.count("lapses", self.lapses.all().count() as u32);
            j.count("recordings", self.tapes.len() as u32);
            for (role, name) in Role::ALL
                .into_iter()
                .zip(["pack", "mills", "reads", "cuts", "lists", "boards"])
            {
                let (here, wanted) = (self.release_here(role), self.release_wanted(role));
                let known = self.release_known(role);
                let Some(release) = here.or(wanted).or(known) else {
                    continue;
                };
                j.object(name, |j| {
                    j.yes("here", here.is_some());
                    if here.is_none() && self.is_near(role) {
                        j.yes("near", true);
                    }
                    write_release(j, release);
                    if let Some(wanted) = wanted {
                        let (got, coming) = self.pack_stands(role);
                        j.object("next", |j| {
                            write_release(j, wanted);
                            j.yes("coming", coming);
                            j.count("got", got);
                        });
                    }
                });
            }
            j.count("most", self.most_machines as u32);
            j.text(
                "card",
                match self.files.keeps() {
                    Keeps::ForNow if self.away.is_some() => "away",
                    Keeps::ForNow => "none",
                    Keeps::Lasting => "in",
                    Keeps::Lost => "lost",
                },
            );
            if let Some(away) = &self.away {
                j.count("away", away.len() as u32);
            }
            // Setting a machine up is another matter then.
            j.yes("relays", self.relays);
            j.list("stations", |j| {
                for (i, drive) in drives.iter().enumerate().take(self.stations.len()) {
                    j.object("", |j| self.write_station(j, i, &**drive));
                }
            });
            j.list("packages", |j| {
                for package in &self.queue.packages {
                    j.object("", |j| self.write_package(j, package));
                }
            });
            j.list("files", |j| {
                for file in &self.queue.files {
                    j.object("", |j| {
                        j.count("id", file.id);
                        j.text("name", &file.name);
                        j.count("len", file.len);
                        j.yes("here", file.here);
                        j.object("needs", |j| write_needs(j, &file.needs));
                    });
                }
            });
        });
        json.end()
    }

    /// Whether there are printers of other groups that share the line, as far as was heard
    /// lately.
    pub(crate) fn has_others(&self) -> bool {
        let heard = self.group.line.heard;
        heard.is_some_and(|at| self.group.now.wrapping_sub(at) < 600_000)
    }

    /// Who shares the queue, if anybody does.
    fn write_group(&self, j: &mut Json) {
        if self.group.others.is_empty() {
            return;
        }
        j.object("group", |j| {
            j.text("me", &hex(&self.group.me));
            // Without that nothing that is shared is begun or changed.
            j.yes("decides", self.group.board.decides());
            if self.group.full.is_some() {
                j.yes("full", true);
            }
            j.list("others", |j| {
                for other in &self.group.others {
                    j.object("", |j| {
                        j.text("id", &hex(&other.id));
                        j.yes("up", self.group.is_present(other));
                        // Home Secure notices later, and can go on without it then.
                        j.yes("linked", other.up);
                        if let Some(apart) = other.apart.filter(|_| self.group.is_heard(other)) {
                            j.text(
                                "apart",
                                match apart {
                                    Apart::Newer => "newer",
                                    Apart::Older => "older",
                                },
                            );
                        }
                        // What it was called when it was last heard from.
                        j.list("names", |j| {
                            other.stations.iter().for_each(|s| j.text("", &s.name));
                            other.called.iter().for_each(|name| j.text("", name));
                        });
                    });
                }
            });
        });
    }

    fn write_station(&self, j: &mut Json, i: usize, drive: &dyn Drive) {
        let station: &Station = &self.stations[i];
        let can = &station.config.can;
        j.count("no", station.no.into());
        j.text("name", &station.config.name);
        write_tools(j, can);
        if let Some(laser) = station.config.laser {
            j.object("laser", |j| {
                let source = match laser.source {
                    Source::Diode => "diode",
                    Source::Co2 => "co2",
                };
                j.text("type", source);
                j.yes("lid", laser.lid);
                j.yes("cooling", laser.cooling);
            });
        }
        write_sights(j, station);
        j.text("model", &can.model);
        j.list("size", |j| {
            (0..3).for_each(|i| j.number("", can.max[i] - can.min[i]));
        });
        j.list("min", |j| can.min.iter().for_each(|v| j.number("", *v)));
        match can.shape {
            Shape::Square => {}
            Shape::Round(reach) => j.number("round", reach),
            Shape::Belt(clear) => j.number("belt", clear),
        }
        if !station.config.moves.is_empty() {
            j.text("moves", &station.config.moves);
        }
        if station.config.corner != [None; 3] {
            j.list("corner", |j| {
                for end in station.config.corner {
                    let words = end.map_or("", |high| if high { "high" } else { "low" });
                    j.text("", words);
                }
            });
        }
        j.yes("levels", station.config.levels);
        j.yes("macros", !station.macros.is_empty());
        let says = station.macros.says();
        if says.count > 0 {
            j.count("saysCount", says.count);
            j.list("says", |j| {
                says.lines.iter().for_each(|line| j.text("", line));
            });
        }
        if !says.shows.is_empty() {
            j.text("shows", &says.shows);
        }
        if let Some(asks) = says.asks.as_ref().filter(|asks| asks.is_shown) {
            j.object("prompt", |j| {
                j.text("title", &asks.title);
                j.list("texts", |j| {
                    asks.texts.iter().for_each(|text| j.text("", text));
                });
                j.list("buttons", |j| {
                    for button in &asks.buttons {
                        j.object("", |j| {
                            j.text("label", &button.label);
                            j.text("does", &button.does);
                            j.text("style", &button.style);
                        });
                    }
                });
            });
        }
        if let Some(tag) = &station.tag {
            j.object("tag", |j| {
                j.text("uid", &hex(&tag.uid));
                j.text("kind", &tag.kind);
                j.text("brand", &tag.brand);
                j.text("name", &tag.name);
                j.text("finish", tag.finish);
                if let Some([r, g, b]) = tag.colour {
                    j.text("colour", &alloc::format!("#{r:02x}{g:02x}{b:02x}"));
                }
                if let Some([from, to]) = tag.heat {
                    j.number("hot", (from + to) / 2.0);
                }
                if let Some(left) = crate::rolls::left(tag) {
                    j.number("full", tag.length);
                    j.number("weight", 1000.0 * tag.full / tag.length);
                    j.number("left", left);
                }
            });
        }
        if let Some(bed) = station.config.bed {
            j.list("area", |j| bed.iter().for_each(|v| j.number("", *v)));
        }
        let (screws, turn) = &station.config.screws;
        if !screws.is_empty() {
            j.list("screws", |j| {
                screws.iter().for_each(|name| j.text("", name))
            });
            j.number("screwTurn", *turn);
        }
        if !station.config.things.is_empty() {
            j.list("things", |j| {
                for thing in &station.config.things {
                    j.object("", |j| {
                        j.text("is", &thing.name);
                        j.number("most", thing.most);
                        j.yes("between", thing.between);
                        if let Some(sensor) = thing.sensor {
                            j.count("sensor", sensor.into());
                        }
                    });
                }
            });
        }
        j.yes("unchecked", station.config.unchecked);
        if station.config.unmeasured {
            j.yes("unmeasured", true);
        }
        j.count("nozzle", can.nozzle.into());
        j.list("heat", |j| can.heat.iter().for_each(|v| j.number("", *v)));
        if let Some(reach) = &station.config.reach {
            j.object("relay", |j| {
                let speaks = match reach.speaks {
                    Speaks::Moonraker => "moonraker",
                    Speaks::Bambu => "bambu",
                    Speaks::Prusa => "prusa",
                };
                j.text("speaks", speaks);
                j.yes("cable", reach.way == Way::Cable);
            });
        }
        j.text("cura", &station.config.cura);
        j.text("slicing", &station.config.slicing);
        j.yes("own", !station.config.settings.is_empty());
        j.number("way", station.config.way);
        j.count("finest", can.finest.into());
        j.number("spindle", can.spindle);
        j.number("scale", can.scale);
        if station.config.turns {
            j.yes("turns", true);
        }
        j.yes("resting", station.resting);
        if let Some(loaded) = station.loaded() {
            j.object("loaded", |j| write_material(j, loaded));
        }
        for (name, id) in [("roll", station.roll()), ("off", station.off)] {
            if let Some(roll) = id.and_then(|id| self.roll(id)) {
                j.object(name, |j| write_roll(j, roll));
            }
        }
        // Each of its places ends in a nozzle of its own.
        j.yes("heads", station.config.heads);
        if station.spots.len() > 1 {
            // The first is there once more.
            j.list("spots", |j| {
                for (k, spot) in station.spots.iter().enumerate() {
                    j.object("", |j| self.write_spot(j, station, k, spot));
                }
            });
        }
        if !station.is_guided() {
            j.yes("said", true);
        }
        // Where each filament of what comes next is, or of what it makes.
        let pairs = match (&station.next, station.work) {
            (_, Work::Making(_)) => station.pairs.clone(),
            (Some(job), _) => self.pairs_of(i, job),
            _ => Vec::new(),
        };
        if pairs.len() > 1 && station.spots.len() > 1 {
            j.list("pairs", |j| {
                pairs.iter().for_each(|k| j.count("", (*k).into()))
            });
        }
        j.yes("swaps", station.swaps);
        j.yes("hand", station.by_hand);
        j.yes("films", station.films);
        if let Some(job) = &station.next {
            j.object("next", |j| self.write_job(j, job, None));
        }
        j.number("rests", station.bed_rests);
        j.number("parks", station.parks);
        j.object("work", |j| {
            let (is, job) = match station.work {
                Work::Unknown => ("unknown", None),
                Work::Clear => ("clear", None),
                Work::Fetching(job) => {
                    if let Some((got, len)) = self.fetch_stands(i) {
                        j.count("got", got);
                        j.count("len", len);
                    }
                    ("fetching", Some(job))
                }
                Work::SetUp(job) => ("setup", Some(job)),
                Work::Making(job) => ("making", Some(job)),
                Work::Done(job, ended) => {
                    write_ended(j, ended);
                    let macro_failed =
                        matches!(ended, Ended::Failed(Trouble::Macro | Trouble::Itself, _));
                    if let Some(said) = station.said.as_ref().filter(|_| macro_failed) {
                        j.text("said", said);
                    }
                    if self.can_go_on(i) {
                        // How far it had got.
                        j.number("goes", self.got_to(i).unwrap_or(0.0));
                        if let Some(to) = self.bed_waits_at(i) {
                            j.number("keeps", to);
                        }
                        j.yes("aside", self.is_aside(i));
                    }
                    ("done", Some(job))
                }
            };
            j.text("is", is);
            if let Some(job) = job {
                self.write_job(j, &job, station.guest.as_ref());
            }
        });
        if let Some(guide) = &station.guide {
            j.object("guide", |j| {
                j.text(
                    "step",
                    match guide.step {
                        Step::HeatOld => "heat-old",
                        Step::Unload => "unload",
                        Step::TakeAway => "take-away",
                        Step::HeatNew => "heat-new",
                        Step::PushIn => "push-in",
                        Step::Load => "load",
                        Step::Look => "look",
                    },
                );
                j.number("hot", guide.hot);
                j.count("spot", guide.spot as u32);
                if let Some(to) = &guide.to {
                    j.object("to", |j| write_material(j, to));
                }
                for (name, id) in [("roll", guide.roll), ("old", guide.old)] {
                    if let Some(roll) = id.and_then(|id| self.roll(id)) {
                        j.object(name, |j| write_roll(j, roll));
                    }
                }
                j.yes("spent", guide.spent);
            });
        }
        if let Some(want) = &station.wants {
            let Want {
                job,
                spot,
                material,
            } = want;
            j.object("wants", |j| {
                j.count("spot", (*spot).into());
                self.write_job(j, job, None);
                j.object("material", |j| write_material(j, material));
                j.number("need", self.need(want));
                // What is on would do, if there were enough of it.
                j.yes("short", self.is_short(station, job));
            });
        }
        j.object("live", |j| self.write_live(j, station, drive));
    }

    fn write_live(&self, j: &mut Json, station: &Station, drive: &dyn Drive) {
        let status = drive.status();
        let left = self.left_on(station);
        write_live(j, &status, left, &station.config.boards, drive.lacks());
        if status.stuck != 0 {
            // The first two have no name.
            let things = station
                .config
                .things
                .iter()
                .map(|thing| thing.name.as_str());
            let names = ["fan", "nozzle fan"].into_iter().chain(things).enumerate();
            j.list("still", |j| {
                let still = names.filter(|(i, _)| status.stuck >> i & 1 != 0);
                still.for_each(|(_, name)| j.text("", name));
            });
        }
        if status.hot != Hot::No {
            j.count("chamberHot", status.hot as u32);
        }
        if status.can_skip {
            j.yes("canSkip", true);
        }
        if status.is_open {
            j.yes("doorOpen", true);
        }
        write_beyond(j, drive.beyond());
        if station.spots.len() > 1 && status.job && status.feed != Status::NOBODY_KNOWS {
            j.count("feeds", station.spot_at(status.feed) as u32);
        }
        if let (1.., [now, to, _]) = status.nozzle {
            // Of the print head in use, if that is not the first: what it is, and what it should be.
            j.list("nozzle", |j| {
                [now, to].into_iter().for_each(|heat| j.number("", heat))
            });
        }
        if let Some((_, material)) = self.due(station, &status) {
            // It goes on with this, once a person has put that in.
            j.object("due", |j| write_material(j, material));
        }
        if let Some(material) = self.has_in(station, &status) {
            // It goes on with this, and nobody has seen to that since the power went.
            j.object("in", |j| write_material(j, material));
        }
    }

    fn write_spot(&self, j: &mut Json, station: &Station, k: usize, spot: &Spot) {
        j.text("name", &spot.name);
        if spot.alone {
            j.yes("alone", true);
        }
        if let Some(loaded) = &spot.loaded {
            j.object("loaded", |j| write_material(j, loaded));
        } else if matches!(&spot.heard, Holds::This(_)) {
            // There is something, and nobody has said what.
            j.yes("full", true);
        }
        if let Some(roll) = spot.roll.and_then(|id| self.roll(id)) {
            j.object("roll", |j| write_roll(j, roll));
        }
        if let Some(left) = self.left_in(station, k) {
            j.number("left", left);
        }
    }

    /// `names`: what it was called, in case the group has taken it out.
    fn write_job(&self, j: &mut Json, job: &Job, names: Option<&Names>) {
        j.count("file", job.file);
        if job.home != HERE && job.home != self.group.me {
            j.text("home", &hex(&job.home));
        }
        let mut names = names.cloned();
        if let Some(package) = self.queue.package_of(job) {
            j.count("package", package.id);
            if let Some(part) = package.parts.get(job.part as usize) {
                j.count("part", part.id);
            }
            names = Some(self.names(job));
        }
        if let Some(names) = names {
            j.text("packageName", &names.package);
            j.text("name", &names.part);
            j.count("seconds", names.seconds);
            j.count("set", names.set.into());
            j.count("sets", names.sets.into());
        }
    }

    fn write_package(&self, j: &mut Json, package: &Package) {
        j.count("id", package.id);
        j.text("name", &package.name);
        j.count("copies", package.copies.into());
        j.whole("rank", package.rank);
        j.count("whole", package.whole().into());
        j.yes("made", package.is_made());
        j.yes("held", package.held);
        if let Some(book) = package.book {
            j.count("book", book);
        }
        // Some of what printers of another group have in their queue.
        if package.origin.is_some() {
            j.yes("guest", true);
        }
        if let Some(job) = package.origin.map(|origin| origin.job) {
            let home = hex(&job.home);
            j.text("job", &alloc::format!("{home}-{:010}", job.no));
        }
        // Nobody but this device has it, or nobody knows, or the group has.
        j.text("key", &self.key_of(package));
        j.text(
            "share",
            match package.share {
                Share::Own => "own",
                Share::Given(_) => "given",
                Share::Shared(_) => "group",
            },
        );
        j.list("parts", |j| {
            for (at, part) in package.parts.iter().enumerate() {
                j.object("", |j| self.write_part(j, package, at, part));
            }
        });
    }

    fn write_part(&self, j: &mut Json, package: &Package, at: usize, part: &Part) {
        j.count("id", part.id);
        j.text("name", &part.name);
        j.count("copies", part.copies.into());
        j.count("made", part.made.into());
        j.count("making", part.making.into());
        if part.away > 0 {
            // Of those, how many other groups are to make.
            j.count("away", part.away.into());
        }
        j.yes("held", part.held);
        // Which of the package's copies those are for.
        let sets = part.for_each(package.copies);
        j.list("sets", |j| {
            sets.iter().for_each(|made| j.count("", (*made).into()))
        });
        j.list("taking", |j| {
            part.taking
                .iter()
                .for_each(|set| j.count("", (*set).into()))
        });
        j.list("pieces", |j| {
            for piece in &part.pieces {
                j.object("", |j| {
                    j.text("part", &piece.part);
                    j.count("count", piece.count.into());
                });
            }
        });
        j.list("files", |j| part.files.iter().for_each(|f| j.count("", *f)));
        j.object("wish", |j| {
            j.text("kind", &part.wish.kind);
            j.text("colour", &part.wish.colour);
            if !part.wish.any.is_empty() {
                j.list("any", |j| {
                    let any = part.wish.any.iter();
                    any.for_each(|material| j.object("", |j| write_material(j, material)));
                });
            }
            if part.wish.near > 0 {
                j.count("near", part.wish.near.into());
            }
            if part.wish.as_loaded {
                j.yes("asLoaded", true);
            }
            if !part.wish.each.is_empty() {
                j.list("each", |j| {
                    let each = part.wish.each.iter();
                    each.for_each(|material| j.object("", |j| write_material(j, material)));
                });
            }
            if part.wish.by_hand {
                j.yes("byHand", true);
            }
            if let Some(which) = part.wish.station {
                j.text("device", &hex(&self.group.absolute(which.device)));
                j.count("station", which.i.into());
            }
        });
        // Machines of other devices that make it.
        j.list("lent", |j| {
            for (claim, there) in self.elsewhere(package, at) {
                j.object("", |j| {
                    j.text("name", &claim.name);
                    j.yes("up", there);
                });
            }
        });
        let fit = self.best_fit(part);
        if self.hands_help(part, &fit) {
            j.yes("hand", true);
        }
        match fit {
            Fit::Ready => j.text("fit", "ready"),
            Fit::Load(material) => {
                j.text("fit", "load");
                j.object("load", |j| write_material(j, &material));
            }
            Fit::Wait(material) => {
                j.text("fit", "wait");
                j.object("load", |j| write_material(j, &material));
            }
            Fit::Never(why) => {
                j.text("fit", "never");
                j.text(
                    "why",
                    match why {
                        Never::Kind => "kind",
                        Never::Model => "model",
                        Never::Elsewhere => "elsewhere",
                        Never::Size => "size",
                        Never::Nozzle => "nozzle",
                        Never::Layer => "layer",
                        Never::Heat => "heat",
                        Never::Spindle => "spindle",
                        Never::Sliced => "sliced",
                        Never::Version => "version",
                        Never::Filaments => "filaments",
                        Never::Eyes => "eyes",
                    },
                );
            }
        }
    }
}

/// The cameras that a machine finds its way by.
fn write_sights(j: &mut Json, station: &Station) {
    let sights = &station.sights;
    for (name, sight) in ["up", "down"].into_iter().zip(&sights.all) {
        let Some(sight) = sight else {
            continue;
        };
        j.object(name, |j| {
            match &sight.by {
                By::Usb => j.yes("usb", true),
                By::Device(camera, name) => {
                    j.text("id", &hex(camera));
                    j.text("name", name);
                }
            }
            j.text("sees", sees(sight.sees));
            if let Some(learned) = &sight.learned {
                j.object("learned", |j| {
                    j.number("off", learned.off);
                    if learned.rough {
                        j.yes("rough", true);
                    }
                    // Where in the picture the needle turns, or what lies where it goes, as a
                    // share of that.
                    j.list("dot", |j| {
                        for i in 0..2 {
                            j.number("", learned.dot[i] / f32::from(learned.size[i]));
                        }
                    });
                });
            }
        });
    }
    if sights.is_learning() {
        j.yes("learns", true);
    }
    if let Some(says) = &sights.says {
        j.text("blind", says);
    }
}

fn sees(sees: Sees) -> &'static str {
    match sees {
        Sees::Away => "away",
        Sees::Off => "off",
        Sees::Nothing => "nothing",
        Sees::Begins => "begins",
        Sees::Well(_) => "well",
    }
}

fn not_taken(why: NotTaken) -> &'static str {
    match why {
        NotTaken::OutOfOrder => "out of order",
        NotTaken::NoRoom => "no room",
        NotTaken::QueueFull => "queue full",
        NotTaken::GroupFull => "group full",
        NotTaken::CardLost => "no card",
        NotTaken::Incomplete => "incomplete",
    }
}

fn not_set_up(why: NotSetUp) -> &'static str {
    match why {
        NotSetUp::Full => "one more",
        NotSetUp::Busy => "busy",
        NotSetUp::Nothing | NotSetUp::Wrong(_) => "nothing",
        NotSetUp::NoRoom => "queue full",
    }
}

/// What is wrong with a machine's settings, for the app to put into words.
fn write_wrong(wrong: Wrong) -> Said {
    let why = match wrong.why {
        Why::Missing => "missing",
        Why::Number => "number",
        Why::Unsupported => "unsupported",
        Why::NoSwitch => "no switch",
        Why::Clash => "clash",
    };
    Said::Wrong(w::Wrong {
        section: wrong.section.into(),
        key: wrong.key.into(),
        why: why.into(),
    })
}

fn done(_: ()) -> Answer {
    Ok(DONE)
}

fn refused(refusal: Refusal) -> Answer {
    Err(match refusal {
        Refusal::Busy => "busy",
        Refusal::Nothing => "nothing",
        Refusal::NotHomed => "not homed",
        Refusal::ByHand => "by hand",
        Refusal::Cold => "cold",
        Refusal::TooHot => "too hot",
        Refusal::OutOfBounds => "out of bounds",
        Refusal::CannotDo => "cannot",
        Refusal::Unmeasured => "not measured",
        Refusal::NoBoard => "no board",
        Refusal::Open => "lid open",
        Refusal::Uncooled => "not cooled",
    })
}

fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Printer => "printer",
        Kind::Mill => "mill",
        Kind::Laser => "laser",
        Kind::Needle => "needle",
    }
}

/// What a machine has: `kind` is the one that comes first.
fn write_tools(j: &mut Json, can: &Can) {
    j.text("kind", kind(can.tools.first()));
    j.list("tools", |j| {
        can.tools.iter().for_each(|tool| j.text("", kind(tool)));
    });
}

fn write_material(j: &mut Json, material: &Material) {
    j.text("kind", &material.kind);
    j.text("colour", &material.colour);
    if !material.finish.is_empty() {
        j.text("finish", &material.finish);
    }
}

fn write_roll(j: &mut Json, roll: &Roll) {
    j.text("id", roll_name(&roll.id));
    write_material(j, &roll.material);
    j.text("name", &roll.name);
    j.number("full", roll.size.full);
    j.number("weight", roll.size.weight);
    if let Some(left) = roll.left {
        j.number("left", left);
    }
    if let Some(tag) = &roll.tag {
        j.text("tag", &hex(tag));
    }
    if roll.hot > 0.0 {
        j.number("hot", roll.hot);
    }
}

fn write_release(j: &mut Json, release: &Release) {
    j.text("name", &release.name);
    j.text("version", &release.version);
    j.count("serial", release.serial);
    j.text("interface", &release.needs());
    j.text("sha", &hex(&release.sha));
    j.count("len", crate::share::length(&release.pack));
}

fn write_needs(j: &mut Json, needs: &Needs) {
    j.text("kind", kind(needs.kind));
    j.text("model", &needs.model);
    j.list("size", |j| {
        (0..3).for_each(|i| j.number("", needs.max[i] - needs.min[i]));
    });
    j.number("reach", needs.reach);
    j.count("layer", needs.layer.into());
    j.count("nozzle", needs.nozzle.into());
    j.object("material", |j| write_material(j, &needs.material));
    j.number("filament", needs.filament);
    if needs.has_several() {
        j.list("filaments", |j| {
            for (_, material, length) in needs.strands() {
                j.object("", |j| {
                    write_material(j, material);
                    j.number("length", length);
                });
            }
        });
        j.count("changes", needs.changes);
    }
    j.count("seconds", needs.seconds);
    j.number("spindle", needs.spindle);
    j.count("tools", needs.tools.into());
    if !needs.sheet.is_empty() {
        j.text("sheet", &needs.sheet);
    }
    if !needs.bits.is_empty() {
        j.text("bits", &needs.bits);
    }
    if let Some(lit) = needs.lit {
        j.list("lit", |j| {
            lit.as_flattened().iter().for_each(|v| j.number("", *v));
        });
    }
}

/// What came of the last command that asks something. Heights are in micrometres.
fn told(j: &mut Json, status: &Status) {
    let fine = |v: f32| (v * 1000.0).clamp(-1e9, 1e9) as i32;
    let all = |j: &mut Json, name: &str, of: &[f32]| {
        j.list(name, |j| of.iter().for_each(|v| j.whole("", fine(*v))));
    };
    if status.told == Told::Nothing {
        return;
    }
    j.object("told", |j| {
        j.count("count", status.tells);
        match status.told {
            Told::Nothing => {}
            Told::Failed(why) => j.text("failed", trouble_name(why)),
            Told::Probe(at) => all(j, "probe", &at),
            Told::Accuracy(of) => all(j, "accuracy", &of),
            Told::Screws(heights, base) => {
                j.whole("base", fine(base));
                let known = heights.iter().map_while(|height| *height);
                j.list("screws", |j| known.for_each(|h| j.whole("", fine(h))));
            }
            // Much less than a micrometre for each millimetre counts.
            Told::Tilt([x, y, z]) => all(j, "tilt", &[1000.0 * x, 1000.0 * y, z]),
            Told::Offset(off) => j.number("offset", 1000.0 * off),
            Told::Shaped(axis, of) => {
                j.count("axis", axis.into());
                j.text("shaper", of.name);
                j.number("hertz", of.hertz);
                j.number("left", 100.0 * of.left);
                j.number("accel", of.accel);
            }
            Told::Evens(motor, _, left) => {
                j.count("axis", motor.into());
                j.list("evened", |j| {
                    left.iter().for_each(|v| j.number("", 100.0 * v))
                });
            }
            Told::Skew(skew) => all(j, "skew", &skew.map(|v| 1000.0 * v)),
            // Those are only for macros, which say it themselves.
            Told::Heard(_) | Told::Tapped(_) | Told::Got(_) | Told::Rings(..) => {}
        }
    });
}

fn write_ended(j: &mut Json, ended: Ended) {
    match ended {
        Ended::Done => j.text("ended", "done"),
        Ended::Cancelled => j.text("ended", "cancelled"),
        Ended::Failed(trouble, line) => {
            j.text("ended", "failed");
            j.count("line", line);
            j.text("trouble", trouble_name(trouble));
        }
    }
}

fn trouble_name(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Unreadable => "unreadable",
        Trouble::OutOfBounds => "out of bounds",
        Trouble::NotHomed => "not homed",
        Trouble::Cold => "cold",
        Trouble::TooMuch => "too much",
        Trouble::TooFast => "too fast",
        Trouble::Fades => "fades",
        Trouble::TooHot => "too hot",
        Trouble::CannotDo => "cannot",
        Trouble::NoTouch => "no touch",
        Trouble::Pin => "pin",
        Trouble::Pressed => "pressed",
        Trouble::Unsteady => "unsteady",
        Trouble::Uneven => "uneven",
        Trouble::Askew => "askew",
        Trouble::Macro => "macro",
        Trouble::NoShake => "no shake",
        Trouble::Useless => "useless",
        Trouble::Itself => "itself",
        Trouble::Nozzle => "nozzle",
    }
}

fn write_live(
    j: &mut Json,
    status: &Status,
    left: Option<f32>,
    // What its own boards are called, and what one of them has not got.
    boards: &[String],
    lacks: Option<&str>,
) {
    let state = match status.state {
        State::Idle => "idle",
        State::Homing => "homing",
        State::Running => "running",
        State::Errand => "errand",
        State::Pausing => "pausing",
        State::Waiting(_) => "waiting",
        State::Resuming => "resuming",
        State::Returning => "returning",
        State::Cancelling => "cancelling",
        State::Stopped(_) => "stopped",
    };
    j.text("state", state);
    match status.state {
        State::Waiting(reason) => {
            if let Reason::Tool(tool) = reason {
                j.count("tool", tool.into());
            }
            j.text(
                "why",
                match reason {
                    Reason::Asked => "asked",
                    Reason::Program => "program",
                    Reason::Filament | Reason::Feed(_) => "filament",
                    Reason::RanOut => "ran out",
                    Reason::Stuck => "stuck",
                    Reason::Low => "low",
                    Reason::Lid => "lid",
                    Reason::Cooling => "cooling",
                    Reason::Tool(_) => "tool",
                    Reason::Height => "height",
                    Reason::Returned => "returned",
                    Reason::Crashed => "crashed",
                    Reason::Door => "door",
                    Reason::Dirty => "dirty",
                    Reason::Sheet => "sheet",
                    Reason::Uneven => "uneven",
                    Reason::Ceiling => "ceiling",
                    Reason::Power => "power",
                    Reason::Nozzle => "nozzle",
                    Reason::Still(0) => "part fan",
                    Reason::Still(_) => "nozzle fan",
                },
            );
        }
        State::Stopped(fault) => {
            if let Fault::Heat(which, _) | Fault::Switch(which) | Fault::Phase(which) = fault {
                j.count("which", which as u32);
            }
            j.text(
                "why",
                match fault {
                    Fault::Pressed => "pressed",
                    Fault::Heat(_, HeatFault::Sensor) => "sensor",
                    Fault::Heat(_, HeatFault::TooHot) => "too hot",
                    Fault::Heat(_, HeatFault::NotHeating) => "not heating",
                    Fault::Heat(_, HeatFault::LosingHeat) => "losing heat",
                    Fault::Switch(_) => "switch",
                    Fault::Motion => "motion",
                    Fault::Crashed => "crashed",
                    Fault::Door => "door",
                    Fault::Pin => "pin",
                    Fault::Phase(_) => "phase",
                    Fault::Board(_, BoardFault::Lost) => "board lost",
                    Fault::Board(_, BoardFault::Sensor) => "board sensor",
                    Fault::Board(_, BoardFault::Late) => "board late",
                    Fault::Board(_, BoardFault::Stopped) => "board stopped",
                    Fault::Board(_, BoardFault::Program) => "board program",
                    Fault::Board(_, BoardFault::Driver) => "board driver",
                    Fault::Board(_, BoardFault::Cell) => "board cell",
                    Fault::Board(_, BoardFault::Behind(_)) => "behind",
                },
            );
        }
        _ => {}
    }
    let board = |board: u8| boards.get(usize::from(board)).map_or("", String::as_str);
    if let State::Stopped(Fault::Board(which, fault)) = status.state {
        j.text("board", board(which));
        if let BoardFault::Behind(what) = fault {
            j.count("behind", u32::from(what));
        }
        if fault == BoardFault::Program
            && let Some(what) = lacks
        {
            j.text("lacks", what);
        }
    }
    if let Boards::Missing(which, other) = status.boards {
        j.text("looksFor", board(which));
        if let Some(uuid) = other {
            let digit = |half: u8| char::from(b"0123456789abcdef"[usize::from(half)]);
            let digits = uuid.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]);
            let digits: String = digits.collect();
            j.text("heard", &digits);
        }
    }
    j.text("uses", kind(status.tool));
    if status.cools {
        j.yes("cools", true);
    }
    j.yes("job", status.job);
    if status.job {
        j.count("at", status.at);
        j.count("len", status.len);
        j.count("layer", status.layer);
        if let Some(minutes) = status.minutes_left {
            j.count("left", minutes.into());
        }
        j.number("used", status.used);
        if status.waits > 0 {
            j.count("waits", status.waits);
        }
        if let Some(least) = status.least {
            j.count("least", least.into());
        }
    }
    if let Some(there) = status.filament {
        j.yes("filament", there);
    }
    if let Some(turns) = status.wheel {
        j.count("wheel", turns);
    }
    if let Some(left) = left {
        j.number("roll", left);
    }
    j.list("heat", |j| {
        status.heat.iter().for_each(|h| j.number("", *h))
    });
    j.list("want", |j| {
        status.heat_target.iter().for_each(|h| j.number("", *h));
    });
    j.yes("heating", status.heating);
    j.yes("cooled", status.bed_is_off());
    let has = |all: &[f32; 3]| *all != [0.0; 3];
    if let Some(last) = status.extras.iter().rposition(has) {
        j.list("things", |j| {
            for all in &status.extras[..=last] {
                j.list("", |j| all.iter().for_each(|v| j.number("", *v)));
            }
        });
    }
    if let Some(object) = status.object {
        j.count("object", object);
    }
    if status.left_out.iter().any(Option::is_some) {
        j.list("leftOut", |j| {
            let all = status.left_out.iter().flatten();
            all.for_each(|object| j.count("", *object));
        });
    }
    told(j, status);
    if status.glitches.iter().any(|count| *count > 0) {
        j.list("glitches", |j| {
            status
                .glitches
                .iter()
                .for_each(|c| j.count("", (*c).into()));
        });
    }
    j.number("fan", status.fan);
    j.number("spin", status.spindle);
    j.number("speed", status.speed);
    j.number("power", status.power);
    for (name, is) in [("open", status.open), ("uncooled", status.uncooled)] {
        if is {
            j.yes(name, true);
        }
    }
    j.yes("homed", status.homed == [true; 3]);
    if status.crashes > 0 {
        j.count("crashes", status.crashes.into());
    }
    if status.lost {
        j.yes("lost", true);
    }
    j.yes("moving", status.moving);
    j.list("pressed", |j| {
        status
            .pressed
            .iter()
            .for_each(|on| j.count("", u32::from(*on)));
    });
    if status.felt {
        j.yes("felt", true);
    }
    j.list("pos", |j| {
        status.position.iter().for_each(|p| j.number("", *p))
    });
    j.list("zero", |j| {
        status.zero.iter().for_each(|p| j.number("", *p))
    });
    if let Some(bed) = status.bed {
        j.list("bed", |j| bed.iter().for_each(|h| j.number("", *h)));
    }
    if status.turned != 0.0 {
        // In thousandths of a turn.
        j.whole("turned", (status.turned * 1000.0) as i32);
    }
    if let Some(axis) = status.found {
        j.count("found", axis as u32);
    }
    if let Some((axis, hertz)) = status.shakes {
        j.list("shakes", |j| {
            j.count("", axis.into());
            j.number("", hertz);
        });
    }
    if let Some(which) = status.tuning.iter().position(|tuning| *tuning) {
        j.count("tuning", which as u32);
    }
    if status.tuned.iter().any(Option::is_some) {
        j.list("tuned", |j| {
            for tuned in status.tuned {
                let words = tuned.map(|[p, i, d]| alloc::format!("{p:.3} {i:.3} {d:.3}"));
                j.text("", words.as_deref().unwrap_or(""));
            }
        });
    }
}

/// How it stands with a printer that keeps its own firmware.
fn write_beyond(j: &mut Json, beyond: Option<&Beyond>) {
    let Some(beyond) = beyond else {
        return;
    };
    j.object("beyond", |j| {
        j.yes("there", beyond.there);
        j.yes("never", beyond.never);
        if let Some(sent) = beyond.sent {
            j.count("sent", sent);
        }
        j.yes("busy", beyond.busy);
        if !beyond.says.is_empty() {
            j.text("says", &beyond.says);
        }
        if !beyond.here.is_empty() {
            j.text("here", &beyond.here);
        }
    });
}

fn axes(bits: u32) -> [bool; 3] {
    [0, 1, 2].map(|i| bits & (1 << i) != 0)
}

/// What is for a machine itself.
fn read_command(what: w::CommandWhat) -> Option<Command> {
    use w::CommandWhat as What;
    let of = |heat: &w::Heat| (heat.which as usize, heat.to);
    Some(match what {
        What::Pause => Command::Pause,
        What::Resume => Command::Resume,
        What::Cancel => Command::Cancel,
        What::Stop => Command::Stop,
        What::Clear => Command::Clear,
        What::Home(which) => Command::Home(axes(which)),
        What::Here => Command::Here,
        What::LetGo => Command::LetGo,
        What::Skip => Command::Skip,
        What::Align => Command::Align,
        What::Jog(jog) => Command::Jog([jog.x, jog.y, jog.z], jog.speed),
        What::Extrude(by) => Command::Extrude(by.by, by.speed),
        What::Heat(heat) => {
            let (which, to) = of(&heat);
            Command::Heat(which, to)
        }
        What::Fan(speed) => Command::Fan(speed),
        What::Speed(speed) => Command::Speed(speed),
        What::Zero(which) => Command::Zero(axes(which)),
        What::TouchOff(plate) => Command::TouchOff(plate),
        What::Power(share) => Command::Power(share),
        What::IsSetUp | What::Frame | What::Say(_) => return None,
        What::Nudge(by) => Command::Nudge(by.motor as usize, by.by),
        What::Trim(by) => Command::Trim(by),
        What::Level => Command::Level,
        What::Advance(by) => Command::Advance(by),
        What::Turn(by) => Command::Turn(by.motor as usize, by.by, by.speed),
        What::Tune(heat) => {
            let (which, to) = of(&heat);
            Command::Tune(which, to)
        }
        What::Touches(sheet) => Command::Touches(sheet),
        // It takes the shop to know where.
        What::GoOn => return None,
        What::Find(by) => Command::Find(by.motor as usize, by.by, by.speed),
        What::LeaveOut(it) => Command::LeaveOut(hs_cnc::object(it.name.as_bytes()), it.out),
        What::Set(set) => {
            let to = |i: usize| set.to.get(i).copied().unwrap_or(0.0);
            let to = [to(0), to(1), to(2), to(3)];
            Command::Set(u8::try_from(set.which).ok()?, to)
        }
    })
}
