// Ported from KiCad: none (Leadframe's `find`, filters over the board model that KiCad's Find dialog and selection filter only partly cover)
// Deliberate differences: the `nets` filter matches every item that carries a net, copper shapes (`PCB_SHAPE`, a `BOARD_CONNECTED_ITEM`) included, beside the pads, tracks, arcs, vias and zones the interface names. A footprint touches an area by its hull. `text` matches the stored text, before text variables are expanded.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding items: by kind, layer, net, footprint, text and area, combined with AND, in the order
//! KiCad's collector visits the board, up to a limit.

use std::collections::HashSet;
use std::fmt;

use lf_board::{Board, BoardItem, FieldId, ItemId, Kiid, LayerSet, PcbLayerId};
use lf_geom::{IU_PER_MM, Vector2I};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::{BoxMm, FrameError, PointMm, ResolvedFrame};
use crate::hit::P;
use crate::index::{Bbox, Inspector, bbox_contains, bbox_union, max_error};

/// `find`'s default `limit`.
pub const DEFAULT_LIMIT: usize = 500;
/// The largest `limit` `find` takes.
pub const MAX_LIMIT: usize = 10_000;

/// Every item kind, as `kind` names it.
pub const KINDS: [&str; 21] = [
    "footprint",
    "pad",
    "track",
    "arc",
    "via",
    "shape",
    "text",
    "field",
    "text_box",
    "zone",
    "point",
    "target",
    "group",
    "generator",
    "constraint",
    "drill_chart",
    "drill_map",
    "barcode",
    "reference_image",
    "table",
    "dimension",
];

/// An item's kind, as results name it.
pub fn kind_name(item: &BoardItem) -> &'static str {
    match item {
        BoardItem::Footprint(_) => "footprint",
        BoardItem::Pad(_) => "pad",
        BoardItem::Track(_) => "track",
        BoardItem::Arc(_) => "arc",
        BoardItem::Via(_) => "via",
        BoardItem::Shape(_) => "shape",
        BoardItem::Text(_) => "text",
        BoardItem::Field(_) => "field",
        BoardItem::TextBox(_) => "text_box",
        BoardItem::Zone(_) => "zone",
        BoardItem::Point(_) => "point",
        BoardItem::Target(_) => "target",
        BoardItem::Group(_) => "group",
        BoardItem::Generator(_) => "generator",
        BoardItem::Constraint(_) => "constraint",
        BoardItem::DrillChart(_) => "drill_chart",
        BoardItem::DrillMap(_) => "drill_map",
        BoardItem::Barcode(_) => "barcode",
        BoardItem::ReferenceImage(_) => "reference_image",
        BoardItem::Table(_) => "table",
        BoardItem::Dimension(_) => "dimension",
    }
}

/// A region of the board, in the caller's frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Area {
    /// `{x_min, y_min, x_max, y_max}`.
    Rect(BoxMm),
    /// `{center, radius}`, the radius in millimetres.
    Circle { center: PointMm, radius: f64 },
}

/// What to find. Every filter that is given must match; one left out matches everything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Query {
    /// Item kinds, as results name them (`footprint`, `pad`, `track`, ...).
    pub kinds: Option<Vec<String>>,
    /// Layer names (`F.Cu`, `B.SilkS`, ...): items on any of them.
    pub layers: Option<Vec<String>>,
    /// Exact net names: items that carry one of these nets. `""` is the empty net name, which
    /// only items on a net named `""` carry; an item with no net never matches.
    pub nets: Option<Vec<String>>,
    /// A footprint's reference or UUID: that footprint's children.
    pub footprint: Option<String>,
    /// Text that a reference, value, other field, or free text contains, ignoring case.
    pub text: Option<String>,
    /// Items whose shape touches this area, in the caller's frame.
    pub area: Option<Area>,
    /// The most items to return: 500 when left out, at most 10000.
    pub limit: Option<usize>,
}

/// What `find` found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Found {
    pub items: Vec<FoundItem>,
    /// More items matched than the limit let through.
    pub truncated: bool,
}

/// One item `find` found, in the caller's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FoundItem {
    pub id: String,
    pub kind: String,
    /// The footprint the item belongs to, if it belongs to one.
    pub owner: Option<String>,
    /// The layers it is on.
    pub layers: Vec<String>,
    /// Its net, for an item that carries one.
    pub net: Option<String>,
    /// Its position (`GetPosition`). An item with no position of its own, such as a
    /// constraint, has none.
    pub position_mm: Option<PointMm>,
    /// Its bounding box. An item with no shape has none.
    pub bbox_mm: Option<BoxMm>,
}

