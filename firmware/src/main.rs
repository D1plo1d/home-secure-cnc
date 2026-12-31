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
mod holder;
mod lights;
mod link;
mod motion;
mod screen;
mod usb;

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use embassy_executor::Spawner;
use esp_hal::peripherals::USB_HS;
use esp_hal::time::Instant;
use hs_device::{
    Fetch, FetchProblem, FileId, FileKey, FileRef, Outcome, Proposal, Standing, Version,
};
use hs_film::Frame;
use hs_firmware::usb_camera::{Stands, UsbCamera};
use hs_firmware::{Product, ProductName, run};
use hs_screen::{OnFront, Panel};
use hs_shop::{Drive, Files, Keeps, Memory, Shop, Store};
use hs_uvc::offer::{Coding, Want};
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
    fn save(&mut self, id: u32) -> bool {
        self.0.save(id).is_ok()
    }
    fn cut(&self) -> Vec<(u32, u32)> {
        self.0.cut()
    }
    fn rescue(&mut self, id: u32) -> bool {
        self.0.rescue(id)
    }
    fn read_beside(&mut self, directory: &str, name: &str, at: u32, out: &mut [u8]) -> usize {
        self.0.read_beside(directory, name, at, out).unwrap_or(0)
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
        first: hs_slicer::RELEASES,
    });
    // What there is room for in the flash: 192 kB, by `firmware/partitions`.
    shop.set_most_kept(190_000);
    shop
}

/// Milliseconds since it was switched on.
fn now() -> u32 {
    Instant::now().duration_since_epoch().as_millis() as u32
}

/// The same, for what goes on for longer than that lasts.
fn long_now() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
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
    /// The same of the one that the printer itself has, on its mainboard.
    front: OnFront,
    /// The webcam on its USB port, which need not be there.
    camera: Option<UsbCamera>,
    /// That port, until it is known whether a board of the printer's own is on it.
    port: Option<USB_HS<'static>>,
    spawner: Spawner,
    /// Whether what was kept has been read, and since when it has to start anew.
    is_restored: bool,
    restarts: Option<u32>,
    eye: hs_shop_device::Eye,
    /// What looks for things in its pictures.
    sight: hs_shop_device::Sight,
    /// Cameras that are other devices.
    cameras: hs_shop_device::Cameras,
}

/// What is asked of a webcam. JPEGs take ten times the bytes of H.264.
const WANT: Want = Want {
    film: (1920, 1080),
    jpeg: (1280, 720),
    rate: 30,
};
/// The same without H.264, in which this chip cannot look for anything.
const STILLS: Want = Want {
    film: (0, 0),
    ..WANT
};
/// How many bytes of its pictures are kept for who watches: two seconds of 1080p.
const FILM: usize = 2 << 20;
/// How many bytes of pictures a second go out at most, while something is printed and
/// otherwise. H.264 of 1080p is half of the first.
const ROOM: [u32; 2] = [1_000_000, 2_500_000];

/// How often the screen is drawn anew while nobody touches it, in milliseconds.
const DRAWS: u32 = 200;

/// How long it takes at most, after it is switched on, until what was kept has been read. In
/// milliseconds, as is how long what is new has to have been kept before it starts anew.
const READS: u32 = 5000;
const SETTLES: u32 = 3000;

impl Printer {
    /// Gives the USB port to whoever needs it: a board of the printer's own, or a webcam. Who has
    /// it has it for good, as nothing in the chip's library gives it back.
    fn see_to_port(&mut self, now: u32) {
        let is_for_boards = self.drive.needs_usb();
        if let Some(port) = self.port.take() {
            match () {
                () if is_for_boards => self.drive.give_usb(port),
                () if self.is_restored || now > READS => {
                    self.camera = UsbCamera::start(self.spawner, port, WANT, FILM).ok();
                }
                () => self.port = Some(port),
            }
            return;
        }
        // A camera has it, or was looked for, and now it is a board's. A machine that has just
        // been set up makes nothing yet.
        let has_changed = is_for_boards && self.camera.is_some();
        if !has_changed || self.shop.is_busy() || self.kept != self.shop.revision() {
            self.restarts = None;
            return;
        }
        let since = *self.restarts.get_or_insert(now);
        if now.wrapping_sub(since) > SETTLES {
            esp_hal::system::software_reset();
        }
    }

    /// Says which camera there is, takes the pictures of a time lapse, and looks for what a machine
    /// that finds its way by cameras wants to know the place of.
    fn see_to_camera(&mut self) {
        let now = long_now();
        let usb = match self.camera.as_ref().map(UsbCamera::stands) {
            Some(Stands::Works(agreed)) => Some(hs_shop::Camera {
                width: agreed.way.width,
                height: agreed.way.height,
                is_film: agreed.way.coding == Coding::H264,
            }),
            _ => None,
        };
        self.shop.set_usb(usb);
        let looks_through = self
            .random
            .is_some_and(|random| self.cameras.tend(&mut self.shop, now, random));
        let Some(camera) = &self.camera else {
            return;
        };
        self.sight
            .tend(&mut self.shop, now, |see| see(&mut camera.film()));
        camera.ask_for(match self.sight.wants_stills(now) {
            true => STILLS,
            false => WANT,
        });
        if looks_through {
            return;
        }
        self.shop.set_camera(usb);
        // It is only on while this asks for its pictures.
        if self.shop.is_filming() {
            self.eye.tend(&mut self.shop, &mut camera.film());
        }
    }

