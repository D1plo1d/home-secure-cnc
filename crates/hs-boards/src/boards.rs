// SPDX-License-Identifier: AGPL-3.0-or-later

//! All boards that a printer has of its own, and the ways to them.

use crate::behind::{Print, Salt};
use crate::board::{Board, Felt, Moves, Pulled, Step, Way};
use crate::front::{Front, Stroke};
use crate::program::Program;
use crate::tag::Tag;
use crate::wiring::{At, BOARDS, LINES, Takes, Wiring};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use hs_cnc::{
    BUTTONS, BoardFault, Colour, Drive, FIRST_SWITCHES, Got, HEATERS, Heeds, Inputs, MORE_MOTORS,
    MORE_SWITCHES, Outputs, Pass, Phased, SWITCHES, Shaken, Shaking, Taped, Want, Weather, Weighed,
    Weight,
};
use hs_motion::Made;

/// How fast a bus may be, in bits a second, the usual first. Klipper's settings do not say.
pub const RATES: [u32; 3] = [1_000_000, 500_000, 250_000];

/// A frame of a CAN bus: whose it is, and up to eight bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Its identifier, of 11 bits.
    pub id: u16,
    /// What it says.
    pub data: [u8; 8],
    /// How many of those bytes count.
    pub len: u8,
}

/// The identifiers of what is said to all boards, and what they say to that.
const ALL: u16 = 0x3f0;
const FROM_ANY: u16 = 0x3f1;
/// The number that the first board gets, and the identifier of what is said to it. What it says
/// has the next, and then comes the next board.
const NODE: u8 = 64;
pub(crate) const TO: u16 = 0x100 + 2 * NODE as u16;
/// How often boards are called before the bus may go another way.
const CALLS: u32 = 5;

/// All boards of a printer's own, for the core with the motors. It neither asks for memory nor
/// gives any back: whoever made this has it.
pub struct Boards {
    wiring: Arc<Wiring>,
    takes: Takes,
    boards: Vec<Board>,
    /// What is said to all: once in a while what has no number is asked who it is.
    rate: usize,
    asks_all: bool,
    /// Which boards are still to be told their number.
    numbers: [bool; BOARDS],
    /// Some board that is not wanted has answered.
    other: Option<[u8; 6]>,
    /// Whose turn it is to say something on the bus.
    turn: usize,
    /// What [`Self::tend`] was told last.
    arms: Option<u8>,
    /// What is measured by one of their accelerometers, and whether that has said anything yet.
    shaking: Option<Shaking>,
    /// What is being found out.
    wanted: Option<Want>,
    shakes: bool,
    /// The pass that is being measured has been listened to.
    heard: bool,
    /// What is to be recorded that no board can.
    lacks: u16,
    /// See [`Self::rounds`].
    rounds: u32,
}

impl Boards {
    /// The boards that are wired like this.
    pub fn new(wiring: &Arc<Wiring>, now: u64) -> Self {
        let boards = wiring.boards.iter().enumerate().map(|(i, board)| {
            let way = match board.at {
                At::Can(_) => Way::Can(0),
                At::Serial(..) => Way::Serial,
                At::Usb(_) => Way::Usb,
            };
            let mut motors = [false; LINES];
            for motor in &board.motors {
                motors[usize::from(motor.axis)] = true;
            }
            Board::new(i as u8, way, motors, wiring.pulls, now)
        });
        let mut out = Self {
            rounds: 0,
            lacks: 0,
            boards: boards.collect(),
            takes: wiring.takes(),
            wiring: wiring.clone(),
            rate: 0,
            asks_all: true,
            numbers: [false; BOARDS],
            other: None,
            turn: 0,
            arms: None,
            shaking: None,
            wanted: None,
            shakes: false,
            heard: false,
        };
        for (i, board) in wiring.boards.iter().enumerate() {
            out.numbers[i] = matches!(board.at, At::Can(_));
        }
        out
    }

    /// What is wired to them.
    pub fn wiring(&self) -> &Arc<Wiring> {
        &self.wiring
    }

    /// How many milliseconds further ahead than the pins of this chip they would like to be told
    /// what to do: [`Controller::set_far`](hs_cnc::Controller::set_far).
    pub fn far(&self) -> u8 {
        let all = self.boards.iter().map(|board| board.way.far()).max();
        all.filter(|_| self.wiring.goes_far).unwrap_or(0)
    }

