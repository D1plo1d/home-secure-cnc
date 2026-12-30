// SPDX-License-Identifier: AGPL-3.0-or-later

//! A shop full of machines that are not there, for the tests.

#![allow(dead_code)]

use hs_boards::Wiring;
use hs_cnc::{Answer, Ask, Command, Kind, Place, Refusal, Settings, Shaken, Status, Tools};
use hs_shop::{
    Can, Drive, Files, Keeps, Material, Memory, Naming, Package, Part, Shape, Shared, Shop,
    StationConfig, Store,
};
use hs_wire::{self as w, AnswerWhat as Said, Message};
use motion_sim::machine::{Machine, laser_profile, mill_profile, mixed_profile, printer_profile};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// A machine as the shop sees it, how high its head is, if it says that as the power goes, and what its sensors have
/// said that nobody has heard yet.
pub struct Rig(
    pub Machine,
    pub Option<f32>,
    pub Wire,
    pub Tagged,
    pub VecDeque<Shaken>,
);

/// The tag of the spool in front of its reader, and how much of it was gone each time that was written on it.
pub type Tagged = (Option<hs_boards::Tag>, Vec<f32>);

/// What a Palette 2 on its USB port has said and has not been heard yet, and what it was told.
pub type Wire = (Vec<u8>, String);

impl Drive for Rig {
    fn status(&self) -> Status {
        self.0.controller.status()
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.0.controller.command(command)
    }
    fn wants(&self) -> Option<(u32, usize)> {
        self.0.controller.wants()
    }
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.0.controller.feed(at, bytes)
    }
    fn place(&self) -> Option<Place> {
        let place = self.0.controller.place()?;
        Some(Place {
            stands: self.1,
            ..place
        })
    }
    fn return_to(&mut self, place: &Place, _: &[f32]) -> Result<(), Refusal> {
        self.0.controller.return_to(place)
    }
    fn put_aside(&mut self, place: &Place, _: &[f32], warm: f32) -> Result<(), Refusal> {
        self.0.controller.put_aside(place, warm)
    }
    fn asks(&self) -> Option<Ask> {
        self.0.controller.asks()
    }
    fn answer(&mut self, id: u32, answer: Answer<'_>) {
        self.0.controller.answer(id, answer);
    }
    fn shaken(&mut self, hear: &mut dyn FnMut(&Shaken)) {
        self.4.drain(..).for_each(|shaken| hear(&shaken));
    }
    fn palette_says(&mut self, fast: u32, hear: &mut dyn FnMut(&[u8])) {
        assert_eq!(fast, 115_200);
        hear(&core::mem::take(&mut self.2.0));
    }
    fn tag(&self, known: &mut Option<hs_boards::Tag>) {
        known.clone_from(&self.3.0);
    }
    fn tag_used(&mut self, uid: [u8; 8], grams: f32) {
        let tag = self.3.0.as_mut().filter(|tag| tag.uid == uid);
        tag.expect("it is there").used = grams;
        self.3.1.push(grams);
    }
    fn tell_palette(&mut self, line: &str) {
        self.2.1 += line;
    }
    fn set_up(&mut self, settings: &Settings, _: Wiring) -> bool {
        let ms = self.0.ms;
        self.0 = Machine::new(settings.profile, [30.0, 20.0, 5.0]);
        self.0.wire(settings.wires);
        self.0.controller.set_names(&settings.names);
        (self.0.fed, self.0.ms) = (true, ms);
        true
    }
}

/// A card that is not there either: its files, how much more fits, and whether it
/// is in.
#[derive(Clone)]
pub struct Card(
    pub Rc<RefCell<(Written, usize, bool)>>,
    pub Saved,
    /// The power goes once so much more has been done with it: from then on nothing is.
    pub Rc<Cell<Option<u32>>>,
);

/// How much there is on the card for sure of files that are being written, and of those
/// that the power went out on.
pub type Saved = Rc<RefCell<(BTreeMap<u32, usize>, Written)>>;

/// The files' lengths, and what is written of them.
pub type Written = BTreeMap<u32, (u32, Vec<u8>)>;

