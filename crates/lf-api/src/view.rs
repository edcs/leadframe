// Ported from KiCad: none (Leadframe's summaries for the public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board items as the interface describes them: millimetres, degrees and strings.
//!
//! Bounding boxes here come from item geometry alone (pads, shape outlines and control
//! points), without texts or stroke widths. They are close to KiCad's but not ported from it.

use lf_board::{Board, BoardItem, Footprint, ItemId, Pad, PadAttrib, PcbLayerId, Shape, ShapeKind};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, iu_to_mm};
use lf_inspect::ResolvedFrame;

use crate::result::{
    BoxMm, FieldInfo, FootprintDetail, FootprintModel, FootprintSummary, PadInfo, PointMm,
};

/// The interface's name for an item's type.
pub use lf_inspect::kind_name;

pub fn point_mm(p: Vector2I) -> PointMm {
    PointMm {
        x: iu_to_mm(p.x),
        y: iu_to_mm(p.y),
    }
}

/// A growing bounding box in internal units.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extent(Option<(f64, f64, f64, f64)>);

impl Extent {
    pub fn add(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.0 = Some(match self.0 {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    }

    pub fn add_point(&mut self, p: Vector2I) {
        self.add(f64::from(p.x), f64::from(p.y));
    }

    pub fn to_mm(self) -> Option<BoxMm> {
        self.0.map(|(x0, y0, x1, y1)| BoxMm {
            x_min: x0 / lf_geom::IU_PER_MM,
            y_min: y0 / lf_geom::IU_PER_MM,
            x_max: x1 / lf_geom::IU_PER_MM,
            y_max: y1 / lf_geom::IU_PER_MM,
        })
    }

    /// The box in a frame. In the page frame this is [`Extent::to_mm`].
    pub fn to_frame(self, frame: &ResolvedFrame) -> Option<BoxMm> {
        self.0.map(|(x0, y0, x1, y1)| {
            let a = frame.to_frame_f64(x0, y0);
            let c = frame.to_frame_f64(x1, y1);
            BoxMm {
                x_min: a.x.min(c.x),
                y_min: a.y.min(c.y),
                x_max: a.x.max(c.x),
                y_max: a.y.max(c.y),
            }
        })
    }
}

/// Adds a shape's extent, in board coordinates. `fp` places a footprint's shape, which is kept
/// in the footprint's frame.
pub fn add_shape(extent: &mut Extent, shape: &Shape, fp: Option<&TransformTrs>) {
    let place = |p: Vector2I| -> (f64, f64) {
        match fp {
            Some(t) => t.apply_f64(f64::from(p.x), f64::from(p.y)),
            None => (f64::from(p.x), f64::from(p.y)),
        }
    };
    let scale = |len: f64| match fp {
        Some(t) => t.apply_linear_scale(len),
        None => len,
    };
    let mut add = |p: Vector2I| {
        let (x, y) = place(p);
        extent.add(x, y);
    };
    match shape.kind {
        ShapeKind::Segment => {
            add(shape.start);
            add(shape.end);
        }
        // All four corners: a footprint turned by an angle that isn't a right angle turns
        // them off the axes.
        ShapeKind::Rectangle => {
            for p in [
                shape.start,
                Vector2I::new(shape.end.x, shape.start.y),
                shape.end,
                Vector2I::new(shape.start.x, shape.end.y),
            ] {
                add(p);
            }
        }
        ShapeKind::Bezier => {
            for p in [shape.start, shape.bezier_c1, shape.bezier_c2, shape.end] {
                add(p);
            }
        }
        ShapeKind::Poly => {
            for i in 0..shape.poly.outline_count() {
                for p in &shape.poly.outline(i).points {
                    add(*p);
                }
            }
        }
        ShapeKind::Circle => {
            let (cx, cy) = place(shape.start);
            let r = scale(distance(shape.start, shape.end));
            extent.add(cx - r, cy - r);
            extent.add(cx + r, cy + r);
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let (cx, cy) = place(shape.ellipse.center);
            let r = scale(f64::from(
                shape.ellipse.major_radius.max(shape.ellipse.minor_radius),
            ));
            extent.add(cx - r, cy - r);
            extent.add(cx + r, cy + r);
        }
        ShapeKind::Arc => {
            let (sx, sy) = place(shape.start);
            let (mx, my) = place(shape.arc_mid);
            let (ex, ey) = place(shape.end);
            add_arc(extent, (sx, sy), (mx, my), (ex, ey));
        }
    }
}

fn distance(a: Vector2I, b: Vector2I) -> f64 {
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    dx.hypot(dy)
}

/// Adds an arc through three points: its ends, and each axis extreme its sweep passes.
fn add_arc(extent: &mut Extent, s: (f64, f64), m: (f64, f64), e: (f64, f64)) {
    extent.add(s.0, s.1);
    extent.add(m.0, m.1);
    extent.add(e.0, e.1);
    // The circle through the three points.
    let d = 2.0 * (s.0 * (m.1 - e.1) + m.0 * (e.1 - s.1) + e.0 * (s.1 - m.1));
    if d.abs() < 1e-9 {
        return; // Straight: the points already cover it.
    }
    let sq = |p: (f64, f64)| p.0 * p.0 + p.1 * p.1;
    let cx = (sq(s) * (m.1 - e.1) + sq(m) * (e.1 - s.1) + sq(e) * (s.1 - m.1)) / d;
    let cy = (sq(s) * (e.0 - m.0) + sq(m) * (s.0 - e.0) + sq(e) * (m.0 - s.0)) / d;
    let r = (s.0 - cx).hypot(s.1 - cy);
    let tau = std::f64::consts::TAU;
    let angle = |p: (f64, f64)| (p.1 - cy).atan2(p.0 - cx).rem_euclid(tau);
    let a0 = angle(s);
    let span = (angle(e) - a0).rem_euclid(tau);
    let to_mid = (angle(m) - a0).rem_euclid(tau);
    // Sweeping up from the start reaches the middle before the end, or the arc runs the
    // other way.
    let upward = to_mid <= span;
    for k in 0..4 {
        let theta = f64::from(k) * tau / 4.0;
        let along = if upward {
            (theta - a0).rem_euclid(tau) <= span
        } else {
            (a0 - theta).rem_euclid(tau) <= tau - span
        };
        if along {
            extent.add(cx + r * theta.cos(), cy + r * theta.sin());
        }
    }
}

/// The footprint's anchor, orientation and placement as the interface gives them, in a frame.
pub fn footprint_summary(
    board: &Board,
    id: &ItemId,
    fp: &Footprint,
    frame: &ResolvedFrame,
) -> FootprintSummary {
    let extent = footprint_extent(board, fp);
    FootprintSummary {
        id: id.to_string(),
        reference: field_text(board, fp, "Reference"),
        value: field_text(board, fp, "Value"),
        lib_id: fp.fpid.format(),
        position_mm: frame.to_frame(fp.position()),
        rotation_deg: frame.angle_to_frame(fp.orientation()),
        side: if fp.is_flipped() { "back" } else { "front" }.to_string(),
        locked: fp.locked,
        bbox_mm: extent.to_frame(frame),
    }
}

/// The box of a footprint's pads and shapes, without its fields and other text.
pub fn footprint_extent(board: &Board, fp: &Footprint) -> Extent {
    let mut extent = Extent::default();
    for pad in fp.pads.iter().filter_map(|p| match board.item(p) {
        Some(BoardItem::Pad(pad)) => Some(pad),
        _ => None,
    }) {
        add_pad(&mut extent, pad, &fp.transform);
    }
    for key in &fp.drawings {
        if let Some(BoardItem::Shape(shape)) = board.item(key) {
            add_shape(&mut extent, shape, Some(&fp.transform));
        }
    }
    extent
}

/// The footprint with its fields and pads, in a frame.
pub fn footprint_detail(
    board: &Board,
    id: &ItemId,
    fp: &Footprint,
    frame: &ResolvedFrame,
) -> FootprintDetail {
    let fields = fp
        .fields
        .iter()
        .filter_map(|key| match board.item(key) {
            Some(BoardItem::Field(field)) => Some(FieldInfo {
                name: field.name(),
                text: field.text.text.text.clone(),
            }),
            _ => None,
        })
        .collect();
    let pads = fp
        .pads
        .iter()
        .filter_map(|key| match board.item(key) {
            Some(BoardItem::Pad(pad)) => Some(pad_info(key, pad, Some(&fp.transform), frame)),
            _ => None,
        })
        .collect();
    FootprintDetail {
        summary: footprint_summary(board, id, fp, frame),
        fields,
        pads,
        models: fp.models.iter().map(FootprintModel::from).collect(),
    }
}

/// The text of the footprint's field with this name, or an empty string.
pub fn field_text(board: &Board, fp: &Footprint, name: &str) -> String {
    fp.fields
        .iter()
        .find_map(|key| match board.item(key) {
            Some(BoardItem::Field(field)) if field.name() == name => {
                Some(field.text.text.text.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// The pad on the board, in a frame.
pub fn pad_info(
    id: &ItemId,
    pad: &Pad,
    fp: Option<&TransformTrs>,
    frame: &ResolvedFrame,
) -> PadInfo {
    let size = pad.padstack.size(PcbLayerId::F_CU);
    PadInfo {
        id: id.to_string(),
        number: pad.number.clone(),
        net: pad.net.clone(),
        position_mm: frame.to_frame(pad.position(fp)),
        rotation_deg: frame.angle_to_frame(pad.orientation(fp)),
        size_mm: point_mm(size),
        attribute: match pad.attribute() {
            PadAttrib::Pth => "pth",
            PadAttrib::Smd => "smd",
            PadAttrib::Conn => "conn",
            PadAttrib::Npth => "npth",
            PadAttrib::NonComponent => "none",
        }
        .to_string(),
    }
}

/// Adds the pad's copper rectangle, turned with the pad.
fn add_pad(extent: &mut Extent, pad: &Pad, fp: &TransformTrs) {
    let size = pad.padstack.size(PcbLayerId::F_CU);
    let centre = pad.position(Some(fp));
    let angle: EdaAngle = pad.orientation(Some(fp));
    let (hw, hh) = (
        fp.apply_linear_scale(f64::from(size.x) / 2.0),
        fp.apply_linear_scale(f64::from(size.y) / 2.0),
    );
    let (c, s) = (angle.cos().abs(), angle.sin().abs());
    let (ex, ey) = (hw * c + hh * s, hw * s + hh * c);
    let (x, y) = (f64::from(centre.x), f64::from(centre.y));
    extent.add(x - ex, y - ey);
    extent.add(x + ex, y + ey);
}

/// The bounding box of every shape on Edge.Cuts, the board's own and its footprints'.
pub fn outline_extent(board: &Board) -> Extent {
    let mut extent = Extent::default();
    let mut owners: std::collections::HashMap<ItemId, TransformTrs> =
        std::collections::HashMap::new();
    for (_, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            for key in &fp.drawings {
                owners.insert(*key, fp.transform);
            }
        }
    }
    for (id, item) in board.items() {
        if let BoardItem::Shape(shape) = item
            && shape.layer == PcbLayerId::EDGE_CUTS
        {
            add_shape(&mut extent, shape, owners.get(id));
        }
    }
    extent
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A footprint rectangle turned by 45 degrees: its box takes in every corner.
    #[test]
    fn a_turned_rectangle_covers_all_four_corners() {
        let shape = Shape {
            kind: ShapeKind::Rectangle,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(2_000_000, 1_000_000),
            ..Shape::default()
        };
        let turned = TransformTrs {
            rotate: EdaAngle::from_degrees(45.0),
            ..TransformTrs::default()
        };
        let mut extent = Extent::default();
        add_shape(&mut extent, &shape, Some(&turned));
        let bbox = extent.to_mm().unwrap();
        // Each corner, turned the way the transform turns it.
        for (x, y) in [(0.0, 0.0), (2e6, 0.0), (2e6, 1e6), (0.0, 1e6)] {
            let (bx, by) = turned.apply_f64(x, y);
            let (bx, by) = (bx / 1e6, by / 1e6);
            assert!(
                bbox.x_min <= bx + 1e-9 && bx <= bbox.x_max + 1e-9,
                "{bbox:?} {bx}"
            );
            assert!(
                bbox.y_min <= by + 1e-9 && by <= bbox.y_max + 1e-9,
                "{bbox:?} {by}"
            );
        }
    }
}
