// Ported from KiCad: pcbnew/board_item.h @ 2608f6001b
// Deliberate differences: KiCad's BOARD_ITEM is a class hierarchy dispatched through virtual calls; here it is a closed enum over the item types a board file holds, and items refer to each other by ItemId rather than by pointer.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{
    Arc, Barcode, Constraint, Dimension, DimensionKind, DrillChart, DrillMap, Field, Footprint,
    Generator, Group, KicadT, Pad, Point, ReferenceImage, Shape, Table, Target, Text, TextBox,
    Track, Via, Zone,
};

/// One typed item in a board's arena.
// Footprints, pads, fields, shapes, texts, vias and zones are boxed: they are much bigger than the other variants, and every arena
// slot is as wide as the widest variant.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardItem {
    Footprint(Box<Footprint>),
    Pad(Box<Pad>),
    Track(Track),
    Arc(Arc),
    Via(Box<Via>),
    Shape(Box<Shape>),
    Text(Box<Text>),
    Field(Box<Field>),
    TextBox(Box<TextBox>),
    Zone(Box<Zone>),
    Point(Box<Point>),
    Target(Box<Target>),
    Group(Box<Group>),
    Generator(Box<Generator>),
    Constraint(Box<Constraint>),
    DrillChart(Box<DrillChart>),
    DrillMap(Box<DrillMap>),
    Barcode(Box<Barcode>),
    ReferenceImage(Box<ReferenceImage>),
    Table(Box<Table>),
    Dimension(Box<Dimension>),
}

impl BoardItem {
    /// `EDA_ITEM::Type()`.
    pub fn type_(&self) -> KicadT {
        match self {
            BoardItem::Footprint(_) => KicadT::PcbFootprintT,
            BoardItem::Pad(_) => KicadT::PcbPadT,
            BoardItem::Track(_) => KicadT::PcbTraceT,
            BoardItem::Arc(_) => KicadT::PcbArcT,
            BoardItem::Via(_) => KicadT::PcbViaT,
            BoardItem::Shape(_) => KicadT::PcbShapeT,
            BoardItem::Text(_) => KicadT::PcbTextT,
            BoardItem::Field(_) => KicadT::PcbFieldT,
            BoardItem::TextBox(_) => KicadT::PcbTextboxT,
            BoardItem::Zone(_) => KicadT::PcbZoneT,
            BoardItem::Point(_) => KicadT::PcbPointT,
            BoardItem::Target(_) => KicadT::PcbTargetT,
            BoardItem::Group(_) => KicadT::PcbGroupT,
            BoardItem::Generator(_) => KicadT::PcbGeneratorT,
            BoardItem::Constraint(_) => KicadT::PcbConstraintT,
            BoardItem::DrillChart(_) => KicadT::PcbDrillChartT,
            BoardItem::DrillMap(_) => KicadT::PcbDrillMapT,
            BoardItem::Barcode(_) => KicadT::PcbBarcodeT,
            BoardItem::ReferenceImage(_) => KicadT::PcbReferenceImageT,
            BoardItem::Table(_) => KicadT::PcbTableT,
            BoardItem::Dimension(d) => match d.kind {
                DimensionKind::Aligned => KicadT::PcbDimAlignedT,
                DimensionKind::Orthogonal => KicadT::PcbDimOrthogonalT,
                DimensionKind::Leader => KicadT::PcbDimLeaderT,
                DimensionKind::Center => KicadT::PcbDimCenterT,
                DimensionKind::Radial => KicadT::PcbDimRadialT,
            },
        }
    }

