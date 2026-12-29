// SPDX-License-Identifier: AGPL-3.0-or-later

//! The board: its pins. What machine it drives is set up in the app.
//!
//! They are those of WeAct's ESP32-S31 Core Board (ESP32S31-A), whose card holder this uses.
//! README.md has them as a table. **Nobody has wired one up yet.** Change them to match yours,
//! but leave alone, on any board with this chip:
//!
//! - GPIO36, which it looks at when it starts, to know which voltage its flash gets: were a
//!   switch to hold it low, the board might not start.
//! - GPIO60 and 61, which say whether it starts at all or waits to be flashed.
//!
//! It looks at GPIO37 too, for where a debugger is, so only something that listens goes there.
//! And GPIO58 is where it says that it starts: nothing that moves, heats or burns.
//!
//! And on this board GPIO42, which its own light is on.

use crate::holder::card_holder;
use esp_hal::Async;
use esp_hal::peripherals::{CPU_CTRL, USB_HS};
use esp_hal::rmt::{Rmt, RmtConfig, TxConfig};
use esp_hal::time::Rate;
use hs_device::Onboarding;
use hs_firmware::aes::AesParts;
use hs_firmware::{CardHolder, Parts};
use static_cell::StaticCell;

use crate::lights::LightParts;
use crate::motion::MotionParts;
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

/// The chip, shared out: Home Secure, the motion, the screen, the lights in a chain, the USB port for a
/// camera or a board, and what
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
        // Lights in a chain: `hs_cnc::CHAIN_PIN`. The board's own light is on it too, and does
        // what the first of them does.
        pin: p.GPIO42.into(),
    };
    let (spi, clock, to, from, select) = card_holder!(p);
    let home = Parts {
        // A light over the bed, say: what the plain switch of a device drives.
        output: p.GPIO10.into(),
        // The one that says KEY.
        button: p.GPIO43.into(),
        light: [p.GPIO44.into(), p.GPIO45.into(), p.GPIO46.into()],
        sound: None,
        // See `holder.rs`.
        card: Some(CardHolder {
            spi,
            clock: clock.into(),
            to: to.into(),
            from: from.into(),
            select: select.into(),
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
        // Step and direction of X, Y and Z, in the order of the bits in `hs_cnc::Settings`.
        pulses: [
            p.GPIO14.into(),
            p.GPIO15.into(),
            p.GPIO16.into(),
            p.GPIO17.into(),
            p.GPIO18.into(),
            p.GPIO19.into(),
        ],
        // And of the extruder. If its motor is wired to a board of the printer's own, these go to
        // a CAN transceiver instead: TXD and RXD.
        extruder: [p.GPIO12.into(), p.GPIO13.into()],
        can: p.TWAI0,
        // Those of X and Y may be serial wires to such boards, if their motors are on them: what
        // this chip says first, and then what it hears.
        uarts: (p.UART1, p.UART2),
        // The drivers' enable pin: low for on.
        beside: p.FROM_CPU_INTR2,
        enable: p.GPIO11.into(),
        // What not every machine needs. What they are for the settings say: a laser, a probe, a
        // switch for the filament, and whatever `printer.cfg` names by their numbers, which are
        // `hs_cnc::SPARE_PINS`, in this order. Any that switches something that is hot or
        // bright needs a resistor to ground, so that it is off while the chip starts.
        //
        // Two of them can measure as well. With a laser the first is the air at its lens, and
        // the second draws the fumes off. For more thermistors: `hs_cnc::SENSE_PINS`.
        twins: (p.GPIO55, p.GPIO54),
        spare: [
            // Closed to ground while a laser's lid is shut, and while it is cooled.
            p.GPIO56.into(),
            p.GPIO57.into(),
            // Whether a laser may light at all, and how much it does. The first goes to what
            // lets it have its power: without it there is no light whatever the second says.
            p.GPIO1.into(),
            p.GPIO49.into(),
            // What has a BLTouch put its pin out or in: its control wire.
            p.GPIO9.into(),
            // What feels the bed: a probe, whether or not Z has a switch too.
            p.GPIO8.into(),
            // The filament's switch or wheel.
            p.GPIO7.into(),
        ],
        chip_sensor: p.TSENS,
        // The switches of X, Y and Z: closed to ground.
        switches: [p.GPIO4.into(), p.GPIO5.into(), p.GPIO6.into()],
        pin_wire: pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH0, config).ok()),
        servos: [
            pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH1, config).ok()),
            pulses.and_then(|rmt| rmt.tx_channel(p.RMT_CH2, config).ok()),
        ],
        // The gates of the nozzle's and the bed's heaters, and of the fan. Each
        // needs a resistor to ground, so that it is off while the chip starts
        // or restarts.
        heaters: [p.GPIO40.into(), p.GPIO39.into()],
        fan: p.GPIO38.into(),
        // The nozzle's own fan: Klipper's `[heater_fan]`.
        nozzle_fan: p.GPIO35.into(),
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
        clock: p.GPIO47.into(),
        data: p.GPIO58.into(),
        select: p.GPIO0.into(),
        // It only listens, so it cannot be in the way when the chip starts.
        command: p.GPIO37.into(),
        reset: p.GPIO48.into(),
        light: p.GPIO59.into(),
        i2c: p.I2C0,
        finger_data: p.GPIO2.into(),
        finger_clock: p.GPIO3.into(),
    };
    // A webcam, or a board of the printer's own, goes on the chip's own high-speed USB pins, which
    // can be nothing else.
    (home, motion, screen, lights, p.USB_HS, p.CPU_CTRL)
}