/// A query `find` can't run.
#[derive(Debug, Clone, PartialEq)]
pub enum QueryError {
    /// `limit` is over [`MAX_LIMIT`].
    LimitTooLarge(usize),
    /// A kind that no item has.
    UnknownKind(String),
    /// A layer name that names no layer.
    UnknownLayer(String),
    /// The area has a point with no place on the board.
    Area(FrameError),
    /// The circle's radius is negative or not a number.
    BadRadius(f64),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            QueryError::LimitTooLarge(n) => write!(f, "limit {n} is over the most, {MAX_LIMIT}"),
            QueryError::UnknownKind(k) => write!(f, "no item kind is called {k:?}"),
            QueryError::UnknownLayer(l) => write!(f, "no layer is called {l:?}"),
            QueryError::Area(e) => write!(f, "the area: {e}"),
            QueryError::BadRadius(r) => write!(f, "the area's radius, {r}, isn't a length"),
        }
    }
}

impl std::error::Error for QueryError {}

/// The area in board units: a box, or a circle and the box around it.
enum BoardArea {
    Rect(Bbox),
    Circle { center: P, radius: f64, bbox: Bbox },
}

impl Inspector {
    /// The items that match every filter in `q`, in the order KiCad's collector visits the
    /// board, with positions and boxes in `frame`.
    pub fn find(
        &self,
        board: &Board,
        q: &Query,
        frame: &ResolvedFrame,
    ) -> Result<Found, QueryError> {
        let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
        if limit > MAX_LIMIT {
            return Err(QueryError::LimitTooLarge(limit));
        }
        let kinds: Option<HashSet<&str>> = match &q.kinds {
            Some(kinds) => {
                let mut set = HashSet::new();
                for k in kinds {
                    match KINDS.iter().find(|known| **known == k.as_str()) {
                        Some(known) => set.insert(*known),
                        None => return Err(QueryError::UnknownKind(k.clone())),
                    };
                }
                Some(set)
            }
            None => None,
        };
        let layers: Option<LayerSet> = match &q.layers {
            Some(names) => {
                let mut set = LayerSet::new();
                for name in names {
                    match PcbLayerId::from_name(name) {
                        Some(layer) => set.set(layer),
                        None => return Err(QueryError::UnknownLayer(name.clone())),
                    }
                }
                Some(set)
            }
            None => None,
        };
        let nets: Option<HashSet<&str>> = q
            .nets
            .as_ref()
            .map(|nets| nets.iter().map(String::as_str).collect());
        let footprints: Option<HashSet<ItemId>> =
            q.footprint.as_ref().map(|f| footprints_named(board, f));
        let text = q.text.as_ref().map(|t| t.to_lowercase());
        let area = match &q.area {
            Some(area) => Some(board_area(area, frame)?),
            None => None,
        };

        let candidates: Vec<ItemId>;
        let order: &[ItemId] = match &area {
            Some(BoardArea::Rect(b)) | Some(BoardArea::Circle { bbox: b, .. }) => {
                candidates = self.candidates(b);
                &candidates
            }
            None => self.visit_order(),
        };

        let mut found = Found {
            items: Vec::new(),
            truncated: false,
        };
        for id in order {
            let Some(entry) = self.entry(id) else {
                continue;
            };
            if kinds.as_ref().is_some_and(|k| !k.contains(entry.kind)) {
                continue;
            }
            if let Some(nets) = &nets
                && !entry.net.as_deref().is_some_and(|n| nets.contains(n))
            {
                continue;
            }
            if let Some(layers) = &layers {
                // A group's layers are its members', which may have changed since.
                let on = match entry.kind {
                    "group" | "generator" => board.item_layer_set(id),
                    _ => entry.layers,
                };
                if on.0 & layers.0 == 0 {
                    continue;
                }
            }
            if let Some(fps) = &footprints
                && !self.owner(id).is_some_and(|o| fps.contains(o))
            {
                continue;
            }
            if text.is_some() && !TEXT_KINDS.contains(&entry.kind) {
                continue;
            }
            let Some(item) = board.item(id) else {
                continue;
            };
            if let Some(text) = &text
                && !has_text(board, item, text)
            {
                continue;
            }
            if let Some(area) = &area
                && !self.touches(board, id, area)
            {
                continue;
            }
            if found.items.len() == limit {
                found.truncated = true;
                break;
            }
            found.items.push(self.found_item(board, id, item, frame));
        }
        Ok(found)
    }