    /// Raw sub-nodes held inside this item (not counting items it refers to by ID).
    pub fn raw_node_count(&self) -> usize {
        match self {
            BoardItem::Footprint(i) => i.raw_node_count(),
            BoardItem::Pad(i) => i.raw_node_count(),
            BoardItem::Track(i) => i.raw_node_count(),
            BoardItem::Arc(i) => i.raw_node_count(),
            BoardItem::Via(i) => i.raw_node_count(),
            BoardItem::Shape(i) => i.raw_node_count(),
            BoardItem::Text(i) => i.raw_node_count(),
            BoardItem::Field(i) => i.raw_node_count(),
            BoardItem::TextBox(i) => i.raw_node_count(),
            BoardItem::Zone(i) => i.raw_node_count(),
            BoardItem::Point(i) => i.raw_node_count(),
            BoardItem::Target(i) => i.raw_node_count(),
            BoardItem::Group(i) => i.raw_node_count(),
            BoardItem::Generator(i) => i.raw_node_count(),
            BoardItem::Constraint(i) => i.raw_node_count(),
            BoardItem::DrillChart(i) => i.raw_node_count(),
            BoardItem::DrillMap(i) => i.raw_node_count(),
            BoardItem::Barcode(i) => i.raw_node_count(),
            BoardItem::ReferenceImage(i) => i.raw_node_count(),
            BoardItem::Table(i) => i.raw_node_count(),
            BoardItem::Dimension(i) => i.raw_node_count(),
        }
    }

    /// The UUID exactly as the file gave it, or `None` when it gave none.
    pub fn file_uuid(&self) -> Option<crate::Kiid> {
        match self {
            BoardItem::Footprint(i) => i.uuid,
            BoardItem::Pad(i) => i.uuid,
            BoardItem::Track(i) => i.uuid,
            BoardItem::Arc(i) => i.track.uuid,
            BoardItem::Via(i) => i.uuid,
            BoardItem::Shape(i) => i.uuid,
            BoardItem::Text(i) => i.uuid,
            BoardItem::Field(i) => i.text.uuid,
            BoardItem::TextBox(i) => i.uuid,
            BoardItem::Zone(i) => i.uuid,
            BoardItem::Point(i) => i.uuid,
            BoardItem::Target(i) => i.uuid,
            BoardItem::Group(i) => i.uuid,
            BoardItem::Generator(i) => i.uuid,
            BoardItem::Constraint(i) => i.uuid,
            BoardItem::DrillChart(i) => i.table.uuid,
            BoardItem::DrillMap(i) => i.uuid,
            BoardItem::Barcode(i) => i.uuid,
            BoardItem::ReferenceImage(i) => i.uuid,
            BoardItem::Table(i) => i.uuid,
            BoardItem::Dimension(i) => i.text.uuid,
        }
    }

    /// Sets the UUID the item has in the file: the write side of [`BoardItem::file_uuid`].
    pub fn set_file_uuid(&mut self, uuid: Option<crate::Kiid>) {
        match self {
            BoardItem::Footprint(i) => i.uuid = uuid,
            BoardItem::Pad(i) => i.uuid = uuid,
            BoardItem::Track(i) => i.uuid = uuid,
            BoardItem::Arc(i) => i.track.uuid = uuid,
            BoardItem::Via(i) => i.uuid = uuid,
            BoardItem::Shape(i) => i.uuid = uuid,
            BoardItem::Text(i) => i.uuid = uuid,
            BoardItem::Field(i) => i.text.uuid = uuid,
            BoardItem::TextBox(i) => i.uuid = uuid,
            BoardItem::Zone(i) => i.uuid = uuid,
            BoardItem::Point(i) => i.uuid = uuid,
            BoardItem::Target(i) => i.uuid = uuid,
            BoardItem::Group(i) => i.uuid = uuid,
            BoardItem::Generator(i) => i.uuid = uuid,
            BoardItem::Constraint(i) => i.uuid = uuid,
            BoardItem::DrillChart(i) => i.table.uuid = uuid,
            BoardItem::DrillMap(i) => i.uuid = uuid,
            BoardItem::Barcode(i) => i.uuid = uuid,
            BoardItem::ReferenceImage(i) => i.uuid = uuid,
            BoardItem::Table(i) => i.uuid = uuid,
            BoardItem::Dimension(i) => i.text.uuid = uuid,
        }
    }

    /// The head of each raw sub-node this item holds.
    pub fn raw_node_heads(&self) -> Vec<String> {
        match self {
            BoardItem::Footprint(i) => i.raw_node_heads(),
            _ => Vec::new(),
        }
    }
}