    /// What is on them, and so nothing for this chip.
    pub fn takes(&self) -> &Takes {
        &self.takes
    }

    /// Whether any of them is on a CAN bus, and how fast that is to be, in bits a second.
    pub fn rate(&self) -> Option<u32> {
        let mut ways = self.wiring.boards.iter().map(|board| &board.at);
        ways.any(|at| matches!(at, At::Can(_)))
            .then(|| RATES[self.rate])
    }

    /// The same if that bus is on the pins of the extruder's motor.
    pub fn rate_of_pins(&self) -> Option<u32> {
        self.rate().filter(|_| !self.wiring.is_bus_on_usb)
    }

    /// The one that is on this serial wire, 0 or 1, and its bits a second.
    pub fn serial(&self, wire: u8) -> Option<(usize, u32)> {
        let mut boards = self.wiring.boards.iter().enumerate();
        boards.find_map(|(i, board)| match board.at {
            At::Serial(at, baud) if at == wire => Some((i, baud)),
            _ => None,
        })
    }

    /// One of them.
    pub fn board(&mut self, i: usize) -> Option<&mut Board> {
        self.boards.get_mut(i)
    }

    /// How they are.
    pub fn stands(&self) -> hs_cnc::Boards {
        match self
            .boards
            .iter()
            .position(|board| board.step != Step::Ready)
        {
            Some(i) => {
                let is_can = matches!(self.boards[i].way, Way::Can(_));
                hs_cnc::Boards::Missing(i as u8, self.other.filter(|_| is_can))
            }
            None => hs_cnc::Boards::Ready,
        }
    }

    /// What has gone wrong with one of them since this was last asked.
    pub fn fault(&mut self) -> Option<(u8, BoardFault)> {
        let mut boards = self.boards.iter_mut();
        boards.find_map(|board| Some((board.number(), board.fault()?)))
    }

    /// Whether what a board is told may be put in, for this one: [`Board::set_program`].
    pub fn set_program(
        &mut self,
        now: u64,
        i: usize,
        program: Option<Box<Program>>,
    ) -> Option<Box<Program>> {
        match self.boards.get_mut(i) {
            Some(board) => board.set_program(now, program),
            None => program,
        }
    }

    /// To be called every millisecond or so. `near` if the machine is looking for a switch, and
    /// `arms` which of X, Y and Z it looks for by what its motor feels.
    /// `heeds` is `Controller::coil`.
    pub fn tend(&mut self, now: u64, near: bool, arms: Option<u8>, heeds: Heeds) {
        self.arms = arms;
        let warms = self.boards.iter().find_map(Board::warms);
        let warms = warms.filter(|_| !heeds.is_bare);
        let warm = warms.and_then(|sensor| self.reading(now, sensor));
        for board in &mut self.boards {
            board.set_near(now, near);
            board.set_coil(warm, heeds);
            board.set_arms(arms);
            let calls = matches!(board.step, Step::Call(_));
            board.tend(now);
            if matches!(board.way, Way::Can(_)) && matches!(board.step, Step::Call(_)) {
                // It answers to that, and whoever has no number yet says who it is.
                let again = board.called(now);
                if !calls || again {
                    self.asks_all = true;
                    self.numbers[usize::from(board.number())] = true;
                }
            }
        }
        self.change_rate(now);
    }

    /// Goes another way at another speed if nobody answers at this one.
    fn change_rate(&mut self, now: u64) {
        let on_bus = |board: &&mut Board| matches!(board.way, Way::Can(_));
        let silent = |board: &mut Board| {
            matches!(board.step, Step::Call(times) if times >= CALLS) && !board.answered
        };
        let mut any = false;
        for board in self.boards.iter_mut().filter(on_bus) {
            any = true;
            if !silent(board) {
                return;
            }
        }
        if !any {
            return;
        }
        self.rate = (self.rate + 1) % RATES.len();
        for board in self.boards.iter_mut().filter(on_bus) {
            board.way = Way::Can(self.rate);
            board.call(now, 0);
        }
    }

    /// Says what is to be switched on, and whether the motors hold.
    pub fn set(&mut self, now: u64, outputs: &Outputs, holds: bool) {
        for board in &mut self.boards {
            board.set(now, outputs, holds);
        }
    }

    /// Tells what drives a motor what a job says, if that is on one of them.
    pub fn set_drive(&mut self, drive: &Drive) {
        for board in &mut self.boards {
            board.set_drive(drive);
        }
    }

