// Ported from KiCad: pcbnew/drill/drill_symbol_assigner.cpp, pcbnew/drill/drill_symbol_assigner.h, pcbnew/board.h (DRILL_SYMBOL_CACHE), pcbnew/board.cpp (BOARD::DrillSymbolCache, BOARD::DrillMapsOnLayer, BOARD::RefreshDrillSymbolLayers) @ 717864d
// Deliberate differences: `resolve_hole_entries` and `assign_symbols_for_keys` resolve one hole's marks and a set of groups' marks without walking the board, which KiCad has no counterpart for; the cache is built on request and returned by value; KiCad keeps one on the board, rebuilt when the board's drill generation or the profile's fingerprint changes. Entries are keyed by the board's item key rather than by the item's KIID, and carry their group key and whether the hole is plated, which the renderer reads to update one hole's marks.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which mark each hole carries, resolved from the board's drill symbol profile.

use std::collections::{BTreeMap, BTreeSet};

use lf_geom::{EdaAngle, Vector2I};

use crate::design_settings::{
    DrillMarkMode, DrillMarkPolicy, DrillSymbolAssignment, DrillSymbolProfile,
};
use crate::drill_chart_model::{DrillChartGroup, DrillChartTotals, build_drill_chart};
use crate::drill_enumerator::{
    enumerate_drill_operations, enumerate_drill_spans, enumerate_hole_operations,
};
use crate::drill_markers::curated_shape_count;
use crate::drill_operation::{DrillOpKind, DrillOperation, DrillQuery};
use crate::kiid::ItemId;
use crate::padstack::DrillSpan;
use crate::pcb_drill_chart::DrillChartFilter;
use crate::{Board, BoardChild, BoardItem, DrillMap, Footprint, LayerSet, PcbLayerId};

/// `AssignDrillSymbols`: gives every group a mark, keeping the ones the profile records when
/// it freezes them; new groups take the lowest mark nobody uses. `profile` gains the
/// assignments it lacked.
pub fn assign_drill_symbols(groups: &mut [DrillChartGroup], profile: &mut DrillSymbolProfile) {
    let keys: Vec<&str> = groups.iter().map(|g| g.symbol_key.as_str()).collect();
    let assigned = assign_marks(&keys, profile);
    for (group, assignment) in groups.iter_mut().zip(assigned) {
        group.symbol = assignment;
    }
}

/// The marks `AssignDrillSymbols` gives groups with `keys`, taken in order.
pub fn assign_symbols_for_keys<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    profile: &DrillSymbolProfile,
) -> BTreeMap<String, DrillSymbolAssignment> {
    let keys: Vec<&str> = keys.into_iter().collect();
    let mut profile = profile.clone();
    let assigned = assign_marks(&keys, &mut profile);
    keys.into_iter().map(str::to_string).zip(assigned).collect()
}

fn assign_marks(keys: &[&str], profile: &mut DrillSymbolProfile) -> Vec<DrillSymbolAssignment> {
    let shape_count = curated_shape_count();
    let mut used_shapes: BTreeSet<i32> = BTreeSet::new();
    let mut used_letters: BTreeSet<String> = BTreeSet::new();
    let mut symbols = vec![DrillSymbolAssignment::default(); keys.len()];

    if profile.freeze_assignments {
        for (key, symbol) in keys.iter().zip(symbols.iter_mut()) {
            if let Some(existing) = profile.assignment(key) {
                *symbol = existing.clone();
                match existing.mark_mode {
                    DrillMarkMode::Shape => {
                        used_shapes.insert(existing.shape_index);
                    }
                    DrillMarkMode::Letter => {
                        used_letters.insert(existing.letter.clone());
                    }
                    DrillMarkMode::SizeText => {}
                }
            }
        }
    }

    let next_letter = |used: &BTreeSet<String>| -> String {
        for i in 0..26 * 27 {
            let candidate = if i < 26 {
                char::from(b'A' + i as u8).to_string()
            } else {
                let first = char::from(b'A' + (i / 26) as u8 - 1);
                let second = char::from(b'A' + (i % 26) as u8);
                format!("{first}{second}")
            };
            if !used.contains(&candidate) {
                return candidate;
            }
        }
        "?".to_string()
    };

    for (key, symbol) in keys.iter().zip(symbols.iter_mut()) {
        if profile.freeze_assignments && profile.assignment(key).is_some() {
            continue;
        }
        let mut assignment = DrillSymbolAssignment::default();
        match profile.mark_policy {
            DrillMarkPolicy::SizeText => assignment.mark_mode = DrillMarkMode::SizeText,
            DrillMarkPolicy::Letters => {
                assignment.mark_mode = DrillMarkMode::Letter;
                assignment.letter = next_letter(&used_letters);
                used_letters.insert(assignment.letter.clone());
            }
            DrillMarkPolicy::Shapes | DrillMarkPolicy::ShapesThenLetters => {
                let shape = (0..shape_count).find(|i| !used_shapes.contains(i));
                if let Some(shape) = shape {
                    assignment.mark_mode = DrillMarkMode::Shape;
                    assignment.shape_index = shape;
                    used_shapes.insert(shape);
                } else if profile.mark_policy == DrillMarkPolicy::ShapesThenLetters {
                    assignment.mark_mode = DrillMarkMode::Letter;
                    assignment.letter = next_letter(&used_letters);
                    used_letters.insert(assignment.letter.clone());
                } else {
                    // Out of distinguishable shapes: reuse from the start rather than draw
                    // nothing.
                    assignment.mark_mode = DrillMarkMode::Shape;
                    assignment.shape_index = 0;
                }
            }
        }
        profile
            .assignments
            .insert((*key).to_string(), assignment.clone());
        *symbol = assignment;
    }
    symbols
}

