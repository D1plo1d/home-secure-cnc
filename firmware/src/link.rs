// SPDX-License-Identifier: AGPL-3.0-or-later

//! Between the two cores. The core with the network leaves commands and bytes of
//! the job here; the core with the motors picks them up between two buffers and
//! leaves how it stands. Nobody holds the lock for longer than a short copy, so
//! neither core ever waits long for the other.

use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use esp_hal::time::{Duration, Instant};
use hs_cnc::{Command, Refusal, Settings, Status};
use hs_shop::Drive;

/// The most bytes of a job handed over at once.
pub const PIECE: usize = 2048;

/// How long a command may take to be answered. The motion looks every
/// millisecond, so only a core that has stopped takes this long; the watchdog
/// then restarts the chip.
const ANSWER: Duration = Duration::from_millis(20);

struct Post {
    command: Option<Command>,
    /// The machine that it is to be from now on.
    settings: Option<Settings>,
    answer: Option<Result<(), Refusal>>,
    status: Option<Status>,
    wants: Option<(u32, usize)>,
    piece: [u8; PIECE],
    /// Where in the job the piece is, and how long.
    ready: Option<(u32, usize)>,
    /// Whether the core with the network has been here since last asked.
    alive: bool,
}

/// The place where the cores leave things for each other.
pub struct Link(Mutex<CriticalSectionRawMutex, RefCell<Post>>);

impl Link {
    pub const fn new() -> Self {
        Self(Mutex::new(RefCell::new(Post {
            command: None,
            settings: None,
            answer: None,
            status: None,
            wants: None,
            piece: [0; PIECE],
            ready: None,
            alive: false,
        })))
    }

    fn with<R>(&self, f: impl FnOnce(&mut Post) -> R) -> R {
        self.0.lock(|post| f(&mut post.borrow_mut()))
    }

    // For the core with the motors.

    /// The command waiting, if any.
    pub fn command(&self) -> Option<Command> {
        self.with(|post| post.command.take())
    }

    /// The machine that it is to be from now on, if that has changed.
    pub fn settings(&self) -> Option<Settings> {
        self.with(|post| post.settings.take())
    }

    /// Answers a command, with how things stand after it.
    pub fn answer(&self, answer: Result<(), Refusal>, status: Status) {
        self.with(|post| {
            post.status = Some(status);
            post.answer = Some(answer);
        });
    }

    /// Takes the piece of the job waiting, if any, into `out`: where it is, and
    /// how long.
    pub fn piece(&self, out: &mut [u8; PIECE]) -> Option<(u32, usize)> {
        self.with(|post| {
            let (at, len) = post.ready.take()?;
            out[..len].copy_from_slice(&post.piece[..len]);
            Some((at, len))
        })
    }

    /// Whether the core with the network has looked in since this was last asked.
    pub fn is_other_alive(&self) -> bool {
        self.with(|post| core::mem::take(&mut post.alive))
    }

    /// Says how things stand, and which bytes of the job are wanted.
    pub fn say(&self, status: Status, wants: Option<(u32, usize)>) {
        self.with(|post| {
            post.status = Some(status);
            post.wants = wants;
        });
    }
}

/// The machine, as the core with the network sees it.
pub struct Remote {
    link: &'static Link,
    /// How it stood last.
    status: Status,
}

impl Remote {
    /// `None` until the other core has said how it stands.
    pub fn new(link: &'static Link) -> Option<Self> {
        let status = link.with(|post| post.status)?;
        Some(Self { link, status })
    }

    /// Looks how it stands now, and shows that this core is alive.
    pub fn look(&mut self) {
        let status = self.link.with(|post| {
            post.alive = true;
            post.status
        });
        if let Some(status) = status {
            self.status = status;
        }
    }

    /// Waits for the other core to answer.
    fn answer(&mut self, longest: Duration) -> Option<Result<(), Refusal>> {
        let asked = Instant::now();
        while asked.elapsed() < longest {
            if let Some(answer) = self.link.with(|post| post.answer.take()) {
                self.look();
                return Some(answer);
            }
            core::hint::spin_loop();
        }
        None
    }
}

impl Drive for Remote {
    fn status(&self) -> Status {
        self.status
    }

    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.link.with(|post| {
            post.answer = None;
            post.command = Some(command);
            // Bytes of a job before this are of no use to the next.
            if matches!(command, Command::Start(_)) {
                post.ready = None;
                post.wants = None;
            }
        });
        let answer = self.answer(ANSWER);
        self.link.with(|post| post.command = None);
        answer.unwrap_or(Err(Refusal::Busy))
    }

    fn set_up(&mut self, settings: &Settings) -> bool {
        self.link.with(|post| {
            post.answer = None;
            post.settings = Some(*settings);
        });
        // Putting a controller together takes longer than a command.
        let answer = self.answer(ANSWER * 4);
        self.link.with(|post| post.settings = None);
        answer == Some(Ok(()))
    }

    fn wants(&self) -> Option<(u32, usize)> {
        self.link.with(|post| match post.ready {
            Some(_) => None,
            None => post.wants.map(|(at, room)| (at, room.min(PIECE))),
        })
    }

    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.link.with(|post| {
            let len = bytes.len().min(PIECE);
            post.piece[..len].copy_from_slice(&bytes[..len]);
            post.ready = Some((at, len));
            // Until the other core has taken it and says what it wants next.
            post.wants = None;
            len
        })
    }
}
