// SPDX-License-Identifier: AGPL-3.0-or-later

//! A print head with a board of its own, which is Klipper's code for boards
//! (`tools/head-board`), at the other end of a CAN bus that is not there either. Frames take as
//! long on it as on a real one, and one goes at a time.

use hs_cnc::{HEAD_PINS, HeadConfig, Inputs, Outputs, Settings, Thermistor};
use hs_head::{Frame, Head, Power, Words};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Ticks a second of the board's clock, as it says.
const HERTZ: f64 = 64e6;
/// What it is called. Klipper makes that out of the chip's own number.
pub const UUID: &str = "ef8cf24c2b30";
/// Frames that the chip keeps to be sent.
const SENDS: usize = 4;
/// Bits of a frame but for its data, with some that have to be put in between.
const AROUND: u32 = 55;

/// Where the board is, if it was built.
pub fn built() -> Option<PathBuf> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/head-board/board");
    let path = std::env::var("HEAD_BOARD").unwrap_or(root.into());
    let path = PathBuf::from(path);
    path.exists().then_some(path)
}

/// The board, the bus, and what this chip knows of them.
pub struct Board {
    /// This chip's end.
    pub head: Head,
    config: HeadConfig,
    sensor: Thermistor,
    closes: [bool; 5],
    probe_is_z: bool,
    process: Child,
    to: ChildStdin,
    from: ChildStdout,
    /// Bits a second that the bus really has.
    pub rate: u32,
    /// How much faster its clock is than it says, and when that began, in microseconds: from
    /// zero, as on a chip that is switched on. It wraps round after a minute.
    drift: f64,
    begun: f64,
    /// It has just started anew.
    anew: bool,
    /// How far it has got, in its ticks.
    until: u64,
    sends: VecDeque<Frame>,
    comes: VecDeque<Frame>,
    /// What its pins are at, by [`HeadConfig::pins`].
    pins: [bool; HEAD_PINS],
    numbers: [Option<u8>; HEAD_PINS],
    /// Bits of what is wired to its pins, and what its converter reads.
    inputs: u64,
    analog: u16,
    /// Whether the cable is in, and whether its motor's driver has power.
    pub plugged: bool,
    /// See `plugged`.
    pub powered: bool,
    /// Whether the nozzle's sensor is.
    pub sensor_in: bool,
    /// Every how manyth frame gets lost, if any do.
    pub loses: Option<u32>,
    frames: u32,
    list: Vec<u8>,
    heated: u64,
    heated_since: Option<u64>,
    /// Steps that it has made.
    pub steps: u64,
    /// What it has said to its motor in this millisecond, and at which microsecond: a step, or
    /// which way.
    motor: VecDeque<(usize, Option<bool>)>,
    dir: bool,
    /// The most frames that waited here at once.
    pub waited: usize,
}

impl Board {
    /// The one of a machine that is set up like this, and has been on for `ms` milliseconds.
    pub fn new(path: &Path, settings: &Settings, ms: u32) -> Self {
        let config = settings.head.expect("it has a board on its head");
        let sensor = settings.sensors[0];
        let mut process = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the board runs");
        let number = |name: &str| {
            let (port, pin) = name.strip_prefix('P')?.split_at(1);
            Some((port.as_bytes()[0] - b'A') * 16 + pin.parse::<u8>().ok()?)
        };
        Self {
            head: Head::new(&config, &sensor, u64::from(ms) * 1000),
            config,
            sensor,
            closes: settings.closes,
            probe_is_z: settings.profile.probe.is_some_and(|probe| probe.homes),
            to: process.stdin.take().expect("it is there"),
            from: process.stdout.take().expect("it is there"),
            process,
            rate: 1_000_000,
            drift: 37e-6,
            begun: f64::from(ms) * 1000.0,
            anew: false,
            until: 0,
            sends: VecDeque::new(),
            comes: VecDeque::new(),
            pins: [false; HEAD_PINS],
            numbers: config.pins().map(|pin| number(pin?.name())),
            inputs: u64::MAX,
            analog: 0,
            plugged: true,
            powered: true,
            sensor_in: true,
            loses: None,
            frames: 0,
            list: Vec::new(),
            heated: 0,
            heated_since: None,
            steps: 0,
            motor: VecDeque::new(),
            dir: false,
            waited: 0,
        }
    }

    /// This chip starts anew, and the board does not.
    pub fn forget(&mut self, now: u32) {
        self.head = Head::new(&self.config, &self.sensor, u64::from(now) * 1000);
        self.sends.clear();
        self.comes.clear();
    }

