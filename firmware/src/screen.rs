// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small touch screen, if there is one: an ILI9341 with 320 by 240 pixels, on a bus of its
//! own, and an FT6336 (or FT6206, which answers the same) that feels a finger. What is on it is
//! `hs-screen`'s; here it is only sent. `docs/screen.md`.
//!
//! A printer without one works as before: nothing answers on the finger's wires, and that was
//! it. All of this is done between other things on the core with the network, and waits
//! whenever it can. The motors' core knows nothing of it.

use alloc::boxed::Box;
use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Timer;
use esp_hal::gpio::{AnyPin, Level, Output, OutputConfig};
use esp_hal::i2c::master::{Config as I2cConfig, I2c, SoftwareTimeout};
use esp_hal::peripherals::{DMA_AXI_CH1, I2C0, SPI3};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config as SpiConfig, Spi, SpiDma};
use esp_hal::time::{Duration, Rate};
use esp_hal::{Async, dma_rx_buffer, dma_tx_buffer};
use hs_screen::{BAND, BAND_BYTES, BANDS, HIGH, Marks, Scene, WIDE};

use crate::board;

/// Its pins, and what of the chip drives them.
pub struct ScreenParts {
    pub spi: SPI3<'static>,
    pub dma: DMA_AXI_CH1<'static>,
    pub clock: AnyPin<'static>,
    pub data: AnyPin<'static>,
    pub select: AnyPin<'static>,
    /// Low for a command, high for what belongs to it.
    pub command: AnyPin<'static>,
    /// Of the display and of the finger's chip: low for a moment, and both begin anew.
    pub reset: AnyPin<'static>,
    /// High for light behind it.
    pub light: AnyPin<'static>,
    pub i2c: I2C0<'static>,
    pub finger_data: AnyPin<'static>,
    pub finger_clock: AnyPin<'static>,
}

/// How often it looks for a finger, in milliseconds.
const LOOKS: u64 = 20;
/// The finger's chip, among all that could be on such a bus, and where it says how many
/// fingers there are and where the first is.
const FINGER: u8 = 0x38;
const FINGERS: u8 = 0x02;

struct Desk {
    /// Whether there is a screen.
    there: bool,
    /// What to show next, and whether there is light.
    scene: Option<Box<Scene>>,
    light: bool,
    finger: Option<(u16, u16)>,
    /// Where one was since last asked, though it may have left since.
    was: Option<(u16, u16)>,
}

/// Where the printer and its screen leave things for each other.
pub struct Between(Mutex<CriticalSectionRawMutex, RefCell<Desk>>);

impl Between {
    pub const fn new() -> Self {
        Self(Mutex::new(RefCell::new(Desk {
            there: false,
            scene: None,
            light: true,
            finger: None,
            was: None,
        })))
    }

    fn with<R>(&self, f: impl FnOnce(&mut Desk) -> R) -> R {
        self.0.lock(|desk| f(&mut desk.borrow_mut()))
    }

    // For the printer.

    pub fn is_there(&self) -> bool {
        self.with(|desk| desk.there)
    }

    /// Where a finger is. A short tap is told of too.
    pub fn finger(&self) -> Option<(u16, u16)> {
        self.with(|desk| desk.was.take().or(desk.finger))
    }

    pub fn show(&self, scene: Box<Scene>) {
        let old = self.with(|desk| desk.scene.replace(scene));
        // Not while nobody else can do anything.
        drop(old);
    }

    pub fn light(&self, on: bool) {
        self.with(|desk| desk.light = on);
    }

    // For the screen.

    fn touched(&self, at: Option<(u16, u16)>) {
        self.with(|desk| {
            desk.finger = at;
            desk.was = at.or(desk.was);
        });
    }
}

/// The display's end of the bus.
struct Display {
    bus: SpiDma<'static, Async>,
    command: Output<'static>,
}

impl Display {
    async fn say(&mut self, command: u8, with: &[u8]) -> Option<()> {
        self.command.set_low();
        self.bus.write_async(&[command]).await.ok()?;
        self.command.set_high();
        self.bus.write_async(with).await.ok()
    }

    /// Wakes it up: a landscape of pixels with two bytes each.
    async fn begin(&mut self) -> Option<()> {
        // Awake, which takes it a moment.
        self.say(0x11, &[]).await?;
        Timer::after_millis(130).await;
        self.say(0x3a, &[0x55]).await?;
        self.say(0x36, &[board::SCREEN_WAY]).await?;
        self.say(if board::SCREEN_INVERTED { 0x21 } else { 0x20 }, &[])
            .await?;
        self.say(0x13, &[]).await?;
        Some(())
    }

