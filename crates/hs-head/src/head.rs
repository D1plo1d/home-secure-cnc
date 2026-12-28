// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::clock::Clock;
use crate::driver::Driver;
use crate::line::Line;
use crate::steps::{self, Steps};
use crate::wire::{Blocks, CONTENT, Reader, Text};
use crate::words::{Hear, Part as P, Say, Words};
use hs_cnc::{HEAD_SWITCHES, HeadConfig, HeadFault, HeadPin, Inputs, Thermistor};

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

/// What is to be switched on, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power {
    /// The nozzle's heater.
    pub heat: f32,
    /// The part's fan.
    pub fan: f32,
    /// The nozzle's own.
    pub nozzle_fan: f32,
    /// Whether the motor holds.
    pub holds: bool,
}

/// A switch on the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Switch {
    /// Whether its pin is connected to ground.
    pub low: bool,
    /// For how long it has been like that, in seconds.
    pub for_long: f32,
}

/// The identifiers of what is said to all boards, and what they say to that.
const ALL: u16 = 0x3f0;
const FROM_ANY: u16 = 0x3f1;
/// The number that the head's board gets, and the identifiers that go with it.
const NODE: u8 = 64;
const TO: u16 = 0x100 + 2 * NODE as u16;
pub(crate) const FROM: u16 = TO + 1;

/// What boards know without a list.
const IDENTIFY: u32 = 1;
const IDENTIFIED: u32 = 0;
/// Bytes of the list at a time.
const PIECE: u32 = 40;

/// All in microseconds. How long to wait for a board that may be there.
const CALL: u64 = 100_000;
/// How long a board that was told to start anew takes for it.
const RESTART: u64 = 300_000;
/// How long the list may take, and everything after it until it is ready.
const PATIENCE: u64 = 5_000_000;
/// How long a board may be silent that has been asked something.
const SILENT: u64 = 500_000;
/// The same while the machine looks for a switch that is on it.
const SILENT_NEAR: u64 = 50_000;
/// How often its clock is asked for, while that is made out, later, and near a switch.
const CLOCKS: [u64; 3] = [10_000, 983_900, 10_000];
/// How often its clock has to have been heard.
const HEARD: u32 = 12;
/// How long after a fault it is looked for again, and if its Klipper does not suit.
const REST: [u64; 2] = [1_000_000, 10_000_000];

/// In seconds. A heater goes off by itself if it is not told for so long: Klipper's.
const HEATS: f32 = 3.0;
/// A heater and a fan are switched on for a share of this.
const CYCLES: [f32; 2] = [0.1, 0.01];
/// How often to say again what a heater is at, in microseconds.
const REMIND: u64 = 1_000_000;
/// How often the sensor is read, and how: Klipper's.
const READS: f32 = 0.3;
const SAMPLE: f32 = 0.001;
const SAMPLES: u32 = 8;
/// A reading older than this is none, in microseconds.
const STALE: u64 = 1_500_000;
/// A switch is looked at so often, and so many times in a row, this far apart: Klipper's.
const LOOKS: f32 = 0.000_25;
const SURE: (u32, f32) = (4, 0.000_015);
/// How often it is said again whether a switch has changed, in case that got lost.
const REPEATS: f32 = 0.1;
/// Steps have to be said this long before their time, in microseconds.
const EARLY: u64 = 1_000;
/// Of how many milliseconds the steps are said together, for each of [`RATES`]. Every time takes
/// some three frames there and one back.
const TOGETHER: [u8; 3] = [2, 3, 4];
/// How long before its time anything else is said that happens at a certain one, for each of
/// them, in microseconds. What waits on the way there goes first.
const AHEAD: [u64; 3] = [10_000, 20_000, 40_000];

/// What each part of the board is called.
const MOTOR: u32 = 0;
const ENABLE: u32 = 1;
const SENSOR: u32 = 2;
const UART: u32 = 3;
/// The heater, the two fans of the part and the two of the nozzle.
const OUTS: u32 = 4;
const OUT_COUNT: usize = 5;
/// For each switch what looks at it and what says that it has changed.
const SWITCHES: u32 = OUTS + OUT_COUNT as u32;
const OIDS: u32 = SWITCHES + 2 * HEAD_SWITCHES as u32;

