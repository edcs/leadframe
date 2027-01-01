// Ported from KiCad: common/font/outline_decomposer.cpp (OUTLINE_DECOMPOSER), include/font/outline_decomposer.h (CONTOUR, GLYPH_SIZE_SCALER), common/font/outline_font.cpp (contourIsFilled, contourIsHole, the tofu box and the hole assignment of getTextAsGlyphsUnlocked), libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN_BASE::PointInside) @ 97647cd
// Deliberate differences: holes are given to outlines here, in font units before the glyph is scaled, mirrored, turned and truncated to nanometres, where KiCad does it on the placed SHAPE_LINE_CHAINs; the two differ only for a hole whose first point lies within a nanometre of an outline. `PointInside` is therefore on doubles, without KiCad's integer rescale. The contours of a glyph are returned rather than cached.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OUTLINE_DECOMPOSER`: a glyph outline as polylines in font units, and its holes.

use crate::outline::{DecomposeSink, Orientation, Outline};
use lf_geom::bezier::BezierPoly;

/// `GLYPH_SIZE_SCALER`: 26.6 units at 1152 dpi to font units, `72 / 1152`.
pub const GLYPH_SIZE_SCALER: f64 = 72.0 / 1152.0;

/// `ADVANCED_CFG::m_FontErrorSize`: the flattening error, in font units.
pub const FONT_ERROR_SIZE: f64 = 2.0;

/// One filled outline of a glyph and the holes inside it, in font units, y up.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    pub points: Vec<(f64, f64)>,
    pub holes: Vec<Vec<(f64, f64)>>,
}

/// A glyph as KiCad decomposes it. `tofu` is set when the glyph could not be loaded and
/// KiCad's placeholder box stands in for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GlyphContours {
    pub outlines: Vec<Contour>,
    pub tofu: bool,
}

/// `CONTOUR`.
#[derive(Debug, Clone)]
pub(crate) struct RawContour {
    points: Vec<(f64, f64)>,
    winding: i32,
    orientation: Orientation,
}

fn to_vector_2d(p: (i32, i32)) -> (f64, f64) {
    (
        f64::from(p.0) * GLYPH_SIZE_SCALER,
        f64::from(p.1) * GLYPH_SIZE_SCALER,
    )
}

/// `OUTLINE_DECOMPOSER`.
struct Decomposer {
    contours: Vec<RawContour>,
    last_end_point: (f64, f64),
    orientation: Orientation,
}

impl Decomposer {
    fn new_contour(&mut self) {
        self.contours.push(RawContour {
            points: Vec::new(),
            winding: 0,
            orientation: self.orientation,
        });
    }

    /// `addContourPoint`: drops a point equal to the last one.
    fn add_contour_point(&mut self, p: (f64, f64)) {
        let points = &mut self.contours.last_mut().expect("a contour is open").points;
        if points.last() != Some(&p) {
            points.push(p);
        }
    }

    fn bezier(&mut self, ctrl: Vec<(f64, f64)>, end: (i32, i32)) {
        for p in BezierPoly::from_doubles(ctrl).get_poly_f64(FONT_ERROR_SIZE) {
            self.add_contour_point(p);
        }
        self.last_end_point = to_vector_2d(end);
    }
}

impl DecomposeSink for Decomposer {
    fn move_to(&mut self, to: (i32, i32)) {
        self.last_end_point = to_vector_2d(to);
        self.new_contour();
        self.add_contour_point(self.last_end_point);
    }

    fn line_to(&mut self, to: (i32, i32)) {
        self.last_end_point = to_vector_2d(to);
        self.add_contour_point(self.last_end_point);
    }

    fn conic_to(&mut self, control: (i32, i32), to: (i32, i32)) {
        let ctrl = vec![self.last_end_point, to_vector_2d(control), to_vector_2d(to)];
        self.bezier(ctrl, to);
    }

    fn cubic_to(&mut self, control1: (i32, i32), control2: (i32, i32), to: (i32, i32)) {
        let ctrl = vec![
            self.last_end_point,
            to_vector_2d(control1),
            to_vector_2d(control2),
            to_vector_2d(to),
        ];
        self.bezier(ctrl, to);
    }
}

/// `OUTLINE_DECOMPOSER::winding`: 1 for clockwise, -1 for anticlockwise, 0 for neither.
fn winding(contour: &[(f64, f64)]) -> i32 {
    if contour.len() < 2 {
        return 0;
    }
    let len = contour.len();
    let mut sum = 0.0;
    for i in 0..len - 1 {
        let (p1, p2) = (contour[i], contour[i + 1]);
        sum += (p2.0 - p1.0) * (p2.1 + p1.1);
    }
    sum += (contour[0].0 - contour[len - 1].0) * (contour[0].1 + contour[len - 1].1);
    if sum > 0.0 {
        1
    } else if sum < 0.0 {
        -1
    } else {
        0
    }
}