    fn ticks(&self, us: f64) -> u64 {
        ((us - self.begun).max(0.0) * HERTZ * 1e-6 * (1.0 + self.drift)) as u64
    }

    /// The switches and the sensor, as they are at the moment; and what is known of them here.
    pub(crate) fn look(&mut self, ms: u32, inputs: &mut Inputs, nozzle: f32) {
        let mut home = inputs.home;
        let mut probe = inputs.probe;
        if self.probe_is_z {
            probe = home[2];
            home[2] = false;
        }
        let pressed = [home[0], home[1], home[2], probe, !inputs.no_filament];
        for (i, pressed) in pressed.into_iter().enumerate() {
            let closes = self.closes[if i == 3 && self.probe_is_z { 2 } else { i }];
            if let Some(pin) = self.numbers[11 + i] {
                let low = pressed == closes;
                self.inputs = self.inputs & !(1 << pin) | u64::from(!low) << pin;
            }
        }
        let share = match self.sensor_in {
            true => self.sensor.share_at(nozzle),
            false => 1.0,
        };
        self.analog = (share * 4095.0).round() as u16;
        let now = u64::from(ms) * 1000;
        let on_it = self.config.switches.map(|pin| pin.is_some());
        // Until it is known there is nothing.
        for i in 0..3 {
            let known = on_it[i] || (i == 2 && self.probe_is_z && on_it[3]);
            inputs.home[i] &= !known;
        }
        inputs.probe &= !on_it[3];
        self.head.look(now, self.closes, self.probe_is_z, inputs);
    }

    /// What this chip knows of the nozzle.
    pub(crate) fn nozzle(&self, ms: u32) -> Option<f32> {
        self.head.nozzle(u64::from(ms) * 1000)
    }

    pub(crate) fn set(&mut self, outputs: &Outputs, holds: bool) {
        self.head.set(Power {
            heat: outputs.heat[0],
            fan: outputs.fan,
            nozzle_fan: outputs.nozzle_fan,
            holds,
        });
    }

    /// The share of the time that its heater was on, since this was last asked.
    pub(crate) fn heated(&mut self) -> f32 {
        if let Some(since) = &mut self.heated_since {
            self.heated += self.until - core::mem::replace(since, self.until);
        }
        core::mem::take(&mut self.heated) as f32 / (0.1 * HERTZ as f32)
    }

    /// Whether a pin of [`HeadConfig::pins`] is on.
    pub fn is_on(&self, pin: usize) -> bool {
        let inverted = self.config.pins()[pin].is_some_and(|pin| pin.inverted);
        self.pins[pin] != inverted
    }

    pub(crate) fn play(&mut self, ms: u32, behind: u32, words: &[u16]) {
        let now = u64::from(ms) * 1000;
        self.tend(now);
        let at = u64::from(ms + behind) * 1000;
        self.head.play(now, at, words, [1 << 6, 1 << 7]);
    }

    /// What this chip does about it every now and then.
    fn tend(&mut self, now: u64) {
        while let Some(frame) = self.comes.pop_front() {
            self.head.hear(now, &frame);
        }
        if let Some((at, bytes)) = self.head.piece() {
            if at == 0 {
                self.list.clear();
            }
            self.list.extend_from_slice(bytes);
            let is_all = bytes.is_empty();
            self.head.took();
            if is_all {
                let words = Words::read(&self.list, &self.config);
                self.head.set_words(now, words.as_ref());
            }
        }
        self.head.tend(now);
        // The chip sends those that wait in any order, so there are no more before all are gone.
        if self.sends.is_empty() {
            for _ in 0..SENDS {
                self.sends.extend(self.head.say(now));
            }
        }
    }

