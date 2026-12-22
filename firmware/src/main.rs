// SPDX-License-Identifier: GPL-3.0-or-later

//! A 3D printer on an ESP32-S31.
//!
//! One core runs Home Secure (`hs-firmware`): the radio, the encryption, the
//! app, the queue. The other runs the machine (`motion.rs`) and waits for
//! nobody. They meet in `link.rs`.
//!
//! **Built, never run.** Nobody has flashed this to a chip. The heaters are left
//! out unless it is built with `--features heaters`.
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

mod board;
mod link;
mod motion;

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use embassy_executor::Spawner;
use esp_hal::time::Instant;
use hs_firmware::{Product, run};
use hs_shop::{Drive, Memory, Shop};
use link::{Link, Remote};

esp_bootloader_esp_idf::esp_app_desc!();

static LINK: Link = Link::new();

/// The printer, as the device core sees it.
struct Printer {
    shop: Shop<Memory>,
    drive: Remote,
    /// The revision of the shop kept last.
    kept: u32,
}

impl hs_device::Machine for Printer {
    fn request(&mut self, _owner: bool, request: &[u8]) -> Vec<u8> {
        self.drive.look();
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.request(request, drives)
    }

    /// Called at least every twenty milliseconds, so this is also where the
    /// queue goes on.
    fn event(&mut self) -> Option<Vec<u8>> {
        self.drive.look();
        let now = Instant::now().duration_since_epoch().as_millis() as u32;
        let drives: &mut [&mut dyn Drive] = &mut [&mut self.drive];
        self.shop.tick(now, drives);
        self.shop.event(drives)
    }

    /// What is loaded. The files are in memory that does not last, so the queue
    /// goes with them.
    fn keep(&mut self) -> Option<Vec<u8>> {
        let now = self.shop.revision();
        (core::mem::replace(&mut self.kept, now) != now).then(|| self.shop.to_bytes_without_files())
    }

    fn restore(&mut self, kept: &[u8]) {
        self.shop.restore_bytes(kept, |_| false);
        self.kept = self.shop.revision();
    }

    fn busy(&self) -> bool {
        self.shop.is_busy()
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    let peripherals = esp_hal::init(hs_firmware::chip_config());
    let (home, moving, core) = board::parts(peripherals);
    let product = Product {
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
                shop: Shop::new(vec![board::station()], Memory::new(board::FILE_BYTES)),
                drive,
                kept: 0,
            }) as Box<dyn hs_device::Machine>)
        },
    };
    run(spawner, home, product).await
}
