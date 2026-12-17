// Ported from KiCad: none (Leadframe's overlay: shapes an agent draws over a picture of the board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shapes drawn over the board, above every layer, at a fixed width on screen: lines, closed
//! outlines, circles and marked points, each in a colour and with an optional label in the
//! stroke font.
//!
//! The shapes are in board units. Their pens, point markers and labels are sized in pixels,
//! so the renderer builds their triangles for the zoom it draws at.

use lf_board::font;
use lf_board::{HorizAlign, TextAttributes, VertAlign};
use lf_geom::{EdaAngle, Vector2I, ki_round};

use crate::colors::Color;
use crate::tessellate::{Mesh, Point};

/// The width of an overlay line, in pixels.
pub const OVERLAY_LINE_PX: f64 = 2.0;
/// How far a point's cross reaches from the point, in pixels.
pub const OVERLAY_MARKER_PX: f64 = 5.0;
/// The height of a label's letters, in pixels.
pub const OVERLAY_LABEL_PX: f64 = 12.0;
/// How far a label sits from the place it labels, in pixels.
const LABEL_GAP_PX: f64 = 4.0;
/// The most a circle's pieces stray from it, as a fraction of its radius, however far the view
/// zooms in: it keeps the number of pieces of a huge circle bounded.
const MAX_CIRCLE_ERROR_FRACTION: f64 = 1e-4;
/// The largest board coordinate, in board units.
const LIMIT: f64 = i32::MAX as f64;

/// The shape of an overlay item, in board units.
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayGeometry {
    /// An open line through the points.
    Polyline(Vec<Point>),
    /// A closed outline through the points, not filled.
    Polygon(Vec<Point>),
    /// A circle's outline.
    Circle { center: Point, radius: f64 },
    /// A point, marked with a cross.
    Point(Point),
}

/// One overlay shape: its geometry, colour and label.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayShape {
    pub geometry: OverlayGeometry,
    pub color: Color,
    /// Text drawn beside the shape; none when empty.
    pub label: String,
}

/// Shapes drawn over the board, in order, above every layer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overlay {
    pub shapes: Vec<OverlayShape>,
}

impl Overlay {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// The overlay's triangles at `iu_per_px` board units a pixel, as runs of shapes of one
    /// colour in drawing order. `mirrored` says the view is seen from the back, so that labels
    /// still read left to right and sit to the right of what they label.
    pub(crate) fn runs(&self, iu_per_px: f64, mirrored: bool) -> Vec<(Color, Mesh)> {
        let mut runs: Vec<(Color, Mesh)> = Vec::new();
        for shape in &self.shapes {
            if runs.last().is_none_or(|(c, _)| *c != shape.color) {
                runs.push((shape.color, Mesh::default()));
            }
            let mesh = &mut runs.last_mut().expect("a run was just pushed").1;
            draw_shape(mesh, shape, iu_per_px, mirrored);
        }
        runs.retain(|(_, m)| !m.indices.is_empty());
        runs
    }
}

/// The error a curve's pieces may have at `iu_per_px`: a quarter of a pixel, coarser for a
/// circle so large that would take too many pieces.
fn max_error(iu_per_px: f64, radius: f64) -> i32 {
    let e = (iu_per_px / 4.0)
        .max(radius * MAX_CIRCLE_ERROR_FRACTION)
        .max(1.0);
    e.min(LIMIT) as i32
}

fn draw_shape(mesh: &mut Mesh, shape: &OverlayShape, iu_per_px: f64, mirrored: bool) {
    let width = OVERLAY_LINE_PX * iu_per_px;
    let error = max_error(iu_per_px, 0.0);
    let gap = LABEL_GAP_PX * iu_per_px;
    // Screen right, in board X.
    let right = if mirrored { -1.0 } else { 1.0 };
    let anchor = match &shape.geometry {
        OverlayGeometry::Polyline(points) | OverlayGeometry::Polygon(points) => {
            let closed = matches!(shape.geometry, OverlayGeometry::Polygon(_));
            mesh.add_polyline(points, closed, width, error);
            points.first().map(|p| (p.0 + right * gap, p.1 - gap))
        }
        OverlayGeometry::Circle { center, radius } => {
            mesh.add_stroke_ring(*center, *radius, width, max_error(iu_per_px, *radius));
            let d = radius * std::f64::consts::FRAC_1_SQRT_2;
            Some((center.0 + right * (d + gap), center.1 - d - gap))
        }
        OverlayGeometry::Point(p) => {
            let r = OVERLAY_MARKER_PX * iu_per_px;
            mesh.add_line((p.0 - r, p.1 - r), (p.0 + r, p.1 + r), width);
            mesh.add_line((p.0 - r, p.1 + r), (p.0 + r, p.1 - r), width);
            Some((p.0 + right * (r + gap), p.1 - r - gap))
        }
    };
    if let Some(at) = anchor
        && !shape.label.is_empty()
    {
        draw_label(mesh, &shape.label, at, iu_per_px, mirrored);
    }
}