    /// Whether an item's shape touches the area.
    fn touches(&self, board: &Board, id: &ItemId, area: &BoardArea) -> bool {
        // A shape whose box lies inside the area touches it.
        if let Some(b) = self.entry(id).and_then(|e| e.reach) {
            let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])];
            let inside = match area {
                BoardArea::Rect(r) => corners.iter().all(|c| bbox_contains(r, *c)),
                BoardArea::Circle { center, radius, .. } => corners
                    .iter()
                    .all(|c| (c.0 - center.0).hypot(c.1 - center.1) <= *radius),
            };
            if inside {
                return true;
            }
        }
        let prims = self.prims(board, id);
        match area {
            BoardArea::Rect(b) => prims.iter().any(|p| p.touches_box(b, max_error(board))),
            BoardArea::Circle { center, radius, .. } => {
                prims.iter().any(|p| p.distance(*center) <= *radius)
            }
        }
    }

    fn found_item(
        &self,
        board: &Board,
        id: &ItemId,
        item: &BoardItem,
        frame: &ResolvedFrame,
    ) -> FoundItem {
        let bbox = match item {
            BoardItem::Group(_) | BoardItem::Generator(_) => {
                Board::member_uuids(item).iter().fold(None, |b, member| {
                    bbox_union(b, self.entry(member).and_then(|e| e.bbox))
                })
            }
            _ => self.entry(id).and_then(|e| e.bbox),
        };
        let position = self.position(board, id, item).or_else(|| {
            bbox.map(|b| {
                Vector2I::new(
                    ((b[0] + b[2]) / 2.0).round() as i32,
                    ((b[1] + b[3]) / 2.0).round() as i32,
                )
            })
        });
        FoundItem {
            id: id.to_string(),
            kind: kind_name(item).to_string(),
            owner: self.owner(id).map(ItemId::to_string),
            layers: board
                .item_layer_set(id)
                .seq()
                .into_iter()
                .map(PcbLayerId::name)
                .collect(),
            net: item_net(item).map(str::to_string),
            position_mm: position.map(|p| frame.to_frame(p)),
            bbox_mm: bbox.map(|b| {
                let a = frame.to_frame_f64(b[0], b[1]);
                let c = frame.to_frame_f64(b[2], b[3]);
                BoxMm {
                    x_min: a.x.min(c.x),
                    y_min: a.y.min(c.y),
                    x_max: a.x.max(c.x),
                    y_max: a.y.max(c.y),
                }
            }),
        }
    }

    /// `GetPosition()`, in board units. Groups and generators (the centre of their box) and
    /// constraints have none here.
    fn position(&self, board: &Board, id: &ItemId, item: &BoardItem) -> Option<Vector2I> {
        let fp = self.owner(id).and_then(|o| match board.item(o) {
            Some(BoardItem::Footprint(fp)) => Some(&**fp),
            _ => None,
        });
        let t = fp.map(|f| &f.transform);
        let place = |p: Vector2I| t.map_or(p, |t| t.apply(p));
        Some(match item {
            BoardItem::Footprint(fp) => fp.position(),
            BoardItem::Pad(pad) => pad.position(t),
            BoardItem::Track(track) => track.start,
            // `PCB_ARC::GetPosition`: its centre.
            BoardItem::Arc(arc) => {
                lf_geom::arc::calc_arc_center(arc.track.start, arc.mid, arc.track.end)
            }
            BoardItem::Via(via) => via.position,
            BoardItem::Shape(shape) => place(shape_position(shape)),
            BoardItem::TextBox(tb) => place(shape_position(&tb.shape)),
            BoardItem::Text(text) => t.map_or(text.text.pos, |t| text.fp_text_pos(t)),
            BoardItem::Field(field) => t.map_or(field.text.text.pos, |t| field.text.fp_text_pos(t)),
            // `ZONE::GetPosition`: its first corner.
            BoardItem::Zone(zone) => place(
                zone.outline
                    .polys
                    .first()
                    .and_then(|p| p.first())
                    .and_then(|c| c.points.first().copied())
                    .unwrap_or_default(),
            ),
            BoardItem::Point(point) => point.position(t),
            BoardItem::Target(target) => target.pos,
            BoardItem::Barcode(barcode) => barcode.position(t),
            BoardItem::ReferenceImage(image) => image.pos,
            BoardItem::Dimension(dim) => dim.board_start(t),
            // `PCB_TABLE::GetPosition`: its first cell's.
            BoardItem::Table(table) => place(
                table
                    .cells
                    .first()
                    .map(|c| shape_position(&c.text_box.shape))
                    .unwrap_or_default(),
            ),
            BoardItem::DrillChart(chart) => place(
                chart
                    .table
                    .cells
                    .first()
                    .map(|c| shape_position(&c.text_box.shape))
                    .unwrap_or_default(),
            ),
            BoardItem::Group(_)
            | BoardItem::Generator(_)
            | BoardItem::Constraint(_)
            | BoardItem::DrillMap(_) => return None,
        })
    }
}