    /// Tells the lights in a chain a colour, if there are any.
    pub fn set_light(&mut self, colour: &Colour) {
        for board in &mut self.boards {
            board.set_light(colour);
        }
    }

    /// Pulses, a word a microsecond, whose first leaves this chip `at`. The bits of each are its
    /// step and its direction, those of X lowest.
    pub fn play(&mut self, now: u64, at: u64, words: &[u16], moves: Moves) {
        for board in &mut self.boards {
            board.play(now, at, Pulled::Words(words), moves);
        }
    }

    /// The same with only the steps, for a machine that has no pulses of its own.
    pub fn play_made(&mut self, now: u64, at: u64, made: Made<'_>, moves: Moves) {
        for board in &mut self.boards {
            board.play(now, at, Pulled::Made(made), moves);
        }
    }

    /// Puts what their sensors read in place of what this chip's own do, °C.
    pub fn read(&self, now: u64, readings: &mut [Option<f32>]) {
        for board in &self.boards {
            for (at, reading) in board.readings(now) {
                if let Some(to) = readings.get_mut(at).filter(|_| at < HEATERS) {
                    *to = reading;
                }
            }
        }
    }

    /// What some of them know of the air besides, by which of the machine's sensors they are.
    pub fn airs(&self) -> impl Iterator<Item = (usize, Weather)> {
        let all = self.boards.iter().flat_map(Board::airs);
        all.filter(|(_, air)| air.is_known())
    }

    /// Has one of their accelerometers measure what `Controller::shakes` wants to know, and hands
    /// on what it says. Whether it does, for `Inputs::shakes`. To be called every millisecond or
    /// so, a little after what they have said was heard.
    pub fn shake(
        &mut self,
        now: u64,
        wanted: Option<Shaking>,
        mut tell: impl FnMut(Shaken),
    ) -> bool {
        if let Some((pass, _)) = wanted.and_then(|wanted| wanted.pass)
            && let Some(shaking) = wanted
        {
            return self.listen(now, shaking, &pass, &mut tell);
        }
        let mut says = false;
        for board in &mut self.boards {
            let Some(shakes) = board.shakes() else {
                continue;
            };
            for sample in shakes.samples.drain(..) {
                if let (false, Some(shaking)) = (self.shakes, self.shaking) {
                    tell(Shaken::Begins(shaking));
                    self.shakes = true;
                }
                match sample {
                    Some(sample) => tell(Shaken::Sample(sample)),
                    None => tell(Shaken::Skips),
                }
            }
            says = shakes.says(now);
            if wanted != self.shaking && core::mem::take(&mut self.shakes) {
                tell(Shaken::Ends(shakes.hertz()));
            }
        }
        if wanted != self.shaking {
            (self.shaking, self.shakes, says) = (wanted, false, false);
            let chip = wanted.map(|shaking| shaking.chip);
            let mut any = false;
            for board in &mut self.boards {
                any |= board.set_shakes(chip.filter(|_| !any));
            }
        }
        says && self.shakes
    }

    /// Records what `Controller::tapes` says, and hands on what has come of that. To be called as often as
    /// [`Self::shake`]. Of a sensor that no board can ask nothing is there in the end.
    pub fn record(&mut self, tapes: u16, mut tell: impl FnMut(Shaken)) {
        let has = self.boards.iter().fold(0, |has, board| has | board.tapes());
        let lacks = tapes & !has;
        for which in 0..u16::BITS as u8 {
            match [self.lacks, lacks].map(|bits| bits >> which & 1 != 0) {
                [false, true] => tell(Shaken::Tape(which, Taped::Begins)),
                [true, false] => tell(Shaken::Tape(which, Taped::Ends(1.0, 0))),
                _ => {}
            }
        }
        self.lacks = lacks;
        for board in &mut self.boards {
            board.record(tapes, &mut |which, taped| tell(Shaken::Tape(which, taped)));
        }
    }

    /// How fast their fans turn, for `hs_cnc::Controller::set_turns`.
    pub fn turns(&self, now: u64) -> [u16; hs_cnc::FANS] {
        let mut out = [hs_cnc::UNKNOWN; hs_cnc::FANS];
        for board in &self.boards {
            board.turns(now, &mut out);
        }
        out
    }

