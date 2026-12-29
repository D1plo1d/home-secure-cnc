// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::beam::{BeamConfig, Laser};
use crate::filter::{Shaped, Smoothed, lateness};
use crate::plan::MOST_ADVANCE;
use crate::room::Filters;
use crate::stepper::Stepper;
use crate::{
    AXES, E, SAMPLE_HZ, SLOTS_PER_SAMPLE, Segment, Shaper, StepperConfig, TICKS_PER_SAMPLE,
    UNITS_PER_MM, units,
};
use crate::{Delta, Mesh, millimetres};

/// How the motors move the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kinematics {
    /// A motor for each axis.
    Cartesian,
    /// The first two motors turn a belt each: X is half their sum, Y half
    /// their difference.
    CoreXy,
    /// The same of X and Z: X is half the sum of the first and the third, Z half their
    /// difference.
    CoreXz,
    /// The second motor moves Y by itself, and the first has to go back as far for X to stay
    /// where it is.
    HybridCoreXy,
    /// The same of X and Z.
    HybridCoreXz,
    /// The motors move three carriages up and down, from which the head hangs.
    Delta(Delta),
}

impl Kinematics {
    /// What each of the first three motors goes by: X, Y and Z, forwards or backwards. A delta
    /// has nothing like that.
    pub fn mix(&self) -> Option<[[i8; 3]; 3]> {
        const X: [i8; 3] = [1, 0, 0];
        const Y: [i8; 3] = [0, 1, 0];
        const Z: [i8; 3] = [0, 0, 1];
        Some(match self {
            Self::Cartesian => [X, Y, Z],
            Self::CoreXy => [[1, 1, 0], [1, -1, 0], Z],
            Self::CoreXz => [[1, 0, 1], Y, [1, 0, -1]],
            Self::HybridCoreXy => [[1, -1, 0], Y, Z],
            Self::HybridCoreXz => [[1, 0, -1], Y, Z],
            Self::Delta(_) => return None,
        })
    }

    /// How far X, Y and Z go when one of the first three motors goes a millimetre and the
    /// others stand still.
    pub fn alone(&self, motor: usize) -> [f32; 3] {
        let mut out = [0.0; 3];
        match (self, motor) {
            (Self::CoreXy, 0) => out = [0.5, 0.5, 0.0],
            (Self::CoreXy, 1) => out = [0.5, -0.5, 0.0],
            (Self::CoreXz, 0) => out = [0.5, 0.0, 0.5],
            (Self::CoreXz, 2) => out = [0.5, 0.0, -0.5],
            (Self::HybridCoreXy, 1) => out = [1.0, 1.0, 0.0],
            (Self::HybridCoreXz, 2) => out = [1.0, 0.0, 1.0],
            _ => out[motor] = 1.0,
        }
        out
    }

    /// The motors that have to turn for an axis to move, as bits.
    pub fn pulls(&self, axis: usize) -> u8 {
        self.mix().map_or(0b111, |mix| {
            let mine = mix.iter().enumerate().filter(|(_, by)| by[axis] != 0);
            mine.fold(0, |all, (motor, _)| all | 1 << motor)
        })
    }
}

/// The machine, as the renderer needs to know it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MachineConfig {
    /// How the motors move the head.
    pub kinematics: Kinematics,
    /// The motors: for X, Y (or A, B), Z and the extruder.
    pub steppers: [StepperConfig; AXES],
    /// Input shaping for X, Y and Z.
    pub shapers: [Shaper; 3],
    /// Pressure advance: how much filament to be ahead by, in millimetres for
    /// each mm/s the filament moves. Zero for none.
    pub pressure_advance: f32,
    /// The window to smooth the extruder over, in seconds, up to 0.05.
    pub pressure_smooth: f32,
    /// The laser, if it has one. While it is in use the extruder is not.
    pub beam: Option<BeamConfig>,
}

/// What went wrong while rendering. Both are bugs or absurd settings, and a
/// reason to stop the print.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    /// Times the plan ran out while the machine was moving.
    pub starved: u32,
    /// Samples in which a motor was asked for more steps than fit.
    pub overrun: u32,
}

/// The most segments to step over in one sample. The planner makes no move
/// shorter than a quarter of a sample, of three pieces at most.
const PER_SAMPLE: usize = 16;

