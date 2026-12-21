// Ported from KiCad: common/eda_shape.cpp (EDA_SHAPE_DESC, EDA_SHAPE::getPosition, GetRadius, GetArcAngle, CalcArcAngles, GetLineStyle, SetFillModeProp, GetFillModeProp, SetCornerRadius, SetRectangleWidth, SetRectangleHeight, SetArcAngleAndEnd), include/eda_shape.h (the point, ellipse and line ending accessors), pcbnew/pcb_shape.cpp (PCB_SHAPE::rebakeFromTransform and syncLibCoords for a rectangle) @ 2608f6001b
// Deliberate differences: a shape holds its geometry as the file gave it, so the values are read and written through the owning footprint's transform for points (the board frame) and its linear scale for the radii and the line width; the ellipse angles are read as stored. A rectangle in a footprint reads as the box round its turned corners, as `rebakeFromTransform` bakes it; an edit to the box puts the library corners back in the order the file gave them, where `syncLibCoords` stores the box's corners turned back, so the rectangle is the same and an unchanged box writes back the same file, and a corner set past the opposite one reads back with the two swapped, where KiCad keeps them as set until the footprint next moves. KiCad keeps an arc's centre and moves it only through `Center`; here the centre is the one the three points give, so an arc's end moves with the centre held and the middle point is worked out again, which is what `GetArcMid` does for a changed arc. `Line Color` and `Fill Color` wait: every board class masks them (see desc_pending.toml). An ellipse arc's end points aren't kept, so `recalcEllipseArcEndpoints` has nothing to do. A point of a shape in a footprint is stored in the footprint's library coordinates, so a board value set at an odd angle reads back within a nanometre, where KiCad stores board coordinates.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EDA_SHAPE`'s properties, which `PCB_SHAPE`, `PCB_TEXTBOX` and table cells share.

use lf_board::pcb_shape::{computed_arc_mid, fp_scale_linear};
use lf_board::{
    Board, BoardItem, FillMode, ItemId, LineEndingStyle, LineStyle, Shape, ShapeKind, TextBox,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, arc, ki_round};

use crate::classes::board_item::owner_transform;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, angle, as_angle, as_text, coord_x, coord_y, length, length_iu, number, size_iu,
    with_x, with_y,
};

pub(crate) const CLASS: &str = "EDA_SHAPE";
/// `shapeProps`.
pub(crate) const GROUP: &str = "Shape Properties";

/// `ENUM_MAP<SHAPE_T>`, in `SHAPE_T`'s order.
pub const SHAPES: &[&str] = &[
    "Segment",
    "Rectangle",
    "Arc",
    "Circle",
    "Polygon",
    "Bezier",
    "Ellipse",
    "Elliptical Arc",
];
/// `ENUM_MAP<LINE_STYLE>`.
pub const LINE_STYLES: &[&str] = &["Solid", "Dashed", "Dotted", "Dash-Dot", "Dash-Dot-Dot"];
/// `ENUM_MAP<UI_FILL_MODE>`.
pub const FILLS: &[&str] = &["None", "Solid", "Hatch", "Reverse Hatch", "Cross-hatch"];
/// `ENUM_MAP<LINE_ENDING_STYLE>`.
pub const ENDINGS: &[&str] = &["None", "Arrow", "Circle", "Square", "Open Arrow"];

/// The shape of a shape or a text box.
pub(crate) fn shape(item: &BoardItem) -> Option<&Shape> {
    match item {
        BoardItem::Shape(s) => Some(s),
        BoardItem::TextBox(tb) => Some(&tb.shape),
        _ => None,
    }
}

pub(crate) fn shape_mut(item: &mut BoardItem) -> Result<&mut Shape, PropError> {
    match item {
        BoardItem::Shape(s) => Ok(s),
        BoardItem::TextBox(tb) => Ok(&mut tb.shape),
        _ => Err(PropError::Unsupported("not a shape".into())),
    }
}

pub(crate) fn text_box(item: &BoardItem) -> Option<&TextBox> {
    match item {
        BoardItem::TextBox(tb) => Some(tb),
        _ => None,
    }
}

