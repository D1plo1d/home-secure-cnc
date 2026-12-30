// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Home Secure workshop on a computer.
//!
//! The device core, the session, the app, the queue and the motion are the real
//! ones. The machines are not there: they are moved by the step pulses alone, and
//! `/bed` on the control port shows what those pulses made.
//!
//! The command line is `device-sim`'s. What is about the workshop comes from the
//! environment:
//!
//! - `SHOP_MACHINES`: machines that are there from the start, of `ada`, `bo`, `ida`,
//!   which has two print heads, `cora`, which has a changer, `eve`, which has one over a belt, and `router`, with commas. None unless given: they are set up in the app.
//! - `SHOP_MOST`: how many machines it can drive: one, as a printer's chip, or as
//!   many as there are from the start.
//! - `SHOP_SPEED`: how many times faster than real everything goes.
//! - `SHOP_DIR`: where to keep the queue and the SD card (`card.img`) between runs, and where
//!   the heads are and what is on the beds, for when it is killed in the middle of a print.
//! - `SHOP_OFF`: for how many seconds the power was gone since then, 3600 at first. It is
//!   how far the nozzles have cooled.
//!   Without it there is no card, and they are forgotten.
//! - `SHOP_CARD`: `none` to start without the card.
//! - `SHOP_SLICER`: `none` to start without any slicer, as a new printer does, or `cura` for
//!   only the one that prints.
//! - `SHOP_SCREEN`: `none` for one without a screen of its own. It is at `/screen`.
//! - `SHOP_TURNS`: how far X, Y, Z and the filament really go in one turn of their
//!   motors, in millimetres, for machines set up without saying so: `40,40,8,23.6`.
//! - `SHOP_CAMERA`: a camera that looks at the first machine, with pictures so wide and
//!   high and so many a second: `1280x720x15` for H.264, `640x360x10xjpeg` for JPEGs. With
//!   `SHOP_TABLE`, `down` is one that looks down beside the needle.
//! - `SHOP_TABLE`: for a table with things on it that cameras see, how low the needle of the first
//!   machine gets, such as `-60`: `table.rs`.
//! - `SHOP_RELAYS`: drives nothing itself, but speaks to so many printers that keep their own
//!   firmware (`docs/relay.md`). `SHOP_PORTS` says where those listen here, as
//!   `7125:17125,8883:18883`, and `SHOP_MAKER` whom to believe in place of Bambu Lab: a file
//!   that `crates/hs-relay/anchors.py` has made. What is on the USB cable is this computer.
//! - `SHOP_ENDS`: where the switches of X and Y really are then: `-6,-3`.

mod bed;
mod camera;
mod card;
mod left;
mod screen;
mod table;

use bed::Bed;
use card::Card;
use hs_boards::{Tag, Wiring};
use hs_cnc::{
    Ahead, Answer, Ask, Command, Kind, Place, Profile, Refusal, Settings, Shaken, State, Status,
};
use hs_device::{
    DepotRoom, Fetch, FetchProblem, FileId, FileKey, FileRef, Outcome, Proposal, Standing, Version,
};
use hs_relay::{Relay, sockets::Sockets};
use hs_shop::{Can, Drive, Memory, Shape, Shop, StationConfig, Store, Work};
use motion_sim::board::{self, Sim};
use motion_sim::machine::{
    HEADS, Machine, laser_profile, mill_profile, mixed_profile, printer_profile,
};
use motion_sim::rings::Rings;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A machine as the shop sees it.
struct Rig {
    machine: Machine,
    /// The next part of the job, as between the cores of a chip (`firmware/src/link.rs`).
    ahead: Ahead<'static>,
    bed: Bed,
    making: bool,
    /// Since when somebody has had a hand on its switches.
    hand: Option<Instant>,
    /// Steps a millimetre that its motors really make, once it was set up without
    /// anybody knowing.
    steps: Option<[f32; 4]>,
    /// Where its head was left, if somebody has pushed it there.
    start: Option<[f64; 3]>,
    /// What the last power cut left, and what the next will.
    left: Option<left::Left>,
    leaves: Option<left::Leaves>,
    /// The tag of the spool in front of its reader.
    tag: Option<Tag>,
}

/// One that somebody has put there, of which a quarter is gone.
fn spool() -> Tag {
    Tag {
        uid: [1, 2, 3, 4, 5, 6, 4, 0xe0],
        kind: "PETG".into(),
        brand: "Prusament".into(),
        name: "PETG Jet Black".into(),
        colour: Some([0x24, 0x24, 0x26]),
        full: 1000.0,
        used: 250.0,
        length: 327_400.0,
        heat: Some([240.0, 260.0]),
        ..Tag::default()
    }
}

