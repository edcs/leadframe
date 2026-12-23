// Ported from KiCad: pcbnew/board_item.h (BOARD_ITEM::Move), pcbnew/constraints/pcb_constraint.h (PCB_CONSTRAINT::Move), pcbnew/board_connected_item.h (BOARD_CONNECTED_ITEM::GetNetname, SetNet) @ 717864d
// Deliberate differences: KiCad's BOARD_ITEM is a class hierarchy dispatched through virtual calls; here it is a closed enum over the item types a board file holds, and items refer to each other by ItemId rather than by pointer. A net is the name of the net an item is on, for the item types that are on one (`BOARD_CONNECTED_ITEM`). `BoardItem::move_by` is each type's `Move` for an item on the board; what an item reaches through other arena items (a footprint's children, a group's or generator's members) moves through `Board::move_items`, and turns, flips and mirrors through `Board::rotate_items`, `flip_items` and `mirror_items`.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::Vector2I;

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

    /// Every point the type's `Move` shifts, for an item that isn't in a footprint: what
    /// [`BoardItem::move_by`] adds the offset to, and what a move checks against the range
    /// first. A footprint's is its anchor; a group, a constraint, a pad and a field have
    /// none.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        match self {
            BoardItem::Footprint(fp) => f(&mut fp.transform.translate),
            BoardItem::Track(t) => t.moved_points(f),
            BoardItem::Arc(a) => a.moved_points(f),
            BoardItem::Via(v) => f(&mut v.position),
            BoardItem::Shape(s) => s.moved_points(f),
            BoardItem::Text(t) => t.text.moved_points(f),
            BoardItem::TextBox(t) => t.moved_points(f),
            BoardItem::Zone(z) => z.moved_points(f),
            BoardItem::Point(p) => f(&mut p.lib_pos),
            BoardItem::Target(t) => f(&mut t.pos),
            BoardItem::Generator(g) => g.moved_points(f),
            BoardItem::DrillChart(c) => c.table.moved_points(f),
            BoardItem::DrillMap(m) => f(&mut m.offset),
            BoardItem::Barcode(b) => f(&mut b.lib_pos),
            BoardItem::ReferenceImage(i) => f(&mut i.pos),
            BoardItem::Table(t) => t.moved_points(f),
            BoardItem::Dimension(d) => d.moved_points(f),
            BoardItem::Pad(_)
            | BoardItem::Field(_)
            | BoardItem::Group(_)
            | BoardItem::Constraint(_) => {}
        }
    }

    /// The points a turn, flip or mirror of an item that isn't in a footprint could put out
    /// of range: every point its `Move` shifts, and the other two corners of each rectangle
    /// (a rectangle turned off the quarter turns becomes the polygon of its corners).
    pub(crate) fn transformed_points(&self) -> Vec<Vector2I> {
        let mut copy = self.clone();
        let mut out = Vec::new();
        copy.moved_points(&mut |p| out.push(*p));
        let mut corners = |s: &Shape| {
            if s.kind == crate::ShapeKind::Rectangle {
                out.push(Vector2I::new(s.start.x, s.end.y));
                out.push(Vector2I::new(s.end.x, s.start.y));
            }
        };
        match self {
            BoardItem::Shape(s) => corners(s),
            BoardItem::TextBox(t) => corners(&t.shape),
            BoardItem::Table(t) => t.cells.iter().for_each(|c| corners(&c.text_box.shape)),
            BoardItem::DrillChart(c) => {
                c.table
                    .cells
                    .iter()
                    .for_each(|c| corners(&c.text_box.shape));
            }
            _ => {}
        }
        out
    }

    /// `BOARD_ITEM::Move`: the type's own `Move`, for an item that isn't in a footprint.
    ///
    /// Private to the crate: outside it, items move through `Board::move_items`, and a drag
    /// draws `Board::moved_copies`. A footprint moves its anchor only here; its children keep
    /// library-frame values and follow, but the care `Board::move_footprint` takes over them
    /// (a reference image's board position, a zone's fill, a text's glyphs) needs the board. A group's and a generator's
    /// members are moved by the board too (`PCB_GROUP::Move`). A pad and a field are always a
    /// footprint's and move with it, so they are left alone here, as is a constraint, whose
    /// `Move` does nothing. A dimension works out its text again (`Update`).
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        match self {
            BoardItem::Footprint(fp) => {
                fp.transform.translate = fp.transform.translate + offset;
            }
            BoardItem::Track(t) => t.move_by(offset),
            BoardItem::Arc(a) => a.move_by(offset),
            BoardItem::Via(v) => v.move_by(offset),
            BoardItem::Shape(s) => s.move_by(offset),
            BoardItem::Text(t) => t.move_by(offset),
            BoardItem::TextBox(t) => t.move_by(offset),
            BoardItem::Zone(z) => z.move_by(offset),
            BoardItem::Point(p) => p.move_by(offset),
            BoardItem::Target(t) => t.move_by(offset),
            BoardItem::Generator(g) => g.move_by(offset),
            // `PCB_GENERATED_TABLE` moves as the `PCB_TABLE` it is.
            BoardItem::DrillChart(c) => c.table.move_by(offset),
            BoardItem::DrillMap(m) => m.move_by(offset),
            BoardItem::Barcode(b) => b.move_by(None, offset),
            BoardItem::ReferenceImage(i) => i.move_by(offset),
            BoardItem::Table(t) => t.move_by(offset),
            BoardItem::Dimension(d) => d.move_by(offset),
            BoardItem::Pad(_)
            | BoardItem::Field(_)
            | BoardItem::Group(_)
            | BoardItem::Constraint(_) => {}
        }
    }

    /// `BOARD_ITEM::SetPosition` of a shape, text, text box or table: the item moves by
    /// `offset` as its own `Move` does, for an item that isn't in a footprint: the offset is
    /// in the item's own frame, and a text's cached glyphs (in the board frame) shift by that
    /// same offset, so a caller moving a footprint's child puts them right itself. `false`, and no change,
    /// for any other kind: a footprint, group or generator
    /// moves through `Board::move_items`, which sees the items it holds.
    pub fn move_drawing_by(&mut self, offset: Vector2I) -> bool {
        if !matches!(
            self,
            BoardItem::Shape(_) | BoardItem::Text(_) | BoardItem::TextBox(_) | BoardItem::Table(_)
        ) {
            return false;
        }
        self.move_by(offset);
        true
    }

    /// `BOARD_CONNECTED_ITEM::GetNetname`: the name of the net a pad, track, arc, via, shape or
    /// zone is on. `None` for the unconnected net and for items that have no net.
    pub fn net(&self) -> Option<&str> {
        match self {
            BoardItem::Pad(i) => i.net.as_deref(),
            BoardItem::Track(i) => i.net.as_deref(),
            BoardItem::Arc(i) => i.track.net.as_deref(),
            BoardItem::Via(i) => i.net.as_deref(),
            BoardItem::Shape(i) => i.net.as_deref(),
            BoardItem::Zone(i) => i.net.as_deref(),
            _ => None,
        }
    }

    /// `BOARD_CONNECTED_ITEM::SetNet`, with the net by name. A zone goes through
    /// `Zone::set_net`; an item that has no net ignores it.
    pub fn set_net(&mut self, net: Option<String>) {
        match self {
            BoardItem::Pad(i) => i.net = net,
            BoardItem::Track(i) => i.net = net,
            BoardItem::Arc(i) => i.track.net = net,
            BoardItem::Via(i) => i.net = net,
            BoardItem::Shape(i) => i.net = net,
            BoardItem::Zone(i) => i.set_net(net),
            _ => {}
        }
    }

    /// `m_isLocked`, the item's own lock as the file keeps it: `Some(false)` for a point or a
    /// target, which the file keeps no lock for, and `None` for a constraint, a pad or a
    /// footprint's child whose lock the file doesn't hold.
    pub fn own_lock(&self) -> Option<bool> {
        match self {
            BoardItem::Track(t) => Some(t.locked),
            BoardItem::Arc(a) => Some(a.track.locked),
            BoardItem::Via(v) => Some(v.locked),
            BoardItem::Shape(s) => Some(s.locked),
            BoardItem::Text(t) => Some(t.locked),
            BoardItem::Field(f) => Some(f.text.locked),
            BoardItem::TextBox(tb) => Some(tb.locked),
            BoardItem::Table(t) => Some(t.locked),
            BoardItem::DrillChart(c) => Some(c.table.locked),
            BoardItem::Footprint(fp) => Some(fp.locked),
            BoardItem::Zone(z) => Some(z.locked),
            BoardItem::Point(_) | BoardItem::Target(_) => Some(false),
            BoardItem::Barcode(b) => Some(b.locked),
            BoardItem::ReferenceImage(i) => Some(i.locked),
            BoardItem::Dimension(d) => Some(d.text.locked),
            BoardItem::Group(g) => Some(g.locked),
            BoardItem::Generator(g) => Some(g.locked),
            BoardItem::DrillMap(m) => Some(m.locked),
            BoardItem::Pad(_) | BoardItem::Constraint(_) => None,
        }
    }

    /// `SetLocked`. False, and no change, for an item the file keeps no lock for: a point, a
    /// target, a pad or a constraint.
    pub fn set_own_lock(&mut self, locked: bool) -> bool {
        match self {
            BoardItem::Track(t) => t.locked = locked,
            BoardItem::Arc(a) => a.track.locked = locked,
            BoardItem::Via(v) => v.locked = locked,
            BoardItem::Shape(s) => s.locked = locked,
            BoardItem::Text(t) => t.locked = locked,
            BoardItem::Field(f) => f.text.locked = locked,
            BoardItem::TextBox(tb) => tb.locked = locked,
            BoardItem::Table(t) => t.locked = locked,
            BoardItem::DrillChart(c) => c.table.locked = locked,
            BoardItem::Footprint(fp) => fp.locked = locked,
            BoardItem::Zone(z) => z.locked = locked,
            BoardItem::Barcode(b) => b.locked = locked,
            BoardItem::ReferenceImage(i) => i.locked = locked,
            BoardItem::Dimension(d) => d.text.locked = locked,
            BoardItem::Group(g) => g.locked = locked,
            BoardItem::Generator(g) => g.locked = locked,
            BoardItem::DrillMap(m) => m.locked = locked,
            BoardItem::Point(_)
            | BoardItem::Target(_)
            | BoardItem::Pad(_)
            | BoardItem::Constraint(_) => return false,
        }
        true
    }

    /// The head of each raw sub-node this item holds.
    pub fn raw_node_heads(&self) -> Vec<String> {
        match self {
            BoardItem::Footprint(i) => i.raw_node_heads(),
            _ => Vec::new(),
        }
    }
}