/// Where in `HeadConfig::pins` things are.
const PIN_STEP: usize = 0;
const PIN_DIR: usize = 1;
const PIN_ENABLE: usize = 2;
const PIN_UART: usize = 3;
const PIN_TX: usize = 4;
const PIN_HEATER: usize = 5;
const PIN_SENSOR: usize = 6;
const PIN_SWITCH: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Calling it, so many times at this rate.
    Call(u32),
    /// Asking for its list, from here on.
    List(u32),
    /// The other core reads that.
    Wait,
    /// Asking whether it is set up already.
    Ask,
    /// It starts anew.
    Restart,
    /// It has been told what it is, and is asked whether that is so.
    Check,
    /// Its clock is made out.
    Sync,
    /// It gets its first orders.
    Begin,
    Ready,
    /// It is left alone for a while.
    Rest(bool),
}

/// What is switched on for a share of the time.
#[derive(Clone, Copy)]
struct Out {
    pin: usize,
    inverted: bool,
    /// Ticks.
    cycle: u32,
    /// What it has been told, and when, and for which moment of its clock.
    on: Option<u32>,
    at: u64,
    clock: u64,
}

/// What is known of a switch.
#[derive(Clone, Copy)]
struct Watched {
    /// Whether its pin is high, and since when.
    high: Option<bool>,
    since: u64,
    /// Which time this is that it is waited for to change, so that nothing old is taken for
    /// new.
    turn: u8,
    /// It has been asked how it stands.
    asked: Option<u64>,
}

/// The board on the print head.
pub struct Head {
    config: HeadConfig,
    sensor: Thermistor,
    words: Option<Words>,
    pub(crate) step: Step,
    since: u64,
    rate: usize,
    admin: [Option<Frame>; 2],
    line: Line,
    blocks: Blocks,
    clock: Clock,
    /// Its clock has been asked for: not sent yet, or when.
    asking: Option<Option<u64>>,
    asked_clock: u64,
    /// When it was last heard.
    heard: u64,
    near: bool,
    other: Option<[u8; 6]>,
    /// Bytes of its list that the other core has not got yet.
    piece: Option<(u32, [u8; PIECE as usize], usize)>,
    crc: u32,
    steps: Steps,
    outs: [Option<Out>; OUT_COUNT],
    wanted: Power,
    holds: bool,
    reading: Option<(f32, u64)>,
    switches: [Watched; HEAD_SWITCHES],
    driver: Option<Driver>,
    fault: Option<HeadFault>,
}

fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!crc, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 }
        })
    })
}

const UNKNOWN: Watched = Watched {
    high: None,
    since: 0,
    turn: 0,
    asked: None,
};

