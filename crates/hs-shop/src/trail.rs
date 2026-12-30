// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a print is, written down on the card about once a second, so that it can go on from
//! there after the power has gone.
//!
//! What is written of a file on the card outlasts a power cut in blocks of [`RECORD`] bytes,
//! so each of these is one, however little there is in it. They go into one of two files of
//! the machine's, and when that is full into the other, and the first is gone once there is
//! something in that. The files' numbers are always the same, so nothing else has to be kept
//! to find them.
//!
//! Nothing goes on by itself: [`Shop::take_up`] is for a person who has had a look. Until
//! then the bed can stay warm: [`Shop::bed_waits_at`].

use crate::Job;
use crate::shop::{Drive, Files, Keeps, Shop, Work};
use alloc::vec::Vec;
use core::mem::discriminant;
use hs_cnc::{
    BED, Bed, Boards, Command, Curve, Ended, Fault, Feeds, NOZZLE, Place, Refusal, State, Status,
};
use hs_wire::{self as w, Message};

/// Bytes in a record, and how many there are in a file: a megabyte, or four minutes.
const RECORD: usize = 4080;
const RECORDS: u32 = 256;
/// A step of how high a bed is said to be, in millimetres: as many places as there can be fit in a record so.
const FINE: f32 = 0.0004;
/// The first of the files' numbers: above any that is given to a file, and below those of
/// copies.
const FIRST: u32 = 0x7fff_fe00;
/// How often it is written down, in milliseconds; and how often at most, when a layer begins
/// or the print stops.
const EVERY: u32 = 1000;
const LEAST: u32 = 200;
/// For how long the nozzle's temperature has to be known before anything moves for it, in
/// milliseconds.
const SURE: u32 = 300;
/// For how long everything has to be there again before it goes on by itself, in milliseconds, and how much colder the
/// bed may be at most, °C: Prusa's.
const SETTLED: u32 = 2000;
const COLDER: f32 = 10.0;
const PATIENT: u32 = 15_000;

/// Where a print is.
#[derive(Clone, Debug)]
pub(crate) struct Trail {
    place: Place,
    /// It has not got further since a person had it go on.
    is_old: bool,
    /// The bed is not kept warm for it: the machine was stopped, or a person let it cool.
    is_off: bool,
    /// The power has just come back: the nozzle may still be hot enough to go off the print.
    is_new: bool,
    /// The power has gone, and it was known when: it may go on by itself.
    is_sure: bool,
    /// Since when its temperature is known.
    known: Option<u32>,
    /// How often it was written down, and when last.
    count: u32,
    last: Option<u32>,
    /// How high the bed is where it was measured, and which of those of `Drive::bed_measured` that is.
    heights: Vec<f32>,
    meshed: Option<u16>,
    /// What was written then.
    wrote: Option<Place>,
    laying: u32,
    state: State,
    /// Which of the two files is written, and how many records there are in it.
    which: bool,
    records: u32,
}

impl Trail {
    fn new(place: Place) -> Self {
        Self {
            place,
            is_old: false,
            is_off: false,
            is_new: false,
            is_sure: false,
            known: None,
            count: 0,
            last: None,
            heights: Vec::new(),
            meshed: None,
            wrote: None,
            laying: 0,
            state: State::Idle,
            which: false,
            records: 0,
        }
    }

    /// Whether this is worth writing down now.
    fn is_due(&self, now: u32, status: &Status) -> bool {
        if self.wrote == Some(self.place) {
            return false;
        }
        let Some(last) = self.last else {
            return true;
        };
        // The power goes, and this is where it can go on from.
        if self.place.stands.is_some() {
            return true;
        }
        let since = now.wrapping_sub(last);
        // A layer that has begun may lie where the one below it ended. That is where somebody
        // would say how high the print is, and it would be one layer off.
        let begins = self.laying != status.laying;
        let turns = discriminant(&self.state) != discriminant(&status.state);
        since >= EVERY || begins || (turns && since >= LEAST)
    }
}

