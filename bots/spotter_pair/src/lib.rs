//! Spotter pair: scouts find the enemy and radio positions; tanks shoot from
//! beyond the enemy's sensor range using those reports.
//!
//! Messages (all positions in centimeters, see `util::Writer::pos`):
//!
//! - `SPOT`: type, sender position, count, then per enemy: id (u16), kind (u8),
//!   position. At most 4 enemies per message.
//! - `POS`: type, sender position, sender kind. Lets scouts know where the
//!   tanks are.

use std::collections::BTreeMap;
use supremacy_sdk::nav::Nav;
use supremacy_sdk::util::{Reader, Track, Writer, lead, line_clear};
use supremacy_sdk::*;

const SPOT: u8 = 1;
const POS: u8 = 2;
const SPOTS_PER_MESSAGE: usize = 4;

/// Tanks try to fight from here: beyond an enemy tank's 150 m sensor, inside
/// their own 300 m gun range.
const TANK_STANDOFF: f32 = 210.0;
/// Scouts watch the enemy from this far away.
const SCOUT_STANDOFF: f32 = 190.0;
/// Scouts stay this close to their tanks so the radio reaches them.
const SCOUT_LEASH: f32 = 240.0;

struct SpotterPair {
    index: usize,
    sweep: f32,
    enemies: BTreeMap<u32, Track>,
    /// Latest known teammate positions: id -> (position, tick).
    friends: BTreeMap<u32, (Vec2, u32, Kind)>,
    nav: Nav,
}

fn kind_code(k: Kind) -> u8 {
    match k {
        Kind::Tank => 1,
        Kind::Scout => 2,
    }
}

fn kind_from(c: u8) -> Kind {
    if c == 2 { Kind::Scout } else { Kind::Tank }
}

impl SpotterPair {
    fn see(&mut self, id: u32, kind: Kind, pos: Vec2, at: u32) {
        self.enemies
            .entry(id)
            .and_modify(|t| t.update(pos, at))
            .or_insert_with(|| Track::new(id, kind, pos, at));
    }

    fn friend_positions(&self, now: u32) -> Vec<Vec2> {
        self.friends
            .values()
            .filter(|f| now.saturating_sub(f.1) <= 10)
            .map(|f| f.0)
            .collect()
    }

    fn tanks_center(&self, now: u32) -> Option<Vec2> {
        let tanks: Vec<Vec2> = self
            .friends
            .values()
            .filter(|f| f.2 == Kind::Tank && now.saturating_sub(f.1) <= 40)
            .map(|f| f.0)
            .collect();
        if tanks.is_empty() {
            return None;
        }
        let n = tanks.len() as f32;
        Some(tanks.iter().fold(Vec2::default(), |a, &b| a + b) * (1.0 / n))
    }

    fn nearest_enemy(&self, from: Vec2, now: u32, max_age: u32) -> Option<Track> {
        self.enemies
            .values()
            .filter(|t| t.age(now) <= max_age)
            .min_by(|a, b| {
                from.dist(a.predict(now))
                    .total_cmp(&from.dist(b.predict(now)))
            })
            .copied()
    }

    /// Where the enemy probably is when nobody has seen it yet: their spawn
    /// zone is the mirror image of ours.
    fn enemy_side(&self, me: &Me) -> Vec2 {
        let a = arena();
        if me.pos.x < a.x * 0.5 {
            Vec2::new(a.x * 0.8, a.y * 0.5)
        } else {
            Vec2::new(a.x * 0.2, a.y * 0.5)
        }
    }

    fn report(&self, me: &Me, now: u32) {
        let mut fresh: Vec<&Track> = self.enemies.values().filter(|t| t.seen == now).collect();
        if fresh.is_empty() {
            if now.is_multiple_of(5) {
                let mut w = Writer::new();
                w.u8(POS).pos(me.pos).u8(kind_code(me.kind));
                let _ = broadcast(&w.buf);
            }
            return;
        }
        fresh.sort_by(|a, b| me.pos.dist(a.pos).total_cmp(&me.pos.dist(b.pos)));
        for chunk in fresh.chunks(SPOTS_PER_MESSAGE).take(2) {
            let mut w = Writer::new();
            w.u8(SPOT).pos(me.pos).u8(chunk.len() as u8);
            for t in chunk {
                w.u16(t.id as u16).u8(kind_code(t.kind)).pos(t.pos);
            }
            let _ = broadcast(&w.buf);
        }
    }