/// Samples until everything is at rest once the plan is.
const fn tail(lag: usize, longest: u32) -> u32 {
    2 * lag as u32 + longest + 2
}

/// Turns the plan into step pulses, with much the same work for every sample
/// whatever the plan is (`docs/motion.md` has the counts).
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Renderer {
    kinematics: Kinematics,
    /// X, Y and Z are where the motors are, and not the head: while a machine whose
    /// motors move the head together finds its place.
    apart: bool,
    /// The bed, if it is known not to be flat.
    mesh: Option<Mesh>,
    segment: Option<Segment>,
    ticks: u32,
    position: [i64; AXES],
    axes: [Shaped; 3],
    extruder: Smoothed,
    /// The window that the extruder is smoothed over while there is pressure advance.
    pressure_smooth: f32,
    laser: Option<Laser>,
    /// Whether it is the laser that works, and not the extruder. Its light goes through the
    /// extruder's filter then, and so is as late as the head.
    lights: bool,
    steppers: [Stepper; AXES],
    /// Samples by which the pulses run behind the plan, on average.
    lag: u32,
    /// Samples by which the pulses run behind the plan, at the latest.
    tail: u32,
    /// What the axes are shaped with, and the longest window that the extruder has been
    /// smoothed over.
    shapers: [Shaper; 3],
    longest_smooth: f32,
    /// Samples since the plan ended.
    idle: u32,
    faults: Faults,
    mark: u32,
}

impl Renderer {
    /// A renderer for a machine at rest at `position`, in millimetres. `None`
    /// if the settings make no sense, or two pins are the same.
    #[cfg(not(feature = "lent"))]
    pub fn new(config: &MachineConfig, position: [f32; 3]) -> Option<Self> {
        Self::is_sound(config).then(|| Self::with(Filters::new(), config, position))
    }

    /// Whether the settings make sense.
    pub(crate) fn is_sound(config: &MachineConfig) -> bool {
        let sensible = (0.0..=MOST_ADVANCE).contains(&config.pressure_advance)
            && (0.0..=0.05).contains(&config.pressure_smooth);
        if !sensible {
            return false;
        }
        let (lag, _) = lateness(&config.shapers, config.pressure_smooth);
        // The extruder's pin may be the same as the laser's: only one of them works at a time,
        // and who has the pins connects them to the one that does.
        let light = match &config.beam {
            Some(beam) => match Laser::new(beam) {
                Some(laser) => laser.pin(),
                None => return false,
            },
            None => 0,
        };
        let mut used = light;
        for (i, stepper) in config.steppers.iter().enumerate() {
            let Some(stepper) = Stepper::new(stepper) else {
                return false;
            };
            if i == E {
                used &= !light;
            }
            for pin in stepper.pins() {
                if used & pin != 0 {
                    return false;
                }
                used |= pin;
            }
        }
        if let Kinematics::Delta(delta) = &config.kinematics
            && !delta.is_sound()
        {
            return false;
        }
        config
            .shapers
            .iter()
            .all(|shaper| Shaped::fits(shaper, lag))
            && Smoothed::fits(config.pressure_smooth, lag)
    }

    /// The same with this room. The settings have to be sound, as `new` finds out.
    pub fn with(room: Filters, config: &MachineConfig, position: [f32; 3]) -> Self {
        let [x, y, z] = position.map(units);
        let position = [x, y, z, 0];
        let (lag, longest) = lateness(&config.shapers, config.pressure_smooth);
        let [a, b, c] = room.axes;
        let mut renderer = Self {
            kinematics: config.kinematics,
            apart: false,
            mesh: None,
            segment: None,
            ticks: 0,
            position,
            axes: [
                Shaped::new(a, &config.shapers[0], lag),
                Shaped::new(b, &config.shapers[1], lag),
                Shaped::new(c, &config.shapers[2], lag),
            ],
            extruder: Smoothed::new(room.extruder, config.pressure_smooth, lag),
            pressure_smooth: match config.pressure_advance {
                // Klipper smooths nothing without it, so nor is there anything to smooth.
                0.0 => 0.0,
                _ => config.pressure_smooth,
            },
            laser: config.beam.as_ref().and_then(Laser::new),
            lights: false,
            steppers: [0, 1, 2, 3]
                .map(|i| Stepper::new(&config.steppers[i]).expect("they have been looked at")),
            lag: lag as u32,
            tail: tail(lag, longest),
            shapers: config.shapers,
            longest_smooth: config.pressure_smooth,
            idle: u32::MAX,
            faults: Faults::default(),
            mark: 0,
        };
        renderer.extruder.set_window(renderer.pressure_smooth);
        renderer.reset(position);
        renderer
    }