/// Numbers with commas in between, from the environment.
fn numbers<const N: usize>(name: &str) -> Option<[f32; N]> {
    let all: Vec<f32> = std::env::var(name)
        .ok()
        .filter(|text| !text.is_empty())?
        .split(',')
        .map(|n| n.trim().parse().expect("a number"))
        .collect();
    all.try_into().ok()
}

impl Drive for Rig {
    fn status(&self) -> Status {
        self.machine.controller.status()
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        if let Command::Start(len) = command {
            self.ahead.begin(len);
        }
        self.machine.controller.command(command)
    }
    fn wants(&self) -> Option<(u32, usize)> {
        self.ahead.wants()
    }
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.ahead.put(at, bytes)
    }
    fn place(&self) -> Option<Place> {
        self.machine.controller.place()
    }
    fn return_to(&mut self, place: &Place, heights: &[f32]) -> Result<(), Refusal> {
        self.machine.controller.bed_heights()[..heights.len()].copy_from_slice(heights);
        self.machine.controller.return_to(place)?;
        self.ahead.begin(place.len);
        Ok(())
    }
    fn bed_measured(&self, known: Option<u16>, take: &mut dyn FnMut(u16, &hs_cnc::Bed, &[f32])) {
        let measured = self.machine.controller.bed_measured();
        if let Some((no, bed, heights)) = measured.filter(|(no, ..)| known != Some(*no)) {
            take(no, &bed, heights);
        }
    }
    fn put_aside(&mut self, place: &Place, heights: &[f32], warm: f32) -> Result<(), Refusal> {
        self.machine.controller.bed_heights()[..heights.len()].copy_from_slice(heights);
        self.machine.controller.put_aside(place, warm)
    }
    fn asks(&self) -> Option<Ask> {
        self.machine.controller.asks()
    }
    fn answer(&mut self, id: u32, answer: Answer<'_>) {
        self.machine.controller.answer(id, answer);
    }
    fn shaken(&mut self, tell: &mut dyn FnMut(&Shaken)) {
        self.machine.is_shown_shaken = true;
        self.machine
            .shaken
            .drain(..)
            .for_each(|shaken| tell(&shaken));
    }
    fn tag(&self, known: &mut Option<Tag>) {
        known.clone_from(&self.tag);
    }
    fn tag_used(&mut self, uid: [u8; 8], grams: f32) {
        if let Some(tag) = self.tag.as_mut().filter(|tag| tag.uid == uid) {
            tag.used = grams;
        }
    }
    fn lacks(&self) -> Option<&str> {
        self.machine.boards.as_ref()?.lacks.as_deref()
    }
    fn set_up(&mut self, settings: &Settings, wiring: Wiring) -> bool {
        let profile = settings.profile;
        let [x, y, z] = profile.engine.limits.max.map(f64::from);
        let start = match (profile.engine.limits.round, profile.belt) {
            (Some(_), _) => match profile.engine.machine.kinematics {
                // Its bed counts from wherever it is.
                hs_motion::Kinematics::Polar(_) => [x * 0.4, 0.0, 12.0],
                hs_motion::Kinematics::Deltesian(_) => [x * 0.4, y * 0.3, z * 0.4],
                _ => [x * 0.2, y * -0.3, z * 0.4],
            },
            (_, Some(_)) => [x * 0.4, y * 0.3, 0.0],
            // Somebody holds it where everything is zero.
            _ if matches!(
                profile.engine.machine.kinematics,
                hs_motion::Kinematics::Winch(_)
            ) =>
            {
                [0.0; 3]
            }
            _ if profile.is_flat() => [x * 0.4, y * 0.3, 0.0],
            _ => [x * 0.4, y * 0.3, if z > 0.0 { 12.0 } else { -12.0 }],
        };
        let motors = profile.engine.machine.steppers.map(|m| m.steps_per_mm);
        if self.steps.is_none()
            && let Some(turns) = numbers::<4>("SHOP_TURNS")
            && profile.unmeasured != [None; 4]
        {
            let steps = |i: usize| match profile.unmeasured[i] {
                Some(turn) => motors[i] * turn / turns[i],
                None => motors[i],
            };
            self.steps = Some([0, 1, 2, 3].map(steps));
            // Somebody has pushed it to the middle, and a delta's carriages up to
            // somewhat below their switches.
            self.start = Some(match profile.engine.limits.round {
                Some(_) => [0.0, 0.0, z - 60.0],
                None => [x * 0.5, y * 0.5, z * 0.5],
            });
        }
        // It stays where it is when it is told more about itself.
        let start = match (self.steps, self.start.take()) {
            (Some(_), Some(start)) => start,
            (Some(_), None) => {
                let [x, y, z, _] = self.machine.position();
                [x, y, z]
            }
            _ => start,
        };
        let new = (start, [22.0; 2], Vec::new());
        let (start, heat, lines) = self.left.take().unwrap_or(new);
        let mut machine = Machine::new(profile, start);
        machine.wire(settings.wires);
        if profile.feeders[1].is_some() {
            // Its nozzle is like the first.
            machine.blocks[2] = hs_cnc::Block::new(5.0, 0.012);
        }
        machine.blocks[0].set(heat[0]);
        machine.blocks[1].set(heat[1]);
        if let Some(steps) = self.steps {
            machine.really(steps);
            machine.blocks = self.machine.blocks;
            if let Some(ends) = numbers::<2>("SHOP_ENDS") {
                machine.ends[..2].copy_from_slice(&ends.map(f64::from));
            }
        }
        if profile.bed.is_some() {
            machine.bed = uneven;
        }
        machine.controller.set_names(&settings.names);
        machine.fed = true;
        machine.ms = self.machine.ms;
        // Of `tools/own-board`, if that was built.
        if !wiring.is_empty()
            && let Some(path) = board::built()
        {
            let boards = Sim::new(&path, settings, wiring, machine.ms);
            machine = machine.with_boards(boards);
            machine.rings = profile.more.shakes.map(|_| Rings::new([52.0, 37.0]));
        }
        if settings.profile.tools.has(Kind::Mill) {
            machine.plate = -40.0;
        }
        self.machine = machine;
        self.bed = Bed::with(lines);
        true
    }
}

