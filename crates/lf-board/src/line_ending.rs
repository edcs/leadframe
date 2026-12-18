// Ported from KiCad: common/line_ending.cpp (LINE_ENDING::GetEffectiveSize, GetShortenDepth, GetCurveOrientationDepth, GetShapes), include/line_ending.h (DEFAULT_RATIO_LENGTH, DEFAULT_RATIO_WIDTH) @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The size, shortening and outline of a line ending.

use lf_geom::maths;
use lf_geom::{EdaAngle, Vector2I, ki_round};

use crate::stroke_params::{LineEnding, LineEndingStyle};

/// `LINE_ENDING::DEFAULT_RATIO_LENGTH` and `DEFAULT_RATIO_WIDTH`.
const DEFAULT_RATIO: f64 = 5.0;

impl LineEnding {
    /// `GetEffectiveSize`: the length and width, from the ending's own or from the line's width.
    pub fn effective_size(&self, line_width: i32) -> Vector2I {
        let auto_len = ki_round(f64::from(line_width) * DEFAULT_RATIO);
        let auto_wid = ki_round(f64::from(line_width) * DEFAULT_RATIO);

        let len = if self.length > 0 {
            self.length
        } else if self.width > 0 {
            self.width
        } else {
            auto_len
        };
        let wid = if self.width > 0 {
            self.width
        } else if self.length > 0 {
            self.length
        } else {
            auto_wid
        };
        Vector2I::new(len, wid)
    }

    /// `GetShortenDepth`: how far the body stops short of the end.
    pub fn shorten_depth(&self, line_width: i32) -> i32 {
        if self.style == LineEndingStyle::None {
            return 0;
        }
        let size = self.effective_size(line_width);
        let mut raw = match self.style {
            LineEndingStyle::Arrow => size.x,
            LineEndingStyle::ArrowOpen => 0,
            _ => size.x / 2,
        };
        if self.stroke.width > 0 {
            raw = (raw - self.stroke.width / 2).max(0);
        }
        raw
    }

    /// `GetCurveOrientationDepth`.
    pub fn curve_orientation_depth(&self, line_width: i32) -> i32 {
        if self.style == LineEndingStyle::ArrowOpen {
            return self.effective_size(line_width).x;
        }
        self.shorten_depth(line_width)
    }

    /// `GetShapes`: the outline of the ending at `point`, pointing along `tangent`. Empty for
    /// no ending.
    pub fn shapes(&self, point: Vector2I, tangent: EdaAngle, line_width: i32) -> Vec<Vector2I> {
        let size = self.effective_size(line_width);
        let (size_x, size_y) = (size.x, size.y);
        let mut polygon: Vec<Vector2I> = match self.style {
            LineEndingStyle::None => return Vec::new(),
            LineEndingStyle::Arrow => {
                let half_width = size_y / 2;
                vec![
                    Vector2I::new(0, 0),
                    Vector2I::new(-size_x, half_width),
                    Vector2I::new(-size_x, -half_width),
                    Vector2I::new(0, 0),
                ]
            }
            LineEndingStyle::ArrowOpen => {
                let half_width = size_y / 2;
                vec![
                    Vector2I::new(-size_x, -half_width),
                    Vector2I::new(0, 0),
                    Vector2I::new(-size_x, half_width),
                ]
            }
            LineEndingStyle::Circle => {
                let half_x = size_x / 2;
                let half_y = size_y / 2;
                let n_seg = 32;
                (0..=n_seg)
                    .map(|i| {
                        let angle = 2.0 * std::f64::consts::PI * f64::from(i) / f64::from(n_seg);
                        Vector2I::new(
                            ki_round(f64::from(half_x) * maths::cos(angle)),
                            ki_round(f64::from(half_y) * maths::sin(angle)),
                        )
                    })
                    .collect()
            }
            LineEndingStyle::Square => {
                let half_x = size_x / 2;
                let half_y = size_y / 2;
                vec![
                    Vector2I::new(half_x, half_y),
                    Vector2I::new(half_x, -half_y),
                    Vector2I::new(-half_x, -half_y),
                    Vector2I::new(-half_x, half_y),
                    Vector2I::new(half_x, half_y),
                ]
            }
        };
        for pt in &mut polygon {
            *pt = pt.rotate(-tangent) + point;
        }
        polygon
    }
}