    /// Lets go of its room. It is of no use after that.
    pub(crate) fn take_room(&mut self) -> Filters {
        Filters {
            axes: self.axes.each_mut().map(Shaped::take_room),
            extruder: self.extruder.take_room(),
        }
    }

    /// Calls the place where the machine rests `position`, in units.
    pub(crate) fn reset(&mut self, position: [i64; AXES]) {
        self.position = position;
        for (axis, position) in self.axes.iter_mut().zip(position) {
            axis.reset(position);
        }
        if let Some(laser) = &mut self.laser {
            laser.reset();
        }
        self.extruder.reset(match self.lights {
            true => 0,
            false => position[E],
        });
        for (stepper, position) in self.steppers.iter_mut().zip(motors(
            self.kinematics,
            self.apart,
            self.mesh.as_ref(),
            position,
        )) {
            stepper.reset(position);
        }
    }

    /// Has the laser work, or the extruder. The machine has to rest; say where it is
    /// afterwards. The light is not smoothed: it belongs to a place.
    pub(crate) fn set_lights(&mut self, lights: bool) {
        self.lights = lights && self.laser.is_some();
        if let Some(laser) = &mut self.laser {
            laser.put_away();
        }
        self.extruder.set_window(match self.lights {
            true => 0.0,
            false => self.pressure_smooth,
        });
    }

    /// Shapes the axes in another way from now on. The machine has to rest. `false` if a
    /// shaper takes too long, and all stays as it was then.
    pub(crate) fn set_shapers(&mut self, shapers: &[Shaper; 3]) -> bool {
        self.set_filters(shapers, self.longest_smooth)
    }

    /// How the axes are shaped.
    pub(crate) fn shapers(&self) -> [Shaper; 3] {
        self.shapers
    }

    fn set_filters(&mut self, shapers: &[Shaper; 3], smooth: f32) -> bool {
        let (lag, longest) = lateness(shapers, smooth);
        let window = match self.lights {
            true => 0.0,
            false => self.pressure_smooth,
        };
        if !shapers.iter().all(|shaper| Shaped::fits(shaper, lag))
            || !self.extruder.set(window, lag)
        {
            return false;
        }
        for (i, axis) in self.axes.iter_mut().enumerate() {
            axis.set(&shapers[i], lag);
            // The motors stay where they are.
            axis.reset(self.position[i]);
        }
        self.extruder.reset(match self.lights {
            true => 0,
            false => self.position[E],
        });
        (self.lag, self.tail) = (lag as u32, tail(lag, longest));
        (self.shapers, self.longest_smooth) = (*shapers, smooth);
        true
    }

    /// Has the extruder's motor go another way for each millimetre of filament from now on,
    /// or the other way round. The machine has to rest. `false` if it cannot go that far.
    pub(crate) fn set_filament(&mut self, steps_per_mm: f32, turned: bool) -> bool {
        self.steppers[E].set_scale(steps_per_mm, turned, self.position[E])
    }

    /// Smooths the extruder over another window from now on, in seconds: none for zero. The
    /// machine has to rest.
    pub(crate) fn set_smooth(&mut self, seconds: f32) {
        self.pressure_smooth = seconds;
        if seconds > self.longest_smooth {
            // Everything else has to wait for it.
            let shapers = self.shapers;
            self.set_filters(&shapers, seconds);
        }
        if !self.lights {
            self.extruder.set_window(seconds);
            // The motor stays where it is.
            self.extruder.reset(self.position[E]);
        }
    }

    /// Has X, Y and Z stand for the first three motors, or for the head again. The
    /// machine has to rest; say where it is afterwards.
    pub(crate) fn set_apart(&mut self, apart: bool) {
        self.apart = apart;
    }

