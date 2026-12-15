//! Navigation around walls.
//!
//! [`Nav`] plans paths over the corners of the map's walls (a visibility
//! graph): it heads straight for the goal when nothing is in the way, and
//! otherwise follows the shortest chain of corners around the walls. It also
//! notices when the unit is blocked (by a unit or a wall corner) and takes a
//! short detour.
//!
//! All corner-to-corner routes are precomputed in [`Nav::new`] (about 660,000
//! fuel with 7 walls), so call it from [`crate::Bot::new`], which has a much
//! larger fuel budget than a tick. During ticks, planning is split over two
//! ticks and only starts with enough fuel left, because running out of fuel
//! in the middle of a plan can corrupt the bot's memory.

use crate::{Me, Rect, Vec2, arena, drive, rand, walls};

/// Extra clearance kept from walls, beyond the unit's radius, meters.
const CLEARANCE: f32 = 2.5;
/// Replan when the goal moves this far, meters.
const REPLAN_DISTANCE: f32 = 15.0;
/// Replan at least this often, ticks.
const REPLAN_TICKS: u32 = 60;
/// Fuel needed before starting half a plan. On the bundled maps a half costs
/// about 12,000 typically and 31,000 at worst; skipping a tick just reuses
/// the old path.
#[cfg(target_arch = "wasm32")]
const PLAN_FUEL: u32 = 35_000;

pub struct Nav {
    raw: Vec<Rect>,
    walls: Vec<Rect>,
    nodes: Vec<Vec2>,
    /// Shortest corner-to-corner distances (`n * n`), infinite if unreachable.
    dist: Vec<f32>,
    /// Next corner on the shortest path from i to j (`n * n`).
    next: Vec<u16>,
    path: Vec<Vec2>,
    goal: Vec2,
    planned_at: u32,
    wanted_move: bool,
    stuck: u32,
    detour: Option<(f32, u32)>,
    /// Tick of the last plan that found no path.
    failed_at: Option<u32>,
    /// First half of a plan: corners that see `ends_goal`, with distances.
    ends: Vec<(usize, f32)>,
    ends_goal: Option<Vec2>,
    starts: Vec<(usize, f32)>,
}

impl Nav {
    /// Builds the corner graph for a unit of the given collision radius.
    pub fn new(radius: f32) -> Nav {
        Nav::with_walls(walls(), radius, arena())
    }

    /// Like [`Nav::new`] with explicit walls and arena size (for tests).
    ///
    /// Precomputes all corner-to-corner shortest paths (Floyd-Warshall), so
    /// that planning during a tick only has to connect the start and goal to
    /// the corners they can see.
    pub fn with_walls(raw: Vec<Rect>, radius: f32, arena: Vec2) -> Nav {
        let margin = radius + CLEARANCE;
        let walls: Vec<Rect> = raw.iter().map(|w| w.inflate(margin)).collect();
        let mut nodes = Vec::new();
        for w in &walls {
            let o = w.inflate(0.5);
            for p in [
                o.min,
                Vec2::new(o.max.x, o.min.y),
                o.max,
                Vec2::new(o.min.x, o.max.y),
            ] {
                let inside_arena = p.x > margin
                    && p.y > margin
                    && p.x < arena.x - margin
                    && p.y < arena.y - margin;
                if inside_arena && !walls.iter().any(|w| w.contains(p)) {
                    nodes.push(p);
                }
            }
        }
        let n = nodes.len();
        let mut dist = vec![f32::INFINITY; n * n];
        let mut next = vec![u16::MAX; n * n];
        for i in 0..n {
            dist[i * n + i] = 0.0;
            next[i * n + i] = i as u16;
            for j in i + 1..n {
                if !walls.iter().any(|w| w.hits_segment(nodes[i], nodes[j])) {
                    let d = nodes[i].dist(nodes[j]);
                    dist[i * n + j] = d;
                    dist[j * n + i] = d;
                    next[i * n + j] = j as u16;
                    next[j * n + i] = i as u16;
                }
            }
        }
        // Floyd-Warshall over row slices: no bounds checks in the inner loop,
        // which matters because every WASM instruction costs fuel.
        let mut row_k = vec![0.0f32; n];
        for k in 0..n {
            row_k.copy_from_slice(&dist[k * n..(k + 1) * n]);
            for i in 0..n {
                let dik = dist[i * n + k];
                if !dik.is_finite() {
                    continue;
                }
                let nik = next[i * n + k];
                let drow = &mut dist[i * n..(i + 1) * n];
                let nrow = &mut next[i * n..(i + 1) * n];
                for ((d, nx), &dkj) in drow.iter_mut().zip(nrow.iter_mut()).zip(&row_k) {
                    let c = dik + dkj;
                    if c < *d {
                        *d = c;
                        *nx = nik;
                    }
                }
            }
        }
        Nav {
            raw,
            walls,
            nodes,
            dist,
            next,
            path: Vec::with_capacity(n + 1),
            goal: Vec2::new(f32::NAN, f32::NAN),
            planned_at: 0,
            wanted_move: false,
            stuck: 0,
            detour: None,
            failed_at: None,
            // Preallocated so planning never touches the allocator: running
            // out of fuel inside the allocator would corrupt the heap.
            ends: Vec::with_capacity(n),
            ends_goal: None,
            starts: Vec::with_capacity(n),
        }
    }

