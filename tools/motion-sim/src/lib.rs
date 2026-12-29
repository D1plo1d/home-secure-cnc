// SPDX-License-Identifier: AGPL-3.0-or-later

//! A printer that is not there.
//!
//! [`Printer`] knows nothing of the planner: it watches the step and direction
//! pins, one word a microsecond, as the motor drivers would, and says where
//! that puts the head. [`run`] prints a list of moves on it.

pub mod board;
pub mod gcode;
pub mod jig;
pub mod machine;
pub mod physics;
pub mod rings;

use hs_motion::{
    Engine, EngineConfig, Faults, Kinematics, Limits, MachineConfig, Move, SLOTS_PER_SAMPLE,
    Shaper, StepperConfig,
};

/// Queue length used everywhere here.
pub const QUEUE: usize = 128;

/// A quick bed-slinger: 80 steps/mm belts, 400 steps/mm screw, geared extruder.
pub fn printer_config() -> EngineConfig {
    let stepper = |steps_per_mm, axis: u8| StepperConfig {
        steps_per_mm,
        step_bit: 2 * axis,
        dir_bit: 2 * axis + 1,
        reversed: axis % 2 == 1,
    };
    EngineConfig {
        machine: MachineConfig {
            kinematics: Kinematics::Cartesian,
            steppers: [
                stepper(80.0, 0),
                stepper(80.0, 1),
                stepper(400.0, 2),
                stepper(415.3, 3),
            ],
            shapers: [Shaper::NONE; 3],
            pressure_advance: 0.0,
            pressure_smooth: 0.0,
            beam: None,
        },
        limits: Limits {
            speed: 500.0,
            accel: 10_000.0,
            axis_speed: [500.0, 500.0, 20.0, 100.0],
            axis_accel: [10_000.0, 10_000.0, 400.0, 5_000.0],
            feed: 400.0,
            corner_speed: 5.0,
            cruise_ratio: 0.5,
            extruder_jump: 1.0,
            min: [0.0; 3],
            max: [250.0; 3],
            round: None,
        },
        start: 0.25,
        patience: 0.1,
    }
}

/// Reads the pins and moves accordingly.
#[derive(Clone, Debug)]
pub struct Printer {
    machine: MachineConfig,
    before: u16,
    /// Slots since each motor's direction pin last changed.
    since_dir: [u32; 4],
    since_step: [u32; 4],
    steps: [i64; 4],
    /// Pulses a real driver might misread.
    pub bad_pulses: u32,
    /// The shortest time between two steps of one motor, in slots.
    pub closest: u32,
    /// A delta's head when it was switched on: where its carriages were depends on
    /// that.
    hung: [f64; 3],
    /// Slots since it was switched on.
    slots: u64,
    /// Every step that a motor has taken, if somebody wants to know: when, in slots, which
    /// motor, and whether forwards.
    pub taken: Option<Vec<(u64, u8, bool)>>,
}

impl Printer {
    /// A printer wired as `machine` says.
    pub fn new(machine: MachineConfig) -> Self {
        Self {
            machine,
            before: 0,
            since_dir: [u32::MAX; 4],
            since_step: [u32::MAX; 4],
            steps: [0; 4],
            bad_pulses: 0,
            closest: u32::MAX,
            hung: [0.0; 3],
            slots: 0,
            taken: None,
        }
    }

    /// Says where the head really is when it is switched on.
    pub fn hang(&mut self, at: [f64; 3]) {
        self.hung = at;
    }

    fn motor(&self, i: usize) -> f64 {
        self.steps[i] as f64 / f64::from(self.machine.steppers[i].steps_per_mm)
    }

    /// Where the first three motors are, for a delta: how high its carriages are.
    pub fn carriages(&self) -> [f64; 3] {
        let [x, y, z] = self.hung;
        let start = match self.machine.kinematics {
            Kinematics::Delta(delta) => delta
                .rise(x as f32, y as f32)
                .map(|rise| f64::from(rise) + z),
            _ => [0.0; 3],
        };
        [0, 1, 2].map(|i| start[i] + self.motor(i))
    }

