// Ported from KiCad: pcbnew/drill/drill_enumerator.cpp, pcbnew/drill/drill_enumerator.h, pcbnew/pcb_track.cpp (PCB_VIA's Resolve*Mode for tenting, covering, plugging, capping and filling), pcbnew/pad.cpp (PAD::IsRoundDrill, PAD::HasHole) @ 717864d
// Deliberate differences: `enumerate_hole_operations` lists one pad's or via's operations without walking the board, which KiCad has no counterpart for. A via's drill comes from the board's default net class when the via has none, as `PCB_VIA::GetDrillValue` reads it without the project's class assignments.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one place that decides what the board's holes are.

use std::collections::BTreeSet;

use crate::drill_operation::{
    DrillLayerPair, DrillOpKind, DrillOperation, DrillPostMachining, DrillQuery, HoleAttribute,
};
use crate::kiid::ItemId;
use crate::pad::{PadAttrib, PadProp};
use crate::padstack::{DrillProps, DrillShape, DrillSpan};
use crate::{Board, BoardChild, BoardItem, Footprint, Pad, PcbLayerId, Via};
use lf_geom::EdaAngle;

const THROUGH: DrillLayerPair = (PcbLayerId::F_CU, PcbLayerId::B_CU);

/// `isBackdrillSet`.
fn is_backdrill_set(board: &Board, drill: &DrillProps) -> bool {
    if drill.start == PcbLayerId::UNDEFINED || drill.end == PcbLayerId::UNDEFINED {
        return false;
    }
    if !board.layers.is_enabled(drill.start) || !board.layers.is_enabled(drill.end) {
        return false;
    }
    drill.size.x > 0 || drill.size.y > 0
}

/// `backdrillOperation`: the operation a backdrill makes in `span`, if it is that span's.
fn backdrill_operation(
    board: &Board,
    drill: &DrillProps,
    kind: DrillOpKind,
    span: &DrillSpan,
    source: ItemId,
) -> Option<DrillOperation> {
    if !is_backdrill_set(board, drill)
        || drill.start != span.start_layer
        || drill.end != span.end_layer
    {
        return None;
    }
    let mut op = DrillOperation::new(source);
    op.kind = kind;
    op.not_plated = true;
    op.top_layer = span.top_layer();
    op.bottom_layer = span.bottom_layer();
    op.drill_start = drill.start;
    op.drill_end = drill.end;
    op.size_xy = drill.size;
    op.diameter = drill.size.x;
    if drill.size.y > 0 {
        op.diameter = if op.diameter > 0 {
            op.diameter.min(drill.size.y)
        } else {
            drill.size.y
        };
    }
    op.is_slot = drill.shape != DrillShape::Circle && drill.size.x != drill.size.y;
    op.stub_length = Some(
        board
            .stackup_or_default()
            .drill_depth(drill.start, drill.end),
    );
    Some(op)
}

/// `PCB_VIA::Resolve*Mode`: a padstack override, or the board's setting.
fn resolve(local: Option<bool>, board: bool) -> bool {
    local.unwrap_or(board)
}

/// `enumerateVia`.
fn enumerate_via(
    id: ItemId,
    via: &Via,
    board: &Board,
    query: &DrillQuery,
    out: &mut Vec<DrillOperation>,
) {
    let span = &query.span;
    let ps = &via.padstack;
    if span.is_backdrill {
        for (drill, kind) in [
            (&ps.secondary_drill, DrillOpKind::SecondaryDrill),
            (&ps.tertiary_drill, DrillOpKind::TertiaryDrill),
        ] {
            let Some(mut op) = backdrill_operation(board, drill, kind, span, id) else {
                continue;
            };
            op.attribute = HoleAttribute::ViaBackdrill;
            op.orientation = EdaAngle::ANGLE_0;
            op.position = via.position;
            // Backdrills remove the via barrel, so via surface protection is not inherited.
            op.filled = drill.is_filled.unwrap_or(false);
            op.capped = drill.is_capped.unwrap_or(false);
            out.push(op);
        }
        return;
    }

    let class = &board.design_settings.net_settings.default_netclass;
    let hole_size = via.drill_value((class.via_drill, class.microvia_drill));
    if hole_size == 0 {
        return;
    }
    let (top, bottom) = via.layer_pair();
    if (top, bottom) != span.pair() && (bottom, top) != span.pair() {
        return;
    }
    let ds = &board.design_settings;
    let mut op = DrillOperation::new(id);
    op.attribute = if span.pair() == THROUGH {
        HoleAttribute::ViaThrough
    } else {
        HoleAttribute::ViaBuried
    };
    op.orientation = EdaAngle::ANGLE_0;
    op.diameter = hole_size;
    op.not_plated = false;
    op.size_xy = lf_geom::Vector2I::new(hole_size, hole_size);
    op.position = via.position;
    op.top_layer = top;
    op.bottom_layer = bottom;
    op.filled = resolve(ps.drill.is_filled, ds.fill_vias);
    op.capped = resolve(ps.drill.is_capped, ds.cap_vias);
    if op.top_layer == PcbLayerId::F_CU {
        op.top_covered = resolve(ps.front_outer.has_covering, ds.cover_vias_front);
        op.top_plugged = resolve(ps.front_outer.has_plugging, ds.plug_vias_front);
        op.top_tented = resolve(ps.front_outer.has_solder_mask, ds.tent_vias_front);
    }
    if op.bottom_layer == PcbLayerId::B_CU {
        op.bottom_covered = resolve(ps.back_outer.has_covering, ds.cover_vias_back);
        op.bottom_plugged = resolve(ps.back_outer.has_plugging, ds.plug_vias_back);
        op.bottom_tented = resolve(ps.back_outer.has_solder_mask, ds.tent_vias_back);
    }
    op.front_post_machining = DrillPostMachining::from_padstack(&ps.front_post_machining);
    op.back_post_machining = DrillPostMachining::from_padstack(&ps.back_post_machining);
    op.drill_start = ps.drill.start;
    op.drill_end = bottom;
    out.push(op);
}