    /// Follows a bed that is not flat, or no longer does. The machine has to rest;
    /// say where it is afterwards.
    pub(crate) fn set_mesh(&mut self, mesh: Option<Mesh>) {
        self.mesh = mesh;
    }

    /// The bed that is being followed.
    pub(crate) fn mesh(&self) -> Option<&Mesh> {
        self.mesh.as_ref()
    }

    /// Where the motors are for the plan's place, in millimetres.
    pub(crate) fn motors(&self) -> [f32; AXES] {
        motors(
            self.kinematics,
            self.apart,
            self.mesh.as_ref(),
            self.position,
        )
        .map(millimetres)
    }

    /// Whether every pulse of the plan so far is out.
    pub fn is_settled(&self) -> bool {
        self.segment.is_none()
            && !self.laser.as_ref().is_some_and(Laser::is_burning)
            && self.idle >= self.tail
            && self.steppers.iter().all(Stepper::is_there)
    }

    /// The mark of the move being made, or made last.
    pub fn mark(&self) -> u32 {
        self.mark
    }

    /// Says that the machine has got to `mark` without moving.
    pub(crate) fn set_mark(&mut self, mark: u32) {
        self.mark = mark;
    }

    /// Where the plan has got to, in units. The motors are a little behind.
    pub(crate) fn position(&self) -> [i64; AXES] {
        self.position
    }

    /// How long after the end of the plan the last pulse is out, in seconds.
    pub fn tail(&self) -> f32 {
        self.tail as f32 / SAMPLE_HZ as f32
    }

    /// How far the motors are behind the plan on average, in seconds.
    pub fn lag(&self) -> f32 {
        self.lag as f32 / SAMPLE_HZ as f32
    }

    /// Stops dead.
    pub(crate) fn halt(&mut self) {
        self.segment = None;
        self.idle = self.tail;
        self.reset(self.position);
    }

    /// Slows down to a stop from here in a straight line, whatever the plan
    /// was, at `accel` mm/s². For when a switch says that this is far enough.
    /// Returns where that is, in units.
    pub(crate) fn brake(&mut self, accel: f32) -> [i64; AXES] {
        let Some(segment) = &mut self.segment else {
            return self.position;
        };
        let ticks = self.ticks.min(segment.ticks);
        let speed = segment.speed_at(ticks).max(0.0);
        *segment = Segment {
            start: segment.at(ticks).0,
            speed,
            half_accel: -0.5 * accel,
            beam: [0.0; 2],
            ticks: (speed / accel * crate::TICK_HZ as f32) as u32,
            ends_moving: false,
            ..*segment
        };
        self.ticks = 0;
        segment.at(segment.ticks).0
    }

    /// What has gone wrong so far.
    pub fn faults(&self) -> Faults {
        self.faults
    }

    /// Steps each motor has taken, forwards less backwards.
    pub fn steps(&self) -> [i64; AXES] {
        [0, 1, 2, 3].map(|i| self.steppers[i].count())
    }

    /// How many steps each motor still has to go to where it is meant to be.
    pub fn owes(&self) -> [f32; AXES] {
        [0, 1, 2, 3].map(|i| self.steppers[i].owes())
    }

    /// Fills `out` with pulses, one word for each microsecond, taking segments
    /// from `next` as it goes. With nothing to do the machine is held still.
    ///
    /// Only whole samples are rendered: `out` should be a multiple of
    /// [`SLOTS_PER_SAMPLE`] long, and what is over is held still too.
    pub fn render(&mut self, out: &mut [u16], mut next: impl FnMut() -> Option<Segment>) {
        let (samples, rest) = out.as_chunks_mut::<SLOTS_PER_SAMPLE>();
        for out in samples {
            self.sample(out, &mut next);
        }
        let count = if self.lights { E } else { AXES };
        rest.fill(
            self.steppers[..count]
                .iter()
                .fold(0, |word, s| word | s.level()),
        );
    }

