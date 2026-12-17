//! A starter bot: the program `supremacy new` puts in every new project.
//!
//! Every unit in the squad runs this same program; `me().kind` says which
//! kind of unit it is driving. Each tick, a unit:
//!
//! 1. looks around with its sensor,
//! 2. tells the team over the radio where the nearest enemy is,
//! 3. shoots at the nearest enemy it knows about, and
//! 4. moves toward that enemy, or explores when it knows of none.
//!
//! It is deliberately simple. Ideas to try first are marked `TRY:`.

use supremacy_sdk::nav::Nav;
use supremacy_sdk::util::{Reader, Writer, line_clear};
use supremacy_sdk::*;

/// A report older than this many ticks (20 per second) is forgotten.
const FORGET_AFTER: u32 = 60;

struct Starter {
    /// Finds paths around the map's walls.
    nav: Nav,
    /// The nearest enemy this unit knows about, and the tick it was seen.
    target: Option<(Vec2, u32)>,
    /// Where to go when no enemy is known.
    explore: Vec2,
    /// Tanks can only look across 90 degrees at a time, so they sweep.
    sweep: f32,
}

impl Bot for Starter {
    /// Runs once, when the match starts.
    fn new(me: &Me) -> Self {
        Starter {
            nav: Nav::new(me.kind.radius()),
            target: None,
            // Explore toward the middle of the arena, where the enemy spawn
            // is mirrored through.
            explore: arena() * 0.5,
            sweep: me.heading,
        }
    }

    /// Runs every tick.
    fn tick(&mut self) {
        let me = me();
        let now = tick();

        // 1. Look. Contacts come back nearest first.
        let (heading, arc) = match me.kind {
            Kind::Tank => {
                self.sweep = (self.sweep + 80.0) % 360.0;
                (self.sweep, 90.0)
            }
            Kind::Scout | Kind::Artillery => (0.0, 360.0),
        };
        let seen = scan(heading, arc);
        let friends: Vec<Vec2> = seen.iter().filter(|c| !c.enemy).map(|c| c.pos).collect();
        let enemy = seen.iter().find(|c| c.enemy);

        // 2. Share. Radio messages arrive next tick at teammates within
        // 300 m. TRY: send more (the enemy's kind, or every enemy seen).
        if let Some(e) = enemy {
            self.target = Some((e.pos, now));
            if now.is_multiple_of(5) {
                let mut msg = Writer::new();
                msg.pos(e.pos);
                let _ = broadcast(&msg.buf);
            }
        }
        if self
            .target
            .is_some_and(|(_, seen_at)| now - seen_at > FORGET_AFTER)
        {
            self.target = None;
        }

        let Some((target, seen_at)) = self.target else {
            // 4b. Explore. Pick a new random spot on arrival.
            if me.pos.dist(self.explore) < 30.0 {
                let a = arena();
                self.explore = Vec2::new(rand_f32() * a.x, rand_f32() * a.y);
            }
            self.nav.go(&me, self.explore, me.kind.top_speed(), now);
            return;
        };
        let distance = me.pos.dist(target);
        let fresh = now - seen_at <= 5;

        // 3. Shoot. Tanks and scouts fire straight at the target; artillery
        // lobs shells over walls, but only while standing still.
        if me.reload == 0 && fresh && distance <= me.kind.weapon_range() {
            if me.kind == Kind::Artillery {
                if distance >= me.kind.min_range() && me.speed == 0.0 {
                    lob(target);
                }
            } else {
                // Don't shoot through teammates or walls. TRY: track the
                // target's velocity and lead it with `util::lead`.
                if line_clear(me.pos, target, &friends, 4.0)
                    && self.nav.line_of_fire(me.pos, target)
                {
                    fire_at(target);
                }
            }
        }
        if me.kind == Kind::Tank {
            // Keep the target inside the next sweep.
            self.sweep = me.pos.heading_to(target) - 80.0;
        }

        // 4. Move. TRY: different distances per kind, or flanking.
        let keep_away = match me.kind {
            Kind::Tank => 120.0,
            Kind::Scout => 40.0,
            Kind::Artillery => 300.0,
        };
        if distance > keep_away {
            self.nav.go(&me, target, me.kind.top_speed(), now);
        } else {
            stop();
        }
    }

    /// Runs when a teammate's message arrives, before `tick`.
    fn on_message(&mut self, _from: u32, data: &[u8]) {
        let Some(pos) = Reader::new(data).pos() else {
            return;
        };
        let me = me();
        let now = tick();
        // Keep whichever known enemy is nearer.
        let nearer = match self.target {
            Some((t, _)) => me.pos.dist(pos) < me.pos.dist(t),
            None => true,
        };
        if nearer {
            self.target = Some((pos, now));
        }
    }
}

bot!(Starter);
