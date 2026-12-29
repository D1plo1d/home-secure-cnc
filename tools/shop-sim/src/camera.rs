// SPDX-License-Identifier: AGPL-3.0-or-later

//! A camera in front of the first machine: it draws what the pulses have made, as somebody
//! would see it who stands there, and encodes that as a real camera does.

use crate::World;
use device_sim::camera::{Camera as Encoder, Sees};
use hs_device::film::Reel;
use image::{Rgb, RgbImage};
use std::sync::Mutex;

type Point = [f32; 3];

pub struct Camera {
    is: hs_shop::Camera,
    encoder: Encoder,
    /// The bed and everything laid down on it so far.
    drawn: RgbImage,
    /// How many lines that is, of which print.
    lines: usize,
    begun: Option<(u32, [f32; 3])>,
    /// It looks down at the table of the first machine, beside the needle.
    down: bool,
}

const WALL: Rgb<u8> = Rgb([38, 42, 50]);
const PLATE: Rgb<u8> = Rgb([66, 70, 80]);
const GRID: Rgb<u8> = Rgb([84, 89, 101]);
const METAL: Rgb<u8> = Rgb([150, 156, 168]);
const BRASS: Rgb<u8> = Rgb([214, 170, 80]);

/// Where on a picture a point of the machine is.
struct Eye {
    size: [f32; 2],
    /// The machine's size, in millimetres.
    room: [f32; 3],
}

impl Eye {
    fn see(&self, [x, y, z]: Point) -> [f32; 2] {
        let [wide, deep, _] = self.room;
        let scale = 200.0 / wide.max(deep);
        // From in front, a little to the right, looking down on the middle of the bed.
        let (x, y, z) = (
            (x - wide * 0.5) * scale,
            (y - deep * 0.5) * scale,
            z * scale - 25.0,
        );
        let turn: f32 = 0.45;
        let (x, y) = (
            x * turn.cos() - y * turn.sin(),
            x * turn.sin() + y * turn.cos(),
        );
        let tilt: f32 = 0.55;
        let (away, up) = (
            y * tilt.cos() - z * tilt.sin(),
            y * tilt.sin() + z * tilt.cos(),
        );
        let near = self.size[1] * 2.5 / (away + 420.0);
        [
            self.size[0] * 0.5 + x * near,
            self.size[1] * 0.5 - up * near,
        ]
    }
}

fn line(on: &mut RgbImage, from: [f32; 2], to: [f32; 2], thick: f32, colour: Rgb<u8>) {
    let (w, h) = (on.width() as i32, on.height() as i32);
    let long = (to[0] - from[0]).hypot(to[1] - from[1]);
    let steps = long.ceil().max(1.0) as i32;
    let half = (thick * 0.5).max(0.5);
    for i in 0..=steps {
        let part = i as f32 / steps as f32;
        let x = from[0] + (to[0] - from[0]) * part;
        let y = from[1] + (to[1] - from[1]) * part;
        for py in (y - half).round() as i32..(y + half).round() as i32 {
            for px in (x - half).round() as i32..(x + half).round() as i32 {
                if (0..w).contains(&px) && (0..h).contains(&py) {
                    on.put_pixel(px as u32, py as u32, colour);
                }
            }
        }
    }
}

/// Filled between two edges.
fn plate(on: &mut RgbImage, [a, b, c, d]: [[f32; 2]; 4], colour: Rgb<u8>) {
    let steps = (on.width() * 2) as usize;
    for i in 0..=steps {
        let part = i as f32 / steps as f32;
        let between =
            |p: [f32; 2], q: [f32; 2]| [p[0] + (q[0] - p[0]) * part, p[1] + (q[1] - p[1]) * part];
        line(on, between(a, d), between(b, c), 2.0, colour);
    }
}

impl Camera {
    /// `of`: as in `SHOP_CAMERA`.
    pub fn new(of: &str) -> Self {
        let down = of == "down";
        let of = if down { "800x600x10xjpeg" } else { of };
        let (of, is_film) = match of.strip_suffix("xjpeg") {
            Some(of) => (of, false),
            None => (of, true),
        };
        let mut sizes = of.split('x').map(|n| n.parse().expect("a number"));
        let mut size = || sizes.next().expect("SHOP_CAMERA: three numbers");
        let (width, height, rate): (u32, u32, u32) = (size(), size(), size());
        Self {
            is: hs_shop::Camera {
                width: width as u16,
                height: height as u16,
                is_film,
            },
            encoder: Encoder::new(width, height, rate, is_film),
            drawn: RgbImage::new(width, height),
            lines: 0,
            begun: None,
            down,
        }
    }

