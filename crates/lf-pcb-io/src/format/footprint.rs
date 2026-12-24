// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const FOOTPRINT* ), format( const PCB_TEXT* )'s footprint and field forms, formatInternalUnits( const VECTOR2I&, const FOOTPRINT* )), pcbnew/footprint.cpp (FOOTPRINT::cmp_drawings, cmp_pads, cmp_points_opt), pcbnew/pcb_shape.cpp (rebakeFromTransform for a uniformly scaled ellipse and the shape kind it gives, GetLibraryPolyShape), common/string_utils.cpp (StrNumCmp, StrNumCmpStrict), common/embedded_files.cpp (EMBEDDED_FILES::WriteEmbeddedFiles) @ 717864d
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. Raw children of families not typed yet are written as read: drawing kinds (a dimension in the format before 6.0) sort among the typed drawings by type only, then keep their file order, and zones keep their file order in their set, where KiCad sorts them. Pads sort by `cmp_pads`, with their file order last where KiCad falls back to their addresses. Items without a UUID write none, where KiCad writes the one it made up; the sort falls back to their arena key. Under a non-uniform scale, ellipses sort by their library-frame values: KiCad's board-frame ellipse there comes from `decomposeBoardEllipse` or a tessellated polygon, which aren't ported; a sheared ellipse and a rounded rectangle that become polygons in the board frame sort as polygons, the ellipse with no vertices and the rectangle by its four corners, where KiCad compares the vertices of their tessellation; and a circle or arc keeps its kind, where KiCad's `rebakeFromTransform` makes it an ellipse or elliptical arc, so it sorts before polygons and Béziers on its layer where KiCad sorts it after them. A footprint written without its board (as an item on its own) has no fields or drawings to look up and writes none. Text for a replica (`write_board_transport`) isn't sorted: the children and pads keep the footprint's order. A change set's footprint text can be put together from its drawings', points' and pads' text kept from an earlier write (`FootprintTexts`), which gives the same bytes as writing it whole.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `footprint`: a footprint and everything it owns.

use std::cmp::Ordering;
use std::collections::HashMap;

use lf_board::footprint::{
    FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM, FP_EXCLUDE_FROM_POS_FILES, FP_EXCLUDE_FROM_SIM,
    FP_SMD, FP_THROUGH_HOLE,
};
use lf_board::{
    Board, BoardItem, BodyLayer, Ellipse, Footprint, FootprintStackup, ItemId, KicadT, Pad,
    PcbLayerId, Shape, ShapeKind, Text,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, format_angle, format_double};
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_eda_text, format_layer, format_render_cache, format_uuid,
};
use super::header::{boolean, list, num, sym, text};
use super::pad::format_pad;
use super::pcb_barcode::format_barcode;
use super::pcb_dimension::format_dimension;
use super::pcb_group::{format_constraint, format_group};
use super::pcb_point::format_point;
use super::pcb_reference_image::format_reference_image;
use super::pcb_shape::format_pcb_shape;
use super::pcb_table::format_table;
use super::pcb_text::format_pcb_textbox;
use super::zone::{compare_zones, format_zone};
use crate::parse::pcb_shape::Parent;
use crate::raw::raw_sort_key;
use crate::writer::{Section, WriteError, as_written};

/// Where a child goes among the footprint's sets, in the order `format( const FOOTPRINT* )`
/// writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ChildSet {
    Drawings,
    Points,
    Pads,
    Zones,
    Groups,
    Constraints,
}

/// One child of the footprint, typed or raw, with the set it is written in.
struct Child<'a> {
    set: ChildSet,
    /// The KICAD_T of a drawing, the first key of `cmp_drawings`.
    kind: Option<KicadT>,
    typed: Option<(&'a BoardItem, ItemId)>,
    /// `GetLayerSet().Seq()`, which `BOARD_ITEM::ptr_cmp` compares for groups.
    layers: Vec<PcbLayerId>,
    node: Node,
}

fn xy(name: &str, p: Vector2I) -> Node {
    list(name, vec![num(p.x), num(p.y)])
}

fn xyz(name: &str, v: &[f64; 3]) -> Node {
    list(
        name,
        vec![list(
            "xyz",
            v.iter().map(|c| Node::Number(format_double(*c))).collect(),
        )],
    )
}

fn angle(a: EdaAngle) -> Node {
    Node::Number(format_angle(a.0))
}

/// The body `format( const PCB_TEXT* )` writes for a footprint text: everything after the
/// `fp_text user "text"` header, or after a field's `property "name" "text"`.
fn format_fp_text_body(t: &Text, fp: &TransformTrs, field: bool) -> Vec<Node> {
    let mut items = Vec::new();
    if t.locked {
        items.push(boolean("locked", true));
    }
    let pos = t.fp_relative_pos(fp);
    items.push(list(
        "at",
        vec![num(pos.x), num(pos.y), angle(t.fp_text_angle(fp))],
    ));
    if !t.text.attributes.keep_upright {
        items.push(boolean("unlocked", true));
    }
    items.push(format_layer(t.layer, t.knockout));
    if field && !t.text.visible {
        items.push(boolean("hide", true));
    }
    if let Some(uuid) = &t.uuid {
        items.push(format_uuid(uuid));
    }
    // The library-frame attributes, which are what the text holds.
    items.push(format_eda_text(&t.text));
    if let Some(cache) = &t.text.render_cache {
        items.push(format_render_cache(cache, t.fp_draw_rotation(fp)));
    }
    format_custom_properties(&t.custom_properties, &mut items);
    items
}

