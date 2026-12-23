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
//! - `SHOP_MACHINES`: which machines, of `ada`, `bo` and `router`, with commas.
//!   `ada` alone unless given.
//! - `SHOP_SPEED`: how many times faster than real everything goes.
//! - `SHOP_DIR`: where to keep the files and the queue between runs. Without it
//!   they are forgotten.

mod bed;

use bed::Bed;
use hs_cnc::{Command, Kind, Refusal, State, Status};
use hs_shop::{Can, Drive, Files, Memory, Shop, StationConfig, Work};
use motion_sim::machine::{Machine, mill_profile, printer_profile};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Files in a directory, or in memory.
enum Store {
    Disk(PathBuf),
    Memory(Memory),
}

impl Store {
    fn path(dir: &std::path::Path, id: u32) -> PathBuf {
        dir.join(format!("{id}.gcode"))
    }
}

impl Files for Store {
    fn create(&mut self, id: u32, len: u32) -> bool {
        match self {
            Self::Disk(dir) => fs::File::create(Self::path(dir, id))
                .and_then(|file| file.set_len(u64::from(len)))
                .is_ok(),
            Self::Memory(memory) => memory.create(id, len),
        }
    }

    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        match self {
            Self::Disk(dir) => fs::OpenOptions::new()
                .write(true)
                .open(Self::path(dir, id))
                .and_then(|mut file| {
                    file.seek(SeekFrom::Start(u64::from(at)))?;
                    file.write_all(bytes)
                })
                .is_ok(),
            Self::Memory(memory) => memory.write(id, at, bytes),
        }
    }

    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        match self {
            Self::Disk(dir) => fs::File::open(Self::path(dir, id))
                .and_then(|mut file| {
                    file.seek(SeekFrom::Start(u64::from(at)))?;
                    file.read(out)
                })
                .unwrap_or(0),
            Self::Memory(memory) => memory.read(id, at, out),
        }
    }

    fn remove(&mut self, id: u32) {
        match self {
            Self::Disk(dir) => drop(fs::remove_file(Self::path(dir, id))),
            Self::Memory(memory) => memory.remove(id),
        }
    }
}

/// A machine as the shop sees it.
struct Rig {
    machine: Machine,
    bed: Bed,
}

impl Drive for Rig {
    fn status(&self) -> Status {
        self.machine.controller.status()
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.machine.controller.command(command)
    }
    fn wants(&self) -> Option<(u32, usize)> {
        self.machine.controller.wants()
    }
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.machine.controller.feed(at, bytes)
    }
}

struct World {
    shop: Shop<Store>,
    rigs: Vec<Rig>,
    dir: Option<PathBuf>,
    kept: u32,
}

impl World {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shop<Store>, &mut [&mut dyn Drive]) -> R) -> R {
        let mut drives: Vec<&mut dyn Drive> =
            self.rigs.iter_mut().map(|r| r as &mut dyn Drive).collect();
        f(&mut self.shop, &mut drives)
    }

    /// Goes on by so many milliseconds of the machines' time.
    fn run(&mut self, ms: u32) {
        for (rig, station) in self.rigs.iter_mut().zip(&self.shop.stations) {
            for _ in 0..ms {
                rig.machine.step();
                rig.bed.watch(&rig.machine);
            }
            if station.work == Work::Clear {
                rig.bed.clear();
            }
        }
        let now = self.rigs[0].machine.ms;
        self.with(|shop, drives| shop.tick(now, drives));
        self.keep();
    }

    fn keep(&mut self) {
        let Some(dir) = &self.dir else { return };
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
        }
    }

    /// The pages about the machines: see `bed.html`.
    fn page(&mut self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        let mut parts = path.strip_prefix("/bed")?.trim_matches('/').split('/');
        let first = parts.next().unwrap_or("");
        if first.is_empty() {
            return Some(("text/html", include_bytes!("bed.html").to_vec()));
        }
        let i: usize = first.parse().ok()?;
        let count = self.rigs.len();
        let rig = self.rigs.get_mut(i)?;
        match parts.next() {
            Some("filament") => rig.machine.no_filament = !rig.machine.no_filament,
            Some("sensor") => rig.machine.sensor = !rig.machine.sensor,
            _ => {}
        }
        // A new spool, once it is pushed in.
        let station = &self.shop.stations[i];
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
struct Workshop(Arc<Mutex<World>>);

impl hs_device::Machine for Workshop {
    fn request(&mut self, _owner: bool, request: &[u8]) -> Vec<u8> {
        let mut world = self.0.lock().expect("no panics");
        world.with(|shop, drives| shop.request(request, drives))
    }

    fn event(&mut self) -> Option<Vec<u8>> {
        let mut world = self.0.lock().expect("no panics");
        world.with(|shop, drives| shop.event(drives))
    }

    fn busy(&self) -> bool {
        self.0.lock().expect("no panics").shop.is_busy()
    }
}

fn station(name: &str) -> Option<(StationConfig, Machine)> {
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
        _ => return None,
    };
    let limits = profile.engine.limits;
    let config = StationConfig {
        name: called.into(),
        can: Can {
            kind: profile.kind,
            model: model.into(),
            min: limits.min,
            max: limits.max,
            finest: 80,
            nozzle: 400,
            heat: profile.heaters.map(|h| h.map_or(0.0, |h| h.max_temp)),
            spindle: profile.spindle,
        },
        cura: cura.into(),
        way: 120.0,
    };
    let mut machine = Machine::new(profile, start);
    machine.fed = true;
    if profile.kind == Kind::Mill {
        // A plate on the stock.
        machine.plate = -40.0;
    }
    Some((config, machine))
}

fn main() {
    let setting = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let names = setting("SHOP_MACHINES").unwrap_or_else(|| "ada".into());
    let speed: f64 =
        setting("SHOP_SPEED").map_or(1.0, |s| s.parse().expect("SHOP_SPEED: a number"));
    let dir = setting("SHOP_DIR").map(PathBuf::from);
    if let Some(dir) = &dir {
        fs::create_dir_all(dir).expect("SHOP_DIR can be made");
    }
    let (configs, machines): (Vec<_>, Vec<_>) = names
        .split(',')
        .map(|name| station(name.trim()).expect("SHOP_MACHINES: ada, bo and router"))
        .unzip();
    let files = match &dir {
        Some(dir) => Store::Disk(dir.clone()),
        None => Store::Memory(Memory::new(64 << 20)),
    };
    let mut shop = Shop::new(configs, files);
    shop.set_slicer(hs_slicer::part);
    if let Some(dir) = &dir
        && let Ok(kept) = fs::read(dir.join("queue"))
        && !shop.restore_bytes(&kept, |id| Store::path(dir, id).exists())
    {
        eprintln!(
            "shop-sim: the queue in {} makes no sense and is left",
            dir.display()
        );
    }
    let world = Arc::new(Mutex::new(World {
        kept: shop.revision(),
        shop,
        rigs: machines
            .into_iter()
            .map(|machine| Rig {
                machine,
                bed: Bed::default(),
            })
            .collect(),
        dir,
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
        machine: Some(Box::new(Workshop(world))),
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
