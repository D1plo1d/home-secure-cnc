// SPDX-License-Identifier: AGPL-3.0-or-later

//! A 3D printer on an ESP32-S31.
//!
//! One core runs Home Secure (`hs-firmware`): the radio, the encryption, the
//! app, the queue. The other runs the machine (`motion.rs`) and waits for
//! nobody. They meet in `link.rs`.
//!
//! **Built, never run.** Nobody has flashed this to a chip.
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

mod board;
mod link;
mod motion;
mod screen;

use alloc::boxed::Box;
use alloc::vec::Vec;

use embassy_executor::Spawner;
use esp_hal::time::Instant;
use hs_device::{
    Fetch, FetchProblem, FileId, FileKey, FileRef, Outcome, Proposal, Standing, Version,
};
use hs_firmware::{Product, ProductName, run};
use hs_screen::Panel;
use hs_shop::{Drive, Files, Keeps, Memory, Shop, Store};
use link::{Link, Remote};

esp_bootloader_esp_idf::esp_app_desc!();

static LINK: Link = Link::new();
static SCREEN: screen::Between = screen::Between::new();

/// The files on the SD card, as Home Secure keeps them.
struct Card(Box<dyn hs_device::Files>);

impl Files for Card {
    fn create(&mut self, id: u32, len: u32) -> bool {
        self.0.create(id, len) == Ok(true)
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        self.0.write(id, at, bytes) == Ok(true)
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        self.0.read(id, at, out).unwrap_or(0)
    }
    fn remove(&mut self, id: u32) {
        // If the card is gone, `keeps` says so.
        let _ = self.0.remove(id);
    }
    fn list(&self) -> Vec<(u32, u32)> {
        self.0.list()
    }
    fn keeps(&self) -> Keeps {
        match self.0.is_lost() {
            false => Keeps::Lasting,
            true => Keeps::Lost,
        }
    }
}

/// The shop of the one machine that this chip drives.
fn shop(files: Store<Card>) -> Shop<Store<Card>> {
    let mut shop = Shop::new(Vec::new(), files);
    shop.set_most_machines(board::MACHINES);
    shop.set_slicer(hs_shop::Slicer {
        part: hs_slicer::part,
        interfaces: hs_slicer::INTERFACES,
        signed: hs_shop_device::signed,
        first: hs_slicer::RELEASE,
    });
    // What `hs_device::Machine::keep` has room for.
    shop.set_most_kept(16_000);
    shop
}

/// Milliseconds since it was switched on.
fn now() -> u32 {
    Instant::now().duration_since_epoch().as_millis() as u32
}

/// The printer, as the device core sees it.
struct Printer {
    shop: Shop<Store<Card>>,
    drive: Remote,
    /// The revision of the shop kept last.
    kept: u32,
    random: Option<fn(&mut [u8])>,
    spares: hs_shop_device::Spares,
    /// What its own screen shows, if it has one, and when it was last drawn.
    panel: Panel,
    drawn: u32,
}

/// How often the screen is drawn anew while nobody touches it, in milliseconds.
const DRAWS: u32 = 200;

impl Printer {
    /// Has the screen show how things stand, and does what a finger on it asks for.
    fn see_to_screen(&mut self, now: u32) {
        self.shop.has_screen = SCREEN.is_there();
        if !self.shop.has_screen {
            return;
        }
        let finger = SCREEN.finger();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.panel.touch(now, finger, &mut self.shop, drives);
        if finger.is_none() && now.wrapping_sub(self.drawn) < DRAWS {
            return;
        }
        self.drawn = now;
        if self.panel.look(now, &self.shop, drives) {
            SCREEN.show(Box::new(self.panel.scene().clone()));
        }
        SCREEN.light(!self.panel.is_dark());
    }
}

impl hs_device::Machine for Printer {
    fn request(&mut self, owner: bool, request: &[u8]) -> Vec<u8> {
        self.drive.look();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.request(owner, request, drives)
    }

    /// Called at least every twenty milliseconds, so this is also where the
    /// queue goes on.
    fn event(&mut self) -> Option<Vec<u8>> {
        self.drive.look();
        let now = now();
        self.see_to_screen(now);
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.tick(now, drives);
        self.shop.event(drives)
    }

