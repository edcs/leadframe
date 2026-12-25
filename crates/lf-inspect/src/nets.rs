// Ported from KiCad: none (Leadframe's net list for the public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board's nets: each net's classes, how many pads, tracks and vias carry it and how many
//! of its connections are missing. Also the missing connections themselves, and what an item is
//! joined to through copper, both from the connectivity engine.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use lf_board::css_color::css;
use lf_board::net_settings::{CompiledNetSettings, NetSettings};
use lf_board::{Board, BoardItem, FieldId, Footprint, ItemId, PcbLayerId};
use lf_connectivity::{ConnectedOptions, Connectivity, End, Unconnected};
use lf_geom::IU_PER_MM;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::{Frame, PointMm, ResolvedFrame};
use crate::index::Inspector;
use crate::query::{DEFAULT_LIMIT, MAX_LIMIT, kind_name};

/// One net.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetInfo {
    pub name: String,
    /// The net's classes, as the project assigns or matches them, highest priority first
    /// (the first wins a value), `Default` last when it fills a value none of them sets;
    /// `["Default"]` when none applies.
    pub classes: Vec<String>,
    /// The net's own colour, as CSS (`rgb(r, g, b)` or `rgba(r, g, b, a)`); `null` for none.
    pub color: Option<String>,
    /// The colour its classes give it, as CSS; `null` when none does.
    pub class_color: Option<String>,
    /// How many pads carry the net.
    pub pads: usize,
    /// How many tracks carry it, arc tracks included.
    pub tracks: usize,
    /// How many vias carry it.
    pub vias: usize,
    /// How many of its connections are missing: the lines KiCad's ratsnest draws for it.
    pub unconnected: usize,
    /// Each pad on the net as `REF.PAD`, such as `U3.2`, sorted. Only when one net was asked
    /// for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_refs: Option<Vec<String>>,
}

/// The result of `list_nets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetList {
    /// The nets, sorted by name. The unnamed net (no connection) isn't listed.
    pub nets: Vec<NetInfo>,
}

#[derive(Default)]
struct Counts {
    pads: usize,
    tracks: usize,
    vias: usize,
    pad_refs: Vec<String>,
}

/// The board's nets with the classes `nets` gives them, or only the net named `net`, with its
/// pads listed. A `net` the board doesn't have gives an empty list. The missing connections
/// come from an engine built here.
pub fn net_list(board: &Board, nets: &NetSettings, net: Option<&str>) -> NetList {
    let compiled = CompiledNetSettings::new(nets.clone());
    let connectivity = Connectivity::build(board);
    net_list_with(board, &connectivity, &compiled, net, None)
}