/// A bed that gives a probe something to do.
fn uneven(x: f64, y: f64) -> f64 {
    0.08 * (x / 45.0).sin() + 0.1 * (y / 60.0).cos()
}

struct World {
    shop: Shop<Store<Card>>,
    /// Copies of its files on other devices.
    spares: hs_shop_device::Spares,
    /// Whether the card is in, if there is one.
    slot: Option<Arc<AtomicBool>>,
    rigs: Vec<Rig>,
    /// In place of those, if there are any.
    relays: Vec<(Relay, Sockets)>,
    dir: Option<PathBuf>,
    kept: u32,
    started: Instant,
    screen: Option<screen::Screen>,
    eye: hs_shop_device::Eye,
    /// Cameras that are other devices, and what looks at the pictures of the webcam here.
    cameras: hs_shop_device::Cameras,
    sight: hs_shop_device::Sight,
    table: Option<table::Table>,
    random: Option<fn(&mut [u8])>,
}

impl World {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shop<Store<Card>>, &mut [&mut dyn Drive]) -> R) -> R {
        let mut drives: Vec<&mut dyn Drive> = match self.relays.is_empty() {
            true => self.rigs.iter_mut().map(|r| r as &mut dyn Drive).collect(),
            false => (self.relays.iter_mut())
                .map(|(relay, _)| relay as &mut dyn Drive)
                .collect(),
        };
        f(&mut self.shop, &mut drives)
    }

    /// Goes on by so many milliseconds of the machines' time.
    fn run(&mut self, ms: u32) {
        if !self.relays.is_empty() {
            let now = self.started.elapsed().as_millis() as u64 + 1;
            for (relay, wires) in &mut self.relays {
                relay.tick(now, wires);
            }
            self.with(|shop, drives| shop.tick(now as u32, drives));
            return self.keep();
        }
        let mut table = self.table.as_mut();
        for (rig, station) in self.rigs.iter_mut().zip(&self.shop.stations) {
            let mut table = table.take();
            let belt = matches!(station.config.can.shape, Shape::Belt(_));
            rig.machine.hand = rig
                .hand
                .is_some_and(|since| since.elapsed().as_millis() < 1500);
            let mut piece = [0; 2048];
            for _ in 0..ms {
                if let Some((at, room)) = rig.machine.controller.wants() {
                    let len = rig.ahead.take(at, &mut piece[..room.min(2048)]);
                    rig.machine.controller.feed(at, &piece[..len]);
                }
                rig.machine.step();
                rig.bed.watch(&rig.machine, belt);
                if let Some(table) = &mut table {
                    table.watch(&rig.machine);
                }
            }
            // What a belt has taken away can still be looked at, until the next.
            let making = matches!(station.work, Work::Making(_));
            let returns = rig.machine.controller.status().state == State::Returning;
            if station.work == Work::Clear && !belt || making && !rig.making && !returns {
                rig.bed.clear();
            }
            rig.making = making;
            if let Some(leaves) = &mut rig.leaves
                && let Err(why) = leaves.write(&rig.machine, &rig.bed)
            {
                eprintln!("shop-sim: cannot write down where the head is: {why}");
            }
        }
        let now = self.rigs[0].machine.ms;
        self.with(|shop, drives| shop.tick(now, drives));
        // People press as fast as they do, however fast the machines run here.
        let now = self.started.elapsed().as_millis() as u32;
        if let Some(mut screen) = self.screen.take() {
            self.with(|shop, drives| screen.go_on(now, shop, drives));
            self.screen = Some(screen);
        }
        self.keep();
    }

    fn keep(&mut self) {
        let Some(dir) = &self.dir else {
            return self.shop.kept();
        };
        if self.kept == self.shop.revision() {
            return;
        }
        self.kept = self.shop.revision();
        let (new, place) = (dir.join("queue.new"), dir.join("queue"));
        if fs::write(&new, self.shop.to_bytes())
            .and_then(|()| fs::rename(new, place))
            .is_err()
        {
            eprintln!("shop-sim: could not keep the queue in {}", dir.display());
        } else {
            self.shop.kept();
        }
    }

    /// The pages about the machines: see `bed.html`.
    fn page(&mut self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        if let Some(rest) = path.strip_prefix("/screen") {
            return self.screen.as_mut()?.page(rest.trim_matches('/'));
        }
        if let Some(rest) = path.strip_prefix("/table") {
            let said = self.table.as_mut()?.page(rest)?;
            return Some(("application/json", said.into_bytes()));
        }
        if let Some(rest) = path.strip_prefix("/eye/") {
            let at = self.rigs.first()?.machine.position();
            let picture = self.table.as_mut()?.look(rest == "up.jpg", at);
            let mut jpeg = Vec::new();
            let to = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85);
            picture.write_with_encoder(to).ok()?;
            return Some(("image/jpeg", jpeg));
        }
        let mut parts = path.strip_prefix("/bed")?.trim_matches('/').split('/');
        let first = parts.next().unwrap_or("");
        if first.is_empty() {
            return Some(("text/html", include_bytes!("bed.html").to_vec()));
        }
        if first == "card" {
            // Out, or in again: the device only looks when it starts.
            let was = self.slot.as_ref()?.fetch_not(Ordering::Relaxed);
            return Some(("application/json", format!("{}", !was).into_bytes()));
        }
        let i: usize = first.parse().ok()?;
        let count = self.shop.stations.len();
        let rig = self.rigs.get_mut(i)?;
        match parts.next() {
            // Somebody pushes some through its wheel.
            Some("push") => rig.machine.went_by += 10.0,
            Some("filament") => rig.machine.no_filament = !rig.machine.no_filament,
            Some("tag") => rig.tag = rig.tag.is_none().then(spool),
            Some("sensor") => rig.machine.sensor = !rig.machine.sensor,
            Some("glitch") => rig.machine.glitches = 3,
            Some("lid") => rig.machine.open = !rig.machine.open,
            Some("chiller") => rig.machine.uncooled = !rig.machine.uncooled,
            // To where the one who set it up says that it is pushed: the front left corner, and up.
            Some("corner") => {
                let [x, y, z, _] = rig.machine.position();
                let ends = rig.machine.ends;
                let to = [0, 1, 2].map(|i| match rig.machine.by_hand()[i] {
                    true => ends[i],
                    false => [x, y, z][i],
                });
                rig.machine.push(to);
            }
            Some("switches") => rig.hand = Some(Instant::now()),
            // The print head's cable, out or in again.
            Some("cable") => {
                if let Some(board) = &mut rig.machine.boards {
                    board.plugged = !board.plugged;
                }
            }
            _ => {}
        }
        // A new spool, once it is pushed in.
        let station = self.shop.stations.get(i)?;
        let live = rig.machine.controller.status();
        let json = rig.bed.json(
            &station.config.name,
            &station.config.can,
            &rig.machine,
            &live,
            count,
        );
        Some(("application/json", json.into_bytes()))
    }
}