    fn scout(&mut self, me: &Me, now: u32) {
        let side = if self.index.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let center = self.tanks_center(now);
        let threat = self.nearest_enemy(me.pos, now, 30);

        let goal = match (threat, center) {
            (Some(e), _) if me.pos.dist(e.predict(now)) < 110.0 => {
                // Too close: run straight away.
                let away = me.pos - e.predict(now);
                me.pos + away * (60.0 / away.length().max(1.0))
            }
            (Some(e), Some(c)) => {
                // Hover between our tanks and the enemy, off to one side.
                let ep = e.predict(now);
                let back = c - ep;
                let dir = back * (1.0 / back.length().max(1.0));
                let side_dir = Vec2::new(-dir.y, dir.x) * side;
                let p = ep + dir * SCOUT_STANDOFF + side_dir * 60.0;
                let off = p - c;
                if off.length() > SCOUT_LEASH {
                    c + off * (SCOUT_LEASH / off.length())
                } else {
                    p
                }
            }
            (None, Some(c)) => {
                // Lead the advance toward the enemy side, spread out.
                let target = self.enemy_side(me);
                let fwd = target - c;
                let dir = fwd * (1.0 / fwd.length().max(1.0));
                let side_dir = Vec2::new(-dir.y, dir.x) * side;
                c + dir * 180.0 + side_dir * 120.0
            }
            (Some(e), None) => {
                let ep = e.predict(now);
                let away = me.pos - ep;
                ep + away * (SCOUT_STANDOFF / away.length().max(1.0))
            }
            (None, None) => self.enemy_side(me),
        };
        let a = arena();
        let goal = Vec2::new(
            goal.x.clamp(20.0, a.x - 20.0),
            goal.y.clamp(20.0, a.y - 20.0),
        );
        self.nav.go(me, goal, Kind::Scout.top_speed(), now);

        // Only shoot enemy scouts that come into gun range.
        if let Some(e) =
            threat.filter(|e| me.pos.dist(e.predict(now)) <= Kind::Scout.weapon_range())
            && me.reload == 0
        {
            fire_at(lead(me.pos, e.predict(now), e.vel));
        }
    }

    fn tank(&mut self, me: &Me, now: u32) {
        let target = self.nearest_enemy(me.pos, now, 12);
        let last_known = self.nearest_enemy(me.pos, now, 200);

        match (target, last_known) {
            (Some(t), _) => {
                let p = t.predict(now);
                let d = me.pos.dist(p);
                let aim_at = lead(me.pos, p, t.vel);
                let open = self.nav.line_of_fire(me.pos, aim_at);
                let top = Kind::Tank.top_speed();
                if d > TANK_STANDOFF + 30.0 || !open {
                    // Close in, or move until no wall is in the way.
                    self.nav.go(me, p, top, now);
                } else if d < TANK_STANDOFF - 50.0 {
                    let away = me.pos - p;
                    let back = me.pos + away * (40.0 / away.length().max(1.0));
                    self.nav.go(me, back, top, now);
                } else {
                    stop();
                }
                self.sweep = me.pos.heading_to(p) - 80.0;
                let range_ok = me.pos.dist(aim_at) <= Kind::Tank.weapon_range() - 5.0;
                if range_ok
                    && open
                    && me.reload == 0
                    && line_clear(me.pos, aim_at, &self.friend_positions(now), 7.0)
                {
                    fire_at(aim_at);
                }
            }
            (None, Some(t)) => self.nav.go(me, t.predict(now), Kind::Tank.top_speed(), now),
            (None, None) => {
                // Advance slowly behind the scouts.
                let side = if self.index.is_multiple_of(2) {
                    40.0
                } else {
                    -40.0
                };
                let goal = self.enemy_side(me) + Vec2::new(0.0, side);
                self.nav.go(me, goal, Kind::Tank.top_speed() * 0.6, now);
            }
        }
    }
}

impl Bot for SpotterPair {
    fn new(me: &Me) -> Self {
        SpotterPair {
            index: team().iter().position(|&id| id == me.id).unwrap_or(0),
            sweep: 0.0,
            enemies: BTreeMap::new(),
            friends: BTreeMap::new(),
            nav: Nav::new(me.kind.radius()),
        }
    }

    fn on_message(&mut self, from: u32, data: &[u8]) {
        let now = tick();
        let mut r = Reader::new(data);
        let (Some(kind), Some(pos)) = (r.u8(), r.pos()) else {
            return;
        };
        // Messages were sent last tick.
        let at = now.saturating_sub(1);
        if kind == POS {
            let k = kind_from(r.u8().unwrap_or(1));
            self.friends.insert(from, (pos, at, k));
        } else if kind == SPOT {
            self.friends.insert(from, (pos, at, Kind::Scout));
            let n = r.u8().unwrap_or(0);
            for _ in 0..n {
                let (Some(id), Some(k), Some(p)) = (r.u16(), r.u8(), r.pos()) else {
                    break;
                };
                self.see(id as u32, kind_from(k), p, at);
            }
        }
    }

    fn tick(&mut self) {
        let me = me();
        let now = tick();

        let (dir, arc) = match me.kind {
            Kind::Tank => {
                self.sweep = (self.sweep + 80.0) % 360.0;
                (self.sweep, 90.0)
            }
            Kind::Scout => (0.0, 360.0),
        };
        for c in scan(dir, arc) {
            if c.enemy {
                self.see(c.id, c.kind, c.pos, now);
            } else {
                self.friends.insert(c.id, (c.pos, now, c.kind));
            }
        }
        // Forget sightings that have gone stale, and old ones we have reached
        // without seeing anything there.
        let here = me.pos;
        self.enemies
            .retain(|_, t| t.age(now) < 200 && !(t.age(now) > 20 && here.dist(t.pos) < 40.0));

        match me.kind {
            Kind::Scout => {
                self.report(&me, now);
                self.scout(&me, now);
            }
            Kind::Tank => {
                if now.is_multiple_of(10) {
                    let mut w = Writer::new();
                    w.u8(POS).pos(me.pos).u8(kind_code(me.kind));
                    let _ = broadcast(&w.buf);
                }
                self.tank(&me, now);
            }
        }
    }
}

bot!(SpotterPair);