/// [`net_list`], with the missing connections `connectivity` has, each net's classes and colours
/// from `classes`, and optionally only the nets whose names contain `contains`, ignoring case (a net
/// search). `net` and `contains` both given must both hold.
pub fn net_list_with(
    board: &Board,
    connectivity: &Connectivity,
    classes: &CompiledNetSettings,
    net: Option<&str>,
    contains: Option<&str>,
) -> NetList {
    let needle = contains.map(str::to_lowercase);
    let wanted = |name: &str| {
        !name.is_empty()
            && net.is_none_or(|n| n == name)
            && needle
                .as_deref()
                .is_none_or(|n| name.to_lowercase().contains(n))
    };
    let mut counts: BTreeMap<&str, Counts> = BTreeMap::new();
    for info in &board.nets {
        if wanted(&info.name) {
            counts.entry(&info.name).or_default();
        }
    }
    for (_, item) in board.items() {
        let (name, slot): (Option<&str>, fn(&mut Counts)) = match item {
            BoardItem::Track(track) => (track.net.as_deref(), |c| c.tracks += 1),
            BoardItem::Arc(arc) => (arc.track.net.as_deref(), |c| c.tracks += 1),
            BoardItem::Via(via) => (via.net.as_deref(), |c| c.vias += 1),
            _ => continue,
        };
        if let Some(name) = name.filter(|n| wanted(n)) {
            slot(counts.entry(name).or_default());
        }
    }
    // Pads through their footprints, for the reference.
    for (_, item) in board.items() {
        let BoardItem::Footprint(fp) = item else {
            continue;
        };
        let reference = reference(board, fp);
        for pad_id in &fp.pads {
            let Some(BoardItem::Pad(pad)) = board.item(pad_id) else {
                continue;
            };
            if let Some(name) = pad.net.as_deref().filter(|n| wanted(n)) {
                let c = counts.entry(name).or_default();
                c.pads += 1;
                if net.is_some() {
                    c.pad_refs.push(format!("{reference}.{}", pad.number));
                }
            }
        }
    }
    let nets = counts
        .into_iter()
        .map(|(name, mut c)| {
            let class = classes.effective_class(name);
            NetInfo {
                name: name.to_string(),
                color: classes.net_color(name).map(css),
                class_color: class.pcb_color().map(css),
                classes: class.constituents,
                pads: c.pads,
                tracks: c.tracks,
                vias: c.vias,
                unconnected: connectivity.unconnected_on(name).len(),
                pad_refs: net.is_some().then(|| {
                    c.pad_refs.sort();
                    c.pad_refs
                }),
            }
        })
        .collect();
    NetList { nets }
}

/// A footprint's reference designator; empty when it has none.
fn reference<'b>(board: &'b Board, fp: &Footprint) -> &'b str {
    fp.fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.id == FieldId::Reference => {
                Some(field.text.text.text.as_str())
            }
            _ => None,
        })
        .unwrap_or("")
}

/// One end of a missing connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UnconnectedEnd {
    /// The item's UUID.
    pub id: String,
    /// The item's kind, as `find_items` names it: `pad`, `track`, `arc`, `via`, `shape` or
    /// `zone`.
    pub kind: String,
    /// For a pad, `REF.PAD`, such as `U3.2`; null for anything else.
    pub r#ref: Option<String>,
    /// Where the line ends: a pad's or via's centre, a track's end, or a point on the edge of a
    /// zone's fill.
    pub position_mm: PointMm,
    /// The layers the item is on, as `find_items` gives them.
    pub layers: Vec<String>,
}

/// A missing connection: a line of KiCad's ratsnest, between two parts of one net that copper
/// doesn't join yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UnconnectedItem {
    pub net: String,
    pub from: UnconnectedEnd,
    pub to: UnconnectedEnd,
    /// The straight distance between the two ends, in millimetres.
    pub length_mm: f64,
}

/// The result of `list_unconnected`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UnconnectedList {
    /// The board's revision the connections are missing in.
    pub revision: u64,
    /// The frame the positions are in.
    pub frame: Frame,
    /// How many missing connections the filters let through, `limit` aside.
    pub total: usize,
    /// More matched than `limit` let through.
    pub truncated: bool,
    /// In net-name order, then shortest first.
    pub items: Vec<UnconnectedItem>,
}

/// An item that copper joins to the one asked about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectedItem {
    /// The item's UUID.
    pub id: String,
    /// The item's kind, as `find_items` names it.
    pub kind: String,
    /// For a pad, `REF.PAD`, such as `U3.2`; null for anything else.
    pub r#ref: Option<String>,
    /// Its net, which can differ from the net of the item asked about.
    pub net: Option<String>,
    /// The layers the item is on, as `find_items` gives them.
    pub layers: Vec<String>,
}

/// The result of `list_connected`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectedList {
    /// The board's revision the items were found in.
    pub revision: u64,
    /// The UUID of the item asked about.
    pub id: String,
    /// How many items are joined to it, `limit` aside.
    pub total: usize,
    /// More were joined than `limit` let through.
    pub truncated: bool,
    /// In the order of KiCad's connectivity engine: zones, then tracks, arcs and vias, then
    /// pads, then copper shapes.
    pub items: Vec<ConnectedItem>,
}

