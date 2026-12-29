// SPDX-License-Identifier: AGPL-3.0-or-later

//! One queue over many groups (`docs/fleet.md`): real shops, with printers that only take
//! their time, over a network that delays, loses and repeats.
//!
//! `PRINTERS=10000 cargo test --release -p hs-shop --test fleet ten_thousand -- --ignored
//! --nocapture` is the large one.

use hs_cnc::{Command, Ended, Refusal, State, Status};
use hs_shop::{
    Change, Decision, Drive, Far, Files, Keeps, Member, NameFile, Package, Part, Shared, Shop,
    StationConfig, Version, Work,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use hs_wire as w;
use w::Message;

mod works;
use works::{gcode, package, part, printer};

/// Milliseconds of a step.
const STEP: u32 = 100;

fn random() -> u32 {
    RANDOM.with(|state| {
        let next = state.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
        state.set(next);
        let mixed = (next ^ (next >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) >> 16) as u32
    })
}

thread_local!(static RANDOM: Cell<u64> = const { Cell::new(0) });

fn seed(seed: u64) {
    RANDOM.with(|state| state.set(seed.wrapping_mul(0xd134_2543_de82_ef95)));
}

/// A printer that takes its time and does nothing else.
struct Press {
    status: Status,
    left: u32,
    takes: u32,
    /// How often it has begun something, and how often it was done.
    begun: u32,
}

impl Press {
    fn new(takes: u32) -> Self {
        static STATUS: OnceLock<Status> = OnceLock::new();
        let status = *STATUS
            .get_or_init(|| works::Works::new(vec![printer("a", 200.0, 80)]).rigs[0].status());
        Self {
            status,
            left: 0,
            takes,
            begun: 0,
        }
    }

    fn step(&mut self) {
        if self.status.job {
            self.left = self.left.saturating_sub(STEP);
            if self.left == 0 {
                (self.status.job, self.status.state) = (false, State::Idle);
                self.status.ended = Some(Ended::Done);
            }
        }
    }
}

impl Drive for Press {
    fn status(&self) -> Status {
        self.status
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        if let Command::Start(_) = command {
            self.begun += 1;
            self.left = self.takes / 2 + random() % self.takes;
            (self.status.job, self.status.ended) = (true, None);
            self.status.state = State::Running;
        }
        Ok(())
    }
    fn wants(&self) -> Option<(u32, usize)> {
        None
    }
    fn feed(&mut self, _at: u32, _bytes: &[u8]) -> usize {
        0
    }
}

/// Files that are still there after a restart, but for those that were being written.
#[derive(Clone, Default, Debug)]
struct Disk(Arc<Mutex<Written>>);

/// Files by number: how long each is to be, and what there is of it.
type Written = BTreeMap<u32, (u32, Vec<u8>)>;

impl Files for Disk {
    fn create(&mut self, id: u32, len: u32) -> bool {
        self.0.lock().unwrap().insert(id, (len, Vec::new()));
        true
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        let mut files = self.0.lock().unwrap();
        let file = &mut files.get_mut(&id).unwrap().1;
        assert_eq!(file.len(), at as usize);
        file.extend_from_slice(bytes);
        true
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        let files = self.0.lock().unwrap();
        let whole = files.get(&id).filter(|f| f.0 as usize == f.1.len());
        let rest = whole
            .and_then(|f| f.1.get(at as usize..))
            .unwrap_or_default();
        let count = rest.len().min(out.len());
        out[..count].copy_from_slice(&rest[..count]);
        count
    }
    fn remove(&mut self, id: u32) {
        self.0.lock().unwrap().remove(&id);
    }
    fn list(&self) -> Vec<(u32, u32)> {
        let files = self.0.lock().unwrap();
        let whole = files.iter().filter(|(_, f)| f.0 as usize == f.1.len());
        whole.map(|(id, file)| (*id, file.0)).collect()
    }
    fn keeps(&self) -> Keeps {
        Keeps::Lasting
    }
}

struct Device {
    id: Member,
    shop: Shop<Disk>,
    disk: Disk,
    press: Press,
    up: bool,
    /// What it knows of the group's records.
    told: BTreeMap<Vec<u8>, Version>,
    asked: Vec<(u32, Change)>,
    /// When the file that it gets is there.
    file: Option<u32>,
    decides: bool,
}

type Values = BTreeMap<Vec<u8>, (Version, Vec<u8>)>;

/// A group: what its devices agree on is agreed on at once, and each hears of it when it does.
struct Group {
    number: u16,
    devices: Vec<Device>,
    records: Values,
    count: u32,
    /// Packets within it that are on their way.
    mail: Vec<(u32, usize, Member, Vec<u8>)>,
    /// And from elsewhere.
    far: Vec<(u32, usize, Member, Vec<u8>)>,
    out: Vec<(usize, Far, Vec<u8>)>,
    /// Files that somebody else has to look for.
    wants: Vec<(usize, Shared, Option<u16>)>,
    sent: u64,
    full: u32,
}

fn id_of(group: u16, i: usize) -> Member {
    let mut id = [0x11; 8];
    id[..2].copy_from_slice(&(group + 1).to_be_bytes());
    id[2] = i as u8 + 1;
    id
}

const NAMING: NameFile = |key, _| {
    Box::new(Name {
        key,
        ..Name::default()
    })
};

#[derive(Debug, Default)]
struct Name {
    key: [u8; 32],
    len: u32,
}

impl hs_shop::Naming for Name {
    fn feed(&mut self, bytes: &[u8]) {
        self.len += bytes.len() as u32;
    }
    fn finish(self: Box<Self>) -> Shared {
        let mut name = [0; 68];
        for (to, from) in name.iter_mut().zip(self.key) {
            *to = from ^ 0x5a;
        }
        name[32..64].copy_from_slice(&self.key);
        name[64..].copy_from_slice(&self.len.to_be_bytes());
        name
    }
}

impl Device {
    fn new(id: Member, group: u16, config: StationConfig, takes: u32, disk: Disk) -> Self {
        let kept = disk.clone();
        let mut shop = Shop::new(vec![config], disk);
        shop.set_naming(NAMING, |out| {
            for piece in out.chunks_mut(4) {
                let bytes = random().to_be_bytes();
                piece.copy_from_slice(&bytes[..piece.len()]);
            }
        });
        shop.set_number(Some(group));
        shop.set_most_kept(1 << 20);
        shop.stations[0].spots[0].loaded = Some(hs_shop::Material {
            kind: "PLA".into(),
            colour: "#ffffff".into(),
            finish: String::new(),
        });
        shop.clear(0, true);
        Self {
            id,
            shop,
            disk: kept,
            press: Press::new(takes),
            up: true,
            told: BTreeMap::new(),
            asked: Vec::new(),
            file: None,
            decides: false,
        }
    }
}

impl Group {
    fn new(number: u16, configs: Vec<StationConfig>, takes: u32) -> Self {
        let devices = configs.into_iter().enumerate();
        let devices = devices.map(|(i, c)| {
            let disk = Disk::default();
            Device::new(id_of(number, i), number, c, takes, disk)
        });
        let mut group = Self {
            number,
            devices: devices.collect(),
            records: BTreeMap::new(),
            count: 0,
            mail: Vec::new(),
            far: Vec::new(),
            out: Vec::new(),
            wants: Vec::new(),
            sent: 0,
            full: 0,
        };
        group.introduce();
        group
    }

    fn introduce(&mut self) {
        let all: Vec<(Member, bool)> = self.devices.iter().map(|d| (d.id, d.up)).collect();
        for device in &mut self.devices {
            let others = all.iter().filter(|(id, _)| *id != device.id);
            let others: Vec<_> = others.map(|(id, up)| (*id, *up && device.up)).collect();
            let random = u64::from(random()) << 32 | u64::from(random());
            device.shop.set_group(device.id, &others, random);
        }
    }

    fn decides(&self) -> bool {
        self.devices.iter().filter(|d| d.up).count() * 2 > self.devices.len()
    }

    fn apply(&mut self, change: &Change) -> Decision {
        let now = self.records.get(&change.key).map(|(version, _)| *version);
        if now != change.was {
            return Decision::Changed;
        }
        let Some(value) = &change.value else {
            self.records.remove(&change.key);
            return Decision::Done;
        };
        assert!(value.len() <= 2048, "{}", value.len());
        let size =
            |(key, (_, value)): (&Vec<u8>, &(Version, Vec<u8>))| 16 + key.len() + value.len();
        let others = self.records.iter().filter(|(key, _)| **key != change.key);
        if others.map(size).sum::<usize>() + 16 + change.key.len() + value.len() > 8192 {
            self.full += 1;
            return Decision::Full;
        }
        self.count += 1;
        let record = ((1, self.count), value.clone());
        self.records.insert(change.key.clone(), record);
        Decision::Done
    }

    /// Has a device hear what the records are.
    fn tell(&mut self, i: usize) {
        let device = &mut self.devices[i];
        let records = &self.records;
        let gone = |key: &&Vec<u8>| !records.contains_key(*key);
        for key in device.told.keys().filter(gone).cloned().collect::<Vec<_>>() {
            device.told.remove(&key);
            device.shop.record(&key, None);
        }
        for (key, (version, value)) in records {
            if device.told.get(key) != Some(version) {
                device.told.insert(key.clone(), *version);
                device.shop.record(key, Some((value, *version)));
            }
        }
    }

    fn step(&mut self, now: u32, lose: u32, tended: bool) {
        let decides = self.decides();
        for i in 0..self.devices.len() {
            let device = &mut self.devices[i];
            device.press.step();
            if tended && matches!(device.shop.stations[0].work, Work::Done(..)) {
                assert!(device.shop.clear(0, true));
            }
            // A device goes on printing whatever becomes of the network, and looks at
            // everything less often than it could.
            device.shop.tick(now, &mut [&mut device.press]);
            let is_up = device.up && decides;
            if device.decides != is_up {
                device.decides = is_up;
                device.shop.set_standing(Some(is_up));
            }
            if device.asked.len() < 8
                && let Some(change) = device.shop.propose()
            {
                device.asked.push((now + 20 + random() % 200, change));
            }
            device.shop.kept();
            if !device.up {
                continue;
            }
            while let Some((to, packet)) = device.shop.say(now) {
                self.sent += packet.len() as u64;
                let from = device.id;
                if let Some(to) = (0..16).find(|k| id_of(self.number, *k) == to)
                    && (lose == 0 || !random().is_multiple_of(lose))
                {
                    self.mail.push((now + random() % 50, to, from, packet));
                }
            }
            while let Some((to, packet)) = device.shop.say_far() {
                self.out.push((i, to, packet));
            }
            if let Some((shared, _)) = device.shop.wanted() {
                let ready = *device.file.get_or_insert(now + 300 + random() % 1000);
                if ready <= now {
                    device.file = None;
                    self.wants.push((i, shared, device.shop.wanted_from()));
                }
            } else {
                device.file = None;
            }
            if is_up {
                while let Some(at) = self.devices[i].asked.iter().position(|(at, _)| *at <= now) {
                    let (_, change) = self.devices[i].asked.remove(at);
                    let how = self.apply(&change);
                    self.tell(i);
                    self.devices[i].shop.decided(&change, how);
                }
                if random().is_multiple_of(3) {
                    self.tell(i);
                }
            }
        }
        for (_, to, from, packet) in self.mail.extract_if(.., |(at, ..)| *at <= now) {
            let device = &mut self.devices[to];
            if device.up {
                device
                    .shop
                    .hear(now, from, &packet, &mut [&mut device.press]);
            }
        }
        for (_, to, from, packet) in self.far.extract_if(.., |(at, ..)| *at <= now) {
            let device = &mut self.devices[to];
            if device.up {
                device.shop.hear_far(from, &packet);
            }
        }
        // Most files are to be had within the group.
        for (i, shared, group) in core::mem::take(&mut self.wants) {
            match self.read(&shared) {
                Some(bytes) => self.devices[i].arrives(&shared, Some(&bytes)),
                None => self.wants.push((i, shared, group)),
            }
        }
    }

    fn read(&mut self, shared: &Shared) -> Option<Vec<u8>> {
        let len = u32::from_be_bytes(shared[64..].try_into().unwrap()) as usize;
        let id = shared[..32].try_into().unwrap();
        let mut bytes = vec![0; len];
        let mut up = self.devices.iter_mut().filter(|device| device.up);
        let has = up.find_map(|device| device.shop.give(id, 0, &mut bytes));
        has.filter(|(_, count)| *count == len).map(|_| bytes)
    }

    fn making(&self) -> usize {
        let making = |d: &&Device| matches!(d.shop.stations[0].work, Work::Making(_));
        self.devices.iter().filter(making).count()
    }
}

impl Device {
    fn arrives(&mut self, shared: &Shared, bytes: Option<&[u8]>) {
        let id = shared[..32].try_into().unwrap();
        let mut whole = bytes.is_some();
        for (i, piece) in bytes.unwrap_or_default().chunks(1024).enumerate() {
            whole &= self.shop.arrived(id, i as u32 * 1024, piece);
        }
        self.shop.arrival_over(id, whole);
    }

    fn add(&mut self, name: &str, copies: u16, parts: &[(&str, u16, &str)]) -> u32 {
        let parts: Vec<Part> = parts
            .iter()
            .map(|(name, copies, text)| {
                let id = self.shop.begin_file(name, text.len() as u32, None);
                let id = id.unwrap();
                for (i, piece) in text.as_bytes().chunks(100).enumerate() {
                    self.shop.piece(id, i as u32 * 100, piece).unwrap();
                }
                self.shop.end_file(id).unwrap();
                part(name, *copies, &[id])
            })
            .collect();
        self.shop.add(package(name, copies, parts)).unwrap()
    }
}

struct Fleet {
    now: u32,
    groups: Vec<Group>,
    near: Vec<Vec<usize>>,
    lose: u32,
    /// The same between groups.
    lose_far: u32,
    tended: bool,
    /// What was said between groups: packets and bytes, and the longest.
    far: (u64, u64, usize),
    threads: usize,
}

impl Fleet {
    fn new(groups: Vec<Group>) -> Self {
        let count = groups.len();
        let near = |g| (0..5).map(move |_| (g + 1 + random() as usize % (count - 1)) % count);
        Self {
            now: 1000,
            near: (0..count).map(|g| near(g).collect()).collect(),
            groups,
            lose: 0,
            lose_far: 0,
            tended: true,
            far: (0, 0, 0),
            threads: 1,
        }
    }

    fn of(groups: usize, each: usize, takes: u32) -> Self {
        let config = |_| printer("Ada", 250.0, 80);
        let group = |g| Group::new(g as u16, (0..each).map(config).collect(), takes);
        Self::new((0..groups).map(group).collect())
    }

    fn step(&mut self) {
        self.now += STEP;
        let (now, lose, tended) = (self.now, self.lose, self.tended);
        let size = self.groups.len().div_ceil(self.threads);
        if self.threads == 1 {
            self.groups
                .iter_mut()
                .for_each(|g| g.step(now, lose, tended));
        } else {
            let start = u64::from(random());
            std::thread::scope(|scope| {
                for (t, groups) in self.groups.chunks_mut(size).enumerate() {
                    scope.spawn(move || {
                        seed(start + t as u64);
                        groups.iter_mut().for_each(|g| g.step(now, lose, tended));
                    });
                }
            });
        }
        let lose = self.lose_far;
        for g in 0..self.groups.len() {
            for (i, to, packet) in core::mem::take(&mut self.groups[g].out) {
                let from = self.groups[g].devices[i].id;
                let count = self.groups.len();
                let other = || (g + 1 + random() as usize % (count - 1)) % count;
                let to: Vec<(usize, Option<usize>)> = match to {
                    Far::Anyone => vec![(other(), None)],
                    // Two of a group are not linked with the same ones.
                    Far::Near => match random() % 2 {
                        0 => self.near[g].iter().map(|g| (*g, None)).collect(),
                        _ => (0..5).map(|_| (other(), None)).collect(),
                    },
                    Far::Group(to) => vec![(to.into(), None)],
                    Far::Device(id) => {
                        let to = u16::from_be_bytes([id[0], id[1]]) - 1;
                        vec![(to.into(), Some(usize::from(id[2]) - 1))]
                    }
                };
                for (to, i) in to {
                    self.far.0 += 1;
                    self.far.1 += packet.len() as u64;
                    self.far.2 = self.far.2.max(packet.len());
                    assert!(
                        packet.len() <= LONGEST,
                        "{} bytes: {packet:?}",
                        packet.len()
                    );
                    let to = &mut self.groups[to];
                    let i = i.unwrap_or_else(|| random() as usize % to.devices.len());
                    // Some come twice, much later.
                    let twice = lose > 0 && random().is_multiple_of(lose);
                    for at in 0..1 + u32::from(twice) {
                        if lose == 0 || !random().is_multiple_of(lose) {
                            let at = now + 5 + random() % 200 + at * 5_000;
                            to.far.push((at, i, from, packet.clone()));
                        }
                    }
                }
            }
            for (i, shared, group) in core::mem::take(&mut self.groups[g].wants) {
                let there = group.map(usize::from).filter(|there| *there != g);
                let bytes = there.and_then(|there| self.groups[there].read(&shared));
                // Or some device keeps it for everybody.
                let bytes = bytes.or_else(|| self.groups.iter_mut().find_map(|g| g.read(&shared)));
                self.groups[g].devices[i].arrives(&shared, bytes.as_deref());
            }
        }
    }

    fn run(&mut self, seconds: u32) {
        (0..seconds * 1000 / STEP).for_each(|_| self.step());
    }

    fn until(&mut self, seconds: u32, what: &str, done: impl Fn(&Self) -> bool) -> u32 {
        let start = self.now;
        while self.now - start < seconds * 1000 {
            if done(self) {
                return (self.now - start) / 1000;
            }
            self.step();
        }
        self.show();
        panic!("never: {what}");
    }

    /// Says how things stand, for whoever looks into a failure.
    fn show(&self) {
        for group in self
            .groups
            .iter()
            .filter(|g| !g.records.is_empty())
            .take(20)
        {
            for (i, device) in group.devices.iter().enumerate() {
                let (work, idle) = (device.shop.stations[0].work, device.up);
                eprintln!("group {} device {i}: up {idle}, {work:?}", group.number);
                for p in &device.shop.queue.packages {
                    let parts = p.parts.iter().map(|part| {
                        let Part {
                            copies,
                            made,
                            making,
                            away,
                            ..
                        } = part;
                        format!("{copies} of which {made} made, {making} being made, {away} away")
                    });
                    let parts: Vec<_> = parts.collect();
                    eprintln!(
                        "  {:?} × {} from {:?}: {parts:?}",
                        p.share, p.copies, p.origin
                    );
                }
            }
        }
    }

    fn begun(&self) -> u32 {
        let devices = self.groups.iter().flat_map(|group| &group.devices);
        devices.map(|device| device.press.begun).sum()
    }

    fn making(&self) -> usize {
        self.groups.iter().map(Group::making).sum()
    }

    /// The first that was added in that group.
    fn package(&self, group: usize, i: usize) -> Option<&Package> {
        let mut packages = self.groups[group].devices[i].shop.queue.packages.iter();
        packages.find(|package| package.origin.is_none())
    }

    fn devices(&self) -> impl Iterator<Item = &Device> {
        self.groups.iter().flat_map(|group| &group.devices)
    }

    /// Has the app of a device ask something, and gives what it answers.
    fn ask(&mut self, group: usize, i: usize, what: w::RequestWhat) -> w::AnswerWhat {
        let device = &mut self.groups[group].devices[i];
        works::ask(&mut device.shop, &mut [&mut device.press], what)
    }

    /// The names of all jobs in the line, as one device has it.
    fn line(&mut self, group: usize, i: usize) -> Vec<(String, w::Key)> {
        let page = w::Page {
            skip: 0,
            most: 100,
            made: false,
        };
        let w::AnswerWhat::Json(json) = self.ask(group, i, w::RequestWhat::Line(page)) else {
            panic!("no line");
        };
        let mut out = Vec::new();
        for job in json.split("{\"key\":\"").skip(1) {
            let (home, rest) = job.split_once('-').unwrap();
            let (number, rest) = rest.split_once('"').unwrap();
            let name = rest.split("\"name\":\"").nth(1).unwrap();
            let home = (0..8).map(|i| u8::from_str_radix(&home[2 * i..2 * i + 2], 16).unwrap());
            let key = w::Key {
                home: home.collect(),
                number: number.parse().unwrap(),
            };
            out.push((name.split('"').next().unwrap().into(), key));
        }
        out
    }

    /// How many copies each group has of each job that nobody there has begun, for whoever looks
    /// into a failure.
    #[allow(dead_code)]
    fn waiting(&self) -> String {
        let mut out = format!("at {} ms:", self.now);
        for group in &self.groups {
            for p in &group.devices[0].shop.queue.packages {
                for part in &p.parts {
                    let left = (part.copies * p.copies).saturating_sub(part.made + part.making);
                    if left > 0 {
                        let from = p.origin.map(|o| (o.group, o.settled));
                        let works = group.devices.iter().map(|d| d.shop.stations[0].work);
                        let free = works.filter(|work| *work == Work::Clear).count();
                        out += &format!(
                            " {} has {left} of {} from {from:?}, {free} free;",
                            group.number, p.name
                        );
                    }
                }
            }
        }
        out
    }

    /// Runs on, and gives what every print is of that is begun meanwhile, and when.
    fn watch(&mut self, seconds: u32) -> Vec<(u32, String)> {
        let mut was: Vec<u32> = self.devices().map(|d| d.press.begun).collect();
        let mut seen = Vec::new();
        for _ in 0..seconds * 1000 / STEP {
            self.step();
            if std::env::var("WAITING").is_ok() && self.now.is_multiple_of(1000) {
                println!("{}", self.waiting());
            }
            let now = self.now;
            for (device, was) in self.groups.iter().flat_map(|g| &g.devices).zip(&mut was) {
                if device.press.begun != *was {
                    *was = device.press.begun;
                    let names = device.shop.stations[0].guest.clone();
                    seen.push((now, names.unwrap_or_default().package));
                }
            }
        }
        seen
    }

    /// Nothing of another group's is left anywhere.
    fn is_tidy(&self) -> bool {
        let mut devices = self.groups.iter().flat_map(|group| &group.devices);
        devices.all(|d| d.shop.queue.packages.iter().all(|p| p.origin.is_none()))
    }
}

#[test]
fn what_is_added_on_one_printer_is_made_by_all_groups() {
    seed(1);
    let mut fleet = Fleet::of(12, 4, 60_000);
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    fleet.groups[0].devices[1].add("Lamps", 1, &[("lamp", 200, &text)]);
    let took = fleet.until(120, "all 48 make one", |f| f.making() == 48);
    println!("all 48 after {took} s");
    fleet.until(1500, "all are made", |f| {
        (0..4).all(|i| f.package(0, i).is_some_and(Package::is_made))
    });
    assert_eq!(fleet.begun(), 200, "and not one more");
    fleet.until(120, "all is over", Fleet::is_tidy);
}

/// `PRINTERS`: how many, in groups of sixteen.
fn printers() -> usize {
    let set = std::env::var("PRINTERS").ok();
    set.map_or(10_000, |count| count.parse().unwrap())
}

#[test]
#[ignore = "takes minutes"]
fn ten_thousand_printers_make_what_is_added_on_one() {
    seed(5);
    let (groups, each) = (printers().div_ceil(16), 16);
    // Prints of ten minutes to half an hour.
    let mut fleet = Fleet::of(groups, each, 1_200_000);
    loses(&mut fleet);
    fleet.threads = std::thread::available_parallelism().map_or(1, usize::from);
    fleet.run(3);
    let all = groups * each;
    let quiet = fleet.far;
    fleet.run(60);
    let quiet = (fleet.far.1 - quiet.1) as f64 / 60.0 / all as f64;
    println!("{all} printers in {groups} groups; {quiet:.2} bytes/s from each to others, idle");
    let text = gcode("PLA", 0.2, 40);
    let wanted = all as u16 + 2_000;
    fleet.groups[0].devices[1].add("Lamps", 1, &[("lamp", wanted, &text)]);
    let before = fleet.far;
    for (share, name) in [(50, "half"), (90, "90%"), (99, "99%"), (100, "all")] {
        let start = fleet.now;
        fleet.until(3_600, name, |f| f.making() * 100 >= all * share);
        println!(
            "{name} are printing after {} s more",
            (fleet.now - start) / 1000
        );
    }
    let took = (fleet.now - 63_000) / 1000;
    let bytes = (fleet.far.1 - before.1) as f64 / all as f64;
    println!(
        "in {took} s, {bytes:.0} bytes from each; the longest packet {}",
        fleet.far.2
    );
    // By now some have become free, and begin with what is left.
    fleet.run(620);
    // Somebody has something urgent, and moves it to the top on another printer.
    let text = gcode("PLA", 0.2, 41);
    fleet.groups[groups / 2].devices[2].add("Urgent", 1, &[("urgent", 100, &text)]);
    fleet.run(10);
    let far = groups - 1;
    let (_, job) = fleet.line(far, 1).into_iter().next_back().unwrap();
    let first = w::ChangeJob {
        job: Some(job),
        what: Some(w::ChangeJobWhat::First),
    };
    fleet.ask(far, 1, w::RequestWhat::ChangeJob(first));
    let mut begun = fleet.watch(5);
    let late = begun.len();
    begun.extend(fleet.watch(115));
    let (count, worst) = slips(&begun[late..], |a, b| a == "Urgent" && b == "Lamps");
    let mut urgent = begun.iter().filter(|(_, name)| name == "Urgent");
    println!(
        "{} of 100 urgent ones begun, the last after {:?} ms, among {} in two minutes; \
         {count} others up to {worst} ms too early",
        urgent.clone().count(),
        urgent.next_back().map(|(at, _)| at - (fleet.now - 120_000)),
        begun.len(),
    );
    let before = fleet.far.1;
    let (json, steps) = survey(&mut fleet, far, w::Survey::default());
    println!(
        "all printers counted after {} ms, {} bytes from each: {json}",
        steps * STEP,
        (fleet.far.1 - before) / all as u64
    );
    let wanted = wanted + 100;
    fleet.until(20_000, "all are made", |f| {
        f.package(0, 1).is_some_and(Package::is_made)
    });
    println!("all {wanted} made after {} minutes", fleet.now / 60_000);
    assert_eq!(fleet.begun(), u32::from(wanted), "and not one more");
    fleet.until(600, "all is over", Fleet::is_tidy);
    let records = |g: &Group| g.records.values().map(|(_, v)| v.len()).sum::<usize>();
    println!(
        "the most records a group has now: {:?}",
        fleet.groups.iter().map(records).max()
    );
}

impl Fleet {
    /// Switches a device off, or on again: it has forgotten what it said to others.
    fn switch(&mut self, group: usize, i: usize, up: bool) {
        self.groups[group].devices[i].up = up;
        self.groups[group].introduce();
        let device = &mut self.groups[group].devices[i];
        if up {
            let kept = device.shop.to_bytes();
            let is_making = device.press.status.job;
            let config = device.shop.stations[0].config.clone();
            let takes = device.press.takes;
            if !is_making {
                let begun = device.press.begun;
                let mut new =
                    Device::new(device.id, group as u16, config, takes, device.disk.clone());
                assert!(new.shop.restore_bytes(&kept));
                new.shop.clear(0, true);
                new.press.begun = begun;
                *device = new;
                self.groups[group].introduce();
                // What the group had agreed on is in its flash, and comes first of all.
                self.groups[group].tell(i);
            }
        }
    }
}

/// Lost, late and repeated packets; devices that restart; groups that are cut off for a while.
#[test]
fn nothing_is_made_twice_or_lost_whatever_happens() {
    let runs = std::env::var("RUNS").map_or(12, |runs| runs.parse().unwrap());
    let from = std::env::var("FROM").map_or(1, |from| from.parse().unwrap());
    for run in from..from + runs {
        seed(run);
        let mut fleet = Fleet::of(7, 3, 30_000);
        fleet.lose = 4 + run as u32 % 5;
        fleet.lose_far = fleet.lose;
        fleet.run(3);
        let mut wanted = 0;
        for (g, count) in [(0, 90), (3, 25)] {
            let text = gcode("PLA", 0.2, 40 + count);
            let count = count as u16;
            fleet.groups[g].devices[1].add("Lamps", 1, &[("lamp", count, &text)]);
            wanted += u32::from(count);
        }
        for _ in 0..60 {
            fleet.run(1 + random() % 8);
            let (g, i) = (random() as usize % 7, random() as usize % 3);
            match random() % 6 {
                // A whole group.
                0 => (0..3).for_each(|i| fleet.switch(g, i, false)),
                1 | 2 => {
                    let up = !fleet.groups[g].devices[i].up;
                    fleet.switch(g, i, up);
                }
                _ => {
                    for i in 0..3 {
                        if !fleet.groups[g].devices[i].up {
                            fleet.switch(g, i, true);
                        }
                    }
                }
            }
        }
        for g in 0..7 {
            for i in 0..3 {
                if !fleet.groups[g].devices[i].up {
                    fleet.switch(g, i, true);
                }
            }
        }
        let made = |f: &Fleet, g| f.package(g, 0).is_some_and(Package::is_made);
        fleet.until(7_000, &format!("run {run}: all are made"), |f| {
            made(f, 0) && made(f, 3)
        });
        if fleet.begun() != wanted {
            fleet.show();
        }
        assert_eq!(fleet.begun(), wanted, "run {run}");
        fleet.until(4_000, &format!("run {run}: all is over"), Fleet::is_tidy);
        let lots = fleet
            .groups
            .iter()
            .flat_map(|g| &g.devices[0].shop.queue.packages);
        assert!(lots.flat_map(|p| &p.parts).all(|part| part.away == 0));
    }
}

/// Only one group of forty has a mill, and nobody knows of it.
#[test]
fn what_only_one_machine_far_away_can_make_finds_it() {
    seed(2);
    let mut groups: Vec<Group> = Vec::new();
    for g in 0..40 {
        let mut configs = vec![printer("Ada", 250.0, 80), printer("Bo", 250.0, 80)];
        if g == 29 {
            configs.push(works::mill());
        }
        groups.push(Group::new(g, configs, 60_000));
    }
    let mut fleet = Fleet::new(groups);
    fleet.run(80);
    let before = fleet.far.0;
    let text = "M3 S12000\nG0 X10 Y10\nG1 Z-1 F100\nG1 X20\nM5\n";
    fleet.groups[3].devices[0].add("Tray", 1, &[("tray", 1, text)]);
    // Whoever is at the mill has to set it up for it.
    let mill = |f: &Fleet| f.groups[29].devices[2].shop.stations[0].work;
    let is_there = |f: &Fleet| matches!(mill(f), Work::SetUp(_));
    let took = fleet.until(120, "the mill has it", is_there);
    let packets = fleet.far.0 - before;
    println!("found after {took} s, with {packets} packets");
}

/// Groups that their owner has not put together do not share anything.
#[test]
fn only_groups_of_the_same_team_share() {
    seed(3);
    let config = || vec![printer("Ada", 250.0, 80), printer("Bo", 250.0, 80)];
    let mut fleet = Fleet::new((0..4).map(|g| Group::new(g, config(), 60_000)).collect());
    for i in 0..2 {
        fleet.groups[2].devices[i]
            .shop
            .set_number(Some(2 + (1 << 10)));
    }
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    fleet.groups[0].devices[0].add("Lamps", 1, &[("lamp", 40, &text)]);
    fleet.until(120, "the others print", |f| f.making() == 6);
    fleet.run(120);
    let begun = |g: usize| {
        fleet.groups[g]
            .devices
            .iter()
            .map(|d| d.press.begun)
            .sum::<u32>()
    };
    assert_eq!(begun(2), 0);
    assert!(begun(1) > 0 && begun(3) > 0);
}

/// Which copy of an assembly a print is for stays right across groups, and somebody can take
/// one out or back.
#[test]
fn prints_far_away_are_for_the_right_copy() {
    seed(4);
    let mut fleet = Fleet::of(6, 2, 40_000);
    fleet.run(3);
    let (shade, foot) = (gcode("PLA", 0.2, 41), gcode("PLA", 0.2, 42));
    let parts = [("shade", 1, &shade[..]), ("foot", 3, &foot[..])];
    fleet.groups[0].devices[0].add("Lamps", 10, &parts);
    // What each print is said to be for, as it begins.
    let mut seen: BTreeMap<(String, u16), u32> = BTreeMap::new();
    let mut was = vec![0; 12];
    for _ in 0..900 * 1000 / STEP {
        fleet.step();
        let devices = fleet.groups.iter().flat_map(|g| &g.devices);
        for (device, was) in devices.zip(&mut was) {
            if device.press.begun != *was {
                *was = device.press.begun;
                let names = device.shop.stations[0].guest.clone().unwrap();
                assert_eq!((names.package.as_str(), names.sets), ("Lamps", 10));
                *seen.entry((names.part, names.set)).or_default() += 1;
            }
        }
    }
    assert!(fleet.package(0, 0).unwrap().is_made());
    for set in 0..10 {
        let of = |part: &str| seen.get(&(part.into(), set)).copied().unwrap_or(0);
        assert_eq!(
            (of("shade"), of("foot")),
            (1, 3),
            "lamp no. {set}: {seen:?}"
        );
    }
}

#[test]
fn a_package_that_is_taken_out_goes_everywhere_and_one_taken_back_is_made_here() {
    seed(6);
    let mut fleet = Fleet::of(5, 2, 60_000);
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    let id = fleet.groups[0].devices[0].add("Lamps", 1, &[("lamp", 60, &text)]);
    fleet.until(60, "all print", |f| f.making() == 10);
    // Four groups are gone for good.
    for g in 1..5 {
        (0..2).for_each(|i| fleet.switch(g, i, false));
    }
    let left = |f: &Fleet| f.package(0, 0).unwrap().parts[0].clone();
    let away = left(&fleet).away;
    assert!(away > 0);
    let key = left(&fleet).id;
    let request = w::RequestWhat::ChangePart(w::ChangePart {
        package: id,
        part: key,
        what: Some(w::ChangePartWhat::TakeBack),
    });
    let device = &mut fleet.groups[0].devices[0];
    works::ask(&mut device.shop, &mut [&mut device.press], request);
    fleet.until(3_000, "it makes all by itself", |f| left(f).made == 60);
    assert_eq!(left(&fleet).away, 0);

    // They were not gone after all: what they have begun is finished, and nothing else begun.
    for g in 1..5 {
        (0..2).for_each(|i| fleet.switch(g, i, true));
    }
    fleet.until(600, "they have let go of it", Fleet::is_tidy);

    // Taken out while others make it.
    let id = fleet.groups[0].devices[0].add("More", 1, &[("lamp", 60, &text)]);
    fleet.until(200, "all print again", |f| f.making() == 10);
    fleet.groups[0]
        .devices
        .iter_mut()
        .for_each(|d| d.shop.stations[0].resting = true);
    fleet.until(200, "none is made here", |f| f.groups[0].making() == 0);
    // Until everybody has heard.
    fleet.run(3);
    assert!(fleet.groups[0].devices[0].shop.remove(id));
    let begun = fleet.begun();
    fleet.until(900, "nobody has it any more", Fleet::is_tidy);
    assert!(
        fleet.begun() - begun <= 40,
        "{} more",
        fleet.begun() - begun
    );
}

/// What a part's record has room for once was less than sixteen printers with long names.
#[test]
fn sixteen_printers_of_one_group_all_make_the_same_part() {
    seed(7);
    let config = |_| printer("Bambu Lab X1 Carbon!", 250.0, 80);
    let mut fleet = Fleet::of(2, 1, 600_000);
    fleet.groups[0] = Group::new(0, (0..16).map(config).collect(), 600_000);
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    fleet.groups[0].devices[3].add("Lamps", 40, &[("lamp", 2, &text)]);
    fleet.until(60, "all sixteen print", |f| f.groups[0].making() == 16);
}

/// Has a device of a group ask all others how they stand, and gives what it says in the end and
/// after how many steps.
fn survey(fleet: &mut Fleet, group: usize, about: w::Survey) -> (String, u32) {
    let w::AnswerWhat::Number(number) = fleet.ask(group, 1, w::RequestWhat::Survey(about)) else {
        panic!("not asked");
    };
    for step in 0..100 {
        fleet.step();
        let json = fleet.ask(group, 1, w::RequestWhat::Surveyed(number));
        let w::AnswerWhat::Json(json) = json else {
            panic!("{json:?}");
        };
        if json.contains("\"over\":true") {
            return (json, step);
        }
    }
    panic!("it is never over");
}

/// How many prints were begun too early, and by how many milliseconds at most: a later job was
/// begun although there was some of an earlier one that was only begun after that.
fn slips(begun: &[(u32, String)], is_before: impl Fn(&str, &str) -> bool) -> (usize, u32) {
    let late = begun.iter().enumerate().map(|(at, (when, name))| {
        let later = begun[at + 1..].iter();
        let late = later.filter(|(_, other)| is_before(other, name));
        late.map(|(then, _)| then - when).max().unwrap_or(0)
    });
    let late: Vec<u32> = late.filter(|late| *late > 0).collect();
    (late.len(), late.into_iter().max().unwrap_or(0))
}

/// One in how many packets gets lost, if that is said with `LOSE` within groups and `LOSE_FAR`
/// between them.
fn loses(fleet: &mut Fleet) {
    let of = |name| std::env::var(name).map_or(0, |one| one.parse().unwrap());
    (fleet.lose, fleet.lose_far) = (of("LOSE"), of("LOSE_FAR"));
}

/// Seeds to try: more of them with `RUNS`, and others with `FROM`.
fn seeds(first: u64) -> std::ops::Range<u64> {
    let runs = std::env::var("RUNS").map_or(3, |runs| runs.parse().unwrap());
    let first = std::env::var("FROM").map_or(first, |from| from.parse().unwrap());
    first..first + runs
}

/// What is first in the line is begun first, on whatever printer is free next, wherever it was
/// added.
#[test]
fn jobs_are_made_in_the_order_of_the_line() {
    for number in seeds(11) {
        seed(number);
        let mut fleet = Fleet::of(20, 4, 120_000);
        loses(&mut fleet);
        // Every other time one packet of twenty is lost.
        if number.is_multiple_of(2) && fleet.lose == 0 {
            (fleet.lose, fleet.lose_far) = (20, 20);
        }
        fleet.run(3);
        // All have something to do for a while.
        let text = gcode("PLA", 0.2, 40);
        fleet.groups[7].devices[2].add("Zero", 1, &[("zero", 80, &text)]);
        fleet.until(60, "all print", |f| f.making() == 80);
        for k in 1..=12 {
            let text = gcode("PLA", 0.2, 40 + k);
            let (g, i) = (random() as usize % 20, random() as usize % 4);
            fleet.groups[g].devices[i].add(&format!("Job {k:02}"), 1, &[("part", 10, &text)]);
            fleet.run(3);
        }
        let names = |line: Vec<(String, w::Key)>| line.into_iter().map(|(name, _)| name);
        fleet.run(20);
        let line: Vec<String> = names(fleet.line(3, 1)).collect();
        for g in 0..20 {
            assert_eq!(names(fleet.line(g, 0)).collect::<Vec<_>>(), line);
        }
        let begun = fleet.watch(900);
        assert_eq!(fleet.begun(), 200);
        // The last copies of a job are on their way to their printers for a few seconds, and
        // others are free meanwhile.
        let place = |name: &str| line.iter().position(|other| other == name);
        let (count, worst) = slips(&begun, |a, b| place(a) < place(b));
        println!("run {number}: {count} of 120 begun up to {worst} ms too early");
        if std::env::var("WAITING").is_ok() {
            println!("{line:?}\n{begun:?}");
        }
        assert!(worst <= SLIP, "{begun:?}");
    }
}

/// The most that one device can say to another at once: `hs_device`'s `MAX_MACHINE_MESSAGE`.
const LONGEST: usize = 1_100;

/// For how many milliseconds the last copies of a job may be on their way.
const SLIP: u32 = 20_000;

/// Whatever is moved to the top is what every printer begins next, once it has heard.
#[test]
fn what_is_moved_to_the_top_is_begun_next_everywhere() {
    for number in seeds(12) {
        seed(number);
        is_begun_next();
    }
}

fn is_begun_next() {
    let mut fleet = Fleet::of(30, 4, 100_000);
    loses(&mut fleet);
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    fleet.groups[0].devices[0].add("Bulk", 1, &[("bulk", 2_000, &text)]);
    fleet.until(90, "all print", |f| f.making() == 120);
    // By now every group has some of it that is not begun.
    fleet.run(60);
    let text = gcode("PLA", 0.2, 41);
    fleet.groups[13].devices[2].add("Urgent", 1, &[("urgent", 30, &text)]);
    let before: Vec<_> = fleet.watch(10);
    assert!(before.iter().all(|(_, name)| name == "Bulk"));
    // Somebody moves it whose printer has nothing to do with it.
    let (_, key) = fleet.line(22, 1).into_iter().next_back().unwrap();
    let change = |what| {
        let job = Some(key.clone());
        w::RequestWhat::ChangeJob(w::ChangeJob {
            job,
            what: Some(what),
        })
    };
    let done = fleet.ask(22, 1, change(w::ChangeJobWhat::First));
    assert_eq!(done, w::AnswerWhat::Done);
    // Until everybody has heard, and has begun with what it was getting the file of.
    let first = fleet.watch(5);
    let next = fleet.watch(60);
    let (slipped, worst) = slips(&next, |a, b| a == "Urgent" && b == "Bulk");
    let urgent = |begun: &[(u32, String)]| begun.iter().filter(|(_, n)| n == "Urgent").count();
    println!("{slipped} begun up to {worst} ms too early");
    if std::env::var("WAITING").is_ok() {
        println!("[\"Zero\", \"Urgent\", \"Bulk\"]\n{next:?}");
    }
    assert_eq!(urgent(&first) + urgent(&next), 30, "{next:?}");
    assert!(worst <= SLIP, "{next:?}");
    // It is what comes next everywhere, but for the odd one while a last copy is on its way.
    let count = 20_usize.saturating_sub(urgent(&first));
    assert!(urgent(&next[..count]) * 10 >= count * 8, "{next:?}");

    // Held back it is begun nowhere, and it can be taken out from far away.
    let text = gcode("PLA", 0.2, 42);
    fleet.groups[4].devices[0].add("Other", 1, &[("other", 500, &text)]);
    fleet.run(3);
    let (_, key) = fleet.line(9, 0).into_iter().next_back().unwrap();
    let change = |what| {
        let job = Some(key.clone());
        w::RequestWhat::ChangeJob(w::ChangeJob {
            job,
            what: Some(what),
        })
    };
    fleet.ask(9, 0, change(w::ChangeJobWhat::First));
    fleet.run(30);
    fleet.ask(17, 3, change(w::ChangeJobWhat::Hold(true)));
    // Some have been getting its file already.
    fleet.watch(5);
    let held = fleet.watch(60);
    assert!(
        held.len() > 20 && held.iter().all(|(_, name)| name == "Bulk"),
        "{held:?}"
    );
}

/// Of a hundred printers that wait for something, each gets another thing at once.
#[test]
fn many_small_jobs_go_to_many_printers_at_once() {
    seed(13);
    let mut fleet = Fleet::of(25, 4, 600_000);
    fleet.run(30);
    for k in 0..40 {
        let text = gcode("PLA", 0.2, 40 + k);
        fleet.groups[k as usize % 3].devices[k as usize % 4].add(
            &format!("Job {k}"),
            1,
            &[("part", 1, &text)],
        );
    }
    let took = fleet.until(60, "all are begun", |f| f.begun() == 40);
    println!("40 jobs on 40 printers after {took} s");
    assert!(took < 25);
}

fn list(json: &str, what: &str) -> Vec<u32> {
    let rest = json.split(&format!("\"{what}\":[")).nth(1).unwrap();
    let list = rest.split(']').next().unwrap();
    list.split(',').filter_map(|n| n.parse().ok()).collect()
}

/// Every printer is counted once, and any of them can be found and asked something.
#[test]
fn all_printers_can_be_seen_from_one() {
    seed(14);
    let name = |g: u16, i: usize| format!("Printer {:03}", usize::from(g) * 4 + i);
    let config = |g, i| StationConfig {
        name: name(g, i),
        ..printer("Ada", 250.0, 80)
    };
    let groups = (0..60).map(|g| Group::new(g, (0..4).map(|i| config(g, i)).collect(), 600_000));
    let mut fleet = Fleet::new(groups.collect());
    fleet.tended = false;
    loses(&mut fleet);
    fleet.run(3);
    let text = gcode("PLA", 0.2, 40);
    fleet.groups[2].devices[0].add("Lamps", 1, &[("lamp", 100, &text)]);
    fleet.until(60, "a hundred print", |f| f.making() == 100);
    let free = |d: &Device| d.shop.stations[0].work == Work::Clear;
    let (at, one) = (0..60)
        .flat_map(|g| (0..4).map(move |i| (g, i)))
        .find(|(g, i)| free(&fleet.groups[*g].devices[*i]))
        .unwrap();
    let number = at * 4 + one;
    fleet.groups[at].devices[one].shop.stations[0].resting = true;
    fleet.run(3);
    let survey = |fleet: &mut Fleet, states: u32, text: &str, behind: Option<w::Row>| {
        let about = w::Survey {
            states,
            text: text.into(),
            behind,
            ..w::Survey::default()
        };
        survey(fleet, 30, about)
    };
    let before = fleet.far;
    let (json, steps) = survey(&mut fleet, 0, "", None);
    let bytes = (fleet.far.1 - before.1) / 240;
    println!("after {} ms, {bytes} bytes from each: {json}", steps * STEP);
    let counts = list(&json, "counts");
    assert_eq!(counts.iter().sum::<u32>(), 240, "{counts:?}");
    let resting = counts[w::How::RESTS.0 as usize];
    let working = counts[w::How::WORKS.0 as usize];
    assert_eq!((working, resting), (100, 1));
    // Those that work, a page at a time.
    let mut names: Vec<String> = Vec::new();
    let mut behind = None;
    loop {
        let (json, _) = survey(&mut fleet, 1 << w::How::WORKS.0, "", behind);
        let page: Vec<(String, String)> = json
            .split("{\"name\":\"")
            .skip(1)
            .map(|row| {
                let device = row.split("\"device\":\"").nth(1).unwrap();
                (row[..11].into(), device[..16].into())
            })
            .collect();
        let Some((last, device)) = page.last().cloned() else {
            break;
        };
        let byte = |i: usize| u8::from_str_radix(&device[2 * i..2 * i + 2], 16).unwrap();
        behind = Some(w::Row {
            name: last,
            device: (0..8).map(byte).collect(),
            ..w::Row::default()
        });
        names.extend(page.into_iter().map(|(name, _)| name));
    }
    assert_eq!(names.len(), 100);
    assert!(names.is_sorted());
    let (json, _) = survey(&mut fleet, 127, &format!("r {number:03}"), None);
    assert!(
        json.contains("\"found\":1,") && json.contains(&name(at as u16, one)),
        "{json}"
    );

    // Something is asked of that one, as if the app had it open.
    let rest = w::RequestWhat::Filament(w::Filament {
        machine: 0,
        what: Some(w::FilamentWhat::Resting(true)),
    });
    let on = w::PassOn {
        device: id_of(at as u16, one).into(),
        request: w::Request {
            what: Some(w::RequestWhat::Look),
        }
        .to_bytes(),
        group: Some(at as u32),
    };
    let answer = |fleet: &mut Fleet, on: w::PassOn| {
        let w::AnswerWhat::Number(number) = fleet.ask(30, 1, w::RequestWhat::PassOn(on)) else {
            panic!("not passed on");
        };
        for _ in 0..80 {
            fleet.step();
            let ticket = w::RequestWhat::AnswerOf(w::Ticket { number });
            match fleet.ask(30, 1, ticket) {
                w::AnswerWhat::Refused(why) if why == "not yet" => {}
                w::AnswerWhat::PassedOn(bytes) => return w::Answer::decode(&bytes).unwrap(),
                other => panic!("{other:?}"),
            }
        }
        panic!("no answer");
    };
    let look = answer(&mut fleet, on.clone());
    let Some(w::AnswerWhat::Json(json)) = look.what else {
        panic!("{look:?}");
    };
    assert!(json.contains(&name(at as u16, one)) && json.contains("\"resting\":true"));
    let request = w::Request { what: Some(rest) }.to_bytes();
    let on = w::PassOn {
        device: id_of(12, 0).into(),
        group: Some(12),
        request,
    };
    answer(&mut fleet, on);
    assert!(fleet.groups[12].devices[0].shop.stations[0].resting);
}

/// Whoever looks at all printers sees all of them though packets get lost, and is told how many
/// have not answered.
#[test]
fn printers_that_do_not_answer_are_missed() {
    for number in seeds(21) {
        seed(number);
        let mut fleet = Fleet::of(40, 4, 600_000);
        (fleet.lose, fleet.lose_far) = (20, 20);
        // Until others remember how large each group is.
        fleet.run(120);
        let missing = |fleet: &mut Fleet| {
            let (json, _) = survey(fleet, 30, w::Survey::default());
            let there: u32 = list(&json, "counts").iter().sum();
            let missing = json.split("\"missing\":").nth(1).unwrap();
            let missing: u32 = missing.split(',').next().unwrap().parse().unwrap();
            (there, missing)
        };
        assert_eq!(missing(&mut fleet), (160, 0));
        // One of a group, one that speaks for its group, and a whole group.
        fleet.switch(3, 2, false);
        fleet.switch(8, 0, false);
        (0..4).for_each(|i| fleet.switch(17, i, false));
        fleet.run(120);
        assert_eq!(missing(&mut fleet), (154, 6));
        (0..4).for_each(|i| fleet.switch(17, i, true));
        fleet.run(30);
        assert_eq!(missing(&mut fleet), (158, 2));
    }
}