/// The workshop as the device core sees it.
struct Workshop(Arc<Mutex<World>>, Option<camera::Camera>);

impl hs_device::Machine for Workshop {
    fn request(&mut self, owner: bool, request: &[u8]) -> Vec<u8> {
        let mut world = self.0.lock().expect("no panics");
        world.with(|shop, drives| shop.request(owner, request, drives))
    }

    fn request_from(&mut self, asker: &hs_device::Asker<'_>, request: &[u8]) -> Vec<u8> {
        let mut world = self.0.lock().expect("no panics");
        world.with(|shop, drives| shop.request_from(asker, request, drives))
    }

    fn permissions(&self) -> &'static [hs_device::Permission] {
        hs_shop_device::permissions()
    }

    fn people(&mut self, people: Option<&hs_device::People>) {
        self.0.lock().expect("no panics").shop.set_people(people);
    }

    fn events(&self) -> Vec<hs_device::Offer> {
        hs_shop_device::events()
    }

    fn happened(&mut self) -> Option<&'static str> {
        self.0.lock().expect("no panics").shop.happened()
    }

    fn actions(&self) -> Vec<hs_device::Offer> {
        hs_shop_device::actions(&self.0.lock().expect("no panics").shop)
    }

    fn act(&mut self, what: &str, with: &[u8]) -> bool {
        let shop = &mut self.0.lock().expect("no panics").shop;
        hs_shop_device::act(shop, what, with)
    }

    fn may_watch(&self, asker: &hs_device::Asker<'_>) -> bool {
        self.0.lock().expect("no panics").shop.may_watch(asker)
    }

    fn may_hear(&self, asker: &hs_device::Asker<'_>, _event: &[u8]) -> bool {
        self.0.lock().expect("no panics").shop.may_hear(asker)
    }

    fn picture_room(&self) -> Option<u32> {
        self.1.as_ref().map(|_| 2_000_000)
    }

    fn picture(
        &mut self,
        after: Option<u32>,
        watched: &hs_device::Watched,
    ) -> Option<hs_device::film::Frame> {
        let camera = self.1.as_mut()?;
        camera.take(&self.0, watched.gets);
        camera.made().after(after)
    }

    fn event(&mut self) -> Option<Vec<u8>> {
        let looks_through = {
            let world = &mut *self.0.lock().expect("no panics");
            let now = world.started.elapsed().as_millis() as u64;
            let random = world.random;
            let usb = self.1.as_ref().map(camera::Camera::is);
            world.shop.set_usb(usb);
            random.is_some_and(|random| world.cameras.tend(&mut world.shop, now, random))
        };
        if !looks_through {
            let is = self.1.as_ref().map(camera::Camera::is);
            self.0.lock().expect("no panics").shop.set_camera(is);
        }
        // A camera is on while somebody has a use for it.
        if let Some(camera) = &mut self.1
            && !looks_through
            && self.0.lock().expect("no panics").shop.is_filming()
        {
            camera.take(&self.0, 0);
            let world = &mut *self.0.lock().expect("no panics");
            world.eye.tend(&mut world.shop, camera.made());
        }
        if let Some(camera) = &mut self.1 {
            let looks = |world: &World| {
                let seeks = world.shop.seeks();
                seeks.is_some_and(|seeks| seeks.by == hs_shop::By::Usb)
            };
            if looks(&self.0.lock().expect("no panics")) {
                camera.take(&self.0, 0);
                let world = &mut *self.0.lock().expect("no panics");
                let now = world.started.elapsed().as_millis() as u64;
                let made = |see: &mut dyn FnMut(&mut _)| see(camera.made());
                world.sight.tend(&mut world.shop, now, made);
            }
        }
        let mut world = self.0.lock().expect("no panics");
        world.with(|shop, drives| shop.event(drives))
    }

    fn setup(&mut self, setup: &hs_device::Setup<'_>) {
        let mut world = self.0.lock().expect("no panics");
        if let Some(screen) = &mut world.screen {
            screen.set_up(setup);
        }
    }

    fn cell(&mut self, cell: &hs_device::Cell, random: u64) {
        let mut world = self.0.lock().expect("no panics");
        hs_shop_device::cell(&mut world.shop, cell, random);
    }

    fn clock(&mut self, unix_ms: u64) {
        self.0.lock().expect("no panics").shop.set_clock(unix_ms);
    }

    fn say_far(&mut self) -> Option<(hs_device::Far, Vec<u8>)> {
        hs_shop_device::say_far(&mut self.0.lock().expect("no panics").shop)
    }

    fn hear_far(&mut self, from: hs_device::Member, message: &[u8]) {
        let mut world = self.0.lock().expect("no panics");
        world.shop.hear_far(from, message);
    }

    // Other devices go by the time of day, however fast the machines run here.
    fn say(&mut self) -> Option<(hs_device::Member, Vec<u8>)> {
        let mut world = self.0.lock().expect("no panics");
        let now = world.started.elapsed().as_millis();
        let camera = world.cameras.say(now as u64);
        camera.or_else(|| world.shop.say(now as u32))
    }

    fn hear(&mut self, from: hs_device::Member, message: &[u8]) {
        let mut world = self.0.lock().expect("no panics");
        let now = world.started.elapsed().as_millis();
        if !world.cameras.hear(now as u64, from, message) {
            world.with(|shop, drives| shop.hear(now as u32, from, message, drives));
        }
    }

    fn random(&mut self, random: fn(&mut [u8])) {
        let world = &mut *self.0.lock().expect("no panics");
        world.random = Some(random);
        let shop = &mut world.shop;
        hs_shop_device::share(shop, random);
        // A printer finds them on its card, or is given them by the app or by another
        // printer. Here there is no need to wait for that, but for who wants to see it
        // (SHOP_SLICER=none, or with only Cura there, cura).
        let some = match std::env::var("SHOP_SLICER").as_deref() {
            Ok("none") => 0,
            Ok("cura") => 1,
            _ => hs_slicer::FILES.len(),
        };
        for file in &hs_slicer::FILES[..some] {
            if let Err(why) = give(shop, file) {
                eprintln!("shop-sim: a slicer is not taken: {why}");
            }
        }
    }

    fn fetch(&mut self) -> Option<Fetch> {
        hs_shop_device::fetch(&self.0.lock().expect("no panics").shop)
    }

    fn fetched(&mut self, id: &FileId, at: u32, bytes: &[u8]) -> bool {
        let mut world = self.0.lock().expect("no panics");
        hs_shop_device::fetched(&mut world.shop, id, at, bytes)
    }

    fn fetch_over(&mut self, id: &FileId, how: Result<(), FetchProblem>) {
        let mut world = self.0.lock().expect("no panics");
        hs_shop_device::fetch_over(&mut world.shop, id, how);
    }

    fn give(&mut self, id: &FileId, at: u32, out: &mut [u8]) -> Option<(FileKey, usize)> {
        let mut world = self.0.lock().expect("no panics");
        hs_shop_device::give(&mut world.shop, id, at, out)
    }

    fn kept_file(&mut self, index: usize) -> Option<FileRef> {
        let world = &mut *self.0.lock().expect("no panics");
        world.spares.kept_file(&world.shop, index)
    }

    fn file_to_forget(&mut self) -> Option<FileRef> {
        let world = &mut *self.0.lock().expect("no panics");
        world.spares.file_to_forget(&world.shop)
    }

    fn standing(&mut self, standing: Option<&Standing>) {
        hs_shop_device::standing(&mut self.0.lock().expect("no panics").shop, standing);
    }

    fn record(&mut self, key: &[u8], now: Option<(&[u8], Version)>) {
        hs_shop_device::record(&mut self.0.lock().expect("no panics").shop, key, now);
    }

    fn propose(&mut self) -> Option<Proposal> {
        hs_shop_device::propose(&mut self.0.lock().expect("no panics").shop)
    }

    fn decided(&mut self, proposal: &Proposal, outcome: Outcome) {
        hs_shop_device::decided(
            &mut self.0.lock().expect("no panics").shop,
            proposal,
            outcome,
        );
    }

    fn merge(&mut self, key: &[u8], ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Option<Vec<u8>> {
        hs_shop_device::merge(key, ours, theirs)
    }

    fn busy(&self) -> bool {
        self.0.lock().expect("no panics").shop.is_busy()
    }
}