/// A footprint shape as written: the library values, except that a bezier's points go out
/// through the board frame and back, as `formatInternalUnits( point, parentFP )` does.
fn library_shape(shape: &Shape, fp: &TransformTrs) -> Shape {
    let mut s = shape.clone();
    if s.kind == ShapeKind::Bezier {
        let round_trip = |p: Vector2I| fp.inverse_apply(fp.apply(p));
        s.start = round_trip(s.start);
        s.bezier_c1 = round_trip(s.bezier_c1);
        s.bezier_c2 = round_trip(s.bezier_c2);
        s.end = round_trip(s.end);
    }
    s
}

/// `Format` for one typed drawing of a footprint.
fn format_drawing(item: &BoardItem, fp: &TransformTrs, board: Option<&Board>) -> Option<Node> {
    match item {
        BoardItem::Text(t) => {
            let mut items = vec![sym("fp_text"), sym("user"), text(&t.text.text)];
            items.extend(format_fp_text_body(t, fp, false));
            Some(Node::List(items))
        }
        BoardItem::TextBox(tb) => Some(format_pcb_textbox(tb, Parent::Footprint, Some(fp))),
        BoardItem::Barcode(b) => Some(format_barcode(b, Some(fp))),
        BoardItem::Table(t) => Some(format_table(t, Some(fp))),
        BoardItem::Dimension(d) => Some(format_dimension(d, Some(fp))),
        BoardItem::ReferenceImage(i) => Some(format_reference_image(i)),
        BoardItem::Shape(s) => {
            format_pcb_shape(&library_shape(s, fp), board, Parent::Footprint, Some(fp))
        }
        _ => None,
    }
}

