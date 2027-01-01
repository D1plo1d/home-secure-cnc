// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which screen there is now, and what a finger on it does.

use crate::code::Code;
use crate::font::{Font, Size};
use crate::scene::{Colour, Look, Rect, Scene, colour};
use crate::{tongue, words};
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use hs_cnc::{BED, Ended, Kind, NOZZLE, Reason, State, Status};
use hs_shop::{
    AS_PRINTED, Drive, END, Files, Keeps, Material, Names, Shape, Shop, Spot, Station, Step, Want,
    Work, roll_name,
};
use hs_wire::{self as w, CommandWhat, FilamentWhat, RequestWhat};

/// What pressing something does.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "there are a few of them at a time"
)]
pub enum Act {
    /// Shows something else.
    Show(Page),
    /// Asks the shop for something.
    Ask(RequestWhat),
    /// Shows the next machine.
    Next,
}

/// What a person has opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// How the machine stands, and what it needs of a person.
    #[default]
    Home,
    /// Where in the machine, if there are several places: from this one on.
    Places(usize),
    /// What filament to put in there.
    Into(usize),
    /// What filament to put in.
    Filament,
    /// Rolls that were on before, from this one on.
    Rolls(usize),
    /// What a new roll is made of.
    Kinds,
    /// Its colour.
    Colours(usize),
    /// Whether to give up what is being made.
    GiveUp,
    /// The same of what could go on after the power went.
    TakeOff,
    /// The code for whoever has lost their phones.
    Lost,
}

/// How a printer that nobody owns yet stands with being set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    /// Nobody has begun.
    Waiting,
    /// What a phone plays is arriving.
    Hearing,
    /// It has what it needs, and joins the network.
    Joining,
    /// The network said no.
    WrongPassword,
    /// The network is not there.
    NoNetwork,
    /// It heard something, and could not make it out.
    TooQuiet,
    /// It was meant for another device.
    NotMine,
}

/// After this long without a finger, what a person had opened is closed, in milliseconds.
const CLOSES: u32 = 60_000;
/// The same of the code for a new phone, which somebody has to get out first.
const LOST_CLOSES: u32 = 300_000;
/// After this long with nothing to see it goes dark.
const SLEEPS: u32 = 600_000;
/// How long it says why something cannot be done.
const SAYS: u32 = 5_000;
/// No finger counts for so long after something else is there, so that nobody presses what
/// was not there yet when they began to.
const SETTLES: u32 = 350;

/// The most answers that there is room for.
const MANY: usize = 7;

/// The space at the sides.
const SIDE: i32 = 12;
/// Where what is below the machine's name begins.
const TOP: i32 = 52;

/// The screen of a machine.
#[derive(Debug, Default)]
pub struct Panel {
    size: Size,
    /// What pressing the knob would press, if somebody uses that and not a finger.
    focus: Option<Act>,
    by_knob: bool,
    page: Page,
    /// Which of the machines it shows, and where in it somebody puts filament.
    machine: usize,
    spot: Option<usize>,
    scene: Scene,
    /// Where a finger went down, and where it was last.
    finger: Option<Finger>,
    /// When a finger was last on it.
    used: u32,
    /// When there was last something going on.
    busy: u32,
    dark: bool,
    /// When what can be pressed last became something else.
    settled: u32,
    /// Why what was pressed last is not done, and since when.
    says: Option<(&'static str, u32)>,
    /// The code to set it up with, while nobody owns it.
    setup: Option<(Arc<Code>, Setup)>,
    /// Whether somebody does. Then the code that says which printer this is, for a new phone
    /// of theirs when they have none any more.
    is_owned: bool,
    way_back: Option<Arc<Code>>,
}

#[derive(Debug)]
struct Finger {
    /// What it went down on. Nothing if it only woke the screen.
    on: Option<Act>,
    at: (i32, i32),
}

/// Whether what is behind this happened longer ago than that.
fn past(now: u32, since: u32, than: u32) -> bool {
    now.wrapping_sub(since) >= than
}

impl Panel {
    /// One that has so many pixels.
    pub fn new(size: Size) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    /// A dark screen is off: nothing is made, and nobody has touched it for ten minutes.
    pub fn is_dark(&self) -> bool {
        self.dark
    }

    /// Shows this link as a QR code, for a phone to set the printer up with, and how that
    /// goes. With an owner there is no link, and the screen is the machine's. Then `way_back`, which
    /// has no secret in it, is for whoever asks for it.
    pub fn set_up(&mut self, link: Option<&str>, way_back: &str, stands: Setup) {
        self.is_owned = link.is_none();
        let way_back = Code::new(way_back).filter(|_| self.is_owned);
        self.way_back = way_back.map(Arc::new);
        let code = link.and_then(Code::new);
        self.setup = code.map(|code| (Arc::new(code), stands));
    }

    /// What is on it.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// A finger is there, or none is. To be called often: every 20 ms or so.
    pub fn touch<F: Files>(
        &mut self,
        now: u32,
        at: Option<(u16, u16)>,
        shop: &mut Shop<F>,
        drives: &mut [&mut dyn Drive],
    ) {
        let Some((x, y)) = at.map(|(x, y)| (i32::from(x), i32::from(y))) else {
            // It does what the finger went down on, if it is still there where it left.
            if let Some(Finger { on: Some(act), at }) = self.finger.take()
                && self.under(at).as_ref() == Some(&act)
            {
                self.press(now, act, shop, drives);
            }
            return;
        };
        self.used = now;
        self.by_knob = false;
        match &mut self.finger {
            Some(finger) => finger.at = (x, y),
            None => {
                let counts = !self.dark && past(now, self.settled, SETTLES);
                let on = self.under((x, y)).filter(|_| counts);
                self.dark = false;
                self.finger = Some(Finger { on, at: (x, y) });
            }
        }
    }

    /// Somebody has turned a knob, by so many clicks to the right, or pressed it. What it presses has a frame. To be called
    /// before [`Self::look`].
    pub fn knob<F: Files>(
        &mut self,
        now: u32,
        turned: i32,
        pressed: bool,
        shop: &mut Shop<F>,
        drives: &mut [&mut dyn Drive],
    ) {
        if turned == 0 && !pressed {
            return;
        }
        self.used = now;
        // At first it only shows where it is.
        if core::mem::take(&mut self.dark) || !core::mem::replace(&mut self.by_knob, true) {
            return;
        }
        if turned != 0 {
            let all = self.in_order();
            let is = all
                .iter()
                .position(|act| Some(act) == self.focus.as_ref())
                .unwrap_or(0) as i32;
            // It ends at both ends, so that nobody gets to what stops everything by turning too far.
            let to = (is + turned).clamp(0, (all.len() as i32 - 1).max(0));
            self.focus = all.into_iter().nth(to as usize);
        } else if past(now, self.settled, SETTLES)
            && let Some(act) = self.focus.clone()
            && self.scene.buttons.iter().any(|button| button.act == act)
        {
            self.press(now, act, shop, drives);
        }
    }

    /// What can be pressed, as one reads.
    fn in_order(&self) -> Vec<Act> {
        let mut all: Vec<_> = self.scene.buttons.iter().collect();
        all.sort_by_key(|button| (button.at.y, button.at.x));
        all.into_iter().map(|button| button.act.clone()).collect()
    }

    /// Where a knob begins: at what one most likely wants, and never at what stops everything.
    fn first(scene: &Scene) -> Option<Act> {
        let top = scene.size.at(TOP - 8);
        let is = |button: &&crate::scene::Button| match button.look {
            Some(Look::Main) => Some(0),
            // The way back is at the top.
            Some(Look::Side) if button.at.y > top => Some(1),
            None if button.at.y > top => Some(2),
            Some(Look::Side) | None => Some(3),
            Some(Look::Stop) => None,
        };
        let all = scene.buttons.iter().filter(|button| is(button).is_some());
        let first = all.min_by_key(is);
        first.map(|button| button.act.clone())
    }

    fn under(&self, (x, y): (i32, i32)) -> Option<Act> {
        let button = self.scene.buttons.iter().find(|button| button.at.has(x, y));
        button.map(|button| button.act.clone())
    }

