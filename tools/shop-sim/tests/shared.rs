// SPDX-License-Identifier: AGPL-3.0-or-later

//! Printers that each have a device of their own, in one group: a job given to one
//! of them is made by the others, which get its file from any that has it. The
//! devices, the shops with their queue and the printers' controllers are the real
//! ones; the network and the machines are not there.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::rc::Rc;

use hs_card::{CarryOn, FleetKey, Roster};
use hs_cnc::{Command, Kind, Refusal, Status, Tools};
use hs_crypto::identity::Fingerprint;
use hs_device::proto::Repeated;
use hs_device::proto::app::{
    Address, AddressHost, Addresses, Answer, AnswerResult, JoinFleet, RequestAsk as Ask,
    Standing as Stands, StandingState, Start,
};
use hs_device::{
    Action, DepotRoom, Device, Fetch, FetchProblem, FileId, FileKey, FileProblem, FileRef, Flash,
    Instant, Network, Outcome, Proposal, Room, Standing, State, Version,
};
use hs_provision::{Hostname, Ssid, WifiSecret};
use hs_shop::{
    Can, Drive, Files, Interface, Keeps, Material, Memory, Package, Part, Release, Role, Shape,
    Shop, StationConfig, Work,
};
use hs_wire::{self as w, AnswerWhat as Said, Message, RequestWhat as What};
use motion_sim::machine::{Machine, printer_profile};

const UNIX: u64 = 1_765_000_000;

fn entropy(dest: &mut [u8]) {
    thread_local!(static DRAWN: Cell<u64> = const { Cell::new(1) });
    for byte in dest {
        let n = DRAWN.get().wrapping_mul(6_364_136_223_846_793_005);
        DRAWN.set(n.wrapping_add(1_442_695_040_888_963_407));
        *byte = (DRAWN.get() >> 33) as u8;
    }
}

/// Asks a device for something that has no answer but that it was done.
fn done(device: &mut Device<SocketAddr>, ask: Ask<'_>) {
    let answer = device.ask(ask);
    assert_eq!(Answer::decode(&answer), Some(Answer::default()));
}

/// Who a device says there is in its group.
fn standing(answer: &[u8]) -> Stands<'_> {
    match Answer::decode(answer).and_then(|answer| answer.result) {
        Some(AnswerResult::Standing(standing)) => standing,
        other => panic!("{other:?}"),
    }
}

struct Rig(Machine);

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
}

/// Files in memory, or on a card that has files on it which a computer has put there.
struct Slot {
    memory: Memory,
    there: Vec<(u32, u32)>,
    card: Given,
}

impl Files for Slot {
    fn create(&mut self, id: u32, len: u32) -> bool {
        self.there.push((id, len));
        self.memory.create(id, len)
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        self.memory.write(id, at, bytes)
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        self.memory.read(id, at, out)
    }
    fn remove(&mut self, id: u32) {
        self.there.retain(|(there, _)| *there != id);
        self.memory.remove(id);
    }
    fn list(&self) -> Vec<(u32, u32)> {
        self.there
            .iter()
            .filter(|_| self.card.is_some())
            .copied()
            .collect()
    }
    fn keeps(&self) -> Keeps {
        match self.card {
            Some(_) => Keeps::Lasting,
            None => Keeps::ForNow,
        }
    }
    fn read_beside(&mut self, directory: &str, name: &str, at: u32, out: &mut [u8]) -> usize {
        assert_eq!(directory, hs_shop::BESIDE);
        let card = self.card.as_ref().expect("only of a card");
        let file = card.iter().find(|(there, _)| *there == name);
        let bytes = file.and_then(|(_, bytes)| bytes.get(at as usize..));
        let bytes = bytes.unwrap_or_default();
        let count = bytes.len().min(out.len());
        out[..count].copy_from_slice(&bytes[..count]);
        count
    }
}