/// Why `list_unconnected` or `list_connected` can't answer.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionError {
    /// `limit` is over [`MAX_LIMIT`].
    LimitTooLarge(usize),
    /// The board has no net with this name.
    UnknownNet(String),
    /// Nothing has this ID, or no footprint has the reference, or it has no such pad.
    UnknownItem(String),
    /// Several footprints have the reference of a `REF.PAD`.
    AmbiguousRef(String, Vec<ItemId>),
    /// Several pads of the footprint have the number of a `REF.PAD`.
    SharedPadNumber(String, Vec<ItemId>),
    /// An item that copper can't join: not a pad, track, arc, via, copper shape or zone.
    NotCopper(String, &'static str),
}

fn ids(ids: &[ItemId]) -> String {
    ids.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ConnectionError::LimitTooLarge(n) => {
                write!(f, "limit {n} is over the most, {MAX_LIMIT}")
            }
            ConnectionError::UnknownNet(n) => write!(f, "no net is called {n:?}"),
            ConnectionError::UnknownItem(id) => write!(f, "no item is {id:?}"),
            ConnectionError::AmbiguousRef(r, many) => write!(
                f,
                "{} footprints have the reference {r:?}; use a UUID: {}",
                many.len(),
                ids(many)
            ),
            ConnectionError::SharedPadNumber(r, many) => {
                write!(f, "{} pads are {r}; use a UUID: {}", many.len(), ids(many))
            }
            ConnectionError::NotCopper(id, kind) => write!(
                f,
                "{id} is a {kind}; give a pad, track, arc, via, copper shape or zone"
            ),
        }
    }
}

impl std::error::Error for ConnectionError {}

fn limit_of(limit: Option<usize>) -> Result<usize, ConnectionError> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    if limit > MAX_LIMIT {
        return Err(ConnectionError::LimitTooLarge(limit));
    }
    Ok(limit)
}

/// `REF.PAD` for a pad, from its footprint, and `None` for anything else.
fn pad_ref(board: &Board, inspector: &Inspector, id: &ItemId, item: &BoardItem) -> Option<String> {
    let BoardItem::Pad(pad) = item else {
        return None;
    };
    let reference = match inspector.owner(id).and_then(|o| board.item(o)) {
        Some(BoardItem::Footprint(fp)) => reference(board, fp),
        _ => "",
    };
    Some(format!("{reference}.{}", pad.number))
}

fn layer_names(board: &Board, id: &ItemId) -> Vec<String> {
    board
        .item_layer_set(id)
        .seq()
        .into_iter()
        .map(PcbLayerId::name)
        .collect()
}

/// The missing connections of the board, or of the net `net`, in net-name order and then
/// shortest first. `pads` keeps those with an end on one of them. A net the board lacks is
/// [`ConnectionError::UnknownNet`].
pub fn missing_connections<'c>(
    board: &Board,
    connectivity: &'c Connectivity,
    net: Option<&str>,
    pads: Option<&HashSet<ItemId>>,
) -> Result<Vec<&'c Unconnected>, ConnectionError> {
    let lines: Vec<&Unconnected> = match net {
        Some(name) => {
            if name.is_empty() || !board.nets.iter().any(|n| n.name == name) {
                return Err(ConnectionError::UnknownNet(name.to_string()));
            }
            connectivity.unconnected_on(name).iter().collect()
        }
        None => connectivity.unconnected().collect(),
    };
    let mut lines: Vec<&Unconnected> = lines
        .into_iter()
        .filter(|line| pads.is_none_or(|p| p.contains(&line.from.id) || p.contains(&line.to.id)))
        .collect();
    // Stable, so lines of one net and length keep the engine's order.
    lines.sort_by(|a, b| {
        let name = |line: &Unconnected| connectivity.net_name(line.net);
        name(a)
            .cmp(name(b))
            .then_with(|| a.length().cmp(&b.length()))
    });
    Ok(lines)
}

