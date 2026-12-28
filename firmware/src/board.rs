// SPDX-License-Identifier: AGPL-3.0-or-later

//! The board: its pins. What machine it drives is set up in the app.
//!
//! **The pins are placeholders.** There is no such board yet. Change them to
//! match yours.

use esp_hal::Async;
use esp_hal::peripherals::{CPU_CTRL, USB_HS};
use esp_hal::rmt::{Rmt, RmtConfig, TxConfig};
use esp_hal::time::Rate;
use hs_device::Onboarding;
use hs_firmware::aes::AesParts;
use hs_firmware::{CardHolder, Parts};
use static_cell::StaticCell;

use crate::lights::LightParts;
use crate::motion::{LaserParts, MotionParts};
use crate::screen::ScreenParts;

/// How many machines this chip drives. The motors, the switches and the heaters
/// of one take about a third of a core at worst, counted without what waiting for
/// memory costs, and the pulses of its four motors take all of the bus as it is
/// wired. A second printer needs a chip of its own.
pub const MACHINES: usize = 1;

/// Room for G-code files without an SD card, in bytes. They are in external RAM
/// then, and gone after a restart.
pub const FILE_BYTES: usize = 8 << 20;

/// The ways the printer can be set up. It has no microphone.
pub const ONBOARDING: Onboarding = Onboarding::WIFI.and(Onboarding::BLUETOOTH);

/// How the display is turned, as its command 36h has it: its rows are what is up and down when
/// it stands on end (20h), and blue comes before red (08h). E8h is the same the other way up.
pub const SCREEN_WAY: u8 = 0x28;
/// Whether the display shows black for white unless told otherwise, as those with a wide view
/// (IPS) do. If all colours are wrong like that, it is the other way round.
pub const SCREEN_INVERTED: bool = true;

/// Where something is that the finger's chip has felt. It goes by the display standing on end,
/// 240 wide and 320 high. If a finger does something at the opposite side, change this.
pub fn on_screen(x: u16, y: u16) -> (u16, u16) {
    (y, 239_u16.saturating_sub(x))
}

/// The chip, shared out: Home Secure, the motion, the screen, the lights in a chain, the port for a camera, and what
/// starts the other core.
type Shared = (
    Parts,
    MotionParts,
    ScreenParts,
    LightParts,
    USB_HS<'static>,
    CPU_CTRL<'static>,
);