    fn sample(
        &mut self,
        out: &mut [u16; SLOTS_PER_SAMPLE],
        next: &mut impl FnMut() -> Option<Segment>,
    ) {
        let (ahead, light) = self.advance(next);

        let mut position = self.position;
        for (axis, position) in self.axes.iter_mut().zip(&mut position) {
            *position = axis.next(*position);
        }
        out.fill(0);
        if let Some(laser) = self.laser.as_mut().filter(|_| self.lights) {
            let light = laser.next(light);
            laser.play(self.extruder.next(light), out);
        } else {
            let ahead = (ahead * UNITS_PER_MM) as i32;
            position[E] = self
                .extruder
                .next(self.position[E].wrapping_add(i64::from(ahead)));
        }

        let mut overrun = false;
        // The extruder's pins are not its own while there is light.
        let count = if self.lights { E } else { AXES };
        for (stepper, position) in self.steppers[..count].iter_mut().zip(motors(
            self.kinematics,
            self.apart,
            self.mesh.as_ref(),
            position,
        )) {
            overrun |= stepper.follow(position, out);
        }
        self.faults.overrun += u32::from(overrun);
    }

    /// Whether it is the laser that works.
    pub(crate) fn lights(&self) -> bool {
        self.lights
    }

    /// The laser, if there is one.
    pub(crate) fn laser(&self) -> Option<&Laser> {
        self.laser.as_ref()
    }

    /// The same, to change something about it.
    pub(crate) fn laser_mut(&mut self) -> Option<&mut Laser> {
        self.laser.as_mut()
    }

    /// Goes on by one sample of the plan. Returns how far filament is to be ahead of it,
    /// in millimetres, and the light that there is on average, from 0 to 1.
    fn advance(&mut self, next: &mut impl FnMut() -> Option<Segment>) -> (f32, f32) {
        let has_laser = self.lights;
        // Where in its segment the sample begins, and the light so far. A sample may have
        // the end of one line and the beginning of the next.
        let (mut from, mut light) = (self.ticks, 0.0);
        self.ticks = if self.segment.is_some() {
            self.ticks + TICKS_PER_SAMPLE
        } else {
            0
        };
        for _ in 0..PER_SAMPLE {
            match self.segment {
                Some(done) if self.ticks >= done.ticks => {
                    if has_laser {
                        light += done.light(from.min(done.ticks), done.ticks);
                        from = 0;
                    }
                    self.ticks -= done.ticks;
                    self.segment = next();
                    if self.segment.is_none() {
                        self.position = done.at(done.ticks).0;
                        self.idle = 0;
                        self.faults.starved += u32::from(done.ends_moving);
                    }
                }
                Some(_) => break,
                None => {
                    (self.ticks, from) = (0, 0);
                    self.segment = next();
                    if self.segment.is_none() {
                        break;
                    }
                }
            }
        }
        let Some(segment) = &self.segment else {
            self.idle = self.idle.saturating_add(1);
            return (0.0, light / TICKS_PER_SAMPLE as f32);
        };
        self.mark = segment.mark;
        let to = self.ticks.min(segment.ticks);
        if has_laser {
            light += segment.light(from.min(to), to);
        }
        let (position, feed) = segment.at(to);
        self.position = position;
        (feed * segment.advance, light / TICKS_PER_SAMPLE as f32)
    }
}

/// Where the motors have to be for the axes to be at `position`.
fn motors(
    kinematics: Kinematics,
    apart: bool,
    mesh: Option<&Mesh>,
    position: [i64; AXES],
) -> [i64; AXES] {
    if apart {
        return position;
    }
    let [x, mut y, mut z, e] = position;
    if let Some(mesh) = mesh {
        let by = units(mesh.add(millimetres(x), millimetres(y), millimetres(z)));
        match mesh.is_belt() {
            true => y += by,
            false => z += by,
        }
    }
    let position = [x, y, z, e];
    match kinematics {
        Kinematics::Delta(delta) => {
            let [a, b, c] = delta.rise(millimetres(x), millimetres(y)).map(units);
            [z + a, z + b, z + c, e]
        }
        Kinematics::Cartesian => position,
        Kinematics::CoreXy => [x + y, x - y, z, e],
        Kinematics::CoreXz => [x + z, y, x - z, e],
        Kinematics::HybridCoreXy => [x - y, y, z, e],
        Kinematics::HybridCoreXz => [x - z, y, z, e],
    }
}