/// A missing connection as results give it, with positions in `frame`.
pub fn unconnected_item(
    board: &Board,
    connectivity: &Connectivity,
    inspector: &Inspector,
    line: &Unconnected,
    frame: &ResolvedFrame,
) -> UnconnectedItem {
    let end = |end: &End| {
        let item = board.item(&end.id);
        UnconnectedEnd {
            id: end.id.to_string(),
            kind: item.map_or("item", kind_name).to_string(),
            r#ref: item.and_then(|item| pad_ref(board, inspector, &end.id, item)),
            position_mm: frame.to_frame(end.pos),
            layers: layer_names(board, &end.id),
        }
    };
    UnconnectedItem {
        net: connectivity.net_name(line.net).to_string(),
        from: end(&line.from),
        to: end(&line.to),
        length_mm: line.length() as f64 / IU_PER_MM,
    }
}

/// `list_unconnected`: the missing connections that [`missing_connections`] gives, at most
/// `limit` of them (500 when left out), at `revision`, with positions in `frame`, which the
/// result echoes as `given`.
#[allow(clippy::too_many_arguments)]
pub fn unconnected_list(
    board: &Board,
    connectivity: &Connectivity,
    inspector: &Inspector,
    net: Option<&str>,
    pads: Option<&HashSet<ItemId>>,
    limit: Option<usize>,
    revision: u64,
    (given, frame): (Frame, &ResolvedFrame),
) -> Result<UnconnectedList, ConnectionError> {
    let limit = limit_of(limit)?;
    let lines = missing_connections(board, connectivity, net, pads)?;
    let items = lines
        .iter()
        .take(limit)
        .map(|line| unconnected_item(board, connectivity, inspector, line, frame))
        .collect();
    Ok(UnconnectedList {
        revision,
        frame: given,
        total: lines.len(),
        truncated: lines.len() > limit,
        items,
    })
}

/// The pad that `REF.PAD` names, split at the last dot, or `None` when `text` has no dot. A
/// pad number that several of the footprint's pads have is an error naming them all.
pub fn pad_by_ref(board: &Board, text: &str) -> Result<Option<ItemId>, ConnectionError> {
    let Some((wanted, number)) = text.rsplit_once('.') else {
        return Ok(None);
    };
    let footprints = board.index().footprints_with_reference(board, wanted);
    let fp = match footprints.as_slice() {
        [id] => match board.item(id) {
            Some(BoardItem::Footprint(fp)) => fp,
            _ => return Err(ConnectionError::UnknownItem(text.to_string())),
        },
        [] => return Err(ConnectionError::UnknownItem(text.to_string())),
        _ => {
            return Err(ConnectionError::AmbiguousRef(
                wanted.to_string(),
                footprints,
            ));
        }
    };
    let pads: Vec<ItemId> = fp
        .pads
        .iter()
        .filter(|id| matches!(board.item(id), Some(BoardItem::Pad(pad)) if pad.number == number))
        .copied()
        .collect();
    match pads.as_slice() {
        [one] => Ok(Some(*one)),
        [] => Err(ConnectionError::UnknownItem(text.to_string())),
        _ => Err(ConnectionError::SharedPadNumber(text.to_string(), pads)),
    }
}

