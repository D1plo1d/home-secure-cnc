// SPDX-License-Identifier: AGPL-3.0-or-later

use core::cell::Cell;

use crate::beam::{BeamConfig, Laser};
use crate::filter::{Shaped, Smoothed, lateness, share_out};
use crate::kinds::{Elbows, Pair, Share, cable, holds};
use crate::mesh::Corners;
use crate::out::{Out, Pulses};
use crate::own::{Along, Motors};
use crate::plan::MOST_ADVANCE;
use crate::room::{Filters, Room};
use crate::stepper::Stepper;
use crate::{
    AXES, E, SAMPLE_HZ, Segment, Shaper, StepperConfig, TICKS_PER_SAMPLE, UNITS_PER_MM, units,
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
    /// The motors turn three arms at the shoulder, from the elbows of which it hangs.
    Rotary(Elbows),
    /// The first motor and the third move a carriage each, and those X and Z by two arms.
    Deltesian(Pair),
    /// The first motor turns the bed, of which so many millimetres are a radian, and the second
    /// moves the head from its middle outwards.
    Polar(f32),
    /// The motors wind up cables that go from there to the head.
    Winch([[f32; 3]; 3]),
    /// Each motor goes by so much of X, Y and Z.
    Mix([Share; 3]),
}

/// What a motor goes by that is none of the first four.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goes {
    /// By itself: see [`Engine::set_off`](crate::Engine::set_off).
    Alone,
    /// So much of X, Y and Z.
    By(Share),
    /// A cable from there to the head.
    Cable([f32; 3]),
}

/// The most of those.
pub const LINES: usize = 4;

/// One of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// Its pins are those of the output words that nothing else has.
    pub stepper: StepperConfig,
    /// What it goes by.
    pub goes: Goes,
}

impl Kinematics {
    /// What each of the first three motors goes by: X, Y and Z, forwards or backwards. A delta
    /// has nothing like that.
    pub fn mix(&self) -> Option<[[f32; 3]; 3]> {
        const X: [f32; 3] = [1.0, 0.0, 0.0];
        const Y: [f32; 3] = [0.0, 1.0, 0.0];
        const Z: [f32; 3] = [0.0, 0.0, 1.0];
        Some(match self {
            Self::Cartesian => [X, Y, Z],
            Self::CoreXy => [[1.0, 1.0, 0.0], [1.0, -1.0, 0.0], Z],
            Self::CoreXz => [[1.0, 0.0, 1.0], Y, [1.0, 0.0, -1.0]],
            Self::HybridCoreXy => [[1.0, -1.0, 0.0], Y, Z],
            Self::HybridCoreXz => [[1.0, 0.0, -1.0], Y, Z],
            Self::Mix(all) => all.map(|share| share.of()),
            Self::Delta(_)
            | Self::Rotary(_)
            | Self::Deltesian(_)
            | Self::Polar(_)
            | Self::Winch(_) => return None,
        })
    }

    /// Whether the first motors move carriages of which each finds its own end, and the head is
    /// somewhere only once they all have. Which of them do.
    pub fn hangs(&self) -> Option<[bool; 3]> {
        match self {
            Self::Delta(_) | Self::Rotary(_) => Some([true; 3]),
            Self::Deltesian(_) => Some([true, false, true]),
            _ => None,
        }
    }

    /// Whether where the motors are takes more than sums to say: one of them by itself takes the
    /// head another way everywhere, or nowhere that it could go.
    pub fn is_curved(&self) -> bool {
        !matches!(
            self,
            Self::Cartesian
                | Self::CoreXy
                | Self::CoreXz
                | Self::HybridCoreXy
                | Self::HybridCoreXz
                | Self::Mix(_)
        )
    }

    /// Where the first three motors are, in millimetres, with the head there.
    pub fn motors(&self, at: [f32; 3]) -> [f32; 3] {
        let mut turned = 0;
        let [x, y, z] = at.map(units);
        let all = self.motors_at([x, y, z, 0], &mut turned);
        [all[0], all[1], all[2]].map(millimetres)
    }

