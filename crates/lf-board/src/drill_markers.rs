// Ported from KiCad: common/plotters/drill_markers.cpp, include/plotters/drill_markers.h @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `DRILL_MARKERS`: drill marker outlines as plain geometry, which the plotter and the canvas
//! painter both build their marks from.

use lf_geom::{Vector2I, ki_round};

/// `MARKER_COUNT`: the marks the pattern table can express.
pub const MARKER_COUNT: u32 = 58;

/// `marker_patterns`. Bit order is O, Square, Lozenge, -, |, \, /.
const MARKER_PATTERNS: [u8; MARKER_COUNT as usize] = [
    // Simple shapes first.
    0o003, // X
    0o100, // O
    0o014, // +
    0o040, // Sq
    0o020, // Lz
    // Two simple shapes.
    0o103, // X O
    0o017, // X +
    0o043, // X Sq
    0o023, // X Lz
    0o114, // O +
    0o140, // O Sq
    0o120, // O Lz
    0o054, // + Sq
    0o034, // + Lz
    0o060, // Sq Lz
    // Three simple shapes.
    0o117, // X O +
    0o143, // X O Sq
    0o123, // X O Lz
    0o057, // X + Sq
    0o037, // X + Lz
    0o063, // X Sq Lz
    0o154, // O + Sq
    0o134, // O + Lz
    0o074, // + Sq Lz
    // Four simple shapes.
    0o174, // O Sq Lz +
    0o163, // X O Sq Lz
    0o157, // X O Sq +
    0o137, // X O Lz +
    0o077, // X Sq Lz +
    // Everything.
    0o177, // X O Sq Lz +
    // The single bars, so the cross is forbidden.
    0o110, // O -
    0o104, // O |
    0o101, // O /
    0o050, // Sq -
    0o044, // Sq |
    0o041, // Sq /
    0o030, // Lz -
    0o024, // Lz |
    0o021, // Lz /
    0o150, // O Sq -
    0o144, // O Sq |
    0o141, // O Sq /
    0o130, // O Lz -
    0o124, // O Lz |
    0o121, // O Lz /
    0o070, // Sq Lz -
    0o064, // Sq Lz |
    0o061, // Sq Lz /
    0o170, // O Sq Lz -
    0o164, // O Sq Lz |
    0o161, // O Sq Lz /
    // The backslash is the last resort, because it is easy to confound.
    0o102, // \ O
    0o042, // \ Sq
    0o022, // \ Lz
    0o142, // \ O Sq
    0o122, // \ O Lz
    0o062, // \ Sq Lz
    0o162, // \ O Sq Lz
];

/// The square's divisor as KiCad writes it, not `SQRT_2`: the rounded half-side must match.
#[allow(clippy::approx_constant)]
const SQUARE_DIVISOR: f64 = 1.4142;

/// `curated`: single-part and two-part marks only, the three-part ones being too easily
/// confounded at chart size.
const CURATED: [u32; 12] = [0, 1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 16];

/// `MARKER_PART`: one stroke of a mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerPart {
    /// A straight line from the first point to the second.
    Segment(Vector2I, Vector2I),
    /// A run of lines through the points.
    Polyline(Vec<Vector2I>),
    /// A circle of this radius about the mark's position.
    Circle(i32),
}

/// `CuratedShapeCount`.
pub fn curated_shape_count() -> i32 {
    CURATED.len() as i32
}

/// `CuratedShape`: the pattern index for the nth curated mark, 0 when out of range.
pub fn curated_shape(index: i32) -> u32 {
    usize::try_from(index)
        .ok()
        .and_then(|i| CURATED.get(i).copied())
        .unwrap_or(0)
}

/// `BuildMarker`: one mark's parts, in the order they are drawn. An out-of-range shape id is a
/// plain circle.
pub fn build_marker(position: Vector2I, radius: i32, shape_id: u32) -> Vec<MarkerPart> {
    let Some(&pat) = MARKER_PATTERNS.get(shape_id as usize) else {
        return vec![MarkerPart::Circle(radius)];
    };
    let (x, y, r) = (position.x, position.y, radius);
    let v = Vector2I::new;
    let mut parts = Vec::new();
    if pat & 0o001 != 0 {
        parts.push(MarkerPart::Segment(v(x - r, y - r), v(x + r, y + r)));
    }
    if pat & 0o002 != 0 {
        parts.push(MarkerPart::Segment(v(x + r, y - r), v(x - r, y + r)));
    }
    if pat & 0o004 != 0 {
        parts.push(MarkerPart::Segment(v(x, y - r), v(x, y + r)));
    }
    if pat & 0o010 != 0 {
        parts.push(MarkerPart::Segment(v(x - r, y), v(x + r, y)));
    }
    if pat & 0o020 != 0 {
        parts.push(MarkerPart::Polyline(vec![
            v(x, y + r),
            v(x + r, y),
            v(x, y - r),
            v(x - r, y),
            v(x, y + r),
        ]));
    }
    if pat & 0o040 != 0 {
        // The square is inscribed in the marker circle, so its half-side is r/sqrt(2).
        let s = ki_round(f64::from(r) / SQUARE_DIVISOR);
        parts.push(MarkerPart::Polyline(vec![
            v(x + s, y + s),
            v(x + s, y - s),
            v(x - s, y - s),
            v(x - s, y + s),
            v(x + s, y + s),
        ]));
    }
    if pat & 0o100 != 0 {
        parts.push(MarkerPart::Circle(r));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curated_marks_start_with_x_o_and_plus() {
        assert_eq!(curated_shape_count(), 12);
        assert_eq!(curated_shape(2), 2);
        assert_eq!(curated_shape(11), 16);
        assert_eq!(curated_shape(12), 0);
        assert_eq!(curated_shape(-1), 0);
        let at = Vector2I::new(10, 20);
        assert_eq!(
            build_marker(at, 5, 0),
            vec![
                MarkerPart::Segment(Vector2I::new(5, 15), Vector2I::new(15, 25)),
                MarkerPart::Segment(Vector2I::new(15, 15), Vector2I::new(5, 25)),
            ]
        );
        assert_eq!(build_marker(at, 5, 1), vec![MarkerPart::Circle(5)]);
        assert_eq!(build_marker(at, 5, 2).len(), 2);
    }

    #[test]
    fn a_square_is_inscribed_and_an_unknown_mark_is_a_circle() {
        let parts = build_marker(Vector2I::new(0, 0), 1_000, 3);
        assert_eq!(
            parts,
            vec![MarkerPart::Polyline(vec![
                Vector2I::new(707, 707),
                Vector2I::new(707, -707),
                Vector2I::new(-707, -707),
                Vector2I::new(-707, 707),
                Vector2I::new(707, 707),
            ])]
        );
        assert_eq!(
            build_marker(Vector2I::new(0, 0), 7, MARKER_COUNT),
            vec![MarkerPart::Circle(7)]
        );
    }
}