/// `OUTLINE_DECOMPOSER::OutlineToSegments`: `None` where FreeType fails to decompose.
pub(crate) fn outline_to_segments(outline: &Outline) -> Option<Vec<RawContour>> {
    let mut d = Decomposer {
        contours: Vec::new(),
        last_end_point: (0.0, 0.0),
        // `newContour` asks FT_Outline_Get_Orientation of the whole outline each time.
        orientation: outline.orientation(),
    };
    if !outline.decompose(&mut d) {
        return None;
    }
    for c in &mut d.contours {
        c.winding = winding(&c.points);
    }
    Some(d.contours)
}

/// `contourIsFilled`.
fn contour_is_filled(c: &RawContour) -> bool {
    match c.orientation {
        Orientation::TrueType => c.winding == 1,
        Orientation::PostScript => c.winding == -1,
        Orientation::None => false,
    }
}

/// `SHAPE_LINE_CHAIN_BASE::PointInside( aPt, 0 )` on a closed chain, in doubles.
fn point_inside(chain: &[(f64, f64)], p: (f64, f64)) -> bool {
    let n = chain.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let p1 = chain[i];
        let p2 = chain[(i + 1) % n];
        let diff = (p2.0 - p1.0, p2.1 - p1.1);
        if diff.1 == 0.0 {
            continue;
        }
        let d = diff.0 * (p.1 - p1.1) / diff.1;
        if ((p1.1 >= p.1) != (p2.1 >= p.1)) && (p.0 - p1.0 < d) {
            inside = !inside;
        }
    }
    inside
}

/// The outlines and holes of `getTextAsGlyphsUnlocked`: filled contours become outlines in
/// order, then each hole goes into the first outline holding its first point, or becomes an
/// outline of its own.
pub(crate) fn assign_holes(contours: Vec<RawContour>) -> Vec<Contour> {
    let mut outlines = Vec::new();
    let mut holes = Vec::new();
    for c in contours {
        if contour_is_filled(&c) {
            outlines.push(Contour {
                points: c.points,
                holes: Vec::new(),
            });
        } else {
            holes.push(c.points);
        }
    }
    for hole in holes {
        let Some(&first) = hole.first() else {
            continue;
        };
        match outlines.iter_mut().find(|o| point_inside(&o.points, first)) {
            Some(outline) => outline.holes.push(hole),
            None => outlines.push(Contour {
                points: hole,
                holes: Vec::new(),
            }),
        }
    }
    outlines
}

/// The box KiCad draws for a glyph it could not load (`outline_font.cpp:539-561`), for a
/// HarfBuzz advance in 26.6 units and the char size the run was set at.
pub fn tofu_contours(x_advance: i32, char_size: u32) -> GlyphContours {
    let scaler = f64::from(char_size);
    let hb_advance = f64::from(x_advance) * GLYPH_SIZE_SCALER;
    // BOX2D( position, size ), whose size KiCad then uses as the far corner.
    let mut pos = (scaler * 0.03, 0.0);
    let mut size = (hb_advance - scaler * 0.02, scaler * 0.72);
    let corners =
        |pos: (f64, f64), size: (f64, f64)| vec![pos, (size.0, pos.1), size, (pos.0, size.1)];
    let outline = RawContour {
        points: corners(pos, size),
        winding: 1,
        orientation: Orientation::TrueType,
    };
    pos = (pos.0 + scaler * 0.06, pos.1 + scaler * 0.06);
    size = (size.0 - scaler * 0.06, size.1 - scaler * 0.06);
    let hole = RawContour {
        points: corners(pos, size),
        winding: 1,
        orientation: Orientation::None,
    };
    GlyphContours {
        outlines: assign_holes(vec![outline, hole]),
        tofu: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winding_is_one_for_clockwise_in_y_up() {
        let cw = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
        assert_eq!(winding(&cw), 1);
        let mut ccw = cw;
        ccw.reverse();
        assert_eq!(winding(&ccw), -1);
        assert_eq!(winding(&cw[..1]), 0);
    }

    #[test]
    fn a_hole_outside_every_outline_becomes_an_outline() {
        let square = |x: f64| vec![(x, 0.0), (x, 1.0), (x + 1.0, 1.0), (x + 1.0, 0.0)];
        let filled = RawContour {
            points: square(0.0),
            winding: 1,
            orientation: Orientation::TrueType,
        };
        let stray = RawContour {
            points: square(5.0),
            winding: -1,
            orientation: Orientation::TrueType,
        };
        let out = assign_holes(vec![filled, stray]);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|c| c.holes.is_empty()));
    }
}