/// `EDA_SHAPE::getPosition`, in the library frame: an arc's and an ellipse's centre, a
/// polygon's first vertex, otherwise the start. `None` for a polygon with no outline.
pub(crate) fn position(s: &Shape) -> Option<Vector2I> {
    match s.kind {
        ShapeKind::Arc => Some(arc::calc_arc_center(s.start, s.arc_mid, s.end)),
        ShapeKind::Ellipse | ShapeKind::EllipseArc => Some(s.ellipse.center),
        ShapeKind::Poly => (s.poly.outline_count() > 0)
            .then(|| s.poly.outline(0).points.first().copied())
            .flatten(),
        _ => Some(s.start),
    }
}

/// A library-frame length as the board frame has it.
fn scaled(t: &Option<TransformTrs>, v: i32) -> i32 {
    t.map_or(v, |t| ki_round(t.apply_linear_scale(f64::from(v))))
}

/// A board-frame length as the library frame keeps it.
fn unscaled(t: &Option<TransformTrs>, v: i32) -> i32 {
    t.map_or(v, |t| ki_round(t.inverse_apply_linear_scale(f64::from(v))))
}

fn at(t: &Option<TransformTrs>, p: Vector2I) -> Vector2I {
    t.map_or(p, |t| t.apply(p))
}

fn lib(t: &Option<TransformTrs>, p: Vector2I) -> Vector2I {
    t.map_or(p, |t| t.inverse_apply(p))
}

/// `PCB_SHAPE::rebakeFromTransform` for a rectangle in footprint `t`: the box round its four
/// corners in the board frame, as `Start` and `End`. `None` when the board shape is a polygon:
/// a turn that isn't a quarter, or a corner radius with a scale that isn't uniform.
fn board_rect(s: &Shape, t: &TransformTrs) -> Option<(Vector2I, Vector2I)> {
    if !t.rotate.is_cardinal() || (s.corner_radius != 0 && !t.is_uniform_scale()) {
        return None;
    }
    let corners = [
        s.start,
        Vector2I::new(s.end.x, s.start.y),
        s.end,
        Vector2I::new(s.start.x, s.end.y),
    ]
    .map(|p| t.apply(p));
    let start = corners
        .iter()
        .fold(corners[0], |m, p| Vector2I::new(m.x.min(p.x), m.y.min(p.y)));
    let end = corners
        .iter()
        .fold(corners[0], |m, p| Vector2I::new(m.x.max(p.x), m.y.max(p.y)));
    Some((start, end))
}

/// A rectangle's `Start` and `End` in the board frame: off a footprint, as stored; in one, the
/// box `board_rect` gives, or the turned library corners when the board shape is a polygon.
fn rect(s: &Shape, t: &Option<TransformTrs>) -> (Vector2I, Vector2I) {
    t.and_then(|t| board_rect(s, &t))
        .unwrap_or((at(t, s.start), at(t, s.end)))
}

/// `syncLibCoords` for a rectangle: board corners `start` and `end` go back to the library
/// frame. A boxed rectangle keeps its library corners in the order the file gave them, so an
/// unchanged box writes back the same file.
fn set_rect(s: &mut Shape, t: &Option<TransformTrs>, (start, end): (Vector2I, Vector2I)) {
    let (a, b) = (lib(t, start), lib(t, end));
    if !t.is_some_and(|t| board_rect(s, &t).is_some()) {
        (s.start, s.end) = (a, b);
        return;
    }
    let keep = |from: i32, to: i32, a: i32, b: i32| {
        if from <= to {
            (a.min(b), a.max(b))
        } else {
            (a.max(b), a.min(b))
        }
    };
    let (start_x, end_x) = keep(s.start.x, s.end.x, a.x, b.x);
    let (start_y, end_y) = keep(s.start.y, s.end.y, a.y, b.y);
    s.start = Vector2I::new(start_x, start_y);
    s.end = Vector2I::new(end_x, end_y);
}

// What the availability functions read.

fn kind(item: &BoardItem) -> Option<ShapeKind> {
    shape(item).map(|s| s.kind)
}

/// `GetShape` on the board: `rebakeFromTransform` makes a footprint's rectangle a polygon
/// when `board_rect` can't box it. A text box stays a rectangle (`OnFootprintTransformed`).
pub(crate) fn board_kind(board: &Board, id: &ItemId, item: &BoardItem) -> Option<ShapeKind> {
    match item {
        BoardItem::Shape(s)
            if s.kind == ShapeKind::Rectangle
                && owner_transform(board, id).is_some_and(|t| board_rect(s, &t).is_none()) =>
        {
            Some(ShapeKind::Poly)
        }
        _ => kind(item),
    }
}