type Given = Option<Vec<(&'static str, Vec<u8>)>>;

/// One printer: its shop, and what moves.
struct Printer {
    shop: Shop<Slot>,
    rig: Rig,
    spares: hs_shop_device::Spares,
}

/// What is on a card: how long each file is to be, and what there is of it.
#[derive(Default)]
struct Card(BTreeMap<u32, (u32, Vec<u8>)>);

impl hs_device::Files for Card {
    fn list(&self) -> Vec<(u32, u32)> {
        let whole = |(id, (len, there)): (&u32, &(u32, Vec<u8>))| {
            (there.len() == *len as usize).then_some((*id, *len))
        };
        self.0.iter().filter_map(whole).collect()
    }
    fn is_lost(&self) -> bool {
        false
    }
    fn create(&mut self, id: u32, len: u32) -> Result<bool, FileProblem> {
        self.0.insert(id, (len, Vec::new()));
        Ok(true)
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> Result<bool, FileProblem> {
        let there = self.0.get_mut(&id).filter(|(_, b)| b.len() == at as usize);
        Ok(there.map(|(_, b)| b.extend_from_slice(bytes)).is_some())
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> Result<usize, FileProblem> {
        let there = self.0.get(&id).map_or(&[][..], |(_, bytes)| bytes);
        let left = &there[there.len().min(at as usize)..];
        let count = left.len().min(out.len());
        out[..count].copy_from_slice(&left[..count]);
        Ok(count)
    }
    fn remove(&mut self, id: u32) -> Result<(), FileProblem> {
        self.0.remove(&id);
        Ok(())
    }
}

impl Printer {
    fn new(name: &str, card: Given) -> Self {
        let mut machine = Machine::new(printer_profile(), [30.0, 20.0, 5.0]);
        machine.fed = true;
        let config = StationConfig {
            name: name.into(),
            can: Can {
                tools: Tools::only(Kind::Printer),
                model: String::new(),
                min: [0.0; 3],
                max: [250.0; 3],
                shape: Shape::Square,
                finest: 100,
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
            slicing: String::new(),
            reach: None,
            places: Vec::new(),
            heads: false,
            settings: String::new(),
            levels: false,
            bed: None,
            unchecked: false,
            unmeasured: false,
            things: Vec::new(),
            boards: Vec::new(),
            screws: Default::default(),
        };
        let mut shop = Shop::new(
            vec![config],
            Slot {
                memory: Memory::new(1 << 20),
                there: Vec::new(),
                card,
            },
        );
        shop.stations[0].spots[0].loaded = Some(Material {
            kind: "PLA".into(),
            colour: "#ffffff".into(),
            finish: String::new(),
        });
        Self {
            shop,
            rig: Rig(machine),
            spares: hs_shop_device::Spares::default(),
        }
    }

    /// What the app hears.
    fn ask(&mut self, what: What) -> Said {
        let request = w::Request { what: Some(what) }.to_bytes();
        let answer = self.shop.request(true, &request, &mut [&mut self.rig]);
        w::Answer::decode(&answer[..]).unwrap().what.unwrap()
    }

    fn look(&mut self) -> String {
        match self.ask(What::Look) {
            Said::Json(json) => json,
            other => panic!("{other:?}"),
        }
    }

    /// Takes a file from the app.
    fn upload(&mut self, name: &str, bytes: &[u8]) -> u32 {
        let len = bytes.len() as u32;
        let id = self.shop.begin_file(name, len, None).unwrap();
        for (i, piece) in bytes.chunks(1000).enumerate() {
            self.shop.piece(id, i as u32 * 1000, piece).unwrap();
        }
        self.shop.end_file(id).unwrap();
        id
    }

    /// Ten milliseconds.
    fn step(&mut self) {
        for _ in 0..10 {
            self.rig.0.step();
        }
        self.shop.tick(self.rig.0.ms, &mut [&mut self.rig]);
        self.shop.kept();
    }
}

#[derive(Clone)]
struct Shared(Rc<RefCell<Printer>>);

impl hs_device::Machine for Shared {
    fn request(&mut self, _owner: bool, _request: &[u8]) -> Vec<u8> {
        Vec::new()
    }

    fn cell(&mut self, cell: &hs_device::Cell, random: u64) {
        let shop = &mut self.0.borrow_mut().shop;
        shop.set_group(cell.me, &cell.others, random);
    }

    fn say(&mut self) -> Option<(hs_device::Member, Vec<u8>)> {
        let Printer { shop, rig, .. } = &mut *self.0.borrow_mut();
        shop.say(rig.0.ms)
    }

    fn hear(&mut self, from: hs_device::Member, message: &[u8]) {
        let Printer { shop, rig, .. } = &mut *self.0.borrow_mut();
        shop.hear(rig.0.ms, from, message, &mut [rig]);
    }

    fn random(&mut self, random: fn(&mut [u8])) {
        hs_shop_device::share(&mut self.0.borrow_mut().shop, random);
    }

    fn fetch(&mut self) -> Option<Fetch> {
        hs_shop_device::fetch(&self.0.borrow().shop)
    }

    fn fetched(&mut self, id: &FileId, at: u32, bytes: &[u8]) -> bool {
        hs_shop_device::fetched(&mut self.0.borrow_mut().shop, id, at, bytes)
    }

    fn fetch_over(&mut self, id: &FileId, how: Result<(), FetchProblem>) {
        hs_shop_device::fetch_over(&mut self.0.borrow_mut().shop, id, how);
    }

    fn give(&mut self, id: &FileId, at: u32, out: &mut [u8]) -> Option<(FileKey, usize)> {
        hs_shop_device::give(&mut self.0.borrow_mut().shop, id, at, out)
    }

    fn kept_file(&mut self, index: usize) -> Option<FileRef> {
        let Printer { shop, spares, .. } = &mut *self.0.borrow_mut();
        spares.kept_file(shop, index)
    }

    fn file_to_forget(&mut self) -> Option<FileRef> {
        let Printer { shop, spares, .. } = &mut *self.0.borrow_mut();
        spares.file_to_forget(shop)
    }

    fn standing(&mut self, standing: Option<&Standing>) {
        hs_shop_device::standing(&mut self.0.borrow_mut().shop, standing);
    }

    fn record(&mut self, key: &[u8], now: Option<(&[u8], Version)>) {
        hs_shop_device::record(&mut self.0.borrow_mut().shop, key, now);
    }

    fn propose(&mut self) -> Option<Proposal> {
        hs_shop_device::propose(&mut self.0.borrow_mut().shop)
    }

    fn decided(&mut self, proposal: &Proposal, outcome: Outcome) {
        hs_shop_device::decided(&mut self.0.borrow_mut().shop, proposal, outcome);
    }

    fn merge(&mut self, key: &[u8], ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Option<Vec<u8>> {
        hs_shop_device::merge(key, ours, theirs)
    }
}

/// The part of a chip's flash for its own data.
struct Own(Vec<u8>);

impl Flash for Own {
    fn len(&self) -> u32 {
        self.0.len() as u32
    }
    fn read(&mut self, at: u32, out: &mut [u8]) -> bool {
        out.copy_from_slice(&self.0[at as usize..][..out.len()]);
        true
    }
    fn erase(&mut self, at: u32) -> bool {
        self.0[at as usize..][..4096].fill(0xff);
        true
    }
    fn write(&mut self, at: u32, bytes: &[u8]) -> bool {
        self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
        true
    }
}

struct Workshop {
    now: Instant,
    devices: Vec<Device<SocketAddr>>,
    printers: Vec<Shared>,
    on: Vec<bool>,
    flash: Vec<Own>,
    key: FleetKey,
    /// All that went over the network.
    air: Vec<u8>,
}

fn address(i: usize) -> SocketAddr {
    SocketAddr::from(([192, 168, 1, 21 + i as u8], 443))
}

impl Workshop {
    /// Printers of one owner, of which the first `members` are a group.
    fn new(count: usize, members: usize) -> Self {
        Self::with(count, members, |_| None)
    }

    /// The same, with cards.
    fn with(count: usize, members: usize, card: impl Fn(usize) -> Given) -> Self {
        let now = Instant::from_micros(5_000_000);
        let printers: Vec<_> = (0..count)
            .map(|i| {
                Shared(Rc::new(RefCell::new(Printer::new(
                    &format!("Printer {i}"),
                    card(i),
                ))))
            })
            .collect();
        let mut flash: Vec<_> = (0..count).map(|_| Own(vec![0xff; 256 * 1024])).collect();
        let mut devices: Vec<_> = (0..count)
            .map(|i| {
                let state = State {
                    network: Some(Network {
                        ssid: Ssid::new(b"Attic").unwrap(),
                        secret: WifiSecret::new(b"correct horse").unwrap(),
                        hostname: Hostname::new("printer").unwrap(),
                    }),
                    users: vec![Fingerprint([5; 32])],
                    ..State::default()
                };
                let root = [i as u8 + 1; 32];
                let mut device = Device::new(&root, Some(&state.to_bytes()), b"", entropy, 1);
                device.set_room(Room {
                    memory: 64 * 1024,
                    copies: 48,
                    largest: 32 * 1024,
                    own: 32 * 1024,
                });
                device.restore_data(&mut flash[i]);
                device.set_unix_time(now, UNIX);
                device.set_machine(Box::new(printers[i].clone()));
                device.network_joined(now, [192, 168, 1, 21 + i as u8], 443);
                device
            })
            .collect();
        let owner = FleetKey::from_seed(&[42; 32]);
        let codes: Vec<_> = devices
            .iter()
            .map(|device| {
                let code = device.pairing_code();
                (code.identity, code.transport.0)
            })
            .collect();
        for (i, device) in devices.iter_mut().enumerate() {
            let cell = u16::from(i < members);
            let card = owner.sign_card(&hs_card::Card {
                identity: codes[i].0,
                transport: codes[i].1,
                signer: device.signer(),
                cell,
                issued: UNIX * 1000,
            });
            let other = usize::from(i == 0);
            let address = [Address {
                port: 443,
                host: Some(AddressHost::Ipv4(&[192, 168, 1, 21 + other as u8])),
            }];
            let public = owner.public();
            let join = JoinFleet {
                fleet_key: public.as_bytes(),
                card: &card,
                start: Some(Start {
                    identity: &codes[other].0.0,
                    transport_key: &codes[other].1,
                    addresses: Some(Addresses {
                        address: Repeated::Of(&address),
                    }),
                }),
            };
            done(device, Ask::JoinFleet(join));
            if i < members {
                let roster = owner.sign_roster(&Roster {
                    cell,
                    serial: 1,
                    members: codes[..members].iter().map(|code| code.0).collect(),
                    helpers: Vec::new(),
                });
                done(device, Ask::Roster(&roster));
            }
        }
        let mut workshop = Self {
            now,
            on: vec![true; count],
            flash,
            key: owner,
            devices,
            printers,
            air: Vec::new(),
        };
        workshop.run(90, "", |_| false);
        workshop
    }

    /// Runs until `done`, or for so many seconds if there is nothing to wait
    /// for.
    fn run(&mut self, seconds: u64, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..seconds * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        assert!(what.is_empty(), "never: {what}");
    }

    /// Ten milliseconds.
    fn step(&mut self) {
        let now = self.now;
        for (i, device) in self.devices.iter_mut().enumerate() {
            if self.on[i] && device.poll_timeout().is_some_and(|due| due <= now) {
                device.handle_timeout(now);
            }
        }
        let mut moved = true;
        while core::mem::take(&mut moved) {
            for i in (0..self.devices.len())
                .filter(|i| self.on[*i])
                .collect::<Vec<_>>()
            {
                while let Some(action) = self.devices[i].poll_action() {
                    if action == Action::SaveData {
                        assert!(self.devices[i].save_data(now, &mut self.flash[i]));
                    }
                }
                let mut buf = [0; 1500];
                while let Some((n, to)) = self.devices[i].poll_udp(now, &mut buf) {
                    self.air.extend_from_slice(&buf[..n]);
                    let there = (0..self.devices.len()).find(|j| address(*j) == to);
                    if let Some(j) = there.filter(|j| self.on[*j]) {
                        self.devices[j].handle_udp(now, address(i), &mut buf[..n]);
                        moved = true;
                    }
                }
            }
        }
        for (printer, on) in self.printers.iter().zip(&self.on) {
            if *on {
                printer.0.borrow_mut().step();
            }
        }
        self.now = Instant::from_micros(now.as_micros() + 10_000);
    }

    fn printer(&self, i: usize) -> std::cell::RefMut<'_, Printer> {
        self.printers[i].0.borrow_mut()
    }

    /// What the owner's app does on a device whose group cannot decide anything.
    fn carry_on(&mut self, i: usize) {
        let answer = self.devices[i].ask(Ask::Standing);
        let standing = standing(&answer);
        assert_eq!(standing.state, StandingState::UNDECIDED, "nobody decides");
        let carry_on = self.key.sign_carry_on(&CarryOn {
            cell: 1,
            count: standing.count + 1,
            after: standing.name.try_into().unwrap(),
            device: self.devices[i].pairing_code().identity,
        });
        done(&mut self.devices[i], Ask::CarryOn(&carry_on));
    }

    fn part(&self, i: usize) -> Part {
        self.printers[i].0.borrow().shop.queue.packages[0].parts[0].clone()
    }

    fn work(&self, i: usize) -> Work {
        self.printers[i].0.borrow().shop.stations[0].work
    }
}

fn package(file: u32) -> Package {
    let part = Part {
        name: "Bracket".into(),
        copies: 2,
        files: vec![file],
        ..Part::default()
    };
    Package {
        name: "Bracket".into(),
        copies: 1,
        parts: vec![part],
        ..Package::default()
    }
}

fn bracket() -> String {
    let mut gcode = String::from(
        "; filament_type = PLA\n; layer_height = 0.2\n; nozzle_diameter = 0.4\n\
         G28\nM83\nM109 S200\nG1 Z0.2 F600\nG1 X10 Y10 F9000\nG1 X40 E1 F6000\n\
         G1 Y40 E1\nG1 X10 E1\nG1 Y10 E1\nG1 Z10\n",
    );
    for i in 0..5000 {
        gcode.push_str(&format!("; note {i} for whoever reads this\n"));
    }
    gcode
}

#[test]
fn a_job_given_to_one_printer_is_made_by_the_others_wherever_its_file_is() {
    // The first three share a queue; the fourth is the same owner's, on its own.
    let mut workshop = Workshop::new(4, 3);
    let gcode = bracket();
    workshop.air.clear();
    let shared = {
        let mut first = workshop.printer(0);
        let file = first.upload("bracket.gcode", gcode.as_bytes());
        first.shop.add(package(file)).unwrap();
        first.shop.queue.files[0].shared.unwrap()
    };

    // The first has something on its bed, so the second makes one.
    workshop.printer(1).shop.clear(0, true);
    workshop.run(60, "the second makes one", |w| {
        matches!(w.work(1), Work::Making(_))
    });

    // Then the third is free. Once it has the job, the first is switched off: the
    // file comes from the second.
    workshop.printer(2).shop.clear(0, true);
    workshop.run(60, "the third has the other", |w| {
        matches!(w.work(2), Work::Fetching(_)) && w.printer(2).shop.wanted().is_some()
    });
    workshop.on[0] = false;
    workshop.run(60, "the third makes it", |w| {
        matches!(w.work(2), Work::Making(_))
    });
    let copy = workshop.printer(2).shop.queue.files[0].clone();
    assert_eq!(
        (&copy.name[..], copy.len),
        ("bracket.gcode", gcode.len() as u32)
    );
    workshop.run(600, "both are made", |w| {
        (1..3).all(|i| matches!(w.work(i), Work::Done(..)))
    });
    for i in 1..3 {
        assert!(workshop.printer(i).shop.clear(0, true));
    }

    // Nobody else had any of it, and nothing of it could be read on the way.
    workshop.printer(3).shop.clear(0, true);
    workshop.run(20, "", |_| false);
    assert!(workshop.printer(3).shop.queue.files.is_empty());
    let shows = |text: &[u8]| workshop.air.windows(text.len()).any(|w| w == text);
    assert!(!shows(b"for whoever") && !shows(b"bracket") && !shows(&shared[32..64]));

    // The first hears of both when it is back.
    workshop.on[0] = true;
    workshop.run(120, "the first knows", |w| {
        w.printer(0).shop.queue.packages[0].is_made()
    });
}

#[test]
fn a_job_is_there_though_the_printer_that_it_was_given_to_is_off() {
    // Two share a queue; two more devices of the same owner have a card, one of them
    // with nothing to do with that queue.
    let mut workshop = Workshop::new(4, 3);
    for device in &mut workshop.devices[2..] {
        let room = DepotRoom {
            bytes: 100 << 20,
            files: 100,
        };
        device.set_depot(Box::<Card>::default(), room);
    }
    let gcode = bracket();
    {
        let mut first = workshop.printer(0);
        let file = first.upload("bracket.gcode", gcode.as_bytes());
        first.shop.add(package(file)).unwrap();
    }
    let kept = |w: &Workshop, i: usize| w.devices[i].depot().0 > gcode.len() as u64;
    workshop.run(120, "others keep a copy", |w| kept(w, 2) && kept(w, 3));
    // Whoever keeps it for others does not have it in its own queue, for all that.
    assert!((2..4).all(|i| workshop.printer(i).shop.queue.files.is_empty()));

    // The second takes one, and that moment the first is switched off, before any of
    // the file has left it.
    workshop.printer(1).shop.clear(0, true);
    workshop.run(60, "the second has it", |w| {
        matches!(w.work(1), Work::Fetching(_)) && w.printer(1).shop.wanted().is_some()
    });
    workshop.on[0] = false;
    workshop.run(120, "it makes it", |w| matches!(w.work(1), Work::Making(_)));
    workshop.run(600, "it is made", |w| matches!(w.work(1), Work::Done(..)));
    assert!(workshop.printer(1).shop.clear(0, true));

    // Once both are made, nobody keeps it any more.
    workshop.on[0] = true;
    workshop.run(600, "the other one too", |w| {
        matches!(w.work(1), Work::Done(..))
    });
    assert!(workshop.printer(1).shop.clear(0, true));
    workshop.run(120, "the first knows", |w| {
        w.printer(0).shop.queue.packages[0].is_made()
    });
    {
        // It can be had back for as long as a few others have not been taken out
        // after it.
        let shop = &mut workshop.printer(0);
        let made = shop.shop.queue.packages[0].id;
        assert!(shop.shop.remove(made));
        for i in 0..10 {
            let file = shop.upload(&format!("{i}.gcode"), b"G28\n");
            let id = shop.shop.add(package(file)).unwrap();
            assert!(shop.shop.remove(id));
        }
    }
    workshop.run(300, "it is forgotten", |w| {
        (2..4).all(|i| w.devices[i].depot().0 < 1000)
    });
}

#[test]
fn of_two_one_goes_on_by_itself_and_told_to_both_do_and_are_one_again() {
    let mut workshop = Workshop::new(2, 2);
    let gcode = bracket();
    {
        let mut first = workshop.printer(0);
        let file = first.upload("bracket.gcode", gcode.as_bytes());
        let mut package = package(file);
        package.copies = 3;
        first.shop.add(package).unwrap();
    }
    for i in 0..2 {
        workshop.printer(i).shop.clear(0, true);
    }
    let both = |w: &Workshop| (0..2).all(|i| matches!(w.work(i), Work::Making(_)));
    workshop.run(120, "both make one", both);

    // Which of the two goes on without the other: it has a second vote.
    let answer = workshop.devices[0].ask(Ask::Standing);
    let mut members = standing(&answer).member.iter();
    let first = usize::from(members.any(|member| member.goes_first && !member.here));
    let other = 1 - first;

    // They lose sight of each other: each has its own network now.
    let done = |i: usize| move |w: &Workshop| matches!(w.work(i), Work::Done(..));
    workshop.on[other] = false;
    workshop.run(600, "the first is done", done(first));
    workshop.printer(first).shop.clear(0, true);
    workshop.run(60, "it goes on by itself", |w| {
        matches!(w.work(first), Work::Making(_))
    });
    // The other does not, until it is told to.
    workshop.on[first] = false;
    workshop.on[other] = true;
    workshop.run(600, "the other is done", done(other));
    workshop.printer(other).shop.clear(0, true);
    workshop.run(60, "", |_| false);
    assert_eq!(workshop.work(other), Work::Clear, "not without the first");
    workshop.carry_on(other);
    workshop.run(60, "the other goes on", |w| {
        matches!(w.work(other), Work::Making(_))
    });
    assert_eq!((workshop.part(0).made, workshop.part(1).made), (1, 1));

    // One again, both know of all: two are made, two are being made, and there are
    // two to make.
    workshop.on = vec![true; 2];
    workshop.run(120, "they agree", |w| {
        (0..2).all(|i| (w.part(i).made, w.part(i).making) == (2, 2))
    });
    for _ in 0..60_000 {
        for i in 0..2 {
            if matches!(workshop.work(i), Work::Done(..)) {
                workshop.printer(i).shop.clear(0, true);
            }
        }
        workshop.step();
        if (0..2).all(|i| workshop.part(i).made == 6) {
            break;
        }
    }
    workshop.run(30, "", |_| false);
    for i in 0..2 {
        assert_eq!((workshop.part(i).made, workshop.part(i).making), (6, 0));
        assert_eq!(workshop.work(i), Work::Clear);
    }
}

/// A slicer that is not one, and its release: signed if the signature begins with 1.
fn slicer(name: &str, interface: Interface, serial: u32, len: u32) -> (Vec<u8>, Release) {
    let bytes: Vec<u8> = (0..len).map(|i| (i * i / 7 + serial) as u8).collect();
    let release = Release {
        role: Role::Prints,
        interface,
        serial,
        sha: [serial as u8; 32],
        pack: hs_shop_device::name_of_pack(&bytes),
        name: name.into(),
        version: format!("{serial}.0"),
    };
    (bytes, release)
}
/// Has a printer know of slicers, of which its firmware was made with one.
fn know(workshop: &Workshop, i: usize, first: &Release) {
    // For good, as what is in firmware is.
    let first: &'static [u8] = first.to_bytes().leak();
    workshop.printer(i).shop.set_slicer(hs_shop::Slicer {
        part: |_| None,
        interfaces: &[(2, 4, 1), (3, 1, 0)],
        signed: |_, signature| signature[0] == 1,
        first: vec![first].leak(),
    });
}
fn offer(
    workshop: &Workshop,
    i: usize,
    release: &Release,
    signed: bool,
    approved: bool,
) -> Result<bool, &'static str> {
    let (shop, signature) = (&mut workshop.printer(i).shop, [u8::from(signed); 2420]);
    shop.offer_slicer(&release.to_bytes(), &signature, approved)
}
fn give(workshop: &mut Workshop, i: usize, bytes: &[u8]) -> Result<(), &'static str> {
    let shop = &mut workshop.printer(i).shop;
    let mut pieces = (0..).step_by(4096).zip(bytes.chunks(4096));
    pieces.try_for_each(|(at, piece)| shop.give_pack(at, piece))
}

#[test]
fn a_slicer_that_one_printer_is_given_all_of_the_owners_have() {
    // The releases that are in the source are of what is beside them, and signed; and there is
    // one for each role.
    let mut roles = Role::ALL.to_vec();
    for (whole, first) in hs_slicer::FILES.iter().zip(hs_slicer::RELEASES) {
        let len = usize::from(u16::from_be_bytes([whole[0], whole[1]]));
        let (record, signature) = whole[2..2 + len].split_at(len - 2420);
        let real = Release::read(record).expect("it can be read");
        assert!(record == *first);
        assert!(real.pack == hs_shop_device::name_of_pack(&whole[2 + len..]));
        assert!(hs_shop_device::signed(record, signature));
        assert!(!hs_shop_device::signed(&record[1..], signature));
        let mut has = hs_slicer::INTERFACES.iter();
        assert!(has.any(|has| hs_shop::runs(*has, real.interface)));
        roles.retain(|role| *role != real.role);
    }
    assert_eq!(roles, []);

    let (bytes, first) = slicer("Cura", (2, 0, 3), 5, 200_000);
    // The first two share a queue, the third is on its own.
    let mut workshop = Workshop::with(3, 2, |_| Some(Vec::new()));
    for i in 0..3 {
        know(&workshop, i, &first);
    }
    let state = |w: &Workshop, i: usize| w.printer(i).look();
    let has = |w: &Workshop, i: usize, version: &str| {
        state(w, i).contains(&format!(
            "\"pack\":{{\"here\":true,\"name\":\"Cura\",\"version\":\"{version}\""
        ))
    };
    workshop.run(30, "", |_| false);
    assert!((0..3).all(|i| !has(&workshop, i, "5.0")));
    assert!(state(&workshop, 0).contains("\"interfaces\":[\"2.4.1\",\"3.1.0\"]"));
    {
        let shop = &mut workshop.printer(0).shop;
        // One that is not it, or not in order, is not taken.
        for (at, piece) in (0..).step_by(4096).zip(bytes.chunks(4096)) {
            let mut wrong = piece.to_vec();
            wrong[0] ^= u8::from(at == 8192);
            let last = at as usize + piece.len() == bytes.len();
            assert_eq!(
                shop.give_pack(at, &wrong),
                if last { Err("not it") } else { Ok(()) }
            );
        }
        assert_eq!(shop.give_pack(4096, &bytes[4096..]), Err("order"));
    }
    assert_eq!(give(&mut workshop, 0, &bytes), Ok(()));
    assert!(has(&workshop, 0, "5.0") && !has(&workshop, 1, "5.0"));
    // One that it shares a queue with hears of it. The others look every five minutes.
    workshop.run(30, "the second has it", |w| has(w, 1, "5.0"));
    workshop.run(400, "the others have it", |w| {
        has(w, 1, "5.0") && has(w, 2, "5.0")
    });
    let read = What::ReadPart(w::ReadPart {
        name: "slicer.pack".into(),
        at: 100,
    });
    let Said::Piece(piece) = workshop.printer(2).ask(read) else {
        panic!("it is there");
    };
    assert!(piece.size == 200_000 && piece.data.len() > 10_000);
    assert_eq!(piece.data, bytes[100..][..piece.data.len()]);

    // A newer one: signed, and for an interface that the firmware knows. The old one is
    // used until it is there.
    let (newer, next) = slicer("Cura", (3, 1, 0), 6, 150_000);
    {
        let shop = &workshop;
        let offer = |shop: &Workshop, release: &Release, signed, approved| {
            offer(shop, 1, release, signed, approved)
        };
        let of = |interface, serial| slicer("Cura", interface, serial, 99).1;
        // Another major version, or more than the app has of its own: not even for the owner.
        for needs in [(1, 9, 0), (4, 0, 0), (2, 5, 0), (2, 4, 2), (3, 1, 1)] {
            assert_eq!(offer(shop, &of(needs, 7), true, true), Err("interface"));
        }
        // As much as the app has, or less.
        for needs in [(2, 4, 1), (2, 4, 0), (2, 3, 9), (3, 0, 0), (3, 1, 0)] {
            assert_eq!(offer(shop, &of(needs, 7), false, false), Err("not signed"));
        }
        assert_eq!(
            offer(shop, &of((3, 0, 0), 4), true, false),
            Err("not newer")
        );
        assert_eq!(offer(shop, &first, true, false), Ok(false));
        assert_eq!(offer(shop, &next, true, false), Ok(true));
    }
    assert!(has(&workshop, 1, "5.0"));
    assert_eq!(give(&mut workshop, 1, &newer), Ok(()));
    assert!(has(&workshop, 1, "6.0") && !state(&workshop, 1).contains("\"next\""));
    // The one that it shares a queue with takes it too.
    workshop.run(60, "the first has the newer one", |w| has(w, 0, "6.0"));
    // It is still there after a restart, and the firmware's own does not take its place.
    let kept = workshop.printer(0).shop.to_bytes();
    assert!(workshop.printer(0).shop.restore_bytes(&kept));
    assert!(state(&workshop, 0).contains("\"version\":\"6.0\""));
    assert!(!state(&workshop, 0).contains("\"version\":\"5.0\""));
    assert!(has(&workshop, 0, "6.0"));

    // One for mills has a place of its own beside it, and a page can ask for either.
    let (bytes, mut mills) = slicer("Mill", (2, 0, 0), 3, 30_000);
    mills.role = Role::Mills;
    assert_eq!(offer(&workshop, 0, &mills, true, false), Ok(true));
    assert_eq!(give(&mut workshop, 0, &bytes), Ok(()));
    let has_mills =
        |w: &Workshop, i: usize| state(w, i).contains("\"mills\":{\"here\":true,\"name\":\"Mill\"");
    assert!(has_mills(&workshop, 0) && has(&workshop, 0, "6.0"));
    for (name, size) in [("mill.pack", 30_000), ("slicer.pack", 150_000)] {
        let name = name.into();
        let read = What::ReadPart(w::ReadPart { name, at: 0 });
        let Said::Piece(piece) = workshop.printer(0).ask(read) else {
            panic!("it is there");
        };
        assert_eq!(piece.size, size);
    }
    // The other of the group takes it too, before anybody there needs one.
    workshop.run(60, "the other has it", |w| has_mills(w, 1));

    // Another slicer, which nobody has signed, if a person says so.
    let (other, release) = slicer("Blocks", (2, 0, 0), 1, 5000);
    let offer = |w: &Workshop, approved| offer(w, 0, &release, false, approved);
    assert_eq!(offer(&workshop, false), Err("not signed"));
    assert_eq!(offer(&workshop, true), Ok(true));
    assert_eq!(give(&mut workshop, 0, &other), Ok(()));
    assert!(state(&workshop, 0).contains("\"here\":true,\"name\":\"Blocks\""));
    workshop.run(20, "", |_| false);
    // Which is that printer's own matter.
    assert!(has(&workshop, 1, "6.0"));
    assert!(state(&workshop, 0).contains("\"here\":true,\"name\":\"Blocks\""));
}

/// What a computer writes to a card: a release as it is published.
fn published(release: &Release, bytes: &[u8], signed: bool) -> Vec<u8> {
    let record = release.to_bytes();
    let len = (record.len() + 2420) as u16;
    let signature = [u8::from(signed); 2420];
    [&len.to_be_bytes()[..], &record, &signature, bytes].concat()
}

#[test]
fn what_a_computer_has_put_on_the_card_is_there_without_anybody() {
    let role = |mut made: (Vec<u8>, Release), role| {
        made.1.role = role;
        made
    };
    let cura = slicer("Cura", (2, 0, 0), 5, 200_000);
    let mill = role(slicer("Mill", (2, 0, 0), 2, 9_000), Role::Mills);
    let step = role(slicer("STEP", (2, 0, 0), 2, 8_160), Role::Reads);
    let laser = role(slicer("Laser", (2, 0, 0), 2, 7_000), Role::Cuts);
    let lists = role(slicer("Lists", (9, 0, 0), 2, 7_000), Role::Lists);
    let whole = |made: &(Vec<u8>, Release), signed| published(&made.1, &made.0, signed);
    let mut changed = whole(&laser, true);
    *changed.last_mut().unwrap() ^= 1;
    let card = vec![
        ("PRINTS.SLI", whole(&cura, true)),
        // Not signed; cut short; changed; and for another firmware.
        ("MILLS.SLI", whole(&mill, false)),
        ("READS.SLI", whole(&step, true)[..9000].to_vec()),
        ("CUTS.SLI", changed),
        ("LISTS.SLI", whole(&lists, true)),
    ];
    let good = vec![
        ("PRINTS.SLI", whole(&cura, true)),
        ("MILLS.SLI", whole(&mill, true)),
        ("READS.SLI", whole(&step, true)),
        ("CUTS.SLI", whole(&laser, true)),
        // One of these has the name of another.
        ("LISTS.SLI", whole(&laser, true)),
    ];
    // Each on its own, as they would give each other what is missing.
    let alone = |card: &Vec<_>| {
        let workshop = Workshop::with(2, 0, |i| (i == 0).then(|| card.clone()));
        know(&workshop, 0, &cura.1);
        workshop
    };
    let (mut workshop, mut bad) = (alone(&good), alone(&card));
    let here = |w: &Workshop| {
        let state = w.printer(0).look();
        ["pack", "mills", "reads", "cuts", "lists"]
            .map(|name| state.contains(&format!("\"{name}\":{{\"here\":true")))
    };
    workshop.run(5, "", |_| false);
    bad.run(5, "", |_| false);
    assert_eq!(here(&bad), [true, false, false, false, false]);
    assert_eq!(here(&workshop), [true, true, true, true, false]);
    let read = What::ReadPart(w::ReadPart {
        name: "reader.pack".into(),
        at: 8_000,
    });
    let Said::Piece(piece) = workshop.printer(0).ask(read) else {
        panic!("it is there");
    };
    assert_eq!((piece.size, &piece.data[..]), (8_160, &step.0[8_000..]));
    // What is on the card does not take the place of what is newer.
    let newer = slicer("Cura", (2, 0, 0), 6, 1_000);
    assert_eq!(offer(&workshop, 0, &newer.1, true, false), Ok(true));
    assert_eq!(give(&mut workshop, 0, &newer.0), Ok(()));
    let kept = workshop.printer(0).shop.to_bytes();
    assert!(workshop.printer(0).shop.restore_bytes(&kept));
    workshop.run(5, "", |_| false);
    assert!(
        workshop
            .printer(0)
            .look()
            .contains("\"name\":\"Cura\",\"version\":\"6.0\"")
    );
}

#[test]
fn a_printer_without_a_card_only_knows_which_there_are() {
    let (bytes, first) = slicer("Cura", (2, 0, 0), 5, 100_000);
    // They share a queue, and only the second has a card.
    let mut workshop = Workshop::with(2, 2, |i| (i == 1).then(Vec::new));
    know(&workshop, 0, &first);
    know(&workshop, 1, &first);
    let state = |w: &Workshop| w.printer(0).look();
    let is = |version: &str| {
        format!("\"pack\":{{\"here\":false,\"name\":\"Cura\",\"version\":\"{version}\"")
    };
    assert!(state(&workshop).contains(&is("5.0")));
    assert!(!state(&workshop).contains("\"next\""));

    // It says whether a release is signed, and does not want the rest.
    let next = slicer("Cura", (2, 0, 0), 6, 90_000);
    assert_eq!(
        offer(&workshop, 0, &next.1, false, false),
        Err("not signed")
    );
    assert_eq!(offer(&workshop, 0, &next.1, true, false), Ok(false));
    assert!(state(&workshop).contains(&is("6.0")));
    // Which the browsers that come later hear, also after a restart, until its firmware was
    // made with a newer one.
    let kept = workshop.printer(0).shop.to_bytes();
    know(&workshop, 0, &first);
    assert!(workshop.printer(0).shop.restore_bytes(&kept));
    assert!(state(&workshop).contains(&is("6.0")));
    know(&workshop, 0, &slicer("Cura", (2, 0, 0), 7, 80_000).1);
    assert!(workshop.printer(0).shop.restore_bytes(&kept));
    assert!(state(&workshop).contains(&is("7.0")));

    // Another printer has one. It comes only when somebody asks for it.
    let get = || What::GetSlicer(0);
    assert_eq!(workshop.printer(0).ask(get()), Said::Refused("gone".into()));
    assert_eq!(offer(&workshop, 1, &first, true, false), Ok(true));
    assert_eq!(give(&mut workshop, 1, &bytes), Ok(()));
    workshop.run(60, "it hears of that one", |w| {
        state(w).contains("\"near\":true")
    });
    workshop.run(30, "", |_| false);
    assert!(state(&workshop).contains("\"here\":false"));
    assert!(matches!(workshop.printer(0).ask(get()), Said::Done));
    workshop.run(60, "it is there", |w| {
        state(w).contains("\"pack\":{\"here\":true,\"name\":\"Cura\",\"version\":\"5.0\"")
    });
}
