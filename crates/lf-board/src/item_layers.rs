// Ported from KiCad: pcbnew/board_item.h (BOARD_ITEM::GetLayerSet), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetLayerSet), pcbnew/pcb_track.cpp (PCB_TRACK::GetLayerSet, PCB_VIA::GetLayerSet), pcbnew/pcb_group.cpp (PCB_GROUP::GetLayerSet), pcbnew/pcb_generator.cpp (PCB_GENERATOR::GetLayerSet) @ 2608f6001b
// Deliberate differences: a via's layer set leaves out the mask layers an untented side adds, since the via model doesn't carry tenting in the form `IsTented` reads. A group's or generator's members are the arena keys the reader resolved them to, and are found by those keys alone; KiCad holds the items themselves.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The layers an item is on, which orders groups and generators in a written file.

use crate::{Board, BoardItem, ItemId, Kiid, LayerSet, PcbLayerId};

/// A group holds groups, so the walk is bounded in case a file made a cycle.
const MAX_DEPTH: usize = 64;

impl Board {
    /// `GetLayerSet()` of the item under `id`: empty when there is none.
    pub fn item_layer_set(&self, id: &ItemId) -> LayerSet {
        self.layer_set_at(id, 0)
    }

    fn layer_set_at(&self, id: &ItemId, depth: usize) -> LayerSet {
        let Some(item) = self.item(id) else {
            return LayerSet::new();
        };
        let single = |layer: PcbLayerId| LayerSet::from_layers(&[layer]);
        // `PCB_SHAPE::GetLayerSet` and `PCB_TRACK::GetLayerSet` add the mask layer of a
        // copper layer that has solder mask.
        let with_mask = |layer: PcbLayerId, has_mask: bool| {
            let mut set = single(layer);
            if has_mask {
                if layer == PcbLayerId::F_CU {
                    set.set(PcbLayerId::F_MASK);
                }
                if layer == PcbLayerId::B_CU {
                    set.set(PcbLayerId::B_MASK);
                }
            }
            set
        };
        match item {
            BoardItem::Footprint(fp) => single(fp.layer),
            BoardItem::Pad(pad) => pad.layer_set(),
            BoardItem::Track(t) => with_mask(t.layer, t.has_solder_mask),
            BoardItem::Arc(a) => with_mask(a.track.layer, a.track.has_solder_mask),
            BoardItem::Via(via) => {
                let count = self.layers.copper_layer_count().clamp(2, 32);
                let mut stack = vec![PcbLayerId::F_CU];
                stack.extend(
                    (0..count - 2).map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32)),
                );
                stack.push(PcbLayerId::B_CU);
                let (start, end) = (via.padstack.drill.start, via.padstack.drill.end);
                let mut set = LayerSet::new();
                if start.0 >= 0 {
                    if via.via_type == crate::ViaType::Through {
                        set = LayerSet::from_layers(&stack);
                    } else if let (Some(a), Some(b)) = (
                        stack.iter().position(|l| *l == start),
                        stack.iter().position(|l| *l == end),
                    ) {
                        set = LayerSet::from_layers(&stack[a.min(b)..=a.max(b)]);
                    }
                }
                set
            }
            BoardItem::Shape(s) => with_mask(s.layer, s.has_solder_mask),
            BoardItem::TextBox(t) => with_mask(t.shape.layer, t.shape.has_solder_mask),
            BoardItem::Text(t) => single(t.layer),
            BoardItem::Field(f) => single(f.text.layer),
            BoardItem::Zone(z) => z.layer_set(),
            BoardItem::Point(p) => single(p.layer),
            BoardItem::Target(t) => single(t.layer),
            BoardItem::DrillChart(c) => single(c.table.layer),
            BoardItem::DrillMap(m) => single(m.layer),
            BoardItem::Barcode(b) => single(b.layer),
            BoardItem::ReferenceImage(i) => single(i.layer),
            BoardItem::Table(t) => single(t.layer),
            BoardItem::Dimension(d) => single(d.text.layer),
            // `LSET( { UNDEFINED_LAYER } )`.
            BoardItem::Constraint(_) => LayerSet::new(),
            BoardItem::Group(g) => self.members_layer_set(&g.members, depth),
            BoardItem::Generator(g) => {
                let mut set = self.members_layer_set(&g.members, depth);
                set.set(g.layer);
                set
            }
        }
    }

    fn members_layer_set(&self, members: &[Kiid], depth: usize) -> LayerSet {
        let mut set = LayerSet::new();
        if depth >= MAX_DEPTH {
            return set;
        }
        for key in members {
            if self.member(key).is_some() {
                set.0 |= self.layer_set_at(key, depth + 1).0;
            }
        }
        set
    }

    /// The item a group or generator member names. The reader resolves each member to its
    /// item's arena key, so after a load a member is looked up by that key alone, as a replica
    /// that knows the items by key does. [`Board::resolve_uuid`]'s fallback to another item with
    /// the same file UUID would find a duplicate once the item under the key is gone.
    pub fn member(&self, key: &ItemId) -> Option<&BoardItem> {
        self.item(key)
    }

    /// `BOARD::ResolveItem`: the arena key of the item with this file UUID. The item keyed by
    /// the UUID answers first, since the arena keys the first item that has a UUID by it.
    pub fn resolve_uuid(&self, uuid: &Kiid) -> Option<ItemId> {
        if uuid.is_nil() {
            return None;
        }
        if let Some(item) = self.item(uuid)
            && item.file_uuid() == Some(*uuid)
        {
            return Some(*uuid);
        }
        self.items()
            .find(|(_, item)| item.file_uuid() == Some(*uuid))
            .map(|(key, _)| *key)
    }

    /// The UUIDs of the raw nodes a footprint keeps, in order. Other items keep none that a
    /// member can name.
    pub fn raw_uuids(item: &BoardItem) -> Vec<Kiid> {
        match item {
            BoardItem::Footprint(fp) => fp.raw.iter().filter_map(|(_, n)| raw_uuid(n)).collect(),
            _ => Vec::new(),
        }
    }

    /// The UUIDs of the items the model keeps as raw nodes (dimensions, images, tables and the
    /// like), each with the footprint that holds it, or `None` for one on the board. A group or
    /// constraint can name such an item as a member.
    pub fn raw_item_owners(&self) -> std::collections::HashMap<Kiid, Option<ItemId>> {
        let mut out = std::collections::HashMap::new();
        for child in &self.children {
            if let crate::BoardChild::Raw(node) = child
                && let Some(uuid) = raw_uuid(node)
            {
                out.insert(uuid, None);
            }
        }
        for (key, item) in self.items() {
            if let BoardItem::Footprint(fp) = item {
                for (_, node) in &fp.raw {
                    if let Some(uuid) = raw_uuid(node) {
                        out.insert(uuid, Some(*key));
                    }
                }
            }
        }
        out
    }

    /// `PCB_TUNING_PATTERN::SetLayer` (other generators: `PCB_GENERATOR::SetLayer`): the
    /// generator's layer changes, and for a tuning pattern so does the layer of each member
    /// track and arc. `false` when `id` is not a generator.
    pub fn set_generator_layer(&mut self, id: &ItemId, layer: PcbLayerId) -> bool {
        let Some(BoardItem::Generator(g)) = self.item_mut(id) else {
            return false;
        };
        g.layer = layer;
        if g.kind != crate::GeneratorKind::TuningPattern {
            return true;
        }
        let members: Vec<ItemId> = g
            .members
            .clone()
            .iter()
            .filter(|m| self.member(m).is_some())
            .copied()
            .collect();
        for key in members {
            match self.item_mut(&key) {
                Some(BoardItem::Track(t)) => t.layer = layer,
                Some(BoardItem::Arc(a)) => a.track.layer = layer,
                _ => {}
            }
        }
        true
    }

    /// `LSET::Seq()`: the layers of the set, in ID order.
    pub fn layer_seq(set: LayerSet) -> Vec<PcbLayerId> {
        (0..PcbLayerId::COUNT)
            .map(PcbLayerId)
            .filter(|l| set.contains(*l))
            .collect()
    }
}

/// The `(uuid ...)` or `(tstamp ...)` of a raw node.
fn raw_uuid(node: &lf_sexpr::Node) -> Option<Kiid> {
    node.children().iter().find_map(|c| match c.head() {
        Some("uuid") | Some("tstamp") => match c.children() {
            [lf_sexpr::Node::Str(s) | lf_sexpr::Node::Symbol(s) | lf_sexpr::Node::Number(s)] => {
                Kiid::parse(s)
            }
            _ => None,
        },
        _ => None,
    })
}
