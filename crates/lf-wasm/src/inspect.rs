// Ported from KiCad: pcbnew/tools/pcb_grid_helper.cpp (PCB_GRID_HELPER::computeAnchors: the anchors of a pad, a via, a track, a drawn shape, a point and a footprint; GetArcAnchors; BestSnapAnchor: the nearest anchor within the snap radius, found among the items near the cursor as queryVisible does), libs/kimath/src/geometry/oval.cpp (KIGEOM::GetOvalKeyPoints), libs/kimath/src/geometry/shape_utils.cpp (KIGEOM::GetCircleKeyPoints), libs/kimath/src/geometry/shape_segment.cpp (SHAPE_SEGMENT::BySizeAndCenter), pcbnew/pcb_selection_tool.cpp (selectPoint, and selectCursor for Select Connection: the items under the cursor, through lf_inspect's hit test, and the narrowing collectAtPoint does, through lf_inspect's port of GuessSelectionCandidates), pcbnew/collectors.h (GENERAL_COLLECTOR_GUIDE: m_accuracy = KiROUND( 5 * m_onePixelInIU ), the hit tolerance), pcbnew/pcb_selection_tool.cpp (CollectMultiple, through lf_inspect's port; Main: a drag of a zone starts on its outline only), pcbnew/dialogs/dialog_track_via_properties.cpp (TransferDataFromWindow: the connected tracks, the shorted nets and the pads that change net) @ 97647cd
// Deliberate differences: a pad's outline anchors come from its F.Cu shape only, not from each of its padstack's layers; a custom pad's outline points and a pad's hole points aren't ported. A footprint snaps by its origin only, not by the centre of its box. A table, a drill map, a text box, a dimension and a zone don't snap. KiCad's magnetic settings, selection filter, high-contrast filter and grid and construction-geometry snaps aren't ported; an item snaps when one of its layers is shown. A polygon's nearest point on its outline isn't an anchor. A hit's label is Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the viewer answers about the board under it: the items under a pixel, an item's
//! description, `find`, the nets, a measurement, and the board point a pixel is at, with and
//! without snapping. They are the server's answers from the same query core, in the same JSON
//! shapes: `describe` carries what `get_item` does, less the board file text. A footprint's
//! `fields` are its field items, each by ID and name.

use std::collections::BTreeSet;

use lf_api::describe::Target;
use lf_api::result::FootprintModel;
use lf_api::result::PadStack;
use lf_api::setup::physical_stackup::rows_for_layers;
use lf_board::net_settings::pattern_matcher;
use lf_board::{Board, BoardItem, Flash, ItemId, Kiid, LayerSet, PcbLayerId, effective_shape};
use lf_geom::{EdaAngle, Vector2I};
use lf_inspect::{
    Frame, Geometry, GeometryOptions, HitOptions, MeasureError, MeasureTarget, PointMm, Query,
    QueryError, ResolvedFrame, SelectOptions, item_geometry, item_net, item_properties, kind_name,
    missing_connections, net_list_with, pad_outline, unconnected_item,
};
use lf_render::{Emphasis, HighContrast, LayerPreset, RatsnestMode, ViewOptions, ZoneDisplay};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::replica::{Replica, field_text};

/// How far from an item, in CSS pixels, a point still hits it: `GENERAL_COLLECTOR_GUIDE`'s
/// `m_accuracy`, `KiROUND( 5 * m_onePixelInIU )`. The canvas counts device pixels, so the hit
/// test scales it by the replica's pixel ratio, as the measure tool does its snap radius.
const HIT_TOLERANCE_PX: f64 = 5.0;