impl Head {
    /// The board that is wired like this. `sensor` is the nozzle's.
    pub fn new(config: &HeadConfig, sensor: &Thermistor, now: u64) -> Self {
        Self {
            config: *config,
            sensor: *sensor,
            words: None,
            step: Step::Call(0),
            since: now,
            rate: 0,
            admin: [None; 2],
            line: Line::new(1),
            blocks: Blocks::new(),
            clock: Clock::new(1e6),
            asking: None,
            asked_clock: 0,
            heard: now,
            near: false,
            other: None,
            piece: None,
            crc: 0,
            steps: Steps::new(),
            outs: [None; OUT_COUNT],
            wanted: Power::default(),
            holds: false,
            reading: None,
            switches: [UNKNOWN; HEAD_SWITCHES],
            driver: None,
            fault: None,
        }
        .called(now)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn be_ready(&mut self, now: u64, words: &Words) {
        self.words = Some(*words);
        self.line = Line::new(1);
        self.line.set_window(192);
        self.admin = [None; 2];
        self.clock = Clock::new(64e6);
        for i in 0..40 {
            let at = f64::from(i) * 0.01;
            self.clock.hear((at * 64e6) as u32, at, at + 0.001);
        }
        self.go(now, Step::Ready);
    }

    fn called(mut self, now: u64) -> Self {
        self.call(now, 0);
        self
    }

    /// How fast the bus is to be, in bits a second.
    pub fn rate(&self) -> u32 {
        RATES[self.rate]
    }

    /// How the board is.
    pub fn stands(&self) -> hs_cnc::Head {
        match self.step {
            Step::Ready => hs_cnc::Head::Ready,
            _ => hs_cnc::Head::Missing(self.other),
        }
    }

    /// What has gone wrong with it since this was last asked.
    pub fn fault(&mut self) -> Option<HeadFault> {
        self.fault.take()
    }

    /// Bytes of its list, and where they go, for whoever makes [`Words`] of them. There are no
    /// more behind those that are none. The board is not asked for the next before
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

    /// What the list came to.
    pub fn set_words(&mut self, now: u64, words: Option<&Words>) {
        if self.step != Step::Wait {
            return;
        }
        self.words = words.copied();
        match words {
            Some(words) => {
                self.line.set_window(words.window as usize);
                self.go(now, Step::Ask);
                self.tell(Say::GetConfig, &[], &[]);
            }
            None => self.fails(now, HeadFault::Program),
        }
    }

    /// Whether the machine is looking for a switch that is on the head. It has to be heard
    /// often then.
    pub fn set_near(&mut self, now: u64, near: bool) {
        let near = near && self.step == Step::Ready;
        if near && !self.near {
            // It counts from here.
            self.heard = now;
        }
        self.near = near;
    }

    fn go(&mut self, now: u64, step: Step) {
        (self.step, self.since) = (step, now);
    }

    fn call(&mut self, now: u64, times: u32) {
        self.go(now, Step::Call(times));
        let mut data = [1, 0, 0, 0, 0, 0, 0, NODE];
        data[1..7].copy_from_slice(&self.config.uuid);
        let to_all = |data, len| Some(Frame { id: ALL, data, len });
        // It answers to that, and whoever has no number yet says who it is.
        self.admin = [to_all([0; 8], 1), to_all(data, 8)];
        self.line = Line::new(self.line.number());
        self.blocks = Blocks::new();
        self.asking = None;
        self.piece = None;
        self.near = false;
        self.ask_list(0);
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
            HeadFault::Lost
        } else {
            HeadFault::Late
        };
        self.fails(now, fault);
    }

    fn fails(&mut self, now: u64, fault: HeadFault) {
        self.fault = Some(fault);
        self.go(now, Step::Rest(fault == HeadFault::Program));
        self.reading = None;
        self.switches = [UNKNOWN; HEAD_SWITCHES];
        self.near = false;
        self.asking = None;
        // A board that is still there is to stop at once, and not when it has waited for long
        // enough. What waits is of no use.
        self.line = Line::new(self.line.number());
        self.tell(Say::Reset, &[], &[]);
    }

    /// Says something with these parts, if the board knows how.
    fn tell(&mut self, say: Say, parts: &[(P, u32)], bytes: &[u8]) {
        let Some(form) = self.words.as_ref().and_then(|w| w.says[say as usize]) else {
            return;
        };
        let mut text = Text::new();
        text.number(form.id as u32);
        for (part, is_bytes) in form.parts.iter().flatten() {
            if *is_bytes {
                text.bytes(bytes);
                continue;
            }
            let value = parts.iter().find(|(known, _)| Some(*known) == *part);
            // Nothing goes by a name that this knows and does not give. Should there be one,
            // zero is off.
            text.number(value.map_or(0, |(_, value)| *value));
        }
        if let Some(text) = text.done() {
            if matches!(self.step, Step::Check) {
                self.crc = crc32(self.crc, text);
            }
            if !self.line.say(text) && self.fault.is_none() {
                self.fault = Some(HeadFault::Late);
            }
        }
    }

    fn ticks(&self, seconds: f32) -> u32 {
        (f64::from(seconds) * self.words.map_or(1e6, |words| f64::from(words.speed))) as u32
    }