/// `ResolveDrillSymbols`: the mark every group carries, assigned on a copy of the profile so
/// the board is left as it is.
pub fn resolve_drill_symbols(board: &Board) -> BTreeMap<String, DrillSymbolAssignment> {
    let mut profile = board.design_settings.drill_symbol_profile.clone();
    let (mut groups, _) = build_drill_chart(
        &profile,
        board,
        &enumerate_drill_spans(board),
        &DrillChartFilter::default(),
    );
    assign_drill_symbols(&mut groups, &mut profile);
    groups
        .into_iter()
        .map(|g| (g.symbol_key, g.symbol))
        .collect()
}

/// `DRILL_SYMBOL_ENTRY`: one drawable mark, with what the renderer needs to place it.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillSymbolEntry {
    pub symbol: DrillSymbolAssignment,
    /// `GroupKeyString`: the group the mark's hole falls in, whose mark `symbol` is.
    pub group_key: String,
    pub not_plated: bool,
    pub span: DrillSpan,
    /// Where the mark is drawn: the hole itself.
    pub position: Vector2I,
    pub kind: DrillOpKind,
    pub diameter: i32,
    pub size_xy: Vector2I,
    pub orientation: EdaAngle,
    pub is_slot: bool,
}

/// `ResolveDrillSymbolsByItem`: the marks keyed by the pad or via that owns the holes. A
/// backdrilled via owns several.
pub fn resolve_drill_symbols_by_item(
    board: &Board,
    resolved: &BTreeMap<String, DrillSymbolAssignment>,
) -> BTreeMap<ItemId, Vec<DrillSymbolEntry>> {
    let profile = &board.design_settings.drill_symbol_profile;
    let mut by_item: BTreeMap<ItemId, Vec<DrillSymbolEntry>> = BTreeMap::new();
    for span in enumerate_drill_spans(board) {
        let query = DrillQuery {
            span,
            merge_pth_npth: true,
            ..DrillQuery::default()
        };
        for op in enumerate_drill_operations(board, &query) {
            let Some(symbol) = resolved.get(&profile.group_key_string(&op)) else {
                continue;
            };
            by_item.entry(op.source).or_default().push(symbol_entry(
                &op,
                span,
                symbol.clone(),
                profile,
            ));
        }
    }
    by_item
}

fn symbol_entry(
    op: &DrillOperation,
    span: DrillSpan,
    symbol: DrillSymbolAssignment,
    profile: &DrillSymbolProfile,
) -> DrillSymbolEntry {
    DrillSymbolEntry {
        symbol,
        group_key: profile.group_key_string(op),
        not_plated: op.not_plated,
        span,
        position: op.position,
        kind: op.kind,
        diameter: op.diameter,
        size_xy: op.size_xy,
        orientation: op.orientation,
        is_slot: op.is_slot,
    }
}

/// The marks of one pad's or via's holes, as `ResolveDrillSymbolsByItem` lists them, but
/// without their marks assigned: each entry holds the default `symbol` and its group key.
/// `footprint` is the pad's footprint.
pub fn resolve_hole_entries(
    board: &Board,
    id: &ItemId,
    footprint: Option<&Footprint>,
) -> Vec<DrillSymbolEntry> {
    let profile = &board.design_settings.drill_symbol_profile;
    enumerate_hole_operations(board, id, footprint)
        .into_iter()
        .map(|(span, op)| symbol_entry(&op, span, DrillSymbolAssignment::default(), profile))
        .collect()
}

