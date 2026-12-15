//! Lone wolf: every unit fights on its own and never uses the radio.
//!
//! Tanks sweep their 90-degree sensor around, close in on anything they see
//! and shoot it. Scouts charge the nearest enemy with their short gun. Units
//! with nothing in sight wander between random waypoints.

use std::collections::BTreeMap;
use supremacy_sdk::nav::Nav;
use supremacy_sdk::util::{Track, lead, line_clear};
use supremacy_sdk::*;

struct LoneWolf {
    sweep: f32,
    tracks: BTreeMap<u32, Track>,
    waypoint: Vec2,
    nav: Nav,
}

fn random_point() -> Vec2 {
    let a = arena();
    Vec2::new(
        60.0 + rand_f32() * (a.x - 120.0),
        60.0 + rand_f32() * (a.y - 120.0),
    )
}

impl Bot for LoneWolf {
    fn new(me: &Me) -> Self {
        LoneWolf {
            nav: Nav::new(me.kind.radius()),
            sweep: 0.0,
            tracks: BTreeMap::new(),
            waypoint: random_point(),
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
        let mut friends = Vec::new();
        for c in scan(dir, arc) {
            if c.enemy {
                self.tracks
                    .entry(c.id)
                    .and_modify(|t| t.update(c.pos, now))
                    .or_insert_with(|| Track::new(c.id, c.kind, c.pos, now));
            } else {
                friends.push(c.pos);
            }
        }
        self.tracks.retain(|_, t| t.age(now) < 60);

        let target = self
            .tracks
            .values()
            .filter(|t| t.age(now) <= 20)
            .min_by(|a, b| {
                me.pos
                    .dist(a.predict(now))
                    .total_cmp(&me.pos.dist(b.predict(now)))
            })
            .copied();

        let Some(t) = target else {
            if me.pos.dist(self.waypoint) < 25.0 {
                self.waypoint = random_point();
            }
            self.nav.go(&me, self.waypoint, me.kind.top_speed(), now);
            return;
        };

        let p = t.predict(now);
        let d = me.pos.dist(p);
        let close_enough = match me.kind {
            Kind::Tank => 100.0,
            Kind::Scout => 30.0,
        };
        if d > close_enough {
            self.nav.go(&me, p, me.kind.top_speed(), now);
        } else {
            stop();
        }
        if me.kind == Kind::Tank {
            // Keep the target inside the next sweep.
            self.sweep = me.pos.heading_to(p) - 80.0;
        }
        if d <= me.kind.weapon_range() && me.reload == 0 {
            let aim_at = lead(me.pos, p, t.vel);
            if line_clear(me.pos, aim_at, &friends, 6.0) && self.nav.line_of_fire(me.pos, aim_at) {
                fire_at(aim_at);
            }
        }
    }
}

bot!(LoneWolf);
