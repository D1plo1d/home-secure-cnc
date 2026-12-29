// SPDX-License-Identifier: AGPL-3.0-or-later

//! PrintSpool beside printers that keep their maker's firmware, on an ESP32-S31: the queue and
//! the app, and in place of motors what `hs_relay` says to the printers. One of them may be on
//! this chip's USB port, which it takes for a network adapter; the others are on the owner's
//! network. `docs/relay.md`.
//!
//! **Built, never run.** Nobody has flashed this to a chip.
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

mod board;

use alloc::boxed::Box;
use alloc::vec::Vec;

use embassy_executor::Spawner;
use esp_hal::time::Instant;
use hs_device::{
    Fetch, FetchProblem, FileId, FileKey, FileRef, Outcome, Proposal, Standing, Version,
};
use hs_firmware::links::{self, Links, Over};
use hs_firmware::{Product, ProductName, run};
use hs_relay::{News, Relay, WIRES, Wires};
use hs_shop::{Drive, Files, Keeps, Memory, Shop, Store, Way};

esp_bootloader_esp_idf::esp_app_desc!();

const _: () = assert!(links::PIECE >= hs_relay::PIECE);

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

/// The queue, for as many printers as this can speak to.
fn shop(files: Store<Card>) -> Shop<Store<Card>> {
    let mut shop = Shop::new(Vec::new(), files);
    shop.set_most_machines(board::PRINTERS);
    shop.relays = true;
    // The app's other screens. It slices nothing for these printers.
    shop.set_slicer(hs_shop::Slicer {
        part: hs_slicer::part,
        interfaces: hs_slicer::INTERFACES,
        signed: hs_shop_device::signed,
        first: hs_slicer::RELEASES,
    });
    // What `hs_device::Machine::keep` has room for.
    shop.set_most_kept(64_000);
    shop
}

/// Milliseconds since it was switched on.
fn now() -> u32 {
    long_now() as u32
}

/// The same, for what goes on for longer than that lasts.
fn long_now() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

/// One printer's share of the connections, from that one on.
struct Three<'a>(&'a mut Links, usize);

impl Wires for Three<'_> {
    fn open(&mut self, wire: usize, way: Way, host: &str, port: u16) {
        let over = match way {
            Way::Cable => Over::Usb,
            Way::Network => Over::Network,
        };
        self.0.open(self.1 + wire, over, host, port);
    }
    fn listen(&mut self, wire: usize, port: u16) {
        self.0.listen(self.1 + wire, port);
    }
    fn has_room(&self, wire: usize) -> bool {
        self.0.has_room(self.1 + wire)
    }
    fn send(&mut self, wire: usize, bytes: Vec<u8>) -> bool {
        self.0.send(self.1 + wire, bytes)
    }
    fn end(&mut self, wire: usize) -> bool {
        self.0.end(self.1 + wire)
    }
    fn drop(&mut self, wire: usize) {
        self.0.drop(self.1 + wire);
    }
    fn news(&mut self, wire: usize) -> Option<News> {
        Some(match self.0.news(self.1 + wire)? {
            links::News::Listening(at) => News::Listening(at),
            links::News::Connected => News::Connected,
            links::News::Data(bytes) => News::Data(bytes),
            links::News::Closed => News::Closed,
        })
    }
}

/// The printers, as the device core sees them.
struct Relays {
    shop: Shop<Store<Card>>,
    relays: Vec<Relay>,
    links: Links,
    /// The revision of the shop kept last.
    kept: u32,
    random: Option<fn(&mut [u8])>,
    spares: hs_shop_device::Spares,
}

/// Does something with the printers as the queue knows them.
fn with<R>(relays: &mut [Relay], f: impl FnOnce(&mut [&mut dyn Drive]) -> R) -> R {
    let mut drives: Vec<&mut dyn Drive> = relays.iter_mut().map(|r| r as &mut dyn Drive).collect();
    f(&mut drives)
}

impl hs_device::Machine for Relays {
    fn request(&mut self, owner: bool, request: &[u8]) -> Vec<u8> {
        with(&mut self.relays, |drives| {
            self.shop.request(owner, request, drives)
        })
    }

    fn request_from(&mut self, asker: &hs_device::Asker<'_>, request: &[u8]) -> Vec<u8> {
        with(&mut self.relays, |drives| {
            self.shop.request_from(asker, request, drives)
        })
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
        let now = long_now();
        for (i, relay) in self.relays.iter_mut().enumerate() {
            relay.tick(now, &mut Three(&mut self.links, WIRES * i));
        }
        with(&mut self.relays, |drives| {
            self.shop.tick(now as u32, drives);
            self.shop.event(drives)
        })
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
        self.shop.say(now())
    }

    fn hear(&mut self, from: hs_device::Member, message: &[u8]) {
        with(&mut self.relays, |drives| {
            self.shop.hear(now(), from, message, drives)
        });
    }

    fn random(&mut self, random: fn(&mut [u8])) {
        self.random = Some(random);
        self.relays = (0..board::PRINTERS).map(|_| Relay::new(random)).collect();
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
    let home = board::parts(esp_hal::init(hs_firmware::chip_config()));
    let product = Product {
        // For good: relays take no updates of another name.
        name: ProductName::new("printspool-relay"),
        app: hs_shop_app::APP,
        onboarding: board::ONBOARDING,
        machine: move || {
            Some(Box::new(Relays {
                // Until the card is found.
                shop: shop(Store::Memory(Memory::new(board::FILE_BYTES))),
                // Until there is something to keep secrets with.
                relays: Vec::new(),
                links: Links::default(),
                kept: 0,
                random: None,
                spares: hs_shop_device::Spares::default(),
            }) as Box<dyn hs_device::Machine>)
        },
    };
    run(spawner, home, product).await
}
