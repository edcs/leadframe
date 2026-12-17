// Ported from KiCad: pcbnew/tools/pcb_grid_helper.cpp (PCB_GRID_HELPER::computeAnchors: a pad snaps by its centre, a via by its centre, a track and an arc by its ends, a footprint by its origin; BestSnapAnchor: the nearest anchor within the snap radius), pcbnew/pcb_selection_tool.cpp (selectPoint: the items under the cursor, through lf_inspect's hit test) @ 2608f6001b
// Deliberate differences: the snap anchors are the item anchors `lf_inspect::measure` lists and a track's and an arc's two ends; KiCad's outline anchors (pad corners and edge midpoints, shape corners, hole key points) and its grid and construction-geometry snaps aren't ported, and neither is its filter by selection or high contrast. A hit is found within two pixels of an item, a margin that is Leadframe's own: KiCad scales its selection tolerance with the zoom through a setting. A hit's label is Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the viewer answers about the board under it: the items under a pixel, an item's
//! description, `find`, the nets, a measurement, and the board point a pixel is at, with and
//! without snapping. They are the server's answers from the same query core, in the same JSON
//! shapes: `describe` carries what `get_item` does, less the board file text.

use lf_board::{Board, BoardItem, ItemId, Kiid, PcbLayerId};
use lf_geom::Vector2I;
use lf_inspect::{
    Frame, GeometryOptions, HitOptions, MeasureError, MeasureTarget, PointMm, Query, QueryError,
    ResolvedFrame, item_net, item_properties, kind_name, net_list_with,
};
use lf_render::{Emphasis, LayerPreset, ViewOptions, ZoneDisplay};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::replica::{Replica, field_text};

/// How far from an item, in pixels, a point still hits it.
const HIT_TOLERANCE_PX: f64 = 2.0;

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
fn resolve(board: &Board, id: &str) -> Result<ItemId, String> {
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

/// The options the hit test runs with: the layers shown, the active layer, and `tolerance_px`.
fn hit_options(replica: &Replica, tolerance_px: f64) -> HitOptions {
    HitOptions {
        visible: replica.mask().layers.seq().into_iter().collect(),
        active_layer: replica.view().active(),
        tolerance_iu: (tolerance_px * replica.view_camera().iu_per_px).ceil() as i32,
    }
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
    let opts = hit_options(replica, HIT_TOLERANCE_PX);
    let list: Vec<Value> = replica
        .scene()
        .inspector(board)
        .hits(board, at, &opts)
        .into_iter()
        .filter_map(|hit| {
            let item = board.item(&hit.id)?;
            Some(json!({
                "id": hit.id.to_string(),
                "kind": kind_name(item),
                "label": label(replica, &hit.id, item),
            }))
        })
        .collect();
    Ok(Value::Array(list))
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

/// `list_nets`: the nets with their classes, or the one net called `filter` with its pads.
pub fn nets(replica: &Replica, filter: Option<&str>) -> Result<Value, String> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    let list = net_list_with(board, |n| inspector.net_classes(n), filter);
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

/// The points an item snaps to: its anchor, and a track's or an arc's two ends.
fn anchors(replica: &Replica, id: &ItemId, item: &BoardItem) -> Vec<Vector2I> {
    let board = replica.board();
    let mut points: Vec<Vector2I> = replica
        .scene()
        .inspector(board)
        .anchor(board, id)
        .into_iter()
        .collect();
    match item {
        BoardItem::Track(t) => points.extend([t.start, t.end]),
        BoardItem::Arc(a) => points.extend([a.track.start, a.track.end]),
        _ => {}
    }
    points
}

/// `{x, y, id}` in page millimetres: the item anchor nearest a canvas pixel within `radius_px`
/// of it, or `None` when there is none.
pub fn snap(replica: &Replica, px: f64, py: f64, radius_px: f64) -> Result<Option<Value>, String> {
    if !radius_px.is_finite() || radius_px < 0.0 {
        return Err("the snap radius must be a length of zero or more pixels".into());
    }
    let board = replica.board();
    let at = board_point(replica, px, py)?;
    let iu_per_px = replica.view_camera().iu_per_px;
    let reach = radius_px * iu_per_px;
    let opts = hit_options(replica, radius_px);
    let mut best: Option<(f64, Vector2I, ItemId)> = None;
    for hit in replica.scene().inspector(board).hits(board, at, &opts) {
        let Some(item) = board.item(&hit.id) else {
            continue;
        };
        for p in anchors(replica, &hit.id, item) {
            let d = (f64::from(p.x) - f64::from(at.x)).hypot(f64::from(p.y) - f64::from(at.y));
            if d <= reach && best.is_none_or(|(b, ..)| d < b) {
                best = Some((d, p, hit.id));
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

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Zones {
    #[default]
    Filled,
    Outline,
    Hidden,
}

/// The view options as JSON gives them; what it leaves out is the default.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ViewJson {
    high_contrast: bool,
    active_layer: Option<String>,
    zone_display: Zones,
    from_back: bool,
}

/// Sets the view options: `{high_contrast, active_layer, zone_display, from_back}`, each left
/// out for its default (`zone_display` is `filled`, `outline` or `hidden`).
pub fn set_view_options(replica: &mut Replica, json: &str) -> Result<(), String> {
    let v: ViewJson = serde_json::from_str(json).map_err(|e| format!("not view options: {e}"))?;
    let active_layer = match &v.active_layer {
        Some(name) => Some(layer_named(replica.board(), name)?),
        None => None,
    };
    replica.set_view(ViewOptions {
        high_contrast: v.high_contrast,
        active_layer,
        zone_display: match v.zone_display {
            Zones::Filled => ZoneDisplay::Filled,
            Zones::Outline => ZoneDisplay::Outline,
            Zones::Hidden => ZoneDisplay::Hidden,
        },
        from_back: v.from_back,
    });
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

/// Shows one of KiCad's layer presets: `all`, `front`, `back`, `copper` or `inner_copper`.
pub fn apply_preset(replica: &mut Replica, name: &str) -> Result<(), String> {
    let preset = match name {
        "all" => LayerPreset::All,
        "front" => LayerPreset::Front,
        "back" => LayerPreset::Back,
        "copper" => LayerPreset::Copper,
        "inner_copper" => LayerPreset::InnerCopper,
        other => {
            return Err(format!(
                "no layer preset is called {other:?}; the presets are all, front, back, copper and inner_copper"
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