/// Shares the chip out.
pub fn parts(p: esp_hal::peripherals::Peripherals) -> Shared {
    static PULSES: StaticCell<Rmt<'static, Async>> = StaticCell::new();
    let pulses = Rmt::new(p.RMT, RmtConfig::default()).ok();
    let pulses = pulses.map(|rmt| &*PULSES.init(rmt.into_async()));
    // What tells a servo where to go counts microseconds.
    let config = TxConfig::default().with_tick_rate(Rate::from_mhz(1));
    let lights = LightParts {
        // It takes the memory of those behind it too: ten lights at a time.
        wire: pulses.and_then(|rmt| {
            let all = (p.RMT_CH3, p.RMT_CH4, p.RMT_CH5, p.RMT_CH6, p.RMT_CH7);
            let config = TxConfig::default().with_tick_rate(Rate::from_mhz(20));
            rmt.async_tx_channel(all, config).ok()
        }),
        // Lights in a chain: `hs_cnc::CHAIN_PIN`.
        pin: p.GPIO61.into(),
    };
    let home = Parts {
        // A light over the bed, say: what the plain switch of a device drives.
        output: p.GPIO10.into(),
        button: p.GPIO9.into(),
        light: [p.GPIO11.into(), p.GPIO12.into(), p.GPIO13.into()],
        sound: None,
        // Any plain holder for SD cards, at 3.3 V.
        card: Some(CardHolder {
            spi: p.SPI2,
            clock: p.GPIO4.into(),
            to: p.GPIO5.into(),
            from: p.GPIO6.into(),
            select: p.GPIO7.into(),
        }),
        flash: p.FLASH,
        timer: p.TIMG0,
        wifi: p.WIFI,
        bluetooth: p.BT,
        rng: p.RNG,
        adc1: p.ADC1,
        // A third of the work of sending what a camera sees, or less.
        aes: Some(AesParts {
            aes: p.AES,
            dma: p.DMA_AXI_CH2,
        }),
        psram: p.PSRAM,
    };
    let motion = MotionParts {
        bus: p.LCD_CAM,
        dma: p.DMA_AXI_CH0,
        // Step and direction of X, Y, Z and the extruder, in the order of the
        // bits in `hs_cnc::Settings`.
        pulses: [
            p.GPIO14.into(),
            p.GPIO15.into(),
            p.GPIO16.into(),
            p.GPIO17.into(),
            p.GPIO18.into(),
            p.GPIO19.into(),
            p.GPIO20.into(),
            p.GPIO21.into(),
        ],
        // The drivers' enable pin: low for on.
        enable: p.GPIO22.into(),
        // A laser's two pins: how much light there is, and whether there may be any. Without
        // the second, which goes to what lets the laser have its power, there is none
        // whatever the first says. Both need a resistor to ground.
        laser: LaserParts {
            pulses: p.GPIO23.into(),
            gate: p.GPIO1.into(),
        },
        // What nothing on every machine needs: `printer.cfg` says what they are for, by their
        // numbers, which are `hs_cnc::SPARE_PINS`. With a laser the first is the air at its lens,
        // the second draws the fumes off, and the third and the fourth are closed to ground
        // while its lid is shut and while it is cooled.
        spare: [
            p.GPIO0.into(),
            p.GPIO8.into(),
            p.GPIO24.into(),
            p.GPIO25.into(),
            p.GPIO56.into(),
            p.GPIO57.into(),
            p.GPIO60.into(),
        ],
        // For more thermistors: `hs_cnc::SENSE_PINS`.
        more_sensors: (p.GPIO54, p.GPIO55),
        chip_sensor: p.TSENS,
        // The switches of X, Y and Z, and the filament's: closed to ground.
        switches: [
            p.GPIO36.into(),
            p.GPIO37.into(),
            p.GPIO38.into(),
            p.GPIO39.into(),
        ],
        // What feels the bed, if anything: a probe, whether or not Z has a switch too.
        probe: p.GPIO45.into(),
        // What has a BLTouch put its pin out or in: its control wire.
        probe_pin: p.GPIO46.into(),
        pin_wire: pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH0, config).ok()),
        servos: [
            pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH1, config).ok()),
            pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH2, config).ok()),
        ],
        // The gates of the nozzle's and the bed's heaters, and of the fan. Each
        // needs a resistor to ground, so that it is off while the chip starts
        // or restarts.
        heaters: [p.GPIO40.into(), p.GPIO43.into()],
        fan: p.GPIO42.into(),
        // The nozzle's own fan: Klipper's `[heater_fan]`.
        nozzle_fan: p.GPIO44.into(),
        adc: p.ADC2,
        nozzle_sensor: p.GPIO50,
        bed_sensor: p.GPIO51,
        // What the thermistors are measured against: ground, and the middle of
        // two equal resistors (1 kΩ, 1%) between their supply and ground.
        ground: p.GPIO52,
        half: p.GPIO53,
        watchdog: p.TIMG1,
    };
    // A small touch screen, which need not be there. The module's own pins for an SD card
    // are left alone.
    let screen = ScreenParts {
        spi: p.SPI3,
        dma: p.DMA_AXI_CH1,
        clock: p.GPIO33.into(),
        data: p.GPIO34.into(),
        select: p.GPIO35.into(),
        command: p.GPIO47.into(),
        reset: p.GPIO48.into(),
        light: p.GPIO49.into(),
        i2c: p.I2C0,
        finger_data: p.GPIO2.into(),
        finger_clock: p.GPIO3.into(),
    };
    // A webcam goes on the chip's own high-speed USB pins, which can be nothing else.
    (home, motion, screen, lights, p.USB_HS, p.CPU_CTRL)
}