    fn setup(&mut self, setup: &hs_device::Setup<'_>) {
        hs_shop_device::set_up(&mut self.panel, setup);
    }

    /// The queue, if its files are on a card, and what is loaded.
    fn keep(&mut self) -> Option<Vec<u8>> {
        let now = self.shop.revision();
        // It is written down before anything else happens.
        self.shop.kept();
        (core::mem::replace(&mut self.kept, now) != now).then(|| self.shop.to_bytes())
    }

    fn restore(&mut self, kept: &[u8]) {
        self.shop.restore_bytes(kept);
        self.kept = self.shop.revision();
    }

    fn wants_files(&self) -> bool {
        true
    }

    fn files(&mut self, files: Option<Box<dyn hs_device::Files>>) {
        if let Some(files) = files {
            self.shop = shop(Store::Card(Card(files)));
            if let Some(random) = self.random {
                hs_shop_device::share(&mut self.shop, random);
            }
        }
    }

    fn cell(&mut self, cell: &hs_device::Cell, random: u64) {
        self.shop.set_group(cell.me, &cell.others, random);
    }

    fn say(&mut self) -> Option<(hs_device::Member, Vec<u8>)> {
        self.shop.say(now())
    }

    fn hear(&mut self, from: hs_device::Member, message: &[u8]) {
        self.drive.look();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.hear(now(), from, message, drives);
    }

    fn random(&mut self, random: fn(&mut [u8])) {
        self.random = Some(random);
        hs_shop_device::share(&mut self.shop, random);
    }

    fn fetch(&mut self) -> Option<Fetch> {
        hs_shop_device::fetch(&self.shop)
    }

    fn fetched(&mut self, id: &FileId, at: u32, bytes: &[u8]) -> bool {
        hs_shop_device::fetched(&mut self.shop, id, at, bytes)
    }

    fn fetch_over(&mut self, id: &FileId, how: Result<(), FetchProblem>) {
        hs_shop_device::fetch_over(&mut self.shop, id, how);
    }

    fn give(&mut self, id: &FileId, at: u32, out: &mut [u8]) -> Option<(FileKey, usize)> {
        hs_shop_device::give(&mut self.shop, id, at, out)
    }

    fn kept_file(&mut self, index: usize) -> Option<FileRef> {
        self.spares.kept_file(&self.shop, index)
    }

    fn file_to_forget(&mut self) -> Option<FileRef> {
        self.spares.file_to_forget(&self.shop)
    }

    fn standing(&mut self, standing: Option<&Standing>) {
        hs_shop_device::standing(&mut self.shop, standing);
    }

    fn record(&mut self, key: &[u8], now: Option<(&[u8], Version)>) {
        hs_shop_device::record(&mut self.shop, key, now);
    }

    fn propose(&mut self) -> Option<Proposal> {
        hs_shop_device::propose(&mut self.shop)
    }

    fn decided(&mut self, proposal: &Proposal, outcome: Outcome) {
        hs_shop_device::decided(&mut self.shop, proposal, outcome);
    }

    fn merge(&mut self, key: &[u8], ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Option<Vec<u8>> {
        hs_shop_device::merge(key, ours, theirs)
    }

    fn busy(&self) -> bool {
        self.shop.is_busy()
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    let peripherals = esp_hal::init(hs_firmware::chip_config());
    let (home, moving, display, core) = board::parts(peripherals);
    // It begins as soon as this waits for something the first time.
    if let Ok(screen) = screen::run(display, &SCREEN) {
        spawner.spawn(screen);
    }
    let product = Product {
        // For good: printers take no updates of another name.
        name: ProductName::new("home-secure-cnc"),
        app: hs_shop_app::APP,
        onboarding: board::ONBOARDING,
        machine: move || {
            motion::start(moving, core, &LINK);
            // It says how it stands within a few milliseconds.
            let drive = loop {
                if let Some(drive) = Remote::new(&LINK) {
                    break drive;
                }
                core::hint::spin_loop();
            };
            Some(Box::new(Printer {
                // Until the card is found.
                shop: shop(Store::Memory(Memory::new(board::FILE_BYTES))),
                drive,
                kept: 0,
                random: None,
                spares: hs_shop_device::Spares::default(),
                panel: Panel::default(),
                drawn: 0,
            }) as Box<dyn hs_device::Machine>)
        },
    };
    run(spawner, home, product).await
}
