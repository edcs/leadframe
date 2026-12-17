// Ported from KiCad: pcbnew/tools/pcb_grid_helper.cpp (PCB_GRID_HELPER::computeAnchors: the anchors of a pad, a via, a track, a drawn shape, a point and a footprint; BestSnapAnchor: the nearest anchor within the snap radius, found among the items near the cursor as queryVisible does), pcbnew/pcb_selection_tool.cpp (selectPoint: the items under the cursor, through lf_inspect's hit test, and the narrowing collectAtPoint does, through lf_inspect's port of GuessSelectionCandidates), pcbnew/collectors.h (GENERAL_COLLECTOR_GUIDE: m_accuracy = KiROUND( 5 * m_onePixelInIU ), the hit tolerance) @ 2608f6001b
// Deliberate differences: a pad snaps by its centre and by the outline anchors of a circle (quadrants), an oval (cap tips and side midpoints) and a rectangle-like shape (corners and edge midpoints, the trapezoid's delta and the chamfers and rounding ignored); a custom pad's outline points and a pad's or footprint's hole points aren't ported. A footprint snaps by its origin only, not by the centre of its box. A table, a drill map, a text box, a dimension and a zone don't snap. KiCad's magnetic settings, selection filter, high-contrast filter and grid and construction-geometry snaps aren't ported; an item snaps when one of its layers is shown. A polygon's nearest point on its outline isn't an anchor. A hit's label is Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the viewer answers about the board under it: the items under a pixel, an item's
//! description, `find`, the nets, a measurement, and the board point a pixel is at, with and
//! without snapping. They are the server's answers from the same query core, in the same JSON
//! shapes: `describe` carries what `get_item` does, less the board file text.

use lf_board::{Board, BoardItem, ItemId, Kiid, PcbLayerId};
use lf_geom::Vector2I;
use lf_inspect::{
    Frame, GeometryOptions, HitOptions, MeasureError, MeasureTarget, PointMm, Query, QueryError,
    ResolvedFrame, SelectOptions, item_net, item_properties, kind_name, net_list_with,
};
use lf_render::{Emphasis, HighContrast, LayerPreset, ViewOptions, ZoneDisplay};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::replica::{Replica, field_text};

/// How far from an item, in CSS pixels, a point still hits it: `GENERAL_COLLECTOR_GUIDE`'s
/// `m_accuracy`, `KiROUND( 5 * m_onePixelInIU )`. The canvas counts device pixels, so the hit
/// test scales it by the replica's pixel ratio, as the measure tool does its snap radius.
const HIT_TOLERANCE_PX: f64 = 5.0;

/// The frame JSON gives, or the page frame for no text, `null` or a blank.
fn frame_of(replica: &Replica, json: &str) -> Result<(Frame, ResolvedFrame), String> {
    let text = json.trim();
    let frame: Frame = if text.is_empty() || text == "null" {
        Frame::default()
    } else {
        serde_json::from_str(text).map_err(|e| format!("not a frame: {e}"))?
    };
    frame.check().map_err(|e| {
        format!(
            "the frame's origin: {e}; a point origin lies within ±{} mm of the page's corner",
            f64::from(i32::MAX) / lf_geom::IU_PER_MM
        )
    })?;
    let resolved = frame.resolve(replica.board());
    Ok((frame, resolved))
}