/// `isNotPolygonOrCircle`.
pub(crate) fn is_not_polygon_or_circle(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    board_kind(board, id, item).is_some_and(|k| k != ShapeKind::Poly && k != ShapeKind::Circle)
}

/// `isCircle`.
pub(crate) fn is_circle(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind(item) == Some(ShapeKind::Circle)
}

/// `isRectangle`.
pub(crate) fn is_rectangle(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    board_kind(board, id, item) == Some(ShapeKind::Rectangle)
}

/// `isEllipseOrEllipseArc`.
pub(crate) fn is_ellipse_or_arc(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(kind(item), Some(ShapeKind::Ellipse | ShapeKind::EllipseArc))
}

/// `isEllipseArc`.
pub(crate) fn is_ellipse_arc(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind(item) == Some(ShapeKind::EllipseArc)
}

fn is_arc(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind(item) == Some(ShapeKind::Arc)
}

/// `fillAvailable`: not for a text box or a table cell, and only for the shapes that close.
pub(crate) fn fill_available(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(
        kind(item),
        Some(
            ShapeKind::Poly
                | ShapeKind::Rectangle
                | ShapeKind::Circle
                | ShapeKind::Bezier
                | ShapeKind::Ellipse
        )
    ) && text_box(item).is_none()
}

/// `isOpenShape`: `!IsClosed()`.
fn is_open(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    shape(item).is_some_and(|s| !s.is_closed())
}

const NOT_POLYGON_OR_CIRCLE: &str = "the shape is not a polygon or a circle";
const CIRCLE: &str = "the shape is a circle";
const RECTANGLE: &str = "the shape is a rectangle";
const ELLIPSE: &str = "the shape is an ellipse or an elliptical arc";
const ELLIPSE_ARC: &str = "the shape is an elliptical arc";
const ARC: &str = "the shape is an arc";
const OPEN: &str = "the shape is open (not a circle, rectangle, ellipse or closed polygon)";

macro_rules! getter {
    ($name:ident, |$board:ident, $id:ident, $s:ident, $t:ident, $frame:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &BoardItem,
            $frame: &ResolvedFrame,
        ) -> PropValue {
            let $t = owner_transform($board, $id);
            shape(item).map_or(PropValue::Unset, |$s| $body)
        }
    };
}

macro_rules! setter {
    ($name:ident, |$board:ident, $id:ident, $s:ident, $t:ident, $v:ident, $frame:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            $frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $t = owner_transform($board, $id);
            let $s = shape_mut(item)?;
            $body
        }
    };
}

// The shape.

fn get_shape(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    board_kind(board, id, item).map_or(PropValue::Unset, |k| {
        PropValue::Text(SHAPES[k as usize].to_string())
    })
}

// The points. The start, end and, for a circle, the centre are all `start` and `end`.

#[derive(Clone, Copy, PartialEq)]
enum End {
    Start,
    End,
}

fn end_of(s: &Shape, end: End) -> Vector2I {
    match end {
        End::Start => s.start,
        End::End => s.end,
    }
}

/// `SetStart` and `SetEnd`. An arc keeps the centre it has, and takes the middle point that
/// puts the arc on the new ends, as `GetArcMid` does once a point has moved.
fn set_end_of(s: &mut Shape, end: End, p: Vector2I) {
    let centre =
        (s.kind == ShapeKind::Arc).then(|| arc::calc_arc_center(s.start, s.arc_mid, s.end));
    match end {
        End::Start => s.start = p,
        End::End => s.end = p,
    }
    if let Some(centre) = centre {
        s.arc_mid = computed_arc_mid(s.start, s.end, centre);
    }
}

fn get_pt(
    board: &Board,
    id: &ItemId,
    item: &BoardItem,
    frame: &ResolvedFrame,
    end: End,
    x: bool,
) -> PropValue {
    let t = owner_transform(board, id);
    shape(item).map_or(PropValue::Unset, |s| {
        let p = if s.kind == ShapeKind::Rectangle {
            let (start, stop) = rect(s, &t);
            if end == End::Start { start } else { stop }
        } else {
            at(&t, end_of(s, end))
        };
        if x {
            coord_x(frame, p)
        } else {
            coord_y(frame, p)
        }
    })
}

