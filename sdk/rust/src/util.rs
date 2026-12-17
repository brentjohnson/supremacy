//! Helpers most bots need: tracking moving targets, leading shots, checking
//! the line of fire, and packing radio messages.

use crate::{BLAST_RADIUS, Kind, LOB_FLIGHT, SHELL_SPEED, TICKS_PER_SECOND, Vec2};

/// Longest time [`Track::predict`] extrapolates past a sighting, seconds.
pub const MAX_EXTRAPOLATION: f32 = 1.5;

/// What a unit believes about another unit, from its own scans or reports.
#[derive(Clone, Copy, Debug)]
pub struct Track {
    pub id: u32,
    pub kind: Kind,
    pub pos: Vec2,
    /// Estimated velocity, m/s.
    pub vel: Vec2,
    /// Tick of the latest sighting.
    pub seen: u32,
}

impl Track {
    pub fn new(id: u32, kind: Kind, pos: Vec2, tick: u32) -> Self {
        Track {
            id,
            kind,
            pos,
            vel: Vec2::default(),
            seen: tick,
        }
    }

    /// Records a new sighting and updates the velocity estimate.
    pub fn update(&mut self, pos: Vec2, tick: u32) {
        if tick > self.seen {
            let dt = (tick - self.seen) as f32 / TICKS_PER_SECOND;
            let v = (pos - self.pos) * (1.0 / dt);
            // Fresh sightings get most of the weight; stale gaps are trusted less.
            let k = if tick - self.seen <= 5 { 0.6 } else { 1.0 };
            self.vel = self.vel * (1.0 - k) + v * k;
            self.seen = tick;
        }
        self.pos = pos;
    }

    /// Where the unit should be at `tick`, assuming constant velocity for at
    /// most [`MAX_EXTRAPOLATION`] seconds after the last sighting.
    pub fn predict(&self, tick: u32) -> Vec2 {
        let dt = (tick.saturating_sub(self.seen) as f32 / TICKS_PER_SECOND).min(MAX_EXTRAPOLATION);
        self.pos + self.vel * dt
    }

    pub fn age(&self, tick: u32) -> u32 {
        tick.saturating_sub(self.seen)
    }
}

/// Where to aim from `from` so a shell meets a target now at `pos` moving at
/// `vel` m/s.
pub fn lead(from: Vec2, pos: Vec2, vel: Vec2) -> Vec2 {
    let mut aim = pos;
    for _ in 0..4 {
        let t = from.dist(aim) / SHELL_SPEED;
        aim = pos + vel * t;
    }
    aim
}

/// Where to lob a shell at a unit now at `pos` moving at `vel` (m/s): where
/// it will be when the shell bursts. Includes the tick between firing and
/// the shell's first move.
pub fn lob_lead(pos: Vec2, vel: Vec2) -> Vec2 {
    pos + vel * (LOB_FLIGHT + 1.0 / TICKS_PER_SECOND)
}

/// True if no friendly position (with its unit radius, `margin`) is inside
/// the blast of a shell landing at `at`.
pub fn blast_clear(at: Vec2, friends: &[Vec2], margin: f32) -> bool {
    friends.iter().all(|&f| f.dist(at) - margin >= BLAST_RADIUS)
}

/// Distance from `p` to the segment `a..b`.
pub fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    let t = if len2 == 0.0 {
        0.0
    } else {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    };
    p.dist(a + ab * t)
}

/// True if no friendly position lies within `margin` meters of the shot
/// from `from` to `to`.
pub fn line_clear(from: Vec2, to: Vec2, friends: &[Vec2], margin: f32) -> bool {
    friends
        .iter()
        .all(|&f| f.dist(from) < 0.5 || dist_to_segment(f, from, to) > margin)
}

/// Packs values into a radio message.
#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Writer::default()
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    /// A position, to the nearest centimeter.
    pub fn pos(&mut self, p: Vec2) -> &mut Self {
        self.i32((p.x * 100.0).round() as i32)
            .i32((p.y * 100.0).round() as i32)
    }
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Reads values written by [`Writer`]. Every read returns `None` past the end.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, at: 0 }
    }
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let s = self.data.get(self.at..self.at + N)?;
        self.at += N;
        s.try_into().ok()
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take::<2>().map(u16::from_le_bytes)
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.take::<4>().map(i32::from_le_bytes)
    }
    pub fn pos(&mut self) -> Option<Vec2> {
        Some(Vec2::new(
            self.i32()? as f32 / 100.0,
            self.i32()? as f32 / 100.0,
        ))
    }
    pub fn remaining(&self) -> usize {
        self.data.len() - self.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lob_lead_aims_at_the_blast_time() {
        let p = lob_lead(Vec2::new(100.0, 100.0), Vec2::new(10.0, 0.0));
        assert!((p.x - 120.5).abs() < 1e-3 && p.y == 100.0, "{p:?}");
    }

    #[test]
    fn blast_clear_keeps_friends_out_of_the_blast() {
        let at = Vec2::new(0.0, 0.0);
        assert!(blast_clear(at, &[Vec2::new(20.0, 0.0)], 3.0));
        assert!(!blast_clear(at, &[Vec2::new(17.0, 0.0)], 3.0));
        assert!(blast_clear(at, &[], 3.0));
    }

    #[test]
    fn codec_round_trips() {
        let mut w = Writer::new();
        w.u8(7).u16(513).i32(-42).pos(Vec2::new(12.34, -5.0));
        let mut r = Reader::new(&w.buf);
        assert_eq!(r.u8(), Some(7));
        assert_eq!(r.u16(), Some(513));
        assert_eq!(r.i32(), Some(-42));
        assert_eq!(r.pos(), Some(Vec2::new(12.34, -5.0)));
        assert_eq!(r.u8(), None);
    }

    #[test]
    fn lead_hits_a_moving_target() {
        let from = Vec2::new(0.0, 0.0);
        let pos = Vec2::new(150.0, 0.0);
        let vel = Vec2::new(0.0, 10.0);
        let aim = lead(from, pos, vel);
        let t = from.dist(aim) / SHELL_SPEED;
        assert!((pos + vel * t).dist(aim) < 0.05);
    }

    #[test]
    fn line_of_fire() {
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(100.0, 0.0);
        assert!(!line_clear(a, b, &[Vec2::new(50.0, 2.0)], 5.0));
        assert!(line_clear(
            a,
            b,
            &[Vec2::new(50.0, 8.0), Vec2::new(-10.0, 0.0)],
            5.0
        ));
        assert!(line_clear(a, b, &[a], 5.0), "ignores the shooter itself");
    }

    #[test]
    fn track_estimates_velocity() {
        let mut t = Track::new(1, Kind::Tank, Vec2::new(0.0, 0.0), 0);
        for k in 1..=10 {
            t.update(Vec2::new(k as f32 * 0.5, 0.0), k);
        }
        assert!((t.vel.x - 10.0).abs() < 0.1, "{:?}", t.vel);
        assert!((t.predict(20).x - 10.0).abs() < 1.0);
        assert!(
            (t.predict(1000).x - 20.0).abs() < 1.0,
            "extrapolation is capped"
        );
    }
}
