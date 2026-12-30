// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Palette 2, as far as a port sees it: an FT230X, by what such a chip says of itself.

use std::cell::RefCell;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use embassy_usb_driver::EndpointInfo;
use embassy_usb_driver::host::pipe::{Control, Direction, InOut, IsControl, IsIn, IsOut, Type};
use embassy_usb_driver::host::{
    HostError, PipeError, SplitInfo, TimeoutConfig, UsbHostAllocator, UsbPipe,
};
use hs_usb::{ABOUT, Device, Kind, PACKET, greet};

const DEVICE: [u8; 18] = [
    18, 1, 0, 2, 0, 0, 0, 8, 0x03, 0x04, 0x15, 0x60, 0, 0x10, 1, 2, 3, 1,
];
const CONFIGURATION: [u8; 32] = [
    9, 2, 32, 0, 1, 1, 0, 0x80, 45, 9, 4, 0, 0, 2, 0xff, 0xff, 0xff, 2, 7, 5, 0x81, 2, 64, 0, 0, 7,
    5, 0x02, 2, 64, 0, 0,
];

/// What it was told: each request without bytes, and what went to the serial port.
#[derive(Default)]
struct Told {
    requests: Vec<[u8; 6]>,
    bytes: Vec<u8>,
}

#[derive(Clone, Default)]
struct Port(Rc<RefCell<Told>>);

struct Pipe<T, D>(Port, PhantomData<(T, D)>);

impl UsbHostAllocator<'static> for Port {
    type Pipe<T: Type, D: Direction> = Pipe<T, D>;

    fn alloc_pipe<T: Type, D: Direction>(
        &self,
        _: u8,
        _: &EndpointInfo,
        _: Option<SplitInfo>,
    ) -> Result<Pipe<T, D>, HostError> {
        Ok(Pipe(self.clone(), PhantomData))
    }
}

impl<T: Type, D: Direction> UsbPipe<T, D> for Pipe<T, D> {
    async fn control_in(&mut self, setup: &[u8; 8], buf: &mut [u8]) -> Result<usize, PipeError>
    where
        T: IsControl,
        D: IsIn,
    {
        let number: Vec<u8> = [8, 3].into_iter().chain(*b"M\0P\x002\0").collect();
        let says: &[u8] = match setup[..4] {
            [0x80, 6, 0, 1] => &DEVICE,
            [0x80, 6, 0, 2] => &CONFIGURATION,
            [0x80, 6, 3, 3] => &number,
            _ => return Err(PipeError::Stall),
        };
        let len = says
            .len()
            .min(buf.len())
            .min(u16::from_le_bytes([setup[6], setup[7]]).into());
        buf[..len].copy_from_slice(&says[..len]);
        Ok(len)
    }

    async fn control_out(&mut self, setup: &[u8; 8], buf: &[u8]) -> Result<(), PipeError>
    where
        T: IsControl,
        D: IsOut,
    {
        assert_eq!((&setup[6..], buf.len()), (&[0, 0][..], 0));
        let mut told = self.0.0.borrow_mut();
        told.requests.push(setup[..6].try_into().unwrap());
        Ok(())
    }

    async fn request_in(&mut self, buf: &mut [u8]) -> Result<usize, PipeError>
    where
        D: IsIn,
    {
        buf[..5].copy_from_slice(b"\x01\x60O99");
        Ok(5)
    }

    async fn request_out(&mut self, buf: &[u8], _: bool) -> Result<(), PipeError>
    where
        D: IsOut,
    {
        self.0.0.borrow_mut().bytes.extend(buf);
        Ok(())
    }

    fn set_timeout(&mut self, _: TimeoutConfig)
    where
        T: IsControl,
    {
    }

    fn reset_data_toggle(&mut self) {}
}

/// Nothing here ever waits.
fn now<T>(work: impl Future<Output = T>) -> T {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("it waits"),
    }
}

#[test]
fn a_palette_is_a_serial_port_of_ftdis() {
    let port = Port::default();
    let mut device: Device<Pipe<Control, InOut>> =
        now(greet(&port, async |_| ())).expect("it is one");
    assert_eq!((device.kind, device.number()), (Kind::Ftdi, "MP2"));
    port.0.borrow_mut().requests.clear();
    now(device.speak(115_200)).unwrap();
    // As Linux has it: from the start, 115200, eight bits, nobody holds anybody up, somebody is there, at once.
    assert_eq!(
        port.0.borrow().requests,
        [
            [0x40, 0, 0, 0, 0, 0],
            [0x40, 3, 0x1a, 0, 0, 0],
            [0x40, 4, 8, 0, 0, 0],
            [0x40, 2, 0, 0, 0, 0],
            [0x40, 1, 3, 3, 0, 0],
            [0x40, 9, 4, 0, 0, 0],
        ]
    );
    let (mut from, mut to) = device.ways(&port).unwrap();
    now(to.request_out(b"O50\n", false)).unwrap();
    assert_eq!(port.0.borrow().bytes, b"O50\n");
    let mut packet = [0; PACKET];
    let len = now(from.request_in(&mut packet)).unwrap();
    assert_eq!(&packet[ABOUT..len], b"O99");
}
