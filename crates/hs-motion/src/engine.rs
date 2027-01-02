// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::glide::{Glide, Gliding};
use crate::own::{AxisLimits, Free, Owns};
use crate::plan::Queued;
use crate::plan::{Limits, Move, Pace, Planner, Refused};
use crate::render::{Faults, Fine, LINES, MachineConfig, Renderer};
use crate::room::{ASIDE, Room, Rooms};
use crate::sweep::{Sweep, Sweeping};
use crate::{AXES, Bed, Crooked, Mesh, Out, Shaper, Share, millimetres, units};

/// Settings of an [`Engine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineConfig {
    /// The machine.
    pub machine: MachineConfig,
    /// What it may do.
    pub limits: Limits,
    /// Seconds of motion to have queued before setting off, so that the first
    /// moves are not taken as if they were the last.
    pub start: f32,
    /// Set off anyway after this many seconds.
    pub patience: f32,
}

impl EngineConfig {
    /// Whether an engine can be made of it, for a machine at rest at `position`.
    pub fn is_sound(&self, position: [f32; 3]) -> bool {
        self.start >= 0.0
            && self.patience >= 0.0
            && Planner::<3>::is_sound(&self.limits, position)
            && Renderer::is_sound(&self.machine)
    }

    /// How moves are planned unless a program says otherwise.
    pub fn pace(&self) -> Pace {
        Pace {
            advance: self.machine.pressure_advance,
            ..self.limits.pace()
        }
    }
}

/// Planner and renderer together, with room for `N` queued moves.
///
/// Moves are settled only as the renderer comes to them, so each has all the
/// look-ahead there is by then. That puts the planner's work inside
/// [`Self::render`]; a device whose rendering must never wait keeps the two
/// apart, with a short ring of [`Segment`](crate::Segment)s between them (`docs/motion.md`).
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Engine<const N: usize> {
    planner: Planner<N>,
    renderer: Renderer,
    start: f32,
    patience: u32,
    waited: u32,
    running: bool,
    /// Nothing comes after what is queued, as far as anybody knows.
    going: bool,
    /// Moves made in the middle of a hold, before going back to the others.
    aside: Option<Planner<ASIDE>>,
    /// Room for those while there are none.
    room: Room<Queued>,
    /// Samples for which a motor has waited for the next move to set off by itself.
    alone: u32,
    /// The head is being shaken, and how the axes are shaped otherwise.
    sweeping: Option<(Drives, [Shaper; 3])>,
}

/// What moves the head that is no plan.
#[derive(Clone, Debug)]
enum Drives {
    Shakes(Sweeping),
    Glides(Gliding),
}

impl<const N: usize> Engine<N> {
    /// An engine for a machine at rest at `position`, in millimetres. `None`
    /// if the settings make no sense.
    #[cfg(not(feature = "lent"))]
    pub fn new(config: &EngineConfig, position: [f32; 3]) -> Option<Self> {
        Self::with(Rooms::new(N), config, position).ok()
    }