    /// What its clock says at a time.
    fn at(&self, us: u64) -> u64 {
        self.clock.at(us as f64 * 1e-6)
    }

    // ---- Setting it up ----

    /// Tells it what it is.
    fn set_up(&mut self, now: u64) {
        self.go(now, Step::Check);
        self.crc = 0;
        let pins = self.config.pins();
        let numbers = self.words.map(|words| words.pins).unwrap_or_default();
        let number = |i: usize| numbers[i].unwrap_or(0);
        let off = |pin: Option<HeadPin>| u32::from(pin.is_some_and(|pin| pin.inverted));
        let pull = |i: usize| pins[i].map_or(0, |pin| i32::from(pin.pull) as u32);
        self.tell(Say::Oids, &[(P::Count, OIDS)], &[]);
        let pulse = match self.config.driver {
            // They take a short one, and what drives motors otherwise may not.
            Some(_) => self.ticks(0.000_000_1),
            None => self.ticks(0.000_002),
        };
        self.tell(
            Say::ConfigStepper,
            &[
                (P::Oid, MOTOR),
                (P::StepPin, number(PIN_STEP)),
                (P::DirPin, number(PIN_DIR)),
                (P::Invert, off(pins[PIN_STEP])),
                (P::Pulse, pulse),
            ],
            &[],
        );
        if pins[PIN_ENABLE].is_some() {
            let off = off(pins[PIN_ENABLE]);
            self.config_out(ENABLE, number(PIN_ENABLE), off, off, 0.0);
        }
        self.outs = [None; OUT_COUNT];
        for i in 0..OUT_COUNT {
            let pin = PIN_HEATER + i + usize::from(i > 0);
            let Some(is) = pins[pin] else {
                continue;
            };
            let heats = i == 0;
            // If the board stops by itself the nozzle's own fan goes on: it may be hot.
            let at_last = u32::from(i >= 3) ^ off(Some(is));
            let longest = if heats { HEATS } else { 0.0 };
            let oid = OUTS + i as u32;
            self.config_out(oid, number(pin), off(Some(is)), at_last, longest);
            let cycle = self.ticks(CYCLES[usize::from(!heats)]);
            self.tell(Say::Cycle, &[(P::Oid, oid), (P::Cycle, cycle)], &[]);
            self.outs[i] = Some(Out {
                pin,
                inverted: is.inverted,
                cycle,
                on: None,
                at: 0,
                clock: 0,
            });
        }
        if pins[PIN_SENSOR].is_some() {
            let parts = [(P::Oid, SENSOR), (P::Pin, number(PIN_SENSOR))];
            self.tell(Say::ConfigAnalog, &parts, &[]);
        }
        if let Some(driver) = &self.config.driver {
            self.driver = Some(Driver::new(driver));
            let parts = [
                (P::Oid, UART),
                (P::Rx, number(PIN_UART)),
                (P::Pull, pull(PIN_UART)),
                (P::Tx, number(PIN_TX)),
                // 40,000 bits a second.
                (P::Bit, self.ticks(0.000_025)),
            ];
            self.tell(Say::ConfigUart, &parts, &[]);
        }
        for i in 0..HEAD_SWITCHES {
            if pins[PIN_SWITCH + i].is_none() {
                continue;
            }
            let [looks, says] = switch(i);
            let pin = number(PIN_SWITCH + i);
            let parts = [
                (P::Oid, looks),
                (P::Pin, pin),
                (P::Pull, pull(PIN_SWITCH + i)),
            ];
            self.tell(Say::ConfigSwitch, &parts, &[]);
            self.tell(Say::ConfigSync, &[(P::Oid, says)], &[]);
        }
        let crc = self.crc;
        self.tell(Say::Finalize, &[(P::Crc, crc)], &[]);
        self.crc = crc;
        self.tell(Say::GetConfig, &[], &[]);
        self.crc = crc;
    }