/// A pad's copper shapes as a `PadStack` would give them, for the pad dialog's preview:
/// `{position, layers: [{layer, polygons}]}` in mm on the page, one layer for each entry.
pub fn preview_pad(replica: &Replica, id: &str, stack_json: &str) -> Result<Value, String> {
    let stack: PadStack =
        serde_json::from_str(stack_json).map_err(|e| format!("not a padstack: {e}"))?;
    let (_, frame) = frame_of(replica, "")?;
    let board = replica.board();
    let (pad, fp) = lf_api::tools::preview_pad(board, id, &stack).map_err(|e| e.message.clone())?;
    let layers: Vec<Value> = stack
        .copper_layers
        .iter()
        .filter_map(|entry| {
            let layer = PcbLayerId::from_name(&entry.layer)?;
            let polygons = pad_outline(board, &pad, fp.as_ref(), layer, &frame);
            Some(json!({"layer": entry.layer, "polygons": polygons}))
        })
        .collect();
    let position = frame.to_frame(pad.position(fp.as_ref()));
    Ok(json!({"position": position, "layers": layers}))
}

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
pub fn hits(
    replica: &Replica,
    px: f64,
    py: f64,
    tolerance_px: Option<f64>,
) -> Result<Value, String> {
    let tolerance = match tolerance_px {
        None => hit_tolerance(replica),
        Some(t) if t.is_finite() && t >= 0.0 => t * replica.pixel_ratio(),
        Some(_) => return Err("the hit tolerance must be zero or more pixels".into()),
    };
    if !px.is_finite() || !py.is_finite() {
        return Ok(json!([]));
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let opts = hit_options(replica, tolerance);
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
    candidates(replica, px, py, false)
}

/// As [`selection_candidates`], for what M takes with nothing selected
/// ([`lf_inspect::Inspector::move_candidates`]).
pub fn move_candidates(replica: &Replica, px: f64, py: f64) -> Result<Value, String> {
    candidates(replica, px, py, true)
}

fn candidates(replica: &Replica, px: f64, py: f64, moving: bool) -> Result<Value, String> {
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
    let inspector = replica.scene().inspector(board);
    let found = if moving {
        inspector.move_candidates(board, at, &opts)
    } else {
        inspector.selection_candidates(board, at, &opts)
    };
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
    let mut out = json!({"items": list(&found.items), "more": list(&found.more)});
    // A zone hit on its fill alone, not its outline: a drag from there draws a box.
    let inspector = replica.scene().inspector(board);
    for entry in out["items"].as_array_mut().into_iter().flatten() {
        if let Some(id) = entry["id"].as_str().and_then(Kiid::parse)
            && matches!(board.item(&id), Some(BoardItem::Zone(_)))
            && !inspector.on_zone_outline(&id, at, opts.hit.tolerance_iu)
        {
            entry["fill"] = json!(true);
        }
    }
    Ok(out)
}

/// The IDs a box selection takes, the box between two corners in page millimetres: what lies
/// wholly inside it, or with `crossing` what it crosses, on the layers shown.
pub fn items_in_box(
    replica: &Replica,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    crossing: bool,
) -> Result<Value, String> {
    if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
        return Err("a corner was not finite".into());
    }
    let iu = |mm: f64| (mm * lf_geom::IU_PER_MM).round();
    let area = [
        iu(x1.min(x2)),
        iu(y1.min(y2)),
        iu(x1.max(x2)),
        iu(y1.max(y2)),
    ];
    let board = replica.board();
    let visible = replica.mask().layers.seq().into_iter().collect();
    let ids: Vec<String> = replica
        .scene()
        .inspector(board)
        .box_candidates(board, area, !crossing, &visible)
        .iter()
        .map(ToString::to_string)
        .collect();
    to_value(&ids)
}

/// What the server's `get_item` carries, less the file text and the footprint and pad
/// summaries: `{id, kind, owner, net, net_classes, copper_layers, properties, geometry,
/// approximate}`, a footprint's `models` as `get_item` gives them (`net` is null for an item with none; `copper_layers`, from the replica's
/// connectivity, is there for a pad or a via only) and the `frame` when one was given.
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
    if let BoardItem::Pad(pad) = item {
        let transform = inspector.owner(&key).and_then(|o| match board.item(o) {
            Some(BoardItem::Footprint(fp)) => Some(fp.transform),
            _ => None,
        });
        let stack = lf_api::tools::pad_stack(pad, transform.as_ref());
        map.insert("padstack".into(), to_value(&stack)?);
    }
    if let BoardItem::Via(via) = item {
        map.insert("padstack".into(), to_value(&lf_api::tools::via_stack(via))?);
    }
    if let BoardItem::Zone(zone) = item {
        if let Some(settings) = lf_api::tools::zone_settings(zone) {
            map.insert("zone_settings".into(), to_value(&settings)?);
        }
        // A rule area has no fill.
        let stale = !zone.is_rule_area && replica.fill_is_stale(&key);
        map.insert("fill_stale".into(), json!(stale));
    }
    if matches!(item, BoardItem::Pad(_) | BoardItem::Via(_)) {
        let layers = replica
            .connectivity()
            .flashing()
            .copper_layers(board, &key)
            .seq();
        let names: Vec<String> = layers.into_iter().map(PcbLayerId::name).collect();
        map.insert("copper_layers".into(), json!(names));
    }
    if let Some(geometry) = inspector.geometry(board, &key, &resolved, &GeometryOptions::default())
    {
        map.insert("geometry".into(), to_value(&geometry)?);
    }
    if let BoardItem::Footprint(fp) = item {
        let models: Vec<FootprintModel> = fp.models.iter().map(FootprintModel::from).collect();
        map.insert("models".into(), to_value(&models)?);
        // In the footprint's order, so the properties dialog can name each field's item.
        let fields: Vec<Value> = fp
            .fields
            .iter()
            .filter_map(|id| match board.item(id) {
                Some(BoardItem::Field(field)) => Some(json!({
                    "id": id.to_string(),
                    "name": field.name(),
                    "mandatory": field.is_mandatory(),
                })),
                _ => None,
            })
            .collect();
        map.insert("fields".into(), json!(fields));
    }
    if frame.trim() != "" && frame.trim() != "null" {
        map.insert("frame".into(), to_value(&given)?);
    }
    Ok(out)
}