/// `cmp_points_opt`.
fn cmp_points(a: Vector2I, b: Vector2I) -> Ordering {
    a.x.cmp(&b.x).then(a.y.cmp(&b.y))
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    if a == b {
        Ordering::Equal
    } else if a < b {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// `AsTenthsOfADegree`.
fn tenths(a: EdaAngle) -> i32 {
    lf_geom::ki_round(a.0 * 10.0)
}

/// The vertices of a polygon set in `CVertex` order: each outline, then its holes.
fn vertices(shape: &Shape) -> Vec<Vector2I> {
    shape
        .poly
        .polys
        .iter()
        .flatten()
        .flat_map(|chain| chain.points.iter().copied())
        .collect()
}

/// The board-frame ellipse `cmp_drawings` compares, as `PCB_SHAPE::rebakeFromTransform` bakes
/// it under a uniform scale: the centre placed by the footprint, the radii scaled, the
/// rotation less the footprint's. Under a non-uniform scale it stays in the library frame.
fn board_ellipse(lib: &Ellipse, fp: &TransformTrs) -> Ellipse {
    if !fp.is_uniform_scale() {
        return *lib;
    }
    let scale = fp.scale_x.abs();
    Ellipse {
        center: fp.apply(lib.center),
        major_radius: lf_geom::ki_round(f64::from(lib.major_radius) * scale),
        minor_radius: lf_geom::ki_round(f64::from(lib.minor_radius) * scale),
        rotation: lib.rotation - fp.rotate,
        ..*lib
    }
}

/// `GetShape()` of a footprint shape, the board-frame kind `PCB_SHAPE::rebakeFromTransform`
/// gives it: a rectangle turned off the quarter turns, or a rounded one under a non-uniform
/// scale, is a polygon there, and so is an ellipse that the scale shears. A circle or arc under
/// a non-uniform scale, which KiCad makes an ellipse or elliptical arc, keeps its kind here.
fn board_kind(shape: &Shape, fp: &TransformTrs) -> ShapeKind {
    match shape.kind {
        ShapeKind::Rectangle
            if !(fp.rotate.is_cardinal()
                && (shape.corner_radius == 0 || fp.is_uniform_scale())) =>
        {
            ShapeKind::Poly
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc
            if !(fp.is_uniform_scale() || shape.ellipse.rotation.is_cardinal()) =>
        {
            ShapeKind::Poly
        }
        kind => kind,
    }
}

/// `GetLibraryPolyShape()`'s vertices for a shape whose board-frame kind is a polygon: a
/// library polygon's own, and a rectangle's four corners, placed by the footprint and brought
/// back (`rebakeFromTransform`, then `transformPolyVertices` inverted).
fn library_poly_vertices(shape: &Shape, fp: &TransformTrs) -> Vec<Vector2I> {
    if shape.kind != ShapeKind::Rectangle {
        return vertices(shape);
    }
    let (s, e) = (shape.start, shape.end);
    [s, Vector2I::new(e.x, s.y), e, Vector2I::new(s.x, e.y)]
        .into_iter()
        .map(|p| fp.inverse_apply(fp.apply(p)))
        .collect()
}

/// `FOOTPRINT::cmp_drawings` after the type and layer, for two drawings of the same type.
fn cmp_same_type(a: &BoardItem, b: &BoardItem, fp: &TransformTrs) -> Ordering {
    match (a, b) {
        (BoardItem::Shape(x), BoardItem::Shape(y)) => {
            let (kx, ky) = (board_kind(x, fp), board_kind(y, fp));
            let kind = (kx as i32).cmp(&(ky as i32));
            if kind != Ordering::Equal {
                return kind;
            }
            let mut ord = Ordering::Equal;
            if kx != ShapeKind::Poly {
                ord = cmp_points(x.start, y.start).then(cmp_points(x.end, y.end));
            }
            ord = ord.then_with(|| match kx {
                ShapeKind::Arc => cmp_points(x.arc_mid, y.arc_mid),
                ShapeKind::Bezier => {
                    cmp_points(x.bezier_c1, y.bezier_c1).then(cmp_points(x.bezier_c2, y.bezier_c2))
                }
                ShapeKind::Poly => {
                    let (va, vb) = (library_poly_vertices(x, fp), library_poly_vertices(y, fp));
                    va.len().cmp(&vb.len()).then_with(|| {
                        va.iter()
                            .zip(&vb)
                            .map(|(p, q)| cmp_points(*p, *q))
                            .find(|o| *o != Ordering::Equal)
                            .unwrap_or(Ordering::Equal)
                    })
                }
                ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                    let (e, f) = (board_ellipse(&x.ellipse, fp), board_ellipse(&y.ellipse, fp));
                    let mut o = cmp_points(e.center, f.center)
                        .then(e.major_radius.cmp(&f.major_radius))
                        .then(e.minor_radius.cmp(&f.minor_radius))
                        .then(tenths(e.rotation).cmp(&tenths(f.rotation)));
                    if x.kind == ShapeKind::EllipseArc {
                        o = o
                            .then(tenths(e.start_angle).cmp(&tenths(f.start_angle)))
                            .then(tenths(e.end_angle).cmp(&tenths(f.end_angle)));
                    }
                    o
                }
                _ => Ordering::Equal,
            });
            ord.then_with(|| x.width(Some(fp)).cmp(&y.width(Some(fp))))
        }
        (BoardItem::Text(x), BoardItem::Text(y)) => {
            let (ax, ay) = (&x.text.attributes, &y.text.attributes);
            cmp_points(x.fp_relative_pos(fp), y.fp_relative_pos(fp))
                .then_with(|| cmp_f64(x.fp_text_angle(fp).0, y.fp_text_angle(fp).0))
                .then_with(|| cmp_points(ax.size, ay.size))
                .then(ax.stroke_width.cmp(&ay.stroke_width))
                .then(ax.bold.cmp(&ay.bold))
                .then(ax.italic.cmp(&ay.italic))
                .then(ax.mirrored.cmp(&ay.mirrored))
                .then_with(|| cmp_f64(ax.line_spacing, ay.line_spacing))
                .then_with(|| x.text.text.cmp(&y.text.text))
        }
        // These items don't have their own specific sorting criteria.
        _ => Ordering::Equal,
    }
}

fn drawing_layer(item: &BoardItem) -> Option<PcbLayerId> {
    match item {
        BoardItem::Shape(s) => Some(s.layer),
        BoardItem::Text(t) => Some(t.layer),
        BoardItem::TextBox(t) => Some(t.shape.layer),
        BoardItem::Barcode(b) => Some(b.layer),
        BoardItem::Table(t) => Some(t.layer),
        BoardItem::Dimension(d) => Some(d.text.layer),
        BoardItem::ReferenceImage(i) => Some(i.layer),
        _ => None,
    }
}

fn drawing_uuid(item: &BoardItem, key: ItemId) -> ItemId {
    let uuid = match item {
        BoardItem::Shape(s) => s.uuid,
        BoardItem::Text(t) => t.uuid,
        BoardItem::TextBox(t) => t.uuid,
        BoardItem::Barcode(b) => b.uuid,
        BoardItem::Table(t) => t.uuid,
        BoardItem::Dimension(d) => d.text.uuid,
        BoardItem::ReferenceImage(i) => i.uuid,
        _ => None,
    };
    uuid.unwrap_or(key)
}

/// `FOOTPRINT::cmp_drawings`, or for the other sets the file order. A raw child compares by
/// its set and type only.
fn cmp_children(a: &Child, b: &Child, fp: &TransformTrs) -> Ordering {
    let set = a.set.cmp(&b.set).then(a.kind.cmp(&b.kind));
    if set != Ordering::Equal
        || !matches!(
            a.set,
            ChildSet::Drawings
                | ChildSet::Zones
                | ChildSet::Points
                | ChildSet::Groups
                | ChildSet::Constraints
        )
    {
        return set;
    }
    match (a.typed, b.typed) {
        // `PCB_POINT::cmp_points`.
        (Some((BoardItem::Point(x), xk)), Some((BoardItem::Point(y), yk))) => {
            lf_board::cmp_points((x, xk, Some(fp)), (y, yk, Some(fp)))
        }
        // `BOARD_ITEM::ptr_cmp`: the layers, then the UUID.
        (Some((x, xk)), Some((y, yk)))
            if matches!(a.set, ChildSet::Groups | ChildSet::Constraints) =>
        {
            a.layers.cmp(&b.layers).then_with(|| {
                x.file_uuid()
                    .unwrap_or(xk)
                    .cmp(&y.file_uuid().unwrap_or(yk))
            })
        }
        // `std::set<ZONE*, ZONE::cmp_zones>`.
        (Some((BoardItem::Zone(x), xk)), Some((BoardItem::Zone(y), yk))) => {
            compare_zones((x, xk), (y, yk))
        }
        (Some((x, xk)), Some((y, yk))) => drawing_layer(x)
            .cmp(&drawing_layer(y))
            .then_with(|| cmp_same_type(x, y, fp))
            .then_with(|| drawing_uuid(x, xk).cmp(&drawing_uuid(y, yk))),
        _ => Ordering::Equal,
    }
}

/// A stable merge sort, as the board writer uses: `cmp_drawings` is tolerant of ties.
fn stable_sort<T>(items: Vec<T>, cmp: &impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    if items.len() <= 1 {
        return items;
    }
    let mut left = items;
    let right = left.split_off(left.len() / 2);
    let (left, right) = (stable_sort(left, cmp), stable_sort(right, cmp));
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut l, mut r) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(a), Some(b)) = (l.peek(), r.peek()) {
        if cmp(b, a) == Ordering::Less {
            out.extend(r.next());
        } else {
            out.extend(l.next());
        }
    }
    out.extend(l);
    out.extend(r);
    out
}