impl Card {
    pub fn new(room: usize) -> Self {
        let files = Rc::new(RefCell::new((BTreeMap::new(), room, true)));
        Self(files, Rc::default(), Rc::default())
    }
    /// What is not whole by the time that the power goes is cut to what was saved.
    pub fn restart(&self) -> Self {
        let (mut card, mut saved) = (self.0.borrow_mut(), self.1.borrow_mut());
        let (saved, cut) = &mut *saved;
        cut.clear();
        for (id, (len, file)) in &card.0 {
            let there = saved.get(id).copied().unwrap_or(0) / 4080 * 4080;
            if *len as usize != file.len() && there > 0 {
                cut.insert(*id, (there as u32, file[..there].to_vec()));
            }
        }
        saved.clear();
        let whole = |_: &u32, file: &mut (u32, Vec<u8>)| file.0 as usize == file.1.len();
        card.0.retain(whole);
        self.2.set(None);
        self.clone()
    }
    /// Whether the power is still on.
    fn is_on(&self) -> bool {
        let left = self.2.get();
        self.2.set(left.map(|left| left.saturating_sub(1)));
        left != Some(0)
    }
    pub fn ids(&self) -> Vec<u32> {
        self.0.borrow().0.keys().copied().collect()
    }
}

impl Files for Card {
    fn create(&mut self, id: u32, len: u32) -> bool {
        if !self.is_on() {
            return true;
        }
        let mut card = self.0.borrow_mut();
        if card.2 {
            let mut saved = self.1.borrow_mut();
            saved.0.remove(&id);
            saved.1.remove(&id);
            card.0.insert(id, (len, Vec::new()));
        }
        card.2
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        if !self.is_on() {
            return true;
        }
        let mut card = self.0.borrow_mut();
        let (files, room, true) = &mut *card else {
            return false;
        };
        let file = &mut files.get_mut(&id).unwrap().1;
        assert_eq!(file.len(), at as usize);
        if *room < bytes.len() {
            return false;
        }
        *room -= bytes.len();
        file.extend_from_slice(bytes);
        true
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        let card = self.0.borrow();
        let Some((_, file)) = card.0.get(&id).filter(|_| card.2) else {
            return 0;
        };
        // As with a real one: a file can be read once it is whole.
        if card.0[&id].0 as usize != file.len() {
            return 0;
        }
        let rest = file.get(at as usize..).unwrap_or_default();
        let count = rest.len().min(out.len());
        out[..count].copy_from_slice(&rest[..count]);
        count
    }
    fn remove(&mut self, id: u32) {
        if !self.is_on() {
            return;
        }
        let mut card = self.0.borrow_mut();
        if card.2
            && let Some((_, file)) = card.0.remove(&id)
        {
            card.1 += file.len();
        }
    }
    fn list(&self) -> Vec<(u32, u32)> {
        let card = self.0.borrow();
        let whole = card.0.iter().filter(|(_, f)| f.0 as usize == f.1.len());
        whole.map(|(id, file)| (*id, file.0)).collect()
    }
    fn save(&mut self, id: u32) -> bool {
        if !self.is_on() {
            return true;
        }
        let card = self.0.borrow();
        let len = card.0[&id].1.len();
        self.1.borrow_mut().0.insert(id, len);
        card.2
    }
    fn cut(&self) -> Vec<(u32, u32)> {
        let saved = self.1.borrow();
        saved.1.iter().map(|(id, file)| (*id, file.0)).collect()
    }
    fn rescue(&mut self, id: u32) -> bool {
        let cut = self.1.borrow_mut().1.remove(&id);
        cut.is_some_and(|file| self.0.borrow_mut().0.insert(id, file).is_none())
    }
    fn keeps(&self) -> Keeps {
        match self.0.borrow().2 {
            true => Keeps::Lasting,
            false => Keeps::Lost,
        }
    }
}

pub struct Works {
    pub shop: Shop<Store<Card>>,
    pub rigs: Vec<Rig>,
    pub card: Option<Card>,
}

pub fn printer(name: &str, max: f32, finest: u16) -> StationConfig {
    StationConfig {
        name: name.into(),
        can: Can {
            tools: Tools::only(Kind::Printer),
            model: String::new(),
            min: [0.0; 3],
            max: [max; 3],
            shape: Shape::Square,
            finest,
            nozzle: 400,
            heat: [290.0, 110.0],
            spindle: 0.0,
            scale: 0.0,
            eyes: 0,
        },
        laser: None,
        turns: false,
        corner: [None; 3],
        moves: String::new(),
        cura: String::new(),
        way: 80.0,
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
    }
}

pub fn mill() -> StationConfig {
    let mut mill = printer("Router", 200.0, 0);
    mill.can.tools = Tools::only(Kind::Mill);
    mill.can.spindle = 24_000.0;
    mill
}

pub fn laser() -> StationConfig {
    let mut laser = printer("Glow", 0.0, 0);
    laser.can.tools = Tools::only(Kind::Laser);
    laser.laser = laser_profile().laser;
    laser.can.max = laser_profile().engine.limits.max;
    laser.can.scale = 1000.0;
    laser
}

