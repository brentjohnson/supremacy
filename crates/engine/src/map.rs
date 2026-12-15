//! Arena maps: bounds, rectangular walls and the spawn zone.
//!
//! Map files are TOML with coordinates in meters. Team 0 spawns in the given
//! zone; team 1 spawns at the point reflection through the arena center, so a
//! map is fair as long as its walls are symmetric too (checked by
//! [`Map::validate`]).

use crate::math::Vec2;
use serde::{Deserialize, Serialize};

/// An axis-aligned rectangle in millimeters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn new(x0: i64, y0: i64, x1: i64, y1: i64) -> Self {
        Rect {
            min: Vec2::new(x0.min(x1), y0.min(y1)),
            max: Vec2::new(x0.max(x1), y0.max(y1)),
        }
    }

    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    /// True if a circle of radius `r` around `c` overlaps this rectangle.
    pub fn overlaps_circle(&self, c: Vec2, r: i64) -> bool {
        let closest = Vec2::new(
            c.x.clamp(self.min.x, self.max.x),
            c.y.clamp(self.min.y, self.max.y),
        );
        c.dist2(closest) < (r as i128) * (r as i128)
    }

    /// True if the segment `a..b` touches this rectangle (exact, integer only).
    pub fn intersects_segment(&self, a: Vec2, b: Vec2) -> bool {
        // Liang-Barsky clipping with parameters kept as fractions num/den, den > 0.
        let d = b - a;
        let (mut lo_n, mut lo_d) = (0i128, 1i128);
        let (mut hi_n, mut hi_d) = (1i128, 1i128);
        for (p, dp, min, max) in [
            (a.x, d.x, self.min.x, self.max.x),
            (a.y, d.y, self.min.y, self.max.y),
        ] {
            if dp == 0 {
                if p < min || p > max {
                    return false;
                }
                continue;
            }
            let (enter_n, exit_n, den) = if dp > 0 {
                ((min - p) as i128, (max - p) as i128, dp as i128)
            } else {
                ((p - max) as i128, (p - min) as i128, -dp as i128)
            };
            // lo = max(lo, enter)
            if enter_n * lo_d > lo_n * den {
                lo_n = enter_n;
                lo_d = den;
            }
            // hi = min(hi, exit)
            if exit_n * hi_d < hi_n * den {
                hi_n = exit_n;
                hi_d = den;
            }
        }
        lo_n * hi_d <= hi_n * lo_d
    }

    /// Point reflection through `center` (used to mirror team 0 to team 1).
    pub fn mirrored(&self, size: Vec2) -> Rect {
        Rect::new(
            size.x - self.max.x,
            size.y - self.max.y,
            size.x - self.min.x,
            size.y - self.min.y,
        )
    }
}

/// A loaded map, in millimeters.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Map {
    pub name: String,
    pub size: Vec2,
    pub walls: Vec<Rect>,
    /// Team 0's spawn zone. Team 1's is its mirror image.
    pub spawn: Rect,
}

#[derive(Deserialize)]
struct MapFile {
    name: String,
    /// Width and height in meters.
    size: [i64; 2],
    /// Team 0 spawn zone `[x0, y0, x1, y1]` in meters.
    spawn: [i64; 4],
    #[serde(default)]
    walls: Vec<[i64; 4]>,
}

const MM: i64 = 1000;

impl Map {
    /// Parses a TOML map file (meters) into a map (millimeters).
    pub fn from_toml(text: &str) -> Result<Map, String> {
        let f: MapFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let rect = |r: [i64; 4]| Rect::new(r[0] * MM, r[1] * MM, r[2] * MM, r[3] * MM);
        let map = Map {
            name: f.name,
            size: Vec2::new(f.size[0] * MM, f.size[1] * MM),
            walls: f.walls.into_iter().map(rect).collect(),
            spawn: rect(f.spawn),
        };
        map.validate()?;
        Ok(map)
    }

    /// An empty square arena, mostly for tests.
    pub fn open(size_m: i64) -> Map {
        let s = size_m * MM;
        Map {
            name: "open".into(),
            size: Vec2::new(s, s),
            walls: vec![],
            spawn: Rect::new(s / 20, s / 4, s / 5, s * 3 / 4),
        }
    }

