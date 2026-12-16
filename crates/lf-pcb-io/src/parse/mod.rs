// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseBOARD_unchecked's item dispatch, CurStrToKIID) @ 2608f6001b
// Deliberate differences: a token whose family isn't typed yet is not an error; the dispatcher returns None and the reader keeps the node raw. Item IDs come from an allocator (see ids.rs) because the arena needs unique keys where KiCad keeps duplicates as read.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item parsers, one module per family, and the dispatch from a node's head to them.
//!
//! A family plugs in by adding its `parse/<family>.rs` and a match arm in [`parse_item`] for
//! its heads. Its parser returns a [`ParsedItem`]; sub-nodes it doesn't understand yet stay
//! inside the item as raw sub-nodes, so the writer can put them back.
//!
//! IDs: the parser keeps the UUID as the file wrote it in the item's `uuid` field, and asks
//! [`ReadContext::alloc_id`] for the item's arena key. It allocates the owner's key first
//! (find the owner's UUID with [`file_uuid`]), then each owned item's key as it parses it, and
//! stores those keys in the owner's links. The keys are final, so links never need remapping.

pub(crate) mod bitmap;
pub(crate) mod eda_text;
pub(crate) mod embedded_files;
pub(crate) mod footprint;
pub(crate) mod header;
pub(crate) mod ids;
pub(crate) mod item_tokens;
#[cfg(test)]
pub(crate) mod mock;
pub(crate) mod pad;
pub(crate) mod pcb_barcode;
pub(crate) mod pcb_dimension;
pub(crate) mod pcb_drill_chart;
pub(crate) mod pcb_drill_map;
pub(crate) mod pcb_generator;
pub(crate) mod pcb_group;
pub(crate) mod pcb_point;
pub(crate) mod pcb_reference_image;
pub(crate) mod pcb_shape;
pub(crate) mod pcb_table;
pub(crate) mod pcb_text;
pub(crate) mod pcb_textbox;
pub(crate) mod pcb_track;
pub(crate) mod plot_params;
pub(crate) mod stackup;
pub(crate) mod stroke_params;
pub(crate) mod zone;

use std::collections::{BTreeSet, HashMap};

use lf_board::{BoardItem, ItemId, Kiid, LegacyDesignSettings, PcbLayerId};
use lf_sexpr::Node;

use crate::reader::ReadError;
pub(crate) use ids::IdAllocator;

/// What the parser state carries between items: KiCad's `m_requiredVersion` and friends.
#[derive(Debug, Clone)]
pub(crate) struct ReadContext {
    /// The file's `(version N)`: `m_requiredVersion`. Family parsers branch on it.
    pub version: u32,
    pub ids: IdAllocator,
    /// `m_netCodes`: the net names of legacy `(net code "name")` entries, by code.
    pub net_codes: HashMap<i32, String>,
    /// The layer names the file's `layers` section adds to `m_layerIndices`: custom copper
    /// names and translated names. The fixed names come from [`PcbLayerId::from_name`].
    pub layer_names: HashMap<String, PcbLayerId>,
    /// The names of the nets items refer to, in the order they did. The reader adds each to
    /// the board, as `parseNet` adds a net the board hasn't got.
    pub net_refs: Vec<String>,
    /// `BoardCopperLayerCount()`: the number of copper layers the board has. The reader sets it
    /// when it has read the `layers` section; an item read on its own sees KiCad's 32.
    pub copper_layer_count: usize,
    /// The board's text defaults by layer class, which `StyleFromSettings` reads. The reader
    /// sets them when it has read the `setup` section.
    pub text_defaults: LegacyDesignSettings,
    /// `BOARD::SetLegacyTeardrops( true )`, which a teardrop zone from a file older than
    /// 20230517 asks for. The reader sets it on the board.
    pub legacy_teardrops: bool,
    /// `m_teardropUuids`: the name-based UUIDs given so far to teardrop zones the file wrote
    /// without one.
    pub teardrop_uuids: BTreeSet<Kiid>,
}

impl ReadContext {
    /// A context for reading `root` at `version`. Every UUID in `root` is reserved first, so
    /// a key made up for a duplicate or a missing UUID never takes one the file uses later.
    pub fn new(version: u32, root: &Node) -> ReadContext {
        ReadContext {
            version,
            ids: IdAllocator::reserving(root),
            net_codes: HashMap::new(),
            layer_names: HashMap::new(),
            net_refs: Vec::new(),
            copper_layer_count: 32,
            text_defaults: LegacyDesignSettings::default(),
            legacy_teardrops: false,
            teardrop_uuids: BTreeSet::new(),
        }
    }

