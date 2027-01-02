// SPDX-License-Identifier: AGPL-3.0-or-later

//! One board: finding it, telling it what it is, and everything after that.

use crate::angle::Op;
use crate::behind::{Behind, FETCH};
use crate::cell::{self, Is, Tells as Asks};
use crate::chore::{self, Asked, Chore};
use crate::clock::Clock;
use crate::driver::{Ask, List};
use crate::fans::{self, Counter};
use crate::front::{Display, Next as Draws};
use crate::head::{self, Head, Tells};
use crate::lights::Tell;
use crate::line::Line;
use crate::phase::{self, Next as Goes, One, Phase};
use crate::program::{CELLS, Program, Reads, SAMPLE, SAMPLES, Sensor, Switch, text};
use crate::shakes::Next;
use crate::steps::{self, Steps};
use crate::wire::{Blocks, CONTENT, Reader, Text};
use crate::wiring::LINES;
use crate::words::{Hear, Part as P, Say};
use alloc::boxed::Box;
use alloc::vec::Vec;
use hs_cnc::{
    BEHIND_LOST, BoardFault, CRASHES, Colour, Does, Drive, Driven, FANS, FIRST_SWITCHES, Got,
    HEAD_LOST, Heeds, MORE_MOTORS, Outputs, Pass, Phased, SIDES, SWITCHES, TAPS, TOUCHES, WAVES,
    Want, Weather, Weighed, Weight,
};
use hs_motion::{Fine, Made};

/// How a board is reached, as far as that matters for when to say something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// A CAN bus at this one of [`RATES`](crate::RATES).
    Can(usize),
    /// A serial wire.
    Serial,
    /// USB.
    Usb,
}

/// What there is to know about pulses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moves {
    /// Which of the motors make the steps of their line, and which of them turned round.
    pub driven: Driven,
    /// Whether they are made at all. They are not behind the place where a motor has stopped by
    /// itself.
    pub counts: bool,
    /// Whether those of the filament are a laser's light instead.
    pub lights: bool,
    /// The motors that somebody has switched off by themselves, as bits:
    /// [`Controller::limp`](hs_cnc::Controller::limp).
    pub limp: u16,
    /// Where the first two motors go, and how many steps they have made by the end of it:
    /// [`Controller::fine`](hs_cnc::Controller::fine).
    pub fine: Fine,
    /// See `fine`.
    pub steps: [i64; 2],
}

/// The pulses that it is to make.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Pulled<'a> {
    /// A word a microsecond.
    Words(&'a [u16]),
    /// Only the steps.
    Made(Made<'a>),
}

/// A switch on a board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Felt {
    /// Whether its pin is connected to ground.
    pub low: bool,
    /// For how long it has been like that, in seconds.
    pub for_long: f32,
}

/// The steps of all lines in a word of pulses.
const STEPS: u16 = 0x5555;

/// What boards know without a list.
const IDENTIFY: u32 = 1;
const IDENTIFIED: u32 = 0;
/// Bytes of the list at a time.
const PIECE: u32 = 40;

/// All in microseconds. How long to wait for a board that may be there.
pub(crate) const CALL: u64 = 100_000;
/// How long a board that was told to start anew takes for it.
const RESTART: u64 = 300_000;
/// How long the list may take, and what comes after it; and everything until it is ready, of
/// which there is much if it has many drivers.
const PATIENCE: [u64; 2] = [5_000_000, 20_000_000];
/// How long a board may be silent that has been asked something.
const SILENT: u64 = 500_000;
/// So long it never is while it is asked something.
const MUTE: u64 = 400_000;
/// The same while the machine looks for a switch that is on it.
const SILENT_NEAR: u64 = 50_000;
/// How often its clock is asked for, while that is made out, later, and near a switch.
const CLOCKS: [u64; 3] = [10_000, 983_900, 10_000];
/// How often its clock has to have been heard.
const HEARD: u32 = 12;
/// How long after a fault it is looked for again, and if its Klipper does not suit.
const REST: [u64; 2] = [1_000_000, 10_000_000];

/// How often to say again what a heater is at, in microseconds.
const REMIND: u64 = 1_000_000;
/// How often a sensor is read, in seconds: Klipper's. And how long after each other they begin.
const READS: f32 = 0.3;
/// The same of a wire that buttons share.
const PRESSES: f32 = 0.025;
const APART: u64 = 10_000;
/// The same of a switch that says it by its voltage.
const LEVELS: f32 = 0.05;
/// How often in a row a sensor may read what it never should.
const CHECKS: u32 = 4;
/// The same of a chip that says it in numbers.
const CHIP_CHECKS: u32 = 3;
/// A reading older than this is none, in microseconds.
const STALE: u64 = 1_500_000;
/// A switch is looked at so often, and so many times in a row, this far apart: Klipper's.
const LOOKS: f32 = 0.000_25;
const SURE: (u32, f32) = (4, 0.000_015);
/// How often it is said again whether a switch has changed, in case that got lost.
const REPEATS: f32 = 0.1;
/// Steps have to be said this long before their time, in microseconds.
const EARLY: u64 = 1_000;
/// How long it is put off at most to wait for a switch again, in microseconds.
const PUT_OFF: u64 = 50_000;
/// Less room than this for what waits means that there is more to say than gets through.
const MUCH: usize = 3500;
/// The most bytes that a board takes for something else beside the head of an INDX: `AUX_REQ_MAX`. And how long it may
/// take to answer, in microseconds: `AUX_TIMEOUT_US`.
const BESIDE: usize = 35;
const BESIDE_WAITS: u32 = 10_000;
/// How much of something long is said at once to the board that passes it on.
const PART: usize = 48;
/// The coil is told to stop if nobody has fetched what it says for so long, in seconds.
const GUARDS: f32 = 0.3;
/// For how long it may hear nothing if something hangs behind it, in microseconds.
const DEAF: u64 = 20_000;
/// Bytes that are left for what cannot wait.
const SPARE: usize = 400;

/// The share of the time that something is to be on.
fn share_of(does: Does, wanted: &Outputs) -> f32 {
    match does {
        Does::Heats(which) => wanted.heat[usize::from(which)],
        Does::Fan => wanted.fan,
        Does::NozzleFan => wanted.nozzle_fan,
        // They come fifty times a second.
        Does::ProbePin => wanted
            .pin_says
            .map_or(0.0, |says| f32::from(says.pulse()) / 20_000.0),
        Does::Slot { at, .. } => wanted.slots[usize::from(at)].share,
        _ => 0.0,
    }
}

impl Way {
    /// Of how many milliseconds the steps are said together. Every time takes some three frames
    /// of a CAN bus there and one back.
    fn together(self) -> u8 {
        match self {
            Self::Can(rate) => [2, 3, 4][rate],
            Self::Serial => 4,
            Self::Usb => 2,
        }
    }

    /// How much too early a step may come, in microseconds, so that there is less to say: up to
    /// what Klipper allows.
    fn error(self) -> u8 {
        match self {
            Self::Can(rate) => [3, 10, 25][rate],
            Self::Serial => 25,
            Self::Usb => 3,
        }
    }

    /// How many milliseconds earlier steps may be said besides, if nothing speaks against it: a
    /// slow line takes its time if there is much to say at once.
    pub(crate) fn far(self) -> u8 {
        match self {
            Self::Can(rate) => [30, 60, 100][rate],
            Self::Serial => 100,
            Self::Usb => 30,
        }
    }

