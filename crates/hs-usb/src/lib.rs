// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a printer's own board is on USB: a serial port (CDC ACM), as Klipper makes it, or an
//! adapter to a CAN bus (the protocol of `gs_usb`), as Klipper's "USB to CAN bus bridge" and the
//! adapters that can be bought are. The board is alone on the port, without a hub. Or it is a Palette 2, whose serial port
//! is a chip of FTDI's.
//!
//! No port in here: that is `embassy-usb-driver`'s, which the chip's library has. Nothing asks
//! for memory either, so that it may run beside the motors.
#![no_std]

use embassy_usb_driver::host::pipe::{Bulk, Control, In, InOut, Out};
use embassy_usb_driver::host::{HostError, PipeError, UsbHostAllocator, UsbPipe};
use embassy_usb_driver::{
    Direction, EndpointAddress, EndpointInfo, EndpointInterval, EndpointType,
};

/// Why there is nothing to talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It did not answer as it should.
    Usb,
    /// It is gone.
    Gone,
    /// It is something else.
    Other,
    /// The bus cannot be made to go at that speed.
    Speed,
}

impl From<PipeError> for Fault {
    fn from(error: PipeError) -> Self {
        match error {
            PipeError::Disconnected => Self::Gone,
            _ => Self::Usb,
        }
    }
}

impl From<HostError> for Fault {
    fn from(error: HostError) -> Self {
        match error {
            HostError::PipeError(error) => error.into(),
            _ => Self::Usb,
        }
    }
}

/// What it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A serial port.
    Serial,
    /// An adapter to a CAN bus.
    Can,
    /// A serial port that a chip of FTDI's makes: an FT232R or an FT230X.
    Ftdi,
}

/// Who makes those chips.
const FTDI: [u8; 2] = 0x0403u16.to_le_bytes();
/// How many bytes of each packet from one say how the wires stand.
pub const ABOUT: usize = 2;

/// What it is called on the bus, where it is alone.
pub const ADDRESS: u8 = 1;
/// The most that its description may be, in bytes, and its number, in letters.
const LONGEST: usize = 256;
const NUMBER: usize = 32;
/// The longest packet to or from it.
pub const PACKET: usize = 64;
/// How long a frame of the CAN bus is over USB.
pub const FRAME: usize = 20;

/// Something that has been set up.
pub struct Device<P> {
    pipe: P,
    /// What it is.
    pub kind: Kind,
    /// Which part of it is asked for what it can do.
    interface: u8,
    /// Where bytes come from, and where they go.
    ways: [EndpointInfo; 2],
    number: ([u8; NUMBER], usize),
}

/// What says what is to be done: which kind of request, which, about what, to whom, and how many
/// bytes go with it.
const fn setup(kind: u8, request: u8, value: u16, index: u16, len: u16) -> [u8; 8] {
    let (value, index, len) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [
        kind, request, value[0], value[1], index[0], index[1], len[0], len[1],
    ]
}

/// The endpoint that every device has.
const fn first(packet: u16) -> EndpointInfo {
    let address = EndpointAddress::from_parts(0, Direction::Out);
    EndpointInfo::new(
        address,
        EndpointType::Control,
        packet,
        EndpointInterval::NONE,
    )
}

/// What it is by what it says of itself: its kind, how to have it work, which of its parts that
/// is, and where bytes come from and go.
fn read(mut all: &[u8]) -> Option<(Kind, u8, u8, [EndpointInfo; 2])> {
    let mut configuration = 0;
    // The part that is being described, and of which kind that is.
    let mut part = None;
    let mut ways = [None; 2];
    let mut control = None;
    while let [len, kind, ..] = *all {
        let len = usize::from(len);
        let it = all.get(..len).filter(|_| len >= 2)?;
        all = &all[len..];
        match (kind, it) {
            (2, [_, _, _, _, _, value, ..]) => configuration = *value,
            (4, [_, _, number, _, _, class, sub, ..]) => {
                if *class == 2 {
                    control = Some(*number);
                }
                part = match (*class, *sub) {
                    // Another way to use the same part is none that is needed here.
                    _ if ways.iter().all(Option::is_some) => None,
                    (0x0a, _) => Some((Kind::Serial, control.unwrap_or(0))),
                    (0xff, 0xff) => Some((Kind::Can, *number)),
                    _ => None,
                };
                if part.is_some() {
                    ways = [None; 2];
                }
            }
            (5, [_, _, address, how, low, high, ..]) if *how & 3 == 2 && part.is_some() => {
                let address = EndpointAddress::from(*address);
                let packet = u16::from_le_bytes([*low, *high]) & 0x7ff;
                let info =
                    EndpointInfo::new(address, EndpointType::Bulk, packet, EndpointInterval::NONE);
                let at = usize::from(address.is_out());
                ways[at].get_or_insert((info, part?));
            }
            _ => {}
        }
    }
    let [Some((from, (kind, number))), Some((to, _))] = ways else {
        return None;
    };
    Some((kind, configuration, number, [from, to]))
}