    fn config_out(&mut self, oid: u32, pin: u32, value: u32, at_last: u32, longest: f32) {
        let longest = self.ticks(longest);
        let parts = [
            (P::Oid, oid),
            (P::Pin, pin),
            (P::Value, value),
            (P::Default, at_last),
            (P::Longest, longest),
        ];
        self.tell(Say::ConfigOut, &parts, &[]);
    }

    /// Its clock is known: it begins to read and to look.
    fn begin(&mut self, now: u64) {
        self.go(now, Step::Begin);
        self.steps = Steps::new();
        (self.reading, self.holds) = (None, false);
        self.wanted = Power::default();
        if let Some(heater) = self.config.heater {
            let most = self.words.map_or(4095, |words| words.analog) * SAMPLES;
            let share = |share: f32| (share * most as f32).clamp(0.0, 65535.0);
            let [low, high] = heater.shares;
            let parts = [
                (P::Oid, SENSOR),
                (P::Clock, self.at(now + 2 * AHEAD[self.rate]) as u32),
                (P::Sample, self.ticks(SAMPLE)),
                (P::Samples, SAMPLES),
                (P::Rest, self.ticks(READS)),
                (P::Bytes, 2),
                (P::Least, libm::floorf(share(low)) as u32),
                (P::Most, libm::ceilf(share(high)) as u32),
                (P::Checks, 4),
            ];
            self.tell(Say::Analog, &parts, &[]);
        }
        self.switches = [UNKNOWN; HEAD_SWITCHES];
        for i in 0..HEAD_SWITCHES {
            if self.config.switches[i].is_some() {
                self.ask_switch(now, i);
            }
        }
    }

    fn ask_switch(&mut self, now: u64, i: usize) {
        self.switches[i].asked = Some(now);
        self.tell(Say::AskSwitch, &[(P::Oid, switch(i)[0])], &[]);
    }

    /// Waits for a switch's pin to become `high`, or low.
    fn watch(&mut self, now: u64, i: usize, high: bool) {
        let [looks, says] = switch(i);
        let watched = &mut self.switches[i];
        watched.turn = watched.turn % 200 + 1;
        let turn = u32::from(watched.turn);
        let every = self.ticks(REPEATS);
        let parts = [
            (P::Oid, says),
            (P::From, self.at(now) as u32 + every),
            (P::Every, every),
            (P::Expired, 255),
        ];
        self.tell(Say::Sync, &parts, &[]);
        let parts = [
            (P::Oid, looks),
            (P::Clock, self.at(now + AHEAD[self.rate]) as u32),
            (P::Sample, self.ticks(SURE.1)),
            (P::Samples, SURE.0),
            (P::Rest, self.ticks(LOOKS)),
            (P::Wanted, u32::from(high)),
            (P::Sync, says),
            (P::Reason, turn),
        ];
        self.tell(Say::Watch, &parts, &[]);
    }

