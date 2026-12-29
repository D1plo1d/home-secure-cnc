// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lights in a chain, whose colours are told to them one after the other: Klipper's
//! `[neopixel]`. On the core with the network, as it takes a while for many of them.

use alloc::vec::Vec;

use embassy_time::{Duration, Timer};
use esp_hal::Async;
use esp_hal::gpio::{AnyPin, Level};
use esp_hal::rmt::{PulseCode, TxChannel};
use hs_cnc::Order;

use crate::link::Link;

/// What tells them.
pub struct LightParts {
    /// It counts twentieths of a microsecond.
    pub wire: Option<TxChannel<'static, Async>>,
    pub pin: AnyPin<'static>,
}

/// How long a one and a zero are high and low, in twentieths of a microsecond.
const ONE: PulseCode = PulseCode::new(Level::High, 16, Level::Low, 9);
const ZERO: PulseCode = PulseCode::new(Level::High, 8, Level::Low, 17);
/// How long the wire rests until they show what they were told: newer ones need 280 µs.
const RESTS: Duration = Duration::from_micros(300);
/// How often they are told again if this core was too busy to tell them all in one go.
const TRIES: usize = 8;

/// Tells them what the machine says.
#[embassy_executor::task]
pub async fn run(parts: LightParts, link: &'static Link) {
    let Some(wire) = parts.wire else { return };
    let mut wire = wire.with_pin(parts.pin);
    let mut orders: Vec<Order> = Vec::new();
    let mut colours: Vec<[u8; 4]> = Vec::new();
    let mut pulses = Vec::new();
    loop {
        if let Some((count, wants)) = link.chain() {
            (orders, colours) = (wants, alloc::vec![[0; 4]; count.into()]);
        }
        let mut shows = false;
        while let Some(told) = link.colour() {
            match told.light {
                0 => colours.fill(told.colour),
                light => {
                    if let Some(colour) = colours.get_mut(usize::from(light) - 1) {
                        *colour = told.colour;
                    }
                }
            }
            shows |= told.shows;
        }
        if shows && !colours.is_empty() {
            pulses.clear();
            for (i, colour) in colours.iter().enumerate() {
                let order = orders.get(i).or(orders.first());
                let Order(order, len) = order.unwrap_or(&Order([1, 0, 2, 3], 3));
                for part in &order[..usize::from(*len)] {
                    let part = colour[usize::from(*part)];
                    let bits = (0..8).rev().map(|bit| part & (1 << bit) != 0);
                    pulses.extend(bits.map(|bit| if bit { ONE } else { ZERO }));
                }
            }
            for _ in 0..TRIES {
                let done = wire.transmit_async(&pulses).await.is_ok();
                Timer::after(RESTS).await;
                if done {
                    break;
                }
            }
        }
        Timer::after(Duration::from_millis(20)).await;
    }
}