    /// Checks bounds and that walls are point-symmetric (fair for both teams).
    pub fn validate(&self) -> Result<(), String> {
        if self.size.x <= 0 || self.size.y <= 0 {
            return Err("map size must be positive".into());
        }
        let inside = |r: &Rect| {
            r.min.x >= 0 && r.min.y >= 0 && r.max.x <= self.size.x && r.max.y <= self.size.y
        };
        if !inside(&self.spawn) {
            return Err("spawn zone is outside the map".into());
        }
        for w in &self.walls {
            if !inside(w) {
                return Err(format!("wall {w:?} is outside the map"));
            }
            if !self.walls.contains(&w.mirrored(self.size)) {
                return Err(format!(
                    "wall {w:?} has no mirror image; maps must be point-symmetric"
                ));
            }
            if w.min.x < self.spawn.max.x
                && w.max.x > self.spawn.min.x
                && w.min.y < self.spawn.max.y
                && w.max.y > self.spawn.min.y
            {
                return Err(format!("wall {w:?} overlaps the spawn zone"));
            }
        }
        Ok(())
    }

    /// True if a circle of radius `r` at `c` fits inside the arena and no wall.
    pub fn is_free(&self, c: Vec2, r: i64) -> bool {
        c.x >= r
            && c.y >= r
            && c.x <= self.size.x - r
            && c.y <= self.size.y - r
            && !self.walls.iter().any(|w| w.overlaps_circle(c, r))
    }

    /// True if no wall blocks the straight line from `a` to `b`.
    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool {
        !self.walls.iter().any(|w| w.intersects_segment(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_rect_intersection() {
        let r = Rect::new(10, 10, 20, 20);
        assert!(r.intersects_segment(Vec2::new(0, 15), Vec2::new(30, 15)));
        assert!(r.intersects_segment(Vec2::new(15, 15), Vec2::new(15, 15)));
        assert!(!r.intersects_segment(Vec2::new(0, 0), Vec2::new(30, 5)));
        assert!(!r.intersects_segment(Vec2::new(0, 15), Vec2::new(9, 15)));
        assert!(r.intersects_segment(Vec2::new(0, 0), Vec2::new(30, 30)));
        assert!(!r.intersects_segment(Vec2::new(0, 21), Vec2::new(9, 30)));
        assert!(r.intersects_segment(Vec2::new(25, 0), Vec2::new(5, 20))); // grazes corner region
        assert!(!r.intersects_segment(Vec2::new(30, 0), Vec2::new(21, 9)));
    }

    #[test]
    fn circle_overlap() {
        let r = Rect::new(10, 10, 20, 20);
        assert!(r.overlaps_circle(Vec2::new(5, 15), 6));
        assert!(!r.overlaps_circle(Vec2::new(5, 15), 5));
        assert!(!r.overlaps_circle(Vec2::new(5, 5), 7)); // corner distance is ~7.07
    }

    #[test]
    fn parse_and_validate() {
        let m = Map::from_toml(
            r#"
            name = "t"
            size = [100, 100]
            spawn = [5, 5, 20, 95]
            walls = [[40, 10, 45, 30], [55, 70, 60, 90]]
            "#,
        )
        .unwrap();
        assert_eq!(m.size, Vec2::new(100_000, 100_000));
        assert_eq!(m.walls[0], Rect::new(40_000, 10_000, 45_000, 30_000));
        let asym =
            Map::from_toml("name='t'\nsize=[100,100]\nspawn=[5,5,20,95]\nwalls=[[40,10,45,30]]");
        assert!(asym.unwrap_err().contains("mirror"));
    }

    #[test]
    fn bundled_maps_are_valid() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maps");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "toml") {
                Map::from_toml(&std::fs::read_to_string(&path).unwrap())
                    .unwrap_or_else(|e| panic!("{path:?}: {e}"));
                n += 1;
            }
        }
        assert!(n >= 2);
    }
}