    fn is_all_known(&self) -> bool {
        let mut switches = self.config.switches.iter().zip(&self.switches);
        (self.config.heater.is_none() || self.reading.is_some())
            && switches.all(|(is, watched)| is.is_none() || watched.high.is_some())
            && self.driver.as_ref().is_none_or(Driver::is_set)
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
            Step::Call(times) if passed > CALL => {
                let mut times = times + 1;
                if times == 5 {
                    (times, self.rate) = (0, (self.rate + 1) % RATES.len());
                }
                self.call(now, times);
            }
            Step::Call(_) => {}
            // The other core may take its time.
            Step::Wait if passed > PATIENCE => self.call(now, 0),
            Step::List(_) if passed > PATIENCE => self.call(now, 0),
            Step::Ask | Step::Check | Step::Sync if passed > PATIENCE => self.call(now, 0),
            // Its answer got lost, which hardly ever happens on a bus.
            Step::List(at) if is_unanswered && self.piece.is_none() => {
                self.heard = now;
                self.ask_list(at);
            }
            Step::Ask | Step::Check if is_unanswered => {
                self.heard = now;
                let crc = self.crc;
                self.tell(Say::GetConfig, &[], &[]);
                self.crc = crc;
            }
            Step::Begin if passed > PATIENCE => {
                let is_driver = self.driver.as_ref().is_some_and(|driver| !driver.is_set());
                self.fails(
                    now,
                    match is_driver {
                        true => HeadFault::Driver,
                        false => HeadFault::Lost,
                    },
                );
            }
            _ => {}
        }
        if !matches!(self.step, Step::Sync | Step::Begin | Step::Ready) {
            return;
        }
        if self.line.stalled(now) > SILENT {
            return self.fails(now, HeadFault::Lost);
        }
        if self.near && now.saturating_sub(self.heard) > SILENT_NEAR {
            return self.fails(now, HeadFault::Lost);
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
        if let Some(driver) = &mut self.driver {
            match driver.say(now) {
                Err(()) => return self.fails(now, HeadFault::Driver),
                Ok(None) => {}
                Ok(Some((bytes, len, back))) => {
                    let parts = [(P::Oid, UART), (P::Read, back.into())];
                    self.tell(Say::Uart, &parts, &bytes[..len]);
                }
            }
        }
        for i in 0..HEAD_SWITCHES {
            // The answer got lost.
            let asked = self.switches[i].asked;
            if asked.is_some_and(|asked| now.saturating_sub(asked) > CALL) {
                self.ask_switch(now, i);
            }
        }
        self.see_to_power(now);
        if self.step == Step::Begin && self.is_all_known() {
            self.go(now, Step::Ready);
        }
    }

    /// Says what is to be switched on. It is said again if nothing changes, so that heaters
    /// stay on for as long as somebody is there, and no longer.
    pub fn set(&mut self, power: Power) {
        self.wanted = power;
    }

    fn see_to_power(&mut self, now: u64) {
        let wanted = match self.step {
            Step::Ready => self.wanted,
            _ => Power::default(),
        };
        if self.holds != wanted.holds && self.config.enable.is_some() {
            self.holds = wanted.holds;
            let on = wanted.holds != self.config.enable.is_some_and(|pin| pin.inverted);
            let parts = [(P::Oid, ENABLE), (P::Value, on.into())];
            self.tell(Say::Set, &parts, &[]);
        }
        let shares = [
            wanted.heat,
            wanted.fan,
            wanted.fan,
            wanted.nozzle_fan,
            wanted.nozzle_fan,
        ];
        for i in 0..OUT_COUNT {
            let Some(mut out) = self.outs[i] else {
                continue;
            };
            let share = shares[i].clamp(0.0, 1.0);
            let on = (share * out.cycle as f32 + 0.5) as u32;
            let on = on.min(out.cycle);
            let changed = out.on != Some(on);
            let remind = i == 0 && on > 0 && now.saturating_sub(out.at) > REMIND;
            // Hardly any difference can wait, but not for off.
            let soon = now.saturating_sub(out.at) < 50_000 && on > 0;
            if !(changed && !soon || remind) {
                continue;
            }
            out.clock = self.at(now + AHEAD[self.rate]).max(out.clock + 1);
            (out.on, out.at) = (Some(on), now);
            let ticks = if out.inverted { out.cycle - on } else { on };
            let parts = [
                (P::Oid, OUTS + i as u32),
                (P::Clock, out.clock as u32),
                (P::On, ticks),
            ];
            debug_assert!(self.config.pins()[out.pin].is_some());
            self.outs[i] = Some(out);
            self.tell(Say::Power, &parts, &[]);
        }
    }

