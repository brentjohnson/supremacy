//! Deterministic integer math: vectors in millimeters, angles in tenths of a
//! degree, table-based trigonometry and a seeded random number generator.
//!
//! Nothing here uses floating point, so results are identical on every CPU.

use crate::trig_table::SIN_QUARTER;
use serde::{Deserialize, Serialize};

/// Fixed-point scale of [`sin`] and [`cos`] results: 1.0 == 65536.
pub const TRIG_SCALE: i64 = 65536;

/// Tenths of a degree in a full turn.
pub const FULL_TURN: i32 = 3600;

/// Normalizes an angle in tenths of a degree to `0..3600`.
pub fn normalize_angle(a: i32) -> i32 {
    a.rem_euclid(FULL_TURN)
}

/// Signed shortest difference `to - from`, in `-1799..=1800`.
pub fn angle_diff(from: i32, to: i32) -> i32 {
    let d = normalize_angle(to - from);
    if d > FULL_TURN / 2 { d - FULL_TURN } else { d }
}

/// Sine of an angle in tenths of a degree, scaled by [`TRIG_SCALE`].
pub fn sin(a: i32) -> i64 {
    let a = normalize_angle(a) as usize;
    let v = match a {
        0..=900 => SIN_QUARTER[a],
        901..=1800 => SIN_QUARTER[1800 - a],
        1801..=2700 => -SIN_QUARTER[a - 1800],
        _ => -SIN_QUARTER[3600 - a],
    };
    v as i64
}

/// Cosine of an angle in tenths of a degree, scaled by [`TRIG_SCALE`].
pub fn cos(a: i32) -> i64 {
    sin(a + 900)
}

/// Floor of the square root of `n`.
pub fn isqrt(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    // Newton's method from an over-estimate converges monotonically down.
    let mut x = 1u128 << (128 - n.leading_zeros()).div_ceil(2);
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}

/// A point or offset in millimeters. +x is east, +y is north.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: i64,
    pub y: i64,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0, y: 0 };

    pub const fn new(x: i64, y: i64) -> Self {
        Vec2 { x, y }
    }

    /// A vector of length `len` pointing along `heading` (tenths of a degree).
    pub fn from_heading(heading: i32, len: i64) -> Self {
        Vec2 {
            x: cos(heading) * len / TRIG_SCALE,
            y: sin(heading) * len / TRIG_SCALE,
        }
    }

    pub fn dot(self, o: Vec2) -> i128 {
        self.x as i128 * o.x as i128 + self.y as i128 * o.y as i128
    }

    pub fn cross(self, o: Vec2) -> i128 {
        self.x as i128 * o.y as i128 - self.y as i128 * o.x as i128
    }

    pub fn len2(self) -> i128 {
        self.dot(self)
    }

    pub fn length(self) -> i64 {
        isqrt(self.len2() as u128) as i64
    }

    pub fn dist2(self, o: Vec2) -> i128 {
        (o - self).len2()
    }
}

impl std::ops::Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}

/// True if the direction `v` lies within `half_arc` (tenths of a degree) of
/// `heading`. Uses only integer math: compares the cosine of the angle between
/// them with the cosine of the half arc.
pub fn within_arc(heading: i32, half_arc: i32, v: Vec2) -> bool {
    if half_arc >= FULL_TURN / 2 {
        return true;
    }
    let len = v.length();
    if len == 0 {
        return true;
    }
    let h = Vec2::new(cos(heading), sin(heading)); // length TRIG_SCALE
    // dot(h, v) / (TRIG_SCALE * len) >= cos(half_arc) / TRIG_SCALE
    h.dot(v) >= cos(half_arc) as i128 * len as i128
}

/// SplitMix64: a small, fast, seedable generator with good statistical quality.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform integer in `lo..=hi`.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        assert!(lo <= hi);
        let span = (hi - lo) as u64 + 1;
        lo + (self.next_u64() % span) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trig_matches_known_values() {
        assert_eq!(sin(0), 0);
        assert_eq!(sin(900), TRIG_SCALE);
        assert_eq!(sin(1800), 0);
        assert_eq!(sin(2700), -TRIG_SCALE);
        assert_eq!(cos(0), TRIG_SCALE);
        assert_eq!(cos(1800), -TRIG_SCALE);
        assert_eq!(sin(300), 32768); // sin 30 = 0.5
        assert_eq!(sin(-300), -32768);
        assert_eq!(sin(3600 + 300), 32768);
        assert_eq!(cos(600), 32768); // cos 60 = 0.5
    }

    #[test]
    fn trig_is_accurate_everywhere() {
        for a in 0..3600 {
            let exact = (a as f64 / 10.0).to_radians();
            let s = sin(a) as f64 / TRIG_SCALE as f64;
            let c = cos(a) as f64 / TRIG_SCALE as f64;
            assert!((s - exact.sin()).abs() < 1e-4, "sin {a}");
            assert!((c - exact.cos()).abs() < 1e-4, "cos {a}");
        }
    }

    #[test]
    fn isqrt_is_exact_floor() {
        for n in 0u128..20_000 {
            let r = isqrt(n);
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "n={n}");
        }
        let mut rng = Rng::new(7);
        for _ in 0..20_000 {
            let n = (rng.next_u64() as u128) << (rng.next_u64() % 60);
            let r = isqrt(n);
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "n={n}");
        }
        assert_eq!(isqrt(u64::MAX as u128 * u64::MAX as u128), u64::MAX as u128);
    }

    #[test]
    fn angle_helpers() {
        assert_eq!(normalize_angle(-10), 3590);
        assert_eq!(normalize_angle(7200), 0);
        assert_eq!(angle_diff(3590, 10), 20);
        assert_eq!(angle_diff(10, 3590), -20);
        assert_eq!(angle_diff(0, 1800), 1800);
    }

    #[test]
    fn heading_vectors_and_arcs() {
        assert_eq!(Vec2::from_heading(0, 1000), Vec2::new(1000, 0));
        assert_eq!(Vec2::from_heading(900, 1000), Vec2::new(0, 1000));
        assert_eq!(Vec2::from_heading(1800, 1000), Vec2::new(-1000, 0));
        // 90 degree cone facing east.
        assert!(within_arc(0, 450, Vec2::new(100, 99)));
        assert!(!within_arc(0, 450, Vec2::new(100, 101)));
        assert!(!within_arc(0, 450, Vec2::new(-100, 0)));
        assert!(within_arc(0, 1800, Vec2::new(-100, 0)));
    }

    #[test]
    fn rng_is_reproducible() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let xs: Vec<u64> = (0..100).map(|_| a.next_u64()).collect();
        let ys: Vec<u64> = (0..100).map(|_| b.next_u64()).collect();
        assert_eq!(xs, ys);
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
        for _ in 0..1000 {
            let v = a.range(-5, 5);
            assert!((-5..=5).contains(&v));
        }
    }
}
