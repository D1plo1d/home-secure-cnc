// SPDX-License-Identifier: AGPL-3.0-or-later

//! [`Wires`] on a computer, for the simulator and the tests. A thread connects and reads, and
//! another one writes.

extern crate std;

use std::format;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::string::String;
use std::sync::Arc;
use std::sync::mpsc::{
    Receiver, Sender, SyncSender, TryRecvError, TrySendError, channel, sync_channel,
};
use std::thread;
use std::time::Duration;
use std::vec::Vec;

use crate::{News, WIRES, Way, Wires};

/// How many pieces wait to go out.
const WAITING: usize = 4;

struct Socket {
    news: Receiver<News>,
    /// `None` says that that was all.
    out: SyncSender<Option<Vec<u8>>>,
}

/// The connections of one printer.
#[derive(Default)]
pub struct Sockets {
    all: [Option<Socket>; WIRES],
    waits: [Option<Option<Vec<u8>>>; WIRES],
    /// Who is at the other end of the USB cable here.
    cable: String,
    /// Where something listens that has another port there.
    ports: Vec<(u16, u16)>,
    /// What waits at which port. Several connections share one.
    waiting: Vec<(u16, Arc<TcpListener>)>,
}

fn run(to: &str, news: &Sender<News>, out: Receiver<Option<Vec<u8>>>) -> Option<()> {
    let to = to.to_socket_addrs().ok()?.next()?;
    let stream = TcpStream::connect_timeout(&to, Duration::from_secs(5)).ok()?;
    goes_on(stream, news, out)
}

/// Waits until somebody comes, or nobody wants that any more.
fn wait(at: &TcpListener, news: &Sender<News>, out: Receiver<Option<Vec<u8>>>) -> Option<()> {
    news.send(News::Listening([127, 0, 0, 1])).ok()?;
    loop {
        if let Ok((stream, _)) = at.accept() {
            stream.set_nonblocking(false).ok()?;
            return goes_on(stream, news, out);
        }
        if let Err(TryRecvError::Disconnected) = out.try_recv() {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn goes_on(
    mut stream: TcpStream,
    news: &Sender<News>,
    out: Receiver<Option<Vec<u8>>>,
) -> Option<()> {
    stream.set_nodelay(true).ok()?;
    news.send(News::Connected).ok()?;
    let mut writes = stream.try_clone().ok()?;
    thread::spawn(move || {
        while let Ok(piece) = out.recv() {
            let done = match piece {
                Some(bytes) => writes.write_all(&bytes),
                None => writes.shutdown(Shutdown::Write),
            };
            if done.is_err() {
                return;
            }
        }
        // Given up.
        let _ = writes.shutdown(Shutdown::Both);
    });
    let mut buffer = [0; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(len) => news.send(News::Data(buffer[..len].into())).ok()?,
        }
    }
}

impl Sockets {
    /// With that at the other end of the USB cable, and something else listening at some ports.
    pub fn new(cable: &str, ports: &[(u16, u16)]) -> Self {
        Self {
            cable: cable.into(),
            ports: ports.into(),
            ..Self::default()
        }
    }

    /// Tries what found no room.
    fn again(&mut self, wire: usize) {
        if let Some(socket) = &self.all[wire]
            && let Some(piece) = self.waits[wire].take()
            && let Err(TrySendError::Full(piece)) = socket.out.try_send(piece)
        {
            self.waits[wire] = Some(piece);
        }
    }
}

impl Wires for Sockets {
    fn open(&mut self, wire: usize, way: Way, host: &str, port: u16) {
        self.drop(wire);
        let host = match way {
            Way::Cable => &self.cable,
            Way::Network => host,
        };
        let other = self.ports.iter().find(|(from, _)| *from == port);
        let to = format!("{host}:{}", other.map_or(port, |(_, to)| *to));
        let (tell, news) = channel();
        let (out, takes) = sync_channel(WAITING);
        thread::spawn(move || {
            run(&to, &tell, takes);
            let _ = tell.send(News::Closed);
        });
        self.all[wire] = Some(Socket { news, out });
    }

    fn listen(&mut self, wire: usize, port: u16) {
        self.drop(wire);
        let other = self.ports.iter().find(|(from, _)| *from == port);
        let port = other.map_or(port, |(_, to)| *to);
        let known = self.waiting.iter().find(|(of, _)| *of == port);
        let at = known.map(|(_, at)| at.clone()).or_else(|| {
            let at = TcpListener::bind(("127.0.0.1", port)).ok()?;
            at.set_nonblocking(true).ok()?;
            let at = Arc::new(at);
            self.waiting.push((port, at.clone()));
            Some(at)
        });
        let (tell, news) = channel();
        let (out, takes) = sync_channel(WAITING);
        thread::spawn(move || {
            if let Some(at) = at {
                wait(&at, &tell, takes);
            }
            let _ = tell.send(News::Closed);
        });
        self.all[wire] = Some(Socket { news, out });
    }

    fn has_room(&self, wire: usize) -> bool {
        self.all[wire].is_some() && self.waits[wire].is_none()
    }

    fn send(&mut self, wire: usize, bytes: Vec<u8>) -> bool {
        self.again(wire);
        if !self.has_room(wire) {
            return false;
        }
        self.waits[wire] = Some(Some(bytes));
        self.again(wire);
        true
    }

    fn end(&mut self, wire: usize) -> bool {
        self.again(wire);
        if !self.has_room(wire) {
            return false;
        }
        self.waits[wire] = Some(None);
        self.again(wire);
        true
    }

    fn drop(&mut self, wire: usize) {
        (self.all[wire], self.waits[wire]) = (None, None);
    }

    fn news(&mut self, wire: usize) -> Option<News> {
        self.again(wire);
        let news = self.all[wire].as_ref()?.news.try_recv().ok()?;
        if news == News::Closed {
            self.drop(wire);
        }
        Some(news)
    }
}