/// `PAD::IsRoundDrill`.
fn is_round_drill(pad: &Pad, fp: &Footprint) -> bool {
    let size = pad.drill_size(Some(&fp.transform));
    match pad.padstack.drill.shape {
        DrillShape::Circle => true,
        DrillShape::Oblong => size.x == size.y,
        DrillShape::Undefined => false,
    }
}

/// `enumeratePad`.
fn enumerate_pad(
    id: ItemId,
    pad: &Pad,
    fp: &Footprint,
    board: &Board,
    query: &DrillQuery,
    out: &mut Vec<DrillOperation>,
) {
    let t = Some(&fp.transform);
    if query.span.is_backdrill {
        let ps = &pad.padstack;
        for (drill, kind) in [
            (&ps.secondary_drill, DrillOpKind::SecondaryDrill),
            (&ps.tertiary_drill, DrillOpKind::TertiaryDrill),
        ] {
            let Some(mut op) = backdrill_operation(board, drill, kind, &query.span, id) else {
                continue;
            };
            op.attribute = HoleAttribute::PadBackdrill;
            op.position = pad.position(t);
            op.orientation = pad.orientation(t);
            out.push(op);
        }
        return;
    }

    if !query.merge_pth_npth {
        let npth = pad.attribute() == PadAttrib::Npth;
        if !query.non_plated_only && npth {
            return;
        }
        if query.non_plated_only && !npth {
            return;
        }
    }
    let drill = pad.drill_size(t);
    if drill.x == 0 {
        return;
    }
    let mut op = DrillOperation::new(id);
    op.not_plated = pad.attribute() == PadAttrib::Npth;
    op.attribute = if op.not_plated {
        HoleAttribute::Mechanical
    } else if pad.property == PadProp::Castellated {
        HoleAttribute::PadCastellated
    } else if pad.property == PadProp::Pressfit {
        HoleAttribute::PadPressfit
    } else {
        HoleAttribute::Pad
    };
    op.orientation = pad.orientation(t);
    op.diameter = drill.x.min(drill.y);
    // `HasHole() && !IsRoundDrill()`.
    op.is_slot = drill.x > 0 && drill.y > 0 && !is_round_drill(pad, fp);
    op.size_xy = drill;
    op.position = pad.position(t);
    op.bottom_layer = PcbLayerId::B_CU;
    op.top_layer = PcbLayerId::F_CU;
    op.front_post_machining = DrillPostMachining::from_padstack(&pad.padstack.front_post_machining);
    op.back_post_machining = DrillPostMachining::from_padstack(&pad.padstack.back_post_machining);
    out.push(op);
}

/// The board's top-level items of one kind, in board order.
fn top_level(board: &Board) -> impl Iterator<Item = (ItemId, &BoardItem)> {
    board.children.iter().filter_map(|c| match c {
        BoardChild::Item(id) => board.item(id).map(|item| (*id, item)),
        _ => None,
    })
}

/// `BOARD::Tracks()`, keeping the vias.
fn vias(board: &Board) -> impl Iterator<Item = (ItemId, &Via)> {
    top_level(board).filter_map(|(id, item)| match item {
        BoardItem::Via(via) => Some((id, via.as_ref())),
        _ => None,
    })
}