    fn press<F: Files>(
        &mut self,
        now: u32,
        act: Act,
        shop: &mut Shop<F>,
        drives: &mut [&mut dyn Drive],
    ) {
        self.says = None;
        match act {
            Act::Show(Page::Into(spot)) => (self.spot, self.page) = (Some(spot), Page::Filament),
            Act::Show(page) => self.page = page,
            Act::Next => (self.machine, self.page) = (self.machine + 1, Page::Home),
            Act::Ask(what) => {
                // Whoever lets the bed cool is still about to take off what is on it.
                let cools = matches!(&what, RequestWhat::Command(command)
                    if matches!(command.what, Some(CommandWhat::Heat(_))));
                if !(cools && self.page == Page::TakeOff) {
                    self.page = Page::Home;
                }
                if let Err(why) = shop.press(what, drives) {
                    self.says = Some((words::refusal(why), now));
                }
            }
        }
    }

    /// Looks at the shop again. Returns whether there is anything else to see.
    pub fn look<F: Files>(&mut self, now: u32, shop: &Shop<F>, drives: &[&mut dyn Drive]) -> bool {
        if self.says.is_some_and(|(_, since)| past(now, since, SAYS)) {
            self.says = None;
        }
        let closes = if self.page == Page::Lost {
            LOST_CLOSES
        } else {
            CLOSES
        };
        if past(now, self.used, closes) {
            self.page = Page::Home;
        }
        let count = shop.stations.len().min(drives.len());
        self.machine = self.machine.checked_rem(count).unwrap_or(0);
        let pressed = self.finger.as_ref().and_then(|finger| {
            let here = self.under(finger.at);
            finger.on.clone().filter(|on| here.as_ref() == Some(on))
        });
        let mut scene = self.compose(now, shop, drives, pressed.clone());
        if self.by_knob {
            let is_there = |button: &crate::scene::Button| Some(&button.act) == self.focus.as_ref();
            if !scene.buttons.iter().any(is_there) {
                self.focus = Self::first(&scene);
                scene = self.compose(now, shop, drives, pressed);
            }
        }
        self.dark = past(now, self.used, SLEEPS) && past(now, self.busy, SLEEPS);
        let places = |scene: &Scene| -> Vec<(Rect, Act)> {
            let all = scene.buttons.iter();
            all.map(|b| (b.at, b.act.clone())).collect()
        };
        if places(&scene) != places(&self.scene) {
            self.settled = now;
        }
        let changed = scene != self.scene;
        self.scene = scene;
        changed
    }

    /// Everything that there is to see now.
    fn compose<F: Files>(
        &mut self,
        now: u32,
        shop: &Shop<F>,
        drives: &[&mut dyn Drive],
        pressed: Option<Act>,
    ) -> Scene {
        let count = shop.stations.len().min(drives.len());
        let mut scene = Scene {
            pressed,
            focus: self.focus.clone().filter(|_| self.by_knob),
            size: self.size,
            tongue: tongue::find(&shop.tongue),
            ..Scene::default()
        };
        match shop.stations.get(self.machine).filter(|_| count > 0) {
            Some(station) => {
                let status = drives[self.machine].status();
                let free = matches!(status.state, State::Idle | State::Waiting(_));
                if station.guide.is_some() || !free || self.page == Page::GiveUp && !status.job {
                    // What the machine does by itself, or has stopped for, is what matters.
                    self.page = Page::Home;
                }
                if self.page == Page::Home {
                    self.spot = None;
                }
                if status.state != State::Idle || station.guide.is_some() {
                    // It is on for as long as there is something going on.
                    self.busy = now;
                }
                let mut on = On {
                    shop,
                    station,
                    status: &status,
                    i: self.machine,
                    spot: match (self.spot, &station.wants) {
                        (Some(spot), _) => spot.min(station.spots.len() - 1),
                        (_, Some(want)) if !status.job => want.spot.into(),
                        _ => station.spot_at(status.feed),
                    },
                    scene: &mut scene,
                    says: self.says.map(|(why, _)| why),
                    has_way_back: self.way_back.is_some(),
                };
                // Whatever is on can be stopped, also if nobody owns it.
                match self.setup.clone().filter(|_| !on.is_on()) {
                    Some((code, stands)) => {
                        invite(&mut scene, code, stands);
                        self.busy = now;
                    }
                    None => match self.way_back.clone().filter(|_| self.page == Page::Lost) {
                        Some(code) if !on.is_on() => come_back(&mut scene, code),
                        _ => on.page(self.page),
                    },
                }
            }
            None => match self.setup.clone() {
                Some((code, stands)) => {
                    invite(&mut scene, code, stands);
                    self.busy = now;
                }
                None => match self.way_back.clone() {
                    Some(code) if self.page == Page::Lost => come_back(&mut scene, code),
                    way_back => {
                        empty(&mut scene, self.is_owned);
                        if way_back.is_some() {
                            ask_for_way_back(&mut scene);
                        }
                    }
                },
            },
        }
        scene
    }
}

/// Nobody has said yet what it drives.
fn empty(scene: &mut Scene, is_owned: bool) {
    let full = scene.wide() - 2 * SIDE;
    let y = scene.lines(
        (SIDE, 70),
        full,
        2,
        Font::Strong,
        colour::INK,
        match is_owned {
            true => "Which printer is this?",
            false => "Set this printer up with your phone",
        },
    );
    let how = match is_owned {
        true => "Say so in the app on your phone. It then goes through everything with you.",
        false => "Scan the code that came with it, and say in the app which printer it is.",
    };
    scene.lines((SIDE, y + 6), full, 4, Font::Small, colour::MUTED, how);
}

/// At the top on the right: the way to the code for a new phone.
fn ask_for_way_back(scene: &mut Scene) {
    let right = scene.wide();
    let at = Rect::new(right - 72, 0, 72, 46);
    scene.press(at, "Lost your phone?", Act::Show(Page::Lost));
    scene.text(right - 30, 8, 20, Font::Strong, colour::MUTED, "?");
}

/// For whoever has lost their phones: the code that says which printer this is.
fn come_back(scene: &mut Scene, code: Arc<Code>) {
    let across = scene.size.takes(code.wide(scene.size));
    let side = (240 - across) / 2;
    let x = side + across + 10;
    scene.code(side, side, code);
    let wide = scene.wide() - x - 6;
    let (ink, small) = (colour::INK, Font::Small);
    let y = scene.lines((x, side + 8), wide, 3, small, ink, "Lost your phone?");
    let text = "Scan this with a new one.";
    scene.lines((x, y + 6), wide, 5, small, colour::MUTED, text);
    let back = Rect::new(x, 240 - side - 42, wide, 42);
    scene.button(back, Look::Side, "Back", Act::Show(Page::Home));
}

/// Has somebody set it up: the code for their phone, and beside it how that goes.
fn invite(scene: &mut Scene, code: Arc<Code>, stands: Setup) {
    let across = scene.size.takes(code.wide(scene.size));
    let side = (240 - across) / 2;
    let x = side + across + 10;
    scene.code(side, side, code);
    let (title, text) = words::setting_up(stands);
    let colour = match stands {
        Setup::Waiting | Setup::Hearing | Setup::Joining => colour::INK,
        _ => colour::BRICK,
    };
    let wide = scene.wide() - x - 6;
    let y = scene.lines((x, side + 8), wide, 4, Font::Small, colour, title);
    scene.lines((x, y + 10), wide, 5, Font::Small, colour::MUTED, text);
}

/// A button: how it looks, what it says and what it does.
type Choice<'a> = (Look, &'a str, Act);

/// The machine that is shown, while its screen is drawn.
struct On<'a, F> {
    shop: &'a Shop<F>,
    station: &'a Station,
    status: &'a Status,
    i: usize,
    /// The place in it that filament goes into, or comes from now.
    spot: usize,
    scene: &'a mut Scene,
    says: Option<&'static str>,
    has_way_back: bool,
}

