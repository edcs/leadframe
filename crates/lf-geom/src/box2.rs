// Ported from KiCad: libs/kimath/include/math/box2.h @ 2608f6001b
// Deliberate differences: Only BOX2I, and without the m_init flag, so Merge is not ported yet. Extents are computed in i64 and saturate where KiCheckedCast would assert.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `BOX2I`: an origin and a size, either of which may be negative until normalised.

use crate::vector::Vector2I;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Box2I {
    pub origin: Vector2I,
    pub size: Vector2I,
}

fn checked(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `inflateAxis`.
fn inflate_axis(pos: &mut i32, size: &mut i32, delta: i32) {
    let p = i64::from(*pos);
    let s = i64::from(*size);
    let d = i64::from(delta);
    let (lo_limit, hi_limit) = (i64::from(i32::MIN), i64::from(i32::MAX));
    if s >= 0 {
        if s < -2 * d {
            // Don't allow deflate to eat more width than there is.
            *pos = checked(p + s / 2);
            *size = 0;
        } else {
            let lo = (p - d).clamp(lo_limit, hi_limit);
            let hi = (p + s + d).clamp(lo_limit, hi_limit);
            *pos = lo as i32;
            *size = checked(hi - lo);
        }
    } else if s > 2 * d {
        *pos = checked(p - s / 2);
        *size = 0;
    } else {
        // A negative size: the position is the high edge.
        let hi = (p + d).clamp(lo_limit, hi_limit);
        let lo = (p + s - d).clamp(lo_limit, hi_limit);
        *pos = hi as i32;
        *size = checked(lo - hi);
    }
}

impl Box2I {
    pub const fn new(origin: Vector2I, size: Vector2I) -> Self {
        Box2I { origin, size }
    }

    /// Make width and height non-negative, moving the origin to compensate.
    pub fn normalize(&mut self) -> &mut Self {
        if self.size.y < 0 {
            self.size.y = self.size.y.saturating_neg();
            self.origin.y = checked(i64::from(self.origin.y) - i64::from(self.size.y));
        }
        if self.size.x < 0 {
            self.size.x = self.size.x.saturating_neg();
            self.origin.x = checked(i64::from(self.origin.x) - i64::from(self.size.x));
        }
        self
    }

    pub fn right(&self) -> i32 {
        checked(i64::from(self.origin.x) + i64::from(self.size.x))
    }

    pub fn bottom(&self) -> i32 {
        checked(i64::from(self.origin.y) + i64::from(self.size.y))
    }

    pub fn end(&self) -> Vector2I {
        Vector2I::new(self.right(), self.bottom())
    }

    pub fn center(&self) -> Vector2I {
        Vector2I::new(
            checked(i64::from(self.origin.x) + i64::from(self.size.x) / 2),
            checked(i64::from(self.origin.y) + i64::from(self.size.y) / 2),
        )
    }

    pub fn translate(&mut self, by: Vector2I) {
        self.origin = self.origin + by;
    }

    /// `Inflate( dx, dy )`: grows the box by `dx` on the left and right and `dy` on the top and
    /// bottom; a negative amount shrinks it, but never past nothing.
    pub fn inflate(&mut self, dx: i32, dy: i32) -> &mut Self {
        inflate_axis(&mut self.origin.x, &mut self.size.x, dx);
        inflate_axis(&mut self.origin.y, &mut self.size.y, dy);
        self
    }

    /// A point on an edge counts as inside.
    pub fn contains(&self, p: Vector2I) -> bool {
        let mut rel_x = i64::from(p.x) - i64::from(self.origin.x);
        let mut rel_y = i64::from(p.y) - i64::from(self.origin.y);
        let mut w = i64::from(self.size.x);
        let mut h = i64::from(self.size.y);
        if w < 0 {
            w = -w;
            rel_x += w;
        }
        if h < 0 {
            h = -h;
            rel_y += h;
        }
        rel_x >= 0 && rel_y >= 0 && rel_y <= h && rel_x <= w
    }

    /// Touching boxes intersect.
    pub fn intersects(&self, other: &Box2I) -> bool {
        let mut me = *self;
        let mut rect = *other;
        me.normalize();
        rect.normalize();
        let left = i64::from(me.origin.x.max(rect.origin.x));
        let right = (i64::from(me.origin.x) + i64::from(me.size.x))
            .min(i64::from(rect.origin.x) + i64::from(rect.size.x));
        let top = i64::from(me.origin.y.max(rect.origin.y));
        let bottom = (i64::from(me.origin.y) + i64::from(me.size.y))
            .min(i64::from(rect.origin.y) + i64::from(rect.size.y));
        left <= right && top <= bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalising_the_most_negative_size_gives_a_non_negative_size() {
        let mut b = Box2I::new(Vector2I::new(0, 0), Vector2I::new(i32::MIN, i32::MIN));
        b.normalize();
        assert_eq!(b.size, Vector2I::new(i32::MAX, i32::MAX));
        assert!(b.origin.x <= 0 && b.origin.y <= 0);
    }
}