/// The number of a machine's file.
fn file(no: u8, which: bool) -> u32 {
    FIRST + 2 * u32::from(no) + u32::from(which)
}

/// Whether a file with this number is one of these.
pub(crate) fn is_trail(id: u32) -> bool {
    (FIRST..FIRST + 512).contains(&id)
}

fn write(place: &Place, heights: &[f32], job: &Job, count: u32, off: bool) -> Vec<u8> {
    let known = place.mesh.filter(|bed| bed.places() == heights.len());
    let bed = known.map(|bed| w::BedShape {
        min: bed.min.into(),
        max: bed.max.into(),
        across: bed.count[0].into(),
        height: Vec::new(),
        fade: bed.fade.into(),
        fine: {
            let steps = heights
                .iter()
                .map(|height| libm::roundf(height / FINE) as i16);
            steps.flat_map(i16::to_le_bytes).collect()
        },
        between: bed.curve.between.map(u32::from).into(),
        tension: bed.curve.tension,
        target: bed.target,
        shift: bed.shift.into(),
    });
    let trail = w::Trail {
        count,
        file: job.file,
        token: job.token,
        at: place.at,
        len: place.len,
        heat: place.heat.into(),
        fan: place.fan,
        speed: place.speed,
        zero: place.zero.into(),
        bed,
        off,
        made: place.made.concat(),
        z: place.z,
        raised: place.raised,
        stands: place.stands,
        left_out: {
            let all = place.left_out.iter().flatten();
            all.flat_map(|(object, at)| [*object, *at]).collect()
        },
        head: place.head.into(),
        heads: place.heads.into(),
        feeds: place.feeds.map(|feeds| w::Feeds {
            from: feeds.from.iter().copied().map(u32::from).collect(),
            first: feeds.first.into(),
            opens: feeds.opens,
            by_hand: feeds.by_hand,
        }),
    };
    let mut bytes = trail.to_delimited();
    bytes.resize(RECORD, 0);
    bytes
}

fn read(bytes: &[u8]) -> Option<(w::Trail, Place, Vec<f32>)> {
    let trail = w::Trail::decode_delimited(bytes)?;
    let mut heights = Vec::new();
    let mesh = match &trail.bed {
        None => None,
        Some(bed) => {
            heights = match bed.fine.is_empty() {
                true => bed.height.clone(),
                false => {
                    let steps = bed.fine.as_chunks().0.iter();
                    steps
                        .map(|step| f32::from(i16::from_le_bytes(*step)) * FINE)
                        .collect()
                }
            };
            let across = u16::try_from(bed.across)
                .ok()
                .filter(|across| *across > 0)?;
            let along = u16::try_from(heights.len() / usize::from(across)).ok()?;
            let pair = |of: &[f32]| <[f32; 2]>::try_from(of).ok();
            Some(Bed {
                min: pair(&bed.min)?,
                max: pair(&bed.max)?,
                count: [across, along],
                curve: Curve {
                    between: match bed.between[..] {
                        [x, y] => [u8::try_from(x).ok()?, u8::try_from(y).ok()?],
                        _ => Curve::USUAL.between,
                    },
                    tension: bed.tension,
                },
                fade: pair(&bed.fade)?,
                target: bed.target,
                shift: bed.shift[..].try_into().unwrap_or_default(),
            })
        }
    };
    let heat: [f32; 2] = trail.heat[..].try_into().ok()?;
    let feeds = match &trail.feeds {
        None => None,
        Some(feeds) => {
            let from: Option<Vec<u8>> = { feeds.from.iter() }
                .map(|at| u8::try_from(*at).ok())
                .collect();
            Some(Feeds {
                from: from?.try_into().ok()?,
                first: feeds.first.try_into().ok()?,
                opens: feeds.opens,
                by_hand: feeds.by_hand,
            })
        }
    };
    let place = Place {
        at: trail.at,
        len: trail.len,
        heat,
        head: trail.head.try_into().ok()?,
        heads: match &trail.heads[..] {
            // From before there were several.
            [] => core::array::from_fn(|i| if i == 0 { heat[NOZZLE] } else { 0.0 }),
            heads => heads.try_into().ok()?,
        },
        feeds,
        fan: trail.fan,
        speed: trail.speed,
        zero: trail.zero[..].try_into().ok()?,
        mesh,
        made: [
            trail.made.get(..3)?.try_into().ok()?,
            trail.made.get(3..)?.try_into().ok()?,
        ],
        z: trail.z,
        raised: trail.raised,
        stands: trail.stands,
        left_out: {
            let mut all = trail.left_out.as_chunks().0.iter();
            core::array::from_fn(|_| all.next().map(|[object, at]| (*object, *at)))
        },
    };
    Some((trail, place, heights))
}

