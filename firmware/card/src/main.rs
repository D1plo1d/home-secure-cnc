// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fills the SD card in a printer with its slicers. `flash-it.sh` flashes this with the files
//! beside it, waits for what it says over the cable, and then flashes the printer's firmware
//! over both. What it does is `crates/hs-cardfill`, which is tested on a computer; here is the
//! chip.
//!
//! Every line that is for the script begins with `card:`. The last one is said again and
//! again, as nobody may have listened yet: `card: done`, or `card: failed` and why.
//!
//! **Built, never run**, like the rest of the firmware.
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

#[path = "../../src/holder.rs"]
mod holder;

use embedded_hal_bus::spi::ExclusiveDevice;
use embedded_sdmmc::SdCard;
use esp_bootloader_esp_idf::partitions::FlashStorage;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::Peripherals;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::time::Rate;
use esp_println::println;
use hs_cardfill::{STAGE_AT, Trouble, fill};

esp_bootloader_esp_idf::esp_app_desc!();

/// What a card has to be started at, and what any manages after that on short wires. The same
/// as `home-safe/firmware/src/card.rs`.
const START: Rate = Rate::from_khz(400);
const FAST: Rate = Rate::from_mhz(20);

#[panic_handler]
fn panic(why: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        println!("card: failed: {}", why.message());
        Delay::new().delay_millis(1000);
    }
}

#[esp_hal::main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 32 * 1024);
    println!("card: looking for it");
    let done = write(p);
    loop {
        match done {
            Ok(_) => println!("card: done"),
            Err(trouble) => println!("card: failed: {}", trouble.advice()),
        }
        Delay::new().delay_millis(1000);
    }
}

fn write(p: Peripherals) -> Result<usize, Trouble> {
    let (spi, clock, to, from, select) = holder::card_holder!(p);
    let pulled = InputConfig::default().with_pull(Pull::Up);
    let mut bus = Spi::new(spi, Config::default().with_frequency(START))
        .map_err(|_| Trouble::NoCard)?
        .with_sck(clock)
        .with_mosi(to)
        .with_miso(Input::new(from, pulled));
    let select = Output::new(select, Level::High, OutputConfig::default());
    // A card needs 74 clocks to itself, not selected, before the first command.
    bus.write(&[0xff; 10]).map_err(|_| Trouble::NoCard)?;
    let device = ExclusiveDevice::new(bus, select, Delay::new()).map_err(|_| Trouble::NoCard)?;
    let card = SdCard::new(device, Delay::new());
    card.num_bytes().map_err(|_| Trouble::NoCard)?;
    let fast = Config::default().with_frequency(FAST);
    card.spi(|device| device.bus_mut().apply_config(&fast))
        .map_err(|_| Trouble::NoCard)?;

    let mut flash = FlashStorage::new(p.FLASH, Default::default()).map_err(|_| Trouble::Stage)?;
    // The flash is read by whole words. What is asked for begins at a sector and is one at most.
    let mut words = [0u32; 1024];
    let read = |at: u32, out: &mut [u8]| {
        let Some(words) = words.get_mut(..out.len().div_ceil(4)) else {
            return false;
        };
        if flash.read(STAGE_AT + at, words).is_err() {
            return false;
        }
        for (out, word) in out.chunks_mut(4).zip(words) {
            out.copy_from_slice(&word.to_le_bytes()[..out.len()]);
        }
        true
    };
    fill(card, read, |name, was| match was {
        true => println!("card: {name} was there"),
        false => println!("card: {name} is on it"),
    })
}