/// A machine that picks parts up: as the router, with a needle in place of the spindle.
pub fn needle() -> StationConfig {
    let mut needle = mill();
    needle.name = "Picker".into();
    needle.can.tools = Tools::only(Kind::Needle);
    (needle.can.spindle, needle.turns) = (0.0, true);
    needle.can.min = needle_profile().engine.limits.min;
    needle.can.max = needle_profile().engine.limits.max;
    needle
}

fn needle_profile() -> hs_cnc::Profile {
    let mut profile = mill_profile();
    (profile.tools, profile.turns) = (Tools::only(Kind::Needle), true);
    profile.spindle = 0.0;
    profile.engine.limits.axis_speed[3] = 360.0;
    profile.engine.limits.axis_accel[3] = 3600.0;
    profile.engine.limits.feed = 360.0;
    profile
}

/// A laser cutter with a print head on it.
pub fn mixed() -> StationConfig {
    let mut both = laser();
    both.name = "Both".into();
    both.can.tools = both.can.tools.with(Kind::Printer);
    both.can.max = mixed_profile().engine.limits.max;
    both.laser = mixed_profile().laser;
    both
}

/// A printer without switches on X and Y.
pub fn by_hand() -> StationConfig {
    let mut printer = printer("Push", 200.0, 100);
    printer.corner = [Some(false), Some(false), None];
    printer
}

impl Works {
    pub fn new(stations: Vec<StationConfig>) -> Self {
        Self::with_files(stations, Store::Memory(Memory::new(1 << 20)))
    }

    pub fn with_files(stations: Vec<StationConfig>, files: Store<Card>) -> Self {
        let rigs = stations
            .iter()
            .map(|s| {
                let tools = s.can.tools;
                let profile = match tools.first() {
                    _ if tools.is_mixed() => mixed_profile(),
                    Kind::Printer => printer_profile(),
                    Kind::Mill => mill_profile(),
                    Kind::Laser => laser_profile(),
                    Kind::Needle => needle_profile(),
                };
                let mut profile = profile;
                for (home, corner) in profile.home.iter_mut().zip(s.corner) {
                    if let Some(at_max) = corner {
                        (home.by_hand, home.at_max, home.at) = (true, at_max, 0.0);
                    }
                }
                let mut machine = Machine::new(
                    profile,
                    [30.0, 20.0, if tools.has(Kind::Mill) { -5.0 } else { 5.0 }],
                );
                machine.fed = true;
                Rig(
                    machine,
                    None,
                    Wire::default(),
                    Tagged::default(),
                    VecDeque::new(),
                )
            })
            .collect();
        let mut shop = Shop::new(stations, files);
        shop.set_naming(
            |key, _len| {
                Box::new(Name {
                    key,
                    len: 0,
                    hash: 7 + u64::from(key[0]),
                })
            },
            |key| {
                // Another every time.
                thread_local!(static DRAWN: Cell<u8> = const { Cell::new(3) });
                DRAWN.set(DRAWN.get().wrapping_add(1));
                key.fill(DRAWN.get());
            },
        );
        Self {
            shop,
            rigs,
            card: None,
        }
    }

    pub fn with<R>(
        &mut self,
        f: impl FnOnce(&mut Shop<Store<Card>>, &mut [&mut dyn Drive]) -> R,
    ) -> R {
        let mut drives: Vec<&mut dyn Drive> =
            self.rigs.iter_mut().map(|r| r as &mut dyn Drive).collect();
        f(&mut self.shop, &mut drives)
    }

    pub fn step(&mut self) {
        for _ in 0..10 {
            self.rigs.iter_mut().for_each(|r| r.0.step());
        }
        let now = self.rigs[0].0.ms;
        self.with(|shop, drives| shop.tick(now, drives));
    }

    pub fn run(&mut self, seconds: u32) {
        for _ in 0..seconds * 100 {
            self.step();
        }
    }

    pub fn until(&mut self, seconds: u32, what: &str, done: impl Fn(&Self) -> bool) {
        // Heating up takes a minute or three.
        for _ in 0..(seconds + 300) * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        let works: Vec<_> = self.shop.stations.iter().map(|s| s.work).collect();
        panic!("never: {what}; {works:?}");
    }

    pub fn file(&mut self, name: &str, text: &str) -> u32 {
        let id = self.shop.begin_file(name, text.len() as u32, None).unwrap();
        for (i, piece) in text.as_bytes().chunks(100).enumerate() {
            self.shop.piece(id, i as u32 * 100, piece).unwrap();
        }
        self.shop.end_file(id).unwrap();
        id
    }

