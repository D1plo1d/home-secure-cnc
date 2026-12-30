// SPDX-License-Identifier: AGPL-3.0-or-later

//! A board of the printer's own on the chip's USB port, or an adapter to the CAN bus that they
//! are on: `hs_usb` has what is said, and this the port. A Palette 2 can be there in their place, with which the core
//! with the network speaks.
//!
//! It runs on the core with the motors, by an interrupt for some microseconds at a time, as what
//! the board is told has to be there in time whatever the core with the network does. The
//! pulses wait 12 ms ahead and do not notice.

use core::cell::RefCell;

use embassy_executor::{SendSpawner, SpawnError};
use embassy_futures::select::{Either, Either4, select, select4};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_time::{Duration, Timer};
use embassy_usb_driver::host::{
    AddressSet, DeviceEvent, PipeError, UsbHostAllocator, UsbHostController, UsbPipe,
};
use esp_hal::interrupt::Priority;
use esp_hal::peripherals::{FROM_CPU_INTR2, USB_HS};
use esp_hal::usb::otg::Usb;
use esp_hal::usb::otg::embassy_usb_host::Driver;
use esp_rtos::embassy::InterruptExecutor;
use hs_boards::{Board, Boards, Frame};
use hs_usb::{ABOUT, ADDRESS, FRAME, Fault, Kind, PACKET, frame, greet, heard};
use static_cell::StaticCell;

/// Bytes on their way there and back.
const THERE: usize = 512;
const BACK: usize = 2048;

/// What there is.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Is {
    kind: Kind,
    number: ([u8; 32], usize),
}

/// Between the port and the motors.
struct Between {
    there: Pipe<CriticalSectionRawMutex, THERE>,
    back: Pipe<CriticalSectionRawMutex, BACK>,
    is: Mutex<CriticalSectionRawMutex, RefCell<(Option<Is>, u32)>>,
}

static BETWEEN: Between = Between {
    there: Pipe::new(),
    back: Pipe::new(),
    is: Mutex::new(RefCell::new((None, 1_000_000))),
};

impl Between {
    fn is(&self) -> Option<Is> {
        self.is.lock(|is| is.borrow().0)
    }

    fn set(&self, now: Option<Is>) {
        self.is.lock(|is| is.borrow_mut().0 = now);
        self.there.clear();
        self.back.clear();
    }

    /// How fast an adapter's bus is to be, or a Palette's port.
    fn rate(&self) -> u32 {
        self.is.lock(|is| is.borrow().1)
    }

    fn set_rate(&self, rate: u32) {
        self.is.lock(|is| is.borrow_mut().1 = rate);
    }
}

/// Hands over what a Palette on the port has said since. `fast`: bits a second.
pub fn palette_says(fast: u32, hear: &mut dyn FnMut(&[u8])) {
    if BETWEEN.is().is_none_or(|is| is.kind == Kind::Ftdi) {
        BETWEEN.set_rate(fast);
    }
    if BETWEEN.is().is_some_and(|is| is.kind == Kind::Ftdi) {
        let mut bytes = [0; 128];
        while let Ok(count) = BETWEEN.back.try_read(&mut bytes) {
            hear(&bytes[..count]);
        }
    }
}

/// Tells it a line. Whoever listens so slowly that there is no room for all of it is gone.
pub fn tell_palette(line: &str) {
    let is_there = BETWEEN.is().is_some_and(|is| is.kind == Kind::Ftdi);
    if is_there && BETWEEN.there.free_capacity() >= line.len() {
        let _ = BETWEEN.there.try_write(line.as_bytes());
    }
}

/// What may run beside the motors, from their core on.
pub struct Beside(SendSpawner);

impl Beside {
    /// To be called on the core with the motors, once.
    pub fn new(interrupt: FROM_CPU_INTR2<'static>) -> Self {
        static RUNS: StaticCell<InterruptExecutor<2>> = StaticCell::new();
        let runs = RUNS.init(InterruptExecutor::new(interrupt));
        Self(runs.start(Priority::Priority2))
    }

    /// Looks for a board on the port from now on.
    pub fn start(&self, port: USB_HS<'static>) -> Result<(), SpawnError> {
        self.0.spawn(run(port)?);
        Ok(())
    }
}

/// The port, as the motors' core has it.
#[derive(Default)]
pub struct Wire {
    /// What did not go in whole.
    left: ([u8; FRAME], usize, usize),
}

impl Wire {
    /// Has what waits go on its way. Whether all of it has.
    fn go_on(&mut self) -> bool {
        let (bytes, at, len) = &mut self.left;
        while *at < *len {
            match BETWEEN.there.try_write(&bytes[*at..*len]) {
                Ok(count) => *at += count,
                Err(_) => return false,
            }
        }
        true
    }

    /// Takes what has come from the one board that is on the port itself, and sends what that is to
    /// be told. `which`: what its number has to have in it.
    pub fn tend(&mut self, board: &mut Board, which: Option<&str>, now: u64) {
        let is = BETWEEN.is();
        let Some(is) = is.filter(|is| is.kind == Kind::Serial) else {
            return;
        };
        let number = core::str::from_utf8(&is.number.0[..is.number.1]).unwrap_or("");
        // With the wrong one other motors would turn than are meant.
        if which.is_some_and(|which| !number.contains(which)) {
            return;
        }
        let mut bytes = [0; 128];
        while let Ok(count) = BETWEEN.back.try_read(&mut bytes) {
            board.hear(now, &bytes[..count]);
        }
        while self.go_on() {
            let Some((data, count)) = board.say(now) else {
                return;
            };
            self.left.0[..8].copy_from_slice(&data);
            (self.left.1, self.left.2) = (0, count);
        }
    }