    /// How long before its time anything else is said that happens at a certain one, in
    /// microseconds. What waits on the way there goes first.
    fn ahead(self) -> u64 {
        match self {
            Self::Can(rate) => [10_000, 20_000, 40_000][rate],
            Self::Serial => 30_000,
            Self::Usb => 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Calling it, so many times by now.
    Call(u32),
    /// Asking for its list, from here on.
    List(u32),
    /// The other core reads that.
    Wait,
    /// Asking whether it is set up already.
    Ask,
    /// It starts anew.
    Restart,
    /// It is told what it is, up to here.
    SetUp(usize),
    /// It has been told, and is asked whether that is so.
    Check,
    /// Its clock is made out.
    Sync,
    /// It gets its first orders.
    Begin,
    Ready,
    /// It is left alone for a while.
    Rest(bool),
}

/// The steps of one of the machine's motors, for all on this board that make them.
struct Group {
    axis: u8,
    steps: Steps,
    /// What it hears nothing of: it has stopped by itself, or somebody said so.
    out: bool,
}

/// A board.
pub struct Board {
    /// Which of [`Wiring::boards`](crate::Wiring) it is.
    number: u8,
    pub(crate) way: Way,
    pub(crate) program: Option<Box<Program>>,
    pub(crate) step: Step,
    /// What lights were told before it was known which there are, and how much of that is taken.
    early: [Colour; 8],
    is_early: usize,
    since: u64,
    line: Line,
    blocks: Blocks,
    clock: Clock,
    /// Its clock has been asked for: not sent yet, or when.
    asking: Option<Option<u64>>,
    asked_clock: u64,
    /// When it was last heard.
    heard: u64,
    /// It has answered at least once since it was last called.
    pub(crate) answered: bool,
    near: bool,
    /// What somebody wants to know, or to be done.
    chore: Option<Box<Chore>>,
    /// The pieces of an answer that is too long for one message, and what the coil has said.
    beside: Vec<u8>,
    pub(crate) coil: Option<Vec<i32>>,
    /// See [`Self::set_coil`].
    warm: Option<f32>,
    taps: f32,
    /// See `Heeds::press`.
    press: [f32; 3],
    /// Bytes of its list that the other core has not got yet.
    piece: Option<(u32, [u8; PIECE as usize], usize)>,
    groups: Vec<Group>,
    /// The motors that make steps, and when what comes next is due if it goes on.
    driven: Driven,
    goes_on: u64,
    /// Which driver has its turn: they do not talk at the same time.
    turn: usize,
    /// Which of what it weighs with has its turn.
    weighed: usize,
    /// Whether motors are to be on, and when the last of what they were told is over.
    holds: bool,
    /// See [`Moves::limp`].
    limp: u16,
    moves_until: u64,
    /// Which of X, Y and Z is to be stopped by what its motor feels, if any.
    arms: Option<u8>,
    /// See [`Wiring::pulls`](crate::Wiring).
    pulls: [u8; 3],
    /// It is waited for.
    armed: bool,
    fault: Option<BoardFault>,
    /// See [`Moves::steps`].
    steps: [i64; 2],
}

impl Board {
    /// One that is reached like this, with these of the machine's motors on it.
    pub(crate) fn new(
        number: u8,
        way: Way,
        motors: [bool; LINES],
        pulls: [u8; 3],
        now: u64,
    ) -> Self {
        let groups = (0..LINES as u8).filter(|axis| motors[usize::from(*axis)]);
        let groups = groups.map(|axis| Group {
            axis,
            steps: Steps::new(way.error()),
            out: false,
        });
        let mut out = Self {
            number,
            way,
            program: None,
            step: Step::Call(0),
            since: now,
            line: Line::new(1),
            blocks: Blocks::new(),
            clock: Clock::new(1e6),
            asking: None,
            asked_clock: 0,
            chore: None,
            beside: Vec::new(),
            coil: None,
            heard: now,
            answered: false,
            near: false,
            warm: None,
            taps: 0.0,
            press: [0.0; 3],
            piece: None,
            early: [Colour::NONE; 8],
            is_early: 0,
            groups: groups.collect(),
            driven: Driven::FIRST,
            goes_on: 0,
            turn: 0,
            weighed: 0,
            holds: false,
            limp: 0,
            moves_until: 0,
            arms: None,
            pulls,
            armed: false,
            fault: None,
            steps: [0; 2],
        };
        out.call(now, 0);
        out
    }

    #[cfg(feature = "bench")]
    pub(crate) fn be_ready(&mut self, now: u64, program: Box<Program>) {
        self.line = Line::new(1);
        self.line.set_window(192);
        self.program = Some(program);
        self.clock = Clock::new(64e6);
        for i in 0..40 {
            let at = f64::from(i) * 0.01;
            self.clock.hear((at * 64e6) as u32, at, at + 0.001);
        }
        self.go(now, Step::Ready);
    }

    /// What has gone wrong with it since this was last asked.
    pub fn fault(&mut self) -> Option<BoardFault> {
        self.fault.take()
    }

    /// Bytes of its list, and where they go, for whoever makes a [`Program`] of them. There are
    /// no more behind those that are none. The board is not asked for the next before
    /// [`Self::took`].
    pub fn piece(&self) -> Option<(u32, &[u8])> {
        let (at, bytes, len) = self.piece.as_ref()?;
        Some((*at, &bytes[..*len]))
    }

    /// They have been taken.
    pub fn took(&mut self) {
        self.piece = None;
        if let Step::List(at) = self.step {
            self.ask_list(at);
        }
    }

    /// What it is to be told, or nothing if it does not suit. Gives back what was there before,
    /// for whoever has the memory.
    pub fn set_program(&mut self, now: u64, program: Option<Box<Program>>) -> Option<Box<Program>> {
        if self.step != Step::Wait {
            return program;
        }
        let before = core::mem::replace(&mut self.program, program);
        let early = core::mem::take(&mut self.is_early);
        for i in 0..early {
            self.set_light(&{ self.early[i] });
        }
        match &self.program {
            Some(program) => {
                self.line.set_window(program.window as usize);
                self.go(now, Step::Ask);
                self.tell(Say::GetConfig, &[], &[]);
            }
            None => self.fails(now, BoardFault::Program),
        }
        before
    }

    /// Whether the machine is looking for a switch. It has to be heard often then, if it has
    /// any.
    pub fn set_near(&mut self, now: u64, near: bool) {
        let has = self
            .program
            .as_ref()
            .is_some_and(|p| !p.switches.is_empty());
        let near = near && has && self.step == Step::Ready;
        if near && !self.near {
            // It counts from here.
            self.heard = now;
        }
        self.near = near;
    }

    pub(crate) fn go(&mut self, now: u64, step: Step) {
        (self.step, self.since) = (step, now);
    }

    pub(crate) fn call(&mut self, now: u64, times: u32) {
        self.go(now, Step::Call(times));
        self.line = Line::new(self.line.number());
        self.blocks = Blocks::new();
        self.asking = None;
        self.piece = None;
        self.near = false;
        self.answered = false;
        self.ask_list(0);
    }

    /// How long before its time anything is said that happens at a certain one, in microseconds. While it speaks
    /// with what hangs behind it, it hears nothing.
    fn ahead(&self) -> u64 {
        let behind = self.program.as_ref().is_some_and(|p| p.behind.is_some());
        self.way.ahead() + if behind { DEAF } else { 0 }
    }

    /// Whether it has just been called.
    pub(crate) fn called(&self, now: u64) -> bool {
        self.since == now
    }

    fn ask_list(&mut self, at: u32) {
        let mut text = Text::new();
        text.number(IDENTIFY);
        text.number(at);
        text.number(PIECE);
        if let Some(text) = text.done() {
            let _ = self.line.say(text);
        }
    }

    /// It does not take what it is told as fast as that comes, or not at all.
    fn falls_behind(&mut self, now: u64) {
        let is_gone = self.line.stalled(now) > SILENT_NEAR;
        let fault = if is_gone {
            BoardFault::Lost
        } else {
            BoardFault::Late
        };
        self.fails(now, fault);
    }

    pub(crate) fn fails(&mut self, now: u64, fault: BoardFault) {
        self.fault = Some(fault);
        self.go(now, Step::Rest(fault == BoardFault::Program));
        self.forget();
        self.near = false;
        self.asking = None;
        // A board that is still there is to stop at once, and not when it has waited for long
        // enough. What waits is of no use.
        self.line = Line::new(self.line.number());
        for _ in 0..2 {
            self.tell(Say::Reset, &[], &[]);
        }
    }

    /// Nothing that it has said counts any more, and it knows nothing.
    fn forget(&mut self) {
        (self.holds, self.arms, self.armed, self.turn) = (false, None, false, 0);
        for group in &mut self.groups {
            group.steps.begin();
            group.out = false;
        }
        let Some(program) = &mut self.program else {
            return;
        };
        program.selected = None;
        for sensor in &mut program.sensors {
            (sensor.reading, sensor.begun) = (None, false);
            if let Some(talk) = &mut sensor.talk {
                talk.forget(0);
            }
            sensor.anew = true;
            if let Some(notes) = &mut sensor.notes {
                (notes.noted, notes.asked) = ([None; 2], None);
            }
        }
        for switch in &mut program.switches {
            (switch.high, switch.asked, switch.again) = (None, None, None);
        }
        for out in &mut program.outs {
            (out.on, out.at, out.clock, out.cycle) = (None, 0, 0, out.usual);
        }
        for enable in &mut program.enables {
            enable.is_on = false;
        }
        for driver in &mut program.drivers {
            driver.forget();
        }
        for lights in &mut program.lights {
            lights.forget();
        }
        for chip in &mut program.expanders {
            chip.forget();
        }
        for ladder in &mut program.ladders {
            (ladder.begun, ladder.last, ladder.pressed) = (false, (None, 0), None);
        }
        program.angles.iter_mut().for_each(|it| it.begun = false);
        for shakes in &mut program.shakes {
            shakes.forget();
        }
        for cell in program.cell.iter_mut().chain(&mut program.balances) {
            cell.forget();
        }
        if let Some(front) = &mut program.front {
            front.forget();
        }
        if let Some(behind) = &mut program.behind {
            behind.forget();
        }
        if let Some(head) = &mut program.head {
            head.forget();
        }
        if let Some(phase) = &mut program.phase {
            phase.forget();
        }
        program.counters.iter_mut().for_each(Counter::forget);
        for level in &mut program.levels {
            (level.begun, level.is) = (false, None);
        }
    }

    /// Says something with these parts, if the board knows how.
    fn tell(&mut self, say: Say, parts: &[(P, u32)], bytes: &[u8]) {
        let form = self.program.as_ref().and_then(|p| p.says[say as usize]);
        let Some(form) = form else { return };
        if let Some(text) = text(&form, parts, bytes).done()
            && !self.line.say(text)
            && self.fault.is_none()
        {
            self.fault = Some(BoardFault::Late);
        }
    }

    fn ticks(&self, seconds: f32) -> u32 {
        let speed = self.program.as_ref().map_or(1e6, |p| f64::from(p.speed));
        (f64::from(seconds) * speed) as u32
    }

    /// What its clock says at a time.
    fn at(&self, us: u64) -> u64 {
        self.clock.at(us as f64 * 1e-6)
    }

    /// The most that a sensor's voltage comes to.
    fn whole(&self) -> f32 {
        (self.program.as_ref().map_or(4095, |p| p.analog) * SAMPLES) as f32
    }

    // ---- Setting it up ----

    /// Tells it the next of what it is, as far as there is room.
    fn set_up(&mut self, now: u64, mut at: usize) {
        let Some(program) = &self.program else {
            return;
        };
        while let Some(len) = program.texts.get(at) {
            if self.line.room() < SPARE {
                self.step = Step::SetUp(at);
                return;
            }
            let end = at + 1 + usize::from(*len);
            if !self.line.say(&program.texts[at + 1..end]) {
                return;
            }
            at = end;
        }
        self.go(now, Step::Check);
        self.tell(Say::GetConfig, &[], &[]);
    }

    /// Its clock is known: it begins to read and to look.
    fn begin(&mut self, now: u64) {
        self.go(now, Step::Begin);
        self.forget();
    }

    /// Asks for what has not come yet: how its switches are, and what its sensors read.
    fn see_to_what_it_sees(&mut self, now: u64) {
        let Some(program) = &self.program else {
            return;
        };
        for i in 0..program.switches.len() {
            let switch = &self.program.as_ref().map(|p| &p.switches[i]);
            let Some(switch) = switch else { continue };
            // What a motor feels is of no interest while nobody looks for its end.
            let wanted = !switch.stops && switch.high.is_none();
            let lost = |asked: Option<u64>| match asked {
                Some(asked) => now.saturating_sub(asked) > CALL,
                None => wanted,
            };
            if lost(switch.asked) && self.line.room() > SPARE {
                self.ask_switch(now, i);
            }
        }
        // Several may change at once. What is said for that is long, and steps go first.
        let switches = self.program.as_mut().map(|p| p.switches.iter_mut());
        let again = switches.into_iter().flatten().enumerate();
        let mut again = again.filter(|(_, switch)| switch.again.is_some());
        if let Some((i, switch)) = again.next()
            && let Some((high, since)) = switch.again
            && (self.line.is_free() || now.saturating_sub(since) > PUT_OFF)
        {
            switch.again = None;
            self.watch(now, i, high, |_| false);
        }
        let ladders = self.program.as_mut().map(|p| p.ladders.iter_mut());
        let mut ladders = ladders.into_iter().flatten().filter(|one| !one.begun);
        if self.line.room() > SPARE
            && let Some(ladder) = ladders.next()
        {
            ladder.begun = true;
            let oid = ladder.oid;
            let parts = [
                (P::Oid, oid),
                (P::Clock, self.at(now + 2 * self.way.ahead()) as u32),
                (P::Sample, self.ticks(SAMPLE)),
                (P::Samples, SAMPLES),
                (P::Rest, self.ticks(PRESSES)),
                (P::Bytes, 2),
                (P::Least, 0),
                (P::Most, 65535),
                (P::Checks, 0),
            ];
            self.tell(Say::Analog, &parts, &[]);
        }
        self.see_to_counters(now);
        let count = self.program.as_ref().map_or(0, |p| p.sensors.len());
        for i in 0..count {
            if self.line.room() > SPARE {
                self.see_to_sensor(now, i);
            }
        }
    }

    /// Has the pins counted that say how fast fans turn, and those looked at that are switches by their voltage.
    fn see_to_counters(&mut self, now: u64) {
        let Some(program) = &mut self.program else {
            return;
        };
        let after = 2 * self.way.ahead();
        let counter = program.counters.iter_mut().find(|it| !it.begun);
        if let Some(counter) = counter {
            counter.begun = true;
            let oid = counter.oid;
            let parts = [
                (P::Oid, oid),
                (P::Clock, self.at(now + after) as u32),
                (P::Poll, self.ticks(fans::POLLS)),
                (P::Sample, self.ticks(fans::SAYS)),
            ];
            return self.tell(Say::Counts, &parts, &[]);
        }
        if let Some(level) = program.levels.iter_mut().find(|it| !it.begun) {
            level.begun = true;
            let oid = level.oid;
            let parts = [
                (P::Oid, oid),
                (P::Clock, self.at(now + after) as u32),
                (P::Sample, self.ticks(SAMPLE)),
                (P::Samples, SAMPLES),
                (P::Rest, self.ticks(LEVELS)),
                (P::Bytes, 2),
                (P::Least, 0),
                (P::Most, 65_535),
                (P::Checks, 0),
            ];
            self.tell(Say::Analog, &parts, &[]);
        }
    }

    /// How fast fans turn, for `hs_cnc::Controller::set_turns`.
    pub(crate) fn turns(&self, now: u64, to: &mut [u16; FANS]) {
        let Some(program) = self.program.as_ref().filter(|_| self.step == Step::Ready) else {
            return;
        };
        let behind = program.behind.iter().flat_map(|behind| behind.turns(now));
        let counters = program.counters.iter().flat_map(|it| it.turns(now));
        let head = program.head.iter().flat_map(|head| head.turns(now));
        for (fan, turns) in counters.chain(behind).chain(head) {
            if let Some(to) = to.get_mut(fan) {
                *to = turns;
            }
        }
    }

    fn see_to_sensor(&mut self, now: u64, i: usize) {
        let whole = self.whole();
        let Some(program) = &mut self.program else {
            return;
        };
        // One may have to be told what others say.
        if let Some(which) = program.sensors[i]
            .talk
            .as_ref()
            .and_then(|talk| talk.needs())
        {
            let of = |at: Option<u8>| {
                let mut all = program.sensors.iter();
                all.find(|sensor| Some(sensor.at) == at)
            };
            let recent = |at: &u64| now.saturating_sub(*at) < crate::talk::STALE;
            let temp = of(which[0]).and_then(|sensor| sensor.reading);
            let temp = temp.filter(|(_, at)| recent(at)).map(|(temp, _)| temp);
            let damp = of(which[1]).and_then(|sensor| sensor.air.all()[0]);
            if let Some(talk) = &mut program.sensors[i].talk {
                talk.is_around(temp, damp);
            }
        }
        let sensor = &mut program.sensors[i];
        if let Some(talk) = &mut sensor.talk {
            let oid = sensor.oid;
            if let Some((bytes, len, reads)) = talk.next(now) {
                let parts = [(P::Oid, oid), (P::ReadLen, reads.into())];
                let say = match program.says[Say::PairSend as usize].is_some() {
                    true => Say::PairSend,
                    false if reads > 0 => Say::OldPairRead,
                    false => Say::OldPairSend,
                };
                self.tell(say, &parts, &bytes[..usize::from(len)]);
            }
            return;
        }
        if let Reads::Chip(_, wires) = sensor.reads
            && core::mem::take(&mut sensor.anew)
            && !sensor.first.is_empty()
        {
            let first = sensor.first.clone();
            self.tell(Say::SpiSend, &[(P::Oid, wires)], &first);
            return;
        }
        if sensor.begun {
            return;
        }
        if let Some(notes) = &mut sensor.notes {
            // First what its chip knows of itself.
            let missing = |k: &usize| notes.places[*k].is_some() && notes.noted[*k].is_none();
            if let Some((place, _)) = (0..2).find(missing).and_then(|k| notes.places[k]) {
                let waits = notes.asked.is_some_and(|at| now.saturating_sub(at) < CALL);
                // One after the other, or nobody knows which it has answered.
                let others = program.sensors.iter().enumerate();
                let busy = others
                    .filter(|(k, _)| *k != i)
                    .any(|(_, other)| other.notes.is_some_and(|notes| notes.asked.is_some()));
                if !waits && !busy {
                    if let Some(notes) = &mut program.sensors[i].notes {
                        notes.asked = Some(now);
                    }
                    self.tell(Say::Look, &[(P::Order, 1), (P::Address, place)], &[]);
                }
                return;
            }
            sensor.reads = notes.line().known(sensor.known);
        }
        sensor.begun = true;
        let is_chip = matches!(sensor.reads, Reads::Chip(..));
        let (oid, [low, high]) = (sensor.oid, sensor.shares());
        if is_chip {
            let after = 2 * self.ahead() + i as u64 * APART;
            let parts = [
                (P::Oid, oid),
                (P::Clock, self.at(now + after) as u32),
                (P::Rest, self.ticks(READS)),
                (P::Least, low as u32),
                (P::Most, high as u32),
                (P::Invalid, CHIP_CHECKS),
            ];
            return self.tell(Say::AskHeat, &parts, &[]);
        }
        let share = |share: f32| (share * whole).clamp(0.0, 65535.0);
        let after = 2 * self.ahead() + i as u64 * APART;
        let parts = [
            (P::Oid, oid),
            (P::Clock, self.at(now + after) as u32),
            (P::Sample, self.ticks(SAMPLE)),
            (P::Samples, SAMPLES),
            (P::Rest, self.ticks(READS)),
            (P::Bytes, 2),
            (P::Least, libm::floorf(share(low)) as u32),
            (P::Most, libm::ceilf(share(high)) as u32),
            (P::Checks, CHECKS),
        ];
        self.tell(Say::Analog, &parts, &[]);
    }

    fn ask_switch(&mut self, now: u64, i: usize) {
        let Some(program) = &mut self.program else {
            return;
        };
        program.switches[i].asked = Some(now);
        let switch = &program.switches[i];
        let (oid, weighs) = (switch.oids[0], switch.weighs);
        let say = if weighs {
            Say::AskTrigger
        } else {
            Say::AskSwitch
        };
        self.tell(say, &[(P::Oid, oid)], &[]);
    }

    /// The motors that go to what is looked for, as bits: what the nozzle presses is Z's.
    fn pulled(&self, arms: u8) -> u8 {
        match arms {
            CRASHES | SIDES => self.pulls[0] | self.pulls[1],
            _ => self.pulls[usize::from(arms).min(2)],
        }
    }

    /// Waits for a switch's pin to become `high`, or low. These motors stop then.
    fn watch(&mut self, now: u64, i: usize, high: bool, stops: impl Fn(u8) -> bool) {
        let Some(program) = &mut self.program else {
            return;
        };
        let switch = &mut program.switches[i];
        switch.turn = switch.turn % 200 + 1;
        let (turn, oids) = (u32::from(switch.turn), switch.oids);
        let weighs = switch.weighs;
        self.stop_on(now, oids[1], stops);
        if weighs {
            return self.weigh_at(now, oids, turn);
        }
        self.look_at(now, oids, turn, high);
    }

    /// Has these motors stop as soon as what is called that says so.
    fn stop_on(&mut self, now: u64, says: u32, stops: impl Fn(u8) -> bool) {
        let every = self.ticks(REPEATS);
        let parts = [
            (P::Oid, says),
            (P::From, (self.at(now) as u32).wrapping_add(every)),
            (P::Every, every),
            (P::Expired, 255),
        ];
        self.tell(Say::Sync, &parts, &[]);
        for k in 0..self.program.as_ref().map_or(0, |p| p.motors.len()) {
            let motors = self.program.as_ref().map(|p| &p.motors[k]);
            let Some(count) = motors.filter(|m| stops(m.axis)).map(|m| m.all.len()) else {
                continue;
            };
            for n in 0..count {
                let oid = self.program.as_ref().map_or(0, |p| p.motors[k].all[n].0);
                self.tell(Say::StopOn, &[(P::Oid, oid), (P::Sync, says)], &[]);
            }
        }
    }

    /// Has a load cell be watched from now on.
    fn weigh_at(&mut self, now: u64, [looks, says]: [u32; 2], turn: u32) {
        let hertz = program_cell(&self.program).map_or(1.0, cell::Cell::hertz);
        let parts = [
            (P::Oid, looks),
            (P::Sync, says),
            (P::Reason, turn),
            (P::Wrong, cell::WRONG),
            (P::Clock, self.at(now + self.ahead()) as u32),
            (P::Monitor, self.ticks(1.0 / hertz)),
            (P::Misses, cell::MISSES),
        ];
        self.tell(Say::WatchCell, &parts, &[]);
    }

    /// Has a pin be watched from now on, until it is `high`, or low.
    fn look_at(&mut self, now: u64, [looks, says]: [u32; 2], turn: u32, high: bool) {
        let parts = [
            (P::Oid, looks),
            (P::Clock, self.at(now + self.ahead()) as u32),
            (P::Sample, self.ticks(SURE.1)),
            (P::Samples, SURE.0),
            (P::Rest, self.ticks(LOOKS)),
            (P::Wanted, u32::from(high)),
            (P::Sync, says),
            (P::Reason, turn),
        ];
        self.tell(Say::Watch, &parts, &[]);
    }

    /// What its pins that measure how thick filament is have of their supply: which of the two, and
    /// how much.
    pub(crate) fn gauges(&self, now: u64) -> impl Iterator<Item = (usize, f32)> {
        let all = self.program.iter().flat_map(|p| &p.levels);
        all.filter_map(move |level| {
            let which = usize::from(level.at).checked_sub(SWITCHES)?;
            let (.., at) = level.is?;
            (now.saturating_sub(at) < STALE).then_some((which, level.share))
        })
    }

    fn is_all_known(&self, now: u64) -> bool {
        self.program.as_ref().is_some_and(|program| {
            let known = |switch: &crate::program::Switch| switch.high.is_some() || switch.stops;
            program
                .sensors
                .iter()
                .all(|sensor| sensor.reading.is_some())
                && program.switches.iter().all(known)
                && program.levels.iter().all(|level| level.is.is_some())
                && (program.behind.as_ref()).is_none_or(|behind| behind.is_ready(now))
                && (program.head.as_ref()).is_none_or(|head| head.is_ready(now))
                && program
                    .drivers
                    .iter()
                    .all(|driver| driver.is_told().is_some())
        })
    }

    // ---- What goes on ----

    /// To be called every millisecond or so.
    pub fn tend(&mut self, now: u64) {
        self.line.tend(now);
        if self.fault.is_some() && !matches!(self.step, Step::Rest(_)) {
            // There was no room for something that it has to be told.
            self.falls_behind(now);
        }
        let passed = now.saturating_sub(self.since);
        let is_unanswered = now.saturating_sub(self.heard) > CALL && self.line.is_all_out();
        match self.step {
            Step::Rest(unsuited) if passed > REST[usize::from(unsuited)] => self.call(now, 0),
            Step::Rest(_) => {}
            Step::Restart if passed > RESTART => self.call(now, 0),
            Step::Restart => {}
            Step::Call(times) if passed > CALL => self.call(now, times + 1),
            Step::Call(_) => {}
            // The other core may take its time.
            Step::Wait | Step::List(_) if passed > PATIENCE[0] => self.call(now, 0),
            Step::Ask | Step::SetUp(_) | Step::Check | Step::Sync if passed > PATIENCE[0] => {
                self.call(now, 0);
            }
            // Its answer got lost, which hardly ever happens on a bus.
            Step::List(at) if is_unanswered && self.piece.is_none() => {
                self.heard = now;
                self.ask_list(at);
            }
            Step::SetUp(at) => self.set_up(now, at),
            Step::Ask | Step::Check if is_unanswered => {
                self.heard = now;
                self.tell(Say::GetConfig, &[], &[]);
            }
            Step::Begin if passed > PATIENCE[1] => {
                let drivers = self.program.as_ref().map(|p| &p.drivers);
                let is_driver =
                    drivers.is_some_and(|all| all.iter().any(|one| one.is_told().is_none()));
                let behind = self.program.as_ref().and_then(|p| p.behind.as_ref());
                let behind = behind.filter(|behind| !behind.is_ready(now));
                self.fails(
                    now,
                    match (is_driver, behind) {
                        (true, _) => BoardFault::Driver,
                        (false, Some(behind)) => BoardFault::Behind(behind.why()),
                        (false, None) if self.head().is_some() => BoardFault::Behind(HEAD_LOST),
                        (false, None) => BoardFault::Lost,
                    },
                );
            }
            _ => {}
        }
        if !matches!(self.step, Step::Sync | Step::Begin | Step::Ready) {
            return;
        }
        if self.line.stalled(now) > SILENT {
            return self.fails(now, BoardFault::Lost);
        }
        if self.near && now.saturating_sub(self.heard) > SILENT_NEAR {
            return self.fails(now, BoardFault::Lost);
        }
        let every = match self.step {
            Step::Sync => CLOCKS[0],
            _ if self.near => CLOCKS[2],
            _ => CLOCKS[1],
        };
        let since = now.saturating_sub(self.asked_clock);
        // An answer may get lost.
        let again = if self.near { 2 * every } else { 2 * CALL };
        if since > every && (self.asking.is_none() || since > again) {
            (self.asking, self.asked_clock) = (Some(None), now);
            self.tell(Say::GetClock, &[], &[]);
        }
        if self.step == Step::Sync {
            if self.clock.count() >= HEARD {
                self.begin(now);
            }
            return;
        }
        if !self.see_to_phase(now) {
            self.see_to_drivers(now);
        }
        self.see_to_what_it_sees(now);
        self.see_to_lights(now);
        if self.step == Step::Begin {
            self.see_to_power(now, None);
            if self.is_all_known(now) {
                self.go(now, Step::Ready);
            }
        }
        self.see_to_behind(now);
        self.see_to_cell(now);
        self.see_to_arms(now);
        self.see_to_shakes(now);
        self.see_to_chore(now);
        self.see_to_front(now);
    }

    /// Draws, looks at the knob and for a finger, one thing at a time and only if there is nothing else to say. A board that
    /// is about to stop its motors by itself is left alone.
    fn see_to_front(&mut self, now: u64) {
        if self.step != Step::Ready || self.armed || !self.line.is_free() {
            return;
        }
        let ticks = [self.at(now + 2 * self.ahead()) as u32, self.ticks(0.002)];
        let Some(front) = self.front_mut() else {
            return;
        };
        let oid = (P::Oid, front.oid);
        if let Some(knob) = front
            .knob
            .filter(|_| !core::mem::replace(&mut front.looks, true))
        {
            let parts = [
                (P::Oid, knob),
                (P::Clock, ticks[0]),
                (P::Rest, ticks[1]),
                (P::Again, 50),
                // All of them high.
                (P::Inverts, 7),
            ];
            return self.tell(Say::Knob, &parts, &[]);
        }
        if let Some((oid, says, bytes)) = front.ask(now) {
            let parts = [(P::Oid, oid), (P::ReadLen, bytes)];
            return self.tell(Say::PairSend, &parts, says.bytes());
        }
        let place = |[x, y, wide, high]: [u16; 4]| {
            let all = [(P::X, x), (P::Y, y), (P::Wide, wide), (P::High, high)];
            all.map(|(part, value)| (part, u32::from(value)))
        };
        let reset = front.reset;
        match front.next(now) {
            None => {}
            Some(Draws::Reset(is_high)) => {
                self.tell(
                    Say::Set,
                    &[(P::Oid, reset), (P::Value, is_high.into())],
                    &[],
                );
            }
            Some(Draws::Bytes(is_on, is_data, bytes)) => {
                let flags = u32::from(!is_on) | u32::from(is_data) << 1;
                self.tell(Say::Display, &[oid, (P::Flags, flags)], bytes.bytes());
            }
            Some(Draws::Fill(at, colour)) => {
                let [x, y, wide, high] = place(at);
                let parts = [oid, x, y, wide, high, (P::Colour, colour)];
                self.tell(Say::Fill, &parts, &[]);
            }
            Some(Draws::Letters(at, [ground, ink])) => {
                let [x, y, wide, high] = place(at);
                let colours = [(P::Ground, ground), (P::Ink, ink)];
                let parts = [oid, x, y, wide, high, colours[0], colours[1]];
                self.tell(Say::Letters, &parts, &[]);
            }
            Some(Draws::More(bytes)) => self.tell(Say::MoreLetters, &[oid], bytes.bytes()),
        }
    }

    /// What it has at its front.
    pub(crate) fn front(&self) -> Option<&Display> {
        self.program.as_ref()?.front.as_ref()
    }

    /// See [`Self::front`].
    pub(crate) fn front_mut(&mut self) -> Option<&mut Display> {
        self.program.as_mut()?.front.as_mut()
    }

    /// Whether a job waits for an MMU. It feels for nothing meanwhile, however low the nozzle is.
    fn waits_for_mmu(&self) -> bool {
        let chore = self.chore.as_ref();
        chore.is_some_and(|chore| matches!(chore.want, Want::Mmu(_) | Want::MmuEnds(_)))
    }

    /// Asks what hangs behind it, one thing at a time.
    fn see_to_behind(&mut self, now: u64) {
        let is_waited_for = self.waits_for_mmu();
        let feels = |arms: u8| arms != CRASHES || !is_waited_for;
        let hushes = self.near && !is_waited_for || self.arms.is_some_and(feels);
        let hurries = self.holds || now <= self.moves_until;
        if self.line.room() <= SPARE {
            return;
        }
        let behind = self.program.as_mut().and_then(|p| p.behind.as_mut());
        let Some(behind) = behind else { return };
        if let Some(fault) = behind.fault.take() {
            return self.fails(now, BoardFault::Behind(fault));
        }
        if self.see_to_head(now) {
            return;
        }
        let filament = self.hall().and_then(|(_, is)| is);
        if let Some(mmu) = self.behind_mut().and_then(|it| it.mmu.as_mut()) {
            mmu.filament = filament.unwrap_or(false);
        }
        let head = self.head().map(|head| (head.oid, head.is_polled()));
        let Some(behind) = self.behind_mut() else {
            return;
        };
        if let Some(on) = behind.guards.take()
            && let Some((oid, true)) = head
        {
            let [within, until] = [BESIDE_WAITS as f32 * 1e-6, GUARDS].map(|it| self.ticks(it));
            let parts = [(P::Oid, oid), (P::Within, within), (P::Until, until)];
            let says = Behind::quiets();
            return self.tell(
                Say::GuardBeside,
                &parts,
                if on { says.bytes() } else { &[] },
            );
        }
        let Some(says) = behind.next(now, hurries, hushes) else {
            return;
        };
        if let Some((oid, true)) = head {
            // Only the board speaks on that wire now, and it takes no more than this.
            if says.bytes().len() > BESIDE {
                return self.fails(now, BoardFault::Behind(BEHIND_LOST));
            }
            let within = match says.waits[0] {
                FETCH => FETCH,
                waits => waits.min(BESIDE_WAITS),
            };
            let within = self.ticks(within as f32 * 1e-6);
            self.beside.clear();
            let parts = [(P::Oid, oid), (P::Id, 0), (P::Within, within)];
            return self.tell(Say::AskBeside, &parts, says.bytes());
        }
        let waits = [(P::Patient, says.waits[0]), (P::Gap, says.waits[1])];
        if !says.is_long {
            return self.tell(Say::Behind, &waits, says.bytes());
        }
        self.beside.clear();
        for (i, part) in says.bytes().chunks(PART).enumerate() {
            let at = (i * PART) as u32;
            self.tell(Say::PartBehind, &[(P::Offset, at)], part);
        }
        let [patient, gap] = waits;
        let parts = [(P::Len, says.bytes().len() as u32), patient, gap];
        self.tell(Say::LongBehind, &parts, &[]);
    }

    /// Sees to the head of an INDX, if there is one. Whether nobody else is to say anything on its wire now.
    fn see_to_head(&mut self, now: u64) -> bool {
        let is_there = self
            .behind()
            .is_some_and(|it| it.is_ready(now) && it.is_told());
        let is_free = self.behind().is_some_and(|it| !it.is_asked());
        let air = self.behind().and_then(|it| it.reads(now, 0));
        let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) else {
            return false;
        };
        if let Some(fault) = head.fault.take() {
            self.fails(now, BoardFault::Behind(fault));
            return true;
        }
        head.air = air;
        let (oid, was_polled) = (head.oid, head.is_polled());
        // It is only started once the others are there, and they have their turn while it is.
        let may = was_polled || is_there && is_free;
        let tells = head.next(now, may);
        let waits = head.is_asked();
        let to = (P::Oid, oid);
        match tells {
            None => {}
            Some(Tells::Reset(held)) => {
                self.tell(Say::ResetHead, &[to, (P::Asserted, held.into())], &[]);
            }
            Some(Tells::Wire(says)) => {
                let parts = [(P::Patient, says.waits[0]), (P::Gap, says.waits[1])];
                self.tell(Say::Behind, &parts, says.bytes());
            }
            Some(Tells::Listens) => {
                let ticks = self.ticks(head::LISTENS_FOR);
                self.tell(Say::HearHead, &[to, (P::Every, ticks)], &[]);
            }
            Some(Tells::Poll) => {
                let [tick, poll, status, within] = head::PACE.map(|it| self.ticks(it));
                let parts = [
                    to,
                    (P::Tick, tick),
                    (P::Poll, poll),
                    (P::Status, status),
                    (P::Within, within),
                    (P::Errors, head::ERRORS),
                ];
                self.tell(Say::PollHead, &parts, &[]);
            }
            Some(Tells::Config(sequence, stays, bytes)) => {
                let parts = [to, (P::Seq, sequence.into()), (P::Refresh, stays.into())];
                self.tell(Say::TellHead, &parts, &bytes);
            }
        }
        waits
    }

    /// The head of an INDX, if there is one.
    pub(crate) fn head(&self) -> Option<&Head> {
        self.program.as_ref()?.head.as_ref()
    }

    /// What hangs behind it, if anything does.
    pub(crate) fn behind(&self) -> Option<&Behind> {
        self.program.as_ref()?.behind.as_ref()
    }

    /// See [`Self::behind`].
    pub(crate) fn behind_mut(&mut self) -> Option<&mut Behind> {
        self.program.as_mut()?.behind.as_mut()
    }

    /// Lets one driver after the other be told what it has to be.
    /// Goes on with phase stepping, if it has any. Whether nobody else may speak to the drivers.
    fn see_to_phase(&mut self, now: u64) -> bool {
        let is_ready = self.step == Step::Ready;
        let (still, steps) = (self.moves_until, self.steps);
        let has_room = self.line.room() > SPARE;
        let Some(program) = self.program.as_mut().filter(|_| is_ready) else {
            return false;
        };
        let speed = program.speed;
        let Some(phase) = &mut program.phase else {
            return false;
        };
        if !has_room {
            return phase.has_wires();
        }
        let rests = self.arms.is_none() && program.drivers.iter().all(crate::driver::Driver::rests);
        let next = phase.next(now, rests, still, steps);
        let evens = phase.evens();
        let ends = phase.ends_sweep();
        let (ones, has_wires) = (phase.ones, phase.has_wires());
        if let Some((exec, wave)) = ends {
            let parts = [(P::Oid, exec), (P::Active, 0), (P::Harm, wave.into())];
            self.tell(Say::PhaseSweep, &parts, &[]);
        }
        if let Some((exec, way, wave, much, from)) = evens {
            let parts = [
                (P::Oid, exec),
                (P::Dir, way.into()),
                (P::Harm, wave.into()),
                (P::Mag, i32::from(much) as u32),
                (P::Pha, from.into()),
            ];
            self.tell(Say::PhaseEven, &parts, &[]);
        }
        match next {
            Goes::Nothing => {}
            Goes::Write(spi, register, to) => {
                let [a, b, c, d] = to.to_be_bytes();
                self.tell(
                    Say::SpiSend,
                    &[(P::Oid, spi)],
                    &[register | 0x80, a, b, c, d],
                );
                self.tell(Say::Spi, &[(P::Oid, spi)], &[0; 5]);
            }
            Goes::Read(spi, register) => {
                let ask = [register, 0, 0, 0, 0];
                self.tell(Say::SpiSend, &[(P::Oid, spi)], &ask);
                self.tell(Say::Spi, &[(P::Oid, spi)], &ask);
            }
            Goes::Start => self.starts_phase(now, &ones, speed),
            Goes::Ask(exec) => self.tell(Say::PhaseAsk, &[(P::Oid, exec)], &[]),
            Goes::Stop(all, apart) => {
                for one in &ones {
                    self.tell(Say::PhaseStop, &[(P::Oid, one.exec)], &[]);
                    self.tell(Say::PhaseGoesBy, &[(P::Oid, one.exec), (P::Enable, 0)], &[]);
                }
                let from = self.at(now + self.ahead()) as u32;
                let interval = self.ticks(apart as f32 * 1e-6);
                for (stepper, high, count) in all.into_iter().filter(|(.., count)| *count > 0) {
                    let oid = (P::Oid, stepper);
                    self.tell(Say::Dir, &[oid, (P::Dir, high.into())], &[]);
                    self.tell(Say::From, &[oid, (P::Clock, from)], &[]);
                    let parts = [
                        oid,
                        (P::Interval, interval),
                        (P::Count, count.into()),
                        (P::Add, 0),
                    ];
                    self.tell(Say::Steps, &parts, &[]);
                }
                for group in self.groups.iter_mut().filter(|group| group.axis < 2) {
                    group.steps.begin();
                }
            }
            Goes::Fails => self.fails(now, BoardFault::Driver),
        }
        has_wires
    }

    /// The motors of X and Y go by currents from here on.
    fn starts_phase(&mut self, now: u64, ones: &[One; 2], speed: f32) {
        let (amp, band, slack) = phase::FIRST;
        let every = phase::every(speed);
        self.tell(Say::PhaseSlack, &[(P::Value, slack)], &[]);
        for one in ones {
            let oid = (P::Oid, one.exec);
            self.tell(Say::PhaseGoesBy, &[oid, (P::Enable, 1)], &[]);
            self.tell(Say::PhaseBand, &[oid, (P::Band, band.to_bits())], &[]);
            // Both ways, all of them: what is there may be of before.
            for (way, wave) in (0..2).flat_map(|way| (1..=WAVES as u32).map(move |w| (way, w))) {
                let parts = [
                    oid,
                    (P::Dir, way),
                    (P::Harm, wave),
                    (P::Mag, 0),
                    (P::Pha, 0),
                ];
                self.tell(Say::PhaseEven, &parts, &[]);
            }
        }
        // The first has the clock for both. So the other one goes first.
        let [first, second] = ones;
        let clock = self.at(now + self.ahead()) as u32;
        self.tell(
            Say::PhaseChain,
            &[(P::Oid, first.exec), (P::NextOid, second.exec)],
            &[],
        );
        self.tell(
            Say::PhaseChain,
            &[(P::Oid, second.exec), (P::NextOid, 0)],
            &[],
        );
        for (one, runs) in [(second, 0), (first, 1)] {
            let parts = [
                (P::Oid, one.exec),
                (P::Interval, every),
                (P::PhaseIndex, 0),
                (P::PhaseAdvance, 0),
                (P::Amp, amp),
                // As its drivers have it: the first coil gets the cosine.
                (P::Swap, 0),
                (P::StartClock, clock),
                (P::RunsTimer, runs),
                (P::MsCnt, one.round().into()),
            ];
            self.tell(Say::PhaseStart, &parts, &[]);
        }
    }

    /// A driver has answered while nobody else speaks to it.
    fn phase_hears(&mut self, now: u64, oid: u32, bytes: &[u8]) -> bool {
        let phase = self.program.as_mut().and_then(|p| p.phase.as_mut());
        let Some(phase) = phase.filter(|phase| phase.has_wires()) else {
            return false;
        };
        let is_mine = phase.ones.iter().any(|one| one.spi == oid);
        if let [_, a, b, c, d] = *bytes
            && phase.hear(oid, u32::from_be_bytes([a, b, c, d])).is_err()
        {
            // Nobody knows where the motor is.
            self.fails(now, BoardFault::Driver);
        }
        is_mine
    }

    fn moves_by_currents(&self) -> bool {
        let phase = self.program.as_ref().and_then(|p| p.phase.as_ref());
        phase.is_some_and(Phase::moves)
    }

    /// What is to be done about phase stepping, from [`Controller::phased`](hs_cnc::Controller::phased).
    pub(crate) fn set_phase(&mut self, want: Option<Phased>) {
        if let Some(phase) = self.program.as_mut().and_then(|p| p.phase.as_mut()) {
            phase.set(want);
        }
    }

    /// Whether X and Y go by currents, if it can do that.
    pub(crate) fn is_phased(&self) -> Option<bool> {
        let program = self.program.as_ref().filter(|_| self.step == Step::Ready)?;
        Some(program.phase.as_ref()?.is_on())
    }

    /// From when to when is listened to a pass, if that has begun here.
    pub(crate) fn listens(&self, pass: &Pass) -> Option<[u64; 2]> {
        self.program.as_ref()?.phase.as_ref()?.listens(pass)
    }

    /// The first two motors go there next. Whether they go by currents, and not by steps.
    fn goes_by_currents(&mut self, at: u64, end: u64, fine: &Fine) -> bool {
        let clocks = [self.at(at), self.at(end)];
        let Some(program) = &mut self.program else {
            return false;
        };
        let Some(phase) = program.phase.as_mut().filter(|phase| phase.takes()) else {
            return false;
        };
        let (Some(form), line) = (&program.says[Say::PhaseGo as usize], &mut self.line) else {
            return true;
        };
        let mut full = false;
        let moved = phase.moves();
        phase.goes(
            clocks,
            program.speed,
            fine,
            &mut |exec, (from, ticks, all)| {
                let [place, speed, half] = all.map(f32::to_bits);
                let parts = [
                    (P::Oid, exec),
                    (P::StartClock, from as u32),
                    (P::Duration, ticks),
                    (P::Position, place),
                    (P::Speed, speed),
                    (P::HalfAccel, half),
                    (P::Anew, 0),
                ];
                if let Some(text) = text(form, &parts, &[]).done() {
                    full |= !line.say(text);
                }
            },
        );
        let sweeps = match !moved && phase.moves() {
            true => phase.sets_off(at),
            false => None,
        };
        if full {
            self.fault = Some(BoardFault::Late);
        }
        if let Some((exec, pass, [from, to])) = sweeps {
            let from = self.at(from);
            let every = (self.at(to) - from) / 1024;
            let whole = |value: f32| libm::roundf(value) as i32;
            let [[much, begins], [much_to, ends]] = [pass.from, pass.to].map(|w| w.map(whole));
            let parts = [
                (P::Oid, exec),
                (P::Active, 1),
                (P::Harm, pass.wave.into()),
                (P::StartClock, from as u32),
                (P::Dur, every as u32),
                (P::PhaStart, begins as u32),
                (P::PhaDiff, (ends - begins) as u32),
                (P::MagStart, much as u32),
                (P::MagDiff, (much_to - much) as u32),
            ];
            self.tell(Say::PhaseSweep, &parts, &[]);
        }
        true
    }

    fn see_to_drivers(&mut self, now: u64) {
        let Some(program) = &mut self.program else {
            return;
        };
        let count = program.drivers.len();
        for _ in 0..count {
            let driver = &mut program.drivers[self.turn];
            let ask = match driver.say(now) {
                Err(()) => {
                    // It has been asked again and again, and a board says each time that it has
                    // heard that. If it does not, it is not the driver that is gone.
                    let fault = match now.saturating_sub(self.heard) > MUTE {
                        true => BoardFault::Lost,
                        false => BoardFault::Driver,
                    };
                    return self.fails(now, fault);
                }
                Ok(ask) => ask,
            };
            let (oid, chain) = (driver.oid, driver.chain);
            match ask {
                None if driver.is_asked() => return,
                // It has nothing to say.
                None => self.turn = (self.turn + 1) % count,
                Some(Ask::Uart(bytes, len, back)) => {
                    let turns = !driver.select.is_empty();
                    if turns && program.selected.replace(self.turn) != Some(self.turn) {
                        for (switch, high) in driver.select.clone() {
                            let parts = [(P::Oid, switch), (P::Value, high.into())];
                            self.tell(Say::Set, &parts, &[]);
                        }
                    }
                    let parts = [(P::Oid, oid), (P::Read, back.into())];
                    return self.tell(Say::Uart, &parts, &bytes[..len]);
                }
                Some(Ask::Short(bytes)) => {
                    // What comes back is about what was said before that.
                    self.tell(Say::SpiSend, &[(P::Oid, oid)], &bytes);
                    return self.tell(Say::Spi, &[(P::Oid, oid)], &bytes);
                }
                Some(Ask::Spi(first, second)) => {
                    // The first five go through to the last of them.
                    let mut bytes = [0; 40];
                    let at = 5 * usize::from(chain[0] - chain[1]);
                    let len = 5 * usize::from(chain[0]);
                    bytes[at..at + 5].copy_from_slice(&first);
                    self.tell(Say::SpiSend, &[(P::Oid, oid)], &bytes[..len]);
                    bytes[at..at + 5].copy_from_slice(&second);
                    return self.tell(Say::Spi, &[(P::Oid, oid)], &bytes[..len]);
                }
            }
        }
    }

    /// Has a load cell measure while the machine goes to feel something, and asks how far it is.
    fn see_to_cell(&mut self, now: u64) {
        // Also before it goes anywhere: it does not until it is known how the cell stands at rest.
        let arms = self.arms.and_then(|arms| self.armed_by(arms));
        let feels = arms.is_some_and(|(_, weighs)| weighs);
        let wanted = (self.near || feels) && self.step == Step::Ready;
        let is_waited_for = self.waits_for_mmu();
        let warm = self.warm;
        // They have their turns.
        let is_ready = self.step == Step::Ready;
        let Some(program) = &mut self.program else {
            return;
        };
        let count = usize::from(program.cell.is_some()) + program.balances.len();
        self.weighed = (self.weighed + 1) % count.max(1);
        let mut all = program.cell.iter_mut().chain(&mut program.balances);
        let Some(cell) = all.nth(self.weighed) else {
            return;
        };
        let is_felt = cell.oids[1] != u32::MAX;
        if wanted && is_felt && cell.is_lost(now) {
            return self.fails(now, BoardFault::Cell);
        }
        if is_ready && !(wanted && is_felt) && cell.is_lost(now) {
            // Nothing goes by it now. It may come back.
            cell.forget();
            let off = cell.chip().map(|which| (CELLS[which][2], cell.oids[0]));
            if let Some((weigh, oid)) = off {
                self.tell(weigh, &[(P::Oid, oid), (P::Rest, 0)], &[]);
            }
            return;
        }
        cell.warm = warm;
        if cell.chip() == Some(4) {
            let Some(head) = &program.head else { return };
            cell.pace = Some(head.pace);
        }
        let (oid, wires, hertz) = (cell.oids[0], cell.oids[3], cell.hertz());
        let (weigh, ask, looks) = match cell.chip() {
            Some(which) => {
                let [_, _, weigh, ask] = CELLS[which];
                (weigh, ask, cell::LOOKS)
            }
            // Twice in the time that one takes: Klipper's.
            None => (Say::Coil, Say::AskCoil, 2.0),
        };
        let gain = cell.gain();
        if is_waited_for {
            cell.lets_go();
        }
        if let Some((on, both)) = cell.turns(now, wanted && is_felt, is_ready) {
            let rest = match on {
                true => self.ticks(1.0 / (looks * hertz)),
                false => 0,
            };
            let parts = |enable: bool| {
                [
                    (P::Oid, oid),
                    (P::Enable, enable.into()),
                    (P::FirstGain, gain),
                    (P::SecondGain, cell::SECOND),
                    (P::Duty, cell::DUTY),
                ]
            };
            // Only these chips have two channels to change between.
            if !both && weigh == Say::Weigh {
                self.tell(Say::Both, &parts(false), &[]);
            }
            let parts_of = [
                (P::Oid, oid),
                (P::Rest, rest),
                (P::Gain, gain),
                (P::Enable, on.into()),
            ];
            self.tell(weigh, &parts_of, &[]);
            if both {
                self.tell(Say::Both, &parts(true), &[]);
            }
        } else if (cell.is_wanted(now) || is_ready && cell.chip().is_some())
            && let Some(tells) = cell.tells(now)
        {
            match tells {
                Asks::Set(set) => self.tell(Say::PairSend, &[(P::Oid, wires)], &set),
                Asks::Ask(register) => {
                    let parts = [(P::Oid, wires), (P::ReadLen, 2)];
                    self.tell(Say::PairSend, &parts, &[register]);
                }
                Asks::Say(says, answers) => {
                    let say = if answers { Say::Spi } else { Say::SpiSend };
                    self.tell(say, &[(P::Oid, wires)], &says);
                }
            }
        } else if cell.asks(now) {
            self.tell(ask, &[(P::Oid, oid)], &[]);
        }
    }

    /// The first of what it weighs with, or what feels the bed, that this is true of.
    fn cell_by(&mut self, is: impl Fn(&cell::Cell) -> bool) -> Option<&mut cell::Cell> {
        let program = self.program.as_mut()?;
        let mut all = program.cell.iter_mut().chain(&mut program.balances);
        all.find(|cell| is(cell))
    }

    /// What its load cells have said of late, by which of the machine's they are.
    pub(crate) fn weights(&self) -> impl Iterator<Item = (u8, Weight)> {
        let program = self.program.iter();
        let all = program.flat_map(|p| p.cell.iter().chain(&p.balances));
        all.filter_map(|cell| Some((cell.number()?, cell.weight()?)))
    }

    /// Finds out something that only it can say, or does it. Whether it can.
    pub(crate) fn wants(&mut self, want: Want) -> bool {
        self.chore = None;
        let Some(program) = self.program.as_mut().filter(|_| self.step == Step::Ready) else {
            return false;
        };
        let mut chore = Chore::new(want);
        match want {
            Want::Weigh(which, count, seconds) => {
                let cell = self.cell_by(|cell| cell.number() == Some(which));
                return cell.map(|cell| cell.gather(count, seconds)).is_some();
            }
            Want::Tap(_) => return self.armed_by(TOUCHES).is_some(),
            Want::Register(motor, register) => {
                let mut drivers = program.drivers.iter_mut();
                let driver = drivers.find(|driver| driver.motor == motor);
                return driver.map(|driver| driver.reads(register)).is_some();
            }
            Want::Written(motor, i) => {
                let mut drivers = program.drivers.iter();
                let Some(driver) = drivers.find(|driver| driver.motor == motor) else {
                    return false;
                };
                let written = driver.written(usize::from(i));
                chore.got = Some(written.map_or(Got::Nothing, |(at, is)| Got::Holds(at, is)));
            }
            Want::Share(button) => {
                let at = (FIRST_SWITCHES + MORE_MOTORS) as u8 + button;
                let mut all = program.ladders.iter();
                let ladder = all.find(|ladder| ladder.all.iter().any(|(is, _)| *is == at));
                let Some(share) = ladder.and_then(|ladder| ladder.share) else {
                    return false;
                };
                chore.got = Some(Got::Is(share));
            }
            Want::Pot(which, to) => {
                let Some((_, oid)) = program.pots.iter().find(|(is, _)| *is == which).copied()
                else {
                    return false;
                };
                self.write_pair(oid, &[to]);
                chore.got = Some(Got::Yes);
            }
            Want::Effector(to) => {
                if program.effector.is_none() {
                    return false;
                }
                let (turns, over) = match to {
                    Some(to) => chore::bits(&[105, to, 255 - to]),
                    None => chore::bits(&[131, 131]),
                };
                (chore.turns, chore.at) = (turns, over);
            }
            Want::Mmu(_) | Want::MmuEnds(_) => {
                if !program.behind.as_ref().is_some_and(|it| it.mmu.is_some()) {
                    return false;
                }
            }
            Want::Coil(_) | Want::Nozzle(_) => {
                if !program.behind.as_ref().is_some_and(Behind::has) {
                    return false;
                }
            }
            Want::Current => {
                let mut all = program.cell.iter();
                if !all.any(|cell| matches!(cell.is, Is::Coil(_))) {
                    return false;
                }
            }
            Want::Shakes(which, _) | Want::Shaker(which, ..) => {
                let Some(shakes) = program.shakes.iter_mut().find(|it| it.which == which) else {
                    return false;
                };
                if matches!(want, Want::Shakes(..)) {
                    shakes.begin();
                    shakes.wanted = true;
                }
            }
            Want::Turned(motor) => {
                let mut drivers = program.drivers.iter_mut();
                let Some(driver) = drivers.find(|driver| driver.motor == motor) else {
                    return false;
                };
                driver.measure();
            }
            Want::Angle(which, _) | Want::Angler(which, ..) => {
                let Some(sensor) = program.angles.iter_mut().find(|it| it.which == which) else {
                    return false;
                };
                let ops = &mut chore.asking.ops;
                if !core::mem::replace(&mut sensor.begun, true) {
                    *ops = sensor.begins();
                }
                match want {
                    Want::Angler(_, at, None) => ops.push_back(Op::Read(at)),
                    Want::Angler(_, at, Some(to)) => {
                        ops.push_back(Op::Write(at, to));
                        if sensor.kind == crate::angle::TLE5012B {
                            ops.push_back(Op::Check(at, to));
                        }
                    }
                    _ => {
                        ops.push_back(Op::Angle);
                        if sensor.kind == crate::angle::TLE5012B {
                            ops.push_back(Op::Warm);
                        }
                    }
                }
            }
        }
        self.chore = Some(Box::new(chore));
        true
    }

    /// What came of it, once that is known.
    pub(crate) fn got(&mut self, want: Want) -> Option<Got> {
        match want {
            Want::Weigh(which, ..) => {
                let cell = self.cell_by(|cell| cell.number() == Some(which));
                Some(Got::Weighed(cell?.gathered()?))
            }
            Want::Tap(_) => {
                let (i, _) = self.armed_by(TOUCHES)?;
                let switch = &self.program.as_ref()?.switches[i];
                (self.armed && self.arms == Some(TOUCHES) && switch.high == Some(true))
                    .then_some(Got::Yes)
            }
            Want::Register(motor, _) => {
                let mut drivers = self.program.as_ref()?.drivers.iter();
                let (at, is) = drivers.find(|driver| driver.motor == motor)?.read()?;
                Some(Got::Holds(at, is))
            }
            Want::Turned(motor) => {
                let (program, chore) = (self.program.as_mut()?, self.chore.as_mut()?);
                let mut drivers = program.drivers.iter_mut();
                let driver = drivers.find(|driver| driver.motor == motor)?;
                let Some((at, of)) = driver.round().ok()? else {
                    return Some(Got::Nothing);
                };
                // It may not have got there yet.
                if chore.was.replace(at) != Some(at) {
                    driver.measure();
                    return None;
                }
                Some(Got::Turned(at, of))
            }
            _ => self.chore.as_ref()?.got,
        }
    }

    /// Nobody wants to know that any more.
    pub(crate) fn rests(&mut self) {
        if let Some(chore) = self.chore.take()
            && let Want::Shakes(which, _) = chore.want
        {
            let mut shakes = self.program.iter_mut().flat_map(|p| &mut p.shakes);
            if let Some(shakes) = shakes.find(|it| it.which == which) {
                shakes.wanted = false;
            }
        }
    }

    /// Tells something that it speaks to by two wires.
    fn write_pair(&mut self, oid: u32, bytes: &[u8]) {
        let program = self.program.as_ref();
        let is_new = program.is_some_and(|p| p.says[Say::PairSend as usize].is_some());
        let say = if is_new {
            Say::PairSend
        } else {
            Say::OldPairSend
        };
        self.tell(say, &[(P::Oid, oid)], bytes);
    }

    /// Goes on with what somebody wants.
    fn see_to_chore(&mut self, now: u64) {
        let Some(mut chore) = self.chore.take() else {
            return;
        };
        if chore.got.is_none() && !chore.is_late(now) {
            self.does(now, &mut chore);
        } else if chore.is_late(now) {
            // Nobody answers.
            chore.got.get_or_insert(Got::Nothing);
        }
        self.chore = Some(chore);
    }

    fn does(&mut self, now: u64, chore: &mut Chore) {
        if chore.asks.is_some() || self.line.room() <= SPARE {
            return;
        }
        let Some(program) = &mut self.program else {
            return;
        };
        match (chore.want, chore.step) {
            (Want::Effector(_), 0) => {
                let from = now + chore::EARLY;
                chore.turns.iter_mut().for_each(|(at, _)| *at += from);
                (chore.at, chore.step) = (chore.at + from, 1);
            }
            (Want::Effector(_), _) => {
                let Some((oid, inverted)) = program.effector else {
                    return;
                };
                if chore.turns.is_empty() {
                    chore.got = (now > chore.at).then_some(Got::Yes);
                    return;
                }
                let (at, high) = chore.turns.remove(0);
                let parts = [
                    (P::Oid, oid),
                    (P::Clock, self.at(at) as u32),
                    (P::On, u32::from(high != inverted)),
                ];
                self.tell(Say::Power, &parts, &[]);
            }
            (Want::Mmu(_) | Want::MmuEnds(_), step) => {
                let behind = program.behind.as_mut();
                let Some(mmu) = behind.and_then(|it| it.mmu.as_mut()) else {
                    return;
                };
                if step == 0 {
                    (chore.at, chore.step) = (now, 1);
                }
                let is_done = match chore.want {
                    Want::Mmu(what) if step == 0 => !mmu.wants(what),
                    Want::MmuEnds(seconds) => {
                        let is_late = now.saturating_sub(chore.at) as f32 * 1e-6 > seconds;
                        mmu.rests() || is_late
                    }
                    _ => mmu.has_heard(),
                };
                chore.got = is_done.then_some(Got::Mmu(mmu.is));
            }
            (Want::Coil(seconds), step) => {
                let Some(behind) = &mut program.behind else {
                    return;
                };
                if step == 0 {
                    behind.listen(now + (seconds.clamp(0.0, 60.0) * 1e6) as u64);
                    chore.step = 1;
                }
                chore.got = match behind.hears() {
                    _ if !behind.listens() => Some(Got::Nothing),
                    (0, _) => None,
                    _ => Some(Got::Yes),
                };
            }
            (Want::Nozzle(seconds), step) => {
                let Some(behind) = &mut program.behind else {
                    return;
                };
                if step == 0 {
                    (chore.at, chore.step) = (now, 1);
                }
                let is_whole = behind.listens() && behind.hears().1;
                if is_whole && now.saturating_sub(chore.at) as f32 * 1e-6 < seconds {
                    return;
                }
                let (samples, every, from) = behind.take_heard();
                chore.got = Some(match is_whole && every > 0.0 {
                    true => {
                        self.coil = Some(samples);
                        Got::Heard(every, chore.at.saturating_sub(from) as f32 * 1e-6)
                    }
                    false => Got::Nothing,
                });
            }
            // As Klipper has it: it measures by itself for a tenth of a second how hard is best.
            (Want::Current, step) => {
                let Some(cell) = &mut program.cell else {
                    return;
                };
                cell.wanted = now;
                let oid = cell.oids[3];
                if cell.is_new() || cell.on.is_none() {
                    chore.at = now;
                    return;
                }
                const LONG: u64 = 100_000;
                if now.saturating_sub(chore.at) < LONG {
                    return;
                }
                (chore.at, chore.step) = (now, step + 1);
                match step {
                    0 => self.write_pair(oid, &[0x1a, 0x02, 0x01]),
                    _ => {
                        chore.asks = Some(Asked { oid, is_pair: true });
                        let parts = [(P::Oid, oid), (P::ReadLen, 2)];
                        self.tell(Say::PairSend, &parts, &[0x1e]);
                    }
                }
            }
            (Want::Shakes(which, seconds), step) => {
                let mut all = program.shakes.iter_mut();
                let Some(shakes) = all.find(|it| it.which == which) else {
                    return;
                };
                shakes.wanted = true;
                let samples = shakes.samples.drain(..).flatten();
                samples.for_each(|sample| chore.shook.add(sample));
                if step == 0 {
                    // It counts from its first.
                    (chore.at, chore.step) = (now, u8::from(shakes.says(now)));
                    chore.shook = Default::default();
                } else if now.saturating_sub(chore.at) as f32 * 1e-6 >= seconds {
                    shakes.wanted = false;
                    chore.got = Some(Got::Shook(chore.shook.shook()));
                }
            }
            (Want::Shaker(which, at, to), step) => {
                let mut all = program.shakes.iter();
                let Some(shakes) = all.find(|it| it.which == which) else {
                    return;
                };
                let (oid, is_pair) = (shakes.oids[1], shakes.is_pair);
                chore.step = step + 1;
                if let (Some(to), 0) = (to, step) {
                    return match is_pair {
                        true => self.write_pair(oid, &[at, to]),
                        false => self.tell(Say::SpiSend, &[(P::Oid, oid)], &[at, to]),
                    };
                }
                (chore.at, chore.asks) = (now, Some(Asked { oid, is_pair }));
                self.asks_shaker(oid, is_pair, at);
            }
            (Want::Angle(which, _) | Want::Angler(which, ..), _) => {
                let mut all = program.angles.iter();
                let Some(sensor) = all.find(|it| it.which == which) else {
                    return;
                };
                let ops = &mut chore.asking.ops;
                if ops.front() == Some(&Op::Angle) {
                    let since = *chore.since.get_or_insert(now);
                    let Want::Angle(_, seconds) = chore.want else {
                        return;
                    };
                    if now.saturating_sub(since) as f32 * 1e-6 >= seconds {
                        ops.pop_front();
                    }
                }
                let Some(op) = ops.front().copied() else {
                    chore.got = Some(match chore.want {
                        Want::Angle(..) => Got::Angles(chore.asking.angles()),
                        _ => Got::Word(chore.asking.word),
                    });
                    return;
                };
                let (bytes, len, answers) = sensor.sends(op);
                let (oid, before) = (sensor.oid, sensor.before(op));
                chore.at = now;
                if answers {
                    chore.asks = Some(Asked {
                        oid,
                        is_pair: false,
                    });
                } else {
                    ops.pop_front();
                }
                if let Some(before) = before {
                    self.tell(Say::SpiSend, &[(P::Oid, oid)], before);
                }
                let say = if answers { Say::Spi } else { Say::SpiSend };
                self.tell(say, &[(P::Oid, oid)], &bytes[..len]);
            }
            _ => {}
        }
    }

    /// Somebody has answered what was asked for that. Whether it was so.
    fn is_answer(&mut self, oid: u32, is_pair: bool, bytes: &[u8]) -> bool {
        let Some(mut chore) = self.chore.take() else {
            return false;
        };
        let is_it = chore.asks == Some(Asked { oid, is_pair }) && !bytes.is_empty();
        if is_it {
            chore.asks = None;
            if let Want::Angle(which, _) | Want::Angler(which, ..) = chore.want {
                let mut all = self.program.iter().flat_map(|program| &program.angles);
                let sensor = all.find(|it| it.which == which);
                if !sensor.is_some_and(|sensor| chore.asking.hears(sensor, bytes)) {
                    chore.got = Some(Got::Nothing);
                }
                self.chore = Some(chore);
                return true;
            }
            chore.got = Some(match (chore.want, bytes) {
                (Want::Current, [high, low, ..]) => {
                    // It goes on as before.
                    self.write_pair(oid, &[0x1a, 0x16, 0x01]);
                    let is = u16::from_be_bytes([*high, *low]);
                    Got::Is(f32::from(is >> 6 & 0x1f))
                }
                (Want::Shaker(_, at, _), [is, ..]) if is_pair => Got::Holds(at, (*is).into()),
                (Want::Shaker(_, at, _), [_, is, ..]) => Got::Holds(at, (*is).into()),
                _ => Got::Nothing,
            });
        }
        self.chore = Some(chore);
        is_it
    }

    /// Which of its switches stops the motors if this is looked for, and whether that is what a chip
    /// reads.
    fn armed_by(&self, arms: u8) -> Option<(usize, bool)> {
        let switches = &self.program.as_ref()?.switches;
        let touches = matches!(arms, TOUCHES | TAPS | SIDES);
        let is = |switch: &Switch| match touches {
            true => switch.weighs,
            false => switch.at == arms,
        };
        let i = switches.iter().position(is)?;
        Some((i, switches[i].weighs))
    }

    /// How warm its coil is, and by how much less fast that is to swing in a second as the nozzle
    /// touches, in Hz.
    pub(crate) fn set_coil(&mut self, warm: Option<f32>, heeds: Heeds) {
        (self.warm, self.taps, self.press) = (warm, heeds.taps, heeds.press);
    }

    /// The sensor that says how warm its coil is.
    pub(crate) fn warms(&self) -> Option<u8> {
        match &self.program.as_ref()?.cell.as_ref()?.is {
            Is::Coil(coil) => Some(coil.drift.as_ref()?.sensor),
            Is::Load(_) => None,
        }
    }

    /// The next that what feels the bed has said, if it has that, for `Inputs::weighs`.
    pub(crate) fn weighs(&mut self, now: u64) -> Option<Weighed> {
        let cell = self.program.as_mut()?.cell.as_mut()?;
        let (clock, [is, height]) = cell.next()?;
        let ago = now as f64 * 1e-6 - self.clock.when(clock as u64);
        Some(Weighed {
            is,
            height,
            ago: ago as f32,
        })
    }

    /// Finds out where in a round of their magnets the motors of X, Y and Z stand.
    pub(crate) fn measure(&mut self) {
        let drivers = self.program.iter_mut().flat_map(|p| &mut p.drivers);
        drivers
            .filter(|it| it.motor < 3)
            .for_each(|it| it.measure());
    }

    /// Whether all of that is known now, and what it is: see [`Driver::round`](crate::driver::Driver::round).
    pub(crate) fn rounds(&self, out: &mut hs_cnc::Rounds) -> bool {
        let drivers = self.program.iter().flat_map(|p| &p.drivers);
        for driver in drivers.filter(|it| it.motor < 3) {
            match driver.round() {
                Ok(round) => out[usize::from(driver.motor)] = round,
                Err(()) => return false,
            }
        }
        true
    }

    /// How many seconds ago what the load cell says has jumped, if it has, and what is on its other channel.
    pub(crate) fn jumped(&mut self, now: u64) -> Option<f32> {
        let clock = self.program.as_mut()?.cell.as_mut()?.jumped()?;
        Some((now as f64 * 1e-6 - self.clock.when(clock as u64)) as f32)
    }

    /// What the other channel of its load cell's chip says, and whether that means that there is filament.
    pub(crate) fn hall(&self) -> Option<(i32, Option<bool>)> {
        program_cell(&self.program)?.hall()
    }

    /// Has an accelerometer begin to measure, or end.
    fn see_to_shakes(&mut self, now: u64) {
        let is_late = self.line.room() < SPARE;
        let Some(program) = self.program.as_mut().filter(|_| !is_late) else {
            return;
        };
        if let Some(head) = &mut program.head {
            let mut all = program.shakes.iter();
            head.shakes = all.any(|it| it.kind == crate::shakes::IN_HEAD && it.is_wanted());
        }
        let mut all = program.shakes.iter_mut();
        let Some(shakes) = all.find(|shakes| shakes.is_due(now)) else {
            return;
        };
        let next = shakes.next(now);
        let ([oid, wires], is_pair) = (shakes.oids, shakes.is_pair);
        let (on, rest, asks) = (shakes.is_on, shakes.rests(), shakes.asks());
        match next {
            Some(Next::Set(at, to)) if is_pair => {
                let sends = [Say::PairSend, Say::OldPairSend];
                let has = |say: &Say| {
                    let program = self.program.as_ref();
                    program.is_some_and(|p| p.says[*say as usize].is_some())
                };
                if let Some(say) = sends.into_iter().find(has) {
                    self.tell(say, &[(P::Oid, wires)], &[at, to]);
                }
            }
            Some(Next::Set(at, to) | Next::Four(at, to)) if !is_pair => {
                self.tell(Say::SpiSend, &[(P::Oid, wires)], &[at, to]);
            }
            Some(Next::Who(at)) => self.asks_shaker(wires, is_pair, at),
            Some(Next::Ask) => {
                // What a Klipper of before 2024 wants to know as well.
                let clock = self.at(now + self.ahead()) as u32;
                let rest = if on { self.ticks(rest) } else { 0 };
                // As much of a tick as has room for how late it is asked in a byte.
                let shift = (0..24).find(|shift| rest >> shift < 255);
                let parts = [
                    (P::Shift, shift.unwrap_or(0)),
                    (P::Oid, oid),
                    (P::Clock, if on { clock } else { 0 }),
                    (P::Rest, rest),
                    (P::Enable, on.into()),
                ];
                self.tell(asks, &parts, &[]);
            }
            _ => {}
        }
    }

    /// Asks an accelerometer what is in a register.
    fn asks_shaker(&mut self, wires: u32, is_pair: bool, at: u8) {
        if is_pair {
            let now = self.program.as_ref();
            let now = now.is_some_and(|p| p.says[Say::PairSend as usize].is_some());
            let say = if now { Say::PairSend } else { Say::OldPairRead };
            self.tell(say, &[(P::Oid, wires), (P::ReadLen, 1)], &[at]);
        } else {
            self.tell(Say::Spi, &[(P::Oid, wires)], &[at | 0x80, 0]);
        }
    }

    /// Has this accelerometer measure, or none. Whether there is one.
    pub(crate) fn set_shakes(&mut self, chip: Option<u8>) -> bool {
        let program = self.program.as_mut().filter(|_| self.step == Step::Ready);
        let mut any = false;
        for shakes in program.into_iter().flat_map(|program| &mut program.shakes) {
            let wanted = chip == Some(shakes.which);
            any |= wanted;
            if wanted && !shakes.wanted {
                shakes.begin();
            }
            shakes.wanted = wanted;
        }
        any
    }

    /// What it can record, as bits: `hs_cnc::TAPES`.
    pub(crate) fn tapes(&self) -> u16 {
        let shakes = self.program.iter().flat_map(|program| &program.shakes);
        shakes.fold(0, |all, shakes| all | 1 << shakes.which)
    }

    /// Records what these say, and nothing of the others.
    pub(crate) fn record(&mut self, tapes: u16, tell: &mut dyn FnMut(u8, hs_cnc::Taped)) {
        let is_ready = self.step == Step::Ready;
        let Some(program) = self.program.as_mut() else {
            return;
        };
        for shakes in &mut program.shakes {
            let which = shakes.which;
            // One that is recorded goes on being so if its board starts anew.
            let on = tapes >> which & 1 != 0 && (is_ready || shakes.is_recorded());
            shakes.record(on, |taped| tell(which, taped));
        }
    }

    /// The one of its accelerometers that measures.
    pub(crate) fn shakes(&mut self) -> Option<&mut crate::shakes::Shakes> {
        let program = self.program.as_mut()?;
        program.shakes.iter_mut().find(|shakes| shakes.wanted)
    }

    fn see_to_lights(&mut self, now: u64) {
        if self.line.room() < SPARE {
            return;
        }
        // Chips with more pins are told as little at a time.
        let mut chips = self.program.iter_mut().flat_map(|p| &mut p.expanders);
        let news = chips.find_map(|chip| Some((chip.oid, chip.next()?)));
        if let Some((oid, (bytes, len))) = news {
            let parts = [(P::Oid, oid), (P::ReadLen, 0)];
            return self.tell(self.sends_pair(), &parts, &bytes[..len]);
        }
        let mut all = self.program.iter_mut().flat_map(|p| &mut p.lights);
        let found = all.find_map(|lights| {
            let tell = lights.next(now)?;
            let mut bytes = [0; 20];
            let mut take = |from: &[u8]| {
                bytes[..from.len()].copy_from_slice(from);
                from.len()
            };
            let len = match tell {
                Tell::Show => 0,
                Tell::Colours(from, to) | Tell::Dots(from, to) => take(&lights.all[from..to]),
                Tell::Chip(says) => take(&says),
            };
            Some((lights.oid, tell, bytes, len))
        });
        let Some((oid, tell, bytes, len)) = found else {
            return;
        };
        let (say, position) = match tell {
            Tell::Colours(from, _) => (Say::Lights, from as u32),
            Tell::Show => (Say::ShowLights, 0),
            Tell::Dots(..) => (Say::SpiSend, 0),
            Tell::Chip(_) => (self.sends_pair(), 0),
        };
        let parts = [(P::Oid, oid), (P::Position, position), (P::ReadLen, 0)];
        self.tell(say, &parts, &bytes[..len]);
    }

    /// How something is said by two wires.
    fn sends_pair(&self) -> Say {
        let program = self.program.as_ref();
        match program.is_some_and(|p| p.says[Say::PairSend as usize].is_some()) {
            true => Say::PairSend,
            false => Say::OldPairSend,
        }
    }

    /// Tells the lights in one of its chains a colour.
    pub fn set_light(&mut self, colour: &Colour) {
        if self.program.is_none() {
            // What it was told first is the first to go.
            if self.is_early == self.early.len() {
                self.early.rotate_left(1);
                self.is_early -= 1;
            }
            self.early[self.is_early] = *colour;
            self.is_early += 1;
        }
        let all = self.program.iter_mut().flat_map(|p| &mut p.lights);
        for lights in all.filter(|lights| lights.which == colour.thing) {
            lights.set(colour);
        }
    }

    /// Tells what drives a motor what a job says, if that is here.
    pub fn set_drive(&mut self, drive: &Drive) {
        let drivers = self.program.iter_mut().flat_map(|p| &mut p.drivers);
        for driver in drivers.filter(|driver| driver.motor == drive.motor) {
            driver.change(drive.says);
        }
    }

    /// Says which of X, Y and Z is looked for by what its motor feels, if any is.
    pub fn set_arms(&mut self, arms: Option<u8>) {
        let stalls = |i: u8| {
            let by = self.armed_by(i).map(|(i, _)| i);
            let mut switches = self.program.iter().flat_map(|p| &p.switches);
            by.and_then(|i| switches.nth(i)).is_some_and(|s| s.stops)
        };
        let crash = self.program.as_ref().is_some_and(|p| p.crash);
        let there = |i: u8| if i == CRASHES { crash } else { stalls(i) };
        let arms = arms.filter(|i| self.step == Step::Ready && there(*i));
        if arms == self.arms {
            return;
        }
        let before = core::mem::replace(&mut self.arms, arms);
        if core::mem::take(&mut self.armed) {
            self.disarm(before);
        }
        // How it stands at rest shows once nothing moves any more.
        let (still, speed) = (self.at(self.moves_until), self.clock.speed());
        let weighs = arms.and_then(|arms| self.armed_by(arms));
        if weighs.is_some_and(|(_, weighs)| weighs)
            && let Some(cell) = self.program.as_mut().and_then(|p| p.cell.as_mut())
        {
            cell.rests(still, speed);
        }
        let Some(program) = &mut self.program else {
            return;
        };
        for (which, list) in [(before, List::Rest), (arms, List::Feel)] {
            let crash = which == Some(CRASHES);
            let list = if crash && list == List::Feel {
                List::Crash
            } else {
                list
            };
            for switch in &program.switches {
                if (which == Some(switch.at) || crash && switch.at < 2)
                    && let Some(driver) = switch.feels
                {
                    program.drivers[usize::from(driver)].tell(list);
                }
            }
        }
        if arms.is_none() {
            // Those that stopped by themselves go on from here.
            for group in &mut self.groups {
                if core::mem::take(&mut group.out) {
                    group.steps.begin();
                }
            }
        }
    }

    /// Nobody looks for that end any more, whether it was found or not. The board keeps in mind
    /// which motors are to stop then, and would not take them for another end as well.
    fn disarm(&mut self, before: Option<u8>) {
        if before == Some(CRASHES) {
            if let Some(both) = self.both() {
                for [looks, _] in both.map(|(_, oids)| oids) {
                    let parts = [(P::Oid, looks), (P::Sync, both[0].1[1])];
                    self.tell(Say::Watch, &parts, &[]);
                }
                let parts = [(P::Oid, both[0].1[1]), (P::Expired, 255)];
                self.tell(Say::Sync, &parts, &[]);
            }
            return;
        }
        let switches = self.program.as_ref().map(|p| &p.switches);
        let by = before.and_then(|before| self.armed_by(before));
        let (Some((i, weighs)), Some(switches)) = (by, switches) else {
            return;
        };
        let [looks, says] = switches[i].oids;
        // Never to look, and nothing that anybody waits for. All that is not said is nothing.
        let say = if weighs { Say::WatchCell } else { Say::Watch };
        self.tell(say, &[(P::Oid, looks), (P::Sync, says)], &[]);
        let parts = [(P::Oid, says), (P::Expired, 255)];
        self.tell(Say::Sync, &parts, &[]);
    }

    /// Whether what its motors feel is waited for, or no longer, as was asked for.
    pub fn is_armed(&self) -> bool {
        if self.arms.is_some() {
            return self.armed;
        }
        self.program.as_ref().is_none_or(|program| {
            let feels = [List::Feel, List::Crash];
            let told = |driver: &crate::driver::Driver| {
                driver.is_told().is_some_and(|told| !feels.contains(&told))
            };
            program.drivers.iter().all(told)
        })
    }

    /// The switches that X's and Y's motors are, which of all they are and what they are called.
    fn both(&self) -> Option<[(usize, [u32; 2]); 2]> {
        let switches = &self.program.as_ref()?.switches;
        let of = |axis: u8| {
            let i = switches.iter().position(|switch| switch.at == axis)?;
            Some((i, switches[i].oids))
        };
        Some([of(0)?, of(1)?])
    }

    /// Has X and Y stop as soon as one of them is held up.
    fn see_to_crash(&mut self, now: u64) {
        let Some(both) = self.both() else { return };
        let says = both[0].1[1];
        let Some(program) = &mut self.program else {
            return;
        };
        let told = |i: usize| {
            let driver = program.switches[i].feels?;
            program.drivers[usize::from(driver)].is_told()
        };
        if both.iter().any(|(i, _)| told(*i) != Some(List::Crash)) {
            return;
        }
        let mut turn = program.switches[both[0].0].turn;
        let mut ask = [(0, 0, false); 2];
        for ((i, [looks, _]), ask) in both.into_iter().zip(&mut ask) {
            let switch = &mut program.switches[i];
            turn = turn % 200 + 1;
            switch.turn = turn;
            (switch.high, switch.since, switch.asked) = (Some(switch.inverted), 0, None);
            *ask = (looks, u32::from(turn), !switch.inverted);
        }
        let pulls = self.pulled(CRASHES);
        self.stop_on(now, says, |axis| pulls >> axis & 1 != 0);
        for (looks, turn, high) in ask {
            self.look_at(now, [looks, says], turn, high);
        }
        self.armed = true;
    }

    /// For how long one of X's and Y's motors has been held up in the middle of a print, in
    /// seconds, if one is. They have stopped by themselves.
    pub fn crash(&self, now: u64) -> Option<f32> {
        if self.arms != Some(CRASHES) || !self.armed {
            return None;
        }
        let switches = self.program.iter().flat_map(|p| &p.switches);
        let hit = |s: &&crate::program::Switch| s.at < 2 && s.high == Some(!s.inverted);
        let since = switches.filter(hit).map(|switch| switch.since).min()?;
        Some(now.saturating_sub(since) as f32 * 1e-6)
    }

    fn see_to_arms(&mut self, now: u64) {
        let (Some(arms), false) = (self.arms, self.armed) else {
            return;
        };
        if arms == CRASHES {
            return self.see_to_crash(now);
        }
        let taps = if arms == TAPS { self.taps } else { 0.0 };
        let Some((i, _)) = self.armed_by(arms) else {
            return;
        };
        let Some(program) = &mut self.program else {
            return;
        };
        let switch = &mut program.switches[i];
        let driver = switch
            .feels
            .map(|driver| &program.drivers[usize::from(driver)]);
        if driver.is_some_and(|driver| driver.is_told() != Some(List::Feel)) {
            return;
        }
        let cell = program.cell.as_mut().filter(|_| switch.weighs);
        let stops = match cell {
            None => None,
            Some(cell) => match cell.stops(taps, self.press) {
                None => return,
                Some(stops) => Some((cell.oids, stops)),
            },
        };
        let high = !switch.inverted;
        // It is not at its end before it has gone there.
        (switch.high, switch.since) = (Some(!high), 0);
        // What is still to be answered is of before.
        switch.asked = None;
        if let Some(([_, oid, filter, _], stops)) = stops {
            let is = |value: i32| value as u32;
            let sections = &stops.filter.parts;
            for (at, section) in (0..).zip(sections) {
                let [a, b, c, d, e] = section.map(is);
                let parts = [
                    (P::Oid, filter),
                    (P::SectionAt, at),
                    (P::Sos0, a),
                    (P::Sos1, b),
                    (P::Sos2, c),
                    (P::Sos3, d),
                    (P::Sos4, e),
                ];
                self.tell(Say::Section, &parts, &[]);
                let parts = [(P::Oid, filter), (P::SectionAt, at)];
                self.tell(Say::State, &parts, &[]);
            }
            let parts = [
                (P::Oid, filter),
                (P::Offset, is(stops.offset)),
                (P::Scale, is(stops.scale)),
                (P::ScaleBits, stops.bits),
                (P::Auto, stops.anew.into()),
            ];
            self.tell(Say::Scale, &parts, &[]);
            let parts = [
                (P::Oid, filter),
                (P::Uses, sections.len() as u32),
                (P::UsesBits, stops.filter.bits),
            ];
            self.tell(Say::Filter, &parts, &[]);
            let [least, most] = stops.range.map(is);
            let parts = [(P::Oid, oid), (P::RawLeast, least), (P::RawMost, most)];
            self.tell(Say::Range, &parts, &[]);
            let parts = [
                (P::Oid, oid),
                (P::Rule, stops.rule),
                (P::Force, is(stops.force)),
            ];
            self.tell(Say::Trigger, &parts, &[]);
        }
        // Both of these are of what goes down onto the bed.
        let pulls = self.pulled(arms);
        self.watch(now, i, high, |axis| pulls >> axis & 1 != 0);
        self.armed = true;
    }

    /// Says what is to be switched on. It is said again if nothing changes, so that heaters
    /// stay on for as long as somebody is there, and no longer.
    pub fn set(&mut self, now: u64, outputs: &Outputs, holds: bool) {
        self.holds = holds;
        // As Klipper has it: half a second after the last thing that somebody wanted.
        let idles = !outputs.busy && now > self.moves_until + 500_000 && self.moves_until > 0;
        for driver in self.program.iter_mut().flat_map(|p| &mut p.drivers) {
            driver.idles(idles);
        }
        if self.step == Step::Ready {
            self.see_to_power(now, Some(outputs));
        }
    }

    /// Switches the motors on that are to hold, and the others off.
    fn see_to_motors(&mut self, now: u64, may: bool) {
        let count = self.program.as_ref().map_or(0, |p| p.enables.len());
        for i in 0..count {
            let holds = (self.holds || now <= self.moves_until) && may;
            let limp = self.limp;
            let Some(enable) = self.program.as_mut().map(|p| &mut p.enables[i]) else {
                return;
            };
            // One pin may be for several, and is for any of them.
            let holds = holds && enable.motors & !limp != 0;
            if enable.is_on != holds {
                enable.is_on = holds;
                let parts = [
                    (P::Oid, enable.oid),
                    (P::Value, (holds != enable.inverted).into()),
                ];
                self.tell(Say::Set, &parts, &[]);
            }
        }
    }

    fn see_to_power(&mut self, now: u64, wanted: Option<&Outputs>) {
        self.see_to_motors(now, wanted.is_some());
        if let Some(behind) = self.program.as_mut().and_then(|p| p.behind.as_mut()) {
            for i in 0..behind.jobs.len() {
                let (does, place, inverted) = behind.jobs[i];
                let crate::behind::Place::Out(at) = place else {
                    continue;
                };
                let value = match (does, wanted) {
                    (_, None) => 0.0,
                    (Does::Heats(_), Some(wanted)) => wanted.bed,
                    (does, Some(wanted)) => {
                        let share = share_of(does, wanted);
                        if inverted { 1.0 - share } else { share }
                    }
                };
                behind.set(at, value);
            }
        }
        if let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) {
            for i in 0..head.jobs.len() {
                let (does, place, inverted) = head.jobs[i];
                let crate::behind::Place::Out(at) = place else {
                    continue;
                };
                let value = match (does, wanted) {
                    (_, None) => 0.0,
                    (Does::Heats(_), Some(wanted)) => wanted.nozzle,
                    (does, Some(wanted)) => {
                        let share = share_of(does, wanted);
                        if inverted { 1.0 - share } else { share }
                    }
                };
                head.set(now, at, value);
            }
        }
        let ahead = self.ahead();
        let count = self.program.as_ref().map_or(0, |p| p.outs.len());
        for i in 0..count {
            let earliest = self.at(now + ahead);
            let clock = self.at(now);
            let Some(out) = self.program.as_mut().map(|p| &mut p.outs[i]) else {
                return;
            };
            let (mut share, mut heats) = (0.0f32, false);
            if let Some(wanted) = wanted {
                share = share_of(out.does, wanted);
                // Some may be asked for another tone.
                if let Does::Slot { at, .. } = out.does {
                    let cycle = u64::from(wanted.slots[usize::from(at)].cycle);
                    let speed = self.program.as_ref().map_or(1e6, |p| f64::from(p.speed));
                    let cycle = (cycle as f64 * 1e-6 * speed) as u32;
                    if self.sets_cycle(i, cycle, share, clock) {
                        continue;
                    }
                }
            }
            let Some(out) = self.program.as_mut().map(|p| &mut p.outs[i]) else {
                return;
            };
            if let Does::Heats(_) | Does::Slot { heats: true, .. } = out.does {
                heats = true;
            }
            let share = share.clamp(0.0, 1.0);
            let on = ((share * out.cycle as f32 + 0.5) as u32).min(out.cycle);
            let changed = out.on != Some(on);
            let remind = heats && on > 0 && now.saturating_sub(out.at) > REMIND;
            // Hardly any difference can wait, but not for off.
            let soon = now.saturating_sub(out.at) < 50_000 && on > 0;
            if !(changed && !soon || remind) {
                continue;
            }
            if let Some((which, pin)) = out.via {
                (out.on, out.at) = (Some(on), now);
                let inverted = out.inverted;
                let chips = self.program.as_mut().map(|p| &mut p.expanders);
                if let Some(chip) = chips.and_then(|chips| chips.get_mut(usize::from(which))) {
                    chip.set(pin, share, inverted);
                }
                continue;
            }
            out.clock = earliest.max(out.clock + 1);
            (out.on, out.at) = (Some(on), now);
            let ticks = if out.inverted { out.cycle - on } else { on };
            let parts = [
                (P::Oid, out.oid),
                (P::Clock, out.clock as u32),
                (P::On, ticks),
                (P::Value, ticks),
            ];
            // Each takes the one that it knows.
            let say = if out.hard { Say::Pwm } else { Say::Power };
            self.tell(say, &parts, &[]);
        }
    }