    /// Which firmware of what hangs behind a board is to be made out, if that waits for it: the SHA-256 of the salt
    /// and all of the firmware.
    pub fn wants(&self) -> Option<Salt> {
        let mut all = self.boards.iter().filter_map(Board::behind);
        all.find_map(|behind| behind.wants())
    }

    /// What has come of that, or that nobody has that firmware.
    pub fn made_out(&mut self, salt: Salt, print: Option<Print>) {
        for behind in self.boards.iter_mut().filter_map(Board::behind_mut) {
            if behind.wants() == Some(salt) {
                behind.answer(salt, print);
            }
        }
    }

    /// What the tag of the spool says that is in front of its reader, if there is one.
    pub fn tag(&self) -> Option<&Tag> {
        let mut all = self.boards.iter().filter_map(Board::behind);
        all.find_map(|behind| behind.tags.as_ref()?.is.as_ref())
    }

    /// So many grams of the one with that number are gone, all in all: that is written on its tag.
    pub fn is_used(&mut self, uid: [u8; 8], grams: f32) {
        for behind in self.boards.iter_mut().filter_map(Board::behind_mut) {
            if let Some(tags) = &mut behind.tags {
                tags.is_used(uid, grams);
            }
        }
    }

    /// What there is at the front of the printer, if there is anything.
    pub fn front(&self) -> Option<Front> {
        self.boards
            .iter()
            .find_map(Board::front)
            .map(|front| front.is)
    }

    /// Draws this there, if it has begun as often as that, and has light behind it or not.
    /// Gives back what it does not need any more, for whoever may take its time to forget it.
    pub fn draw(
        &mut self,
        strokes: alloc::vec::Vec<Stroke>,
        begun: u32,
        light: bool,
    ) -> alloc::vec::Vec<Stroke> {
        match self.boards.iter_mut().find_map(Board::front_mut) {
            Some(front) => {
                front.light(light);
                front.draw(strokes, begun)
            }
            None => strokes,
        }
    }

    /// What the coil has said that finds out where a nozzle is, once that is wanted ([`Want::Nozzle`]).
    pub fn coil(&mut self) -> Option<alloc::vec::Vec<i32>> {
        self.boards.iter_mut().find_map(|board| board.coil.take())
    }

    /// What `Controller::phased` says is to be done about phase stepping. To be called before [`Self::play`].
    pub fn set_phase(&mut self, want: Option<Phased>) {
        for board in &mut self.boards {
            board.set_phase(want);
        }
    }

    /// Whether X and Y go by currents, for `Inputs::phased`. Nothing if no board can do that.
    pub fn is_phased(&self) -> Option<bool> {
        self.boards.iter().find_map(Board::is_phased)
    }

    /// Hands on what an accelerometer says while a pass is listened to. Whether it says anything.
    fn listen(
        &mut self,
        now: u64,
        shaking: Shaking,
        pass: &Pass,
        tell: &mut impl FnMut(Shaken),
    ) -> bool {
        if self
            .shaking
            .is_none_or(|before| before.chip != shaking.chip)
        {
            let mut any = false;
            for board in &mut self.boards {
                any |= board.set_shakes((!any).then_some(shaking.chip));
            }
        }
        let is_new = self.shaking != Some(shaking);
        if is_new {
            (self.shaking, self.shakes, self.heard) = (Some(shaking), false, false);
        }
        let times = self.boards.iter().find_map(|board| board.listens(pass));
        let Some(shakes) = self.boards.iter_mut().find_map(Board::shakes) else {
            return false;
        };
        let every = 1e6 / shakes.hertz().max(1.0);
        let (last, mut left) = (shakes.last(), shakes.samples.len());
        let hertz = shakes.hertz();
        for sample in shakes.samples.drain(..) {
            left -= 1;
            let Some([from, to]) = times.filter(|_| !self.heard) else {
                continue;
            };
            // The last came just now, and the others at even times before that.
            let at = last.saturating_sub((left as f32 * every) as u64);
            if at < from {
                continue;
            }
            if !core::mem::replace(&mut self.shakes, true) {
                tell(Shaken::Begins(shaking));
            }
            if at >= to {
                (self.shakes, self.heard) = (false, true);
                tell(Shaken::Ends(hertz));
                continue;
            }
            tell(sample.map_or(Shaken::Skips, Shaken::Sample));
        }
        shakes.says(now)
    }