/// Sets up what was just plugged in. `pause` waits for so many milliseconds.
pub async fn greet<'d, A: UsbHostAllocator<'d>>(
    allocator: &A,
    pause: impl AsyncFn(u32),
) -> Result<Device<A::Pipe<Control, InOut>>, Fault> {
    // How much it takes at a time it says itself, in the first eight bytes, which any can send.
    let mut head = [0; 8];
    let mut again = 0;
    loop {
        let mut pipe = allocator.alloc_pipe::<Control, InOut>(0, &first(8), None)?;
        let ask = setup(0x80, 6, 0x100, 0, 8);
        match pipe.control_in(&ask, &mut head).await {
            Ok(8) => break,
            Err(PipeError::Disconnected) => return Err(Fault::Gone),
            // Some take their time after they were plugged in.
            _ if again < 5 => again += 1,
            _ => return Err(Fault::Usb),
        }
        drop(pipe);
        pause(100).await;
    }
    let packet = u16::from(head[7]);
    if !matches!(packet, 8 | 16 | 32 | 64) {
        return Err(Fault::Usb);
    }
    {
        let mut pipe = allocator.alloc_pipe::<Control, InOut>(0, &first(packet), None)?;
        let set_address = setup(0, 5, ADDRESS.into(), 0, 0);
        pipe.control_out(&set_address, &[]).await?;
    }
    pause(10).await;
    let mut pipe = allocator.alloc_pipe::<Control, InOut>(ADDRESS, &first(packet), None)?;
    let mut about = [0; 18];
    let ask = setup(0x80, 6, 0x100, 0, 18);
    if pipe.control_in(&ask, &mut about).await? < 18 {
        return Err(Fault::Usb);
    }
    let mut all = [0; LONGEST];
    let ask = setup(0x80, 6, 0x200, 0, LONGEST as u16);
    let got = pipe.control_in(&ask, &mut all).await?;
    let all = all.get(..got).ok_or(Fault::Usb)?;
    let (mut kind, configuration, interface, ways) = read(all).ok_or(Fault::Other)?;
    if about[8..10] == FTDI {
        kind = Kind::Ftdi;
    }
    // Its number is in letters of two bytes, behind two that say what it is.
    let mut number = ([0; NUMBER], 0);
    if about[16] != 0 {
        let mut text = [0; 2 + 2 * NUMBER];
        let ask = setup(
            0x80,
            6,
            0x300 | u16::from(about[16]),
            0x409,
            text.len() as u16,
        );
        // One without can still be used.
        if let Ok(got) = pipe.control_in(&ask, &mut text).await {
            let letters = text[..got.min(text.len())]
                .as_chunks::<2>()
                .0
                .iter()
                .skip(1);
            for (to, letter) in number.0.iter_mut().zip(letters) {
                *to = if letter[1] == 0 && letter[0].is_ascii_graphic() {
                    letter[0]
                } else {
                    b'?'
                };
                number.1 += 1;
            }
        }
    }
    let configure = setup(0, 9, configuration.into(), 0, 0);
    pipe.control_out(&configure, &[]).await?;
    Ok(Device {
        pipe,
        kind,
        interface,
        ways,
        number,
    })
}

/// Where bytes come from, and where they go.
pub type Ways<'d, A> = (
    <A as UsbHostAllocator<'d>>::Pipe<Bulk, In>,
    <A as UsbHostAllocator<'d>>::Pipe<Bulk, Out>,
);

impl<P: UsbPipe<Control, InOut>> Device<P> {
    /// Its serial number.
    pub fn number(&self) -> &str {
        let (letters, len) = &self.number;
        core::str::from_utf8(&letters[..*len]).unwrap_or("")
    }