    /// Has something be switched on for a share of another time than before. That takes that it
    /// is off, and has been for a moment. Whether that is still to come.
    fn sets_cycle(&mut self, i: usize, cycle: u32, share: f32, clock: u64) -> bool {
        let slack = u64::from(self.ticks(0.01));
        let Some(out) = self.program.as_mut().map(|p| &mut p.outs[i]) else {
            return false;
        };
        if out.hard || cycle == 0 || share <= 0.0 || out.cycle.abs_diff(cycle) <= cycle / 1000 {
            return false;
        }
        if out.on != Some(0) {
            let off = if out.inverted { out.cycle } else { 0 };
            out.clock = (clock + slack).max(out.clock + 1);
            out.on = Some(0);
            let parts = [
                (P::Oid, out.oid),
                (P::Clock, out.clock as u32),
                (P::On, off),
            ];
            self.tell(Say::Power, &parts, &[]);
            return true;
        }
        if clock < out.clock + slack {
            return true;
        }
        out.cycle = cycle;
        let parts = [(P::Oid, out.oid), (P::Cycle, cycle)];
        self.tell(Say::Cycle, &parts, &[]);
        false
    }

    /// Pulses, a word a microsecond, whose first leaves this chip `at`: what is for its motors
    /// goes to the board. The bits of each are its step and its direction, those of X lowest.
    pub(crate) fn play(&mut self, now: u64, at: u64, pulses: Pulled<'_>, moves: Moves) {
        let Moves {
            driven,
            counts,
            lights,
            limp,
            fine,
            steps,
        } = moves;
        if self.step != Step::Ready {
            return;
        }
        if core::mem::replace(&mut self.limp, limp) != limp {
            self.see_to_motors(now, true);
        }
        let (clock, speed) = (self.at(at), self.clock.speed());
        let speed = (speed * 65536e-6) as u32;
        let together = self.way.together();
        let slots = match pulses {
            Pulled::Words(words) => words.len(),
            Pulled::Made(made) => made.slots,
        };
        // If much waits, as few words as Klipper has.
        let close = match self.line.room() < MUCH {
            true => 25,
            false => self.way.error(),
        };
        let before = core::mem::replace(&mut self.driven, driven);
        // How long there is until the first of them.
        let end = at + slots as u64;
        let jumps = core::mem::replace(&mut self.goes_on, end) != at;
        let any = match pulses {
            Pulled::Words(words) => words.iter().any(|word| word & STEPS != 0),
            Pulled::Made(made) => !made.is_empty(),
        };
        if any {
            self.moves_until = end;
        }
        self.steps = steps;
        let by_currents = self.goes_by_currents(at, end, &fine);
        if by_currents && self.moves_by_currents() {
            self.moves_until = end;
            if end < now + EARLY {
                return self.falls_behind(now);
            }
        }
        if !lights && let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) {
            match pulses {
                Pulled::Words(words) => head.feeds(words, [1 << 6, 2 << 6]),
                Pulled::Made(made) => head.feeds_made(made.of(3).map(|(_, way)| way)),
            }
        }
        let pulls = self.arms.map_or(0, |arms| self.pulled(arms));
        for i in 0..self.groups.len() {
            let Some(program) = &self.program else {
                return;
            };
            let group = &mut self.groups[i];
            group.out |= !counts && pulls >> group.axis & 1 != 0;
            // The filament's steps may be a laser's light instead.
            if group.out || (lights && group.axis == 3) || (by_currents && group.axis < 2) {
                continue;
            }
            let Some(motors) = program.motors.iter().find(|m| m.axis == group.axis) else {
                continue;
            };
            let bits = [1 << (2 * group.axis), 2 << (2 * group.axis)];
            let (line, mut full) = (&mut self.line, false);
            let mut tell = |say: Say, parts: &[(P, u32)]| {
                let Some(form) = &program.says[say as usize] else {
                    return;
                };
                if let Some(text) = text(form, parts, &[]).done() {
                    full |= !line.say(text);
                }
            };
            let mut say = |driven: Driven, say| {
                let all = motors.all.iter();
                for (oid, number, turned) in
                    all.filter(|(_, number, _)| driven.has((*number).into()))
                {
                    let turned = *turned != (driven.turned >> number & 1 != 0);
                    match say {
                        steps::Say::Dir(high) => {
                            let parts = [(P::Oid, *oid), (P::Dir, (high != turned).into())];
                            tell(Say::Dir, &parts);
                        }
                        steps::Say::From(clock) => {
                            tell(Say::From, &[(P::Oid, *oid), (P::Clock, clock)]);
                        }
                        steps::Say::Steps {
                            interval,
                            count,
                            add,
                        } => {
                            let parts = [
                                (P::Oid, *oid),
                                (P::Interval, interval),
                                (P::Count, count.into()),
                                (P::Add, i32::from(add) as u32),
                            ];
                            tell(Say::Steps, &parts);
                        }
                    }
                }
            };
            group.steps.error = close;
            if before != driven || jumps {
                // Others go from here on, which have to be told all that these know; or it does not
                // go on where it was.
                group.steps.end(speed, &mut |text| say(before, text));
            }
            let time = (clock, speed);
            let mut tell = |text| say(driven, text);
            let read = match pulses {
                Pulled::Words(words) => group.steps.read(words, bits, time, together, &mut tell),
                Pulled::Made(made) => {
                    let steps = made.of(group.axis);
                    let read = group
                        .steps
                        .read_made(steps, slots, time, together, &mut tell);
                    read.filter(|_| made.is_whole)
                }
            };
            if full {
                self.fault = Some(BoardFault::Late);
            }
            if read.is_none_or(|said| said > 0 && end < now + said as u64 + EARLY) {
                return self.falls_behind(now);
            }
        }
    }

    /// What its sensors read, °C, of those that have said so of late, by which of the machine's
    /// they are.
    pub fn readings(&self, now: u64) -> impl Iterator<Item = (usize, Option<f32>)> {
        let sensors = self.program.iter().flat_map(|p| &p.sensors);
        let ready = self.step == Step::Ready || self.step == Step::Begin;
        let behind = self.program.iter().filter_map(|p| p.behind.as_ref());
        let behind = behind.flat_map(move |behind| {
            behind.jobs.iter().filter_map(move |(does, place, _)| {
                let (Does::Speaks(at, _), crate::behind::Place::Read(which)) = (does, place) else {
                    return None;
                };
                let reading = behind.reads(now, *which).filter(|_| ready);
                Some((usize::from(*at), reading))
            })
        });
        let sensors = sensors.map(move |sensor| {
            let stale = if sensor.talk.is_some() {
                crate::talk::STALE
            } else {
                STALE
            };
            let reading = sensor
                .reading
                .filter(|(_, at)| ready && now.saturating_sub(*at) < stale);
            (usize::from(sensor.at), reading.map(|(reading, _)| reading))
        });
        let head = self.program.iter().filter_map(|p| p.head.as_ref());
        let head = head.flat_map(move |head| {
            head.jobs.iter().filter_map(move |(does, place, _)| {
                let (Does::Speaks(at, _), crate::behind::Place::Read(which)) = (does, place) else {
                    return None;
                };
                let reading = head.reads(now, *which).filter(|_| ready);
                Some((usize::from(*at), reading))
            })
        });
        sensors.chain(behind).chain(head)
    }

    /// What those know of the air besides, by which of the machine's sensors they are.
    pub fn airs(&self) -> impl Iterator<Item = (usize, Weather)> {
        let sensors = self.program.iter().flat_map(|p| &p.sensors);
        let sensors = sensors.filter(|sensor| sensor.reading.is_some());
        sensors.map(|sensor| (usize::from(sensor.at), sensor.air))
    }

    /// How its switches are, if that is known: by `hs_cnc::SWITCHES`.
    pub fn switches(&self, now: u64) -> [Option<Felt>; SWITCHES] {
        let mut out = [None; SWITCHES];
        for switch in self.program.iter().flat_map(|p| &p.switches) {
            // What a motor feels while nobody goes there is nothing.
            let touches = switch.weighs && matches!(self.arms, Some(TOUCHES | TAPS | SIDES));
            if switch.stops && self.arms != Some(switch.at) && !touches {
                continue;
            }
            if let Some(high) = switch.high {
                out[usize::from(switch.at)] = Some(Felt {
                    low: !high,
                    for_long: now.saturating_sub(switch.since) as f32 * 1e-6,
                });
            }
        }
        for ladder in self.program.iter().flat_map(|p| &p.ladders) {
            let Some((pressed, since)) = ladder.pressed else {
                continue;
            };
            for (at, _) in &ladder.all {
                out[usize::from(*at)] = Some(Felt {
                    low: pressed == Some(*at),
                    for_long: now.saturating_sub(since) as f32 * 1e-6,
                });
            }
        }
        for level in self.program.iter().flat_map(|p| &p.levels) {
            let known = level.is.filter(|(.., at)| now.saturating_sub(*at) < STALE);
            if let Some((pressed, since, _)) = known
                && let Some(to) = out.get_mut(usize::from(level.at))
            {
                *to = Some(Felt {
                    low: !pressed,
                    for_long: now.saturating_sub(since) as f32 * 1e-6,
                });
            }
        }
        for program in self.program.iter() {
            let behind = program.behind.iter().flat_map(|it| it.switches(now));
            let head = program.head.iter().flat_map(|it| it.switches(now));
            for (at, pressed) in behind.chain(head) {
                out[at] = Some(Felt {
                    low: !pressed,
                    for_long: f32::MAX,
                });
            }
        }
        out
    }

    // ---- The way there ----

    /// The next up to eight bytes to send.
    pub fn say(&mut self, now: u64) -> Option<([u8; 8], usize)> {
        let (data, len, ends) = self.line.next(now)?;
        // A question about the time is alone in its block, or behind something that takes no
        // longer to read than it does to send.
        if ends && self.asking == Some(None) && self.line.is_all_out() {
            self.asking = Some(Some(now));
        }
        Some((data, len))
    }

    /// Bytes have come from it.
    pub fn hear(&mut self, now: u64, bytes: &[u8]) {
        self.heard = now;
        for bytes in bytes.chunks(8) {
            self.blocks.put(bytes);
            let mut content = [0; CONTENT];
            while let Some((number, len)) = self.blocks.next(&mut content) {
                self.answered = true;
                self.line.heard(now, number, len == 0);
                if len > 0 && !matches!(self.step, Step::Rest(_) | Step::Restart) {
                    self.read(now, &content[..len]);
                }
            }
        }
    }

    fn read(&mut self, now: u64, content: &[u8]) {
        let mut reader = Reader(content);
        let Some(id) = reader.number() else { return };
        if id == IDENTIFIED {
            if let (Some(at), Some(bytes)) = (reader.number(), reader.bytes()) {
                self.listed(now, at, bytes);
            }
            return;
        }
        let Some(program) = &self.program else {
            return;
        };
        let forms = program.hears.iter().zip(Hear::ALL);
        let mut known = forms.filter_map(|(form, hear)| Some((hear, form.as_ref()?)));
        let Some((hear, form)) = known.find(|(_, form)| form.id as u32 == id) else {
            return;
        };
        let mut said = [(None, 0); 14];
        let mut bytes: &[u8] = &[];
        for (to, (part, is_bytes)) in said.iter_mut().zip(form.parts.iter().flatten()) {
            let value = if *is_bytes {
                let Some(some) = reader.bytes() else { return };
                bytes = some;
                0
            } else {
                let Some(value) = reader.number() else { return };
                value
            };
            *to = (*part, value);
        }
        let part = |wanted: P| {
            let found = said.iter().find(|(part, _)| *part == Some(wanted));
            found.map_or(0, |(_, value)| *value)
        };
        let oid = part(P::Oid);
        match hear {
            Hear::Config => {
                let is_new = part(P::IsConfig) == 0 && part(P::IsShutdown) == 0;
                match self.step {
                    Step::Ask if is_new => {
                        self.go(now, Step::SetUp(0));
                        self.set_up(now, 0);
                    }
                    // It was told by somebody before, or by this before it started anew.
                    Step::Ask => {
                        self.tell(Say::Reset, &[], &[]);
                        self.go(now, Step::Restart);
                    }
                    Step::Check if part(P::IsConfig) != 0 && part(P::Crc) == program.crc => {
                        self.clock = Clock::new(f64::from(program.speed));
                        (self.asking, self.asked_clock) = (None, 0);
                        self.go(now, Step::Sync);
                    }
                    Step::Check if part(P::IsShutdown) != 0 => {
                        self.fails(now, BoardFault::Program);
                    }
                    _ => {}
                }
            }
            Hear::Clock => {
                // One that was sent twice says nothing.
                if let Some(Some(sent)) = self.asking.take() {
                    let seconds = |us: u64| us as f64 * 1e-6;
                    let clock = part(P::Clock);
                    self.clock.hear(clock, seconds(sent), seconds(now));
                }
            }
            Hear::Shutdown | Hear::IsShutdown => {
                if matches!(self.step, Step::Ask) {
                    return;
                }
                let why = part(P::Why);
                let is = |i: usize| program.whys[i].contains(&Some(why));
                let fault = match () {
                    () if matches!(self.step, Step::SetUp(_) | Step::Check) => BoardFault::Program,
                    () if is(0) => BoardFault::Sensor,
                    () if is(1) => BoardFault::Late,
                    () if is(2) => BoardFault::Behind(HEAD_LOST),
                    () => BoardFault::Stopped,
                };
                self.fails(now, fault);
            }
            Hear::Analog => {
                let value = match bytes {
                    [low, high, ..] => u32::from(*low) | u32::from(*high) << 8,
                    _ => part(P::Value),
                };
                let share = value as f32 / self.whole();
                let ladders = self.program.as_mut().map(|p| p.ladders.iter_mut());
                let mut ladders = ladders.into_iter().flatten();
                if let Some(ladder) = ladders.find(|ladder| ladder.oid == oid) {
                    return ladder.hear(now, share);
                }
                let mut levels = self.program.iter_mut().flat_map(|p| &mut p.levels);
                if let Some(level) = levels.find(|level| level.oid == oid) {
                    return level.hear(now, share);
                }
                let Some(sensors) = self.program.as_mut().map(|p| &mut p.sensors) else {
                    return;
                };
                let Some(i) = sensors.iter().position(|sensor| sensor.oid == oid) else {
                    return;
                };
                let share = match (sensors[i].reads, sensors[i].scaled) {
                    (Reads::Share(smooth), _) => {
                        let (was, at) = sensors[i].reading.unwrap_or((share, now));
                        let part = now.saturating_sub(at) as f32 * 1e-6 / smooth;
                        was + (share - was) * part.min(1.0)
                    }
                    (_, Some(by)) => {
                        let by = by.map(|by| sensors[usize::from(by)].reading);
                        let [Some((most, _)), Some((least, _))] = by else {
                            return;
                        };
                        (share - least) / (most - least)
                    }
                    _ => share,
                };
                sensors[i].reading = Some((sensors[i].reads.at(share), now));
            }
            Hear::Heat => {
                let sensors = self.program.as_mut().map(|p| &mut p.sensors);
                let mut sensors = sensors.into_iter().flatten();
                if let Some(sensor) = sensors.find(|sensor| sensor.oid == oid)
                    && let Reads::Chip(chip, _) = sensor.reads
                {
                    if part(P::Fault) == 0 {
                        sensor.reading = Some((chip.said(part(P::Value)), now));
                    } else {
                        // What it found stays so until it is told to look again.
                        sensor.anew = true;
                    }
                }
            }
            Hear::Looked => {
                let sensors = self.program.as_mut().map(|p| &mut p.sensors);
                let mut notes = sensors
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.notes.as_mut());
                if let Some(notes) = notes.find(|notes| notes.asked.is_some()) {
                    notes.asked = None;
                    if let Some(free) = notes.noted.iter_mut().find(|noted| noted.is_none()) {
                        *free = Some(part(P::Is));
                    }
                }
            }
            Hear::Synced => {
                let why = part(P::Reason);
                let mut all = program.switches.iter();
                let Some(mut i) = all.position(|switch| switch.oids[1] == oid) else {
                    return;
                };
                // X's says it for both of them then.
                if self.arms == Some(CRASHES)
                    && let Some(both) = self.both()
                    && both[0].1[1] == oid
                    && why == u32::from(program.switches[both[1].0].turn)
                {
                    i = both[1].0;
                }
                let switch = &program.switches[i];
                let is_wrong = switch.weighs && (cell::WRONG..255).contains(&why);
                if is_wrong && part(P::CanTrigger) == 0 && self.armed {
                    return self.fails(now, BoardFault::Cell);
                }
                let turned = part(P::CanTrigger) == 0
                    && part(P::Reason) == u32::from(switch.turn)
                    && switch.asked.is_none();
                // It says so again and again, and of one that is not looked for any more.
                let counts = !switch.stops || self.armed && switch.high == Some(switch.inverted);
                if turned && counts {
                    self.ask_switch(now, i);
                }
            }
            Hear::Switch => {
                let mut all = program.switches.iter();
                let Some(i) = all.position(|switch| switch.oids[0] == oid) else {
                    return;
                };
                let next = self.clock.widen(part(P::Next));
                let rest = self.ticks(LOOKS);
                // When it was first seen like that.
                let when = self.clock.when(next.saturating_sub(rest.into())) * 1e6;
                let Some(switch) = self.program.as_mut().map(|p| &mut p.switches[i]) else {
                    return;
                };
                if switch.asked.take().is_none() {
                    return;
                }
                let high = match switch.high {
                    // The first time it says how it is; and then that it has changed.
                    None => {
                        switch.since = 0;
                        part(P::Wanted) != 0
                    }
                    Some(before) => {
                        switch.since = (when.max(0.0) as u64).min(now);
                        !before
                    }
                };
                switch.high = Some(high);
                // Nobody waits for a motor that has stopped to feel any more.
                if !switch.stops {
                    switch.again = Some((!high, now));
                }
            }
            Hear::Pushed => {
                let mut all = program.switches.iter();
                let Some(i) = all.position(|switch| switch.weighs && switch.oids[0] == oid) else {
                    return;
                };
                let clock = self.clock.widen(part(P::When));
                let when = self.clock.when(clock) * 1e6;
                let still = part(P::Homing) != 0;
                let Some(program) = &mut self.program else {
                    return;
                };
                let switch = &mut program.switches[i];
                if switch.asked.take().is_none() || still {
                    return;
                }
                (switch.high, switch.since) = (Some(true), (when.max(0.0) as u64).min(now));
                if let Some(cell) = &mut program.cell {
                    cell.read_at(clock);
                }
            }
            Hear::Counted => {
                let clock = self.clock.widen(part(P::Clock));
                let (next, buffered) = (part(P::NextSequence) as u16, part(P::Buffered));
                if let Some(cell) = self.cell_by(|cell| cell.oids[0] == oid) {
                    cell.answers(clock, next, [buffered, part(P::Overflows)]);
                }
            }
            Hear::PhaseIs => {
                let (lost, off) = (part(P::Overflow), [part(P::Snap), part(P::Jump)]);
                let phase = self.program.as_mut().and_then(|p| p.phase.as_mut());
                if phase.is_some_and(|phase| phase.is(oid, lost, off).is_err()) {
                    self.fails(now, BoardFault::Late);
                }
            }
            Hear::Uart | Hear::Spi => {
                if hear == Hear::Spi && self.phase_hears(now, oid, bytes) {
                    return;
                }
                if hear == Hear::Spi && self.is_answer(oid, false, bytes) {
                    return;
                }
                let is_it = |cell: &cell::Cell| {
                    hear == Hear::Spi && cell.chip().is_some_and(|i| i > 1) && cell.oids[3] == oid
                };
                if let Some(cell) = self.cell_by(is_it) {
                    return cell.is_told(bytes);
                }
                let shakes = self.program.as_mut().map(|p| &mut p.shakes);
                let mut shakes = shakes.into_iter().flatten();
                let is_it = |shakes: &&mut crate::shakes::Shakes| {
                    hear == Hear::Spi && !shakes.is_pair && shakes.oids[1] == oid
                };
                if let Some(shakes) = shakes.find(is_it) {
                    return shakes.is_called(bytes.get(1).copied());
                }
                // They have their turns, so it is the one that was asked. A write by one wire
                // is confirmed by nothing at all.
                let turn = self.turn;
                let mut driver = self.program.as_mut().map(|p| &mut p.drivers);
                let driver = driver.as_mut().and_then(|all| all.get_mut(turn));
                let driver = driver.filter(|driver| driver.oid == oid);
                if driver.is_some_and(|driver| driver.hear(now, bytes).is_err()) {
                    self.fails(now, BoardFault::Driver);
                }
            }
            Hear::Shakes | Hear::OldShakes | Hear::OldTurns => {
                let sequence = part(P::Sequence) as u16;
                if let Some(cell) = self.cell_by(|cell| cell.oids[0] == oid) {
                    // If its wires went wrong it is told anew: `see_to_cell`.
                    cell.hear(now, sequence, bytes);
                    return;
                }
                let shakes = self.program.as_mut().map(|p| &mut p.shakes);
                let mut shakes = shakes.into_iter().flatten();
                if let Some(shakes) = shakes.find(|shakes| shakes.oids[0] == oid) {
                    shakes.hear(now, sequence, bytes);
                }
            }
            Hear::Knob => {
                let known = part(P::Known) as u8;
                if let Some(front) = self.front_mut().filter(|front| front.knob == Some(oid)) {
                    let new = front.hear_knob(known, bytes);
                    if new > 0 {
                        let parts = [(P::Oid, oid), (P::Count, new.into())];
                        self.tell(Say::KnobHeard, &parts, &[]);
                    }
                }
            }
            Hear::Pair | Hear::OldPair => {
                let is_there = part(P::WiresSay) == 0;
                let front = self.program.as_mut().and_then(|p| p.front.as_mut());
                if front.is_some_and(|front| front.hear_finger(now, oid, is_there, bytes)) {
                    return;
                }
                if is_there && self.is_answer(oid, true, bytes) {
                    return;
                }
                let cell = self.program.as_mut().and_then(|p| p.cell.as_mut());
                if let Some(cell) =
                    cell.filter(|cell| matches!(cell.is, Is::Coil(_)) && cell.oids[3] == oid)
                {
                    return cell.is_told(bytes);
                }
                let sensors = self.program.as_mut().map(|p| &mut p.sensors);
                let mut sensors = sensors.into_iter().flatten();
                let sensor = sensors.find(|sensor| sensor.oid == oid && sensor.talk.is_some());
                if let Some(sensor) = sensor {
                    let talk = sensor.talk.as_mut();
                    // What only was written says so, too, if that went well.
                    if is_there && bytes.is_empty() {
                        return;
                    }
                    let is_share = talk.as_ref().is_some_and(|talk| talk.is_share());
                    if let Some(says) = talk.and_then(|talk| talk.hear(now, is_there, bytes)) {
                        let reading = if is_share {
                            sensor.reads.at(says.temp as f32)
                        } else {
                            sensor.air = says.air();
                            says.temp as f32
                        };
                        // The controller sees to it that this is not too warm.
                        sensor.reading = Some((reading, now));
                    }
                    return;
                }
                let shakes = self.program.as_mut().map(|p| &mut p.shakes);
                let mut shakes = shakes.into_iter().flatten();
                let shakes = shakes.find(|shakes| shakes.is_pair && shakes.oids[1] == oid);
                match shakes {
                    Some(shakes) if part(P::WiresSay) != 0 => shakes.is_missing(),
                    Some(shakes) if !bytes.is_empty() => shakes.is_called(bytes.first().copied()),
                    _ => {}
                }
            }
            Hear::Counter => {
                let clock = self.clock.widen(part(P::Next));
                let speed = program.speed;
                let mut counters = self.program.iter_mut().flat_map(|p| &mut p.counters);
                let Some(counter) = counters.find(|it| it.oid == oid) else {
                    return;
                };
                let select = counter.select;
                if let Some(level) = counter.hear(now, part(P::Count), clock, speed)
                    && let Some(oid) = select
                {
                    self.tell(Say::Set, &[(P::Oid, oid), (P::Value, level.into())], &[]);
                }
            }
            Hear::HeadIs => {
                let low = part(P::Clock);
                let clock = (low, self.clock.widen(low));
                if let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) {
                    head.is_like(now, clock, part(P::Offset) as usize, bytes);
                }
            }
            Hear::HeadTold => {
                if let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) {
                    head.is_told(part(P::Seq) as u8);
                }
            }
            Hear::Beside => {
                // Nothing that makes sense is as nothing.
                let mut all = core::mem::take(&mut self.beside);
                match part(P::Result) {
                    0 => all.extend(bytes),
                    _ => all.clear(),
                }
                if let Some(behind) = self.behind_mut() {
                    behind.hear(now, &all);
                }
            }
            Hear::LongBehind => {
                if part(P::Offset) as usize == self.beside.len() {
                    self.beside.extend(bytes);
                }
                let count = part(P::Count) as usize;
                if part(P::Offset) as usize + bytes.len() >= count {
                    let all = core::mem::take(&mut self.beside);
                    if let Some(behind) = self.behind_mut() {
                        behind.hear(now, &all);
                    }
                }
            }
            Hear::BesideMore => {
                // One that is missing leaves something that makes no sense.
                if part(P::Offset) as usize == self.beside.len() {
                    self.beside.extend(bytes);
                }
            }
            Hear::Behind if self.head().is_some_and(Head::is_asked) => {
                if let Some(head) = self.program.as_mut().and_then(|p| p.head.as_mut()) {
                    head.hear(now, bytes);
                }
            }
            Hear::Behind => {
                if let Some(behind) = self.behind_mut() {
                    behind.hear(now, bytes);
                }
            }
            Hear::Shown => {
                let mut all = self.program.iter_mut().flat_map(|p| &mut p.lights);
                if let Some(lights) = all.find(|lights| lights.oid == oid) {
                    lights.answers(part(P::Success) != 0);
                }
            }
        }
    }

    /// A piece of its list has come.
    fn listed(&mut self, now: u64, at: u32, bytes: &[u8]) {
        let wanted = match self.step {
            Step::Call(_) => 0,
            Step::List(at) => at,
            _ => return,
        };
        if at != wanted || bytes.len() > PIECE as usize || self.piece.is_some() {
            return;
        }
        if matches!(self.step, Step::Call(_))
            && let Some(program) = &self.program
        {
            // It has started anew, and still knows what it knew.
            self.line.set_window(program.window as usize);
            self.go(now, Step::Ask);
            return self.tell(Say::GetConfig, &[], &[]);
        }
        let mut piece = [0; PIECE as usize];
        piece[..bytes.len()].copy_from_slice(bytes);
        self.piece = Some((at, piece, bytes.len()));
        if bytes.is_empty() {
            self.go(now, Step::Wait);
        } else {
            let since = match self.step {
                Step::List(_) => self.since,
                _ => now,
            };
            self.step = Step::List(at + bytes.len() as u32);
            self.since = since;
        }
    }

    /// Which of the machine's boards it is.
    pub fn number(&self) -> u8 {
        self.number
    }
}