    /// For how long the head has been held up in a print, for `Inputs::crash`.
    pub fn crash(&self, now: u64) -> Option<f32> {
        self.boards.iter().find_map(|board| board.crash(now))
    }

    /// What load cells have said of late, for `Controller::hear_scale`.
    pub fn weights(&self) -> impl Iterator<Item = (u8, Weight)> {
        self.boards.iter().flat_map(Board::weights)
    }

    /// What the pins that measure how thick filament is have of their supply, for
    /// `Controller::hear_thickness`.
    pub fn gauges(&self, now: u64) -> [Option<f32>; 2] {
        let mut out = [None; 2];
        for (which, share) in self.boards.iter().flat_map(|board| board.gauges(now)) {
            out[which] = Some(share);
        }
        out
    }

    /// Finds out what `Controller::question`, for `Controller::gets`. To be called every millisecond
    /// or so.
    pub fn want(&mut self, wanted: Option<Want>) -> Option<Got> {
        if wanted != self.wanted {
            self.wanted = wanted;
            self.boards.iter_mut().for_each(Board::rests);
            let want = wanted?;
            let mut any = false;
            for board in &mut self.boards {
                any |= board.wants(want);
            }
            return (!any).then_some(Got::Nothing);
        }
        let want = wanted?;
        let got = self.boards.iter_mut().find_map(|board| board.got(want));
        if got.is_some() {
            // The same once more is something else.
            self.wanted = None;
        }
        got
    }

    /// For `Inputs::rounds`: where in a round of their magnets the motors of X, Y and Z stand, from the time on that
    /// `Controller::rounds` is another number.
    pub fn rounds(&mut self, wanted: u32) -> Option<hs_cnc::Rounds> {
        if core::mem::replace(&mut self.rounds, wanted) != wanted {
            self.boards.iter_mut().for_each(Board::measure);
            return None;
        }
        let mut out = [None; 3];
        let known = |board: &Board| board.rounds(&mut out);
        (self.boards.iter().all(known) && wanted > 0).then_some(out)
    }

    /// For `Inputs::jumped`: how many seconds ago the filament has shown that it is stuck.
    pub fn jumped(&mut self, now: u64) -> Option<f32> {
        self.boards.iter_mut().find_map(|board| board.jumped(now))
    }

    /// The next that what feels the bed has said, if one of them has that, for `Inputs::weighs`.
    pub fn weighs(&mut self, now: u64) -> Option<Weighed> {
        self.boards.iter_mut().find_map(|board| board.weighs(now))
    }

    /// What one of the machine's sensors reads, °C, if it is on one of them.
    fn reading(&self, now: u64, sensor: u8) -> Option<f32> {
        let mut all = self.boards.iter().flat_map(|board| board.readings(now));
        all.find_map(|(at, reading)| reading.filter(|_| at == usize::from(sensor)))
    }

    /// Takes away what is not for this chip, as they have it.
    pub fn leave(&self, wanted: &mut Outputs) {
        for (i, heat) in wanted.heat.iter_mut().enumerate() {
            if self.takes.heats >> i & 1 != 0 {
                *heat = 0.0;
            }
        }
        if self.takes.fan {
            wanted.fan = 0.0;
        }
        if self.takes.nozzle_fan {
            wanted.nozzle_fan = 0.0;
        }
        if self.takes.probe_pin {
            wanted.pin_says = None;
        }
    }

    /// The switches of X, Y and Z, the probe and the filament's, if they are on one of them and
    /// known.
    pub fn switches(&self, now: u64) -> [Option<Felt>; SWITCHES] {
        let mut out = [None; SWITCHES];
        for board in &self.boards {
            for (to, felt) in out.iter_mut().zip(board.switches(now)) {
                *to = to.or(felt);
            }
        }
        out
    }