    /// Where the head is with the first three motors there, if that takes more than sums.
    pub fn head(&self, motors: [f32; 3]) -> Option<[f32; 3]> {
        let [a, b, c] = motors;
        Some(match self {
            Self::Delta(delta) => delta.head(motors),
            Self::Rotary(elbows) => elbows.head(motors),
            Self::Deltesian(pair) => {
                let [x, z] = pair.head([a, c]);
                [x, b, z]
            }
            Self::Polar(radian) => {
                let angle = a / radian;
                [b * libm::cosf(angle), b * libm::sinf(angle), c]
            }
            Self::Winch(anchors) => crate::kinds::hold(anchors, motors),
            _ => return None,
        })
    }

    /// How much higher one carriage may be than another with the head anywhere within these.
    pub fn spread(&self, limits: &crate::Limits) -> f32 {
        let hangs = self.hangs().unwrap_or([true; 3]);
        let mut most = 0.0_f32;
        for z in [limits.min[2], limits.max[2]] {
            for i in 0..24 {
                let angle = i as f32 * core::f32::consts::PI / 12.0;
                // Those of a box are as far out as its sides.
                let at = [libm::cosf(angle), libm::sinf(angle)];
                let at = [0, 1].map(|i| at[i] * limits.max[i]);
                if !limits
                    .round
                    .is_none_or(|round| round.reaches([at[0], at[1], z]))
                {
                    continue;
                }
                let all = self.motors([at[0], at[1], z]);
                let mine = || (0..3).filter(|i| hangs[*i]).map(|i| all[i]);
                most = most.max(mine().fold(f32::MIN, f32::max) - mine().fold(f32::MAX, f32::min));
            }
        }
        most
    }

    fn is_sound(&self) -> bool {
        match self {
            Self::Delta(delta) => delta.is_sound(),
            Self::Rotary(elbows) => elbows.is_sound(),
            Self::Deltesian(pair) => pair.is_sound(),
            Self::Polar(radian) => (0.01..=2000.0).contains(radian),
            Self::Winch(anchors) => {
                anchors.iter().flatten().all(|at| at.abs() <= 10_000.0) && holds(anchors)
            }
            Self::Mix(all) => crosses(*all),
            _ => true,
        }
    }

    /// Where the first four motors have to be for the axes to be at `position`, in units. `turned`
    /// is where a bed that turns was last: it goes on from there.
    fn motors_at(&self, position: [i64; AXES], turned: &mut i64) -> [i64; AXES] {
        let [x, y, z, e] = position;
        let here = || [x, y, z].map(millimetres);
        match self {
            Self::Delta(delta) => {
                let [a, b, c] = delta.rise(millimetres(x), millimetres(y)).map(units);
                [z + a, z + b, z + c, e]
            }
            Self::Cartesian => position,
            Self::CoreXy => [x + y, x - y, z, e],
            Self::CoreXz => [x + z, y, x - z, e],
            Self::HybridCoreXy => [x - y, y, z, e],
            Self::HybridCoreXz => [x - z, y, z, e],
            Self::Rotary(elbows) => {
                let [a, b, c] = elbows.turns(here()).map(units);
                [a, b, c, e]
            }
            Self::Deltesian(pair) => {
                let [a, b] = pair.rise(millimetres(x)).map(units);
                [z + a, y, z + b, e]
            }
            Self::Polar(radian) => {
                let [x, y, _] = here();
                let away = libm::sqrtf(x * x + y * y);
                // In the very middle any way is right.
                if away >= crate::kinds::MIDDLE {
                    let once = units(core::f32::consts::TAU * radian);
                    let is = units(libm::atan2f(y, x) * radian);
                    let behind = *turned - is + once / 2;
                    *turned = is + behind.div_euclid(once) * once;
                }
                [*turned, units(away), z, e]
            }
            Self::Winch(anchors) => {
                let at = here();
                let [a, b, c] = [0, 1, 2].map(|i| units(cable(&anchors[i], at)));
                [a, b, c, e]
            }
            Self::Mix(all) => {
                let [a, b, c] = all.map(|share| share.at([x, y, z]));
                [a, b, c, e]
            }
        }
    }