fn program_cell(program: &Option<Box<Program>>) -> Option<&cell::Cell> {
    program.as_ref()?.cell.as_ref()
}

impl Sensor {
    /// The least and the most that its voltage may be, as shares of the supply.
    fn shares(&self) -> [f32; 2] {
        match self.reads {
            Reads::Curve(_) | Reads::Chip(..) | Reads::Share(_) => self.limits,
            Reads::Line(none, more) => {
                let [a, b] = self
                    .limits
                    .map(|temp| ((temp - none) / more).clamp(0.0, 1.0));
                [a.min(b), a.max(b)]
            }
        }
    }
}

impl Reads {
    /// What it says if somebody has measured what it does at one temperature, or at two, °C.
    pub(crate) fn known(self, known: [Option<(f32, f32)>; 2]) -> Self {
        match (self, known) {
            (Self::Line(..), [Some((temp, share)), Some((hot, more))]) if more != share => {
                let slope = (hot - temp) / (more - share);
                Self::Line(temp - share * slope, slope)
            }
            (Self::Line(_, slope), [Some((temp, share)), _]) => {
                Self::Line(temp - share * slope, slope)
            }
            (reads, _) => reads,
        }
    }

    fn at(&self, share: f32) -> f32 {
        match self {
            Self::Curve(sensor) | Self::Chip(sensor, _) => sensor.read(share),
            Self::Share(_) => share,
            Self::Line(none, more) => none + share * more,
        }
    }
}

impl crate::program::Notes {
    /// What its voltage says, now that all of them are known.
    fn line(&self) -> Reads {
        let note = |i: usize| -> Option<(f32, f32)> {
            let (_, temp) = self.places[i]?;
            Some((self.noted[i]? as f32 / self.whole, temp))
        };
        let Some((share, temp)) = note(0) else {
            return Reads::Line(0.0, 0.0);
        };
        let slope = note(1).map_or(self.slope, |(other, hot)| (hot - temp) / (other - share));
        Reads::Line(temp - share * slope, slope)
    }
}