    /// Goes on by a millisecond, and has the extruder's motor do what the board says in these
    /// pulses, whatever they were.
    pub(crate) fn run(&mut self, ms: u32, words: &mut [u16]) {
        for word in words.iter_mut() {
            *word &= !(3 << 6);
        }
        let start = f64::from(ms) * 1000.0;
        let mut at = 0.0;
        let mut looked = false;
        let mut quiet = false;
        while at < 1000.0 {
            if at >= 500.0 && !core::mem::replace(&mut looked, true) {
                self.tend(ms as u64 * 1000 + at as u64);
            }
            // The next frame, if there is one: what is said here goes first.
            let sends = self.sends.pop_front();
            let bits = AROUND + 9 * sends.map_or(8, |frame| u32::from(frame.len));
            let mut takes = f64::from(bits) * 1e6 / f64::from(self.rate);
            if sends.is_none() && quiet {
                // Nobody says anything. It is looked at less often then, which is slower to
                // answer than a real one is.
                takes = takes.max(250.0);
            }
            let end = (at + takes).min(1000.0);
            let heard = sends.filter(|_| self.arrives());
            let from = self.ticks(start + at);
            let (frames, events) = self.exchange(from, self.ticks(start + end), heard);
            if core::mem::take(&mut self.anew) {
                self.begun = start + end;
            }
            quiet = frames.is_empty();
            for frame in frames {
                if self.arrives() {
                    self.comes.push_back(frame);
                }
            }
            for (when, pin, value) in events {
                let us = when.saturating_sub(self.ticks(start)) as f64 / (HERTZ * 1e-6);
                self.changed(when, us as usize, pin, value);
            }
            at = end;
        }
        self.waited = self.waited.max(self.comes.len());
        // The motor's driver sees them one after the other. What is read from words needs a
        // microsecond in between.
        let mut from = 1;
        let mut said = core::mem::take(&mut self.motor);
        for (i, word) in words.iter_mut().enumerate() {
            if i >= from && said.front().is_some_and(|(us, _)| *us <= i) {
                match said.pop_front() {
                    Some((_, Some(high))) => self.dir = high,
                    _ => *word |= 1 << 6,
                }
                from = i + 2;
            }
            *word |= u16::from(self.dir) << 7;
        }
        said.iter_mut().for_each(|(us, _)| *us = 0);
        self.motor = said;
    }

    /// Whether a frame gets there.
    fn arrives(&mut self) -> bool {
        self.frames += 1;
        let lost = self.loses.is_some_and(|n| self.frames.is_multiple_of(n));
        self.plugged && self.head.rate() == self.rate && !lost
    }

    fn changed(&mut self, when: u64, us: usize, pin: u8, value: bool) {
        for i in 0..HEAD_PINS {
            if self.numbers[i] != Some(pin) {
                continue;
            }
            self.pins[i] = value;
            match i {
                0 if self.is_on(0) => {
                    self.steps += 1;
                    self.motor.push_back((us, None));
                }
                1 => self.motor.push_back((us, Some(value))),
                5 if self.is_on(5) => self.heated_since = Some(when),
                5 => {
                    if let Some(since) = self.heated_since.take() {
                        self.heated += when.saturating_sub(since);
                    }
                }
                _ => {}
            }
        }
    }

    fn exchange(
        &mut self,
        from: u64,
        until: u64,
        frame: Option<Frame>,
    ) -> (Vec<Frame>, Vec<(u64, u8, bool)>) {
        let mut out = Vec::new();
        out.extend(from.to_le_bytes());
        out.extend(until.to_le_bytes());
        out.extend(self.inputs.to_le_bytes());
        out.extend(self.analog.to_le_bytes());
        out.push(u8::from(self.powered));
        out.push(u8::from(frame.is_some()));
        if let Some(frame) = frame {
            out.extend(frame.id.to_le_bytes());
            out.push(frame.len);
            out.extend(frame.data);
        }
        self.to.write_all(&out).expect("the board is there");
        self.until = until;
        let mut count = [0; 1];
        self.from.read_exact(&mut count).expect("the board answers");
        let mut frames = Vec::new();
        if count[0] == 255 {
            // Its pins do nothing any more, and a resistor turns off what they switched.
            count[0] = 0;
            let off = self
                .config
                .pins()
                .map(|pin| pin.is_some_and(|pin| pin.inverted));
            self.pins = off;
            self.anew = true;
            self.heated_since = None;
        }
        for _ in 0..count[0] {
            let mut bytes = [0; 11];
            self.from.read_exact(&mut bytes).expect("a frame");
            let mut data = [0; 8];
            data.copy_from_slice(&bytes[3..]);
            frames.push(Frame {
                id: u16::from_le_bytes([bytes[0], bytes[1]]),
                len: bytes[2],
                data,
            });
        }
        let mut count = [0; 4];
        self.from.read_exact(&mut count).expect("its pins");
        let mut events = vec![0; 10 * u32::from_le_bytes(count) as usize];
        self.from.read_exact(&mut events).expect("its pins");
        let events = events.as_chunks::<10>().0.iter().map(|bytes| {
            let mut when = [0; 8];
            when.copy_from_slice(&bytes[..8]);
            (u64::from_le_bytes(when), bytes[8], bytes[9] != 0)
        });
        (frames, events.collect())
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