fn set_pt(
    desc: &PropertyDesc,
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: &PropValue,
    frame: &ResolvedFrame,
    (end, x): (End, bool),
) -> Result<(), PropError> {
    let t = owner_transform(board, id);
    let s = shape_mut(item)?;
    let with = |p| {
        if x {
            with_x(desc, frame, p, v)
        } else {
            with_y(desc, frame, p, v)
        }
    };
    if s.kind == ShapeKind::Rectangle {
        let (start, stop) = rect(s, &t);
        let corners = match end {
            End::Start => (with(start)?, stop),
            End::End => (start, with(stop)?),
        };
        set_rect(s, &t, corners);
    } else {
        let board_p = with(at(&t, end_of(s, end)))?;
        set_end_of(s, end, lib(&t, board_p));
    }
    Ok(())
}

macro_rules! point_prop {
    ($get:ident, $set:ident, $desc:ident, $end:expr, $x:expr) => {
        fn $get(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
            get_pt(board, id, item, frame, $end, $x)
        }
        fn $set(
            board: &Board,
            id: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            set_pt(&$desc, board, id, item, &v, frame, ($end, $x))
        }
    };
}

point_prop!(get_start_x, set_start_x, START_X, End::Start, true);
point_prop!(get_start_y, set_start_y, START_Y, End::Start, false);
point_prop!(get_end_x, set_end_x, END_X, End::End, true);
point_prop!(get_end_y, set_end_y, END_Y, End::End, false);

// A circle's centre is its start.
fn get_center_x(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_pt(board, id, item, frame, End::Start, true)
}

fn get_center_y(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_pt(board, id, item, frame, End::Start, false)
}

/// `SetCenterX` and `SetCenterY`: the centre moves and the point on the circle with it.
fn set_center(
    desc: &PropertyDesc,
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: &PropValue,
    frame: &ResolvedFrame,
    x: bool,
) -> Result<(), PropError> {
    let t = owner_transform(board, id);
    let s = shape_mut(item)?;
    let old = s.start;
    let p = at(&t, old);
    let p = if x {
        with_x(desc, frame, p, v)?
    } else {
        with_y(desc, frame, p, v)?
    };
    let new = lib(&t, p);
    s.start = new;
    s.end = s.end + (new - old);
    Ok(())
}

fn set_center_x(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_center(&CENTER_X, board, id, item, &v, frame, true)
}

fn set_center_y(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_center(&CENTER_Y, board, id, item, &v, frame, false)
}

// A circle's radius.

/// `GetRadius` of a circle: never less than one internal unit.
fn radius(s: &Shape) -> i32 {
    let r = f64::from(s.start.x - s.end.x).hypot(f64::from(s.start.y - s.end.y));
    ki_round(r.min(f64::from(i32::MAX) / 2.0)).max(1)
}

getter!(get_radius, |_b, _i, s, t, _f| length(scaled(&t, radius(s))));

setter!(set_radius, |_b, _i, s, t, v, _f| {
    let r = unscaled(&t, size_iu(&RADIUS, &v)?);
    s.end = s.start + Vector2I::new(r, 0);
    Ok(())
});

// A rectangle's size and corners, read on its board-frame corners.

/// `GetRectangleWidth` and `GetRectangleHeight`: signed, `End` less `Start`.
fn sides(s: &Shape, t: &Option<TransformTrs>) -> (i32, i32) {
    let (start, end) = rect(s, t);
    (end.x.wrapping_sub(start.x), end.y.wrapping_sub(start.y))
}

getter!(get_width, |_b, _i, s, t, _f| length(sides(s, &t).0));
getter!(get_height, |_b, _i, s, t, _f| length(sides(s, &t).1));

// `SetRectangleWidth`: `SetEndX( GetStartX() + width )`, then `syncLibCoords`.
setter!(set_width, |_b, _i, s, t, v, _f| {
    let width = size_iu(&WIDTH, &v)?;
    let (start, end) = rect(s, &t);
    set_rect(
        s,
        &t,
        (start, Vector2I::new(start.x.wrapping_add(width), end.y)),
    );
    Ok(())
});

setter!(set_height, |_b, _i, s, t, v, _f| {
    let height = size_iu(&HEIGHT, &v)?;
    let (start, end) = rect(s, &t);
    set_rect(
        s,
        &t,
        (start, Vector2I::new(end.x, start.y.wrapping_add(height))),
    );
    Ok(())
});

getter!(get_corner_radius, |_b, _i, s, _t, _f| length(
    s.corner_radius
));

