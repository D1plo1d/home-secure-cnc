// SPDX-License-Identifier: AGPL-3.0-or-later

//! The board: its pins. They are those of WeAct's ESP32-S31 Core Board (ESP32S31-A), whose
//! card holder this uses, and the same as the printer's (`firmware/src/board.rs`), which says
//! which ones to leave alone. **Nobody has tried it on one.**

use esp_hal::peripherals::Peripherals;
use hs_device::Onboarding;
use hs_firmware::aes::AesParts;
use hs_firmware::{CardHolder, Parts};

/// How many printers one of these speaks to: each takes three connections at most.
pub const PRINTERS: usize = hs_firmware::links::LINKS / hs_relay::WIRES;

/// Room for G-code files without an SD card, in bytes. They are in external RAM then, and gone
/// after a restart.
pub const FILE_BYTES: usize = 8 << 20;

/// The ways it can be set up. It has no microphone.
pub const ONBOARDING: Onboarding = Onboarding::WIFI.and(Onboarding::BLUETOOTH);

/// Shares the chip out.
pub fn parts(p: Peripherals) -> Parts {
    Parts {
        // What the plain switch of a device drives. Nothing is there.
        output: p.GPIO10.into(),
        // The one that says KEY.
        button: p.GPIO43.into(),
        light: [p.GPIO44.into(), p.GPIO45.into(), p.GPIO46.into()],
        sound: None,
        card: Some(CardHolder {
            spi: p.SPI2,
            clock: p.GPIO24.into(),
            to: p.GPIO25.into(),
            from: p.GPIO20.into(),
            select: p.GPIO23.into(),
        }),
        flash: p.FLASH,
        timer: p.TIMG0,
        wifi: p.WIFI,
        bluetooth: p.BT,
        rng: p.RNG,
        adc1: p.ADC1,
        aes: Some(AesParts {
            aes: p.AES,
            dma: p.DMA_AXI_CH2,
        }),
        psram: p.PSRAM,
        // The printer's cable.
        usb: Some(p.USB_HS),
    }
}