    /// Pulses, a word a microsecond, whose first leaves this chip `at`: what is for the
    /// extruder's motor goes to the board. `pins` are the bits of its step and its direction.
    pub fn play(&mut self, now: u64, at: u64, words: &[u16], pins: [u16; 2]) {
        if self.step != Step::Ready {
            return;
        }
        let (clock, speed) = (self.at(at), self.clock.speed());
        let mut steps = core::mem::replace(&mut self.steps, Steps::new());
        let speed = (speed * 65536e-6) as u32;
        let together = TOGETHER[self.rate];
        let read = steps.read(
            words,
            pins,
            (clock, speed),
            together,
            &mut |say| match say {
                steps::Say::Dir(high) => {
                    self.tell(Say::Dir, &[(P::Oid, MOTOR), (P::Dir, high.into())], &[]);
                }
                steps::Say::From(clock) => {
                    self.tell(Say::From, &[(P::Oid, MOTOR), (P::Clock, clock)], &[]);
                }
                steps::Say::Steps {
                    interval,
                    count,
                    add,
                } => {
                    let parts = [
                        (P::Oid, MOTOR),
                        (P::Interval, interval),
                        (P::Count, count.into()),
                        (P::Add, i32::from(add) as u32),
                    ];
                    self.tell(Say::Steps, &parts, &[]);
                }
            },
        );
        self.steps = steps;
        // How long there is until the first of them.
        let end = at + words.len() as u64;
        if read.is_none_or(|said| said > 0 && end < now + said as u64 + EARLY) {
            self.falls_behind(now);
        }
    }

    /// How hot the nozzle is, °C, if its sensor is there and has said so of late.
    pub fn nozzle(&self, now: u64) -> Option<f32> {
        let (reading, at) = self.reading?;
        (now.saturating_sub(at) < STALE).then_some(reading)
    }

    /// The switches of X, Y and Z, the probe and the filament's, if they are on the head and
    /// known.
    pub fn switches(&self, now: u64) -> [Option<Switch>; HEAD_SWITCHES] {
        self.switches.map(|watched| {
            Some(Switch {
                low: !watched.high?,
                for_long: now.saturating_sub(watched.since) as f32 * 1e-6,
            })
        })
    }