    pub fn load(&mut self, i: usize, kind: &str, colour: &str) {
        self.shop.stations[i].spots[0].loaded = Some(Material {
            kind: kind.into(),
            colour: colour.into(),
            finish: String::new(),
        });
    }
}

/// A small thing to print, `size` mm wide.
pub fn gcode(material: &str, layer: f32, size: u32) -> String {
    format!(
        "; filament_type = {material}\n; layer_height = {layer}\n; nozzle_diameter = 0.4\n\
         G28\nM83\nM109 S200\nG1 Z0.2 F600\nG1 X10 Y10 F9000\nG1 X{size} E1 F6000\n\
         G1 Y{size} E1\nG1 X10 E1\nG1 Y10 E1\nG1 Z10\n"
    )
}

pub fn part(name: &str, copies: u16, files: &[u32]) -> Part {
    Part {
        id: 0,
        name: name.into(),
        copies,
        files: files.to_vec(),
        ..Part::default()
    }
}

pub fn package(name: &str, copies: u16, parts: Vec<Part>) -> Package {
    Package {
        id: 0,
        name: name.into(),
        copies,
        parts,
        ..Package::default()
    }
}

/// Names files in some way that differs for each, as `hs_device::FileNaming` does.
#[derive(Debug)]
struct Name {
    key: [u8; 32],
    len: u32,
    hash: u64,
}

impl Naming for Name {
    fn feed(&mut self, bytes: &[u8]) {
        self.len += bytes.len() as u32;
        for byte in bytes {
            self.hash = (self.hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn finish(self: Box<Self>) -> Shared {
        let mut name = [0; 68];
        name[..8].copy_from_slice(&self.hash.to_be_bytes());
        name[32..64].copy_from_slice(&self.key);
        name[64..].copy_from_slice(&self.len.to_be_bytes());
        name
    }
}

/// Asks a shop something, as its owner's app does.
pub fn ask<F: Files>(
    shop: &mut Shop<F>,
    drives: &mut [&mut dyn Drive],
    what: w::RequestWhat,
) -> Said {
    let request = w::Request { what: Some(what) };
    let answer = shop.request(true, &request.to_bytes(), drives);
    let answer = w::Answer::decode(&answer[..]).expect("an answer");
    answer.what.expect("a known answer")
}

pub const DONE: Said = Said::Done;

pub fn refused(why: &str) -> Said {
    Said::Refused(why.into())
}

/// Everything, as the app is told.
pub fn look<F: Files>(shop: &mut Shop<F>, drives: &mut [&mut dyn Drive]) -> String {
    match ask(shop, drives, w::RequestWhat::Look) {
        Said::Json(json) => json,
        other => panic!("{other:?}"),
    }
}

pub fn filament(machine: u32, what: w::FilamentWhat) -> w::RequestWhat {
    let what = Some(what);
    w::RequestWhat::Filament(w::Filament { machine, what })
}

pub fn command(machine: u32, what: w::CommandWhat) -> w::RequestWhat {
    let what = Some(what);
    w::RequestWhat::Command(w::Command { machine, what })
}

/// A print of so many layers, each a line long.
pub fn layers(count: u32) -> String {
    let mut out = gcode("PLA", 0.2, 40);
    for layer in 1..=count {
        let x = 10 + 30 * (layer % 2);
        out += &format!(
            ";LAYER:{layer}\nG1 Z{} F600\nG1 X{x} E1 F1200\n",
            layer as f32 * 0.2
        );
    }
    out
}

impl Works {
    /// Gives it the picture that it wants, if any: so many bytes, each its number.
    pub fn film(&mut self, len: usize) -> bool {
        thread_local!(static TAKEN: Cell<u8> = const { Cell::new(0) });
        let wants = self.shop.wants_picture();
        if wants {
            TAKEN.set(TAKEN.get().wrapping_add(1));
            let bytes = std::sync::Arc::new(vec![TAKEN.get(); len]);
            self.shop.picture(1, &bytes);
        }
        wants
    }
}

pub const CAMERA: hs_shop::Camera = hs_shop::Camera {
    width: 1920,
    height: 1080,
    is_film: true,
};

/// The pictures in a film's file: what each is made of, and how large it is.
pub fn pictures(file: &[u8]) -> Vec<(u8, usize)> {
    let mut rest = file.strip_prefix(b"HSFILM1\n").expect("a film");
    let mut all = Vec::new();
    while let Some((head, after)) = rest.split_first_chunk::<9>() {
        assert_eq!(head[0], 1);
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        assert!(after[..len].iter().all(|byte| *byte == after[0]));
        all.push((after[0], len));
        rest = &after[len..];
    }
    assert!(rest.is_empty());
    all
}