/// `list_connected` for the item `id`: what copper joins to it, whatever the nets, at most
/// `limit` of them (500 when left out), at `revision`. With `direct`, only what touches it;
/// with `exclude_zones`, no path goes through a zone.
#[allow(clippy::too_many_arguments)]
pub fn connected_list(
    board: &Board,
    connectivity: &Connectivity,
    inspector: &Inspector,
    id: &ItemId,
    direct: bool,
    exclude_zones: bool,
    limit: Option<usize>,
    revision: u64,
) -> Result<ConnectedList, ConnectionError> {
    let limit = limit_of(limit)?;
    let item = board
        .item(id)
        .ok_or_else(|| ConnectionError::UnknownItem(id.to_string()))?;
    let copper = match item {
        BoardItem::Pad(_)
        | BoardItem::Track(_)
        | BoardItem::Arc(_)
        | BoardItem::Via(_)
        | BoardItem::Zone(_) => true,
        BoardItem::Shape(shape) => shape.layer.is_copper(),
        _ => false,
    };
    if !copper {
        return Err(ConnectionError::NotCopper(id.to_string(), kind_name(item)));
    }
    let opts = ConnectedOptions {
        direct,
        exclude_zones,
    };
    let joined: Vec<(ItemId, &BoardItem)> = connectivity
        .connected(id, opts)
        .into_iter()
        .filter_map(|other| Some((other, board.item(&other)?)))
        .collect();
    let items = joined
        .iter()
        .take(limit)
        .map(|(other, item)| ConnectedItem {
            id: other.to_string(),
            kind: kind_name(item).to_string(),
            r#ref: pad_ref(board, inspector, other, item),
            net: crate::query::item_net(item).map(str::to_string),
            layers: layer_names(board, other),
        })
        .collect();
    Ok(ConnectedList {
        revision,
        id: id.to_string(),
        total: joined.len(),
        truncated: joined.len() > limit,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> (Board, NetSettings) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer");
        let text = std::fs::read_to_string(dir.join("pic_programmer.kicad_pcb")).unwrap();
        let board = lf_pcb_io::read_board(&text).unwrap();
        let project = std::fs::read_to_string(dir.join("pic_programmer.kicad_pro")).unwrap();
        let project = lf_pcb_io::parse_project(&project).unwrap();
        (board, project.net_settings)
    }

    #[test]
    fn nets_can_be_searched_by_part_of_their_name_ignoring_case() {
        let (board, settings) = demo();
        let compiled = CompiledNetSettings::new(settings);
        let connectivity = Connectivity::build(&board);
        let all = net_list_with(&board, &connectivity, &compiled, None, None);
        let some = all
            .nets
            .iter()
            .find(|n| n.name.len() > 2)
            .unwrap()
            .name
            .clone();
        let part = some[1..some.len() - 1].to_uppercase();
        let found = net_list_with(&board, &connectivity, &compiled, None, Some(&part));
        assert!(found.nets.iter().any(|n| n.name == some));
        assert!(
            found
                .nets
                .iter()
                .all(|n| n.name.to_lowercase().contains(&part.to_lowercase()))
        );
        // Counts are the same as in the full list, and the order is the name order.
        for n in &found.nets {
            assert_eq!(Some(n), all.nets.iter().find(|a| a.name == n.name));
        }
        let none = net_list_with(
            &board,
            &connectivity,
            &compiled,
            None,
            Some("no such net anywhere"),
        );
        assert!(none.nets.is_empty());
    }

    #[test]
    fn nets_are_sorted_with_their_classes_and_counts() {
        let (board, settings) = demo();
        let list = net_list(&board, &settings, None);
        let names: Vec<&str> = list.nets.iter().map(|n| n.name.as_str()).collect();
        assert!(names.is_sorted());
        assert!(!names.contains(&""));
        let vcc = list.nets.iter().find(|n| n.name == "VCC").unwrap();
        assert_eq!(vcc.classes, ["POWER"]);
        assert!(vcc.pads > 0 && vcc.tracks > 0);
        assert_eq!(vcc.pad_refs, None);
    }

    #[test]
    fn one_net_lists_its_pads() {
        let (board, settings) = demo();
        let list = net_list(&board, &settings, Some("VCC"));
        assert_eq!(list.nets.len(), 1);
        let refs = list.nets[0].pad_refs.as_ref().unwrap();
        assert_eq!(refs.len(), list.nets[0].pads);
        assert!(refs.is_sorted());
        assert!(refs.iter().all(|r| r.contains('.')));
        assert!(net_list(&board, &settings, Some("NOPE")).nets.is_empty());
    }
}