    pub fn is(&self) -> hs_shop::Camera {
        self.is
    }

    pub fn made(&mut self) -> &mut Reel {
        &mut self.encoder.reel
    }

    /// Takes the pictures that are due.
    pub fn take(&mut self, world: &Mutex<World>, gets: u32) {
        let Self {
            is,
            encoder,
            drawn,
            lines,
            begun,
            down,
        } = self;
        encoder.take(gets, |_| {
            if *down {
                let world = &mut *world.lock().expect("no panics");
                let at = world.rigs[0].machine.position();
                let table = world.table.as_mut().expect("SHOP_TABLE");
                return Sees::Drawn(table.look(false, at));
            }
            // Only for as long as it takes to look: the machines go on meanwhile.
            let (room, new, now, head, print) = {
                let world = world.lock().expect("no panics");
                let (rig, station) = (&world.rigs[0], world.shop.stations.first());
                let room = station.map_or([200.0; 3], |s| s.config.can.max);
                let print = (rig.bed.begun, room);
                let from = if *begun == Some(print) { *lines } else { 0 };
                let new = rig.bed.since(from).to_vec();
                let now = from + new.len();
                let [x, y, z, _] = rig.machine.position();
                (room, new, now, [x as f32, y as f32, z as f32], print)
            };
            let eye = Eye {
                size: [f32::from(is.width), f32::from(is.height)],
                room,
            };
            let thick = f32::from(is.height) / 360.0;
            if *begun != Some(print) {
                *begun = Some(print);
                let [wide, deep, _] = room;
                drawn.pixels_mut().for_each(|p| *p = WALL);
                let corners = [
                    [0.0, 0.0, 0.0],
                    [wide, 0.0, 0.0],
                    [wide, deep, 0.0],
                    [0.0, deep, 0.0],
                ];
                plate(drawn, corners.map(|c| eye.see(c)), PLATE);
                for i in 0..=8 {
                    let (x, y) = (wide * i as f32 / 8.0, deep * i as f32 / 8.0);
                    let across = [[0.0, y, 0.0], [wide, y, 0.0]].map(|p| eye.see(p));
                    let along = [[x, 0.0, 0.0], [x, deep, 0.0]].map(|p| eye.see(p));
                    line(drawn, across[0], across[1], thick, GRID);
                    line(drawn, along[0], along[1], thick, GRID);
                }
            }
            *lines = now;
            for [x1, y1, x2, y2, z] in new {
                // Light from the left: what goes across is darker than what goes along.
                let along = (y2 - y1).abs() / ((x2 - x1).hypot(y2 - y1) + 1e-3);
                let light = 0.62 + 0.3 * along + 0.08 * (z * 5.0).sin();
                let colour = [255.0, 122.0, 48.0].map(|c| (c * light) as u8);
                let ends = [[x1, y1, z], [x2, y2, z]].map(|p| eye.see(p));
                line(drawn, ends[0], ends[1], thick * 1.6, Rgb(colour));
            }
            let mut picture = drawn.clone();
            let [x, y, z] = head;
            let at = |dx: f32, dz: f32| eye.see([x + dx, y, z + dz]);
            // The gantry, the hot end and the nozzle.
            let bar = [[0.0, y, z + 34.0], [room[0], y, z + 34.0]].map(|p| eye.see(p));
            line(&mut picture, bar[0], bar[1], thick * 6.0, METAL);
            let block = [at(-9.0, 8.0), at(9.0, 8.0), at(9.0, 34.0), at(-9.0, 34.0)];
            plate(&mut picture, block, METAL);
            let tip = [at(-0.8, 0.0), at(0.8, 0.0), at(5.0, 8.0), at(-5.0, 8.0)];
            plate(&mut picture, tip, BRASS);
            Sees::Drawn(picture)
        });
    }
}