/// `StrNumCmp` with case: runs of digits compare as numbers, everything else character by
/// character.
pub fn str_num_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (mut c1, mut c2) = (a[i], b[j]);
        // Both characters are digits: compare the numbers.
        if c1.is_ascii_digit() && c2.is_ascii_digit() {
            let (mut nb1, mut nb2) = (0i32, 0i32);
            loop {
                nb1 = nb1.wrapping_mul(10).wrapping_add(a[i] as i32 - '0' as i32);
                i += 1;
                if i >= a.len() || !a[i].is_ascii_digit() {
                    break;
                }
            }
            loop {
                nb2 = nb2.wrapping_mul(10).wrapping_add(b[j] as i32 - '0' as i32);
                j += 1;
                if j >= b.len() || !b[j].is_ascii_digit() {
                    break;
                }
            }
            match nb1.cmp(&nb2) {
                Ordering::Equal => {}
                other => return other,
            }
            c1 = a.get(i).copied().unwrap_or('\0');
            c2 = b.get(j).copied().unwrap_or('\0');
        }
        match c1.cmp(&c2) {
            Ordering::Equal => {}
            other => return other,
        }
        if i < a.len() {
            i += 1;
        }
        if j < b.len() {
            j += 1;
        }
    }
    match (i >= a.len(), j >= b.len()) {
        // Identical to here but the second is longer.
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

/// `StrNumCmpStrict`: `StrNumCmp`, then the plain comparison where it ties two different
/// strings, such as `1` and `01`.
pub fn str_num_cmp_strict(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    match str_num_cmp(a, b) {
        Ordering::Equal => a.cmp(b),
        other => other,
    }
}

/// `LSET::AllCuMask().CuStack()`: F.Cu, In1.Cu to In30.Cu, then B.Cu.
fn all_cu_stack() -> impl Iterator<Item = PcbLayerId> {
    std::iter::once(PcbLayerId::F_CU)
        .chain((0..30).map(|i| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * i)))
        .chain(std::iter::once(PcbLayerId::B_CU))
}

/// `FOOTPRINT::cmp_pads`: by number, position, then the size and shape on each copper layer
/// from F.Cu down (the last difference decides), the layers and the UUID. Pads without a UUID
/// compare by their arena key.
fn cmp_pads(a: &(&Pad, ItemId), b: &(&Pad, ItemId), fp: &TransformTrs) -> Ordering {
    let ((x, xk), (y, yk)) = (a, b);
    let ord = str_num_cmp_strict(&x.number, &y.number);
    if ord != Ordering::Equal {
        return ord;
    }
    let ord = cmp_points(
        x.fp_relative_position(Some(fp)),
        y.fp_relative_position(Some(fp)),
    );
    if ord != Ordering::Equal {
        return ord;
    }
    // One fixed layer order for every padstack mode keeps the last difference transitive.
    let mut copper = Ordering::Equal;
    for layer in all_cu_stack() {
        let (xs, ys) = (x.size(layer, Some(fp)), y.size(layer, Some(fp)));
        if xs.x != ys.x {
            copper = xs.x.cmp(&ys.x);
        } else if xs.y != ys.y {
            copper = xs.y.cmp(&ys.y);
        } else if x.shape(layer) != y.shape(layer) {
            copper = x.shape(layer).cmp(&y.shape(layer));
        }
    }
    if copper != Ordering::Equal {
        return copper;
    }
    if x.layer_set() != y.layer_set() {
        return x.layer_set().seq().cmp(&y.layer_set().seq());
    }
    x.uuid.unwrap_or(*xk).cmp(&y.uuid.unwrap_or(*yk))
}

/// The set a raw child of a footprint is written in.
fn raw_child_set(node: &Node) -> (ChildSet, Option<KicadT>) {
    match raw_sort_key(node) {
        Some((Section::Drawings, kind)) => (ChildSet::Drawings, kind),
        Some((Section::Points, _)) => (ChildSet::Points, None),
        Some((Section::Zones, _)) => (ChildSet::Zones, None),
        Some((Section::Groups, _)) => (ChildSet::Groups, None),
        Some((Section::Constraints, _)) => (ChildSet::Constraints, None),
        _ => (ChildSet::Drawings, None),
    }
}

fn lookup<'a>(board: &'a Board, id: &ItemId) -> Result<&'a BoardItem, WriteError> {
    board.item(id).ok_or(WriteError::MissingItem(*id))
}