    /// `m_layerIndices.find( name )`.
    pub fn look_up_fixed_layer(&self, name: &str) -> Option<PcbLayerId> {
        self.layer_names
            .get(name)
            .copied()
            .or_else(|| PcbLayerId::from_name(name))
    }

    /// `lookUpLayer`: a name no layer has is the Rescue layer.
    pub fn look_up_layer(&self, name: &str) -> PcbLayerId {
        self.look_up_fixed_layer(name).unwrap_or_else(|| {
            crate::reader::note_drop(crate::reader::DROP_UNKNOWN_LAYER);
            PcbLayerId::RESCUE
        })
    }

    /// The arena key for an item whose file UUID is `file_id`.
    pub fn alloc_id(&mut self, file_id: Option<Kiid>) -> ItemId {
        self.ids.alloc(file_id)
    }
}

/// The UUID a node gives itself: its `(uuid ...)` child, or `(tstamp ...)` in older files.
/// `None` when it has neither or the text isn't a UUID.
pub(crate) fn file_uuid(node: &Node) -> Option<Kiid> {
    node.children().iter().find_map(|c| match c.head() {
        Some("uuid") | Some("tstamp") => match c.children() {
            [Node::Str(s) | Node::Symbol(s) | Node::Number(s)] => Kiid::parse(s),
            _ => None,
        },
        _ => None,
    })
}

/// One parsed item and the items it owns (a footprint's pads, for one). `id` is the arena key
/// from [`ReadContext::alloc_id`], final for the item and every link to it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedItem {
    pub id: ItemId,
    pub item: BoardItem,
    pub owned: Vec<ParsedItem>,
}

/// What the dispatcher makes of a top-level node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Parsed {
    /// A typed item.
    Item(ParsedItem),
    /// A node whose family isn't typed yet: the reader keeps it raw.
    Raw,
    /// A node KiCad's parser reads and then throws away, such as a track on a layer that isn't
    /// copper.
    Dropped,
}