/// An item by UUID, or a footprint by a reference only one footprint has.
pub(crate) fn resolve(board: &Board, id: &str) -> Result<ItemId, String> {
    if Kiid::sniff_test(id)
        && let Some(kiid) = Kiid::parse(id)
    {
        return if board.item(&kiid).is_some() {
            Ok(kiid)
        } else {
            Err(format!("no item has the UUID {id}"))
        };
    }
    if id.is_empty() {
        return Err("an empty id names nothing".into());
    }
    let matches: Vec<ItemId> = board
        .items()
        .filter_map(|(key, item)| match item {
            BoardItem::Footprint(fp) if field_text(board, fp, "Reference") == id => Some(*key),
            _ => None,
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no item has the UUID or reference {id:?}")),
        many => Err(format!(
            "{} footprints have the reference {id:?}; use a UUID: {}",
            many.len(),
            many.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn point(p: Vector2I) -> PointMm {
    PointMm {
        x: f64::from(p.x) / lf_geom::IU_PER_MM,
        y: f64::from(p.y) / lf_geom::IU_PER_MM,
    }
}

fn to_value<T: serde::Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// The options the hit test runs with: the layers shown, the active layer, and `tolerance_px`
/// in canvas pixels.
fn hit_options(replica: &Replica, tolerance_px: f64) -> HitOptions {
    HitOptions {
        visible: replica.mask().layers.seq().into_iter().collect(),
        active_layer: replica.view().active(),
        tolerance_iu: (tolerance_px * replica.view_camera().iu_per_px).ceil() as i32,
    }
}

/// `HIT_TOLERANCE_PX` in canvas pixels.
fn hit_tolerance(replica: &Replica) -> f64 {
    HIT_TOLERANCE_PX * replica.pixel_ratio()
}

/// The board point under a canvas pixel, as the frame is drawn.
fn board_point(replica: &Replica, px: f64, py: f64) -> Result<Vector2I, String> {
    if !px.is_finite() || !py.is_finite() {
        return Err("a pixel was not finite".into());
    }
    Ok(replica
        .view_camera()
        .viewport_to_board((px, py), replica.viewport()))
}

/// A short name for an item: a footprint's reference, a pad as `REF.PAD`, a text's string, an
/// item on a net by the net, else the kind.
fn label(replica: &Replica, id: &ItemId, item: &BoardItem) -> String {
    let board = replica.board();
    match item {
        BoardItem::Footprint(fp) => field_text(board, fp, "Reference"),
        BoardItem::Pad(pad) => {
            let owner = replica
                .scene()
                .inspector(board)
                .owner(id)
                .and_then(|o| match board.item(o) {
                    Some(BoardItem::Footprint(fp)) => Some(field_text(board, fp, "Reference")),
                    _ => None,
                })
                .unwrap_or_default();
            format!("{owner}.{}", pad.number)
        }
        BoardItem::Text(t) => t.text.text.clone(),
        BoardItem::Field(f) => f.text.text.text.clone(),
        other => item_net(other)
            .filter(|n| !n.is_empty())
            .map_or_else(|| kind_name(other).to_string(), str::to_string),
    }
}

/// `[{id, kind, label}]`: the items under a canvas pixel, those on the active layer first, then
/// the rest, each in the order KiCad visits the board.
pub fn hits(replica: &Replica, px: f64, py: f64) -> Result<Value, String> {
    if !px.is_finite() || !py.is_finite() {
        return Ok(json!([]));
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let opts = hit_options(replica, hit_tolerance(replica));
    let list: Vec<Value> = replica
        .scene()
        .inspector(board)
        .hits(board, at, &opts)
        .into_iter()
        .filter_map(|hit| summary(replica, &hit.id))
        .collect();
    Ok(Value::Array(list))
}

/// `{id, kind, label}` for an item, as `hits` lists it.
fn summary(replica: &Replica, id: &ItemId) -> Option<Value> {
    let item = replica.board().item(id)?;
    Some(json!({
        "id": id.to_string(),
        "kind": kind_name(item),
        "label": label(replica, id, item),
    }))
}

/// `{items, more}`: what a click on a canvas pixel selects, as KiCad's selection tool narrows
/// the hits (groups promoted, then `GuessSelectionCandidates`). One item is selected; more
/// than one is a choice for the user. `more` holds what the narrowing set aside. Each entry is
/// `{id, kind, label}`, as `hits` gives, and a group's has `from`, the item under the click it
/// was promoted from.
pub fn selection_candidates(replica: &Replica, px: f64, py: f64) -> Result<Value, String> {
    if !px.is_finite() || !py.is_finite() {
        return Ok(json!({"items": [], "more": []}));
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let camera = replica.view_camera();
    let (width, height) = replica.viewport();
    let opts = SelectOptions {
        hit: hit_options(replica, hit_tolerance(replica)),
        one_pixel_iu: camera.iu_per_px,
        viewport: Some((width * camera.iu_per_px, height * camera.iu_per_px)),
        high_contrast: replica.view().high_contrast != HighContrast::Normal,
    };
    let found = replica
        .scene()
        .inspector(board)
        .selection_candidates(board, at, &opts);
    // A group stands for the item the click landed on: `from` names it, so a drag on a
    // grouped footprint can move that footprint.
    let list = |ids: &[ItemId]| -> Vec<Value> {
        ids.iter()
            .filter_map(|id| {
                let mut entry = summary(replica, id)?;
                if let Some(from) = found.promoted.get(id) {
                    entry["from"] = json!(from.to_string());
                }
                Some(entry)
            })
            .collect()
    };
    Ok(json!({"items": list(&found.items), "more": list(&found.more)}))
}

/// What the server's `get_item` carries, less the file text and the footprint and pad
/// summaries: `{id, kind, owner, net, net_classes, properties, geometry, approximate}` (`net` is null for an item with none) and the
/// `frame` when one was given.
pub fn describe(replica: &Replica, id: &str, frame: &str) -> Result<Value, String> {
    let (given, resolved) = frame_of(replica, frame)?;
    let board = replica.board();
    let key = resolve(board, id)?;
    let item = board.item(&key).ok_or_else(|| format!("no item {id}"))?;
    let inspector = replica.scene().inspector(board);
    let mut out = json!({
        "id": key.to_string(),
        "kind": kind_name(item),
        "properties": item_properties(board, &key, &resolved),
        "approximate": inspector.is_approximate(board, &key),
    });
    let map = out.as_object_mut().expect("a JSON object");
    if let Some(owner) = inspector.owner(&key) {
        map.insert("owner".into(), json!(owner.to_string()));
    }
    map.insert("net".into(), json!(item_net(item)));
    if let Some(net) = item_net(item) {
        map.insert("net_classes".into(), json!(inspector.net_classes(net)));
    }
    if let Some(geometry) = inspector.geometry(board, &key, &resolved, &GeometryOptions::default())
    {
        map.insert("geometry".into(), to_value(&geometry)?);
    }
    if frame.trim() != "" && frame.trim() != "null" {
        map.insert("frame".into(), to_value(&given)?);
    }
    Ok(out)
}

/// `find_items`: `{revision, frame, items, truncated}` for the query in the frame.
pub fn find(replica: &Replica, query: &str, frame: &str) -> Result<Value, String> {
    let (given, resolved) = frame_of(replica, frame)?;
    let mut query: Query = serde_json::from_str(query).map_err(|e| format!("not a query: {e}"))?;
    if let Some(footprint) = &query.footprint {
        let key = resolve(replica.board(), footprint)?;
        if !matches!(replica.board().item(&key), Some(BoardItem::Footprint(_))) {
            return Err(format!("{footprint} is not a footprint"));
        }
        query.footprint = Some(key.to_string());
    }
    let board = replica.board();
    let found = replica
        .scene()
        .inspector(board)
        .find(board, &query, &resolved)
        .map_err(|e| match e {
            QueryError::UnknownKind(_) => {
                format!("{e}; the kinds are {}", lf_inspect::KINDS.join(", "))
            }
            _ => e.to_string(),
        })?;
    let mut out = to_value(&found)?;
    let map = out.as_object_mut().expect("a JSON object");
    map.insert("revision".into(), json!(replica.revision()));
    map.insert("frame".into(), to_value(&given)?);
    Ok(out)
}

/// `list_nets` with `name_contains`: the nets whose names contain `contains`, ignoring case;
/// none matching is an empty list.
pub fn nets_matching(replica: &Replica, contains: &str) -> Result<Value, String> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    to_value(&net_list_with(
        board,
        |n| inspector.net_classes(n),
        None,
        Some(contains),
    ))
}

/// `list_nets`: the nets with their classes, or the one net called `filter` with its pads.
pub fn nets(replica: &Replica, filter: Option<&str>) -> Result<Value, String> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    let list = net_list_with(board, |n| inspector.net_classes(n), filter, None);
    if let Some(name) = filter
        && list.nets.is_empty()
    {
        return Err(format!("no net is called {name:?}"));
    }
    to_value(&list)
}

/// One end of a measurement: a point `[x, y]` or an item's UUID or footprint reference.
#[derive(Deserialize)]
#[serde(untagged)]
enum End {
    Point([f64; 2]),
    Item(String),
}

fn target(board: &Board, json: &str) -> Result<MeasureTarget, String> {
    let end: End = serde_json::from_str(json)
        .map_err(|e| format!("a measure end is a point [x, y] or an item ID: {e}"))?;
    Ok(match end {
        End::Point([x, y]) => MeasureTarget::Point(PointMm { x, y }),
        End::Item(id) => MeasureTarget::Item(resolve(board, &id)?),
    })
}

/// `measure`: `{revision, frame, anchors, bbox_centers, gap_mm}` between two ends in the frame.
pub fn measure(replica: &Replica, from: &str, to: &str, frame: &str) -> Result<Value, String> {
    let (given, resolved) = frame_of(replica, frame)?;
    let board = replica.board();
    let from = target(board, from)?;
    let to = target(board, to)?;
    let measurement = replica
        .scene()
        .inspector(board)
        .measure(board, &from, &to, None, &resolved)
        .map_err(|e| match e {
            MeasureError::UnknownItem(_) | MeasureError::NoSharedLayer | MeasureError::Point(_) => {
                e.to_string()
            }
        })?;
    let mut out = to_value(&measurement)?;
    let map = out.as_object_mut().expect("a JSON object");
    map.insert("revision".into(), json!(replica.revision()));
    map.insert("frame".into(), to_value(&given)?);
    Ok(out)
}

/// `{x, y}`: the board point under a canvas pixel, in millimetres in the frame.
pub fn cursor(replica: &Replica, px: f64, py: f64, frame: &str) -> Result<Value, String> {
    let (_, resolved) = frame_of(replica, frame)?;
    let at = board_point(replica, px, py)?;
    to_value(&resolved.to_frame(at))
}

/// `{x, y}`: a point given in page millimetres, such as one `snap` gives, in the frame.
pub fn to_frame(replica: &Replica, x_mm: f64, y_mm: f64, frame: &str) -> Result<Value, String> {
    if !x_mm.is_finite() || !y_mm.is_finite() {
        return Err("a point was not finite".into());
    }
    let (_, resolved) = frame_of(replica, frame)?;
    to_value(&resolved.to_frame_f64(x_mm * lf_geom::IU_PER_MM, y_mm * lf_geom::IU_PER_MM))
}

/// The shapes' points in `fp`'s frame placed on the board.
fn placed(t: Option<&lf_geom::TransformTrs>, p: Vector2I) -> Vector2I {
    t.map_or(p, |t| t.apply(p))
}

fn mid(a: Vector2I, b: Vector2I) -> Vector2I {
    Vector2I::new(
        ((i64::from(a.x) + i64::from(b.x)) / 2) as i32,
        ((i64::from(a.y) + i64::from(b.y)) / 2) as i32,
    )
}

/// The corners of a rectangle given by two opposite corners, with each edge's midpoint and the
/// centre.
fn rect_anchors(out: &mut Vec<Vector2I>, corners: [Vector2I; 4]) {
    for i in 0..4 {
        out.push(corners[i]);
        out.push(mid(corners[i], corners[(i + 1) % 4]));
    }
    out.push(mid(corners[0], corners[2]));
}

/// A pad's snap points: its centre, and its outline's key points.
fn pad_anchors(out: &mut Vec<Vector2I>, pad: &lf_board::Pad, t: Option<&lf_geom::TransformTrs>) {
    use lf_board::padstack::PadShape;
    let layer = PcbLayerId::F_CU;
    let c = pad.position(t);
    out.push(c);
    let size = pad.size(layer, t);
    let angle = pad.orientation(t);
    let at = |x: i32, y: i32| c + Vector2I::new(x, y).rotate(angle);
    let (hx, hy) = (size.x / 2, size.y / 2);
    match pad.shape(layer) {
        PadShape::Circle => {
            for p in [(-hx, 0), (hx, 0), (0, -hx), (0, hx)] {
                out.push(at(p.0, p.1));
            }
        }
        PadShape::Oval => {
            // The caps' tips and the sides' midpoints, along the long axis.
            for p in [(-hx, 0), (hx, 0), (0, -hy), (0, hy)] {
                out.push(at(p.0, p.1));
            }
        }
        PadShape::Rectangle
        | PadShape::Trapezoid
        | PadShape::RoundRect
        | PadShape::ChamferedRect => {
            rect_anchors(out, [at(-hx, hy), at(hx, hy), at(hx, -hy), at(-hx, -hy)]);
        }
        PadShape::Custom => {}
    }
}

/// A drawn shape's snap points, `handleShape`'s.
fn shape_anchors(
    out: &mut Vec<Vector2I>,
    shape: &lf_board::Shape,
    t: Option<&lf_geom::TransformTrs>,
) {
    use lf_board::ShapeKind;
    let (start, end) = (placed(t, shape.start), placed(t, shape.end));
    match shape.kind {
        ShapeKind::Circle => {
            let r = (f64::from(end.x) - f64::from(start.x))
                .hypot(f64::from(end.y) - f64::from(start.y))
                .round() as i32;
            out.push(start);
            for d in [(-r, 0), (r, 0), (0, -r), (0, r)] {
                out.push(start + Vector2I::new(d.0, d.1));
            }
        }
        ShapeKind::Arc => {
            let m = placed(t, shape.arc_mid);
            out.extend([start, end, m, lf_geom::arc::calc_arc_center(start, m, end)]);
        }
        ShapeKind::Rectangle => {
            let (a, c) = (start, end);
            rect_anchors(
                out,
                [a, Vector2I::new(c.x, a.y), c, Vector2I::new(a.x, c.y)],
            );
        }
        ShapeKind::Segment => out.extend([start, end, mid(start, end)]),
        ShapeKind::Poly => {
            for i in 0..shape.poly.outline_count() {
                for p in &shape.poly.outline(i).points {
                    out.push(placed(t, *p));
                }
            }
        }
        ShapeKind::Ellipse => {
            let e = &shape.ellipse;
            let c = placed(t, e.center);
            out.push(c);
            let major = Vector2I::new(e.major_radius, 0).rotate(e.rotation);
            let minor = Vector2I::new(0, e.minor_radius).rotate(e.rotation);
            for d in [
                major,
                Vector2I::new(-major.x, -major.y),
                minor,
                Vector2I::new(-minor.x, -minor.y),
            ] {
                out.push(c + d);
            }
        }
        ShapeKind::EllipseArc => out.extend([start, end, placed(t, shape.ellipse.center)]),
        ShapeKind::Bezier => out.extend([start, end]),
    }
}

/// The points an item snaps to, `computeAnchors`'s.
fn anchors(replica: &Replica, id: &ItemId, item: &BoardItem) -> Vec<Vector2I> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    let owner_transform = inspector.owner(id).and_then(|o| match board.item(o) {
        Some(BoardItem::Footprint(fp)) => Some(fp.transform),
        _ => None,
    });
    let t = owner_transform.as_ref();
    let mut out = Vec::new();
    match item {
        BoardItem::Footprint(fp) => out.push(fp.position()),
        BoardItem::Pad(pad) => pad_anchors(&mut out, pad, t),
        BoardItem::Via(via) => out.push(via.position),
        BoardItem::Track(track) => out.extend([track.start, track.end]),
        BoardItem::Arc(arc) => out.extend([arc.track.start, arc.track.end]),
        BoardItem::Shape(shape) => shape_anchors(&mut out, shape, t),
        BoardItem::Point(point) => out.push(point.position(t)),
        _ => {}
    }
    out
}

/// `{x, y, id}` in page millimetres: the anchor nearest a canvas pixel within `radius_px` of it
/// among the items near the pixel, or `None` when there is none. An item is a candidate when
/// its box (a footprint's anchor and hull too) comes within the radius, so a footprint origin
/// away from the body is found, and it must be on a shown layer.
pub fn snap(replica: &Replica, px: f64, py: f64, radius_px: f64) -> Result<Option<Value>, String> {
    if !radius_px.is_finite() || radius_px < 0.0 {
        return Err("the snap radius must be a length of zero or more pixels".into());
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let reach = radius_px * replica.view_camera().iu_per_px;
    let shown = replica.mask().layers.0;
    let mut best: Option<(f64, Vector2I, ItemId)> = None;
    for id in replica
        .scene()
        .inspector(board)
        .near(at, reach.ceil().min(f64::from(i32::MAX)) as i32)
    {
        let Some(item) = board.item(&id) else {
            continue;
        };
        if board.item_layer_set(&id).0 & shown == 0 {
            continue;
        }
        for p in anchors(replica, &id, item) {
            let d = (f64::from(p.x) - f64::from(at.x)).hypot(f64::from(p.y) - f64::from(at.y));
            if d <= reach && best.is_none_or(|(b, ..)| d < b) {
                best = Some((d, p, id));
            }
        }
    }
    let Some((_, p, id)) = best else {
        return Ok(None);
    };
    let at = point(p);
    Ok(Some(json!({"x": at.x, "y": at.y, "id": id.to_string()})))
}

/// Selects these items, by UUID or footprint reference (a JSON array of strings).
pub fn set_selection(replica: &mut Replica, ids: &str) -> Result<(), String> {
    let names: Vec<String> =
        serde_json::from_str(ids).map_err(|e| format!("the selection is an array of IDs: {e}"))?;
    let mut emphasis = replica.emphasis().clone();
    emphasis.selected = names
        .iter()
        .map(|n| resolve(replica.board(), n))
        .collect::<Result<_, _>>()?;
    replica.set_emphasis(emphasis);
    Ok(())
}

/// What `set_highlight` takes: items, a net, or both. `null` clears the highlight.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Highlight {
    ids: Vec<String>,
    net: Option<String>,
}

/// Highlights `{ids: [...]}` brightened, and `{net: "..."}` as a net, or nothing for `null`.
pub fn set_highlight(replica: &mut Replica, json: &str) -> Result<(), String> {
    let highlight: Option<Highlight> = serde_json::from_str(json)
        .map_err(|e| format!("a highlight is {{ids}}, {{net}} or null: {e}"))?;
    let highlight = highlight.unwrap_or_default();
    let mut emphasis = replica.emphasis().clone();
    emphasis.highlighted = highlight
        .ids
        .iter()
        .map(|n| resolve(replica.board(), n))
        .collect::<Result<_, _>>()?;
    emphasis.highlight_net = highlight.net;
    replica.set_emphasis(emphasis);
    Ok(())
}

/// `high_contrast` as JSON gives it: a mode, or the older true (dimmed) and false (normal).
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum HighContrastJson {
    Flag(bool),
    Mode(HighContrastMode),
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum HighContrastMode {
    Normal,
    Dimmed,
    Hidden,
}

impl From<HighContrastJson> for HighContrast {
    fn from(json: HighContrastJson) -> Self {
        match json {
            HighContrastJson::Flag(true) | HighContrastJson::Mode(HighContrastMode::Dimmed) => {
                HighContrast::Dimmed
            }
            HighContrastJson::Flag(false) | HighContrastJson::Mode(HighContrastMode::Normal) => {
                HighContrast::Normal
            }
            HighContrastJson::Mode(HighContrastMode::Hidden) => HighContrast::Hidden,
        }
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Zones {
    Filled,
    Outline,
    Hidden,
}

/// A field that can be left out (keep it), `null` (its default) or given.
fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// The view options as JSON gives them: a patch.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ViewJson {
    high_contrast: Option<HighContrastJson>,
    #[serde(deserialize_with = "given")]
    active_layer: Option<Option<String>>,
    zone_display: Option<Zones>,
    from_back: Option<bool>,
}

/// Changes the view options: `{high_contrast, active_layer, zone_display, from_back}`. A field
/// left out keeps its value; `active_layer: null` goes back to F.Cu. `zone_display` is
/// `filled`, `outline` or `hidden`.
pub fn set_view_options(replica: &mut Replica, json: &str) -> Result<(), String> {
    let v: ViewJson = serde_json::from_str(json).map_err(|e| format!("not view options: {e}"))?;
    let mut view = *replica.view();
    if let Some(mode) = v.high_contrast {
        view.high_contrast = mode.into();
    }
    match v.active_layer {
        None => {}
        Some(None) => view.active_layer = None,
        Some(Some(name)) => view.active_layer = Some(layer_named(replica.board(), &name)?),
    }
    if let Some(zones) = v.zone_display {
        view.zone_display = match zones {
            Zones::Filled => ZoneDisplay::Filled,
            Zones::Outline => ZoneDisplay::Outline,
            Zones::Hidden => ZoneDisplay::Hidden,
        };
    }
    if let Some(back) = v.from_back {
        view.from_back = back;
    }
    replica.set_view(view);
    Ok(())
}

fn layer_named(board: &Board, name: &str) -> Result<PcbLayerId, String> {
    board
        .layers
        .iter()
        .find(|(_, def)| def.name == name || (!def.user_name.is_empty() && def.user_name == name))
        .map(|(id, _)| id)
        .ok_or_else(|| format!("the board has no layer {name:?}"))
}

/// The view options as `set_view_options` takes them, with the active layer by its name in the
/// layer list (`null` for none set).
pub fn view_options(replica: &Replica) -> Value {
    let view = replica.view();
    json!({
        "high_contrast": match view.high_contrast {
            HighContrast::Normal => "normal",
            HighContrast::Dimmed => "dimmed",
            HighContrast::Hidden => "hidden",
        },
        "active_layer": view.active_layer.map(|id| replica.display_name(id)),
        "zone_display": match view.zone_display {
            ZoneDisplay::Filled => "filled",
            ZoneDisplay::Outline => "outline",
            ZoneDisplay::Hidden => "hidden",
        },
        "from_back": view.from_back,
    })
}

/// Shows one of KiCad's layer presets: `all`, `front`, `back`, `copper`, `inner_copper`, `no_layers`, `front_assembly` or `back_assembly`.
pub fn apply_preset(replica: &mut Replica, name: &str) -> Result<(), String> {
    let preset = match name {
        "all" => LayerPreset::All,
        "front" => LayerPreset::Front,
        "back" => LayerPreset::Back,
        "copper" => LayerPreset::Copper,
        "inner_copper" => LayerPreset::InnerCopper,
        "no_layers" => LayerPreset::NoLayers,
        "front_assembly" => LayerPreset::FrontAssembly,
        "back_assembly" => LayerPreset::BackAssembly,
        other => {
            return Err(format!(
                "no layer preset is called {other:?}; the presets are all, front, back, copper, inner_copper, no_layers, front_assembly and back_assembly"
            ));
        }
    };
    replica.apply_preset(preset);
    Ok(())
}

/// The emphasis and view options a frame draws with.
pub fn frame_state(replica: &Replica) -> (ViewOptions, &Emphasis) {
    (*replica.view(), replica.emphasis())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A footprint whose origin is 20 mm away from its only pad, and a circle on the board.
    const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test") (generator_version "8.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (36 "B.SilkS" user) (37 "F.SilkS" user) (44 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (gr_circle (center 100 100) (end 105 100) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-000000000001"))
  (footprint "Test:X" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000002") (at 50 50)
    (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000003"))
    (property "Value" "X" (at 0 2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-000000000004"))
    (pad "1" smd rect (at 20 0) (size 1 1) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000005"))
  )
)"#;

    fn replica() -> Replica {
        let mut r = Replica::new((800.0, 600.0));
        r.load_snapshot(BOARD, 0, "{}", "{}")
            .expect("the board loads");
        r
    }

    fn snapped(r: &Replica, x_mm: f64, y_mm: f64, radius: f64) -> Option<(f64, f64, String)> {
        let [px, py] = r.to_screen(x_mm, y_mm).unwrap();
        snap(r, px + 1.0, py + 1.0, radius).unwrap().map(|v| {
            (
                v["x"].as_f64().unwrap(),
                v["y"].as_f64().unwrap(),
                v["id"].as_str().unwrap().to_string(),
            )
        })
    }

    #[test]
    fn candidates_narrow_a_pad_inside_its_footprint() {
        let mut r = replica();
        r.fit();
        let [px, py] = r.to_screen(70.0, 50.0).unwrap();
        let raw = hits(&r, px, py).unwrap();
        assert_eq!(raw.as_array().unwrap().len(), 2, "{raw}");
        let c = selection_candidates(&r, px, py).unwrap();
        let items = c["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{c}");
        assert_eq!(items[0]["id"], "00000000-0000-0000-0000-000000000005");
        assert_eq!(items[0]["kind"], "pad");
        assert_eq!(items[0]["label"], "R1.1");
        assert_eq!(c["more"][0]["id"], "00000000-0000-0000-0000-000000000002");
        // Nothing under the pixel: nothing to choose.
        let [px, py] = r.to_screen(60.0, 60.0).unwrap();
        let c = selection_candidates(&r, px, py).unwrap();
        assert!(c["items"].as_array().unwrap().is_empty());
    }

    #[test]
    fn to_frame_moves_a_page_point_into_the_frame() {
        let r = replica();
        let at = |frame: &str| {
            let v = to_frame(&r, 70.0, 50.0, frame).unwrap();
            (v["x"].as_f64().unwrap(), v["y"].as_f64().unwrap())
        };
        assert_eq!(at(""), (70.0, 50.0));
        assert_eq!(at(r#"{"origin": [60, 40], "y_up": true}"#), (10.0, -10.0));
        assert!(to_frame(&r, f64::NAN, 0.0, "").is_err());
        assert!(to_frame(&r, 0.0, 0.0, "not a frame").is_err());
    }

    #[test]
    fn snap_finds_a_footprint_origin_away_from_its_body() {
        let r = replica();
        let (x, y, id) = snapped(&r, 50.0, 50.0, 8.0).expect("the origin is an anchor");
        assert_eq!((x, y), (50.0, 50.0));
        assert_eq!(id, "00000000-0000-0000-0000-000000000002");
        // The pad's centre, 20 mm along.
        let (x, ..) = snapped(&r, 70.0, 50.0, 8.0).expect("the pad centre is an anchor");
        assert_eq!(x, 70.0);
    }

    #[test]
    fn snap_finds_a_circle_centre_and_quadrants() {
        let r = replica();
        for (px, py) in [
            (100.0, 100.0),
            (105.0, 100.0),
            (95.0, 100.0),
            (100.0, 105.0),
        ] {
            let (x, y, id) = snapped(&r, px, py, 8.0).expect("a circle anchor");
            assert_eq!((x, y), (px, py));
            assert_eq!(id, "00000000-0000-0000-0000-000000000001");
        }
        assert!(snapped(&r, 102.0, 102.0, 4.0).is_none());
    }

    /// `doApplyLayerPreset`: a preset without the active layer makes its first layer active;
    /// one with it leaves it.
    #[test]
    fn a_preset_moves_the_active_layer_into_itself() {
        let mut r = replica();
        assert_eq!(view_options(&r)["active_layer"], Value::Null);
        apply_preset(&mut r, "back").unwrap();
        let v = view_options(&r);
        assert_eq!(v["active_layer"], "B.Cu");
        assert_eq!(v["from_back"], true);
        // The back preset keeps B.Cu; "all" has it too.
        apply_preset(&mut r, "all").unwrap();
        assert_eq!(view_options(&r)["active_layer"], "B.Cu");
        assert_eq!(view_options(&r)["from_back"], false);
        // The front preset lacks B.Cu: F.Cu, its first layer, takes over.
        apply_preset(&mut r, "front").unwrap();
        assert_eq!(view_options(&r)["active_layer"], "F.Cu");
        set_view_options(&mut r, r#"{"zone_display":"outline","high_contrast":true}"#).unwrap();
        let v = view_options(&r);
        assert_eq!(
            (v["zone_display"].as_str(), v["high_contrast"].as_str()),
            (Some("outline"), Some("dimmed"))
        );
        set_view_options(&mut r, r#"{"high_contrast":"hidden"}"#).unwrap();
        assert_eq!(view_options(&r)["high_contrast"], "hidden");
        set_view_options(&mut r, r#"{"high_contrast":false}"#).unwrap();
        assert_eq!(view_options(&r)["high_contrast"], "normal");
    }
}