impl<F: Files> On<'_, F> {
    /// How wide all is that is below each other.
    fn full(&self) -> i32 {
        self.scene.wide() - 2 * SIDE
    }

    fn on(&self) -> &Spot {
        &self.station.spots[self.spot]
    }

    fn roll(&self) -> Option<&hs_shop::Roll> {
        self.on().roll.and_then(|id| self.shop.roll(id))
    }

    /// Where somebody begins to change what is in it.
    fn change(&self) -> Act {
        let asks = self.station.wants.is_some() || self.status.job;
        Act::Show(match self.station.spots.len() > 1 && !asks {
            true => Page::Places(0),
            false => Page::Filament,
        })
    }

    fn machine(&self) -> u32 {
        self.i as u32
    }

    fn command(&self, what: CommandWhat) -> Act {
        let machine = self.machine();
        Act::Ask(RequestWhat::Command(w::Command {
            machine,
            what: Some(what),
        }))
    }

    fn filament(&self, what: FilamentWhat) -> Act {
        let machine = self.machine();
        Act::Ask(RequestWhat::Filament(w::Filament {
            machine,
            what: Some(what),
        }))
    }

    fn clear(&self, good: bool) -> Act {
        let machine = self.machine();
        Act::Ask(RequestWhat::Clear(w::Clear { machine, good }))
    }

    fn page(&mut self, page: Page) {
        match page {
            _ if self.shop.screen_locked => {
                self.top();
                self.home();
            }
            // Of that one there is the code, if there is any.
            Page::Home | Page::Lost => {
                self.top();
                self.home();
            }
            Page::Places(from) => self.choose_place(from),
            Page::Filament if self.is_new() => self.choose_kind(),
            Page::Filament | Page::Into(_) => self.choose_filament(),
            Page::Rolls(from) => self.choose_roll(from),
            Page::Kinds => self.choose_kind(),
            Page::Colours(kind) => self.choose_colour(kind),
            Page::GiveUp => {
                self.top();
                let name = self.making();
                let title = format!("Give up {}?", or(&name, "this job"));
                let choices: [Choice<'_>; 2] = [
                    (Look::Stop, "Give up", self.command(CommandWhat::Cancel)),
                    (Look::Side, "No", Act::Show(Page::Home)),
                ];
                // On the way back to where it was nothing is lost yet.
                let text = match self.status.state {
                    State::Returning | State::Waiting(Reason::Height) => {
                        "You can still have it go on after that."
                    }
                    _ => "It cannot go on afterwards.",
                };
                self.say(&title, text, false, &choices);
            }
            Page::TakeOff => {
                self.top();
                let mut choices = Vec::from([
                    (Look::Main, "It is empty", self.clear(false)),
                    (Look::Side, "Back", Act::Show(Page::Home)),
                ]);
                let mut text = String::from(
                    "It cannot go on afterwards. A nozzle that sticks to it has to be warmed up first, in the app.",
                );
                if let Some(to) = self.shop.bed_waits_at(self.i) {
                    let off = w::Heat {
                        which: BED as u32,
                        to: 0.0,
                    };
                    let off = self.command(CommandWhat::Heat(off));
                    choices.insert(0, (Look::Side, "Let the bed cool", off));
                    text = format!(
                        "It cannot go on afterwards. The bed is kept at {} °C.",
                        to as u32
                    );
                }
                self.say("Take off what there is", &text, false, &choices);
            }
        }
    }

    // ---- What is always there ----

    /// Whether anything is on that somebody could want off at once.
    fn is_on(&self) -> bool {
        let status = self.status;
        !matches!(status.state, State::Stopped(_))
            && (status.state != State::Idle
                || status.moving
                || status.heat_target != [0.0; 2]
                || status.spindle != 0.0
                || self.station.guide.is_some())
    }

    fn stop(&mut self) {
        if self.is_on() {
            // This one works at once, whatever else there is, and also if the rest is locked.
            let act = self.command(CommandWhat::Stop);
            let right = self.scene.wide();
            self.scene
                .button(Rect::new(right - 80, 4, 72, 40), Look::Stop, "Stop", act);
        }
    }

    /// The machine's name and how hot it is, and the button that stops everything.
    fn top(&mut self) {
        let full = self.full();
        self.stop();
        let asks = self.has_way_back && !self.is_on();
        if asks {
            ask_for_way_back(self.scene);
        }
        let wide = if self.is_on() || asks {
            full - 76
        } else {
            full
        };
        if let Some(why) = self.says {
            self.scene
                .lines((SIDE, 6), wide, 2, Font::Small, colour::BRICK, why);
            return;
        }
        let several = self.shop.stations.len() > 1;
        let mut name = self.station.config.name.clone();
        if several {
            name.push_str("  »");
            self.scene
                .press(Rect::new(0, 0, full - 64, 46), "Next machine", Act::Next);
        }
        self.scene
            .as_it_is(SIDE, 6, wide, Font::Small, colour::INK, &name);
        let (heat, to) = (self.status.heat, self.status.heat_target);
        let line = match self.status.tool {
            Kind::Printer if !self.station.config.can.has_head() => match to[BED] {
                0.0 if heat[BED] == 0.0 => String::new(),
                _ => format!("bed {} °C", words::heat(heat[BED], to[BED])),
            },
            Kind::Printer => {
                let nozzle = words::heat(heat[NOZZLE], to[NOZZLE]);
                format!("{nozzle}   bed {} °C", words::heat(heat[BED], to[BED]))
            }
            Kind::Mill if self.status.spindle != 0.0 => {
                format!(
                    "{} turns/min",
                    self.status.spindle.max(-self.status.spindle) as u32
                )
            }
            Kind::Laser if self.status.open => "The lid is open".into(),
            Kind::Laser if self.status.uncooled => "It is not cooled".into(),
            Kind::Laser if self.status.may_light => "The beam is on".into(),
            _ => String::new(),
        };
        let hot = to != [0.0; 2] || heat[NOZZLE] > 50.0;
        let ink = if hot { colour::BRASS } else { colour::MUTED };
        self.scene.text(SIDE, 25, wide, Font::Small, ink, &line);
    }

    /// Buttons at the bottom: one, two next to each other, or more in two rows. Returns where
    /// they begin.
    fn choices(&mut self, choices: &[Choice<'_>]) -> i32 {
        let full = self.full();
        const HIGH: i32 = 46;
        let half = (full - 8) / 2;
        if self.shop.screen_locked && !choices.is_empty() {
            let words = "Its buttons are locked. Use the app.";
            self.scene
                .text(SIDE, 212, full, Font::Small, colour::MUTED, words);
            return 206;
        }
        if let [_, others @ ..] = choices
            && others.len() > 3
        {
            // Many short ones: three next to each other, below the first, and less high, for a line of text above them.
            const HIGH: i32 = 40;
            let rows = others.len().div_ceil(3) as i32;
            let top = 232 - (rows + 1) * (HIGH + 2);
            let wide = (full - 12) / 3;
            for (k, (look, label, act)) in choices.iter().enumerate() {
                let at = match (k as i32 - 1).max(0) {
                    _ if k == 0 => Rect::new(SIDE, top, full, HIGH),
                    k => Rect::new(
                        SIDE + k % 3 * (wide + 6),
                        top + (1 + k / 3) * (HIGH + 2),
                        wide,
                        HIGH,
                    ),
                };
                self.scene.button(at, *look, label, act.clone());
            }
            return top;
        }
        let (upper, lower) = choices.split_at(match choices.len() {
            0..=2 => 0,
            3 => 1,
            _ => 2,
        });
        let mut top = 232;
        for row in [lower, upper].into_iter().filter(|row| !row.is_empty()) {
            top -= HIGH;
            let wide = if row.len() == 1 { full } else { half };
            for (k, (look, label, act)) in row.iter().enumerate() {
                let x = SIDE + k as i32 * (half + 8);
                self.scene
                    .button(Rect::new(x, top, wide, HIGH), *look, label, act.clone());
            }
            top -= 8;
        }
        top
    }

    /// One thing to say, and what can be done about it.
    fn say(&mut self, title: &str, text: &str, bad: bool, choices: &[Choice<'_>]) {
        let full = self.full();
        let below = self.choices(choices);
        let ink = if bad { colour::BRICK } else { colour::INK };
        let scene = &mut *self.scene;
        // In another language it may take more room: with a smaller title then, or in English.
        let told = [title, text].map(|it| scene.told(it.trim()).into_owned());
        let most_lines = match scene.needs(full, Font::Strong, title) {
            ..=2 => usize::MAX,
            _ => 2,
        };
        let fits = |[title, text]: [&str; 2], font: Font| {
            // What somebody has called something may be too long for any.
            let lines = scene.needs(full, font, title).min(most_lines);
            let room = below - TOP - 3 - lines as i32 * font.line();
            lines <= 2 && scene.needs(full, Font::Small, text) as i32 <= room / Font::Small.line()
        };
        let told = [&*told[0], &*told[1]];
        let (font, [title_, text_]) = match told {
            _ if scene.tongue.is_none() || fits(told, Font::Strong) => (Font::Strong, told),
            _ if fits(told, Font::Small) => (Font::Small, told),
            _ => {
                scene.rather(text, told[1]);
                (Font::Strong, [title, text])
            }
        };
        let y = scene.lines_as_they_are((SIDE, TOP), full, 2, font, ink, title_) + 3;
        let most = ((below - y) / Font::Small.line()).max(0) as usize;
        debug_assert!(most > 0 || text_.is_empty(), "no room to say {text_:?}");
        let small = Font::Small;
        let y = scene.lines_as_they_are((SIDE, y), full, most, small, colour::MUTED, text_);
        // Why everything is off is there in English, too, as long as people have not checked the other.
        if bad && self.is_unchecked() {
            let english = format!("{title}. {text}");
            let most = ((below - y - 2) / Font::Small.line()).max(0) as usize;
            let all = [&*english, title];
            let fits = |text: &&&str| self.scene.needs(full, Font::Small, text) <= most;
            if let Some(english) = all.iter().find(fits) {
                let at = (SIDE, y + 2);
                #[rustfmt::skip]
                self.scene.lines_as_they_are(at, full, most, Font::Small, colour::INK, english);
            }
        }
    }

    /// Whether it says things in a language that people have not checked.
    fn is_unchecked(&self) -> bool {
        self.scene.tongue.is_some_and(|tongue| !tongue.is_checked)
    }

    /// Says so, to whoever is there first.
    fn warn(&mut self) {
        let code = self.shop.tongue.clone();
        let to = |code, seen| Act::Ask(RequestWhat::Tongue(w::Tongue { code, seen }));
        let choices = [
            (Look::Main, "I understand", to(code, true)),
            (Look::Side, "Back to English", to(String::new(), false)),
        ];
        self.say(
            "Translated by a machine",
            "Nobody has checked it. Where it matters, as with heat, mains power and what moves, go by the English.",
            false,
            &choices,
        );
    }

    // ---- How it stands ----

    /// What something it makes is called.
    fn names(&self, job: &hs_shop::Job) -> Names {
        let names = self.shop.names(job);
        match (&self.station.guest, names.part.is_empty()) {
            // The group has taken it out meanwhile.
            (Some(guest), true) => guest.clone(),
            _ => names,
        }
    }

    fn making(&self) -> String {
        let job = self.station.work.job();
        job.map(|job| self.names(&job).part).unwrap_or_default()
    }

    /// A dot of this colour, or a ring for none.
    fn dot(&mut self, x: i32, y: i32, ink: Option<Colour>) {
        self.scene.block(Rect::new(x, y, 14, 14), 7, colour::MUTED);
        let within = Rect::new(x + 1, y + 1, 12, 12);
        self.scene.block(within, 6, ink.unwrap_or(colour::GROUND));
    }

    /// What is loaded: a dot of its colour and its name. If there are several places, a dot for
    /// each, unless it is at work and uses one.
    fn loaded(&mut self, y: i32) {
        let full = self.full();
        let station = self.station;
        if station.spots.len() > 1 && !self.status.job {
            for (k, spot) in station.spots.iter().enumerate() {
                let loaded = spot.loaded.as_ref();
                let ink = loaded.map(|it| words::colour(&it.colour).unwrap_or(colour::INK));
                self.dot(SIDE + 17 * k as i32, y + 3, ink);
            }
            return;
        }
        let Some(loaded) = self.on().loaded.clone() else {
            self.scene.text(
                SIDE,
                y,
                full,
                Font::Small,
                colour::MUTED,
                "No filament in it",
            );
            return;
        };
        let mut x = SIDE;
        if let Some(ink) = words::colour(&loaded.colour) {
            self.dot(x, y + 3, Some(ink));
            x += 22;
        }
        let mut words = words::material(&loaded);
        if let Some(left) = self.roll().and_then(words::left) {
            words = format!("{words}, {left}");
        }
        let wide = SIDE + full - x;
        self.scene
            .text(x, y, wide, Font::Small, colour::INK, &words);
    }

    fn home(&mut self) {
        let full = self.full();
        let (station, status) = (self.station, self.status);
        let is_belt = matches!(station.config.can.shape, Shape::Belt(_));
        let cuts = !station.config.can.tools.has(Kind::Printer);
        let bed = match (is_belt, cuts) {
            (true, _) => "belt",
            (_, true) => "table",
            _ => "bed",
        };
        if let State::Stopped(fault) = status.state {
            let (title, text) = words::stopped(fault, &station.config);
            let again = self.command(CommandWhat::Clear);
            return self.say(
                &title,
                text,
                true,
                &[(Look::Main, "It is safe again", again)],
            );
        }
        if self.shop.keeps() == Keeps::Lost {
            let text = "Nothing can be made without it. Put it back in, then switch the printer off and on: the queue will still be there.";
            return self.say("The SD card is gone", text, true, &[]);
        }
        let waits = matches!(status.state, State::Waiting(_));
        if self.is_unchecked() && !self.shop.tongue_seen && !self.shop.screen_locked && !waits {
            return self.warn();
        }
        if station.config.unchecked {
            let text = "Its motors and switches have to be tried first. Go on in the app.";
            return self.say("Not tried yet", text, false, &[]);
        }
        if station.guide.is_some() {
            return self.guide();
        }
        if let Some(asks) = station.prompt() {
            return self.prompt(asks);
        }
        if let Some(off) = station.off.and_then(|id| self.shop.roll(id)) {
            let name = roll_name(&off.id);
            let text = format!(
                "Write {name} on the roll. With that it is known again when you put it back on."
            );
            return self.say(
                "The filament was taken out",
                &text,
                false,
                &[
                    (
                        Look::Main,
                        "It is on it",
                        self.filament(FilamentWhat::OffSeen(false)),
                    ),
                    (
                        Look::Side,
                        "The roll is empty",
                        self.filament(FilamentWhat::OffSeen(true)),
                    ),
                ],
            );
        }
        if let State::Waiting(reason) = status.state {
            return self.waiting(reason);
        }
        if status.job {
            return self.progress();
        }
        match station.work {
            Work::Unknown => {
                let title = format!("Is the {bed} empty?");
                let text = "It has just been switched on. Take off anything that is on it.";
                let empty = self.clear(true);
                self.say(&title, text, false, &[(Look::Main, "It is empty", empty)]);
            }
            Work::Done(..)
                if self.shop.can_go_on(self.i)
                    && matches!(status.state, State::Returning | State::Homing) =>
            {
                let text = "The nozzle is still hot, so it goes off the print before it sticks.";
                self.say("One moment", text, false, &[]);
            }
            Work::Done(job, _) if self.shop.can_go_on(self.i) => {
                let title = format!("Go on with {}?", or(&self.names(&job).part, "the print"));
                let done = self.shop.got_to(self.i).unwrap_or(0.0);
                let text = format!(
                    "It was cut short at {}%. Look first: does it still stick to the bed, is nothing in the way, is there filament?",
                    (done * 100.0) as u32
                );
                let go_on = self.command(CommandWhat::GoOn);
                self.say(
                    &title,
                    &text,
                    false,
                    &[
                        (Look::Main, "Go on", go_on),
                        (Look::Side, "Give it up", Act::Show(Page::TakeOff)),
                    ],
                );
            }
            Work::Done(job, ended) => self.done(&self.names(&job), ended, bed, is_belt),
            Work::SetUp(_) if status.lost => self.push_it(),
            Work::SetUp(job) => {
                let title = format!("Set up for {}", or(&self.names(&job).part, "the next job"));
                if status.homed == [true; 3] && status.tool == Kind::Laser {
                    let text = "Put the sheet in, set the zero in the app, and shut the lid. Then stay with it: what it cuts can catch fire.";
                    let start = self.command(CommandWhat::IsSetUp);
                    let round = self.command(CommandWhat::Frame);
                    let choices = [
                        (Look::Main, "Start cutting", start),
                        (Look::Side, "Show the edge", round),
                    ];
                    self.say(&title, text, false, &choices);
                } else if status.homed == [true; 3] {
                    let (text, go) = match status.tool {
                        Kind::Needle => (
                            "Lay in the boards and the tapes, and set the zero in the app, at the corner of the jig.",
                            "Start",
                        ),
                        _ => (
                            "Clamp the stock, and set the zero in the app, where the file has its own.",
                            "Start cutting",
                        ),
                    };
                    let start = self.command(CommandWhat::IsSetUp);
                    self.say(&title, text, false, &[(Look::Main, go, start)]);
                } else {
                    let home = self.command(CommandWhat::Home(7));
                    let text = "First let the machine find its place.";
                    self.say(&title, text, false, &[(Look::Main, "Home", home)]);
                }
            }
            Work::Fetching(job) => {
                let title = format!("Getting {}", or(&self.names(&job).part, "the file"));
                self.say(&title, "It comes from another printer.", false, &[]);
                if let Some((got, len)) = self.shop.fetch_stands(self.i) {
                    let done = got as f32 / len.max(1) as f32;
                    self.scene.bar(Rect::new(SIDE, 142, full, 8), done);
                }
            }
            Work::Clear | Work::Making(_) => self.ready(),
        }
    }

    /// What a macro of the printer's own asks somebody. While the printer is still at the last answer there is nothing to press.
    fn prompt(&mut self, asks: &hs_macro::Prompt) {
        let is_at_it = self.status.state == State::Errand;
        let text = match is_at_it {
            true => "One moment".into(),
            false => asks.texts.join(" "),
        };
        let first = asks.buttons.iter().position(|b| b.style == "primary");
        let mut choices: Vec<Choice<'_>> = Vec::new();
        for (k, button) in asks.buttons.iter().enumerate().take(MANY) {
            let look = match k == first.unwrap_or(0) {
                true => Look::Main,
                false => Look::Side,
            };
            let act = self.command(CommandWhat::Say(button.does.clone()));
            choices.push((look, &button.label, act));
        }
        if asks.buttons.is_empty() {
            let act = self.command(CommandWhat::Say(
                "RESPOND TYPE=command MSG=action:prompt_end".into(),
            ));
            choices.push((Look::Side, "Close", act));
        }
        let choices = if is_at_it { &[][..] } else { &choices };
        self.say(&asks.title, &text, false, choices);
    }

    /// Some of its axes have no switch, and it does not know where they are.
    fn push_it(&mut self) {
        let text = words::place(self.station.config.corner);
        let here = self.command(CommandWhat::Here);
        self.say(
            "Where is it?",
            &text,
            false,
            &[(Look::Main, "It is there", here)],
        );
    }

    /// Nothing is being made.
    fn ready(&mut self) {
        let (station, status) = (self.station, self.status);
        let can = &station.config.can;
        let is_printer = can.tools.has(Kind::Printer) && can.has_head();
        let change = (Look::Main, "Change the filament", self.change());
        if let Some(want) = &station.wants {
            let Want { job, material, .. } = want;
            let names = self.names(job);
            let name = or(&names.part, "The next part");
            let need = self.shop.need(want);
            if self.shop.is_short(station, job) && status.filament != Some(false) {
                let roll = self.roll();
                let weight = roll.map_or(0.0, |roll| roll.size.weight);
                let left = roll.and_then(words::left);
                let left = left.map_or(String::new(), |left| format!(", and this roll has {left}"));
                let text = format!(
                    "{name} takes about {}{left}. The last {} are not relied on.",
                    words::amount(need, weight),
                    words::amount(END, weight),
                );
                let anyway = self.filament(FilamentWhat::StartAnyway);
                return self.say(
                    "Not enough on the roll",
                    &text,
                    false,
                    &[
                        (Look::Main, "Another roll", change.2),
                        (Look::Side, "Start with this", anyway),
                    ],
                );
            }
            let title = format!("Load {}", words::material(material));
            let text = match self.on().name.as_str() {
                "" => format!("{name} needs it."),
                place => format!("{name} needs it. It goes into {place}."),
            };
            return self.say(&title, &text, false, &[change]);
        }
        if station.next.is_some() && status.lost {
            return self.push_it();
        }
        if let Some(job) = &station.next {
            let names = self.names(job);
            let title = format!("Next: {}", or(&names.part, "what was added"));
            let text = match names.seconds {
                0 => String::new(),
                seconds => format!("It takes about {}.", words::duration(seconds as f32)),
            };
            let go = self.filament(FilamentWhat::Go);
            let label = match can.tools.has(Kind::Printer) {
                true => "Print",
                false => "Set it up",
            };
            let mut choices = Vec::from([(Look::Main, label, go)]);
            if is_printer {
                choices.push((Look::Side, "Filament", self.change()));
            }
            self.say(&title, &text, false, &choices);
            if is_printer {
                self.loaded(130);
            }
            return;
        }
        let one = station.spots.len() == 1;
        if is_printer && status.filament == Some(true) && one && station.loaded().is_none() {
            let text = "Say what it is, and it can print with it.";
            let act = Act::Show(Page::Filament);
            return self.say(
                "There is filament in it",
                text,
                false,
                &[(Look::Main, "Say what it is", act)],
            );
        }
        let waits = self
            .shop
            .queue
            .packages
            .iter()
            .filter(|p| !p.is_made())
            .count();
        let (title, text) = match (status.state, station.resting) {
            (State::Homing, _) => (words::homes(status), String::new()),
            _ if status.moving => ("Moving", String::new()),
            (_, true) => ("Resting", "It gets nothing new to make.".into()),
            _ => (
                "Ready",
                match waits {
                    0 => "Nothing to make. Add something in the app.".into(),
                    1 => "One thing in the queue waits for something.".into(),
                    n => format!("{n} things in the queue wait for something."),
                },
            ),
        };
        let mut choices = Vec::new();
        if is_printer {
            let label = if !one || station.loaded().is_some() {
                "Change the filament"
            } else {
                "Put filament in"
            };
            choices.push((Look::Side, label, self.change()));
        }
        self.say(title, &text, false, &choices);
        if is_printer {
            self.loaded(130);
        }
    }

    /// Something is being made.
    fn progress(&mut self) {
        let full = self.full();
        let (station, status) = (self.station, self.status);
        let name = self.making();
        self.scene.text(
            SIDE,
            TOP,
            full,
            Font::Strong,
            colour::INK,
            or(&name, "This job"),
        );
        let done = status.at as f32 / status.len.max(1) as f32;
        let whole = format!("{}%", (done * 100.0) as u32);
        let wide = self
            .scene
            .text(SIDE, 76, full, Font::Large, colour::INK, &whole);
        let seconds = station.work.job().map_or(0, |job| self.names(&job).seconds);
        let left = match status.minutes_left {
            Some(minutes) if minutes > 0 => f32::from(minutes) * 60.0,
            _ => seconds as f32 * (1.0 - done),
        };
        let time = match left > 0.0 && done < 1.0 {
            true => format!("{} left", words::duration(left)),
            false => "nearly done".into(),
        };
        let cuts = status.tool != Kind::Printer;
        let doing = match status.state {
            State::Homing => words::homes(status),
            State::Pausing => "Coming to a pause",
            State::Resuming if status.heating => "Warming up again",
            State::Resuming => "Going back to it",
            State::Cancelling => "Stopping",
            State::Returning if status.crashes > 0 => "The head hit something. Going back",
            State::Returning if words::warms(status) => "Warming up",
            State::Returning if status.heat_target[NOZZLE] == 0.0 => "Reading how far it was",
            State::Returning => "Finding its place",
            _ if status.heating => "Warming up",
            _ if status.cools => "Cooling the nozzle",
            _ if cuts => "Cutting",
            _ => "Printing",
        };
        let doing = match status.layer {
            layer @ 1.. if doing == "Printing" => format!("Printing layer {layer}"),
            _ => doing.into(),
        };
        let x = SIDE + wide + 16;
        let room = SIDE + full - x;
        self.scene
            .text(x, 90, room, Font::Small, colour::INK, &time);
        self.scene
            .text(x, 109, room, Font::Small, colour::MUTED, &doing);
        self.scene.bar(Rect::new(SIDE, 140, full, 8), done);
        let short = self.short();
        if short > 0.0 {
            let roll = self.roll();
            let short = words::amount(short, roll.map_or(0.0, |roll| roll.size.weight));
            let text = format!("About {short} short: it will wait for more");
            self.scene
                .text(SIDE, 158, full, Font::Small, colour::BRASS, &text);
        } else if !cuts {
            self.loaded(158);
        }
        if status.state == State::Running {
            let pause = self.command(CommandWhat::Pause);
            self.choices(&[(Look::Side, "Pause", pause)]);
        } else if status.state == State::Returning {
            self.choices(&[(Look::Side, "Give up", Act::Show(Page::GiveUp))]);
        }
    }

    /// How much more than there is on the roll what is being made takes.
    fn short(&self) -> f32 {
        let job = self.station.work.job();
        let file = job.and_then(|job| self.shop.queue.file(job.file));
        match (file, self.shop.left_on(self.station)) {
            (Some(file), Some(left)) if !file.needs.has_several() => {
                file.needs.filament - self.status.used - left
            }
            _ => 0.0,
        }
    }

    fn waiting(&mut self, reason: Reason) {
        let (station, status) = (self.station, self.status);
        let waits = match station.bed_rests {
            // What becomes of it is up to the printer's own firmware.
            _ if station.config.reach.is_some() => String::new(),
            _ if status.bed_is_off() => {
                "The bed has gone off. Does the print still stick to it?".into()
            }
            _ if station.config.can.heat[BED] == 0.0 => {
                "After 10 minutes the nozzle goes off.".into()
            }
            0.0 => "After 10 minutes the nozzle goes off, and the bed with it.".into(),
            AS_PRINTED => {
                "After 10 minutes the nozzle goes off. The bed stays warm for 24 hours.".into()
            }
            rests => format!(
                "After 10 minutes the nozzle goes off, and the bed rests at {} °C.",
                rests as u32
            ),
        };
        let change = (Look::Main, "New filament", Act::Show(Page::Filament));
        let resume = self.command(CommandWhat::Resume);
        let carry_on = self.filament(FilamentWhat::CarryOn);
        let ran_out = matches!(reason, Reason::RanOut | Reason::Stuck | Reason::Low);
        let is_printer = status.tool == Kind::Printer && self.station.config.can.has_head();
        if reason == Reason::Height {
            let trim = |by| self.command(CommandWhat::Trim(by));
            let choices: [Choice<'_>; 4] = [
                (Look::Side, "Down 1 mm", trim(-1.0)),
                (Look::Side, "Down 0.05 mm", trim(-0.05)),
                (Look::Side, "Up 0.05 mm", trim(0.05)),
                (
                    Look::Main,
                    "It drags",
                    self.command(CommandWhat::Touches(words::SHEET)),
                ),
            ];
            return self.say(
                "How high is it?",
                "Lay paper on the print. Go down until the nozzle just drags on it.",
                false,
                &choices,
            );
        }
        if let Some((_, material)) = self.shop.due(station, status) {
            let title = format!("Now {}", words::material(material));
            let next = self.filament(FilamentWhat::Next);
            return self.say(
                &title,
                &format!("The print goes on with that. {waits}"),
                false,
                &[
                    (Look::Main, "Change it", next),
                    (Look::Side, "Another roll", Act::Show(Page::Filament)),
                ],
            );
        }
        let is_out = status.filament == Some(false) && self.spot == 0;
        if is_printer && !ran_out && (self.on().loaded.is_none() || is_out) {
            return self.say(
                "There is no filament in it",
                &format!("The print waits for it. {waits}"),
                false,
                &[change],
            );
        }
        match reason {
            Reason::Stuck => self.say(
                "The filament does not move",
                "It has run out, hangs on its roll, or cannot get through the nozzle.",
                false,
                &[
                    change,
                    (Look::Side, "It is free again", resume),
                    (Look::Side, "Do not watch it", carry_on),
                ],
            ),
            Reason::RanOut => self.say(
                "The filament has run out",
                &format!("The print waits. {waits}"),
                false,
                &[change, (Look::Side, "It has not", carry_on)],
            ),
            Reason::Low => {
                let left = self
                    .roll()
                    .and_then(words::left)
                    .unwrap_or("hardly anything left".into());
                let text = format!("By the count there is {left}. The print waits. {waits}");
                self.say(
                    "The roll is nearly empty",
                    &text,
                    false,
                    &[change, (Look::Side, "There is more", carry_on)],
                );
            }
            Reason::Filament | Reason::Feed(_) => {
                let text = format!("The print asks for a change here. {waits}");
                self.say(
                    "Time for another filament",
                    &text,
                    false,
                    &[change, (Look::Side, "Carry on", resume)],
                );
            }
            Reason::Tool(tool) => {
                let text = "Touch it off in the app, then carry on.";
                self.say(
                    &format!("Put in tool {tool}"),
                    text,
                    false,
                    &[(Look::Main, "Carry on", resume)],
                );
            }
            Reason::Lid | Reason::Cooling => {
                let (title, text) = match reason {
                    Reason::Lid => (
                        "The lid was opened",
                        "The beam went off at once, so a short piece may not be cut. Shut it to carry on.",
                    ),
                    _ => (
                        "The laser is not cooled",
                        "Look at the chiller or the pump. The beam went off at once, so a short piece may not be cut.",
                    ),
                };
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                self.say(title, text, false, &choices);
            }
            Reason::Program if self.shop.blind(0).is_some() => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let says = self.shop.blind(0).unwrap_or_default();
                self.say("It needs your eyes", says, false, &choices);
            }
            Reason::Program if is_printer => {
                let note = match station.shows().trim_end_matches('.') {
                    "" => "A pause was planned here",
                    note => note,
                };
                self.say(
                    "The print waits for you",
                    &format!("{note}. {waits}"),
                    false,
                    &[(Look::Main, "Carry on", resume)],
                );
            }
            Reason::Program => {
                self.say(
                    "The file asks you to have a look",
                    "",
                    false,
                    &[(Look::Main, "Carry on", resume)],
                );
            }
            Reason::Door => {
                let choices = [(Look::Side, "Give up", Act::Show(Page::GiveUp))];
                let text = "Shut it, and it carries on by itself.";
                self.say("The door is open", text, false, &choices);
            }
            Reason::Power => {
                let text = "Its nozzle is off the print. It goes on by itself if the power stays.";
                let give_up = (Look::Side, "Give up", Act::Show(Page::GiveUp));
                self.say("The power is going", text, false, &[give_up]);
            }
            Reason::Sheet => {
                let text = "The nozzle did not find one. Put one on, all of the way to the back.";
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                self.say("Is there a sheet on the bed?", text, false, &choices);
            }
            Reason::Uneven => {
                let text = "It can hang itself straight: it goes all of the way down until its motors slip, which is loud. Nothing may lie below it.";
                let choices = [
                    (
                        Look::Main,
                        "Hang it straight",
                        self.command(CommandWhat::Align),
                    ),
                    (Look::Side, "Carry on", resume),
                ];
                self.say("The bed leans", text, false, &choices);
            }
            Reason::Ceiling => {
                let text = "The bed goes far up again. What is made already may run into the lid. If there is room, carry on.";
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                self.say("Is there room above?", text, false, &choices);
            }
            Reason::Dirty => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let text = "It could not get rid of what hangs on it. Wipe it with a brass brush. It is hot.";
                self.say("The nozzle is not clean", text, false, &choices);
            }
            Reason::Nozzle => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let text =
                    "Put it back into its dock. It may be hot. The head takes it again by itself.";
                self.say(
                    "There is no right nozzle in the head",
                    text,
                    false,
                    &choices,
                );
            }
            Reason::Still(which) => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let (title, text) = match which {
                    0 => (
                        "The fan for the print does not turn",
                        "Look whether something holds it.",
                    ),
                    _ => (
                        "The nozzle's own fan does not turn",
                        "The nozzle is off, so that nothing melts above it. Look whether something holds the fan.",
                    ),
                };
                self.say(title, text, false, &choices);
            }
            // Seen to above.
            Reason::Height => {}
            Reason::Crashed => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let text = "Again and again. Take away what is in its way, then carry on.";
                self.say("The head runs into something", text, false, &choices);
            }
            Reason::Returned => {
                let choices = [
                    (Look::Main, "Carry on", resume),
                    (Look::Side, "Filament", Act::Show(Page::Filament)),
                    (Look::Side, "Give up", Act::Show(Page::GiveUp)),
                ];
                let has_in = self.shop.has_in(station, status);
                let text = match has_in {
                    Some(material) => format!(
                        "{} has to come out of the nozzle. Wipe it clean, then carry on.",
                        crate::words::material(material)
                    ),
                    None => "It knows where it was. Wipe the nozzle clean, then carry on.".into(),
                };
                self.say("Ready to go on", &text, false, &choices);
            }
            Reason::Asked => {
                let name = self.making();
                let done = status.at as f32 / status.len.max(1) as f32;
                let text = format!(
                    "{}, {}% done.",
                    or(&name, "This job"),
                    (done * 100.0) as u32
                );
                let mut choices = Vec::from([(Look::Main, "Carry on", resume)]);
                if is_printer {
                    choices.push((Look::Side, "Filament", self.change()));
                }
                choices.push((Look::Side, "Give up", Act::Show(Page::GiveUp)));
                self.say("Paused", &text, false, &choices);
            }
        }
    }

    fn done(&mut self, names: &Names, ended: Ended, bed: &str, is_belt: bool) {
        let name = or(&names.part, "It");
        let (good, bad) = (self.clear(true), self.clear(false));
        if ended == Ended::Done {
            // Of several of the same, which one it belongs to.
            let whose = match names.sets {
                0 | 1 => String::new(),
                sets => format!(", for no. {} of {sets}", names.set + 1),
            };
            let text = format!("Take it off the {bed}{whose}. How did it come out?");
            return self.say(
                &format!("{name} is done"),
                &text,
                false,
                &[
                    (Look::Main, "It is good", good),
                    (Look::Side, "Make it again", bad),
                ],
            );
        }
        let why = match ended {
            Ended::Failed(trouble, line) => format!("On line {line}, {}.", words::trouble(trouble)),
            _ => "It was stopped before it was done.".into(),
        };
        let (what, label) = match is_belt {
            true => (
                "Free the nozzle if something sticks to it. Then the belt takes away what there is.",
                "Take it away",
            ),
            false => ("Take off what there is.", "It is empty"),
        };
        let failed = matches!(ended, Ended::Failed(..));
        self.say(
            &format!("{name} is not finished"),
            &format!("{why} {what}"),
            failed,
            &[(Look::Main, label, bad)],
        );
    }

    /// What to write on a roll, to be read while writing it.
    fn tag(&mut self, roll: &hs_shop::Roll) {
        let font = Font::Strong;
        let name = roll_name(&roll.id);
        let at = Rect::new(SIDE, 146, self.scene.measure(font, name) + 20, 32);
        self.scene.block(at, 6, colour::SUNK);
        self.scene
            .text(at.x + 10, at.y + 4, 200, font, colour::BRASS, name);
    }

    // ---- Changing the filament ----

    fn guide(&mut self) {
        let full = self.full();
        let Some(guide) = &self.station.guide else {
            return;
        };
        let to = guide.to.as_ref().map(words::material).unwrap_or_default();
        let leave = (Look::Side, "Leave it", self.filament(FilamentWhat::LeaveIt));
        let next = self.filament(FilamentWhat::Done);
        let old = guide.old.and_then(|id| self.shop.roll(id));
        let hot = match self.status.nozzle {
            (0, _) => self.status.heat[NOZZLE],
            (_, [now, ..]) => now,
        };
        let mut warming = None;
        match guide.step {
            Step::HeatOld | Step::HeatNew => {
                let title = match guide.step {
                    Step::HeatOld => "Warming the nozzle".into(),
                    _ => format!("Getting ready for {to}"),
                };
                let text = format!("{} of {} °C", hot as u32, guide.hot as u32);
                self.say(&title, &text, false, &[leave]);
                warming = Some(hot / guide.hot.max(1.0));
            }
            Step::Unload => {
                let text = "Keep a hand on the spool so that it does not tangle.";
                self.say("Pushing the old filament out", text, false, &[leave]);
            }
            Step::TakeAway if guide.spent && old.is_some() => {
                let text = "Pull out the piece that is left in the machine. Is anything left on the spool?";
                self.say(
                    "Take the old spool away",
                    text,
                    false,
                    &[
                        (
                            Look::Main,
                            "It is empty",
                            self.filament(FilamentWhat::TakenAway(true)),
                        ),
                        (
                            Look::Side,
                            "There is some left",
                            self.filament(FilamentWhat::TakenAway(false)),
                        ),
                    ],
                );
            }
            Step::TakeAway => {
                let tag = old.map_or(String::new(), |old| {
                    format!(" Write {} on it: it is known by that.", roll_name(&old.id))
                });
                let text =
                    format!("Pull the filament the rest of the way out, and fix its end.{tag}");
                let label = if guide.to.is_some() {
                    "It is out"
                } else {
                    "Done"
                };
                let next = match old {
                    Some(_) => self.filament(FilamentWhat::TakenAway(false)),
                    None => next,
                };
                self.say(
                    "Take the old spool away",
                    &text,
                    false,
                    &[(Look::Main, label, next), leave],
                );
                if let Some(old) = old {
                    self.tag(old);
                }
            }
            Step::PushIn => {
                let felt = match self.status.filament {
                    Some(false) => " Its switch does not feel it yet.",
                    _ => "",
                };
                let text = format!(
                    "Cut the end at a slant, and push until the machine grips it or it stops.{felt}"
                );
                self.say(
                    &format!("Push the {to} in"),
                    &text,
                    false,
                    &[(Look::Main, "It is in", next), leave],
                );
            }
            Step::Load => {
                let text = "It comes out of the nozzle in a moment. Mind your fingers: it is hot.";
                self.say(&format!("Loading the {to}"), text, false, &[leave]);
            }
            Step::Look => {
                let back = match self.status.state {
                    State::Waiting(_) => {
                        " Then pull off what hangs from the nozzle: it goes straight back to the print."
                    }
                    _ => "",
                };
                let text = format!("It should be {to} all through.{back}");
                self.say(
                    "Is it coming out clean?",
                    &text,
                    false,
                    &[
                        (Look::Main, "It is clean", next),
                        (Look::Side, "Push more", self.filament(FilamentWhat::More)),
                    ],
                );
            }
        }
        if let Some(done) = warming {
            self.scene.bar(Rect::new(SIDE, 142, full, 8), done);
        }
    }

    /// A way back, and what is asked.
    fn heading(&mut self, back: Page, title: &str) {
        self.stop();
        self.scene
            .button(Rect::new(8, 4, 68, 40), Look::Side, "Back", Act::Show(back));
        let wide = self.full() - if self.is_on() { 152 } else { 72 };
        let y = 4 + (40 - Font::Strong.line()) / 2;
        self.scene
            .text(88, y, wide, Font::Strong, colour::INK, title);
    }

    /// Whether it is only said what is in there already.
    fn is_there(&self) -> bool {
        let status = self.status;
        status.filament == Some(true)
            && self.spot == 0
            && self.on().loaded.is_none()
            && status.state == State::Idle
    }

    /// Puts this on, or says that it is.
    fn put_on(&self, material: Option<Material>, roll: Option<String>) -> Act {
        let material = material.map(|it| w::Material {
            kind: it.kind,
            colour: it.colour,
            finish: it.finish,
        });
        let roll = roll.map(w::PutOnRoll::Known);
        let spot = self.spot as u32;
        let to = w::PutOn {
            material,
            roll,
            spot,
        };
        self.filament(match self.is_there() {
            true => FilamentWhat::IsLoaded(to),
            false => FilamentWhat::Change(to),
        })
    }

    /// Rows to choose from.
    fn rows(&mut self, rows: Vec<(String, Act)>) {
        const HIGH: i32 = 36;
        for (k, (label, act)) in rows.into_iter().enumerate() {
            let at = Rect::new(8, 48 + k as i32 * (HIGH + 2), self.scene.wide() - 16, HIGH);
            let pressed = self.scene.pressed.as_ref() == Some(&act);
            let ground = if pressed {
                colour::PRESSED
            } else {
                colour::SUNK
            };
            self.scene.block(at, 8, ground);
            let y = at.y + (HIGH - Font::Small.line()) / 2;
            self.scene
                .text(at.x + 12, y, at.w - 24, Font::Small, colour::INK, &label);
            self.scene.press(at, &label, act);
        }
    }

    /// Whether there is nothing to choose from but what a new roll is made of.
    fn is_new(&self) -> bool {
        self.wanted().is_none() && self.on().loaded.is_none() && self.rolls().is_empty()
    }

    /// What it asks for in this place.
    fn wanted(&self) -> Option<&Want> {
        let wants = self.station.wants.as_ref();
        wants.filter(|want| usize::from(want.spot) == self.spot)
    }

    fn choose_place(&mut self, from: usize) {
        self.heading(Page::Home, "Which one?");
        let spots = &self.station.spots;
        let last = spots.len() <= from + 5;
        let many = if last { 5 } else { 4 };
        let mut rows: Vec<_> = (0..spots.len())
            .skip(from)
            .take(many)
            .map(|k| {
                let what = spots[k].loaded.as_ref().map(words::material);
                let what = what.unwrap_or("empty".into());
                (
                    format!("{}: {what}", spots[k].name),
                    Act::Show(Page::Into(k)),
                )
            })
            .collect();
        if !last {
            rows.push(("More".into(), Act::Show(Page::Places(from + many))));
        }
        self.rows(rows);
    }

    fn choose_filament(&mut self) {
        let (wants, there) = (self.wanted().cloned(), self.is_there());
        let loaded = self.on().loaded.clone();
        let back = match self.station.spots.len() > 1 && !self.status.job {
            true => {
                // The last page has one more.
                let from = self.spot / 4 * 4;
                let is_last = from > 0 && self.station.spots.len() == from + 1;
                Page::Places(from - if is_last { 4 } else { 0 })
            }
            false => Page::Home,
        };
        self.heading(
            back,
            if there {
                "What is in it?"
            } else {
                "What goes in?"
            },
        );
        let mut rows = Vec::new();
        if let Some(Want {
            job,
            material: wanted,
            ..
        }) = &wants
        {
            let name = self.names(job).part;
            let label = format!(
                "{}, for {}",
                words::material(wanted),
                or(&name, "the next part")
            );
            rows.push((label, self.put_on(Some(wanted.clone()), None)));
        }
        if let Some(loaded) = &loaded {
            let same = wants.as_ref().is_some_and(|want| want.material == *loaded);
            if !same {
                let label = format!("More {}", words::material(loaded));
                rows.push((label, self.put_on(Some(loaded.clone()), None)));
            }
        }
        if !self.rolls().is_empty() {
            rows.push((
                "A roll that was on before".into(),
                Act::Show(Page::Rolls(0)),
            ));
        }
        rows.push(("Another: say what it is".into(), Act::Show(Page::Kinds)));
        if let Some(loaded) = &loaded {
            let label = format!("Only take out the {}", words::material(loaded));
            rows.push((label, self.put_on(None, None)));
        }
        self.rows(rows);
    }

    /// Rolls that are on no machine: first those that are wanted, then those used last.
    fn rolls(&self) -> Vec<&hs_shop::Roll> {
        let on = |id| {
            let stations = self.shop.stations.iter();
            let mut all = stations.flat_map(|station| &station.spots);
            all.any(|spot| spot.roll == Some(id))
        };
        let rolls = self.shop.rolls().iter().rev();
        let mut rolls: Vec<_> = rolls.filter(|roll| !on(roll.id)).collect();
        let wanted = self.wanted().map(|want| &want.material);
        rolls.sort_by_key(|roll| {
            let kind = wanted.is_some_and(|it| it.kind == roll.material.kind);
            let colour = wanted.is_some_and(|it| it.colour == roll.material.colour);
            2 - u8::from(kind) - u8::from(kind && colour)
        });
        rolls
    }

    fn choose_roll(&mut self, from: usize) {
        self.heading(Page::Filament, "Which roll?");
        let rolls = self.rolls();
        let last = rolls.len() <= from + 5;
        let many = if last { 5 } else { 4 };
        let mut rows: Vec<_> = rolls
            .iter()
            .skip(from)
            .take(many)
            .map(|roll| {
                let left = words::left(roll).map_or(String::new(), |left| format!(", {left}"));
                let name = roll_name(&roll.id);
                let label = format!("{name}   {}{left}", words::material(&roll.material));
                (label, self.put_on(None, Some(name.into())))
            })
            .collect();
        if !last {
            rows.push(("More".into(), Act::Show(Page::Rolls(from + many))));
        }
        self.rows(rows);
    }

    fn choose_kind(&mut self) {
        let back = if self.is_new() {
            Page::Home
        } else {
            Page::Filament
        };
        self.heading(back, "What is it?");
        for (k, kind) in words::KINDS.iter().enumerate() {
            let (column, row) = ((k % 2) as i32, (k / 2) as i32);
            let wide = (self.scene.wide() - 12) / 2;
            let at = Rect::new(8 + column * wide, 48 + row * 48, wide - 4, 44);
            let act = Act::Show(Page::Colours(k));
            self.scene.button(at, Look::Side, kind, act);
        }
    }

    fn choose_colour(&mut self, kind: usize) {
        self.heading(Page::Kinds, "Which colour?");
        let kind = words::KINDS.get(kind).copied().unwrap_or("PLA");
        for (k, (hex, name)) in words::COLOURS.iter().enumerate() {
            let (column, row) = ((k % 4) as i32, (k / 4) as i32);
            let wide = (self.scene.wide() - 12) / 4;
            let at = Rect::new(8 + column * wide, 50 + row * 63, wide - 4, 58);
            let material = Material {
                kind: kind.into(),
                colour: (*hex).into(),
                finish: String::new(),
            };
            let act = self.put_on(Some(material), None);
            let pressed = self.scene.pressed.as_ref() == Some(&act);
            // With an edge, as black is hardly another colour than what is behind it.
            let edge = if pressed {
                colour::INK
            } else {
                colour::PRESSED
            };
            self.scene.block(at, 10, edge);
            let within = Rect::new(at.x + 2, at.y + 2, at.w - 4, at.h - 4);
            let ink = words::colour(hex).unwrap_or(colour::SUNK);
            self.scene.block(within, 8, ink);
            self.scene.press(at, name, act);
        }
    }
}

/// A name, or what to say if there is none.
fn or<'a>(name: &'a str, none: &'a str) -> &'a str {
    if name.is_empty() { none } else { name }
}
