// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screen, the knob and a finger on one of Prusa's printers, drawn and read by Klipper's own code for boards on a main board
//! that is not there: `tools/own-board/build.sh prusa`. What the display then has is what it was meant to have.

use hs_boards::{FRONT, Stroke, Wiring};
use hs_cnc::{Answer, Ask, Boards, Command, Place, Refusal, State, Status};
use hs_screen::OnFront;
use hs_shop::{Drive, Memory, Shop, StationConfig, Work};
use motion_sim::board::{Sim, built};
use motion_sim::front::Front;
use motion_sim::machine::Machine;

const ONE: &str = include_str!("../../../tools/printers/prusa/coreone.cfg");
const SAYS: &str = include_str!("../../../tools/printers/prusa/gcode.cfg");
const WIDE: usize = FRONT[0] as usize;

struct Rig(Machine);

impl Drive for Rig {
    fn status(&self) -> Status {
        self.0.controller.status()
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.0.controller.command(command)
    }
    fn wants(&self) -> Option<(u32, usize)> {
        self.0.controller.wants()
    }
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.0.controller.feed(at, bytes)
    }
    fn place(&self) -> Option<Place> {
        self.0.controller.place()
    }
    fn return_to(&mut self, place: &Place, _: &[f32]) -> Result<(), Refusal> {
        self.0.controller.return_to(place)
    }
    fn asks(&self) -> Option<Ask> {
        self.0.controller.asks()
    }
    fn answer(&mut self, id: u32, answer: Answer<'_>) {
        self.0.controller.answer(id, answer);
    }
}

struct Stage {
    rig: Rig,
    shop: Shop<Memory>,
    screen: OnFront,
    bytes: usize,
}

/// A display that was told this.
fn draw(all: &[Stroke], shown: &mut [u8]) {
    for Stroke { at, ground, ink } in all {
        let [x, y, w, h] = at.map(usize::from);
        let mut pixels = (0..w * h).map(|i| 3 * ((y + i / w) * WIDE + x + i % w));
        let Some((ink, bytes)) = ink else {
            pixels.for_each(|at| shown[at..at + 3].copy_from_slice(ground));
            continue;
        };
        for byte in bytes {
            let level = i32::from(byte >> 4);
            let is: [u8; 3] = std::array::from_fn(|i| {
                let [from, to] = [ground[i], ink[i]].map(i32::from);
                (from + (to - from) * level / 15) as u8
            });
            for at in pixels.by_ref().take(usize::from(byte & 15) + 1) {
                shown[at..at + 3].copy_from_slice(&is);
            }
        }
    }
}

impl Stage {
    fn new() -> Option<Self> {
        let Some(path) = built() else {
            assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
            return None;
        };
        let text = format!("{ONE}\n{SAYS}");
        let mut out = None;
        let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
        let boards = Sim::new(&path, settings, wiring, 0);
        let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
        machine.set_macros(&text).expect("the macros make sense");
        let [name, model, cura, slicing] = ["Ada", "COREONE", "", ""].map(String::from);
        let config = StationConfig::read(name, model, cura, slicing, text).unwrap();
        let mut shop = Shop::new(vec![config], Memory::new(1 << 20));
        shop.stations[0].work = Work::Clear;
        Some(Self {
            rig: Rig(machine),
            shop,
            screen: OnFront::default(),
            bytes: 0,
        })
    }

    fn front(&mut self) -> &mut Front {
        let boards = self.rig.0.boards.as_mut().unwrap();
        boards.front().expect("it has one")
    }

    fn run(&mut self, ms: u32) {
        for _ in 0..ms {
            self.rig.0.step();
            let now = self.rig.0.ms;
            let boards = &self.rig.0.boards.as_ref().unwrap().boards;
            let Some(front) = boards.front().filter(|_| now.is_multiple_of(5)) else {
                continue;
            };
            let drives: &mut [&mut dyn Drive] = &mut [&mut self.rig];
            if let Some(draw) = self.screen.go_on(now, front, &mut self.shop, drives) {
                let bytes = draw.strokes.iter();
                let bytes = bytes.map(|s| s.ink.as_ref().map_or(0, |ink| ink.1.len()));
                self.bytes += 24 * draw.strokes.len() + bytes.sum::<usize>();
                let boards = &mut self.rig.0.boards.as_mut().unwrap().boards;
                boards.draw(draw.strokes, draw.begun, draw.light);
            }
        }
    }

    /// Whether the display has what is on the screen, and nobody did anything wrong with it.
    fn is_right(&mut self) {
        let mut want = vec![0; 3 * WIDE * usize::from(FRONT[1])];
        let scene = self.screen.panel.scene();
        for band in 0..scene.bands() {
            draw(&scene.strokes(band), &mut want);
        }
        let front = self.front();
        let is = front.picture();
        let other = is.iter().zip(&want).filter(|(a, b)| a != b).count();
        // To look at it: `SCREENS=<directory>`.
        if let Ok(dir) = std::env::var("SCREENS") {
            let mut file = b"P6 480 320 255\n".to_vec();
            file.extend(&is);
            std::fs::write(format!("{dir}/front.ppm"), file).unwrap();
        }
        assert_eq!((other, front.wrong()), (0, 0));
        assert!(front.most() < 400, "{}", front.most());
    }

    fn says(&self) -> String {
        let scene = self.screen.panel.scene();
        scene.words().collect::<Vec<_>>().join(" ")
    }

    fn until(&mut self, ms: u32, what: &str, is_so: impl Fn(&Self) -> bool) {
        for _ in 0..ms / 10 {
            if is_so(self) {
                return;
            }
            self.run(10);
        }
        panic!("not {what}: {} {:?}", self.says(), self.rig.status());
    }