/// `format( const FOOTPRINT* )` as a board writes it.
pub(crate) fn format_footprint(fp: &Footprint, board: Option<&Board>) -> Result<Node, WriteError> {
    let (mut items, field_values) = footprint_head(fp, board)?;
    items.extend(footprint_children(fp, board)?);
    footprint_tail(fp, &field_values, &mut items);
    Ok(Node::List(items))
}

/// The names and texts of a footprint's fields, which its variants are written against.
type FieldValues = Vec<(String, String)>;

/// What `format( const FOOTPRINT* )` writes ahead of the footprint's drawings and other
/// children: its own values and its fields, with the fields' names and texts.
fn footprint_head(
    fp: &Footprint,
    board: Option<&Board>,
) -> Result<(Vec<Node>, FieldValues), WriteError> {
    let t = &fp.transform;
    let mut items = vec![sym("footprint"), text(&fp.fpid.format())];

    if fp.locked {
        items.push(boolean("locked", true));
    }
    if fp.placed {
        items.push(boolean("placed", true));
    }
    items.push(format_layer(fp.layer, false));
    if let Some(uuid) = &fp.uuid {
        items.push(format_uuid(uuid));
    }
    items.push(list(
        "transform",
        vec![
            xy("translate", t.translate),
            list("rotate", vec![angle(t.rotate)]),
            list(
                "scale",
                vec![
                    Node::Number(format_double(t.scale_x)),
                    Node::Number(format_double(t.scale_y)),
                ],
            ),
        ],
    ));
    if !fp.lib_description.is_empty() {
        items.push(list("descr", vec![text(&fp.lib_description)]));
    }
    if !fp.keywords.is_empty() {
        items.push(list("tags", vec![text(&fp.keywords)]));
    }
    if fp.height != 0 {
        items.push(list("height", vec![num(fp.height)]));
    }

    // The fields, as `(property "name" "text" ...)`.
    let mut field_values: Vec<(String, String)> = Vec::new();
    if let Some(board) = board {
        for key in &fp.fields {
            let shown = as_written(lookup(board, key)?, key);
            let BoardItem::Field(field) = &*shown else {
                return Err(WriteError::MissingItem(*key));
            };
            let mut property = vec![
                sym("property"),
                text(&field.name()),
                text(&field.text.text.text),
            ];
            property.extend(format_fp_text_body(&field.text, t, true));
            items.push(Node::List(property));
            field_values.push((field.name(), field.text.text.text.clone()));
        }
    }

    if !fp.component_classes.is_empty() {
        let mut classes = vec![sym("component_classes")];
        for class in &fp.component_classes {
            classes.push(list("class", vec![text(class)]));
        }
        items.push(Node::List(classes));
    }
    if !fp.filters.is_empty() {
        items.push(list(
            "property",
            vec![sym("ki_fp_filters"), text(&fp.filters)],
        ));
    }
    if !fp.path.is_empty() {
        let path: String = fp.path.iter().map(|s| format!("/{s}")).collect();
        items.push(list("path", vec![text(&path)]));
    }
    if !fp.sheetname.is_empty() {
        items.push(list("sheetname", vec![text(&fp.sheetname)]));
    }
    if !fp.sheetfile.is_empty() {
        items.push(list("sheetfile", vec![text(&fp.sheetfile)]));
    }
    if !fp.unit_info.is_empty() {
        let mut units = vec![sym("units")];
        for u in &fp.unit_info {
            units.push(list(
                "unit",
                vec![
                    list("name", vec![text(&u.name)]),
                    list("pins", u.pins.iter().map(|p| text(p)).collect()),
                ],
            ));
        }
        items.push(Node::List(units));
    }
    if let Some(v) = fp.local_solder_mask_margin {
        items.push(list("solder_mask_margin", vec![num(v)]));
    }
    if let Some(v) = fp.local_solder_paste_margin {
        items.push(list("solder_paste_margin", vec![num(v)]));
    }
    if let Some(v) = fp.local_solder_paste_margin_ratio {
        items.push(list(
            "solder_paste_margin_ratio",
            vec![Node::Number(format_double(v))],
        ));
    }
    if let Some(v) = fp.local_clearance {
        items.push(list("clearance", vec![num(v)]));
    }
    if fp.zone_connection != -1 {
        items.push(list(
            "zone_connect",
            vec![Node::Number(fp.zone_connection.to_string())],
        ));
    }

    // Attributes.
    if fp.attributes != 0 || fp.allow_missing_courtyard || fp.allow_soldermask_bridges {
        let mut attr = vec![sym("attr")];
        let a = fp.attributes;
        for (bit, name) in [
            (FP_SMD, "smd"),
            (FP_THROUGH_HOLE, "through_hole"),
            (FP_BOARD_ONLY, "board_only"),
            (FP_EXCLUDE_FROM_POS_FILES, "exclude_from_pos_files"),
            (FP_EXCLUDE_FROM_BOM, "exclude_from_bom"),
            (FP_EXCLUDE_FROM_SIM, "exclude_from_sim"),
        ] {
            if a & bit != 0 {
                attr.push(sym(name));
            }
        }
        if fp.allow_missing_courtyard {
            attr.push(sym("allow_missing_courtyard"));
        }
        if a & FP_DNP != 0 {
            attr.push(sym("dnp"));
        }
        if fp.allow_soldermask_bridges {
            attr.push(sym("allow_soldermask_bridges"));
        }
        items.push(Node::List(attr));
    }

    // Expand inner layers is the default stackup mode.
    if fp.stackup_mode != FootprintStackup::ExpandInnerLayers {
        let mut stackup = vec![sym("stackup")];
        for layer in seq(fp.stackup_layers) {
            stackup.push(list("layer", vec![text(&layer.name())]));
        }
        items.push(Node::List(stackup));
    }
    if fp.private_layers.0 != 0 {
        let mut private = vec![sym("private_layers")];
        private.extend(seq(fp.private_layers).iter().map(|l| text(&l.name())));
        items.push(Node::List(private));
    }
    if fp.is_net_tie() {
        let mut groups = vec![sym("net_tie_pad_groups")];
        groups.extend(fp.net_tie_pad_groups.iter().map(|g| text(g)));
        items.push(Node::List(groups));
    }
    items.push(boolean(
        "duplicate_pad_numbers_are_jumpers",
        fp.duplicate_pad_numbers_are_jumpers,
    ));
    if !fp.jumper_pad_groups.is_empty() {
        let mut groups = vec![sym("jumper_pad_groups")];
        for group in &fp.jumper_pad_groups {
            groups.push(Node::List(group.iter().map(|n| text(n)).collect()));
        }
        items.push(Node::List(groups));
    }

    Ok((items, field_values))
}