// `SetCornerRadius`, after the validator: no more than half the shorter side, no less than 0.
setter!(set_corner_radius, |_b, _i, s, t, v, _f| {
    let radius = length_iu(&CORNER_RADIUS, &v)?;
    // The validator takes the rectangle's signed sides, `SetCornerRadius` clamps by their size.
    let (width, height) = sides(s, &t);
    let max = width.min(height) / 2;
    if radius < 0 {
        return Err(PropError::BadValue(
            "Corner Radius takes a length of zero or more".into(),
        ));
    }
    if radius > max {
        return Err(PropError::BadValue(format!(
            "Corner Radius can be at most {} mm",
            number(f64::from(max) / lf_geom::IU_PER_MM)
        )));
    }
    let size_max = width.wrapping_abs().min(height.wrapping_abs()) / 2;
    let radius = radius.clamp(0, size_max);
    s.corner_radius = radius;
    Ok(())
});

// Ellipses.

getter!(get_major_radius, |_b, _i, s, t, _f| length(scaled(
    &t,
    s.ellipse.major_radius
)));
getter!(get_minor_radius, |_b, _i, s, t, _f| length(scaled(
    &t,
    s.ellipse.minor_radius
)));
getter!(get_ellipse_rotation, |_b, _i, s, _t, f| angle(
    f,
    s.ellipse.rotation
));
getter!(get_arc_start_angle, |_b, _i, s, _t, f| angle(
    f,
    s.ellipse.start_angle
));
getter!(get_arc_end_angle, |_b, _i, s, _t, f| angle(
    f,
    s.ellipse.end_angle
));

setter!(set_major_radius, |_b, _i, s, t, v, _f| {
    s.ellipse.major_radius = unscaled(&t, size_iu(&MAJOR_RADIUS, &v)?);
    Ok(())
});

setter!(set_minor_radius, |_b, _i, s, t, v, _f| {
    s.ellipse.minor_radius = unscaled(&t, size_iu(&MINOR_RADIUS, &v)?);
    Ok(())
});

setter!(set_ellipse_rotation, |_b, _i, s, _t, v, f| {
    s.ellipse.rotation = as_angle(&ELLIPSE_ROTATION, f, &v)?;
    Ok(())
});

setter!(set_arc_start_angle, |_b, _i, s, _t, v, f| {
    s.ellipse.start_angle = as_angle(&ARC_START_ANGLE, f, &v)?;
    Ok(())
});

setter!(set_arc_end_angle, |_b, _i, s, _t, v, f| {
    s.ellipse.end_angle = as_angle(&ARC_END_ANGLE, f, &v)?;
    Ok(())
});

// The line.

getter!(get_line_width, |_b, _i, s, t, _f| length(
    s.width(t.as_ref())
));

setter!(set_line_width, |_b, _i, s, t, v, _f| {
    let w = size_iu(&LINE_WIDTH, &v)?;
    s.stroke.width = match &t {
        Some(t) => ki_round(f64::from(w) / fp_scale_linear(Some(t))),
        None => w,
    };
    Ok(())
});

/// `GetLineStyle`: the default style is solid.
pub(crate) fn line_style_name(style: LineStyle) -> &'static str {
    match style {
        LineStyle::Default | LineStyle::Solid => LINE_STYLES[0],
        LineStyle::Dash => LINE_STYLES[1],
        LineStyle::Dot => LINE_STYLES[2],
        LineStyle::DashDot => LINE_STYLES[3],
        LineStyle::DashDotDot => LINE_STYLES[4],
    }
}

pub(crate) fn line_style(desc: &PropertyDesc, v: &PropValue) -> Result<LineStyle, PropError> {
    let name = as_text(desc, v)?;
    [
        LineStyle::Solid,
        LineStyle::Dash,
        LineStyle::Dot,
        LineStyle::DashDot,
        LineStyle::DashDotDot,
    ]
    .into_iter()
    .find(|s| line_style_name(*s) == name)
    .ok_or_else(|| {
        PropError::BadValue(format!(
            "{} takes one of {}",
            desc.name,
            LINE_STYLES.join(", ")
        ))
    })
}

getter!(get_line_style, |_b, _i, s, _t, _f| PropValue::Text(
    line_style_name(s.stroke.style).to_string()
));

setter!(set_line_style, |_b, _i, s, _t, v, _f| {
    s.stroke.style = line_style(&LINE_STYLE, &v)?;
    Ok(())
});

// An arc's angle.