impl<F: Files> Shop<F> {
    /// Notes where the print is that a machine makes.
    pub(crate) fn note_place(&mut self, i: usize, job: &Job, status: &Status, drive: &dyn Drive) {
        let Some(place) = drive.place() else {
            return;
        };
        let now = self.now;
        let station = &mut self.stations[i];
        let trail = station.trail.get_or_insert_with(|| Trail::new(place));
        (trail.place, trail.is_old, trail.is_off) = (place, false, false);
        (trail.is_sure, trail.known) = (place.stands.is_some(), None);
        drive.bed_measured(trail.meshed, &mut |no, _, heights| {
            (trail.meshed, trail.heights) = (Some(no), heights.into());
        });
        if self.files.keeps() != Keeps::Lasting || !trail.is_due(now, status) {
            return;
        }
        // Whatever comes of it: a card that is full is asked again in a second.
        trail.last = Some(now);
        (trail.laying, trail.state) = (status.laying, status.state);
        self.write_place(i, job);
    }

    /// Writes down what is known of it.
    fn write_place(&mut self, i: usize, job: &Job) {
        let station = &mut self.stations[i];
        let no = station.no;
        let Some(trail) = &mut station.trail else {
            return;
        };
        let place = trail.place;
        let mut new = false;
        if trail.records == 0 {
            if !self
                .files
                .create(file(no, trail.which), RECORDS * RECORD as u32)
            {
                return;
            }
            new = true;
        }
        let id = file(no, trail.which);
        let bytes = write(&place, &trail.heights, job, trail.count + 1, trail.is_off);
        let at = trail.records * RECORD as u32;
        if !(self.files.write(id, at, &bytes) && self.files.save(id)) {
            // What there is of it may still be good, so the next goes into the other.
            trail.which ^= !new;
            trail.records = 0;
            return;
        }
        trail.count += 1;
        trail.records += 1;
        trail.wrote = Some(place);
        if new {
            // The other was good until now.
            self.files.remove(file(no, !trail.which));
        }
        if trail.records == RECORDS {
            (trail.records, trail.which) = (0, !trail.which);
        }
    }

    /// A machine's print is over, or begins.
    pub(crate) fn forget_place(&mut self, i: usize) {
        let station = &mut self.stations[i];
        station.trail = None;
        if self.files.keeps() == Keeps::Lasting {
            let no = station.no;
            self.files.remove(file(no, false));
            self.files.remove(file(no, true));
        }
    }

    /// What was made has ended: whether it can go on is only known for longer if the machine
    /// stopped, or had not yet found its place again.
    pub(crate) fn ends_at(&mut self, i: usize, ended: Ended, status: &Status) {
        let old = self.stations[i].trail.as_ref().is_some_and(|t| t.is_old);
        let stopped = matches!(status.state, State::Stopped(_));
        if ended != Ended::Cancelled || !(old || stopped) {
            self.forget_place(i);
        } else if stopped && !self.lost_power(i, status) {
            self.let_cool(i);
        }
    }

    /// The bed is not kept warm any more for what could go on, also after a restart.
    pub(crate) fn let_cool(&mut self, i: usize) {
        let station = &mut self.stations[i];
        let (Some(job), Some(trail)) = (station.work.job(), &mut station.trail) else {
            return;
        };
        if !core::mem::replace(&mut trail.is_off, true) {
            if self.files.keeps() == Keeps::Lasting {
                self.write_place(i, &job);
            }
            self.changed();
        }
    }