/// The footprint's drawings, points, pads, zones, groups and constraints, each set in its
/// order, raw children among them.
fn footprint_children(fp: &Footprint, board: Option<&Board>) -> Result<Vec<Node>, WriteError> {
    let t = &fp.transform;
    let mut children: Vec<Child> = Vec::new();
    if let Some(board) = board {
        for key in &fp.drawings {
            let item = lookup(board, key)?;
            if let Some(node) = drawing_node(board, key, t)? {
                children.push(Child {
                    set: ChildSet::Drawings,
                    kind: Some(item.type_()),
                    typed: Some((item, *key)),
                    layers: Vec::new(),
                    node,
                });
            }
        }
        let mut pads: Vec<(&Pad, ItemId)> = Vec::new();
        for key in &fp.pads {
            match lookup(board, key)? {
                BoardItem::Pad(pad) => pads.push((pad, *key)),
                other => return Err(WriteError::Untyped(other.type_())),
            }
        }
        for (set, keys) in [
            (ChildSet::Zones, &fp.zones),
            (ChildSet::Points, &fp.points),
            (ChildSet::Groups, &fp.groups),
            (ChildSet::Constraints, &fp.constraints),
        ] {
            for key in keys {
                let item = lookup(board, key)?;
                if let Some(node) = other_child_node(board, key, set)? {
                    let layers = if set == ChildSet::Groups {
                        Board::layer_seq(board.item_layer_set(key))
                    } else {
                        Vec::new()
                    };
                    children.push(Child {
                        set,
                        kind: None,
                        typed: Some((item, *key)),
                        layers,
                        node,
                    });
                }
            }
        }
        // `std::set<PAD*, FOOTPRINT::cmp_pads>`. Text for transport keeps the footprint's order.
        let pads = if crate::writer::replica_text() {
            pads
        } else {
            stable_sort(pads, &|a: &(&Pad, ItemId), b: &(&Pad, ItemId)| {
                cmp_pads(a, b, t)
            })
        };
        for (pad, key) in pads {
            children.push(Child {
                set: ChildSet::Pads,
                kind: None,
                typed: None,
                layers: Vec::new(),
                node: pad_node(board, pad, key, t),
            });
        }
    }
    // Raw children go in file order, ahead of typed ones of the same set and kind, which
    // the stable sort keeps.
    let mut raw: Vec<Child> = fp
        .raw
        .iter()
        .map(|(_, node)| {
            let (set, kind) = raw_child_set(node);
            Child {
                set,
                kind,
                typed: None,
                layers: Vec::new(),
                node: node.clone(),
            }
        })
        .collect();
    raw.append(&mut children);
    let sorted = if crate::writer::replica_text() {
        raw
    } else {
        stable_sort(raw, &|a: &Child, b: &Child| cmp_children(a, b, t))
    };
    Ok(sorted.into_iter().map(|c| c.node).collect())
}