    async fn band(&mut self, band: usize, pixels: &[u8]) -> Option<()> {
        let two = |from: usize, to: usize| {
            let [a, b] = (from as u16).to_be_bytes();
            let [c, d] = (to as u16).to_be_bytes();
            [a, b, c, d]
        };
        self.say(0x2a, &two(0, WIDE - 1)).await?;
        self.say(0x2b, &two(band * BAND, band * BAND + BAND - 1))
            .await?;
        self.say(0x2c, pixels).await
    }
}

/// Where the first finger is, if there is any. `None` if nothing answers.
async fn finger(bus: &mut I2c<'static, Async>) -> Option<Option<(u16, u16)>> {
    let mut said = [0; 5];
    bus.write_read_async(FINGER, &[FINGERS], &mut said)
        .await
        .ok()?;
    let [count, x, x_low, y, y_low] = said;
    // It says 15 while it has only just begun.
    let is_there = (1..=2).contains(&(count & 15));
    let place = |high: u8, low: u8| u16::from_be_bytes([high & 15, low]);
    let (x, y) = board::on_screen(place(x, x_low), place(y, y_low));
    let within = usize::from(x) < WIDE && usize::from(y) < HIGH;
    Some((is_there && within).then_some((x, y)))
}

#[embassy_executor::task]
pub async fn run(parts: ScreenParts, between: &'static Between) {
    // If anything of it does not work, the printer goes on without a screen.
    let _ = drive(parts, between).await;
    between.with(|desk| desk.there = false);
}

async fn drive(parts: ScreenParts, between: &Between) -> Option<()> {
    let mut light = Output::new(parts.light, Level::Low, OutputConfig::default());
    let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
    Timer::after_millis(20).await;
    reset.set_high();
    // As long as the finger's chip takes to begin.
    Timer::after_millis(300).await;
    let config = I2cConfig::default()
        .with_frequency(Rate::from_khz(400))
        .with_software_timeout(SoftwareTimeout::Transaction(Duration::from_millis(5)));
    let mut fingers = I2c::new(parts.i2c, config)
        .ok()?
        .with_sda(parts.finger_data)
        .with_scl(parts.finger_clock)
        .into_async();
    let mut tries = 0;
    while finger(&mut fingers).await.is_none() {
        tries += 1;
        if tries == 5 {
            return None;
        }
        Timer::after_millis(100).await;
    }

    // Writes may be as quick as this by its data sheet's 100 ns a bit and a common two times
    // that; all of it is there in 0.06 s.
    let config = SpiConfig::default()
        .with_frequency(Rate::from_mhz(20))
        .with_mode(Mode::_0);
    let rx = dma_rx_buffer!(4).ok()?;
    // For commands, some of which come from where the bus cannot read. Pixels go from where
    // they are: a buffer for those would be taken from the stack for good.
    let tx = dma_tx_buffer!(64).ok()?;
    let bus = Spi::new(parts.spi, config)
        .ok()?
        .with_sck(parts.clock)
        .with_mosi(parts.data)
        .with_cs(parts.select)
        .with_dma(parts.dma)
        .with_buffers(rx, tx)
        .into_async();
    let command = Output::new(parts.command, Level::High, OutputConfig::default());
    let mut display = Display { bus, command };
    display.begin().await?;
    between.with(|desk| desk.there = true);

    let mut pixels = Box::new([0; BAND_BYTES]);
    // Nothing is known of what is in its memory.
    let mut shown: Option<Marks> = None;
    loop {
        // One that does not answer once has not felt anything new.
        if let Some(at) = finger(&mut fingers).await {
            between.touched(at);
        }
        let (scene, lit) = between.with(|desk| (desk.scene.take(), desk.light));
        if let Some(scene) = scene {
            let marks = scene.marks();
            for band in 0..BANDS {
                if shown.is_none_or(|shown| shown[band] != marks[band]) {
                    scene.band(band, &mut pixels);
                    display.band(band, &pixels[..]).await?;
                }
            }
            if shown.is_none() {
                display.say(0x29, &[]).await?;
            }
            shown = Some(marks);
        }
        light.set_level((lit && shown.is_some()).into());
        Timer::after_millis(LOOKS).await;
    }
}