/// Bytes of the slicer taken in at once.
const PIECE: usize = 1 << 15;

/// Four places for filament and one nozzle.
const CHANGER: &str = "
[gcode_macro T0]
gcode:
    CHANGE TO=0
[gcode_macro T1]
gcode:
    CHANGE TO=1
[gcode_macro T2]
gcode:
    CHANGE TO=2
[gcode_macro T3]
gcode:
    CHANGE TO=3
[gcode_macro CHANGE]
variable_is: -1
gcode:
    {% if params.TO|int != is|int %}
        SAVE_GCODE_STATE NAME=change
        M83
        {% if is|int >= 0 %}
            G1 E-30 F2400
        {% endif %}
        SET_GCODE_VARIABLE MACRO=CHANGE VARIABLE=is VALUE={params.TO}
        G1 E30 F2400
        RESTORE_GCODE_STATE NAME=change
    {% endif %}
";

/// `left`: where its head was when it was last on.
fn station(name: &str, left: Option<[f64; 3]>) -> Option<(StationConfig, Machine)> {
    if name == "ida" || name == "cora" || name == "eve" {
        // As they are set up in the app: with two print heads, or with one and a changer, over a
        // bed or a belt.
        let (called, settings) = match name {
            "ida" => ("Ida", HEADS.to_string()),
            "eve" => (
                "Eve",
                [
                    HEADS.split("[extruder1]").next()?,
                    "belt_clear: 100\n",
                    CHANGER,
                ]
                .concat(),
            ),
            _ => (
                "Cora",
                [HEADS.split("[extruder1]").next()?, CHANGER].concat(),
            ),
        };
        let words = [called, "Homemade", "custom", ""].map(String::from);
        let [name, model, cura, slicing] = words;
        let config = StationConfig::read(name, model, cura, slicing, settings).ok()?;
        let mut room = Box::new(None);
        let (settings, _) = Wiring::read(&config.settings, &mut room).ok()?;
        let start = [80.0, 60.0, if called == "Eve" { 0.0 } else { 12.0 }];
        let mut machine = Machine::new(settings.profile, left.unwrap_or(start));
        machine.blocks[2] = hs_cnc::Block::new(5.0, 0.012);
        machine.controller.set_names(&settings.names);
        machine.fed = true;
        return Some((config, machine));
    }
    let (profile, called, model, cura, start) = match name {
        "ada" => (
            printer_profile(),
            "Ada",
            "Creality Ender-3",
            "creality_ender3",
            [80.0, 30.0, 12.0],
        ),
        "bo" => {
            let mut profile = printer_profile();
            profile.engine.limits.max = [180.0; 3];
            profile.home_z_over = Some([90.0, 90.0]);
            (profile, "Bo", "Homemade", "custom", [20.0, 150.0, 30.0])
        }
        "router" => (mill_profile(), "Router", "", "", [120.0, 60.0, -20.0]),
        "laser" => (laser_profile(), "Laser", "", "", [120.0, 60.0, 0.0]),
        "both" => (
            mixed_profile(),
            "Both",
            "Homemade",
            "custom",
            [120.0, 60.0, 30.0],
        ),
        _ => return None,
    };
    let limits = profile.engine.limits;
    let config = StationConfig {
        name: called.into(),
        can: Can {
            tools: profile.tools,
            model: model.into(),
            min: limits.min,
            max: limits.max,
            shape: Shape::Square,
            finest: 80,
            nozzle: 400,
            heat: [0, 1].map(|i| profile.heaters[i].map_or(0.0, |h| h.max_temp)),
            spindle: profile.spindle,
            scale: profile.laser.map_or(0.0, |laser| laser.scale),
            eyes: 0,
        },
        laser: profile.laser,
        turns: false,
        corner: hs_shop::corner(&profile),
        moves: String::new(),
        cura: cura.into(),
        way: 120.0,
        levels: false,
        bed: None,
        unchecked: false,
        unmeasured: false,
        things: Vec::new(),
        boards: Vec::new(),
        screws: Default::default(),
        slicing: String::new(),
        reach: None,
        places: Vec::new(),
        heads: false,
        settings: String::new(),
    };
    let mut machine = Machine::new(profile, left.unwrap_or(start));
    // As with settings that have no macros.
    let names = hs_cnc::Names::read("")?;
    machine.controller.set_names(&names);
    machine.fed = true;
    if profile.tools.has(Kind::Mill) {
        // A plate on the stock.
        machine.plate = -40.0;
    }
    Some((config, machine))
}