/// `GetArcAngle`: from the start round to the end, never less than 0 and at most 360.
fn arc_angle(s: &Shape) -> EdaAngle {
    let centre = arc::calc_arc_center(s.start, s.arc_mid, s.end);
    let radial = |p: Vector2I| {
        arc::angle_of_vector(
            f64::from(p.x) - f64::from(centre.x),
            f64::from(p.y) - f64::from(centre.y),
        )
    };
    let start_angle = radial(s.start);
    let mut end_angle = radial(s.end);
    if end_angle == start_angle {
        end_angle = start_angle + EdaAngle::ANGLE_360;
    }
    while end_angle < start_angle {
        end_angle = end_angle + EdaAngle::ANGLE_360;
    }
    end_angle - start_angle
}

getter!(get_angle, |_b, _i, s, _t, f| angle(f, arc_angle(s)));

// `SetArcAngleAndEnd( angle, true )` after the validator: the end is the start turned about
// the centre, and a negative angle swaps the ends.
setter!(set_angle, |_b, _i, s, _t, v, f| {
    let a = as_angle(&ANGLE, f, &v)?;
    if a.0 == 0.0 {
        return Err(PropError::BadValue("Arc angle must not be zero.".into()));
    }
    let centre = arc::calc_arc_center(s.start, s.arc_mid, s.end);
    let mut turn = a;
    s.end = s
        .start
        .rotate_about(centre, EdaAngle(-turn.normalize720().0));
    if a.0 < 0.0 {
        std::mem::swap(&mut s.start, &mut s.end);
    }
    s.arc_mid = computed_arc_mid(s.start, s.end, centre);
    Ok(())
});

// The fill.

getter!(get_fill, |_b, _i, s, _t, _f| PropValue::Text(
    match s.fill {
        FillMode::NoFill => FILLS[0],
        FillMode::Hatch => FILLS[2],
        FillMode::ReverseHatch => FILLS[3],
        FillMode::CrossHatch => FILLS[4],
        FillMode::FilledShape => FILLS[1],
    }
    .to_string()
));

// `SetFillModeProp`.
setter!(set_fill, |_b, _i, s, _t, v, _f| {
    s.fill = match as_text(&FILL, &v)? {
        "None" => FillMode::NoFill,
        "Hatch" => FillMode::Hatch,
        "Reverse Hatch" => FillMode::ReverseHatch,
        "Cross-hatch" => FillMode::CrossHatch,
        "Solid" => FillMode::FilledShape,
        _ => {
            return Err(PropError::BadValue(format!(
                "Fill takes one of {}",
                FILLS.join(", ")
            )));
        }
    };
    Ok(())
});

// The line endings.

fn ending_name(style: LineEndingStyle) -> &'static str {
    match style {
        LineEndingStyle::None => ENDINGS[0],
        LineEndingStyle::Arrow => ENDINGS[1],
        LineEndingStyle::Circle => ENDINGS[2],
        LineEndingStyle::Square => ENDINGS[3],
        LineEndingStyle::ArrowOpen => ENDINGS[4],
    }
}

fn ending_style(desc: &PropertyDesc, v: &PropValue) -> Result<LineEndingStyle, PropError> {
    let name = as_text(desc, v)?;
    [
        LineEndingStyle::None,
        LineEndingStyle::Arrow,
        LineEndingStyle::Circle,
        LineEndingStyle::Square,
        LineEndingStyle::ArrowOpen,
    ]
    .into_iter()
    .find(|s| ending_name(*s) == name)
    .ok_or_else(|| {
        PropError::BadValue(format!("{} takes one of {}", desc.name, ENDINGS.join(", ")))
    })
}

macro_rules! ending_props {
    ($end:ident: $get_style:ident $set_style:ident $get_length:ident $set_length:ident
     $get_width:ident $set_width:ident $get_stroke:ident $set_stroke:ident
     $style:ident $len:ident $wid:ident $stroke:ident) => {
        getter!($get_style, |_b, _i, s, _t, _f| PropValue::Text(
            ending_name(s.$end.style).to_string()
        ));
        setter!($set_style, |_b, _i, s, _t, v, _f| {
            s.$end.style = ending_style(&$style, &v)?;
            Ok(())
        });
        getter!($get_length, |_b, _i, s, _t, _f| length(s.$end.length));
        setter!($set_length, |_b, _i, s, _t, v, _f| {
            s.$end.length = size_iu(&$len, &v)?;
            Ok(())
        });
        getter!($get_width, |_b, _i, s, _t, _f| length(s.$end.width));
        setter!($set_width, |_b, _i, s, _t, v, _f| {
            s.$end.width = size_iu(&$wid, &v)?;
            Ok(())
        });
        getter!($get_stroke, |_b, _i, s, _t, _f| length(s.$end.stroke.width));
        setter!($set_stroke, |_b, _i, s, _t, v, _f| {
            s.$end.stroke.width = size_iu(&$stroke, &v)?;
            Ok(())
        });
    };
}