    /// How hot the bed of a machine stays until somebody says whether a print goes on that
    /// the power has cut short, °C: as in a pause, unless a person does not want that
    /// ([`Station::bed_rests`](crate::Station)), and never hotter than the print had it.
    pub fn bed_waits_at(&self, i: usize) -> Option<f32> {
        let station = self.stations.get(i).filter(|_| self.can_go_on(i))?;
        let trail = station.trail.as_ref().filter(|trail| !trail.is_off)?;
        let to = station.bed_rests.min(trail.place.heat[BED]);
        (to > 0.0).then_some(to)
    }

    /// Keeps it at that. Nothing else gets warm by itself.
    pub(crate) fn rest_bed(&mut self, i: usize, drive: &mut dyn Drive) {
        let status = drive.status();
        if matches!(status.state, State::Stopped(_))
            && self.can_go_on(i)
            && !self.lost_power(i, &status)
        {
            // Somebody has pressed Stop, or a heater did not do as it should.
            self.let_cool(i);
        }
        let to = self.bed_waits_at(i).unwrap_or(0.0);
        if status.state != State::Idle || status.job {
            return;
        }
        // Whether it goes on by itself depends on how warm the bed still is, so nothing warms it before that is known.
        let is_open = self.stations[i].trail.as_ref().is_some_and(|it| it.is_sure);
        if is_open && self.can_go_on(i) {
            return;
        }
        if status.bed_rests != to {
            let _ = drive.command(Command::BedRests(to));
        } else if to > 0.0 && status.tired && status.heat_target[BED] == 0.0 {
            // Nobody has come for a day. It does not get warm again after another restart either.
            self.let_cool(i);
        }
    }

    /// Right after the power has come back: takes the nozzle off the print while that is still
    /// soft, if a person wants that ([`Station::parks`](crate::Station)). It is seen to once:
    /// later somebody may warm the nozzle by hand, and does not expect it to move.
    pub(crate) fn put_aside(&mut self, i: usize, drive: &mut dyn Drive) {
        let can = self.can_go_on(i);
        let (now, station) = (self.now, &mut self.stations[i]);
        let (Some(job), Some(trail)) = (station.work.job(), &mut station.trail) else {
            return;
        };
        if let Some(put) = drive.place()
            && can
            && put.at == trail.place.at
            && put.raised > 0.0
            && trail.place.raised == 0.0
        {
            // It is next to it now. That is worth knowing if the power goes again.
            trail.place.raised = put.raised;
            if self.files.keeps() == Keeps::Lasting {
                self.write_place(i, &job);
            }
            self.changed();
            return;
        }
        if !trail.is_new {
            return;
        }
        let status = drive.status();
        let nozzle = status.heat[NOZZLE];
        if !can || trail.is_off || trail.place.raised > 0.0 || station.parks <= 0.0 {
            trail.is_new = false;
        } else if station.installed && status.state == State::Idle && nozzle > 0.0 {
            // One reading may be wrong.
            let known = *trail.known.get_or_insert(now);
            if now.wrapping_sub(known) >= SURE {
                trail.is_new = false;
                let warm = trail.place.heat[NOZZLE] - station.parks;
                // It is too cold, or cannot: then it stays where it is.
                let _ = drive.put_aside(&trail.place, &trail.heights, warm);
            }
        }
    }

    /// Whether a machine has stopped as its board has gone with the power, and that was known before.
    fn lost_power(&self, i: usize, status: &Status) -> bool {
        let trail = self.stations.get(i).and_then(|s| s.trail.as_ref());
        matches!(status.state, State::Stopped(Fault::Board(..)))
            && trail.is_some_and(|it| it.is_sure)
    }