/// The server's `describe_properties` for an item. The frame is only checked: nothing in the
/// list depends on it.
pub fn describe_properties(replica: &Replica, id: &str, frame: &str) -> Result<Value, String> {
    frame_of(replica, frame)?;
    let board = replica.board();
    let key = resolve(board, id)?;
    let item = board.item(&key).ok_or_else(|| format!("no item {id}"))?;
    let list = lf_api::describe::describe_properties(board, Target::Item(&key, item))
        .map_err(|e| e.message)?;
    to_value(&list)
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
        replica.connectivity(),
        inspector.compiled_net_settings(),
        None,
        Some(contains),
    ))
}

/// The names of the nets a net class pattern matches, sorted, as the net classes panel lists
/// them; none for an empty pattern.
pub fn nets_matching_pattern(replica: &Replica, pattern: &str) -> Vec<String> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let matches = pattern_matcher(pattern);
    let names: BTreeSet<&str> = replica
        .board()
        .nets
        .iter()
        .map(|net| net.name.as_str())
        .filter(|name| !name.is_empty() && matches(name))
        .collect();
    names.into_iter().map(String::from).collect()
}

/// What the component class conditions offer to pick from: `{fields, sheets}`, the names of the
/// footprints' fields and of the sheets they came from, each sorted.
pub fn component_class_choices(replica: &Replica) -> Value {
    let board = replica.board();
    let mut fields = BTreeSet::new();
    let mut sheets = BTreeSet::new();
    for (_, footprint) in board.footprints() {
        if !footprint.sheetname.is_empty() {
            sheets.insert(footprint.sheetname.as_str());
        }
        for id in &footprint.fields {
            if let Some(BoardItem::Field(field)) = board.item(id) {
                fields.insert(field.name());
            }
        }
    }
    json!({ "fields": fields, "sheets": sheets })
}

/// `list_nets`: the nets with their classes, or the one net called `filter` with its pads.
pub fn nets(replica: &Replica, filter: Option<&str>) -> Result<Value, String> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    let list = net_list_with(
        board,
        replica.connectivity(),
        inspector.compiled_net_settings(),
        filter,
        None,
    );
    if let Some(name) = filter
        && list.nets.is_empty()
    {
        return Err(format!("no net is called {name:?}"));
    }
    to_value(&list)
}