ending_props!(start_ending: get_start_style set_start_style get_start_length set_start_length
    get_start_width set_start_width get_start_stroke set_start_stroke
    START_SHAPE START_LENGTH START_WIDTH START_STROKE_WIDTH);
ending_props!(end_ending: get_end_style set_end_style get_end_length set_end_length
    get_end_width set_end_width get_end_stroke set_end_stroke
    END_SHAPE END_LENGTH END_WIDTH END_STROKE_WIDTH);

pub static SHAPE: PropertyDesc =
    PropertyDesc::new("Shape", GROUP, CLASS, PropType::Choice, get_shape).with_choices(SHAPES);

pub static START_X: PropertyDesc =
    PropertyDesc::new("Start X", GROUP, CLASS, PropType::Coord, get_start_x)
        .with_set(set_start_x)
        .with_available(is_not_polygon_or_circle, NOT_POLYGON_OR_CIRCLE);
pub static START_Y: PropertyDesc =
    PropertyDesc::new("Start Y", GROUP, CLASS, PropType::Coord, get_start_y)
        .with_set(set_start_y)
        .with_available(is_not_polygon_or_circle, NOT_POLYGON_OR_CIRCLE);
pub static CENTER_X: PropertyDesc =
    PropertyDesc::new("Center X", GROUP, CLASS, PropType::Coord, get_center_x)
        .with_set(set_center_x)
        .with_available(is_circle, CIRCLE);
pub static CENTER_Y: PropertyDesc =
    PropertyDesc::new("Center Y", GROUP, CLASS, PropType::Coord, get_center_y)
        .with_set(set_center_y)
        .with_available(is_circle, CIRCLE);
pub static RADIUS: PropertyDesc =
    PropertyDesc::new("Radius", GROUP, CLASS, PropType::Length, get_radius)
        .with_set(set_radius)
        .with_available(is_circle, CIRCLE);
pub static END_X: PropertyDesc =
    PropertyDesc::new("End X", GROUP, CLASS, PropType::Coord, get_end_x)
        .with_set(set_end_x)
        .with_available(is_not_polygon_or_circle, NOT_POLYGON_OR_CIRCLE);
pub static END_Y: PropertyDesc =
    PropertyDesc::new("End Y", GROUP, CLASS, PropType::Coord, get_end_y)
        .with_set(set_end_y)
        .with_available(is_not_polygon_or_circle, NOT_POLYGON_OR_CIRCLE);
pub static WIDTH: PropertyDesc =
    PropertyDesc::new("Width", GROUP, CLASS, PropType::Length, get_width)
        .with_set(set_width)
        .with_available(is_rectangle, RECTANGLE);
pub static HEIGHT: PropertyDesc =
    PropertyDesc::new("Height", GROUP, CLASS, PropType::Length, get_height)
        .with_set(set_height)
        .with_available(is_rectangle, RECTANGLE);
pub static CORNER_RADIUS: PropertyDesc = PropertyDesc::new(
    "Corner Radius",
    GROUP,
    CLASS,
    PropType::Length,
    get_corner_radius,
)
.with_set(set_corner_radius)
.with_available(is_rectangle, RECTANGLE);
pub static MAJOR_RADIUS: PropertyDesc = PropertyDesc::new(
    "Major Radius",
    GROUP,
    CLASS,
    PropType::Length,
    get_major_radius,
)
.with_set(set_major_radius)
.with_available(is_ellipse_or_arc, ELLIPSE);
pub static MINOR_RADIUS: PropertyDesc = PropertyDesc::new(
    "Minor Radius",
    GROUP,
    CLASS,
    PropType::Length,
    get_minor_radius,
)
.with_set(set_minor_radius)
.with_available(is_ellipse_or_arc, ELLIPSE);
pub static ELLIPSE_ROTATION: PropertyDesc = PropertyDesc::new(
    "Ellipse Rotation",
    GROUP,
    CLASS,
    PropType::Angle,
    get_ellipse_rotation,
)
.with_set(set_ellipse_rotation)
.with_available(is_ellipse_or_arc, ELLIPSE);
pub static ARC_START_ANGLE: PropertyDesc = PropertyDesc::new(
    "Arc Start Angle",
    GROUP,
    CLASS,
    PropType::Angle,
    get_arc_start_angle,
)
.with_set(set_arc_start_angle)
.with_available(is_ellipse_arc, ELLIPSE_ARC);
pub static ARC_END_ANGLE: PropertyDesc = PropertyDesc::new(
    "Arc End Angle",
    GROUP,
    CLASS,
    PropType::Angle,
    get_arc_end_angle,
)
.with_set(set_arc_end_angle)
.with_available(is_ellipse_arc, ELLIPSE_ARC);
pub static LINE_WIDTH: PropertyDesc =
    PropertyDesc::new("Line Width", GROUP, CLASS, PropType::Length, get_line_width)
        .with_set(set_line_width);