    /// The power is back, and the nozzle was off the print before it went, at a height that is known. So nothing has
    /// happened to that, and nobody is needed: it goes on by itself unless the bed has got cold, as with Prusa's firmware.
    /// Then what is on it may have come off.
    pub(crate) fn goes_on(&mut self, i: usize, drive: &mut dyn Drive) {
        if !self.can_go_on(i) {
            return;
        }
        let status = drive.status();
        let is_lost = self.lost_power(i, &status);
        let now = self.now;
        let station = &mut self.stations[i];
        let installed = station.installed;
        let Some(trail) = station.trail.as_mut().filter(|trail| trail.is_sure) else {
            return;
        };
        let is_there = matches!(status.boards, Boards::None | Boards::Ready) && !status.cut;
        if !is_there || !installed || !(is_lost || status.state == State::Idle) {
            trail.known = None;
            return;
        }
        let since = now.wrapping_sub(*trail.known.get_or_insert(now));
        if since < SETTLED {
            return;
        }
        if is_lost {
            let _ = drive.command(Command::Clear);
            return;
        }
        let wanted = trail.place.heat[BED];
        if wanted - status.heat[BED] >= COLDER {
            // What a sensor says at first may be too low.
            if since < PATIENT {
                return;
            }
            // Somebody has to have a look.
            trail.is_sure = false;
            self.let_cool(i);
        } else {
            // With its door open, say, it is tried again.
            let _ = self.take_up(i, drive);
        }
    }

    /// Whether the nozzle is off the print already that could go on.
    pub fn is_aside(&self, i: usize) -> bool {
        let trail = self.stations.get(i).and_then(|s| s.trail.as_ref());
        self.can_go_on(i) && trail.is_some_and(|trail| trail.place.raised > 0.0)
    }

    /// After a restart: finds out where the print was that is on a machine's bed.
    pub(crate) fn restore_place(&mut self, i: usize, job: &Job, there: &[(u32, u32)]) {
        let no = self.stations[i].no;
        let cut = self.files.cut();
        let mut best: Option<(w::Trail, Place, Vec<f32>, bool)> = None;
        for which in [false, true] {
            let id = file(no, which);
            let find = |all: &[(u32, u32)]| all.iter().find(|(there, _)| *there == id).copied();
            let whole = find(there);
            let Some((_, len)) = whole.or_else(|| find(&cut)) else {
                continue;
            };
            if whole.is_none() && !self.files.rescue(id) {
                continue;
            }
            // The last that can be read.
            let mut bytes = alloc::vec![0; RECORD];
            let known = (0..len / RECORD as u32).rev().take(3).find_map(|at| {
                let count = self.files.read(id, at * RECORD as u32, &mut bytes);
                read(bytes.get(..count).filter(|b| b.len() == RECORD)?)
            });
            if let Some((trail, place, heights)) = known
                && (trail.file, trail.token) == (job.file, job.token)
                && there.contains(&(job.file, place.len))
                && best
                    .as_ref()
                    .is_none_or(|(other, ..)| trail.count > other.count)
            {
                best = Some((trail, place, heights, which));
            }
        }
        match best {
            None => self.forget_place(i),
            Some((trail, place, heights, which)) => {
                self.stations[i].trail = Some(Trail {
                    is_old: true,
                    is_off: trail.off,
                    is_new: true,
                    is_sure: place.stands.is_some() && !trail.off,
                    count: trail.count,
                    heights,
                    wrote: Some(place),
                    // This one stays until there is something in the other.
                    which: !which,
                    ..Trail::new(place)
                });
            }
        }
    }

    /// Whether what a machine had begun on could go on from where the power went, or where
    /// it stopped.
    pub fn can_go_on(&self, i: usize) -> bool {
        self.stations.get(i).is_some_and(|station| {
            matches!(station.work, Work::Done(_, Ended::Cancelled))
                && station.trail.is_some()
                && self.keeps != Keeps::Lost
        })
    }

    /// How much of it is done, from 0 to 1.
    pub fn got_to(&self, i: usize) -> Option<f32> {
        let trail = self.stations.get(i)?.trail.as_ref()?;
        Some(trail.place.at as f32 / trail.place.len.max(1) as f32)
    }