/// Every footprint's pads, footprint by footprint.
fn pads(board: &Board) -> impl Iterator<Item = (ItemId, &Pad, &Footprint)> {
    top_level(board)
        .filter_map(|(_, item)| match item {
            BoardItem::Footprint(fp) => Some(fp.as_ref()),
            _ => None,
        })
        .flat_map(move |fp| {
            fp.pads.iter().filter_map(move |id| match board.item(id) {
                Some(BoardItem::Pad(pad)) => Some((*id, pad.as_ref(), fp)),
                _ => None,
            })
        })
}

/// `EnumerateDrillOperations`: the operations `query` selects, in board order (vias, then
/// pads footprint by footprint).
pub fn enumerate_drill_operations(board: &Board, query: &DrillQuery) -> Vec<DrillOperation> {
    let mut operations = Vec::new();
    if !query.non_plated_only {
        for (id, via) in vias(board) {
            enumerate_via(id, via, board, query, &mut operations);
        }
    }
    if query.span.is_backdrill || query.span.pair() == THROUGH {
        for (id, pad, fp) in pads(board) {
            enumerate_pad(id, pad, fp, board, query, &mut operations);
        }
    }
    operations
}

/// `EnumerateDrillOperations` for one pad or via, over the spans `EnumerateDrillSpans` would
/// give it: each span with the operations the item makes in it, in
/// the order the whole-board enumeration reaches them. `footprint` is the pad's footprint.
pub fn enumerate_hole_operations(
    board: &Board,
    id: &ItemId,
    footprint: Option<&Footprint>,
) -> Vec<(DrillSpan, DrillOperation)> {
    let mut out = Vec::new();
    match board.item(id) {
        Some(BoardItem::Via(via)) => {
            let mut unique = BTreeSet::new();
            let (top, bottom) = via.layer_pair();
            if (top, bottom) != THROUGH {
                unique.insert(DrillSpan::new(top, bottom, false, false));
            }
            for drill in [&via.padstack.secondary_drill, &via.padstack.tertiary_drill] {
                if is_backdrill_set(board, drill) {
                    unique.insert(DrillSpan::new(drill.start, drill.end, true, false));
                }
            }
            let mut spans = vec![DrillSpan::default()];
            spans.extend(
                unique
                    .into_iter()
                    .filter(|s| s.is_backdrill || s.pair() != THROUGH),
            );
            for span in spans {
                let query = DrillQuery {
                    span,
                    merge_pth_npth: true,
                    ..DrillQuery::default()
                };
                let mut ops = Vec::new();
                enumerate_via(*id, via, board, &query, &mut ops);
                out.extend(ops.into_iter().map(|op| (span, op)));
            }
        }
        Some(BoardItem::Pad(pad)) => {
            if let Some(fp) = footprint {
                let mut unique = BTreeSet::new();
                for drill in [&pad.padstack.secondary_drill, &pad.padstack.tertiary_drill] {
                    if is_backdrill_set(board, drill) {
                        unique.insert(DrillSpan::new(drill.start, drill.end, true, false));
                    }
                }
                let mut spans = vec![DrillSpan::default()];
                spans.extend(unique);
                for span in spans {
                    let query = DrillQuery {
                        span,
                        merge_pth_npth: true,
                        ..DrillQuery::default()
                    };
                    let mut ops = Vec::new();
                    enumerate_pad(*id, pad, fp, board, &query, &mut ops);
                    out.extend(ops.into_iter().map(|op| (span, op)));
                }
            }
        }
        _ => {}
    }
    out
}

/// `EnumerateDrillSpans`: every drill span on the board, the through span first and the rest
/// in `DRILL_SPAN` order.
pub fn enumerate_drill_spans(board: &Board) -> Vec<DrillSpan> {
    let mut unique = BTreeSet::new();
    let add_backdrill = |drill: &DrillProps, unique: &mut BTreeSet<DrillSpan>| {
        if is_backdrill_set(board, drill) {
            unique.insert(DrillSpan::new(drill.start, drill.end, true, false));
        }
    };
    for (_, via) in vias(board) {
        let (top, bottom) = via.layer_pair();
        if (top, bottom) != THROUGH {
            unique.insert(DrillSpan::new(top, bottom, false, false));
        }
        add_backdrill(&via.padstack.secondary_drill, &mut unique);
        add_backdrill(&via.padstack.tertiary_drill, &mut unique);
    }
    for (_, pad, _) in pads(board) {
        add_backdrill(&pad.padstack.secondary_drill, &mut unique);
        add_backdrill(&pad.padstack.tertiary_drill, &mut unique);
    }
    let mut spans = vec![DrillSpan::default()];
    spans.extend(
        unique
            .into_iter()
            .filter(|s| s.is_backdrill || s.pair() != THROUGH),
    );
    spans
}