    /// How far X, Y and Z go when one of the first three motors goes a millimetre and the
    /// others stand still.
    pub fn alone(&self, motor: usize) -> [f32; 3] {
        let mut out = [0.0; 3];
        if let Self::Mix(all) = self {
            // What the others stand still for is what the first is alone.
            let [a, b, c] = all.map(|share| share.of());
            let others = [[b, c], [c, a], [a, b]][motor];
            let [p, q] = others;
            let across = [
                p[1] * q[2] - p[2] * q[1],
                p[2] * q[0] - p[0] * q[2],
                p[0] * q[1] - p[1] * q[0],
            ];
            let by: f32 = [a, b, c][motor]
                .iter()
                .zip(across)
                .map(|(a, b)| a * b)
                .sum();
            // With the second of two carriages in use these three may not say where the head is.
            return match libm::fabsf(by) > 1e-6 {
                true => across.map(|to| to / by),
                false => out,
            };
        }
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

    /// The first motors that have to turn for an axis to move, as bits.
    pub fn pulls(&self, axis: usize) -> u8 {
        match (self, axis) {
            (Self::Deltesian(_), 1) => return 0b010,
            (Self::Deltesian(_), _) => return 0b101,
            (Self::Polar(_), 2) => return 0b100,
            (Self::Polar(_), _) => return 0b011,
            _ => {}
        }
        self.mix().map_or(0b111, |mix| {
            let mine = mix.iter().enumerate().filter(|(_, by)| by[axis] != 0.0);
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
    /// Those that go by something of their own.
    pub more: [Option<Line>; LINES],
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

/// Whether motors that go by these bring a head everywhere.
pub fn moves_everywhere(first: &[Share; 3], more: &[Option<Share>; LINES]) -> bool {
    let all = || first.iter().chain(more.iter().flatten()).copied();
    all().any(|a| all().any(|b| all().any(|c| crosses([a, b, c]))))
}

/// Whether three motors that go by these bring a head everywhere.
fn crosses(all: [Share; 3]) -> bool {
    let [a, b, c] = all.map(|share| share.of());
    let whole = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    libm::fabsf(whole) > 1e-3
}

impl MachineConfig {
    /// The lines whose motors have to turn for an axis to move, as bits: the first four, and those
    /// of [`Self::more`].
    pub fn pulls(&self, axis: usize) -> u8 {
        let more = self.more.iter().enumerate().filter(|(_, line)| {
            line.is_some_and(|line| match line.goes {
                Goes::Alone => false,
                Goes::By(share) => share.of()[axis] != 0.0,
                Goes::Cable(_) => true,
            })
        });
        more.fold(self.kinematics.pulls(axis), |all, (i, _)| {
            all | 1 << (AXES + i)
        })
    }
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
    heights: Room<f32>,
    /// How high it is around the head, if that has to be worked out.
    corners: Cell<Option<Corners>>,
    /// Where a bed that turns is, in units.
    turned: i64,
    segment: Option<Segment>,
    ticks: u32,
    position: [i64; AXES],
    filters: Filters,
    axes: [Shaped; 3],
    extruder: Smoothed,
    /// The window that the extruder is smoothed over while there is pressure advance.
    pressure_smooth: f32,
    laser: Option<Laser>,
    /// Whether it is the laser that works, and not the extruder. Its light goes through the
    /// extruder's filter then, and so is as late as the head.
    lights: bool,
    steppers: [Stepper; AXES],
    more: [Option<(Stepper, Goes)>; LINES],
    has_more: bool,
    /// Those that go by themselves, if there are any.
    own: Room<Motors>,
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
    fine: Fine,
}

/// Where the first two motors are in the middle and at the end of what was rendered last: steps so far, and the part of
/// one that they still have to go, 2^-24 of one at a time.
pub type Fine = [[i64; 2]; 2];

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
        for line in config.more.iter().flatten() {
            let Some(stepper) = Stepper::new(&line.stepper) else {
                return false;
            };
            for pin in stepper.pins() {
                if (used | light) & pin != 0 {
                    return false;
                }
                used |= pin;
            }
        }
        if !config.kinematics.is_sound() {
            return false;
        }
        config
            .shapers
            .iter()
            .all(|shaper| Shaped::fits(shaper, lag))
            && Smoothed::fits(config.pressure_smooth, lag)
    }

    /// Whether its filters have enough with room for so many numbers: [`Filters`].
    pub(crate) fn has_room(config: &MachineConfig, room: usize) -> bool {
        let (lag, _) = lateness(&config.shapers, config.pressure_smooth);
        let mut axes = config
            .shapers
            .each_ref()
            .map(|shaper| Shaped::new(shaper, lag));
        share_out(
            &mut axes,
            &mut Smoothed::new(config.pressure_smooth, lag),
            room,
        )
    }

    /// The same with this room. The settings have to be sound, as `new` finds out.
    pub fn with(room: Filters, config: &MachineConfig, position: [f32; 3]) -> Self {
        Self::with_own(room, Room::default(), Room::default(), config, position)
    }

    /// The same with room for motors that go by themselves.
    pub(crate) fn with_own(
        room: Filters,
        own: Room<Motors>,
        heights: Room<f32>,
        config: &MachineConfig,
        position: [f32; 3],
    ) -> Self {
        let [x, y, z] = position.map(units);
        let position = [x, y, z, 0];
        let (lag, longest) = lateness(&config.shapers, config.pressure_smooth);
        let mut renderer = Self {
            kinematics: config.kinematics,
            apart: false,
            mesh: None,
            heights,
            corners: Cell::new(None),
            turned: 0,
            segment: None,
            ticks: 0,
            position,
            filters: room,
            axes: config
                .shapers
                .each_ref()
                .map(|shaper| Shaped::new(shaper, lag)),
            extruder: Smoothed::new(config.pressure_smooth, lag),
            pressure_smooth: match config.pressure_advance {
                // Klipper smooths nothing without it, so nor is there anything to smooth.
                0.0 => 0.0,
                _ => config.pressure_smooth,
            },
            laser: config.beam.as_ref().and_then(Laser::new),
            lights: false,
            steppers: [0, 1, 2, 3]
                .map(|i| Stepper::new(&config.steppers[i]).expect("they have been looked at")),
            more: config.more.map(|line| {
                let line = line?;
                Some((Stepper::new(&line.stepper)?, line.goes))
            }),
            has_more: config.more.iter().any(Option::is_some),
            own,
            lag: lag as u32,
            tail: tail(lag, longest),
            shapers: config.shapers,
            longest_smooth: config.pressure_smooth,
            idle: u32::MAX,
            faults: Faults::default(),
            mark: 0,
            fine: [[0; 2]; 2],
        };
        let room = renderer.filters.0.len();
        let has_room = share_out(&mut renderer.axes, &mut renderer.extruder, room);
        assert!(has_room, "`has_room` was asked first");
        renderer.extruder.set_window(renderer.pressure_smooth);
        renderer.reset(position);
        renderer
    }

    /// How many numbers there is room for in its filters.
    pub(crate) fn remembers(&self) -> usize {
        self.filters.0.len()
    }

    /// Lets go of its room. It is of no use after that.
    pub(crate) fn take_room(&mut self) -> Filters {
        core::mem::take(&mut self.filters)
    }

    /// Calls the place where the machine rests `position`, in units.
    pub(crate) fn reset(&mut self, position: [i64; AXES]) {
        self.position = position;
        for (axis, position) in self.axes.iter_mut().zip(position) {
            axis.reset(&mut self.filters.0, position);
        }
        if let Some(laser) = &mut self.laser {
            laser.reset();
        }
        let filament = if self.lights { 0 } else { position[E] };
        self.extruder.reset(&mut self.filters.0, filament);
        let bent = self.bent(position);
        let motors = self.motors_at(bent);
        for (stepper, position) in self.steppers.iter_mut().zip(motors) {
            stepper.reset(position);
        }
        // With the first motors by themselves these hold where they are.
        let holds = self.apart;
        for (stepper, goes) in self.more.iter_mut().flatten() {
            // One that goes by itself has nothing to do with any of this.
            if *goes != Goes::Alone {
                stepper.reset(if holds { 0 } else { goes.at(bent) });
            }
        }
    }

    /// Where the head has to be for a bed that is not flat.
    fn bent(&self, position: [i64; AXES]) -> [i64; AXES] {
        let [x, mut y, mut z, e] = position;
        if let Some(mesh) = self.mesh.as_ref().filter(|_| !self.apart) {
            let at = [x, y, z].map(millimetres);
            let mut corners = self.corners.get();
            let by = units(mesh.add_near(&self.heights, at, &mut corners));
            self.corners.set(corners);
            match mesh.is_belt() {
                true => y += by,
                false => z += by,
            }
        }
        [x, y, z, e]
    }

    /// Where the motors have to be for the head to be there.
    fn motors_at(&mut self, bent: [i64; AXES]) -> [i64; AXES] {
        match self.apart {
            true => bent,
            false => self.kinematics.motors_at(bent, &mut self.turned),
        }
    }

    /// Has the motors go by X, Y and Z in another way from now on, those of [`Kinematics::Mix`] and
    /// those that are none of the first four. The machine has to rest; say where it is afterwards.
    pub(crate) fn set_shares(
        &mut self,
        first: [Share; 3],
        more: [Option<Share>; LINES],
        anyhow: bool,
    ) -> bool {
        let is_sound = anyhow || moves_everywhere(&first, &more);
        if !matches!(self.kinematics, Kinematics::Mix(_)) || !is_sound {
            return false;
        }
        self.kinematics = Kinematics::Mix(first);
        for (line, share) in self.more.iter_mut().zip(more) {
            if let (Some((_, goes)), Some(share)) = (line, share)
                && *goes != Goes::Alone
            {
                *goes = Goes::By(share);
            }
        }
        true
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
        let (mut axes, mut extruder) = (self.axes.clone(), self.extruder.clone());
        let all = axes.iter_mut().zip(shapers);
        let fits = all.fold(true, |fits, (axis, shaper)| axis.set(shaper, lag) && fits)
            && extruder.set(window, lag)
            && share_out(&mut axes, &mut extruder, self.filters.0.len());
        if !fits {
            return false;
        }
        (self.axes, self.extruder) = (axes, extruder);
        for (axis, position) in self.axes.iter_mut().zip(self.position) {
            // The motors stay where they are.
            axis.reset(&mut self.filters.0, position);
        }
        let filament = if self.lights { 0 } else { self.position[E] };
        self.extruder.reset(&mut self.filters.0, filament);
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
            self.extruder.reset(&mut self.filters.0, self.position[E]);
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
        self.corners.set(None);
    }

    /// Room for how high it is, which may only be changed while none is followed.
    pub(crate) fn heights_mut(&mut self) -> &mut Room<f32> {
        &mut self.heights
    }

    /// See [`Self::heights_mut`].
    pub(crate) fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// The bed that is being followed.
    pub(crate) fn mesh(&self) -> Option<&Mesh> {
        self.mesh.as_ref()
    }

    /// Where the motors are for the plan's place, in millimetres.
    pub(crate) fn motors(&self) -> [f32; AXES] {
        let bent = self.bent(self.position);
        let mut turned = self.turned;
        let all = match self.apart {
            true => bent,
            false => self.kinematics.motors_at(bent, &mut turned),
        };
        all.map(millimetres)
    }

    /// Whether every pulse of the plan so far is out.
    pub fn is_settled(&self) -> bool {
        self.segment.is_none()
            && !self.laser.as_ref().is_some_and(Laser::is_burning)
            && self.idle >= self.tail
            && self.steppers.iter().all(Stepper::is_there)
            && self
                .more
                .iter()
                .flatten()
                // Those go on whatever the rest does.
                .all(|(stepper, goes)| *goes == Goes::Alone || stepper.is_there())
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
        if let Some(own) = self.own.first_mut() {
            own.halt();
            let at = own.all();
            for (line, at) in self.more.iter_mut().zip(at) {
                if let Some((stepper, Goes::Alone)) = line {
                    stepper.reset(at);
                }
            }
        }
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
        if let Some(own) = self.own.first_mut() {
            own.goes_on(segment.travel(ticks));
        }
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

    /// See [`Fine`].
    pub fn fine(&self) -> Fine {
        self.fine
    }

    /// How many steps each motor still has to go to where it is meant to be.
    pub fn owes(&self) -> [f32; AXES] {
        [0, 1, 2, 3].map(|i| self.steppers[i].owes())
    }

    /// Where the motors of [`MachineConfig::more`] are meant to be, in millimetres, and how many
    /// steps they still have to go there.
    pub fn others(&self) -> [Option<[f32; 2]>; LINES] {
        let bent = self.bent(self.position);
        core::array::from_fn(|i| {
            let (stepper, goes) = self.more[i].as_ref()?;
            let at = match (goes, self.own.first()) {
                (Goes::Alone, Some(own)) => own.all()[i],
                _ => goes.at(bent),
            };
            Some([millimetres(at), stepper.owes()])
        })
    }

    /// Those that go by themselves.
    pub(crate) fn own(&mut self) -> Option<&mut Motors> {
        self.own.first_mut()
    }

    /// Has one of them come to rest from where it is.
    pub(crate) fn brake_own(&mut self, line: usize, accel: f32) {
        let behind = [self.lag, TICKS_PER_SAMPLE];
        if let Some(own) = self.own.first_mut() {
            own.brake(line, accel, behind);
        }
    }

    /// Whether one of them is where it was to go, with its last pulse out: as long after that as
    /// the head [`Self::is_settled`], so that a pause is as long after either.
    pub(crate) fn is_there(&self, line: usize) -> bool {
        let is_there = |own: &Motors| own.is_there(line, self.tail);
        self.own.first().is_none_or(is_there)
            && self.more[line].as_ref().is_none_or(|(s, _)| s.is_there())
    }

    /// Calls the place where one of them rests that, in units.
    pub(crate) fn set_own(&mut self, line: usize, at: i64) {
        if let (Some(own), Some((stepper, Goes::Alone))) =
            (self.own.first_mut(), &mut self.more[line])
        {
            own.set(line, at);
            stepper.reset(at);
        }
    }

    pub(crate) fn take_own(&mut self) -> Room<Motors> {
        core::mem::take(&mut self.own)
    }

    /// Fills `out` with pulses, one word for each microsecond, taking segments
    /// from `next` as it goes. With nothing to do the machine is held still.
    ///
    /// Only whole samples are rendered: `out` should be a multiple of
    /// [`SLOTS_PER_SAMPLE`] long, and what is over is held still too.
    pub fn render(
        &mut self,
        out: &mut (impl Out + ?Sized),
        mut next: impl FnMut() -> Option<Segment>,
    ) {
        self.render_all(out, || (next(), None));
    }

    /// The same, where a segment comes with what it has for motors that go by themselves.
    pub(crate) fn render_all(
        &mut self,
        out: &mut (impl Out + ?Sized),
        mut next: impl FnMut() -> (Option<Segment>, Option<Along>),
    ) {
        let half = out.samples() / 2;
        for i in 0..out.samples() {
            self.sample(&mut out.sample(i), &mut next);
            if i + 1 == half {
                self.fine = [0, 1].map(|motor| [self.steppers[motor].fine(); 2]);
            }
        }
        for (motor, [_, end]) in self.fine.iter_mut().enumerate() {
            *end = self.steppers[motor].fine();
        }
        let count = if self.lights { E } else { AXES };
        let more = self.more.iter().flatten().map(|(stepper, _)| stepper);
        let all = self.steppers[..count].iter().chain(more);
        out.still(all.fold(0, |word, s| word | s.level()));
    }

    fn sample(
        &mut self,
        out: &mut impl Pulses,
        next: &mut impl FnMut() -> (Option<Segment>, Option<Along>),
    ) {
        let (ahead, light) = self.advance(next);

        let mut position = self.position;
        for (axis, position) in self.axes.iter_mut().zip(&mut position) {
            *position = axis.next(&mut self.filters.0, *position);
        }
        if let Some(laser) = self.laser.as_mut().filter(|_| self.lights) {
            let light = laser.next(light);
            laser.play(self.extruder.next(&mut self.filters.0, light), out);
        } else {
            let ahead = (ahead * UNITS_PER_MM) as i32;
            position[E] = self.extruder.next(
                &mut self.filters.0,
                self.position[E].wrapping_add(i64::from(ahead)),
            );
        }

        let mut overrun = false;
        // The extruder's pins are not its own while there is light.
        let count = if self.lights { E } else { AXES };
        let bent = self.bent(position);
        let motors = self.motors_at(bent);
        for (stepper, position) in self.steppers[..count].iter_mut().zip(motors) {
            overrun |= stepper.follow(position, out);
        }
        if self.has_more {
            overrun |= self.further(bent, out);
        }
        self.faults.overrun += u32::from(overrun);
    }

    /// The same for the motors that are none of the first four. Few machines have any.
    #[inline(never)]
    fn further(&mut self, bent: [i64; AXES], out: &mut impl Pulses) -> bool {
        let mut overrun = false;
        let mut own = self.own.first_mut();
        if let Some(own) = &mut own {
            if let Some(segment) = &self.segment {
                own.go(segment.travel(self.ticks.min(segment.ticks)));
            }
            own.next(TICKS_PER_SAMPLE);
        }
        for (i, line) in self.more.iter_mut().enumerate() {
            let Some((stepper, goes)) = line else {
                continue;
            };
            let to = match (*goes, &own) {
                (Goes::Alone, Some(own)) => own.at(i, self.lag),
                (Goes::Alone, None) => continue,
                _ if self.apart => 0,
                (goes, _) => goes.at(bent),
            };
            overrun |= stepper.follow(to, out);
        }
        overrun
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
    fn advance(
        &mut self,
        next: &mut impl FnMut() -> (Option<Segment>, Option<Along>),
    ) -> (f32, f32) {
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
                    let along;
                    (self.segment, along) = next();
                    if let Some(own) = self.own.first_mut() {
                        own.ends(done.travel(done.ticks));
                        own.begins(along, self.ticks);
                        own.rests(self.segment.is_none());
                    }
                    if self.segment.is_none() {
                        self.position = done.at(done.ticks).0;
                        self.idle = 0;
                        self.faults.starved += u32::from(done.ends_moving);
                    }
                }
                Some(_) => break,
                None => {
                    (self.ticks, from) = (0, 0);
                    let along;
                    (self.segment, along) = next();
                    if let Some(own) = self.own.first_mut() {
                        own.begins(along, 0);
                        own.rests(self.segment.is_none());
                    }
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

impl Goes {
    /// Where such a motor has to be for the head to be there, in units.
    fn at(&self, [x, y, z, _]: [i64; AXES]) -> i64 {
        match self {
            // Where that is `Motors` knows.
            Self::Alone => 0,
            Self::By(share) => share.at([x, y, z]),
            Self::Cable(anchor) => units(cable(anchor, [x, y, z].map(millimetres))),
        }
    }
}