    /// The same for all that are on the bus behind an adapter.
    pub fn tend_bus(&mut self, boards: &mut Boards, now: u64) {
        if BETWEEN.is().is_none_or(|is| is.kind != Kind::Can) {
            return;
        }
        if let Some(rate) = boards.rate() {
            BETWEEN.set_rate(rate);
        }
        let mut bytes = [0; FRAME];
        while BETWEEN.back.len() >= FRAME && BETWEEN.back.try_read(&mut bytes) == Ok(FRAME) {
            if let Some((id, data, len)) = heard(&bytes) {
                boards.hear(now, &Frame { id, data, len });
            }
        }
        while self.go_on() {
            let Some(said) = boards.say(now) else {
                return;
            };
            self.left = (frame(said.id, &said.data, said.len), 0, FRAME);
        }
    }
}

#[embassy_executor::task]
async fn run(port: USB_HS<'static>) -> ! {
    let mut driver = Driver::new(Usb::new_hs(port));
    let allocator = driver.allocator();
    let mut is_plugged = false;
    loop {
        if !is_plugged {
            is_plugged = matches!(
                driver.wait_for_device_event().await,
                DeviceEvent::Connected(_)
            );
            continue;
        }
        let gone =
            async { while driver.wait_for_device_event().await != DeviceEvent::Disconnected {} };
        let ended = select(gone, tend(&allocator)).await;
        BETWEEN.set(None);
        match ended {
            Either::First(()) => {
                let mut removed = AddressSet::new();
                removed.insert(ADDRESS);
                allocator.device_removed(removed);
                is_plugged = false;
            }
            Either::Second(fault) => {
                // Again after a little. What is something else stays that.
                let pause = if fault == Fault::Other { 5000 } else { 300 };
                let gone = async {
                    while driver.wait_for_device_event().await != DeviceEvent::Disconnected {}
                };
                match select(gone, Timer::after(Duration::from_millis(pause))).await {
                    Either::First(()) => is_plugged = false,
                    Either::Second(()) => driver.bus_reset().await,
                }
            }
        }
    }
}

/// Sets up what is there, and passes on what is said, for as long as that works.
async fn tend<'d, A: UsbHostAllocator<'d>>(allocator: &A) -> Fault {
    let pause = async |ms| Timer::after(Duration::from_millis(u64::from(ms))).await;
    let mut device = match greet(allocator, pause).await {
        Ok(device) => device,
        Err(fault) => return fault,
    };
    let mut rate = BETWEEN.rate();
    let opened = match device.kind {
        Kind::Serial => device.open().await,
        Kind::Can => device.go_on(rate).await,
        Kind::Ftdi => device.speak(rate).await,
    };
    let (mut from, mut to) = match opened.and_then(|()| device.ways(allocator)) {
        Ok(ways) => ways,
        Err(fault) => return fault,
    };
    let mut number = ([0; 32], 0);
    for (to, letter) in number.0.iter_mut().zip(device.number().bytes()) {
        *to = letter;
        number.1 += 1;
    }
    BETWEEN.set(Some(Is {
        kind: device.kind,
        number,
    }));
    let kind = device.kind;
    let reads = async {
        let mut packet = [0; PACKET];
        loop {
            let len = match from.request_in(&mut packet).await {
                Ok(len) => len,
                Err(error) => return Fault::from(error),
            };
            match kind {
                Kind::Serial => BETWEEN.back.write_all(&packet[..len]).await,
                // One to a packet, and the longer ones of some adapters say when it came.
                Kind::Can if len >= FRAME => BETWEEN.back.write_all(&packet[..FRAME]).await,
                Kind::Can => {}
                Kind::Ftdi if len > ABOUT => BETWEEN.back.write_all(&packet[ABOUT..len]).await,
                Kind::Ftdi => {}
            }
        }
    };
    let writes = async {
        let mut packet = [0; PACKET];
        loop {
            let len = match kind {
                Kind::Serial | Kind::Ftdi => BETWEEN.there.read(&mut packet).await,
                Kind::Can => {
                    let mut at = 0;
                    while at < FRAME {
                        at += BETWEEN.there.read(&mut packet[at..FRAME]).await;
                    }
                    FRAME
                }
            };
            let sent: Result<(), PipeError> = to.request_out(&packet[..len], false).await;
            if let Err(error) = sent {
                return Fault::from(error);
            }
        }
    };
    let turns = async {
        loop {
            Timer::after(Duration::from_millis(10)).await;
            let wanted = BETWEEN.rate();
            if kind == Kind::Serial || wanted == rate {
                continue;
            }
            rate = wanted;
            let went = match kind {
                Kind::Ftdi => device.speak(rate).await,
                _ => device.go_on(rate).await,
            };
            if let Err(fault) = went {
                return fault;
            }
        }
    };
    match select4(reads, writes, turns, core::future::pending::<Fault>()).await {
        Either4::First(fault)
        | Either4::Second(fault)
        | Either4::Third(fault)
        | Either4::Fourth(fault) => fault,
    }
}