/// `EDA_SHAPE::getPosition`, in the shape's own frame.
fn shape_position(shape: &lf_board::Shape) -> Vector2I {
    use lf_board::ShapeKind;
    match shape.kind {
        ShapeKind::Arc => lf_geom::arc::calc_arc_center(shape.start, shape.arc_mid, shape.end),
        ShapeKind::Ellipse | ShapeKind::EllipseArc => shape.ellipse.center,
        ShapeKind::Poly => shape
            .poly
            .polys
            .first()
            .and_then(|p| p.first())
            .and_then(|c| c.points.first().copied())
            .unwrap_or_default(),
        _ => shape.start,
    }
}

/// The net an item carries, if it carries one: a pad, track, arc, via, zone or copper shape.
pub(crate) fn item_net(item: &BoardItem) -> Option<&str> {
    match item {
        BoardItem::Pad(pad) => pad.net.as_deref(),
        BoardItem::Track(track) => track.net.as_deref(),
        BoardItem::Arc(arc) => arc.track.net.as_deref(),
        BoardItem::Via(via) => via.net.as_deref(),
        BoardItem::Zone(zone) => zone.net.as_deref(),
        BoardItem::Shape(shape) => shape.net.as_deref(),
        _ => None,
    }
}

/// The kinds that have text `has_text` reads.
const TEXT_KINDS: [&str; 8] = [
    "footprint",
    "field",
    "text",
    "text_box",
    "dimension",
    "barcode",
    "table",
    "drill_chart",
];

/// Whether an item's text contains `needle` (already lower case), ignoring case. A footprint
/// has the text of its fields.
fn has_text(board: &Board, item: &BoardItem, needle: &str) -> bool {
    let contains = |s: &str| s.to_lowercase().contains(needle);
    match item {
        BoardItem::Footprint(fp) => fp.fields.iter().any(|id| match board.item(id) {
            Some(BoardItem::Field(field)) => contains(&field.text.text.text),
            _ => false,
        }),
        BoardItem::Field(field) => contains(&field.text.text.text),
        BoardItem::Text(text) => contains(&text.text.text),
        BoardItem::TextBox(tb) => contains(&tb.text.text),
        BoardItem::Dimension(dim) => contains(&dim.text.text.text),
        BoardItem::Barcode(barcode) => contains(&barcode.text),
        BoardItem::Table(table) => table.cells.iter().any(|c| contains(&c.text_box.text.text)),
        BoardItem::DrillChart(chart) => chart
            .table
            .cells
            .iter()
            .any(|c| contains(&c.text_box.text.text)),
        _ => false,
    }
}

/// The footprints a reference or UUID names: the one keyed or filed under the UUID, or every
/// footprint with that reference.
fn footprints_named(board: &Board, name: &str) -> HashSet<ItemId> {
    let mut found = HashSet::new();
    if let Some(uuid) = Kiid::parse(name)
        && let Some(id) = board
            .resolve_uuid(&uuid)
            .or(board.item(&uuid).map(|_| uuid))
        && matches!(board.item(&id), Some(BoardItem::Footprint(_)))
    {
        found.insert(id);
        return found;
    }
    for (id, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            let reference = fp.fields.iter().find_map(|f| match board.item(f) {
                Some(BoardItem::Field(field)) if field.id == FieldId::Reference => {
                    Some(field.text.text.text.as_str())
                }
                _ => None,
            });
            if reference == Some(name) {
                found.insert(*id);
            }
        }
    }
    found
}

/// The area in board units.
fn board_area(area: &Area, frame: &ResolvedFrame) -> Result<BoardArea, QueryError> {
    let point = |p: PointMm| -> Result<P, QueryError> {
        let v = frame.from_frame(p).map_err(QueryError::Area)?;
        Ok((f64::from(v.x), f64::from(v.y)))
    };
    match area {
        Area::Rect(b) => {
            let a = point(PointMm {
                x: b.x_min,
                y: b.y_min,
            })?;
            let c = point(PointMm {
                x: b.x_max,
                y: b.y_max,
            })?;
            Ok(BoardArea::Rect([
                a.0.min(c.0),
                a.1.min(c.1),
                a.0.max(c.0),
                a.1.max(c.1),
            ]))
        }
        Area::Circle { center, radius } => {
            if !radius.is_finite() || *radius < 0.0 {
                return Err(QueryError::BadRadius(*radius));
            }
            let center = point(*center)?;
            let radius = radius * IU_PER_MM;
            Ok(BoardArea::Circle {
                center,
                radius,
                bbox: [
                    center.0 - radius,
                    center.1 - radius,
                    center.0 + radius,
                    center.1 + radius,
                ],
            })
        }
    }
}