/// What `format( const FOOTPRINT* )` writes after the footprint's children: its variants,
/// embedded files, 3D bodies and models, and custom properties.
fn footprint_tail(fp: &Footprint, field_values: &[(String, String)], items: &mut Vec<Node>) {
    // Variants: only what differs from the footprint itself.
    for variant in &fp.variants {
        let mut v = vec![sym("variant"), list("name", vec![text(&variant.name)])];
        if variant.dnp != fp.is_dnp() {
            v.push(boolean("dnp", variant.dnp));
        }
        if variant.excluded_from_bom != fp.is_excluded_from_bom() {
            v.push(boolean("exclude_from_bom", variant.excluded_from_bom));
        }
        if variant.excluded_from_sim != fp.is_excluded_from_sim() {
            v.push(boolean("exclude_from_sim", variant.excluded_from_sim));
        }
        if variant.excluded_from_pos_files != fp.is_excluded_from_pos_files() {
            v.push(boolean(
                "exclude_from_pos_files",
                variant.excluded_from_pos_files,
            ));
        }
        for (name, value) in &variant.fields {
            let base = field_values
                .iter()
                .find(|(n, _)| n == name)
                .map_or("", |(_, v)| v.as_str());
            if value == base {
                continue;
            }
            v.push(list(
                "field",
                vec![
                    list("name", vec![text(name)]),
                    list("value", vec![text(value)]),
                ],
            ));
        }
        items.push(Node::List(v));
    }

    items.push(boolean("embedded_fonts", fp.embedded_fonts));

    // A board holds the data of a file once, so a footprint inside it writes the names, types
    // and checksums, and only of the files that have data.
    if let Some(files) =
        super::embedded_files::format_embedded_files(fp.embedded_files.values(), false)
    {
        items.push(files);
    }

    // Extruded 3D body.
    if let Some(body) = fp.body.as_ref().filter(|b| b.height > 0) {
        let mut m = vec![sym("model"), list("type", vec![sym("extruded")])];
        if let Some(uuid) = &body.uuid {
            m.push(format_uuid(uuid));
        }
        m.push(boolean("hide", !body.show));
        m.push(list("overall_height", vec![num(body.height)]));
        m.push(list("body_pcb_gap", vec![num(body.standoff)]));
        m.push(match body.layer {
            BodyLayer::PadBbox => list("layer", vec![sym("pad_bbox")]),
            BodyLayer::Layer(l) => list("layer", vec![text(&l.name())]),
            BodyLayer::Auto => list("layer", vec![sym("auto")]),
        });
        m.push(list("material", vec![sym(body.material.token())]));
        m.push(match &body.color {
            Some(c) => list(
                "color",
                [c.r, c.g, c.b, c.a]
                    .iter()
                    .map(|v| Node::Number(format_double(*v)))
                    .collect(),
            ),
            None => list("color", vec![sym("unspecified")]),
        });
        m.push(xyz("offset", &body.offset));
        m.push(xyz("scale", &body.scale));
        m.push(xyz("rotate", &body.rotation));
        items.push(Node::List(m));
    }

    // 3D models.
    for model in fp.models.iter().filter(|m| !m.filename.is_empty()) {
        let mut m = vec![sym("model"), text(&model.filename)];
        if !model.show {
            m.push(boolean("hide", true));
        }
        if model.opacity != 1.0 {
            m.push(list(
                "opacity",
                vec![Node::Number(format!("{:.4}", model.opacity))],
            ));
        }
        m.push(xyz("offset", &model.offset));
        m.push(xyz("scale", &model.scale));
        m.push(xyz("rotate", &model.rotation));
        items.push(Node::List(m));
    }

    format_custom_properties(&fp.custom_properties, items);
}

/// `format( const FOOTPRINT* )` as text for a replica (the writer must be in that mode), with
/// the text of each drawing, point and pad taken from `kept` when it holds it, and put there
/// when it doesn't, with its key in `added`. Fields, zones, groups, constraints and raw children are written each time:
/// footprints have few of them, and some read other items. The caller makes sure `kept` only
/// holds text written under this footprint's transform, from children as they are now.
pub(crate) fn footprint_replica_text(
    fp: &Footprint,
    board: &Board,
    kept: &mut HashMap<ItemId, String>,
    added: &mut Vec<ItemId>,
) -> Result<String, WriteError> {
    let t = &fp.transform;
    let (head, field_values) = footprint_head(fp, Some(board))?;
    let mut tail = Vec::new();
    footprint_tail(fp, &field_values, &mut tail);
    // The head's atoms, then lists only; text put together from lists needs that.
    let atoms = head
        .iter()
        .take_while(|n| !matches!(n, Node::List(_)))
        .count();
    let fresh = |node: &Node| lf_sexpr::element_text(node);
    let opening = lf_sexpr::to_kicad_text(&Node::List(head[..atoms].to_vec()));
    let Some(mut text) = opening.strip_suffix(")\n").map(str::to_string) else {
        return whole_text(fp, board);
    };
    let put = |node: &Node, text: &mut String| -> bool {
        fresh(node).map(|t| text.push_str(&t)).is_some()
    };
    for node in head[atoms..]
        .iter()
        .chain(fp.raw.iter().map(|(_, node)| node))
    {
        if !put(node, &mut text) {
            return whole_text(fp, board);
        }
    }
    // As `footprint_children` writes them for a replica: in the footprint's order, drawings,
    // then zones, points, groups and constraints, then pads.
    for key in &fp.drawings {
        match kept.get(key) {
            Some(t) => text.push_str(t),
            None => {
                let child = match drawing_node(board, key, t)? {
                    Some(node) => match fresh(&node) {
                        Some(child) => child,
                        None => return whole_text(fp, board),
                    },
                    None => String::new(),
                };
                text.push_str(&child);
                kept.insert(*key, child);
                added.push(*key);
            }
        }
    }
    for (set, keys) in [
        (ChildSet::Zones, &fp.zones),
        (ChildSet::Points, &fp.points),
        (ChildSet::Groups, &fp.groups),
        (ChildSet::Constraints, &fp.constraints),
    ] {
        for key in keys {
            let cached = set == ChildSet::Points;
            if cached && let Some(t) = kept.get(key) {
                text.push_str(t);
                continue;
            }
            let child = match other_child_node(board, key, set)? {
                Some(node) => match fresh(&node) {
                    Some(child) => child,
                    None => return whole_text(fp, board),
                },
                None => String::new(),
            };
            text.push_str(&child);
            if cached {
                kept.insert(*key, child);
                added.push(*key);
            }
        }
    }
    for key in &fp.pads {
        match kept.get(key) {
            Some(t) => text.push_str(t),
            None => {
                let BoardItem::Pad(pad) = lookup(board, key)? else {
                    return Err(WriteError::Untyped(lookup(board, key)?.type_()));
                };
                let Some(child) = fresh(&pad_node(board, pad, *key, t)) else {
                    return whole_text(fp, board);
                };
                text.push_str(&child);
                kept.insert(*key, child);
                added.push(*key);
            }
        }
    }
    for node in &tail {
        if !put(node, &mut text) {
            return whole_text(fp, board);
        }
    }
    text.push_str("\n)\n");
    Ok(text)
}