    /// Lets the pins do what `words` say.
    pub fn feed(&mut self, words: &[u16]) {
        for &word in words {
            let changed = word ^ self.before;
            for i in 0..4 {
                let pins = self.machine.steppers[i];
                let (step, dir) = (1 << pins.step_bit, 1 << pins.dir_bit);
                self.since_dir[i] = self.since_dir[i].saturating_add(1);
                self.since_step[i] = self.since_step[i].saturating_add(1);
                if changed & dir != 0 {
                    // A driver wants the direction held around the step's edge.
                    self.bad_pulses += u32::from(self.since_step[i] < 2);
                    self.since_dir[i] = 0;
                }
                if changed & step != 0 && word & step != 0 {
                    self.bad_pulses += u32::from(self.since_dir[i] < 2);
                    self.closest = self.closest.min(self.since_step[i]);
                    self.since_step[i] = 0;
                    let forwards = (word & dir != 0) != pins.reversed;
                    self.steps[i] += if forwards { 1 } else { -1 };
                    if let Some(taken) = &mut self.taken {
                        taken.push((self.slots, i as u8, forwards));
                    }
                }
            }
            self.before = word;
            self.slots += 1;
        }
    }

    /// Steps each motor has taken.
    pub fn steps(&self) -> [i64; 4] {
        self.steps
    }

    /// Where the head and the filament are, in millimetres from the start.
    pub fn position(&self) -> [f64; 4] {
        let [a, b, z, e] = [0, 1, 2, 3].map(|i| self.motor(i));
        match self.machine.kinematics {
            Kinematics::Cartesian => [a, b, z, e],
            Kinematics::CoreXy => [(a + b) / 2.0, (a - b) / 2.0, z, e],
            Kinematics::Delta(delta) => {
                let [x, y, z] = delta.head(self.carriages().map(|up| up as f32));
                let [x0, y0, z0] = self.hung;
                [f64::from(x) - x0, f64::from(y) - y0, f64::from(z) - z0, e]
            }
        }
    }
}

/// What came of a print.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// Where the head and filament were, every 100 µs, from the start position.
    pub path: Vec<[f64; 4]>,
    /// The printer at the end.
    pub printer: Printer,
    /// What the engine says went wrong.
    pub faults: Faults,
    /// Steps the engine says it took.
    pub counted: [i64; 4],
}

impl Outcome {
    /// Seconds the print took, to the last step.
    pub fn seconds(&self) -> f64 {
        let end = self.path.last().copied().unwrap_or_default();
        let moving = self.path.iter().rposition(|p| *p != end).unwrap_or(0);
        let first = self.path[0];
        let still = self.path.iter().position(|p| *p != first).unwrap_or(0);
        (moving - still.min(moving)) as f64 / 10_000.0
    }
}

/// Prints `moves` starting from `from`.
///
/// # Panics
///
/// If the settings make no sense or a move is refused.
pub fn run(config: &EngineConfig, from: [f32; 3], moves: &[Move]) -> Outcome {
    let mut engine = Engine::<QUEUE>::new(config, from).expect("settings make sense");
    let mut printer = Printer::new(config.machine);
    let mut path = Vec::new();
    let mut words = [0; 10 * SLOTS_PER_SAMPLE];
    let mut moves = moves.iter().peekable();
    loop {
        while !engine.is_full()
            && let Some(m) = moves.next()
        {
            engine
                .push(*m)
                .unwrap_or_else(|e| panic!("{m:?} refused: {e:?}"));
        }
        if moves.peek().is_none() {
            engine.go();
        }
        engine.render(&mut words);
        for sample in words.chunks(SLOTS_PER_SAMPLE) {
            printer.feed(sample);
            path.push(printer.position());
        }
        if engine.is_done() && moves.peek().is_none() {
            break;
        }
    }
    Outcome {
        path,
        faults: engine.faults(),
        counted: engine.steps(),
        printer,
    }
}