    /// Has the screen show how things stand, and does what a finger on it asks for.
    fn see_to_screen(&mut self, now: u32) {
        let front = self.drive.front();
        let is_there = SCREEN.is_there();
        self.shop.has_screen = is_there || front.is_some_and(|front| front.begun > 0);
        if let Some(front) = front {
            let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
            if let Some(draw) = self.front.go_on(now, front, &mut self.shop, drives) {
                self.drive.draw(draw.strokes, draw.begun, draw.light);
            }
        }
        if !is_there {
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

    fn request_from(&mut self, asker: &hs_device::Asker<'_>, request: &[u8]) -> Vec<u8> {
        self.drive.look();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.request_from(asker, request, drives)
    }

    fn permissions(&self) -> &'static [hs_device::Permission] {
        hs_shop_device::permissions()
    }

    fn events(&self) -> Vec<hs_device::Offer> {
        hs_shop_device::events()
    }

    fn happened(&mut self) -> Option<&'static str> {
        self.shop.happened()
    }

    fn actions(&self) -> Vec<hs_device::Offer> {
        hs_shop_device::actions(&self.shop)
    }

    fn act(&mut self, what: &str, with: &[u8]) -> bool {
        hs_shop_device::act(&mut self.shop, what, with)
    }

    fn may_watch(&self, asker: &hs_device::Asker<'_>) -> bool {
        self.shop.may_watch(asker)
    }

    fn may_hear(&self, asker: &hs_device::Asker<'_>, _event: &[u8]) -> bool {
        self.shop.may_hear(asker)
    }

    fn people(&mut self, people: Option<&hs_device::People>) {
        self.shop.set_people(people);
    }

    /// Called at least every twenty milliseconds, so this is also where the
    /// queue goes on.
    fn event(&mut self) -> Option<Vec<u8>> {
        self.drive.look();
        let now = now();
        self.see_to_port(now);
        self.see_to_screen(now);
        self.see_to_camera();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.tick(now, drives);
        self.shop.event(drives)
    }

    fn picture_room(&self) -> Option<u32> {
        // What another device sees, that one shows.
        self.shop.shows()?;
        // What the machine needs to go on with goes first. Its own core has no part in this.
        if self.drive.is_short() {
            return Some(0);
        }
        Some(ROOM[usize::from(!self.shop.is_busy())])
    }

    fn picture(&mut self, after: Option<u32>, _: &hs_device::Watched) -> Option<Frame> {
        self.camera.as_ref()?.film().after(after)
    }

    fn setup(&mut self, setup: &hs_device::Setup<'_>) {
        hs_shop_device::set_up(&mut self.panel, setup);
        hs_shop_device::set_up(&mut self.front.panel, setup);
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
        self.is_restored = true;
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
        hs_shop_device::cell(&mut self.shop, cell, random);
    }

    fn clock(&mut self, unix_ms: u64) {
        self.shop.set_clock(unix_ms);
    }

    fn say_far(&mut self) -> Option<(hs_device::Far, Vec<u8>)> {
        hs_shop_device::say_far(&mut self.shop)
    }

    fn hear_far(&mut self, from: hs_device::Member, message: &[u8]) {
        self.shop.hear_far(from, message);
    }

    fn say(&mut self) -> Option<(hs_device::Member, Vec<u8>)> {
        let camera = self.cameras.say(long_now());
        camera.or_else(|| self.shop.say(now()))
    }

    fn hear(&mut self, from: hs_device::Member, message: &[u8]) {
        if self.cameras.hear(long_now(), from, message) {
            return;
        }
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
    let (home, moving, display, chain, usb, core) = board::parts(peripherals);
    // It begins as soon as this waits for something the first time.
    if let Ok(screen) = screen::run(display, &SCREEN) {
        spawner.spawn(screen);
    }
    if let Ok(lights) = lights::run(chain, &LINK) {
        spawner.spawn(lights);
    }
    let product = Product {
        // For good: printers take no updates of another name.
        name: ProductName::new("home-secure-cnc"),
        app: hs_shop_app::APP,
        onboarding: board::ONBOARDING,
        machine: move || {
            // It is in external RAM, too: the other core has enough on its own.
            motion::start(moving, core, &LINK);
            // Too much for internal memory, so it is in external RAM.
            let lists = vec![0; link::LISTS].leak();
            let heights = vec![0.0; hs_cnc::MEASURED].leak();
            let drive = Remote::new(&LINK, vec![0; link::HOLDS].leak(), lists, heights);
            Some(Box::new(Printer {
                // Until the card is found.
                shop: shop(Store::Memory(Memory::new(board::FILE_BYTES))),
                drive,
                kept: 0,
                random: None,
                spares: hs_shop_device::Spares::default(),
                panel: Panel::default(),
                drawn: 0,
                front: OnFront::default(),
                camera: None,
                port: Some(usb),
                spawner,
                is_restored: false,
                restarts: None,
                eye: hs_shop_device::Eye::default(),
                sight: hs_shop_device::Sight::default(),
                cameras: hs_shop_device::Cameras::default(),
            }) as Box<dyn hs_device::Machine>)
        },
    };
    run(spawner, home, product).await
}