/// Gives a workshop a slicer as it is released: length\[2\] ‖ record ‖ signature ‖ pack.
fn give(shop: &mut Shop<Store<Card>>, file: &[u8]) -> Result<(), &'static str> {
    let len = usize::from(u16::from_be_bytes([file[0], file[1]]));
    let (signed, pack) = file[2..].split_at(len);
    let (record, signature) = signed.split_at(len - 2420);
    if !shop.offer_slicer(record, signature, false)? {
        return Ok(());
    }
    let mut pieces = (0..).step_by(PIECE).zip(pack.chunks(PIECE));
    pieces.try_for_each(|(at, piece)| shop.give_pack(at, piece))
}

/// What speaks to printers that keep their own firmware.
fn relays() -> Vec<(Relay, Sockets)> {
    let setting = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let count = setting("SHOP_RELAYS").map_or(0, |n| n.parse().expect("SHOP_RELAYS: a number"));
    let ports = setting("SHOP_PORTS").unwrap_or_default();
    let pair = |pair: &str| -> Option<(u16, u16)> {
        let (there, here) = pair.split_once(':')?;
        Some((there.parse().ok()?, here.parse().ok()?))
    };
    let ports: Vec<_> = ports.split(',').filter_map(pair).collect();
    let maker = setting("SHOP_MAKER")
        .map(|file| -> &'static [u8] { fs::read(file).expect("SHOP_MAKER: a file").leak() });
    let relay = || {
        let relay = Relay::new(|bytes| getrandom::fill(bytes).expect("randomness"));
        match maker {
            Some(maker) => relay.believing(maker),
            None => relay,
        }
    };
    std::iter::repeat_with(|| (relay(), Sockets::new("127.0.0.1", &ports)))
        .take(count)
        .collect()
}

fn main() {
    let setting = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let names = setting("SHOP_MACHINES").unwrap_or_default();
    let speed: f64 =
        setting("SHOP_SPEED").map_or(1.0, |s| s.parse().expect("SHOP_SPEED: a number"));
    let dir = setting("SHOP_DIR").map(PathBuf::from);
    if let Some(dir) = &dir {
        fs::create_dir_all(dir).expect("SHOP_DIR can be made");
    }
    let (configs, machines): (Vec<_>, Vec<_>) = names
        .split(',')
        .filter(|name| !name.trim().is_empty())
        .enumerate()
        .map(|(i, name)| {
            let left = dir.as_ref().and_then(|dir| left::left(dir, i));
            let there = station(name.trim(), left.map(|(head, ..)| head));
            there.expect("SHOP_MACHINES: ada, bo, ida, cora, eve, router, laser and both")
        })
        .unzip();
    let files = match &dir {
        // As much as the printer has without a card.
        _ if setting("SHOP_CARD").as_deref() == Some("none") => Store::Memory(Memory::new(8 << 20)),
        Some(dir) => Store::Card(Card::open(&dir.join("card.img")).expect("a card in SHOP_DIR")),
        // One that is new each time.
        None => Store::Card(Card::passing().expect("a card")),
    };
    let (slot, depot) = match &files {
        Store::Card(card) => {
            let room = DepotRoom {
                bytes: 1 << 30,
                files: 256,
            };
            let kept: Box<dyn hs_device::Files> = Box::new(card.kept());
            (Some(card.slot()), Some((kept, room)))
        }
        Store::Memory(_) => (None, None),
    };
    let most = setting("SHOP_MOST").map_or(configs.len().max(1), |n| {
        n.parse().expect("SHOP_MOST: a number")
    });
    let relays = relays();
    let most = match relays.len() {
        0 => most,
        count => count,
    };
    let mut shop = Shop::new(configs, files);
    shop.relays = !relays.is_empty();
    shop.set_most_machines(most);
    shop.set_slicer(hs_shop::Slicer {
        part: hs_slicer::part,
        interfaces: hs_slicer::INTERFACES,
        signed: hs_shop_device::signed,
        first: hs_slicer::RELEASES,
    });
    shop.set_most_kept(190_000);
    let camera = setting("SHOP_CAMERA").map(|of| camera::Camera::new(&of));
    shop.set_camera(camera.as_ref().map(camera::Camera::is));
    shop.has_screen = setting("SHOP_SCREEN").as_deref() != Some("none");
    if let Some(dir) = &dir
        && let Ok(kept) = fs::read(dir.join("queue"))
        && !shop.restore_bytes(&kept)
    {
        eprintln!(
            "shop-sim: the queue in {} makes no sense and is left",
            dir.display()
        );
    }
    let world = Arc::new(Mutex::new(World {
        kept: shop.revision(),
        started: Instant::now(),
        screen: shop.has_screen.then(screen::Screen::default),
        shop,
        spares: hs_shop_device::Spares::default(),
        slot,
        rigs: machines
            .into_iter()
            // Those that nobody has said anything about yet.
            .chain(std::iter::repeat_with(|| {
                Machine::new(Profile::nothing(), [5.0; 3])
            }))
            .take(most)
            .enumerate()
            .map(|(i, machine)| (i, machine, dir.as_ref().and_then(|dir| left::left(dir, i))))
            .map(|(i, mut machine, left)| {
                for (block, heat) in machine.blocks.iter_mut().zip(left.iter().flat_map(|l| l.1)) {
                    block.set(heat);
                }
                (i, machine, left)
            })
            .map(|(i, machine, left)| Rig {
                machine,
                bed: Bed::with(left.clone().map_or(Vec::new(), |(.., lines)| lines)),
                left,
                leaves: dir
                    .as_ref()
                    .map(|dir| left::Leaves::new(dir, i).expect("files in SHOP_DIR")),
                ahead: Ahead::new(vec![0; 256 * 1024].leak()),
                making: false,
                hand: None,
                steps: None,
                start: None,
                tag: None,
            })
            .collect(),
        relays,
        dir,
        eye: hs_shop_device::Eye::default(),
        cameras: hs_shop_device::Cameras::default(),
        sight: hs_shop_device::Sight::default(),
        table: setting("SHOP_TABLE").map(|z| table::Table::new(z.parse().expect("a height"))),
        random: None,
    }));

    let running = world.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut done = 0u64;
        loop {
            let due = (started.elapsed().as_secs_f64() * 1000.0 * speed) as u64;
            // A computer that cannot keep up runs the machines slower instead
            // of falling ever further behind.
            let ms = due.saturating_sub(done).min(20);
            done = due;
            if ms > 0 {
                running.lock().expect("no panics").run(ms as u32);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    });

    let pages = world.clone();
    device_sim::run(device_sim::Product {
        app: hs_shop_app::APP,
        machine: Some(Box::new(Workshop(world, camera))),
        depot,
        vaults: None,
        page: Some(Box::new(move |path| {
            pages.lock().expect("no panics").page(path)
        })),
    })
}

/// Whether a machine is stopped or resting, in words for `bed.html`.
fn state(status: &Status) -> &'static str {
    match status.state {
        State::Idle => "idle",
        State::Homing => "homing",
        State::Running => "running",
        State::Stopped(_) => "stopped",
        State::Waiting(_) => "waiting",
        _ => "busy",
    }
}