/// A label in the stroke font, its bottom-left corner (as seen on screen) at `at`.
fn draw_label(mesh: &mut Mesh, text: &str, at: Point, iu_per_px: f64, mirrored: bool) {
    let size = OVERLAY_LABEL_PX * iu_per_px;
    // Text too large for board units, or off the board's range, isn't drawn.
    if !(1.0..LIMIT / 4.0).contains(&size) || at.0.abs() >= LIMIT || at.1.abs() >= LIMIT {
        return;
    }
    let size = ki_round(size);
    let attrs = TextAttributes {
        size: Vector2I::new(size, size),
        // `GetPenSizeForNormal`.
        stroke_width: ki_round(f64::from(size) / 8.0),
        h_align: HorizAlign::Left,
        v_align: VertAlign::Bottom,
        // Seen from the back, the view mirrors the board; mirrored text reads right.
        mirrored,
        ..TextAttributes::default()
    };
    let pen = f64::from(attrs.stroke_width).max(iu_per_px);
    let at = Vector2I::new(ki_round(at.0), ki_round(at.1));
    for line in font::stroke_polylines(text, &attrs, at, EdaAngle::ANGLE_0) {
        mesh.add_stroke(&line, pen, max_error(iu_per_px, 0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(geometry: OverlayGeometry, color: Color, label: &str) -> OverlayShape {
        OverlayShape {
            geometry,
            color,
            label: label.to_string(),
        }
    }

    #[test]
    fn shapes_of_one_colour_in_a_row_share_a_run() {
        let red = Color::from_css_rgba(255, 0, 0, 1.0);
        let overlay = Overlay {
            shapes: vec![
                shape(OverlayGeometry::Point((0.0, 0.0)), red, ""),
                shape(OverlayGeometry::Point((1e6, 0.0)), red, ""),
                shape(OverlayGeometry::Point((2e6, 0.0)), Color::WHITE, ""),
                shape(OverlayGeometry::Point((3e6, 0.0)), red, ""),
            ],
        };
        let runs = overlay.runs(10_000.0, false);
        let colors: Vec<Color> = runs.iter().map(|(c, _)| *c).collect();
        assert_eq!(colors, [red, Color::WHITE, red]);
    }

    #[test]
    fn lines_are_a_fixed_number_of_pixels_wide() {
        for iu_per_px in [1_000.0, 100_000.0] {
            let overlay = Overlay {
                shapes: vec![shape(
                    OverlayGeometry::Polyline(vec![(0.0, 0.0), (1e9, 0.0)]),
                    Color::WHITE,
                    "",
                )],
            };
            let runs = overlay.runs(iu_per_px, false);
            let [x0, y0, x1, y1] = runs[0].1.bounds().unwrap();
            assert!((y1 - y0 - OVERLAY_LINE_PX * iu_per_px).abs() < iu_per_px * 0.01);
            assert!(x1 - x0 >= 1e9);
        }
    }

    #[test]
    fn a_label_reads_to_the_right_on_screen_from_either_side() {
        let overlay = |label: &str| Overlay {
            shapes: vec![shape(
                OverlayGeometry::Point((0.0, 0.0)),
                Color::WHITE,
                label,
            )],
        };
        let front = overlay("LABEL").runs(10_000.0, false)[0]
            .1
            .bounds()
            .unwrap();
        let bare = overlay("").runs(10_000.0, false)[0].1.bounds().unwrap();
        assert!(
            front[2] > bare[2] * 4.0,
            "the label runs right of the point"
        );
        let back = overlay("LABEL").runs(10_000.0, true)[0].1.bounds().unwrap();
        // Board X runs leftwards on screen from the back, so the label runs to -X.
        assert!(
            back[0] < bare[0] * 4.0,
            "the label runs right on screen: {back:?}"
        );
    }

    #[test]
    fn a_huge_circle_has_a_bounded_number_of_pieces() {
        let overlay = Overlay {
            shapes: vec![shape(
                OverlayGeometry::Circle {
                    center: (0.0, 0.0),
                    radius: 2e9,
                },
                Color::WHITE,
                "",
            )],
        };
        let runs = overlay.runs(1.0, false);
        assert!(runs[0].1.vertices.len() < 10_000);
    }
}