    /// The same with this room, which has to be for `N` moves. Without sense in the settings
    /// it comes back.
    #[expect(
        clippy::result_large_err,
        reason = "whoever gave the room wants it back"
    )]
    pub fn with(rooms: Rooms, config: &EngineConfig, position: [f32; 3]) -> Result<Self, Rooms> {
        let has_room = Renderer::has_room(&config.machine, rooms.filters.0.len());
        match has_room && config.is_sound(position) {
            true => Ok(Self::sound(rooms, config, position)),
            false => Err(rooms),
        }
    }

    /// The same for settings that are known to [make sense](EngineConfig::is_sound). On its own,
    /// and straight to where it goes, for the stack that it takes.
    #[inline(never)]
    pub fn sound(rooms: Rooms, config: &EngineConfig, position: [f32; 3]) -> Self {
        let owns = rooms.owns;
        let mut planner = Planner::with(rooms.queue, owns.plans, config.limits, position);
        planner.set_pace(config.pace());
        Self {
            planner,
            renderer: Renderer::with_own(
                rooms.filters,
                owns.motors,
                owns.bed,
                &config.machine,
                position,
            ),
            start: config.start,
            patience: (config.patience * crate::SAMPLE_HZ as f32) as u32,
            waited: 0,
            running: false,
            going: false,
            aside: None,
            room: rooms.aside,
            sweeping: None,
            alone: 0,
        }
    }

    /// Whether what it remembers of the way is enough for another machine's filters.
    pub fn has_room(&self, config: &EngineConfig) -> bool {
        Renderer::has_room(&config.machine, self.renderer.remembers())
    }

    /// Forgets every move and starts again from rest there, in units.
    fn abandon(&mut self, at: [i64; AXES]) {
        self.planner.abandon(at);
        self.own_is();
    }

    /// Has the planner know where those are that go by themselves.
    fn own_is(&mut self) {
        if let (Some(plans), Some(own)) = (self.planner.own.first_mut(), self.renderer.own()) {
            plans.abandon(own.all());
        }
    }

    // ---- Motors that go by themselves ----

    /// Has a motor of [`Goes::Alone`](crate::Goes) go so far by itself, in millimetres, that fast,
    /// and at once if `accel` is zero. It sets off when the next move does, or a little later if
    /// there is none, or with [`Self::set_off`]. It has to have been [there](Self::is_there).
    /// `false` if there is no room for such motors.
    pub fn go_alone(&mut self, line: usize, by: f32, speed: f32, accel: f32) -> bool {
        let (Some(plans), Some(own)) = (self.planner.own.first_mut(), self.renderer.own()) else {
            return false;
        };
        own.free(line, Free::new(by, speed, accel));
        plans.begin(line);
        self.alone = 0;
        true
    }

    /// Those that wait for the next move set off now.
    pub fn set_off(&mut self) {
        if let Some(own) = self.renderer.own() {
            own.set_off();
        }
        if let Some(plans) = self.planner.own.first_mut() {
            plans.takes_begins();
        }
    }

    /// Whether such a motor is where it was to go by itself.
    pub fn is_there(&self, line: usize) -> bool {
        self.renderer.is_there(line)
    }

    /// Has one that is on its way come to rest, that hard, or at once if that is zero.
    pub fn brake_alone(&mut self, line: usize, accel: f32) {
        self.renderer.brake_own(line, accel);
    }

    /// Where all of those are meant to be now, in millimetres.
    pub fn alone(&mut self) -> [f32; LINES] {
        let own = self.renderer.own();
        own.map_or([0.0; LINES], |own| own.all().map(millimetres))
    }

    /// Calls the place where one rests that, in millimetres. It has to be done with every move.
    pub fn set_alone(&mut self, line: usize, at: f32) {
        self.renderer.set_own(line, units(at));
        self.own_is();
    }

    /// Has one be another axis of the moves, or no longer. It has to be done with every move.
    pub fn set_axis(&mut self, line: usize, limits: Option<AxisLimits>) {
        self.own_is();
        if let Some(plans) = self.planner.own.first_mut() {
            plans.set_axis(line, limits);
        }
    }

    /// How far each of those axes goes with the move that is pushed next, in millimetres.
    pub fn carry(&mut self, by: [f32; LINES]) {
        if let Some(plans) = self.planner.own.first_mut() {
            plans.set_next(by);
        }
    }

    /// Lets go of its room, for another one. It is of no use after that.
    pub fn take_rooms(&mut self) -> Rooms {
        self.stay_there();
        Rooms {
            queue: self.planner.take_room(),
            aside: core::mem::take(&mut self.room),
            filters: self.renderer.take_room(),
            owns: Owns::new(
                self.planner.take_own(),
                self.renderer.take_own(),
                core::mem::take(self.renderer.heights_mut()),
            ),
        }
    }

    /// Forgets the moves made aside.
    fn stay_there(&mut self) {
        if let Some(mut aside) = self.aside.take() {
            self.room = aside.take_room();
        }
    }

    /// Has moves be made aside from now on, from where it is held.
    fn step_aside(&mut self) -> &mut Planner<ASIDE> {
        let (planner, room) = (&self.planner, &mut self.room);
        self.aside
            .get_or_insert_with(|| planner.aside(core::mem::take(room)))
    }

    /// Queues a move after the others.
    pub fn push(&mut self, wanted: Move) -> Result<(), Refused> {
        self.going = false;
        self.planner.push(wanted)
    }

    /// Queues a move after the others, to exactly there instead of [`Move::to`].
    pub fn push_exactly(&mut self, wanted: Move, to: [f64; 3]) -> Result<(), Refused> {
        self.going = false;
        self.planner.push_exactly(wanted, to)
    }

    /// How the moves queued next are planned.
    pub fn pace(&self) -> Pace {
        self.planner.pace()
    }

    /// Plans the moves queued from now on in another way, within the machine's limits.
    /// Pressure advance also takes a window to smooth it over: see [`Self::set_smooth`].
    pub fn set_pace(&mut self, pace: Pace) {
        self.planner.set_pace(pace);
    }

    /// Smooths the extruder over a window of so many seconds from now on, or not at all, as
    /// is right without pressure advance: up to 0.05 seconds. Nothing happens unless it is
    /// done with every move.
    pub fn set_smooth(&mut self, seconds: f32) {
        if self.is_done() {
            self.renderer.set_smooth(seconds.max(0.0));
        }
    }

    /// Shapes X, Y and Z in another way from now on. `false` if it cannot, because it is not
    /// done with every move, or because a shaper takes too long.
    pub fn set_shapers(&mut self, shapers: &[Shaper; 3]) -> bool {
        self.is_done() && self.renderer.set_shapers(shapers)
    }

    /// Shakes the head from where it rests, usually with no shaping meanwhile, and slows down when that is
    /// over. `false` if it cannot, because it is not done with every move, or because that makes
    /// no sense.
    pub fn shake(&mut self, how: Sweep) -> bool {
        let at = self.renderer.position();
        let sweeping = Sweeping::new(how, self.planner.limits(), at);
        let before = self.renderer.shapers();
        let Some(sweeping) = sweeping.filter(|_| self.is_done()) else {
            return false;
        };
        if !how.is_shaped {
            self.renderer.set_shapers(&[Shaper::NONE; 3]);
        }
        self.sweeping = Some((Drives::Shakes(sweeping), before));
        true
    }

    /// Goes along a line from where it rests, not shaped meanwhile. `false` if it cannot, because it is not done with every
    /// move, or because there is no room.
    pub fn glide(&mut self, how: Glide) -> bool {
        let at = self.renderer.position();
        let gliding = Gliding::new(how, self.planner.limits(), at);
        let Some(gliding) = gliding.filter(|_| self.is_done()) else {
            return false;
        };
        let before = self.renderer.shapers();
        self.renderer.set_shapers(&[Shaper::NONE; 3]);
        self.sweeping = Some((Drives::Glides(gliding), before));
        true
    }

    /// Where the first two motors are, of what was rendered last.
    pub fn fine(&self) -> Fine {
        self.renderer.fine()
    }

    /// Has it slow down now, if it is being shaken.
    pub fn stop_shaking(&mut self) {
        if let Some((Drives::Shakes(sweeping), _)) = &mut self.sweeping {
            sweeping.stop();
        }
    }

    /// At which frequency it is being shaken, in Hz, and whether there is no room to go on.
    pub fn shakes(&self) -> Option<(f32, bool)> {
        let Some((Drives::Shakes(sweeping), _)) = &self.sweeping else {
            return None;
        };
        Some((sweeping.hertz(), sweeping.is_short()))
    }

    /// The head is no longer shaken, and goes on from where that has left it.
    fn end_shaking(&mut self) {
        if let Some((_, before)) = self.sweeping.take() {
            let is_held = self.planner.is_held();
            self.renderer.set_shapers(&before);
            self.abandon(self.renderer.position());
            if is_held {
                self.planner.hold();
            }
        }
    }

    /// Has the extruder's motor take so many steps for each millimetre of filament from now
    /// on, and turn the other way round than it was set up with if `turned`. `false` if it
    /// cannot, because it is not done with every move, or because those are too many.
    pub fn set_filament(&mut self, steps_per_mm: f32, turned: bool) -> bool {
        self.is_done() && self.renderer.set_filament(steps_per_mm, turned)
    }

    /// Has other limits count for the moves that are queued next, with the pace that goes with
    /// them kept as far as it can be. `false`, and nothing changes, if it is not done with every
    /// move or they make no sense.
    pub fn set_limits(&mut self, limits: &Limits) -> bool {
        self.is_done() && self.planner.set_limits(limits)
    }

    /// Calls the filament that has gone in so far this much, in millimetres: for another
    /// motor. It has to be done with every move.
    pub fn set_fed(&mut self, fed: i64) {
        let mut at = self.renderer.position();
        at[crate::E] = fed;
        self.renderer.reset(at);
        self.abandon(at);
    }

    /// Whether [`Self::push`] would refuse a move for want of room.
    pub fn is_full(&self) -> bool {
        self.planner.is_full()
    }

    /// Whether about so many seconds of moves are queued.
    pub fn has_enough(&self, seconds: f32) -> bool {
        self.planner.has_enough(seconds)
    }

    /// Where the machine is going to end up, in millimetres.
    pub fn end(&self) -> [f32; 3] {
        self.planner.end()
    }

    /// The same, as exactly as it was given to [`Self::push_exactly`].
    pub fn exact_end(&self) -> [f64; 3] {
        self.planner.exact_end()
    }

    /// How much filament will have gone in by then, in millimetres.
    pub fn end_of_filament(&self) -> f64 {
        self.planner.end_of_filament()
    }

    /// Sets off without waiting for more moves.
    pub fn go(&mut self) {
        self.running = true;
        self.going = true;
    }

    /// Whether everything queued has been done and the machine is at rest.
    pub fn is_done(&self) -> bool {
        self.planner.is_empty() && self.renderer.is_settled() && self.sweeping.is_none()
    }

    /// Whether it has not set off yet to what is queued, if anything is.
    pub fn rests(&self) -> bool {
        self.renderer.is_settled()
    }

    /// Whether it is moving and will come to a stop within so many seconds unless there is
    /// another move.
    pub fn is_short(&self, seconds: f32) -> bool {
        self.running && !self.is_still() && self.planner.queued_seconds() < seconds
    }

    /// What has gone wrong so far.
    pub fn faults(&self) -> Faults {
        self.renderer.faults()
    }

    /// Steps each motor has taken, forwards less backwards.
    pub fn steps(&self) -> [i64; AXES] {
        self.renderer.steps()
    }

    /// How many steps each motor still has to go to where it is meant to be: less than
    /// one at rest, as a motor stands at whole steps only.
    pub fn owes(&self) -> [f32; AXES] {
        self.renderer.owes()
    }

    /// Where the motors of [`MachineConfig::more`] are meant to be, in millimetres, and how many
    /// steps they still have to go there.
    pub fn others(&self) -> [Option<[f32; 2]>; LINES] {
        self.renderer.others()
    }

    /// The mark of the move being made, or made last.
    pub fn mark(&self) -> u32 {
        self.renderer.mark()
    }

    /// Says that the machine has got to `mark` without moving.
    pub fn set_mark(&mut self, mark: u32) {
        self.renderer.set_mark(mark);
    }

    /// Where the head is meant to be now, in millimetres, and how much filament
    /// has gone in. The motors are a little behind.
    pub fn position(&self) -> [f32; AXES] {
        self.renderer.position().map(millimetres)
    }

    /// The same in the engine's own units, which tell also after a long time whether
    /// something moves: see [`millimetres`].
    pub fn place(&self) -> [i64; AXES] {
        self.renderer.position()
    }

    /// Queues a move that may end outside the machine, for finding out where
    /// the machine is.
    pub fn push_anywhere(&mut self, wanted: Move) -> Result<(), Refused> {
        self.planner.push_anywhere(wanted)
    }

    /// Slows down along the path to a stop, and stays there until
    /// [`Self::release`].
    pub fn hold(&mut self) {
        self.stop_shaking();
        self.planner.hold();
    }

    /// Whether the machine is at rest and will stay so: held, or done.
    pub fn is_still(&self) -> bool {
        self.planner.is_still()
            && self.renderer.is_settled()
            && self.sweeping.is_none()
            && self.aside.as_ref().is_none_or(Planner::is_empty)
    }

    /// Carries on after a hold. Moves made aside have to have brought the head
    /// back; filament that went in or out meanwhile stays so.
    pub fn release(&mut self) {
        if let Some(aside) = &self.aside {
            self.planner.follow_extruder(aside);
        }
        self.stay_there();
        self.planner.release();
        self.running = true;
    }

    /// Queues a move to make now, in the middle of a hold, once the machine
    /// [`Self::is_still`]: to get out of the way, say. The last such move has to
    /// bring the head back to where the first set off, unless the rest is given up with
    /// [`Self::clear`].
    pub fn push_aside(&mut self, wanted: Move) -> Result<(), Refused> {
        self.step_aside().push(wanted)
    }

    /// Has the moves queued from now on begin at `place`, in millimetres, as if the machine
    /// had been held there, although it rests somewhere else. Moves made aside have to
    /// bring it there before [`Self::release`]. It has to be done with every move.
    pub fn hold_elsewhere(&mut self, place: [f32; 3]) {
        self.stay_there();
        self.step_aside();
        let mut at = self.renderer.position();
        for i in 0..3 {
            at[i] = units(place[i]);
        }
        self.abandon(at);
        self.planner.hold();
    }

    /// Where the moves made aside end up, or else where the machine is held, in
    /// millimetres.
    pub fn held_at(&self) -> [f32; 3] {
        match &self.aside {
            Some(aside) => aside.end(),
            None => self.planner.rests_at(),
        }
    }

    /// Forgets every move queued. The machine has to be still.
    pub fn clear(&mut self) {
        self.stay_there();
        self.end_shaking();
        self.abandon(self.renderer.position());
        self.running = false;
    }

    /// Slows down to a stop from here in a straight line, at `accel` mm/s², and
    /// forgets every move queued: for when a switch says that this is far
    /// enough. Once it [`Self::is_done`], say where that is with
    /// [`Self::set_position`].
    pub fn brake(&mut self, accel: f32) {
        let end = self.renderer.brake(accel);
        self.stay_there();
        self.abandon(end);
        self.running = false;
    }

    /// Stops dead, now, wherever that is, and forgets every move queued. The
    /// motors may lose their place: for emergencies.
    pub fn halt(&mut self) {
        self.renderer.halt();
        self.clear();
    }

    /// Calls the place where the machine rests `position`, in millimetres. It
    /// has to be done with every move.
    pub fn set_position(&mut self, position: [f32; 3]) {
        let mut at = self.renderer.position();
        for i in 0..3 {
            at[i] = units(position[i]);
        }
        self.renderer.reset(at);
        self.abandon(at);
    }

    /// Has X, Y and Z stand for the first three motors instead of the head, for a
    /// machine whose motors move the head together to find its place; or for the
    /// head again. It has to be done with every move. Say where it is afterwards
    /// with [`Self::set_position`]: where each motor is, or where the head is.
    pub fn set_apart(&mut self, apart: bool) {
        self.renderer.set_apart(apart);
    }

    /// Has the motors go by X, Y and Z in another way from now on, on a machine with
    /// [`Kinematics::Mix`](crate::Kinematics), and those of
    /// [`MachineConfig::more`](crate::MachineConfig). Nothing moves for that; it has to be done with
    /// every move. `false` if the head could not go everywhere then, unless that is to be so `anyhow`.
    pub fn set_shares(
        &mut self,
        first: [Share; 3],
        more: [Option<Share>; LINES],
        anyhow: bool,
    ) -> bool {
        let is_sound = self.renderer.set_shares(first, more, anyhow);
        let [x, y, z, _] = self.renderer.position();
        self.set_position([x, y, z].map(millimetres));
        is_sound
    }

    /// Where the motors are meant to be now, in millimetres.
    pub fn motors(&self) -> [f32; AXES] {
        self.renderer.motors()
    }

    /// Follows a bed that is not flat, or no longer does. Nothing moves: the
    /// height that the head is at is another one from then on. It has to be done
    /// with every move.
    pub fn set_mesh(&mut self, mesh: Option<Mesh>) {
        let up = |mesh: &Mesh| if mesh.is_belt() { 1 } else { 2 };
        let [x, y, z, _] = self.position();
        let add = |mesh: &Mesh, [x, y, z]: [f32; 3]| mesh.add(self.renderer.heights(), x, y, z);
        let before = self
            .renderer
            .mesh()
            .map_or(0.0, |mesh| add(mesh, [x, y, z]));
        let mut now = [x, y, z];
        now[self.renderer.mesh().map_or(2, up)] += before;
        if let Some(mesh) = &mesh {
            let really = now[up(mesh)];
            // How much is added depends on the height it is added to, a little.
            for _ in 0..4 {
                now[up(mesh)] = really - add(mesh, now);
            }
        }
        self.renderer.set_mesh(mesh);
        self.set_position(now);
    }

    /// Where the last move ends really, with what the bed adds to it.
    pub fn bare_end(&self) -> [f64; 3] {
        let mut end = self.exact_end();
        if let Some(mesh) = self.renderer.mesh() {
            let [x, y, z] = end.map(|at| at as f32);
            let by = mesh.add(self.renderer.heights(), x, y, z);
            end[if mesh.is_belt() { 1 } else { 2 }] += f64::from(by);
        }
        end
    }

    /// Has it follow a bed as it was measured from the next [`Self::set_mesh`] on: [`Bed::mesh`]. It
    /// must not follow one now.
    pub fn shape_bed(
        &mut self,
        bed: &Bed,
        zero: Option<[f32; 2]>,
        measured: &mut [f32],
    ) -> Result<Mesh, Crooked> {
        match self.renderer.mesh() {
            Some(_) => Err(Crooked::Nonsense),
            None => bed.mesh(zero, measured, self.renderer.heights_mut()),
        }
    }

    /// The bed that is being followed.
    pub fn mesh(&self) -> Option<&Mesh> {
        self.renderer.mesh()
    }

    /// Whether the head may be there.
    pub fn reaches(&self, place: [f32; 3]) -> bool {
        self.planner.reaches(place)
    }

    /// The place nearest to one that the head may be at.
    pub fn nearest(&self, place: [f32; 3]) -> [f32; 3] {
        self.planner.nearest(place)
    }

    /// How long after the last move that is queued the last pulse is out, in seconds, and
    /// [`Self::is_done`] says so.
    pub fn tail(&self) -> f32 {
        self.renderer.tail()
    }

    /// How far the motors are behind the plan on average, in seconds.
    pub fn lag(&self) -> f32 {
        self.renderer.lag()
    }

    /// Has the laser work, or the extruder: one of the two at a time. Nothing happens unless
    /// it is done with every move. Without any light, until [`Self::set_dark`] allows some.
    pub fn use_laser(&mut self, laser: bool) {
        if laser != self.lights() && self.is_done() {
            self.renderer.set_lights(laser);
            let at = self.renderer.position();
            self.renderer.reset(at);
        }
    }

    /// Whether it is the laser that works.
    pub fn lights(&self) -> bool {
        self.renderer.lights()
    }

    /// Whether there is to be no light whatever the moves say, from the next word on.
    pub fn set_dark(&mut self, dark: bool) {
        if let Some(laser) = self.renderer.laser_mut() {
            laser.dark = dark;
        }
    }

    /// Whether [`Self::set_dark`] keeps a laser dark. Without one it is.
    pub fn is_dark(&self) -> bool {
        self.renderer.laser().is_none_or(|laser| laser.dark)
    }

    /// Has a laser do everything with this share of the power it was told, from now on.
    pub fn set_power(&mut self, share: f32) {
        if let Some(laser) = self.renderer.laser_mut() {
            laser.share = share.clamp(0.0, 10.0);
        }
    }

    /// Lights the place that the machine rests at with this power, from 0 to 1, for so many
    /// seconds. It has to be done with every move, and is not until that is over.
    pub fn burn(&mut self, power: f32, seconds: f32) {
        if self.is_done()
            && let Some(laser) = self.renderer.laser_mut()
        {
            laser.burn(power, seconds);
        }
    }

    /// For how many seconds there has been no light in the pulses rendered.
    pub fn out_for(&self) -> f32 {
        self.renderer.laser().map_or(f32::MAX, |l| l.out_for())
    }

    /// Fills `out` with pulses, one word for each microsecond, a multiple of
    /// [`SLOTS_PER_SAMPLE`] at a time.
    pub fn render(&mut self, out: &mut (impl Out + ?Sized)) {
        if self.planner.is_empty() {
            // At rest, or about to be: gather moves again before setting off.
            self.running = false;
            self.waited = 0;
        } else if !self.running {
            self.waited += out.samples() as u32;
            self.running = self.planner.is_full()
                || self.waited >= self.patience
                || self.planner.queued_seconds() >= self.start;
        }
        if self.planner.is_empty()
            && self.renderer.is_settled()
            && self.renderer.own().is_some_and(|own| own.wait())
        {
            self.alone += out.samples() as u32;
            if self.alone >= self.patience {
                self.set_off();
            }
        }
        let mark = self.renderer.mark();
        let (planner, aside, running) = (&mut self.planner, &mut self.aside, self.running);
        let going = self.going;
        let sweeping = &mut self.sweeping;
        self.renderer.render_all(out, || {
            let segment = match (sweeping.as_mut(), aside.as_mut()) {
                (Some((Drives::Shakes(sweeping), _)), _) => sweeping.next_segment(mark),
                (Some((Drives::Glides(gliding), _)), _) => gliding.next_segment(mark),
                (None, Some(aside)) => aside.next_segment(),
                (None, None) if running || going => {
                    let segment = running.then(|| planner.next_segment()).flatten();
                    let along = match &segment {
                        Some(_) => planner.along(),
                        // There is no next move for them to set off with.
                        None if going => planner.begins_alone(),
                        None => None,
                    };
                    return (segment, along);
                }
                (None, None) => None,
            };
            (segment, None)
        });
        let is_over = |(drives, _): &(Drives, _)| match drives {
            Drives::Shakes(sweeping) => sweeping.is_over(),
            Drives::Glides(gliding) => gliding.is_over(),
        };
        if self.sweeping.as_ref().is_some_and(is_over) && self.renderer.is_settled() {
            self.end_shaking();
        }
    }
}
