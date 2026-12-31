// SPDX-License-Identifier: AGPL-3.0-or-later

//! Between the two cores. The core with the network leaves commands and bytes of
//! the job here; the core with the motors picks them up between two buffers and
//! leaves how it stands. Nobody holds the lock for longer than a short copy, so
//! neither core ever waits long for the other.
//!
//! The next [`HOLDS`] bytes of the job are here, so that the print goes on as it should
//! while the core with the network does something else for a while: pictures, a browser that
//! connects, a card that is slow (`tools/motion-sim/tests/stalls.rs`).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use esp_hal::peripherals::USB_HS;
use esp_hal::time::{Duration, Instant};
use hs_boards::{BOARDS, Boards, Front, Print, Program, Salt, Stroke, Tag, Wiring, Words};
use hs_cnc::{
    Ahead, Answer, Ask, Bed, Colour, Command, MEASURED, Order, Place, Refusal, Settings, Shaken,
    Status,
};
use hs_shop::Drive;

/// The most bytes of a job handed over at once.
pub const PIECE: usize = 2048;

/// How much of the job waits here. Five seconds of 1500 lines each, and minutes of most jobs.
pub const HOLDS: usize = 256 * 1024;

/// Room for what one of the printer's own boards understands. Klipper's are some five kilobytes.
const LIST: usize = 16 * 1024;
/// The same for all of them.
pub const LISTS: usize = LIST * BOARDS;

/// How long a command may take to be answered. The motion looks every
/// millisecond, so only a core that has stopped takes this long; the watchdog
/// then restarts the chip.
const ANSWER: Duration = Duration::from_millis(20);

struct Post {
    command: Option<Command>,
    /// The machine that it is to be from now on, and whether that is news. It is in external RAM
    /// and stays this core's.
    settings: Option<Box<Settings>>,
    is_other: bool,
    /// The boards that it has of its own then, for the other core to have until there are others.
    /// Those come back here: only this core gives memory back.
    boards: Option<Box<Boards>>,
    were: Option<Box<Boards>>,
    /// Where in its job it is to go on, or if there is a temperature only to take its nozzle
    /// off that, if it is that hot.
    back_to: Option<(Place, Option<f32>)>,
    /// Where the job could go on from now: `hs_cnc::Controller::place`.
    place: Option<Place>,
    answer: Option<Result<(), Refusal>>,
    status: Option<Status>,
    job: Ahead<'static>,
    /// What the controller has to know of a macro, and what it is told.
    ask: Option<Ask>,
    told: Option<Told>,
    /// What each of its boards understands, in its own words, as far as it has come.
    lists: &'static mut [u8],
    /// How high its bed is where it was measured, which of those of `Controller::bed_measured` that is, and where: or
    /// for the core with the motors what it was like, with [`Self::back_to`].
    heights: &'static mut [f32],
    bed: Option<(u16, Bed)>,
    listed: [usize; BOARDS],
    reading: [Reading; BOARDS],
    /// What each is told because of that, or what it was told before, which comes back.
    programs: [Option<Box<Program>>; BOARDS],
    /// What the lights in a chain are told next, how many of these there are, and which lights
    /// there are if that has changed.
    colours: [Colour; COLOURS],
    told_colours: usize,
    chain: Option<u16>,
    /// In which order each of those wants its colours.
    orders: Vec<Order>,
    /// What an accelerometer has measured, with room for [`SHAKES`] if there is one, and whether
    /// some of it had none. That room is the other core's to give and to take.
    shaken: Vec<Shaken>,
    skips: bool,
    /// Which firmware of one of its boards is to be made out, if that asks, and what came of another:
    /// `hs_boards::Boards::wants`. And what a coil has said: `hs_boards::Boards::coil`.
    salt: Option<Salt>,
    print: Option<(Salt, Option<Print>)>,
    coil: Option<Vec<i32>>,
    /// What the tag of the spool says that is in front of its reader, and how much of which is gone, to be written on it.
    tag: Option<Tag>,
    tag_used: Option<([u8; 8], f32)>,
    /// What its mainboard has at its front, what that is to draw, how often it had begun by then and whether there is to be
    /// light, and what is drawn, for this core to forget.
    front: Option<Front>,
    draw: Option<(Vec<Stroke>, u32, bool)>,
    drawn: Vec<Stroke>,
    /// Whether the core with the network has been here since last asked.
    alive: bool,
    /// The USB port, once it is known that a board of the printer's own is on it.
    port: Option<USB_HS<'static>>,
}

