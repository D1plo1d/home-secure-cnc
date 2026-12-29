// SPDX-License-Identifier: AGPL-3.0-or-later

//! Beside Klipper's own code of what a board is on USB, with a port that is not there
//! (`tools/own-board/usb.c`). `OWN_BOARD` says where that is, and without it there is nothing to
//! do here.

use std::cell::RefCell;
use std::future::Future;
use std::io::{Read, Write};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::pin::pin;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use embassy_usb_driver::EndpointInfo;
use embassy_usb_driver::host::pipe::{Control, Direction, InOut, IsControl, IsIn, IsOut, Type};
use embassy_usb_driver::host::{
    HostError, PipeError, SplitInfo, TimeoutConfig, UsbHostAllocator, UsbPipe,
};
use hs_usb::{Device, Kind, PACKET, frame, greet, heard};

struct Wire {
    process: Child,
    to: ChildStdin,
    from: ChildStdout,
}

impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The port, of which there is one.
#[derive(Clone)]
struct Port(Rc<RefCell<Wire>>);

struct Pipe<T, D> {
    port: Port,
    address: u8,
    packet: usize,
    is: PhantomData<(T, D)>,
}

impl Port {
    fn new(name: &str) -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("OWN_BOARD")?).join(name);
        let mut process = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("tools/own-board/build.sh has been run");
        Some(Self(Rc::new(RefCell::new(Wire {
            to: process.stdin.take().unwrap(),
            from: process.stdout.take().unwrap(),
            process,
        }))))
    }
}

impl UsbHostAllocator<'static> for Port {
    type Pipe<T: Type, D: Direction> = Pipe<T, D>;

    fn alloc_pipe<T: Type, D: Direction>(
        &self,
        address: u8,
        endpoint: &EndpointInfo,
        _: Option<SplitInfo>,
    ) -> Result<Pipe<T, D>, HostError> {
        Ok(Pipe {
            port: self.clone(),
            address,
            packet: endpoint.max_packet_size.into(),
            is: PhantomData,
        })
    }
}

impl<T, D> Pipe<T, D> {
    /// One packet, and what comes back. It is tried again for as long as the other says so.
    fn packet(&self, way: u8, bytes: &[u8]) -> Result<Vec<u8>, PipeError> {
        assert!(way == b'S' || bytes.len() <= self.packet);
        let mut wire = self.port.0.borrow_mut();
        for _ in 0..20 {
            let head = [way, self.address, bytes.len() as u8];
            wire.to.write_all(&head).unwrap();
            wire.to.write_all(bytes).unwrap();
            wire.to.flush().unwrap();
            let mut how = [0];
            wire.from.read_exact(&mut how).unwrap();
            match how[0] {
                0xff => continue,
                0xfe => return Err(PipeError::Stall),
                0xfd => break,
                len => {
                    let mut back = vec![0; len.into()];
                    wire.from.read_exact(&mut back).unwrap();
                    return Ok(back);
                }
            }
        }
        Err(PipeError::Timeout)
    }

    fn comes(&self, way: u8, out: &mut [u8]) -> Result<usize, PipeError> {
        let mut len = 0;
        while len < out.len() {
            let packet = self.packet(way, &[])?;
            // It is not to send longer ones than it says.
            assert!(packet.len() <= self.packet, "{}", packet.len());
            let room = out.get_mut(len..len + packet.len());
            room.ok_or(PipeError::BufferOverflow)?
                .copy_from_slice(&packet);
            len += packet.len();
            if packet.len() < self.packet {
                break;
            }
        }
        Ok(len)
    }
}

impl<T: Type, D: Direction> UsbPipe<T, D> for Pipe<T, D> {
    async fn control_in(&mut self, setup: &[u8; 8], buf: &mut [u8]) -> Result<usize, PipeError>
    where
        T: IsControl,
        D: IsIn,
    {
        self.packet(b'S', setup)?;
        let len = self.comes(b'I', buf)?;
        self.packet(b'O', &[])?;
        Ok(len)
    }

    async fn control_out(&mut self, setup: &[u8; 8], buf: &[u8]) -> Result<(), PipeError>
    where
        T: IsControl,
        D: IsOut,
    {
        self.packet(b'S', setup)?;
        for bytes in buf.chunks(self.packet) {
            self.packet(b'O', bytes)?;
        }
        assert_eq!(self.packet(b'I', &[])?, []);
        Ok(())
    }

    async fn request_in(&mut self, buf: &mut [u8]) -> Result<usize, PipeError>
    where
        D: IsIn,
    {
        self.comes(b'i', buf)
    }

    async fn request_out(&mut self, buf: &[u8], _: bool) -> Result<(), PipeError>
    where
        D: IsOut,
    {
        for bytes in buf.chunks(self.packet) {
            self.packet(b'o', bytes)?;
        }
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

fn greeted(name: &str) -> Option<(Port, Device<Pipe<Control, InOut>>)> {
    let port = Port::new(name)?;
    let device = now(greet(&port, async |_| ())).expect("it is one");
    // As `/dev/serial/by-id` has it on a computer.
    assert_eq!(device.number(), "30FFD4054E42383516095157");
    Some((port, device))
}

#[test]
fn a_board_is_a_serial_port() {
    let Some((port, mut device)) = greeted("usb-port") else {
        return;
    };
    assert_eq!(device.kind, Kind::Serial);
    now(device.open()).unwrap();
    let (mut from, mut to) = device.ways(&port).unwrap();
    for len in [1, 5, 19, 63, 64, 40] {
        let bytes: Vec<u8> = (0..len).map(|i| i as u8 ^ 0x5a).collect();
        now(to.request_out(&bytes, false)).unwrap();
        // It says back what it has heard, in as many packets as it likes.
        let mut back: Vec<u8> = Vec::new();
        while back.len() < bytes.len() {
            let mut packet = [0; PACKET];
            let len = now(from.request_in(&mut packet)).unwrap();
            assert!(len > 0);
            back.extend(&packet[..len]);
        }
        assert_eq!(back, bytes);
    }
}

#[test]
fn a_board_is_a_bridge_to_the_others() {
    let Some((port, mut device)) = greeted("usb-bridge") else {
        return;
    };
    assert_eq!(device.kind, Kind::Can);
    for rate in [1_000_000, 500_000] {
        now(device.go_on(rate)).unwrap();
    }
    let (mut from, mut to) = device.ways(&port).unwrap();
    // The number that all listen to, and that of a board.
    for (id, data, len) in [(0x3f0, *b"\0\0\0\0\0\0\0\0", 1), (0x102, *b"12345678", 8)] {
        now(to.request_out(&frame(id, &data, len), false)).unwrap();
        let mut said = Vec::new();
        for _ in 0..4 {
            let mut packet = [0; PACKET];
            match now(from.request_in(&mut packet)) {
                // That it has gone out comes back as well.
                Ok(len) => said.extend(heard(&packet[..len])),
                Err(PipeError::Timeout) => break,
                Err(other) => panic!("{other:?}"),
            }
        }
        let mut wanted = data;
        wanted[..usize::from(len)].reverse();
        assert_eq!(said, [(id + 1, wanted, len)]);
    }
}