    /// Puts what the switches on the head say in place of what this chip's own pins do.
    /// `closes` is `Settings::closes`, and `probe_is_z` whether the probe is Z's switch.
    pub fn look(&self, now: u64, closes: [bool; 5], probe_is_z: bool, inputs: &mut Inputs) {
        let [x, y, z, probe, filament] = self.switches(now);
        // A press from before anybody looked for it is not late.
        let late = |switch: Switch| {
            if switch.for_long < 0.1 {
                switch.for_long
            } else {
                0.0
            }
        };
        for (i, switch) in [x, y, if probe_is_z { probe } else { z }]
            .iter()
            .enumerate()
        {
            if let Some(switch) = switch {
                inputs.home[i] = switch.low == closes[i];
                inputs.late[i] = late(*switch);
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
    }

    // ---- The bus ----

    /// The next frame to send, if there is one.
    pub fn say(&mut self, now: u64) -> Option<Frame> {
        if let Some(frame) = self.admin.iter_mut().find_map(Option::take) {
            return Some(frame);
        }
        let (data, len, ends) = self.line.next(now)?;
        // A question about the time is alone in its block, or behind something that takes no
        // longer to read than it does to send.
        if ends && self.asking == Some(None) && self.line.is_all_out() {
            self.asking = Some(Some(now));
        }
        Some(Frame {
            id: TO,
            data,
            len: len as u8,
        })
    }

    /// A frame has come.
    pub fn hear(&mut self, now: u64, frame: &Frame) {
        let bytes = &frame.data[..usize::from(frame.len.min(8))];
        if frame.id == FROM_ANY && bytes.len() >= 7 && bytes[0] == 0x20 {
            let uuid: [u8; 6] = core::array::from_fn(|i| bytes[i + 1]);
            if uuid == self.config.uuid {
                self.other = None;
            } else if matches!(self.step, Step::Call(_)) {
                self.other = Some(uuid);
            }
            return;
        }
        if frame.id != FROM {
            return;
        }
        self.heard = now;
        self.blocks.put(bytes);
        let mut content = [0; CONTENT];
        while let Some((number, len)) = self.blocks.next(&mut content) {
            self.line.heard(now, number, len == 0);
            if len > 0 && !matches!(self.step, Step::Rest(_) | Step::Restart) {
                self.read(now, &content[..len]);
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
        let Some(words) = &self.words else { return };
        let forms = words.hears.iter().enumerate();
        let mut known = forms.filter_map(|(i, form)| Some((i, form.as_ref()?)));
        let Some((which, form)) = known.find(|(_, form)| form.id as u32 == id) else {
            return;
        };
        let mut said = [(None, 0); 9];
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
        const HEARS: [Hear; 8] = [
            Hear::Config,
            Hear::Clock,
            Hear::Shutdown,
            Hear::IsShutdown,
            Hear::Analog,
            Hear::Switch,
            Hear::Synced,
            Hear::Uart,
        ];
        match HEARS[which] {
            Hear::Config => {
                let is_new = part(P::IsConfig) == 0 && part(P::IsShutdown) == 0;
                match self.step {
                    Step::Ask if is_new => self.set_up(now),
                    // It was told by somebody before, or by this before it started anew.
                    Step::Ask => {
                        self.tell(Say::Reset, &[], &[]);
                        self.go(now, Step::Restart);
                    }
                    Step::Check if part(P::IsConfig) != 0 && part(P::Crc) == self.crc => {
                        let speed = self.words.map_or(1e6, |words| f64::from(words.speed));
                        self.clock = Clock::new(speed);
                        (self.asking, self.asked_clock) = (None, 0);
                        self.go(now, Step::Sync);
                    }
                    Step::Check if part(P::IsShutdown) != 0 => {
                        self.fails(now, HeadFault::Program);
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
                let is = |i: usize| self.words.is_some_and(|w| w.whys[i].contains(&Some(why)));
                let fault = match () {
                    () if matches!(self.step, Step::Check) => HeadFault::Program,
                    () if is(0) => HeadFault::Sensor,
                    () if is(1) => HeadFault::Late,
                    () => HeadFault::Stopped,
                };
                self.fails(now, fault);
            }
            Hear::Analog => {
                let value = match bytes {
                    [low, high, ..] => u32::from(*low) | u32::from(*high) << 8,
                    _ => part(P::Value),
                };
                let most = self.words.map_or(4095, |words| words.analog) * SAMPLES;
                let read = self.sensor.read(value as f32 / most as f32);
                self.reading = Some((read, now));
            }
            Hear::Synced => {
                let oid = part(P::Oid);
                let Some(i) = (0..HEAD_SWITCHES).find(|i| switch(*i)[1] == oid) else {
                    return;
                };
                let watched = &self.switches[i];
                let turned = part(P::CanTrigger) == 0
                    && part(P::Reason) == u32::from(watched.turn)
                    && watched.asked.is_none();
                if turned {
                    self.ask_switch(now, i);
                }
            }
            Hear::Switch => {
                let oid = part(P::Oid);
                let Some(i) = (0..HEAD_SWITCHES).find(|i| switch(*i)[0] == oid) else {
                    return;
                };
                let next = self.clock.widen(part(P::Next));
                let rest = self.ticks(LOOKS);
                let watched = &mut self.switches[i];
                if watched.asked.take().is_none() {
                    return;
                }
                let high = match watched.high {
                    // The first time it says how it is; and then that it has changed.
                    None => {
                        watched.since = 0;
                        part(P::Wanted) != 0
                    }
                    Some(before) => {
                        // When it was first seen like that.
                        let when = self.clock.when(next - u64::from(rest)) * 1e6;
                        watched.since = (when.max(0.0) as u64).min(now);
                        !before
                    }
                };
                watched.high = Some(high);
                self.watch(now, i, !high);
            }
            Hear::Uart => {
                let driver = self.driver.as_mut();
                if driver.is_some_and(|driver| driver.hear(now, bytes).is_err()) {
                    self.fails(now, HeadFault::Driver);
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
        if matches!(self.step, Step::Call(_)) {
            self.other = None;
            if let Some(words) = &self.words {
                // It has started anew, and still knows what it knew.
                self.line.set_window(words.window as usize);
                self.go(now, Step::Ask);
                return self.tell(Say::GetConfig, &[], &[]);
            }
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
}

fn switch(i: usize) -> [u32; 2] {
    let first = SWITCHES + 2 * i as u32;
    [first, first + 1]
}