/// How far that is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// It comes, or there is none.
    Comes,
    /// It is all there.
    IsThere,
    /// It has been read, and the core with the motors does not know yet.
    IsRead,
}

/// How much of what an accelerometer measures waits here: more than a second of that. And what
/// says that it begins and ends always has room.
const SHAKES: usize = 4096;
const ENDS: usize = 4;

/// The most that lights are told at a time.
const COLOURS: usize = 16;

/// An `hs_cnc::Answer`, and to what.
struct Told {
    id: u32,
    /// This core's, and it stays here until there are others: the core with the motors has no
    /// business with the memory that is shared out.
    lines: Vec<u8>,
    /// Nothing if it cannot be worked out.
    is_last: Option<bool>,
    is_new: bool,
}

impl Post {
    /// What the bed was like, for the core with the motors.
    fn had_bed(&mut self, place: &Place, heights: &[f32]) {
        let known = place.mesh.map_or(0, |bed| bed.places());
        match heights.len() == known {
            true => self.heights[..known].copy_from_slice(heights),
            false => self.heights[..known].fill(f32::NAN),
        }
        self.bed = None;
    }
}

/// The place where the cores leave things for each other.
pub struct Link(Mutex<CriticalSectionRawMutex, RefCell<Post>>);

impl Link {
    pub const fn new() -> Self {
        Self(Mutex::new(RefCell::new(Post {
            command: None,
            settings: None,
            is_other: false,
            boards: None,
            were: None,
            back_to: None,
            place: None,
            answer: None,
            status: None,
            job: Ahead::none(),
            ask: None,
            told: None,
            lists: &mut [],
            heights: &mut [],
            bed: None,
            listed: [0; BOARDS],
            reading: [Reading::Comes; BOARDS],
            programs: [const { None }; BOARDS],
            colours: [const { Colour::NONE }; COLOURS],
            told_colours: 0,
            chain: None,
            orders: Vec::new(),
            shaken: Vec::new(),
            skips: false,
            salt: None,
            coil: None,
            tag: None,
            tag_used: None,
            front: None,
            draw: None,
            drawn: Vec::new(),
            print: None,
            alive: false,
            port: None,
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

    /// The USB port, if that is for the motors' core now.
    pub fn port(&self) -> Option<USB_HS<'static>> {
        self.with(|post| post.port.take())
    }

    /// The machine that it is to be from now on, if that has changed.
    pub fn settings(&self) -> Option<Box<Settings>> {
        self.with(|post| {
            let is_other = core::mem::take(&mut post.is_other);
            post.settings.take_if(|_| is_other)
        })
    }

    /// Gives them back: the core with the motors has no business with the memory that is shared
    /// out.
    pub fn settled(&self, settings: Box<Settings>) {
        let other = self.with(|post| post.settings.replace(settings));
        // There was none, as it was taken from there.
        core::mem::forget(other);
    }

    /// Hands over the boards that it has of its own from now on, if any, unless they are wired as
    /// those that there are. What was there before, or is not needed, goes back.
    pub fn boards(&self, now: &mut Option<Box<Boards>>) {
        self.with(|post| {
            post.were = post.boards.take();
            let wired =
                |boards: &Option<Box<Boards>>| boards.as_ref().map(|it| it.wiring().clone());
            if wired(now) != wired(&post.were) {
                core::mem::swap(now, &mut post.were);
            }
        });
    }

    /// Where in its job it is to go on, if somebody has said so, or what to get off. How high its bed was goes into
    /// `heights`.
    pub fn back_to(&self, heights: &mut [f32]) -> Option<(Place, Option<f32>)> {
        self.with(|post| {
            let back = post.back_to.take()?;
            let known = back.0.mesh.map_or(0, |bed| bed.places());
            for (to, height) in heights.iter_mut().zip(&post.heights[..known]) {
                *to = *height;
            }
            Some(back)
        })
    }

    /// Says how high its bed is where it was measured, unless that has been said.
    pub fn say_bed(&self, no: u16, bed: &Bed, heights: &[f32]) {
        self.with(|post| {
            if post.back_to.is_none() && post.bed.is_none_or(|(known, _)| known != no) {
                post.heights[..heights.len()].copy_from_slice(heights);
                post.bed = Some((no, *bed));
            }
        });
    }

    /// Says where its job could go on from.
    pub fn say_place(&self, place: Option<Place>) {
        self.with(|post| post.place = place);
    }

    /// Answers a command, with how things stand after it.
    pub fn answer(&self, answer: Result<(), Refusal>, status: Status) {
        self.with(|post| {
            post.status = Some(status);
            post.answer = Some(answer);
        });
    }

    /// Takes the next bytes of the job, which are at `at`, and says how many there were.
    pub fn piece(&self, at: u32, out: &mut [u8]) -> usize {
        self.with(|post| post.job.take(at, out))
    }

    /// Asks for what a macro comes to.
    pub fn ask(&self, ask: Ask) {
        self.with(|post| post.ask = Some(ask));
    }

    /// Hands over what it was told of that, once it was.
    pub fn answered(&self, id: u32, take: impl FnOnce(Answer<'_>)) {
        self.with(|post| {
            let told = post.told.as_mut();
            let Some(told) = told.filter(|told| told.is_new && told.id == id) else {
                return;
            };
            told.is_new = false;
            take(match told.is_last {
                Some(is_last) => Answer::Lines(&told.lines, is_last),
                None => Answer::Wrong,
            });
        });
    }

    /// Hands over a piece of what this board understands, which goes at `at`. Behind the last
    /// there is an empty one.
    pub fn list(&self, board: usize, at: u32, bytes: &[u8]) {
        self.with(|post| {
            let at = at as usize;
            post.reading[board] = match bytes.is_empty() {
                true => Reading::IsThere,
                false => Reading::Comes,
            };
            // Of more than there is room for the end is missing, and it makes no sense then.
            let list = &mut post.lists[board * LIST..][..LIST];
            if let Some(to) = list.get_mut(at..at + bytes.len()) {
                to.copy_from_slice(bytes);
                post.listed[board] = at + bytes.len();
            }
        });
    }

    /// Takes as much of what the lights are to be told as there is room for.
    pub fn say_colours(&self, mut next: impl FnMut() -> Option<Colour>) {
        self.with(|post| {
            while let Some(free) = post.colours.get_mut(post.told_colours) {
                let Some(colour) = next() else { return };
                *free = colour;
                post.told_colours += 1;
            }
        });
    }

    /// Hands over what that came to for each, once it is known: nothing if a board does not suit.
    /// What `take` gives back was there before.
    pub fn programs(
        &self,
        mut take: impl FnMut(usize, Option<Box<Program>>) -> Option<Box<Program>>,
    ) {
        self.with(|post| {
            for (i, reading) in post.reading.iter_mut().enumerate() {
                if *reading == Reading::IsRead {
                    *reading = Reading::Comes;
                    post.programs[i] = take(i, post.programs[i].take());
                }
            }
        });
    }

    /// Says for which salt the firmware of one of its boards is to be made out, and takes what came of that.
    pub fn say_salt(&self, salt: Option<Salt>) -> Option<(Salt, Option<Print>)> {
        self.with(|post| {
            post.salt = salt;
            post.print.take()
        })
    }

    /// Hands on what a tag says, and takes what is to be written on it.
    pub fn say_tag(&self, tag: Option<&Tag>) -> Option<([u8; 8], f32)> {
        self.with(|post| {
            if post.tag.as_ref() != tag {
                post.tag = tag.cloned();
            }
            post.tag_used.take()
        })
    }

    /// Hands on what is at the front, and takes what it is to draw. What it gives back is `drawn`.
    pub fn say_front(&self, front: Option<Front>) -> Option<(Vec<Stroke>, u32, bool)> {
        self.with(|post| {
            // The last of it has not been forgotten yet.
            let draw = post.draw.take_if(|_| post.drawn.capacity() == 0);
            post.front = front.map(|front| Front {
                is_done: front.is_done && draw.is_none() && post.draw.is_none(),
                ..front
            });
            draw
        })
    }

    /// See [`Self::say_front`].
    pub fn say_drawn(&self, drawn: Vec<Stroke>) {
        self.with(|post| post.drawn = drawn);
    }

    /// Hands on what a coil has said.
    pub fn say_coil(&self, samples: Vec<i32>) {
        self.with(|post| post.coil = Some(samples));
    }

    /// Takes what an accelerometer has measured: `measure` hands it on, and is told whether there is room for all that
    /// sensors keep themselves.
    pub fn shaken(&self, measure: impl FnOnce(bool, &mut dyn FnMut(Shaken)) -> bool) -> bool {
        self.with(|post| {
            let (shaken, skips) = (&mut post.shaken, &mut post.skips);
            let has_room = shaken.capacity() - shaken.len() > SHAKES / 4;
            measure(has_room, &mut |now| {
                let room = shaken.capacity() - shaken.len();
                let is_sample = matches!(now, Shaken::Sample(_));
                if room <= ENDS && is_sample || room == 0 {
                    *skips = true;
                    return;
                }
                if room > ENDS && core::mem::take(skips) {
                    shaken.push(Shaken::Skips);
                }
                shaken.push(now);
            })
        })
    }

    /// Which lights there are in a chain from now on.
    pub fn say_chain(&self, count: u16) {
        self.with(|post| (post.chain, post.told_colours) = (Some(count), 0));
    }

    /// Whether the core with the network has looked in since this was last asked.
    pub fn is_other_alive(&self) -> bool {
        self.with(|post| core::mem::take(&mut post.alive))
    }

    /// Says how things stand.
    pub fn say(&self, status: Status) {
        self.with(|post| post.status = Some(status));
    }
}

impl Link {
    // For the lights.

    /// Which there are, if that has changed.
    pub fn chain(&self) -> Option<(u16, Vec<Order>)> {
        self.with(|post| Some((post.chain.take()?, post.orders.clone())))
    }

    /// What they are told next.
    pub fn colour(&self) -> Option<Colour> {
        self.with(|post| {
            let first = *post.colours[..post.told_colours].first()?;
            post.colours.rotate_left(1);
            post.told_colours -= 1;
            Some(first)
        })
    }
}

/// Microseconds since the chip started, for both cores.
pub fn micros() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

/// The machine, as the core with the network sees it.
pub struct Remote {
    link: &'static Link,
    /// How it stood last.
    status: Status,
    /// What is wired to boards of its own.
    wiring: Arc<Wiring>,
    /// What one of them has not got.
    lacks: Option<String>,
    /// Room for what its accelerometer measures while the other core has the other.
    room: Vec<Shaken>,
    /// How high its bed is, for whoever wants to know.
    beds: RefCell<Vec<f32>>,
}

impl Remote {
    /// Whether a board of the printer's own is on the USB port, an adapter to them, or a Palette.
    pub fn needs_usb(&self) -> bool {
        self.wiring.needs_usb()
    }

    /// Hands the USB port to the core with the motors.
    pub fn give_usb(&self, port: USB_HS<'static>) {
        self.link.with(|post| post.port = Some(port));
    }

    /// With memory for what is ahead of the motion. Waits for the other core to say how it
    /// stands, which it does within a few milliseconds.
    /// `lists` is for what its boards understand: [`LISTS`]. `heights` is for how high its bed is: `hs_cnc::MEASURED`.
    pub fn new(
        link: &'static Link,
        memory: &'static mut [u8],
        lists: &'static mut [u8],
        heights: &'static mut [f32],
    ) -> Self {
        link.with(|post| {
            post.job = Ahead::new(memory);
            post.lists = lists;
            post.heights = heights;
        });
        let status = loop {
            if let Some(status) = link.with(|post| post.status) {
                break status;
            }
            core::hint::spin_loop();
        };
        Self {
            link,
            status,
            wiring: Arc::default(),
            lacks: None,
            room: Vec::new(),
            beds: RefCell::new(alloc::vec![0.0; MEASURED]),
        }
    }

    /// Reads what one of its boards understands, once that is there, and puts together what it is
    /// told. It takes this core some milliseconds.
    fn read_list(&mut self) {
        // What was there before goes once the lock is free again.
        drop(self.link.with(|post| post.were.take()));
        let packed = self.link.with(|post| {
            let i = post.reading.iter().position(|it| *it == Reading::IsThere)?;
            Some((i, post.lists[i * LIST..][..post.listed[i]].to_vec()))
        });
        let Some((i, packed)) = packed else { return };
        let Some(board) = self.wiring.boards.get(i) else {
            return;
        };
        let program = match Words::read(&packed) {
            Some(words) => Program::new(board, &words),
            None => Err(String::new()),
        };
        let program = match program {
            Ok(program) => {
                self.lacks = None;
                Some(Box::new(program))
            }
            Err(why) => {
                self.lacks = Some(why);
                None
            }
        };
        drop(self.link.with(|post| {
            // Unless there is another by now.
            if post.reading[i] == Reading::IsThere {
                post.reading[i] = Reading::IsRead;
            }
            core::mem::replace(&mut post.programs[i], program)
        }));
    }

    /// Whether what is ahead of the motion runs short: getting more of the job comes before
    /// anything that can wait.
    pub fn is_short(&self) -> bool {
        self.link.with(|post| post.job.is_short())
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
        self.read_list();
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
            if let Command::Start(len) = command {
                post.job.begin(len);
            }
        });
        let answer = self.answer(ANSWER);
        self.link.with(|post| post.command = None);
        answer.unwrap_or(Err(Refusal::Busy))
    }

    fn palette_says(&mut self, fast: u32, hear: &mut dyn FnMut(&[u8])) {
        crate::usb::palette_says(fast, hear);
    }

    fn tell_palette(&mut self, line: &str) {
        crate::usb::tell_palette(line);
    }

    fn coil(&mut self) -> Option<Vec<i32>> {
        self.link.with(|post| post.coil.take())
    }

    fn tag(&self, known: &mut Option<Tag>) {
        self.link.with(|post| {
            if *known != post.tag {
                known.clone_from(&post.tag);
            }
        });
    }

    fn tag_used(&mut self, uid: [u8; 8], grams: f32) {
        self.link.with(|post| post.tag_used = Some((uid, grams)));
    }

    fn front(&self) -> Option<Front> {
        let (front, drawn) = self
            .link
            .with(|post| (post.front, core::mem::take(&mut post.drawn)));
        drop(drawn);
        front
    }

    fn draw(&mut self, strokes: Vec<Stroke>, begun: u32, light: bool) {
        let old = self.link.with(|post| {
            if let Some(front) = &mut post.front {
                front.is_done = false;
            }
            post.draw.replace((strokes, begun, light))
        });
        drop(old);
    }

    fn wants_print(&self) -> Option<Salt> {
        // Not while what was made out is still on its way.
        let post = |post: &mut Post| post.salt.filter(|_| post.print.is_none());
        self.link.with(post)
    }

    fn made_out(&mut self, salt: Salt, print: Option<Print>) {
        self.link.with(|post| post.print = Some((salt, print)));
    }

    fn lacks(&self) -> Option<&str> {
        self.lacks.as_deref()
    }

    fn shaken(&mut self, tell: &mut dyn FnMut(&Shaken)) {
        self.room.clear();
        self.link
            .with(|post| core::mem::swap(&mut post.shaken, &mut self.room));
        self.room.iter().for_each(tell);
    }

    fn set_up(&mut self, settings: &Settings, wiring: Wiring) -> bool {
        let wiring = Arc::new(wiring);
        let settings = Box::new(*settings);
        let boards = (!wiring.is_empty()).then(|| Box::new(Boards::new(&wiring, micros())));
        // The one before goes once the lock is free again.
        drop(self.link.with(|post| {
            post.answer = None;
            post.is_other = true;
            post.orders.clone_from(&wiring.chain);
            (
                post.settings.replace(settings),
                core::mem::replace(&mut post.boards, boards),
            )
        }));
        // Putting a controller together takes longer than a command.
        let answer = self.answer(ANSWER * 4);
        let left = self.link.with(|post| {
            post.is_other = false;
            (post.boards.take(), post.were.take())
        });
        drop(left);
        let is_so = answer == Some(Ok(()));
        if is_so {
            let shakes = wiring.boards.iter().any(|board| !board.shakes.is_empty() || !board.angles.is_empty());
            self.wiring = wiring;
            let room = if shakes { SHAKES } else { 0 };
            self.room = Vec::with_capacity(room);
            let other = Vec::with_capacity(room);
            drop(
                self.link
                    .with(|post| core::mem::replace(&mut post.shaken, other)),
            );
        }
        is_so
    }

    fn place(&self) -> Option<Place> {
        self.link.with(|post| post.place)
    }

    fn bed_measured(&self, known: Option<u16>, take: &mut dyn FnMut(u16, &Bed, &[f32])) {
        // It is copied first: nobody waits here for what is made of it.
        let measured = self.link.with(|post| {
            let (no, bed) = post.bed.filter(|(no, _)| known != Some(*no))?;
            self.beds.borrow_mut()[..bed.places()].copy_from_slice(&post.heights[..bed.places()]);
            Some((no, bed))
        });
        if let Some((no, bed)) = measured {
            take(no, &bed, &self.beds.borrow()[..bed.places()]);
        }
    }

    fn return_to(&mut self, place: &Place, heights: &[f32]) -> Result<(), Refusal> {
        self.link.with(|post| {
            post.answer = None;
            post.had_bed(place, heights);
            post.back_to = Some((*place, None));
            // It reads the job from its beginning, to know what is done.
            post.job.begin(place.len);
        });
        let answer = self.answer(ANSWER);
        self.link.with(|post| post.back_to = None);
        answer.unwrap_or(Err(Refusal::Busy))
    }

    fn put_aside(&mut self, place: &Place, heights: &[f32], warm: f32) -> Result<(), Refusal> {
        self.link.with(|post| {
            post.answer = None;
            post.had_bed(place, heights);
            post.back_to = Some((*place, Some(warm)));
        });
        let answer = self.answer(ANSWER);
        self.link.with(|post| post.back_to = None);
        answer.unwrap_or(Err(Refusal::Busy))
    }

    fn asks(&self) -> Option<Ask> {
        self.link.with(|post| post.ask)
    }

    fn answer(&mut self, id: u32, answer: Answer<'_>) {
        let (lines, is_last) = match answer {
            Answer::Lines(lines, is_last) => (lines, Some(is_last)),
            Answer::Wrong => (&[][..], None),
        };
        let told = Told {
            id,
            lines: lines.into(),
            is_last,
            is_new: true,
        };
        // What was there before goes once the lock is free again.
        drop(self.link.with(|post| {
            post.ask = post.ask.filter(|ask| ask.id != id);
            post.told.replace(told)
        }));
    }

    fn wants(&self) -> Option<(u32, usize)> {
        let wants = self.link.with(|post| post.job.wants());
        wants.map(|(at, room)| (at, room.min(PIECE)))
    }

    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        let bytes = &bytes[..bytes.len().min(PIECE)];
        self.link.with(|post| post.job.put(at, bytes))
    }
}