pub static LINE_STYLE: PropertyDesc =
    PropertyDesc::new("Line Style", GROUP, CLASS, PropType::Choice, get_line_style)
        .with_set(set_line_style)
        .with_choices(LINE_STYLES);
pub static ANGLE: PropertyDesc =
    PropertyDesc::new("Angle", GROUP, CLASS, PropType::Angle, get_angle)
        .with_set(set_angle)
        .with_available(is_arc, ARC);
pub static FILL: PropertyDesc = PropertyDesc::new("Fill", GROUP, CLASS, PropType::Choice, get_fill)
    .with_set(set_fill)
    .with_choices(FILLS)
    .with_available(
        fill_available,
        "the shape is a polygon, rectangle, circle, bezier curve or ellipse, and isn't a text box",
    );
pub static START_SHAPE: PropertyDesc = PropertyDesc::new(
    "Start Shape",
    GROUP,
    CLASS,
    PropType::Choice,
    get_start_style,
)
.with_set(set_start_style)
.with_choices(ENDINGS)
.with_available(is_open, OPEN);
pub static START_LENGTH: PropertyDesc = PropertyDesc::new(
    "Start Length",
    GROUP,
    CLASS,
    PropType::Length,
    get_start_length,
)
.with_set(set_start_length)
.with_available(is_open, OPEN);
pub static START_WIDTH: PropertyDesc = PropertyDesc::new(
    "Start Width",
    GROUP,
    CLASS,
    PropType::Length,
    get_start_width,
)
.with_set(set_start_width)
.with_available(is_open, OPEN);
pub static START_STROKE_WIDTH: PropertyDesc = PropertyDesc::new(
    "Start Stroke Width",
    GROUP,
    CLASS,
    PropType::Length,
    get_start_stroke,
)
.with_set(set_start_stroke)
.with_available(is_open, OPEN);
pub static END_SHAPE: PropertyDesc =
    PropertyDesc::new("End Shape", GROUP, CLASS, PropType::Choice, get_end_style)
        .with_set(set_end_style)
        .with_choices(ENDINGS)
        .with_available(is_open, OPEN);
pub static END_LENGTH: PropertyDesc =
    PropertyDesc::new("End Length", GROUP, CLASS, PropType::Length, get_end_length)
        .with_set(set_end_length)
        .with_available(is_open, OPEN);
pub static END_WIDTH: PropertyDesc =
    PropertyDesc::new("End Width", GROUP, CLASS, PropType::Length, get_end_width)
        .with_set(set_end_width)
        .with_available(is_open, OPEN);
pub static END_STROKE_WIDTH: PropertyDesc = PropertyDesc::new(
    "End Stroke Width",
    GROUP,
    CLASS,
    PropType::Length,
    get_end_stroke,
)
.with_set(set_end_stroke)
.with_available(is_open, OPEN);

/// The properties `EDA_SHAPE_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &SHAPE,
    &START_X,
    &START_Y,
    &CENTER_X,
    &CENTER_Y,
    &RADIUS,
    &END_X,
    &END_Y,
    &WIDTH,
    &HEIGHT,
    &CORNER_RADIUS,
    &MAJOR_RADIUS,
    &MINOR_RADIUS,
    &ELLIPSE_ROTATION,
    &ARC_START_ANGLE,
    &ARC_END_ANGLE,
    &LINE_WIDTH,
    &LINE_STYLE,
    &ANGLE,
    &FILL,
    &START_SHAPE,
    &START_LENGTH,
    &START_WIDTH,
    &START_STROKE_WIDTH,
    &END_SHAPE,
    &END_LENGTH,
    &END_WIDTH,
    &END_STROKE_WIDTH,
];