    /// Puts what the switches on them say in place of what this chip's own pins do.
    /// `closes` is `Settings::closes`, then come those of `Profile::motors`, and `probe_is_z` whether the probe is Z's switch.
    pub fn look(
        &self,
        now: u64,
        (closes, closes_more): ([bool; FIRST_SWITCHES], &[bool; MORE_SWITCHES]),
        probe_is_z: bool,
        inputs: &mut Inputs,
    ) {
        let all = self.switches(now);
        let [x, y, z, probe, filament, presses, ..] = all;
        // A press from before anybody looked for it is not late.
        let late = |felt: Felt| {
            if felt.for_long < 0.1 {
                felt.for_long
            } else {
                0.0
            }
        };
        let ends = [x, y, if probe_is_z { probe } else { z }];
        for (i, felt) in ends.iter().enumerate() {
            if let Some(felt) = felt {
                inputs.home[i] = felt.low == closes[i];
                inputs.late[i] = late(*felt);
            }
        }
        if let Some(probe) = probe {
            inputs.probe = probe.low == closes[3];
            inputs.late[3] = late(probe);
        }
        if let Some(filament) = filament {
            inputs.no_filament = filament.low != closes[4];
            inputs.wheel = filament.low;
        }
        for (i, felt) in all[FIRST_SWITCHES..].iter().enumerate() {
            if let Some(felt) = felt {
                let pressed = felt.low == closes_more[i];
                match i.checked_sub(MORE_MOTORS) {
                    Some(button) if button < BUTTONS => inputs.buttons[button] = pressed,
                    Some(feeler) => inputs.feels[feeler - BUTTONS] = pressed,
                    None => {
                        inputs.more[i] = pressed;
                        inputs.more_late[i] = late(*felt);
                    }
                }
            }
        }
        // This chip's own pins have nothing to say of those, whether they are known or not.
        for i in 0..3 {
            let there = if i == 2 && probe_is_z { 3 } else { i };
            if ends[i].is_none() && self.takes.feels >> there & 1 != 0 {
                inputs.home[i] = false;
            }
        }
        inputs.presses = presses.map_or((false, 0.0), |felt| (felt.low == closes[5], late(felt)));
        if filament.is_none() && self.takes.feels >> 4 & 1 != 0 {
            inputs.no_filament = false;
        }
        let mut cells = self
            .wiring
            .boards
            .iter()
            .filter_map(|board| board.cell.as_ref());
        if cells.any(|cell| cell.second().is_some()) {
            // As well as a switch beside the spool, or in its place.
            let hall = self.boards.iter().find_map(Board::hall);
            inputs.hall = hall.map(|(says, _)| says);
            let is_gone = hall.is_some_and(|(_, is_there)| is_there == Some(false));
            inputs.no_filament = inputs.no_filament && filament.is_some() || is_gone;
        }
        inputs.armed = self.boards.iter().all(Board::is_armed).then_some(self.arms);
    }

    // ---- The bus ----

    /// The next frame to send, if there is one.
    pub fn say(&mut self, now: u64) -> Option<Frame> {
        if core::mem::take(&mut self.asks_all) {
            return Some(Frame {
                id: ALL,
                data: [0; 8],
                len: 1,
            });
        }
        if let Some(i) = self.numbers.iter().position(|is| *is) {
            self.numbers[i] = false;
            if let At::Can(uuid) = self.wiring.boards[i].at {
                let mut data = [1, 0, 0, 0, 0, 0, 0, NODE + i as u8];
                data[1..7].copy_from_slice(&uuid);
                return Some(Frame {
                    id: ALL,
                    data,
                    len: 8,
                });
            }
        }
        // One after the other, so that none has to wait for all of the others.
        for _ in 0..self.boards.len() {
            self.turn = (self.turn + 1) % self.boards.len();
            let board = &mut self.boards[self.turn];
            if !matches!(board.way, Way::Can(_)) {
                continue;
            }
            if let Some((data, len)) = board.say(now) {
                return Some(Frame {
                    id: TO + 2 * self.turn as u16,
                    data,
                    len: len as u8,
                });
            }
        }
        None
    }

    /// A frame has come.
    pub fn hear(&mut self, now: u64, frame: &Frame) {
        let bytes = &frame.data[..usize::from(frame.len.min(8))];
        if frame.id == FROM_ANY && bytes.len() >= 7 && bytes[0] == 0x20 {
            let uuid: [u8; 6] = core::array::from_fn(|i| bytes[i + 1]);
            let mut boards = self.wiring.boards.iter();
            if !boards.any(|board| board.at == At::Can(uuid)) {
                self.other = Some(uuid);
            }
            return;
        }
        let i = usize::from(frame.id.wrapping_sub(TO + 1) / 2);
        if frame.id < TO || frame.id & 1 == 0 {
            return;
        }
        if let Some(board) = self.boards.get_mut(i)
            && matches!(board.way, Way::Can(_))
        {
            board.hear(now, bytes);
        }
    }
}
