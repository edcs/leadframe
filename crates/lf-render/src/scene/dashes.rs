// Ported from KiCad: common/stroke_params.cpp (STROKE_PARAMS::Stroke), common/render_settings.cpp (GetDashLength, GetDotLength, GetGapLength), common/eda_shape.cpp (MakeEffectiveShapesForStroking, makeEffectiveShapes with edges only), pcbnew/pcb_painter.cpp (draw( const PCB_SHAPE* ), its line styles), pcbnew/pcb_base_frame.cpp (the dash and gap ratios from the plot options) @ 2608f6001b
// Deliberate differences: the pieces are worked out in floating point and not rounded to a nanometre. A straight piece is walked by its length rather than clipped to the segment's box (`ClipLine`), which draws the same dashes. An ellipse is dashed along its polyline as one chain rather than by its own parameter. A body cut back for its line endings is dashed as the piece it is (a segment, an arc, or a chain for a polygon or bezier).
// SPDX-License-Identifier: GPL-3.0-or-later

//! Dashed and dotted lines: the pieces `STROKE_PARAMS::Stroke` hands the GAL, each drawn as a
//! segment the line's width with round ends.

use std::f64::consts::{PI, TAU};

use lf_board::stroke_params::LineStyle;

use crate::tessellate::{ArcGeom, Point};

/// `RENDER_SETTINGS`' correction for ISO 128-2, which takes a line width off a dash, puts one
/// on a gap and leaves a dot a fifth of a width.
const CORRECTION: f64 = 1.0;

/// A finite number above zero.
fn positive(v: f64) -> bool {
    v > 0.0 && v.is_finite()
}

/// The lengths of a line style's pattern: dash or dot, gap, and so on; the even ones draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pattern {
    style: LineStyle,
    strokes: [f64; 6],
    wrap: usize,
}

impl Pattern {
    /// The pattern of `style` for a line `width` wide, with the board's dash and gap ratios
    /// (its plot options, which the view takes too); `None` for a solid line.
    pub(super) fn new(
        style: LineStyle,
        width: f64,
        dash_ratio: f64,
        gap_ratio: f64,
    ) -> Option<Pattern> {
        let dash = (dash_ratio - CORRECTION).max(1.0) * width;
        let dot = (1.0 - CORRECTION).max(0.2) * width;
        let gap = (gap_ratio + CORRECTION).max(1.0) * width;
        let mut strokes = [width; 6];
        let wrap = match style {
            LineStyle::Dash => {
                strokes[..2].copy_from_slice(&[dash, gap]);
                2
            }
            LineStyle::Dot => {
                strokes[..2].copy_from_slice(&[dot, gap]);
                2
            }
            LineStyle::DashDot => {
                strokes[..4].copy_from_slice(&[dash, gap, dot, gap]);
                4
            }
            LineStyle::DashDotDot => {
                strokes = [dash, gap, dot, gap, dot, gap];
                6
            }
            LineStyle::Solid | LineStyle::Default => return None,
        };
        Some(Pattern {
            style,
            strokes,
            wrap,
        })
    }

    fn stroke(&self, i: usize) -> f64 {
        self.strokes[i % self.wrap]
    }

    /// The pattern's length; a pattern of nothing (a line of no width) never advances.
    fn length(&self) -> f64 {
        self.strokes[..self.wrap].iter().sum()
    }

    /// `SH_SEGMENT`: the pattern from `a` towards `b`, starting afresh.
    pub(super) fn segment(&self, a: Point, b: Point, out: &mut Vec<(Point, Point)>) {
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if !positive(self.length()) || !len.is_finite() {
            return;
        }
        let dir = if len > 0.0 {
            ((b.0 - a.0) / len, (b.1 - a.1) / len)
        } else {
            (0.0, 0.0)
        };
        let at = |d: f64| (a.0 + dir.0 * d, a.1 + dir.1 * d);
        let mut walked = 0.0;
        for i in 0..10_000 {
            if walked > len {
                break;
            }
            let next = walked + self.stroke(i);
            if i % 2 == 0 {
                out.push((at(walked), at(next.min(len))));
            }
            walked = next;
        }
    }

    /// `SH_ARC`: the pattern round `arc` the way of rising angle, from whichever end that
    /// starts at, starting afresh. A dash follows the arc in half-degree steps; a dot is a
    /// chord.
    pub(super) fn arc(&self, arc: &ArcGeom, out: &mut Vec<(Point, Point)>) {
        let r = arc.radius;
        let circumference = TAU * r;
        if !positive(self.length()) || !positive(circumference) {
            return;
        }
        let mut start = arc.start + arc.sweep.min(0.0);
        let end = start
            + if arc.sweep == 0.0 {
                TAU
            } else {
                arc.sweep.abs()
            };
        let at = |a: f64| (arc.center.0 + r * a.cos(), arc.center.1 + r * a.sin());
        let step = 0.5 * PI / 180.0;
        let mut i = 0;
        while i < 10_000 && start < end {
            let stop = (start + TAU * self.stroke(i) / circumference).min(end);
            if i % 2 == 0 {
                let dash = self.style == LineStyle::Dash
                    || (matches!(self.style, LineStyle::DashDot | LineStyle::DashDotDot)
                        && i % self.wrap == 0);
                if dash {
                    let mut a = start;
                    while a < stop {
                        let b = (a + step).min(stop);
                        out.push((at(a), at(b)));
                        a += step;
                    }
                } else {
                    out.push((at(start), at(stop)));
                }
            }
            start = stop;
            i += 1;
        }
    }