/// `list_unconnected`'s entries, every one, in page millimetres: the board's missing
/// connections, or those of the net `net`, from the replica's own engine. A net the board
/// lacks is an error.
pub fn unconnected(replica: &Replica, net: Option<&str>) -> Result<Value, String> {
    let board = replica.board();
    let connectivity = replica.connectivity();
    let inspector = replica.scene().inspector(board);
    let page = Frame::default().resolve(board);
    let lines = missing_connections(board, connectivity, net, None).map_err(|e| e.to_string())?;
    let items: Vec<_> = lines
        .iter()
        .map(|line| unconnected_item(board, connectivity, inspector, line, &page))
        .collect();
    to_value(&items)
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

/// `SEG::Center`: `A + ( B - A ) / 2`, each half rounded toward zero.
fn seg_center(a: Vector2I, b: Vector2I) -> Vector2I {
    let half = |a: i32, b: i32| (i64::from(a) + (i64::from(b) - i64::from(a)) / 2) as i32;
    Vector2I::new(half(a.x, b.x), half(a.y, b.y))
}

/// `KIGEOM::GetOvalKeyPoints( SHAPE_SEGMENT::BySizeAndCenter( size, centre, rotation ), flags )`
/// with `handlePadShape`'s flags: the centre, the cap tips, the side midpoints and, when the
/// oval isn't square-on, the points where each cap meets a horizontal or vertical tangent.
fn oval_key_points(out: &mut Vec<Vector2I>, size: Vector2I, centre: Vector2I, rotation: EdaAngle) {
    // `BySizeAndCenter`: the major axis without its end caps.
    let (width, seg_vec) = if size.x > size.y {
        (size.y, Vector2I::new(size.x - size.y, 0))
    } else {
        (size.x, Vector2I::new(0, size.y - size.x))
    };
    let seg_vec = seg_vec.rotate(rotation);
    let half_seg = Vector2I::new(seg_vec.x / 2, seg_vec.y / 2);
    let (a, b) = (centre - half_seg, centre + half_seg);
    let axis = b - a;

    let half_width = width / 2;
    let half_len = (axis.euclidean_norm() + width) / 2;
    let rotation =
        lf_geom::arc::angle_of_vector(f64::from(axis.x), f64::from(axis.y)) - EdaAngle::ANGLE_90;

    // Points on an unturned oval at the origin, its long axis along Y.
    let mut pts = vec![
        Vector2I::new(0, 0),
        Vector2I::new(half_width, 0),
        Vector2I::new(-half_width, 0),
        Vector2I::new(0, half_len),
        Vector2I::new(0, -half_len),
    ];
    let d_centre_to_cap_centre = half_len - half_width;
    if !rotation.is_cardinal() {
        let cap_radial = Vector2I::new(0, half_width);
        let mut radial_line_rotation = rotation;
        radial_line_rotation.normalize90();
        let to_x_axis = cap_radial.rotate(radial_line_rotation);
        radial_line_rotation = radial_line_rotation - EdaAngle::ANGLE_90;
        radial_line_rotation.normalize90();
        let to_y_axis = cap_radial.rotate(radial_line_rotation);
        let cap = Vector2I::new(0, d_centre_to_cap_centre);
        let other_cap = Vector2I::new(0, -d_centre_to_cap_centre);
        pts.extend([
            cap + to_y_axis,
            cap + to_x_axis,
            other_cap - to_y_axis,
            other_cap - to_x_axis,
        ]);
    }
    let oval_centre = seg_center(a, b);
    out.extend(pts.into_iter().map(|p| p.rotate(-rotation) + oval_centre));
}

/// A pad's snap points, `handlePadShape`'s when snapping to it (`aFrom` false): its centre, and
/// its outline's key points on the front copper layer.
fn pad_anchors(out: &mut Vec<Vector2I>, pad: &lf_board::Pad, t: Option<&lf_geom::TransformTrs>) {
    use lf_board::padstack::PadShape;
    let layer = PcbLayerId::F_CU;
    let position = pad.position(t);
    out.push(position);
    let size = pad.size(layer, t);
    let angle = pad.orientation(t);
    let shape_pos = lf_board::pad_shape::shape_pos(pad, layer, t);
    match pad.shape(layer) {
        shape @ (PadShape::Circle | PadShape::Oval) => {
            if shape == PadShape::Circle || size.x == size.y {
                // `GetCircleKeyPoints`: the quadrants, which don't turn with the pad.
                let r = size.x / 2;
                for d in [(0, r), (r, 0), (0, -r), (-r, 0)] {
                    out.push(shape_pos + Vector2I::new(d.0, d.1));
                }
            } else {
                // KiCad builds the oval about the pad's position, not `ShapePos`.
                oval_key_points(out, size, position, angle);
            }
        }
        shape @ (PadShape::Rectangle
        | PadShape::Trapezoid
        | PadShape::RoundRect
        | PadShape::ChamferedRect) => {
            let (hx, hy) = (size.x / 2, size.y / 2);
            let trap = if shape == PadShape::Trapezoid {
                let d = pad.padstack.trapezoid_delta_size(layer);
                Vector2I::new(d.x / 2, d.y / 2)
            } else {
                Vector2I::new(0, 0)
            };
            let corners = [
                Vector2I::new(-hx - trap.y, hy + trap.x),
                Vector2I::new(hx + trap.y, hy - trap.x),
                Vector2I::new(hx - trap.y, -hy + trap.x),
                Vector2I::new(-hx + trap.y, -hy - trap.x),
            ]
            .map(|p| p.rotate(angle) + shape_pos);
            for i in 0..4 {
                out.push(corners[i]);
                out.push(seg_center(corners[i], corners[(i + 1) % 4]));
            }
        }
        PadShape::Custom => {}
    }
}

/// A drawn shape's snap points, `handleShape`'s.
pub(crate) fn shape_anchors(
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
        // `GetArcAnchors`: the middle snaps; the centre is an `ORIGIN` anchor only, as is a
        // straight track's centre, and `BestSnapAnchor` takes `SNAPPABLE` ones.
        BoardItem::Arc(arc) => out.extend([arc.track.start, arc.track.end, arc.mid]),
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

/// The items a group or generator holds itself, as IDs, those the board has; none for any
/// other item. The server's `delete_items` removes a group alone, so the browser names the
/// members with it, as KiCad's Delete takes them.
pub fn group_members(replica: &Replica, id: &str) -> Result<Vec<String>, String> {
    let board = replica.board();
    let key = resolve(board, id)?;
    Ok(match board.item(&key) {
        Some(item @ (BoardItem::Group(_) | BoardItem::Generator(_))) => Board::member_uuids(item)
            .into_iter()
            .filter(|member| board.item(member).is_some())
            .map(|member| member.to_string())
            .collect(),
        _ => Vec::new(),
    })
}

/// The items of the footprints among `ids` (a JSON array of UUIDs or references) that are
/// locked themselves, in the footprints' order: what Unlock clears with the footprint, as
/// `modifyLockSelected` unlocks every child. Reads each child's own flag, with no describe.
pub fn locked_children(replica: &Replica, ids: &str) -> Result<Vec<String>, String> {
    let board = replica.board();
    let mut out = Vec::new();
    for id in ids_of(board, ids)? {
        let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
            continue;
        };
        out.extend(
            fp.children()
                .filter(|child| board.item(child).and_then(BoardItem::own_lock) == Some(true))
                .map(ToString::to_string),
        );
    }
    Ok(out)
}

/// IDs from a JSON array of UUIDs or footprint references.
pub(crate) fn ids_of(board: &Board, json: &str) -> Result<Vec<ItemId>, String> {
    let names: Vec<String> =
        serde_json::from_str(json).map_err(|e| format!("the selection is an array of IDs: {e}"))?;
    names.iter().map(|n| resolve(board, n)).collect()
}

/// `{items, length_mm}`: the items, as IDs, and the summed length of their tracks and arcs, the
/// Segment Length `describe` gives each.
fn connection(replica: &Replica, items: &[ItemId]) -> Value {
    let board = replica.board();
    let page = Frame::default().resolve(board);
    let length: f64 = items
        .iter()
        .filter(|id| {
            matches!(
                board.item(id),
                Some(BoardItem::Track(_) | BoardItem::Arc(_))
            )
        })
        .filter_map(|id| item_geometry(board, id, &page, &GeometryOptions::default()))
        .filter_map(|g| match g {
            Geometry::Segment { length_mm, .. } | Geometry::Arc { length_mm, .. } => length_mm,
            _ => None,
        })
        .sum();
    json!({
        "items": items.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "length_mm": length,
    })
}

/// Select Connection (`U`) on the selection `ids`: `{items, length_mm}`, the items selected
/// after the press, those given first, and the length of their tracks. No items when none of
/// them is a footprint, a connected item or a graphic shape off copper.
pub fn expand_connection(replica: &Replica, ids: &str) -> Result<Value, String> {
    let board = replica.board();
    let ids = ids_of(board, ids)?;
    // KiCad's walk leaves out locked items, and stops at locked pads and vias.
    let inspector = replica.scene().inspector(board);
    let passes = |id: &ItemId| inspector.passes_lock_filter(board, id, true);
    let got = lf_connectivity::expand_connection(board, replica.connectivity(), &ids, &passes);
    Ok(connection(replica, &got))
}

/// Select Connection (`U`) with nothing connected selected: `{items, length_mm}`, the first
/// connected item under a canvas pixel, then what the press adds to it. No items when there is
/// none.
pub fn select_connection(replica: &Replica, px: f64, py: f64) -> Result<Value, String> {
    if !px.is_finite() || !py.is_finite() {
        return Ok(connection(replica, &[]));
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let opts = hit_options(replica, hit_tolerance(replica));
    // KiCad picks it as a click would, so a locked item isn't picked.
    let inspector = replica.scene().inspector(board);
    let under: Vec<ItemId> = inspector
        .hits(board, at, &opts)
        .into_iter()
        .map(|hit| hit.id)
        .filter(|id| inspector.passes_lock_filter(board, id, false))
        .collect();
    let passes = |id: &ItemId| inspector.passes_lock_filter(board, id, true);
    let got = lf_connectivity::select_connection(board, replica.connectivity(), &under, &passes);
    Ok(connection(replica, &got))
}

/// Physical Stackup's rows for a new set of the board's layers, as
/// [`lf_api::setup::physical_stackup::rows_for_layers`] works them out: `old` and `new` are
/// JSON arrays of layer names, `rows` of the dialog's rows.
pub fn stackup_for_layers(
    replica: &Replica,
    old: &str,
    new: &str,
    rows: &str,
) -> Result<Value, String> {
    let names = |text: &str| -> Result<Vec<String>, String> {
        serde_json::from_str(text).map_err(|e| format!("layers: {e}"))
    };
    let (old, new) = (names(old)?, names(new)?);
    let rows: Vec<Value> = serde_json::from_str(rows).map_err(|e| format!("rows: {e}"))?;
    let old: Vec<&str> = old.iter().map(String::as_str).collect();
    let new: Vec<&str> = new.iter().map(String::as_str).collect();
    Ok(rows_for_layers(replica.board(), &old, &new, &rows))
}

/// What giving the tracks and vias of `ids` the net `net` would touch, as the track and via
/// dialog looks before its OK: `{connected, shorting, pads}`. `connected` is the tracks and
/// vias joined to `ids` through copper, zones aside, without `ids`; `shorting` the other nets
/// that this copper touches; `pads` the pads of its old nets that it touches, each
/// `{id, reference, number}`. An empty name is no net. From
/// `DIALOG_TRACK_VIA_PROPERTIES::TransferDataFromWindow`.
pub fn net_change(replica: &Replica, ids: &str, net: &str) -> Result<Value, String> {
    let board = replica.board();
    let given = ids_of(board, ids)?;
    let connectivity = replica.connectivity();
    let net_of = |id: &ItemId| board.item(id).and_then(item_net).unwrap_or_default();
    let is_copper = |id: &ItemId| {
        board
            .item(id)
            .is_some_and(|i| matches!(kind_name(i), "track" | "arc" | "via"))
    };
    let mut tracks: Vec<ItemId> = given.iter().copied().filter(is_copper).collect();
    for id in given.iter().filter(|id| is_copper(id)) {
        for other in connectivity.connected_on_net(id) {
            if is_copper(&other) && !tracks.contains(&other) {
                tracks.push(other);
            }
        }
    }
    let inspector = replica.scene().inspector(board);
    let shape = |id: &ItemId, item: &BoardItem, layer| {
        let footprint = match inspector.owner(id).and_then(|o| board.item(o)) {
            Some(BoardItem::Footprint(fp)) => Some(fp),
            _ => None,
        };
        // `FlashLayer`: a shape flashed only on a condition is there where the connectivity
        // flashes it; elsewhere it is its hole.
        let conditional = match item {
            BoardItem::Pad(pad) => pad.conditionally_flashed(layer),
            BoardItem::Via(via) => via.conditionally_flashed(layer),
            _ => false,
        };
        let flash = if conditional
            && !connectivity
                .flashing()
                .copper_layers(board, id)
                .contains(layer)
        {
            Flash::Never
        } else {
            Flash::Always
        };
        effective_shape(board, item, footprint.map(|v| &**v), layer, flash)
    };
    // `collide`: the shapes on a layer the two share.
    let collide = |a: &ItemId, b: &ItemId| {
        let (Some(x), Some(y)) = (board.item(a), board.item(b)) else {
            return false;
        };
        let shared = LayerSet(board.layer_set_of(x).0 & board.layer_set_of(y).0);
        shared
            .seq()
            .into_iter()
            .any(|layer| match (shape(a, x, layer), shape(b, y, layer)) {
                (Some(x), Some(y)) => x.collides(&y),
                _ => false,
            })
    };
    let mut shorting = BTreeSet::new();
    let mut pads = BTreeSet::new();
    for track in &tracks {
        let old = net_of(track);
        for other in connectivity.near(track) {
            let other_net = net_of(&other);
            let pad = matches!(board.item(&other), Some(BoardItem::Pad(_)));
            if other_net == net
                || !(pad || is_copper(&other) && other_net != old)
                || !collide(track, &other)
            {
                continue;
            }
            if pad && other_net == old {
                pads.insert(other);
            } else {
                shorting.insert(other_net.to_string());
            }
        }
    }
    let pads: Vec<Value> = pads
        .iter()
        .filter_map(|id| {
            let Some(BoardItem::Pad(pad)) = board.item(id) else {
                return None;
            };
            let reference = match inspector.owner(id).and_then(|o| board.item(o)) {
                Some(BoardItem::Footprint(fp)) => field_text(board, fp, "Reference"),
                _ => String::new(),
            };
            Some(json!({"id": id.to_string(), "reference": reference, "number": pad.number}))
        })
        .collect();
    let connected: Vec<String> = tracks
        .iter()
        .filter(|id| !given.contains(id))
        .map(ToString::to_string)
        .collect();
    Ok(json!({"connected": connected, "shorting": shorting, "pads": pads}))
}

/// `{items, length_mm}` for the items of `ids` the board still has.
pub fn connection_summary(replica: &Replica, ids: &str) -> Result<Value, String> {
    let names: Vec<String> =
        serde_json::from_str(ids).map_err(|e| format!("the selection is an array of IDs: {e}"))?;
    let board = replica.board();
    let kept: Vec<ItemId> = names
        .iter()
        .filter_map(|n| resolve(board, n).ok())
        .collect();
    Ok(connection(replica, &kept))
}

/// Selects these items, by UUID or footprint reference (a JSON array of strings).
pub fn set_selection(replica: &mut Replica, ids: &str) -> Result<(), String> {
    let mut emphasis = replica.emphasis().clone();
    emphasis.selected = ids_of(replica.board(), ids)?.into_iter().collect();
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
    high_contrast: Option<HighContrast>,
    #[serde(deserialize_with = "given")]
    active_layer: Option<Option<String>>,
    zone_display: Option<Zones>,
    from_back: Option<bool>,
    ratsnest: Option<RatsnestMode>,
    ratsnest_curved: Option<bool>,
}

/// Changes the view options: `{high_contrast, active_layer, zone_display, from_back, ratsnest,
/// ratsnest_curved}`. A field left out keeps its value; `active_layer: null` goes back to F.Cu.
/// `zone_display` is `filled`, `outline` or `hidden`, and `ratsnest` `all`, `visible` or
/// `none`.
pub fn set_view_options(replica: &mut Replica, json: &str) -> Result<(), String> {
    let v: ViewJson = serde_json::from_str(json).map_err(|e| format!("not view options: {e}"))?;
    let mut view = *replica.view();
    if let Some(mode) = v.high_contrast {
        view.high_contrast = mode;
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
    if let Some(mode) = v.ratsnest {
        view.ratsnest = mode;
    }
    if let Some(curved) = v.ratsnest_curved {
        view.ratsnest_curved = curved;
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
        "ratsnest": match view.ratsnest {
            RatsnestMode::All => "all",
            RatsnestMode::Visible => "visible",
            RatsnestMode::None => "none",
        },
        "ratsnest_curved": view.ratsnest_curved,
    })
}

/// Shows one of KiCad's layer presets: `all`, `front`, `back`, `copper`, `inner_copper`,
/// `no_layers`, `front_assembly` or `back_assembly`.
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
                "no layer preset is called {other:?}; the presets are all, front, back, copper, \
                 inner_copper, no_layers, front_assembly and back_assembly"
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

    #[test]
    fn a_footprint_names_its_fields_and_says_which_are_mandatory() {
        let out = describe(&replica(), "00000000-0000-0000-0000-000000000002", "").unwrap();
        assert_eq!(
            out["fields"],
            json!([
                {"id": "00000000-0000-0000-0000-000000000003", "name": "Reference", "mandatory": true},
                {"id": "00000000-0000-0000-0000-000000000004", "name": "Value", "mandatory": true},
                // The reader adds the mandatory fields a file leaves out.
                {"id": "00000000-0000-0000-0000-000000000006", "name": "Datasheet", "mandatory": true},
                {"id": "00000000-0000-0000-0000-000000000007", "name": "Description", "mandatory": true},
            ])
        );
    }

    #[test]
    fn a_net_class_pattern_matches_whole_net_names_sorted() {
        let board = BOARD.replace(
            r#"(pad "1" smd rect (at 20 0) (size 1 1) (layers "F.Cu" "F.Mask")"#,
            r#"(pad "3" smd rect (at 3 0) (size 1 1) (layers "F.Cu") (net "VCC_IN") (uuid "00000000-0000-0000-0000-000000000009"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net "VCC") (uuid "00000000-0000-0000-0000-000000000008"))
    (pad "4" smd rect (at 4 0) (size 1 1) (layers "F.Cu") (net "AVCC") (uuid "00000000-0000-0000-0000-00000000000a"))
    (pad "1" smd rect (at 20 0) (size 1 1) (layers "F.Cu" "F.Mask")"#,
        );
        let mut r = Replica::new((800.0, 600.0));
        r.load_snapshot(&board, 0, "{}", "{}", "")
            .expect("the board loads");
        assert_eq!(nets_matching_pattern(&r, "VCC*"), ["VCC", "VCC_IN"]);
        assert_eq!(nets_matching_pattern(&r, ".VCC"), ["AVCC"]);
        assert!(nets_matching_pattern(&r, "").is_empty());
    }

    #[test]
    fn component_class_choices_are_the_boards_field_and_sheet_names() {
        let board = BOARD.replace(
            r#"(property "Reference" "R1""#,
            r#"(sheetname "/Power/") (property "MPN" "a" (at 0 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-000000000008"))
    (property "Reference" "R1""#,
        );
        let mut r = Replica::new((800.0, 600.0));
        r.load_snapshot(&board, 0, "{}", "{}", "")
            .expect("the board loads");
        assert_eq!(
            component_class_choices(&r),
            json!({
                "fields": ["Datasheet", "Description", "MPN", "Reference", "Value"],
                "sheets": ["/Power/"],
            })
        );
    }

    fn replica() -> Replica {
        let mut r = Replica::new((800.0, 600.0));
        r.load_snapshot(BOARD, 0, "{}", "{}", "")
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
        let raw = hits(&r, px, py, None).unwrap();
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

    /// Pads, an arc track and a straight track for `computeAnchors`: a rectangle pad with a shape
    /// offset, an oval turned 30 degrees and a circle turned 45.
    const ANCHOR_BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test") (generator_version "8.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (44 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (footprint "Test:X" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000002") (at 50 50)
    (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000003"))
    (property "Value" "X" (at 0 2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-000000000004"))
    (pad "1" smd rect (at 0 0) (size 2 1) (drill (offset 1 0)) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000005"))
    (pad "2" smd oval (at 10 0 30) (size 3 1) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000006"))
    (pad "3" smd circle (at 20 0 45) (size 1 1) (layers "F.Cu" "F.Mask") (uuid "00000000-0000-0000-0000-000000000007"))
  )
  (arc (start 100 50) (mid 102 52) (end 104 50) (width 0.2) (layer "F.Cu") (net 0) (uuid "00000000-0000-0000-0000-000000000008"))
  (segment (start 100 60) (end 104 60) (width 0.2) (layer "F.Cu") (net 0) (uuid "00000000-0000-0000-0000-000000000009"))
)"#;

    /// The anchors of the item with this UUID, in millimetres.
    fn anchors_mm(r: &Replica, uuid: &str) -> Vec<(f64, f64)> {
        let id = resolve(r.board(), uuid).unwrap();
        let item = r.board().item(&id).unwrap();
        anchors(r, &id, item)
            .into_iter()
            .map(|p| {
                (
                    f64::from(p.x) / lf_geom::IU_PER_MM,
                    f64::from(p.y) / lf_geom::IU_PER_MM,
                )
            })
            .collect()
    }

    fn has(anchors: &[(f64, f64)], at: (f64, f64)) -> bool {
        anchors
            .iter()
            .any(|a| (a.0 - at.0).abs() < 2e-6 && (a.1 - at.1).abs() < 2e-6)
    }

    fn anchor_replica() -> Replica {
        let mut r = Replica::new((800.0, 600.0));
        r.load_snapshot(ANCHOR_BOARD, 0, "{}", "{}", "")
            .expect("the board loads");
        r
    }

    /// `handlePadShape`: a rectangle's corners and edge midpoints are around `ShapePos`, so a
    /// shape offset moves them; the centre anchor stays at the pad's position (the hole).
    #[test]
    fn a_pad_outline_snaps_around_its_shape_position() {
        let r = anchor_replica();
        let a = anchors_mm(&r, "00000000-0000-0000-0000-000000000005");
        assert!(has(&a, (50.0, 50.0)), "the pad centre: {a:?}");
        for p in [
            (50.0, 50.5),
            (51.0, 50.5),
            (52.0, 50.5),
            (52.0, 50.0),
            (52.0, 49.5),
            (51.0, 49.5),
            (50.0, 49.5),
        ] {
            assert!(has(&a, p), "{p:?} in {a:?}");
        }
        assert!(!has(&a, (49.0, 50.5)), "a corner about the hole: {a:?}");
        // The rectangle's own centre isn't an anchor in KiCad.
        assert!(!has(&a, (51.0, 50.0)), "{a:?}");
    }

    /// `GetOvalKeyPoints` with `OVAL_CARDINAL_EXTREMES`: a turned oval also snaps where its caps
    /// meet a horizontal or vertical tangent; a circle's quadrants don't turn with the pad.
    #[test]
    fn a_turned_oval_snaps_at_its_caps_extremes() {
        let r = anchor_replica();
        let a = anchors_mm(&r, "00000000-0000-0000-0000-000000000006");
        let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
        // The long axis runs along (cos 30, -sin 30) with Y down; the cap centres are 1 mm out.
        let cap = |k: f64| (60.0 + k * c, 50.0 - k * s);
        let (tip, side) = (cap(1.5), (60.0 - 0.5 * s, 50.0 - 0.5 * c));
        for p in [
            (60.0, 50.0),
            tip,
            cap(-1.5),
            side,
            (cap(1.0).0 + 0.5, cap(1.0).1),
            (cap(1.0).0, cap(1.0).1 - 0.5),
            (cap(-1.0).0 - 0.5, cap(-1.0).1),
            (cap(-1.0).0, cap(-1.0).1 + 0.5),
        ] {
            assert!(has(&a, p), "{p:?} in {a:?}");
        }
        let a = anchors_mm(&r, "00000000-0000-0000-0000-000000000007");
        for p in [
            (70.0, 50.0),
            (70.5, 50.0),
            (69.5, 50.0),
            (70.0, 50.5),
            (70.0, 49.5),
        ] {
            assert!(has(&a, p), "{p:?} in {a:?}");
        }
    }

    /// `GetArcAnchors`: an arc track snaps at its middle too, but not at its centre (an `ORIGIN`
    /// anchor only); a straight track's centre is `ORIGIN` only, so it isn't a snap point.
    #[test]
    fn an_arc_track_snaps_at_its_middle() {
        let r = anchor_replica();
        let a = anchors_mm(&r, "00000000-0000-0000-0000-000000000008");
        assert!(has(&a, (100.0, 50.0)) && has(&a, (104.0, 50.0)), "{a:?}");
        assert!(has(&a, (102.0, 52.0)), "the arc's middle: {a:?}");
        assert!(!has(&a, (102.0, 50.0)), "the arc's centre: {a:?}");
        let a = anchors_mm(&r, "00000000-0000-0000-0000-000000000009");
        assert_eq!(a, vec![(100.0, 60.0), (104.0, 60.0)]);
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

    #[test]
    fn the_ratsnest_options_change_and_are_reported() {
        let mut r = replica();
        let v = view_options(&r);
        assert_eq!(
            (&v["ratsnest"], &v["ratsnest_curved"]),
            (&json!("none"), &json!(false))
        );
        set_view_options(&mut r, r#"{"ratsnest":"visible","ratsnest_curved":true}"#).unwrap();
        assert_eq!(r.view().ratsnest, RatsnestMode::Visible);
        let v = view_options(&r);
        assert_eq!(
            (&v["ratsnest"], &v["ratsnest_curved"]),
            (&json!("visible"), &json!(true))
        );
        // Left out, they keep their values.
        set_view_options(&mut r, r#"{"ratsnest":"all"}"#).unwrap();
        assert_eq!(view_options(&r)["ratsnest"], "all");
        assert_eq!(view_options(&r)["ratsnest_curved"], true);
        assert!(set_view_options(&mut r, r#"{"ratsnest":"some"}"#).is_err());
    }
}