/// The footprint's text written whole, as [`footprint_replica_text`] falls back to.
fn whole_text(fp: &Footprint, board: &Board) -> Result<String, WriteError> {
    format_footprint(fp, Some(board)).map(|node| lf_sexpr::to_kicad_text(&node))
}

/// The node of the drawing `key` of a footprint placed by `t`, if KiCad writes one.
fn drawing_node(board: &Board, key: &ItemId, t: &TransformTrs) -> Result<Option<Node>, WriteError> {
    let item = lookup(board, key)?;
    Ok(format_drawing(&as_written(item, key), t, Some(board)))
}

/// The node of the footprint's zone, point, group or constraint `key`, as `set` says it is,
/// if KiCad writes one.
fn other_child_node(
    board: &Board,
    key: &ItemId,
    set: ChildSet,
) -> Result<Option<Node>, WriteError> {
    let shown = as_written(lookup(board, key)?, key);
    Ok(match (set, &*shown) {
        (ChildSet::Zones, BoardItem::Zone(zone)) => Some(format_zone(zone, Some(board))),
        (ChildSet::Points, BoardItem::Point(point)) => Some(format_point(point)),
        (ChildSet::Groups, BoardItem::Group(group)) => format_group(group, Some(board)),
        (ChildSet::Constraints, BoardItem::Constraint(constraint)) => format_constraint(constraint),
        _ => None,
    })
}

/// The node of the pad `key` of a footprint placed by `t`.
fn pad_node(board: &Board, pad: &Pad, key: ItemId, t: &TransformTrs) -> Node {
    // For transport, a pad carries its arena key as its UUID.
    if crate::writer::transport_ids() && pad.uuid != Some(key) {
        let mut copy = pad.clone();
        copy.uuid = Some(key);
        format_pad(&copy, Some(t), Some(board))
    } else {
        format_pad(pad, Some(t), Some(board))
    }
}

/// `LSET::Seq()`: the layers in ID order.
fn seq(set: lf_board::LayerSet) -> Vec<PcbLayerId> {
    (0..PcbLayerId::COUNT)
        .map(PcbLayerId)
        .filter(|l| set.contains(*l))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_board::{Kiid, Pad, PadstackMode};
    use lf_geom::mm_to_iu;

    /// `NumericallyEqualNamesSurviveSave`: names `StrNumCmp` ties still sort apart.
    #[test]
    fn numerically_equal_names_differ() {
        assert_eq!(str_num_cmp("Z1", "Z01"), Ordering::Equal);
        assert_ne!(str_num_cmp_strict("Z1", "Z01"), Ordering::Equal);
        assert_ne!(str_num_cmp_strict("1", "01"), Ordering::Equal);
        assert_eq!(
            str_num_cmp_strict("1", "01"),
            str_num_cmp_strict("01", "1").reverse()
        );
    }

    /// `CustomPadOrderIsStrict`: coincident custom pads that differ on layers only some of
    /// them set are ordered strictly.
    #[test]
    fn custom_pad_order_is_strict() {
        let mm = |v: f64| Vector2I::new(mm_to_iu(v), mm_to_iu(v));
        let mut pads: Vec<Pad> = (0..5)
            .map(|_| {
                let mut pad = Pad::default();
                pad.number = "1".into();
                pad.padstack.set_mode(PadstackMode::Custom);
                pad
            })
            .collect();
        let fp = TransformTrs::default();
        let sizes: [&[(PcbLayerId, f64)]; 5] = [
            &[(PcbLayerId::F_CU, 1.0), (PcbLayerId::IN1_CU, 3.0)],
            &[(PcbLayerId::F_CU, 3.0), (PcbLayerId::IN1_CU, 1.0)],
            &[
                (PcbLayerId::F_CU, 4.0),
                (PcbLayerId::IN1_CU, 4.0),
                (PcbLayerId(6), 2.0),
            ],
            &[(PcbLayerId(6), 1.0)],
            &[(PcbLayerId(8), 1.0)],
        ];
        for (pad, sizes) in pads.iter_mut().zip(sizes) {
            for &(layer, size) in sizes {
                pad.set_size(layer, mm(size), Some(&fp));
            }
        }
        let uuid = Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
        let keyed: Vec<_> = pads.iter().map(|p| (p, uuid)).collect();
        let less = |a: usize, b: usize| cmp_pads(&keyed[a], &keyed[b], &fp) == Ordering::Less;
        for a in 0..5 {
            for b in 0..5 {
                if a == b {
                    assert!(!less(a, b));
                } else {
                    assert_ne!(less(a, b), less(b, a), "{a} {b}");
                }
                for c in 0..5 {
                    assert!(!less(a, b) || !less(b, c) || less(a, c), "{a} {b} {c}");
                }
            }
        }
    }
}