/// Parses a top-level node into a typed item, or says its family isn't typed yet.
pub(crate) fn parse_item(node: &Node, ctx: &mut ReadContext) -> Result<Parsed, ReadError> {
    match node.head() {
        // Each family adds its heads here, as parseBOARD_unchecked's switch does.
        #[cfg(test)]
        Some(mock::FOOTPRINT) | Some(mock::ITEM) => Ok(Parsed::Item(mock::parse(node, ctx))),
        // `module` is the legacy name of a footprint.
        Some("footprint" | "module") => Ok(Parsed::Item(footprint::parse_footprint(node, ctx)?)),
        Some(
            "gr_arc" | "gr_curve" | "gr_line" | "gr_poly" | "gr_circle" | "gr_rect" | "gr_ellipse"
            | "gr_ellipse_arc",
        ) => {
            let shape = pcb_shape::parse_pcb_shape(node, ctx, pcb_shape::Parent::Board)?;
            let id = ctx.alloc_id(shape.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Shape(Box::new(shape)),
                owned: Vec::new(),
            }))
        }
        Some("gr_text") => {
            let parsed = pcb_text::parse_pcb_text(node, ctx, pcb_shape::Parent::Board)?;
            let id = ctx.alloc_id(parsed.text.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Text(Box::new(parsed.text)),
                owned: Vec::new(),
            }))
        }
        Some("gr_text_box") => {
            let text_box = pcb_textbox::parse_pcb_textbox(node, ctx)?;
            let id = ctx.alloc_id(text_box.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::TextBox(Box::new(text_box)),
                owned: Vec::new(),
            }))
        }
        Some("segment") => Ok(match pcb_track::parse_pcb_track(node, ctx)? {
            pcb_track::ParsedTrack::Track(track) => {
                let id = ctx.alloc_id(track.uuid);
                Parsed::Item(ParsedItem {
                    id,
                    item: BoardItem::Track(track),
                    owned: Vec::new(),
                })
            }
            _ => Parsed::Dropped,
        }),
        Some("arc") => Ok(match pcb_track::parse_arc(node, ctx)? {
            pcb_track::ParsedTrack::Track(track) => {
                let id = ctx.alloc_id(track.uuid);
                Parsed::Item(ParsedItem {
                    id,
                    item: BoardItem::Track(track),
                    owned: Vec::new(),
                })
            }
            pcb_track::ParsedTrack::Arc(arc) => {
                let id = ctx.alloc_id(arc.track.uuid);
                Parsed::Item(ParsedItem {
                    id,
                    item: BoardItem::Arc(arc),
                    owned: Vec::new(),
                })
            }
            pcb_track::ParsedTrack::Dropped => Parsed::Dropped,
        }),
        Some("via") => {
            let via = pcb_track::parse_pcb_via(node, ctx)?;
            let id = ctx.alloc_id(via.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Via(Box::new(via)),
                owned: Vec::new(),
            }))
        }
        Some("zone") => {
            let zone = zone::parse_zone(node, ctx)?;
            // Zones with no outline vertices are degenerate and can cause crashes elsewhere.
            // They are silently discarded.
            if zone.num_corners() == 0 {
                crate::reader::note_drop(crate::reader::DROP_ZONE_WITHOUT_OUTLINE);
                return Ok(Parsed::Dropped);
            }
            let id = ctx.alloc_id(zone.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Zone(Box::new(zone)),
                owned: Vec::new(),
            }))
        }
        Some("image") => {
            let image = pcb_reference_image::parse_pcb_reference_image(node, ctx)?;
            let id = ctx.alloc_id(image.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::ReferenceImage(Box::new(image)),
                owned: Vec::new(),
            }))
        }
        Some("dimension") => Ok(match pcb_dimension::parse_pcb_dimension(node, ctx, None)? {
            Some(dim) => {
                let id = ctx.alloc_id(dim.text.uuid);
                Parsed::Item(ParsedItem {
                    id,
                    item: BoardItem::Dimension(Box::new(dim)),
                    owned: Vec::new(),
                })
            }
            // A dimension in the format before 6.0 stays raw.
            None => Parsed::Raw,
        }),
        Some("table") => {
            let table = pcb_table::parse_pcb_table(node, ctx, None)?;
            let id = ctx.alloc_id(table.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Table(Box::new(table)),
                owned: Vec::new(),
            }))
        }
        Some("barcode") => {
            let barcode = pcb_barcode::parse_pcb_barcode(node, ctx, None)?;
            let id = ctx.alloc_id(barcode.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Barcode(Box::new(barcode)),
                owned: Vec::new(),
            }))
        }
        Some("drill_chart") => {
            let chart = pcb_drill_chart::parse_pcb_drill_chart(node, ctx)?;
            let id = ctx.alloc_id(chart.table.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::DrillChart(Box::new(chart)),
                owned: Vec::new(),
            }))
        }
        Some("drill_map") => {
            let map = pcb_drill_map::parse_pcb_drill_map(node, ctx)?;
            let id = ctx.alloc_id(map.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::DrillMap(Box::new(map)),
                owned: Vec::new(),
            }))
        }
        Some("point") => {
            let point = pcb_point::parse_pcb_point(node, ctx)?;
            let id = ctx.alloc_id(point.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Point(Box::new(point)),
                owned: Vec::new(),
            }))
        }
        Some("target") => {
            let target = pcb_point::parse_pcb_target(node, ctx)?;
            let id = ctx.alloc_id(target.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Target(Box::new(target)),
                owned: Vec::new(),
            }))
        }
        Some("group") => {
            let group = pcb_group::parse_group(node)?;
            let id = ctx.alloc_id(group.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Group(Box::new(group)),
                owned: Vec::new(),
            }))
        }
        Some("constraint") => {
            let constraint = pcb_group::parse_constraint(node)?;
            let id = ctx.alloc_id(constraint.uuid);
            Ok(Parsed::Item(ParsedItem {
                id,
                item: BoardItem::Constraint(Box::new(constraint)),
                owned: Vec::new(),
            }))
        }
        Some("generated") => Ok(match pcb_generator::parse_generator(node, ctx)? {
            Some(generator) => {
                let id = ctx.alloc_id(generator.uuid);
                Parsed::Item(ParsedItem {
                    id,
                    item: BoardItem::Generator(Box::new(generator)),
                    owned: Vec::new(),
                })
            }
            None => Parsed::Dropped,
        }),
        _ => Ok(Parsed::Raw),
    }
}