/// `DRILL_SYMBOL_CACHE`: everything the renderers need to draw drill symbols, resolved once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrillSymbolCache {
    pub by_group: BTreeMap<String, DrillSymbolAssignment>,
    pub by_item: BTreeMap<ItemId, Vec<DrillSymbolEntry>>,
    pub totals: DrillChartTotals,
    /// `m_HoleExtent`: `[x_min, y_min, x_max, y_max]` of every hole that carries a mark.
    pub hole_extent: Option<[i32; 4]>,
}

/// `BOARD::DrillSymbolCache`, built afresh.
pub fn drill_symbol_cache(board: &Board) -> DrillSymbolCache {
    let by_group = resolve_drill_symbols(board);
    let by_item = resolve_drill_symbols_by_item(board, &by_group);
    let (_, totals) = build_drill_chart(
        &board.design_settings.drill_symbol_profile,
        board,
        &enumerate_drill_spans(board),
        &DrillChartFilter::default(),
    );
    let mut hole_extent: Option<[i32; 4]> = None;
    for entry in by_item.values().flatten() {
        let p = entry.position;
        hole_extent = Some(match hole_extent {
            None => [p.x, p.y, p.x, p.y],
            Some([x0, y0, x1, y1]) => [x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)],
        });
    }
    DrillSymbolCache {
        by_group,
        by_item,
        totals,
        hole_extent,
    }
}

/// The board's drill maps, in board order, with their keys.
pub fn drill_maps(board: &Board) -> impl Iterator<Item = (ItemId, &DrillMap)> {
    board.children.iter().filter_map(|c| match c {
        BoardChild::Item(id) => match board.item(id) {
            Some(BoardItem::DrillMap(map)) => Some((*id, map.as_ref())),
            _ => None,
        },
        _ => None,
    })
}

/// `BOARD::DrillMapsOnLayer`.
pub fn drill_maps_on_layer(board: &Board, layer: PcbLayerId) -> Vec<&DrillMap> {
    drill_maps(board)
        .filter(|(_, m)| m.layer == layer)
        .map(|(_, m)| m)
        .collect()
}

/// `BOARD::DrillSymbolLayers` as `RefreshDrillSymbolLayers` sets it: the layers some drill
/// map is on.
pub fn drill_symbol_layers(board: &Board) -> LayerSet {
    let mut layers = LayerSet::new();
    for (_, map) in drill_maps(board) {
        layers.set(map.layer);
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_settings::DrillSymbolProfile;
    use crate::drill_operation::DrillOperation;

    fn group(key: &str) -> DrillChartGroup {
        DrillChartGroup::first(
            key.to_string(),
            &DrillOperation::new(ItemId::default()),
            None,
        )
    }

    #[test]
    fn frozen_marks_stay_and_new_groups_take_the_lowest_free_shape() {
        let mut profile = DrillSymbolProfile::default();
        profile.assignments.insert(
            "b".to_string(),
            DrillSymbolAssignment {
                shape_index: 0,
                ..DrillSymbolAssignment::default()
            },
        );
        let mut groups = vec![group("a"), group("b"), group("c")];
        assign_drill_symbols(&mut groups, &mut profile);
        let shapes: Vec<i32> = groups.iter().map(|g| g.symbol.shape_index).collect();
        assert_eq!(shapes, [1, 0, 2]);
        assert_eq!(profile.assignments.len(), 3);
    }

    #[test]
    fn letters_run_on_past_z() {
        let mut profile = DrillSymbolProfile {
            mark_policy: DrillMarkPolicy::Letters,
            ..DrillSymbolProfile::default()
        };
        let mut groups: Vec<DrillChartGroup> = (0..28).map(|i| group(&format!("{i:02}"))).collect();
        assign_drill_symbols(&mut groups, &mut profile);
        assert_eq!(groups[0].symbol.letter, "A");
        assert_eq!(groups[25].symbol.letter, "Z");
        assert_eq!(groups[26].symbol.letter, "AA");
        assert_eq!(groups[27].symbol.letter, "AB");
    }

    #[test]
    fn group_keys_follow_the_profile() {
        let profile = DrillSymbolProfile::default();
        let mut op = DrillOperation::new(ItemId::default());
        op.diameter = 300_000;
        op.size_xy = Vector2I::new(300_000, 300_000);
        assert_eq!(
            profile.group_key_string(&op),
            "v1|d300000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0"
        );
    }
}