    /// `SH_LINE_CHAIN`: the pattern along `points`, carried across the vertices.
    pub(super) fn chain(&self, points: &[Point], closed: bool, out: &mut Vec<(Point, Point)>) {
        if !positive(self.length()) {
            return;
        }
        let mut element = 0;
        let mut remaining = self.strokes[0];
        let close = closed.then(|| (points.last(), points.first()));
        let pairs = points
            .windows(2)
            .map(|w| (w[0], w[1]))
            .chain(close.and_then(|(a, b)| Some((*a?, *b?))));
        for (a, b) in pairs {
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if !positive(len) {
                continue;
            }
            let step = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            let mut start = a;
            let mut walked = 0.0;
            while walked < len {
                let length = remaining.min(len - walked);
                let next = (start.0 + step.0 * length, start.1 + step.1 * length);
                if element % 2 == 0 {
                    out.push((start, next));
                }
                walked += length;
                remaining -= length;
                start = next;
                if remaining <= 0.0 {
                    element += 1;
                    remaining = self.stroke(element);
                }
            }
        }
    }

    /// The pattern along each side of a closed outline, starting afresh at each corner, as
    /// `MakeEffectiveShapes` gives a polygon's or a rectangle's sides as segments.
    pub(super) fn sides(&self, points: &[Point], out: &mut Vec<(Point, Point)>) {
        let n = points.len();
        if n < 2 {
            return;
        }
        for i in 0..n {
            let (a, b) = (points[i], points[(i + 1) % n]);
            if n == 2 && i == 1 {
                break;
            }
            self.segment(a, b, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(pieces: &[(Point, Point)]) -> f64 {
        pieces
            .iter()
            .map(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1))
            .sum()
    }

    /// ISO 128-2 with KiCad's correction: a dash of 11 widths, a gap of 4, a dot of a fifth.
    #[test]
    fn a_dashed_segment_is_cut_into_dashes_and_gaps() {
        let p = Pattern::new(LineStyle::Dash, 1.0, 12.0, 3.0).unwrap();
        let mut out = Vec::new();
        p.segment((0.0, 0.0), (40.0, 0.0), &mut out);
        // Dashes at 0..11, 15..26, 30..40 (cut at the end).
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[1], ((15.0, 0.0), (26.0, 0.0)));
        assert_eq!(out[2].1, (40.0, 0.0));
        assert!(Pattern::new(LineStyle::Solid, 1.0, 12.0, 3.0).is_none());
        let dots = Pattern::new(LineStyle::Dot, 1.0, 12.0, 3.0).unwrap();
        let mut out = Vec::new();
        dots.segment((0.0, 0.0), (10.0, 0.0), &mut out);
        assert_eq!(out.len(), 3);
        assert!((total(&out) - 0.6).abs() < 1e-9);
    }

    /// A chain carries the pattern round its corners; its sides start afresh.
    #[test]
    fn a_chain_carries_the_pattern_round_corners() {
        let p = Pattern::new(LineStyle::Dash, 1.0, 12.0, 3.0).unwrap();
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let mut carried = Vec::new();
        p.chain(&square, true, &mut carried);
        // 40 long: dashes over 0..11, 15..26, 30..40, the first across the first corner.
        assert!((total(&carried) - 32.0).abs() < 1e-9, "{carried:?}");
        let mut sides = Vec::new();
        p.sides(&square, &mut sides);
        // Each side of 10 is one dash of 10.
        assert_eq!(sides.len(), 4);
        assert!((total(&sides) - 40.0).abs() < 1e-9);
    }

    /// A dashed arc follows the arc; it starts at the end of lower angle, whichever way the
    /// arc was given.
    #[test]
    fn a_dashed_arc_follows_the_arc() {
        let p = Pattern::new(LineStyle::Dash, 1.0, 12.0, 3.0).unwrap();
        let r = 30.0 / PI;
        let arc = ArcGeom {
            center: (0.0, 0.0),
            radius: r,
            start: 0.0,
            sweep: PI,
        };
        let back = ArcGeom {
            start: PI,
            sweep: -PI,
            ..arc
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        p.arc(&arc, &mut a);
        p.arc(&back, &mut b);
        assert_eq!(a, b);
        // Half a circle of 60 is 30 long: dashes of 11, 11 and 0 (a gap ends it at 30).
        assert!((total(&a) - 22.0).abs() < 0.05, "{}", total(&a));
        for (p, _) in &a {
            assert!(((p.0).hypot(p.1) - r).abs() < 1e-9);
        }
    }
}
