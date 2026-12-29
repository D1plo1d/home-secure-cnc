// SPDX-License-Identifier: AGPL-3.0-or-later

//! One sealed connection to a Bambu Lab printer.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hs_shop::Way;

use crate::tls::{Fault, Tls, Trust};
use crate::{News, PIECE, Wires};

pub(crate) struct Link {
    wire: usize,
    tls: Option<Tls>,
    pub(crate) connected: bool,
    /// The other side hung up.
    pub(crate) closed: bool,
    /// Nothing more is said after what still waits.
    ends: bool,
    ended: bool,
}

/// What went wrong, for a person.
fn words(fault: Fault) -> String {
    match fault {
        Fault::Another => "Another printer answers there: it has another serial number.",
        Fault::Stranger => "What answers there does not prove that it is made by Bambu Lab.",
        Fault::Broken => "The connection to it does not work.",
    }
    .to_string()
}

impl Link {
    pub(crate) fn new(wire: usize) -> Self {
        Self {
            wire,
            tls: None,
            connected: false,
            closed: false,
            ends: false,
            ended: false,
        }
    }

    pub(crate) fn open(&mut self, wires: &mut dyn Wires, host: &str, port: u16) {
        *self = Self::new(self.wire);
        wires.open(self.wire, Way::Network, host, port);
    }

    pub(crate) fn hang_up(&mut self, wires: &mut dyn Wires) {
        *self = Self::new(self.wire);
        wires.drop(self.wire);
    }

    /// Begins to seal it, once it is there.
    pub(crate) fn seal(&mut self, trust: &Trust) -> Result<(), String> {
        if self.tls.is_none() {
            self.tls = Some(Tls::new(trust).map_err(words)?);
        }
        Ok(())
    }

    /// Whether what is said is sealed.
    pub(crate) fn is_open(&self) -> bool {
        self.tls.as_ref().is_some_and(|tls| tls.is_open)
    }

    /// Moves what waits, both ways.
    pub(crate) fn pump(&mut self, wires: &mut dyn Wires) -> Result<(), String> {
        while let Some(news) = wires.news(self.wire) {
            match news {
                News::Listening(_) => {}
                News::Connected => self.connected = true,
                News::Closed => self.closed = true,
                News::Data(bytes) => {
                    if let Some(tls) = &mut self.tls {
                        tls.take(&bytes).map_err(words)?;
                    }
                }
            }
        }
        let Some(tls) = &mut self.tls else {
            return Ok(());
        };
        while !self.closed && !tls.out.is_empty() && wires.has_room(self.wire) {
            let len = tls.out.len().min(PIECE);
            if !wires.send(self.wire, tls.out[..len].to_vec()) {
                break;
            }
            tls.out.drain(..len);
        }
        if self.ends && !self.ended && tls.out.is_empty() {
            self.ended = wires.end(self.wire);
        }
        Ok(())
    }

    pub(crate) fn say(&mut self, bytes: &[u8]) -> Result<(), String> {
        match &mut self.tls {
            Some(tls) => tls.say(bytes).map_err(words),
            None => Ok(()),
        }
    }

    /// Says that that was all.
    pub(crate) fn end(&mut self) -> Result<(), String> {
        self.ends = true;
        match &mut self.tls {
            Some(tls) => tls.end().map_err(words),
            None => Ok(()),
        }
    }

    /// How much still waits to go out.
    pub(crate) fn waits(&self) -> usize {
        self.tls.as_ref().map_or(0, |tls| tls.out.len())
    }

    /// Everything that was heard and not taken out yet.
    pub(crate) fn heard(&mut self) -> Option<&mut Vec<u8>> {
        self.tls.as_mut().map(|tls| &mut tls.heard)
    }
}