    /// True if no wall blocks a shot or line of sight from `a` to `b`.
    pub fn line_of_fire(&self, a: Vec2, b: Vec2) -> bool {
        !self.raw.iter().any(|w| w.hits_segment(a, b))
    }

    /// True if a unit can travel straight from `a` to `b`.
    pub fn clear(&self, a: Vec2, b: Vec2) -> bool {
        !self.walls.iter().any(|w| w.hits_segment(a, b))
    }

    /// Moves a point that lies inside a wall (grown by the unit's clearance)
    /// to the nearest point just outside it.
    pub fn free_point(&self, mut p: Vec2) -> Vec2 {
        for _ in 0..3 {
            let Some(w) = self.walls.iter().find(|w| w.contains(p)) else {
                break;
            };
            let w = w.inflate(0.5);
            let moves = [
                (p.x - w.min.x, Vec2::new(w.min.x, p.y)),
                (w.max.x - p.x, Vec2::new(w.max.x, p.y)),
                (p.y - w.min.y, Vec2::new(p.x, w.min.y)),
                (w.max.y - p.y, Vec2::new(p.x, w.max.y)),
            ];
            p = moves
                .iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|m| m.1)
                .unwrap_or(p);
        }
        p
    }

    /// The point to head for next on the way from `from` to `goal`.
    pub fn waypoint(&mut self, from: Vec2, goal: Vec2, tick: u32) -> Vec2 {
        let goal = self.free_point(goal);
        if self.clear(from, goal) {
            self.path.clear();
            return goal;
        }
        let stale = tick.saturating_sub(self.planned_at) > REPLAN_TICKS;
        let moved = self.goal.x.is_nan() || self.goal.dist(goal) >= REPLAN_DISTANCE;
        let backing_off = self.failed_at.is_some_and(|t| tick < t + 20) && !moved;
        let wanted = (self.path.is_empty() && !backing_off) || stale || moved;
        // Planning is split over two ticks so that each half fits easily in
        // one tick's fuel: first the corners that see the goal, then the
        // corners this unit sees and the best route between them.
        if wanted && self.can_plan() {
            match self.ends_goal {
                Some(g) if g.dist(goal) < 1.0 => {
                    self.finish_plan(from);
                    self.ends_goal = None;
                    self.goal = goal;
                    self.planned_at = tick;
                    self.failed_at = if self.path.is_empty() {
                        Some(tick)
                    } else {
                        None
                    };
                }
                _ => {
                    self.find_ends(goal);
                    self.ends_goal = Some(goal);
                }
            }
        }
        // Drop waypoints already reached, and skip ahead when the next one
        // after is already in sight.
        while let Some(&p) = self.path.first() {
            let after = self.path.get(1).copied().unwrap_or(goal);
            if self.clear(from, after) || from.dist(p) < 1.0 {
                self.path.remove(0);
            } else {
                break;
            }
        }
        self.path.first().copied().unwrap_or(goal)
    }

    #[cfg(target_arch = "wasm32")]
    fn can_plan(&self) -> bool {
        crate::fuel_left() >= PLAN_FUEL
    }

    /// Native unit tests have no host to ask.
    #[cfg(not(target_arch = "wasm32"))]
    fn can_plan(&self) -> bool {
        true
    }

    /// Plan, first half: the corners that can see `goal`.
    fn find_ends(&mut self, goal: Vec2) {
        let mut ends = std::mem::take(&mut self.ends);
        ends.clear();
        for (i, &p) in self.nodes.iter().enumerate() {
            if self.clear(p, goal) {
                ends.push((i, p.dist(goal)));
            }
        }
        self.ends = ends;
    }

    /// Plan, second half: the best (corner seen from `from`, corner that sees
    /// the goal) pair, using the precomputed corner distances.
    fn finish_plan(&mut self, from: Vec2) {
        let n = self.nodes.len();
        let mut starts = std::mem::take(&mut self.starts);
        starts.clear();
        for (i, &p) in self.nodes.iter().enumerate() {
            if self.clear(from, p) {
                starts.push((i, from.dist(p)));
            }
        }
        let mut best = (f32::INFINITY, 0, 0);
        for &(i, ds) in &starts {
            for &(j, dg) in &self.ends {
                let total = ds + self.dist[i * n + j] + dg;
                if total < best.0 {
                    best = (total, i, j);
                }
            }
        }
        self.starts = starts;
        self.path.clear();
        if !best.0.is_finite() {
            return;
        }
        let (_, mut at, end) = best;
        self.path.push(self.nodes[at]);
        while at != end {
            at = self.next[at * n + end] as usize;
            self.path.push(self.nodes[at]);
        }
    }

    /// Drives toward `goal` at up to `speed` m/s, around walls, slowing to
    /// stop on the goal.
    pub fn go(&mut self, me: &Me, goal: Vec2, speed: f32, tick: u32) {
        let top = speed.min(me.kind.top_speed());
        if let Some((heading, until)) = self.detour {
            if tick < until {
                drive(heading, top);
                return;
            }
            self.detour = None;
            self.path.clear();
        }
        let wp = self.waypoint(me.pos, goal, tick);
        if self.wanted_move && me.speed < 0.05 {
            self.stuck += 1;
        } else {
            self.stuck = 0;
        }
        if self.stuck > 6 {
            self.stuck = 0;
            let turn = if rand().is_multiple_of(2) {
                100.0
            } else {
                -100.0
            };
            let heading = me.pos.heading_to(wp) + turn;
            self.detour = Some((heading, tick + 12));
            drive(heading, top);
            return;
        }
        let d = me.pos.dist(wp);
        let at_goal = wp == goal;
        let v = if at_goal {
            (d * crate::TICKS_PER_SECOND).min(top)
        } else {
            top
        };
        self.wanted_move = v > 0.05 && d > 0.5;
        drive(me.pos.heading_to(wp), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect {
            min: Vec2::new(x0, y0),
            max: Vec2::new(x1, y1),
        }
    }

    #[test]
    fn straight_line_when_clear() {
        let mut nav = Nav::with_walls(
            vec![rect(400.0, 0.0, 420.0, 300.0)],
            3.0,
            Vec2::new(1000.0, 1000.0),
        );
        let g = Vec2::new(800.0, 800.0);
        assert_eq!(nav.waypoint(Vec2::new(100.0, 800.0), g, 0), g);
    }

    #[test]
    fn routes_around_a_wall() {
        // A wall from y=0 to y=600 between start and goal: go over its top end.
        let mut nav = Nav::with_walls(
            vec![rect(480.0, 0.0, 520.0, 600.0)],
            3.0,
            Vec2::new(1000.0, 1000.0),
        );
        let (a, g) = (Vec2::new(300.0, 300.0), Vec2::new(700.0, 300.0));
        nav.waypoint(a, g, 0); // first half of the plan
        let wp = nav.waypoint(a, g, 1);
        assert!(wp.y > 600.0 && (wp.x - 480.0).abs() < 10.0, "{wp:?}");
        assert!(nav.clear(a, wp));
        // Path ends at a corner from which the goal is visible.
        let last = *nav.path.last().unwrap();
        assert!(nav.clear(last, g));
    }

    #[test]
    fn goals_inside_walls_move_out() {
        let nav = Nav::with_walls(
            vec![rect(450.0, 450.0, 550.0, 550.0)],
            3.0,
            Vec2::new(1000.0, 1000.0),
        );
        let p = nav.free_point(Vec2::new(500.0, 540.0));
        assert!(
            (p.y - (550.0 + 3.0 + CLEARANCE + 0.5)).abs() < 0.01 && p.x == 500.0,
            "{p:?}"
        );
        assert_eq!(
            nav.free_point(Vec2::new(100.0, 100.0)),
            Vec2::new(100.0, 100.0)
        );
    }

    #[test]
    fn segment_hits() {
        let r = rect(10.0, 10.0, 20.0, 20.0);
        assert!(r.hits_segment(Vec2::new(0.0, 15.0), Vec2::new(30.0, 15.0)));
        assert!(!r.hits_segment(Vec2::new(0.0, 0.0), Vec2::new(30.0, 5.0)));
        assert!(r.hits_segment(Vec2::new(15.0, 15.0), Vec2::new(15.0, 15.0)));
        assert!(!r.hits_segment(Vec2::new(0.0, 15.0), Vec2::new(5.0, 15.0)));
    }
}