    fn is_ready(&self) -> bool {
        self.rig.status().boards == Boards::Ready
    }

    /// Where a button is.
    fn button(&self, label: &str) -> (u16, u16) {
        let mut all = self.screen.panel.scene().buttons.iter();
        let button = all.find(|button| button.label == label);
        button
            .unwrap_or_else(|| panic!("no {label}: {}", self.says()))
            .middle()
    }

    fn plug(&mut self, is_in: bool) {
        self.rig.0.boards.as_mut().unwrap().plugged = is_in;
    }
}

#[test]
fn it_shows_how_the_printer_stands_and_is_used() {
    let Some(mut stage) = Stage::new() else {
        return;
    };
    stage.until(20_000, "ready", Stage::is_ready);
    assert_eq!(stage.front().light(), 0);
    let since = stage.rig.0.ms;
    stage.until(5_000, "drawn", |stage| stage.bytes > 0);
    let begins = stage.rig.0.ms - since;
    let is_done = |stage: &Stage| {
        let boards = &stage.rig.0.boards.as_ref().unwrap().boards;
        stage.bytes > 8000 && boards.front().is_some_and(|front| front.is_done)
    };
    stage.until(3_000, "done", is_done);
    let ends = stage.rig.0.ms - since;
    println!("from {begins} to {ends} ms, {} bytes", stage.bytes);
    assert!(ends - begins < 800, "{ends}");
    stage.run(50);
    stage.is_right();
    assert_eq!(stage.front().light(), 255);
    assert!(stage.says().contains("Say what it is"), "{}", stage.says());

    // Somebody turns and presses the knob. The first click shows where it is.
    stage.front().turn(1);
    stage.run(500);
    stage.is_right();
    stage.front().press();
    stage.run(1000);
    assert!(stage.says().contains("What is it?"), "{}", stage.says());
    stage.front().turn(1);
    stage.run(1000);
    stage.is_right();
    stage.front().press();
    stage.run(1000);
    assert!(stage.says().contains("Which colour?"), "{}", stage.says());

    // Or a finger.
    let at = stage.button("white");
    stage.front().touch(Some(at));
    stage.run(200);
    stage.front().touch(None);
    stage.run(1500);
    let loaded = stage.shop.stations[0].spots[0].loaded.clone();
    let loaded = loaded.expect("it is known now");
    assert_eq!((&*loaded.kind, &*loaded.colour), ("PETG", "#ffffff"));
    stage.is_right();
    let at = stage.button("Change the filament");
    stage.front().touch(Some(at));
    stage.run(100);
    stage.front().touch(None);
    stage.run(1500);
    assert!(stage.says().contains("What goes in?"), "{}", stage.says());
    // One that slides off does nothing.
    let at = stage.button("Only take out the white PETG");
    stage.front().touch(Some(at));
    stage.run(200);
    stage.front().touch(Some((400, 300)));
    stage.run(200);
    stage.front().touch(None);
    stage.run(1000);
    assert!(stage.says().contains("What goes in?"), "{}", stage.says());
    for label in ["Another: say what it is", "PLA", "red"] {
        let at = stage.button(label);
        stage.front().touch(Some(at));
        stage.run(100);
        stage.front().touch(None);
        stage.run(1000);
    }
    assert!(stage.shop.stations[0].guide.is_some(), "{}", stage.says());
    stage.is_right();
    assert!(stage.rig.status().heat_target[0] > 200.0);
    // What is on is stopped by the button for that.
    let at = stage.button("Stop");
    stage.front().touch(Some(at));
    stage.run(150);
    stage.front().touch(None);
    stage.run(300);
    assert!(matches!(stage.rig.status().state, State::Stopped(_)));
}

#[test]
fn nothing_is_held_up_by_it() {
    let Some(mut stage) = Stage::new() else {
        return;
    };
    // Nothing feels a finger: it is looked for now and then, and all else goes on.
    stage.front().feels(false);
    stage.until(20_000, "ready", Stage::is_ready);
    let mut gcode = String::from("G28\nG1 X20 Y20 Z5 F9000\n");
    for i in 0..60 {
        let (far, by) = (if i % 2 == 0 { 220 } else { 20 }, 20 + 3 * i);
        gcode += &format!("G1 X{far} Y{by} F21000\nG1 X{by} Y{far} F21000\n");
    }
    stage.rig.0.start(&gcode);
    let mut anew = 0;
    while stage.rig.status().state != State::Idle {
        if stage.rig.0.ms / 500 > anew {
            anew = stage.rig.0.ms / 500;
            // All of it is drawn again and again.
            stage.screen = OnFront::default();
        }
        stage.run(5);
        assert!(stage.rig.0.ms < 300_000);
    }
    let status = stage.rig.status();
    assert_eq!(status.ended, Some(hs_cnc::Ended::Done), "{status:?}");
    println!("{} ms, {} bytes", stage.rig.0.ms, stage.bytes);
    assert!(stage.bytes > 80_000);
    stage.run(2000);
    stage.is_right();
}

#[test]
fn it_begins_anew_with_its_board() {
    let Some(mut stage) = Stage::new() else {
        return;
    };
    stage.until(20_000, "ready", Stage::is_ready);
    stage.run(3000);
    stage.is_right();
    stage.plug(false);
    stage.run(8000);
    stage.plug(true);
    stage.until(30_000, "ready again", Stage::is_ready);
    stage.run(4000);
    stage.is_right();
    // After ten minutes with nothing to do it is dark, and lit by whoever comes.
    let _ = stage.rig.command(Command::Clear);
    stage.run(605_000);
    assert_eq!(stage.front().light(), 0, "{}", stage.says());
    stage.front().turn(1);
    stage.run(500);
    assert_eq!(stage.front().light(), 255);
    stage.is_right();
}