    /// The ways to it.
    pub fn ways<'d, A: UsbHostAllocator<'d>>(&self, allocator: &A) -> Result<Ways<'d, A>, Fault> {
        let [from, to] = &self.ways;
        Ok((
            allocator.alloc_pipe(ADDRESS, from, None)?,
            allocator.alloc_pipe(ADDRESS, to, None)?,
        ))
    }

    async fn tell(&mut self, kind: u8, request: u8, value: u16, bytes: &[u8]) -> Result<(), Fault> {
        let head = setup(
            kind,
            request,
            value,
            self.interface.into(),
            bytes.len() as u16,
        );
        Ok(self.pipe.control_out(&head, bytes).await?)
    }

    /// Says that somebody is there who reads. How fast a serial port is does not matter on USB,
    /// but some take 1200 for a wish to be programmed.
    pub async fn open(&mut self) -> Result<(), Fault> {
        let [a, b, c, d] = 250_000u32.to_le_bytes();
        // One bit to stop, no parity, eight bits.
        self.tell(0x21, 0x20, 0, &[a, b, c, d, 0, 0, 8]).await?;
        self.tell(0x21, 0x22, 3, &[]).await
    }

    /// Has a chip of FTDI's speak so many bits a second, eight at a time.
    pub async fn speak(&mut self, fast: u32) -> Result<(), Fault> {
        let [low, high] = parts_of(fast).ok_or(Fault::Speed)?;
        // From the start, how fast, eight bits without parity, nobody holds anybody up, somebody is there, and what came
        // is to be passed on after 4 ms.
        let all = [
            (0, 0, 0),
            (3, low, high),
            (4, 8, 0),
            (2, 0, 0),
            (1, 0x0303, 0),
            (9, 4, 0),
        ];
        for (request, value, index) in all {
            let head = setup(0x40, request, value, index, 0);
            self.pipe.control_out(&head, &[]).await?;
        }
        Ok(())
    }

    /// Has an adapter go on the bus, at so many bits a second.
    pub async fn go_on(&mut self, rate: u32) -> Result<(), Fault> {
        // Numbers are to be as they are here.
        self.tell(0x41, 0, 1, &0xbeefu32.to_le_bytes()).await?;
        let mut said = [0; 40];
        let ask = setup(0xc1, 4, 0, self.interface.into(), 40);
        if self.pipe.control_in(&ask, &mut said).await? < 40 {
            return Err(Fault::Usb);
        }
        let of = |i: usize| {
            let at = &said[4 * i..4 * i + 4];
            u32::from_le_bytes([at[0], at[1], at[2], at[3]])
        };
        let timing = timing(core::array::from_fn(|i| of(i + 1)), rate).ok_or(Fault::Speed)?;
        // Off first, in case it was on. Klipper's take no notice of either.
        self.tell(0x41, 2, 0, &[0; 8]).await?;
        let mut bytes = [0; 20];
        for (to, part) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(timing) {
            *to = part.to_le_bytes();
        }
        self.tell(0x41, 1, 0, &bytes).await?;
        self.tell(0x41, 2, 0, &[1, 0, 0, 0, 0, 0, 0, 0]).await
    }
}

/// By what a chip of FTDI's divides its clock of 3 MHz to go so fast: whole parts, and above bit 14 which eighths.
fn parts_of(fast: u32) -> Option<[u16; 2]> {
    let eighths = (24_000_000 + fast / 2).checked_div(fast)?;
    let which = [0, 3, 2, 4, 1, 5, 6, 7][(eighths % 8) as usize];
    let parts = match eighths >> 3 | which << 14 {
        1 => 0,
        0x4001 => 1,
        parts => parts,
    };
    let is_so = (8..1 << 17).contains(&eighths);
    is_so.then_some([parts as u16, (parts >> 16) as u16])
}

/// How long the parts of a bit are, in what an adapter counts by: before it is looked at in two,
/// after that, how far that may be moved, and how many ticks of its clock one of those is. What it
/// can do: its clock, the least and the most before it is looked at, the same after, how far that
/// can be moved, and the least and the most of its ticks and in which steps.
fn timing(
    [clock, min1, max1, min2, max2, jump, least, most, step]: [u32; 9],
    rate: u32,
) -> Option<[u32; 5]> {
    // Looked at after 7/8 of a bit, as Klipper and everybody else on a bus do it.
    let mut best = None;
    let mut ticks = least.max(1);
    while ticks <= most.min(1024) {
        let whole = rate.checked_mul(ticks)?;
        if whole > 0 && clock.is_multiple_of(whole) {
            let parts = clock / whole;
            if (8..=25).contains(&parts) {
                let after = (parts / 8).clamp(min2, max2);
                let before = parts.saturating_sub(1 + after);
                if (min1..=max1).contains(&before) && before >= 2 {
                    let off = (8 * (1 + before)).abs_diff(7 * parts) * 1000 / parts;
                    if best.is_none_or(|(least, _)| off < least) {
                        let first = before / 2;
                        let jump = jump.min(after);
                        best = Some((off, [first, before - first, after, jump, ticks]));
                    }
                }
            }
        }
        ticks += step.max(1);
    }
    best.map(|(_, timing)| timing)
}

