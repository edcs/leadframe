// Ported from KiCad: pcbnew/drill/drill_chart_model.cpp, pcbnew/drill/drill_chart_model.h @ 717864d
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `DRILL_CHART_MODEL`: the board's drill operations turned into chart rows for one symbol
//! profile.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use lf_geom::Vector2I;

use crate::design_settings::{DrillSymbolAssignment, DrillSymbolProfile, DrillTolerance};
use crate::drill_enumerator::enumerate_drill_operations;
use crate::drill_operation::{
    DrillOpKind, DrillOperation, DrillPostMachining, DrillQuery, HoleAttribute,
};
use crate::kiid::ItemId;
use crate::padstack::DrillSpan;
use crate::pcb_drill_chart::DrillChartFilter;
use crate::{Board, PcbLayerId};

/// `DRILL_CHART_GROUP`: one chart row.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillChartGroup {
    /// `m_Key`: the row's identity.
    pub key: String,
    /// `m_SymbolKey`: the identity of the symbol, under the profile's grouping.
    pub symbol_key: String,
    pub diameter: i32,
    pub size_xy: Vector2I,
    pub is_slot: bool,
    pub not_plated: bool,
    pub top_layer: PcbLayerId,
    pub bottom_layer: PcbLayerId,
    pub kind: DrillOpKind,
    pub attribute: HoleAttribute,
    pub stub_length: Option<i32>,
    pub filled: bool,
    pub capped: bool,
    pub top_covered: bool,
    pub bottom_covered: bool,
    pub top_plugged: bool,
    pub bottom_plugged: bool,
    pub top_tented: bool,
    pub bottom_tented: bool,
    pub front_post_machining: DrillPostMachining,
    pub back_post_machining: DrillPostMachining,
    /// `m_Tolerance`: plating and operation only split rows when the profile groups by them,
    /// so members can disagree.
    pub tolerance: Option<DrillTolerance>,
    /// `m_ToleranceVaries`.
    pub tolerance_varies: bool,
    pub operation_count: i32,
    pub site_count: i32,
    pub slot_count: i32,
    pub symbol: DrillSymbolAssignment,
    pub members: Vec<(ItemId, DrillOpKind)>,
    /// Distinct hole locations.
    pub sites: Vec<Vector2I>,
}

impl DrillChartGroup {
    /// A new row taking its description from its first operation.
    pub(crate) fn first(
        key: String,
        op: &DrillOperation,
        tolerance: Option<DrillTolerance>,
    ) -> DrillChartGroup {
        DrillChartGroup {
            symbol_key: key.clone(),
            key,
            diameter: op.diameter,
            size_xy: op.size_xy,
            is_slot: op.is_slot,
            not_plated: op.not_plated,
            top_layer: op.top_layer,
            bottom_layer: op.bottom_layer,
            kind: op.kind,
            attribute: op.attribute,
            stub_length: op.stub_length,
            filled: op.filled,
            capped: op.capped,
            top_covered: op.top_covered,
            bottom_covered: op.bottom_covered,
            top_plugged: op.top_plugged,
            bottom_plugged: op.bottom_plugged,
            top_tented: op.top_tented,
            bottom_tented: op.bottom_tented,
            front_post_machining: op.front_post_machining,
            back_post_machining: op.back_post_machining,
            tolerance,
            tolerance_varies: false,
            operation_count: 0,
            site_count: 0,
            slot_count: 0,
            symbol: DrillSymbolAssignment::default(),
            members: Vec::new(),
            sites: Vec::new(),
        }
    }
}

/// `DRILL_CHART_TOTALS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrillChartTotals {
    pub operations: i32,
    pub sites: i32,
    pub groups: i32,
}

/// `matchesFilter`: whether one operation belongs in a chart carrying `filter`.
fn matches_filter(op: &DrillOperation, filter: &DrillChartFilter) -> bool {
    if op.not_plated && !filter.non_plated {
        return false;
    }
    if !op.not_plated && !filter.plated {
        return false;
    }
    if op.is_slot && !filter.slots {
        return false;
    }
    if op.kind != DrillOpKind::PrimaryDrill && !filter.backdrills {
        return false;
    }
    if op.attribute == HoleAttribute::PadCastellated && !filter.castellated {
        return false;
    }
    let is_via = matches!(
        op.attribute,
        HoleAttribute::ViaThrough | HoleAttribute::ViaBuried
    );
    !(is_via && !filter.vias)
}

/// `DRILL_CHART_MODEL::Build`: the rows for `spans`, plated then non-plated per span, keeping
/// the operations `filter` lets through; sorted plated first, then by diameter, then by key.
pub fn build_drill_chart(
    profile: &DrillSymbolProfile,
    board: &Board,
    spans: &[DrillSpan],
    filter: &DrillChartFilter,
) -> (Vec<DrillChartGroup>, DrillChartTotals) {
    let mut by_key: BTreeMap<String, DrillChartGroup> = BTreeMap::new();
    let mut sites_by_key: BTreeMap<String, BTreeSet<(i32, i32)>> = BTreeMap::new();
    let mut collect = |query: &DrillQuery| {
        for op in enumerate_drill_operations(board, query) {
            if !matches_filter(&op, filter) {
                continue;
            }
            let key = profile.group_key_string(&op);
            let tolerance = profile.tolerance_for_operation(&op);
            let group = match by_key.entry(key.clone()) {
                Entry::Vacant(e) => e.insert(DrillChartGroup::first(key.clone(), &op, tolerance)),
                Entry::Occupied(e) => {
                    let group = e.into_mut();
                    if tolerance != group.tolerance {
                        group.tolerance_varies = true;
                    }
                    group
                }
            };
            group.operation_count += 1;
            if op.is_slot {
                group.slot_count += 1;
            }
            group.members.push(op.id());
            sites_by_key
                .entry(key)
                .or_default()
                .insert((op.position.x, op.position.y));
        }
    };
    for span in spans {
        collect(&DrillQuery {
            span: *span,
            ..DrillQuery::default()
        });
        collect(&DrillQuery {
            span: *span,
            non_plated_only: true,
            ..DrillQuery::default()
        });
    }

    let mut totals = DrillChartTotals::default();
    let mut all_sites = BTreeSet::new();
    let mut groups = Vec::with_capacity(by_key.len());
    for (key, mut group) in by_key {
        let sites = sites_by_key.remove(&key).unwrap_or_default();
        group.site_count = sites.len() as i32;
        group.sites = sites.iter().map(|&(x, y)| Vector2I::new(x, y)).collect();
        all_sites.extend(sites);
        totals.operations += group.operation_count;
        groups.push(group);
    }
    totals.sites = all_sites.len() as i32;
    totals.groups = groups.len() as i32;
    groups.sort_by(|a, b| {
        a.not_plated
            .cmp(&b.not_plated)
            .then(a.diameter.cmp(&b.diameter))
            .then(a.key.cmp(&b.key))
    });
    (groups, totals)
}