    /// A person has seen that what is on the bed still sticks to it, and that nothing is in
    /// the way: has the machine find its place, and go on when they say so.
    pub fn take_up(&mut self, i: usize, drive: &mut dyn Drive) -> Result<(), Refusal> {
        if !self.can_go_on(i) {
            return Err(Refusal::Nothing);
        }
        let station = &mut self.stations[i];
        if station.guide.is_some() || !station.installed {
            return Err(Refusal::Busy);
        }
        let (Some(job), Some(trail)) = (station.work.job(), &mut station.trail) else {
            return Err(Refusal::Nothing);
        };
        drive.return_to(&trail.place, &trail.heights)?;
        (trail.is_old, trail.is_off, trail.is_new) = (true, false, false);
        trail.is_sure = false;
        station.work = Work::Making(job);
        // From now on that is not true any more.
        trail.place.stands = None;
        if core::mem::take(&mut trail.place.raised) > 0.0 && self.files.keeps() == Keeps::Lasting {
            // It goes back over the print.
            self.write_place(i, &job);
        }
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_it_wrote() {
        // As many as there can be.
        let count = [40, 40];
        let heights: Vec<f32> = (0..1600)
            .map(|i| 0.01 * (i % 40) as f32 - 0.03 * (i / 40) as f32)
            .collect();
        let mesh = Some(Bed {
            min: [10.0, 12.0],
            max: [200.0, 210.0],
            count,
            curve: Curve {
                between: [2, 3],
                tension: Some(0.3),
            },
            fade: [1.0, 10.0],
            target: None,
            shift: [0.5, 0.0, 1.0],
        });
        let job = Job {
            home: crate::HERE,
            token: 77,
            package: 3,
            part: 0,
            set: 0,
            file: 12,
        };
        for mesh in [None, mesh] {
            let place = Place {
                at: 123_456,
                len: 9_000_000,
                heat: [215.0, 60.0],
                head: 1,
                heads: [180.0, 215.0, 0.0, 0.0],
                feeds: mesh.map(|_| Feeds {
                    from: core::array::from_fn(|i| 15 - i as u8),
                    first: 3,
                    opens: true,
                    by_hand: true,
                }),
                fan: 0.5,
                speed: 1.2,
                zero: [0.0, 1.0, 0.2],
                mesh,
                made: [[10.0, 20.0, 0.2], [30.0, 40.0, 5.0]],
                z: 4.8,
                raised: 10.0,
                stands: mesh.map(|_| 14.25),
                left_out: core::array::from_fn(|i| (i < 2).then_some((7 + i as u32, 99))),
            };
            let bytes = write(&place, &heights, &job, 9, mesh.is_some());
            assert_eq!(bytes.len(), RECORD);
            let (trail, back, known) = read(&bytes).unwrap();
            assert_eq!((trail.count, trail.file, trail.token), (9, 12, 77));
            assert_eq!(trail.off, mesh.is_some());
            assert_eq!(
                (back.at, back.len, back.heat),
                (place.at, place.len, place.heat)
            );
            assert_eq!((back.fan, back.speed, back.zero), (0.5, 1.2, place.zero));
            assert_eq!((back.made, back.z, back.raised), (place.made, 4.8, 10.0));
            assert_eq!(back.stands, place.stands);
            assert_eq!(back.left_out, place.left_out);
            assert_eq!((back.head, back.heads), (place.head, place.heads));
            assert_eq!(back.feeds, place.feeds);
            assert_eq!(back.mesh, mesh);
            let mut all = heights.iter().zip(&known);
            assert!(all.all(|(a, b)| (a - b).abs() < 2.1e-4));
            assert_eq!(known.len(), if mesh.is_some() { 1600 } else { 0 });
        }
        assert!(read(&[0; RECORD]).is_none());
        assert!(!is_trail(file(0, false) - 1) && is_trail(file(255, true)));
        assert!(file(255, true) < crate::share::COPY);
    }
}