/// A frame for the bus, as an adapter takes it: one a packet.
pub fn frame(id: u16, data: &[u8; 8], len: u8) -> [u8; FRAME] {
    let mut out = [0; FRAME];
    // What it says when it is sent begins with the same, and one that came does not.
    out[4..6].copy_from_slice(&id.to_le_bytes());
    out[8] = len.min(8);
    out[12..].copy_from_slice(data);
    out
}

/// A frame that came over the bus: from whom, its bytes, and how many there are. `None` if it is
/// none that boards here send: one of these that has gone out, or that says that something is
/// wrong.
pub fn heard(bytes: &[u8]) -> Option<(u16, [u8; 8], u8)> {
    let bytes: &[u8; FRAME] = bytes.get(..FRAME)?.try_into().ok()?;
    let word =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (id, len) = (word(4), bytes[8]);
    if word(0) != u32::MAX || id > 0x7ff || len > 8 {
        return None;
    }
    let mut data = [0; 8];
    data.copy_from_slice(&bytes[12..]);
    Some((id as u16, data, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_get_a_timing_that_they_can_do() {
        // Clocks of those that there are: Klipper's says 48 MHz, a CANable has that, others 80.
        for (clock, max1, max2) in [
            (48_000_000, 16, 8),
            (80_000_000, 256, 128),
            (170_000_000, 256, 128),
        ] {
            for rate in [1_000_000, 500_000, 250_000] {
                let can = [clock, 1, max1, 1, max2, 4, 1, 1024, 1];
                let Some([a, b, after, jump, ticks]) = timing(can, rate) else {
                    panic!("{clock} {rate}");
                };
                let parts = 1 + a + b + after;
                assert_eq!(clock / ticks / parts, rate);
                let at = f64::from(1 + a + b) / f64::from(parts);
                assert!((0.8..=0.9).contains(&at), "{clock} {rate}: at {at}");
                assert!(jump <= after && a + b <= max1);
            }
        }
        assert_eq!(
            timing([48_000_000, 1, 16, 1, 8, 4, 1, 1024, 1], 333_333),
            None
        );
    }

    #[test]
    fn a_chip_of_ftdis_is_told_how_fast_as_by_linux() {
        // drivers/usb/serial/ftdi_sio.c, `ftdi_232bm_baud_to_divisor`.
        for (fast, parts) in [
            (9600, [0x4138, 0]),
            (57_600, [0xc034, 0]),
            (115_200, [0x001a, 0]),
            (250_000, [0x000c, 0]),
            (230_400, [0x000d, 0]),
            (921_600, [0x8003, 0]),
            (2_000_000, [0x0001, 0]),
            (3_000_000, [0, 0]),
            (134_400, [0x0016, 1]),
        ] {
            assert_eq!(parts_of(fast), Some(parts), "{fast}");
        }
        assert_eq!((parts_of(0), parts_of(100)), (None, None));
    }

    #[test]
    fn frames_are_what_they_were() {
        let data = *b"sync 123";
        let mut there = frame(0x100, &data, 5);
        // Its own comes back when it is sent, and is none that somebody else said.
        assert_eq!(heard(&there), None);
        there[..4].fill(0xff);
        assert_eq!(heard(&there), Some((0x100, data, 5)));
        assert_eq!(heard(&there[..19]), None);
        there[7] = 0x20;
        assert_eq!(heard(&there), None, "the bus is off");
    }

    #[test]
    fn what_is_neither_is_not_taken_for_one() {
        assert!(read(&[]).is_none());
        // A webcam's first part, and one that says that it is longer than it is.
        assert!(read(&[9, 2, 60, 0, 2, 1, 0, 0x80, 50, 9, 4, 0, 0, 1, 14, 1, 0, 0]).is_none());
        assert!(read(&[9, 2, 60, 0, 1, 1, 0, 0x80, 50, 9, 4, 0]).is_none());
    }
}
