// Ported from KiCad: pcbnew/board_stackup_manager/panel_board_finish.cpp (PANEL_SETUP_BOARD_FINISH::viaProtectionControls, synchronizeWithBoard, enableViaProtection, onViaProtectionChanged, TransferDataFromWindow), pcbnew/board_stackup_manager/panel_board_finish_base.cpp (the labels and choices), pcbnew/via_protection_rules.h (CapAllowed, PlugAllowed, CoverAllowed), pcbnew/dialogs/dialog_board_setup.cpp (onPageChanged: showing Board Finish builds Physical Stackup) @ 717864d
// Deliberate differences: the via protection check boxes are fields of their own: the label and, for those with a front and a back, the side (`plug_vias_front`). One the others rule out (a cap without a fill, a plug of a filled hole, a cover over an open hole) can't be set: the panel greys it out, so it is refused, naming the rule. A stored one that a change rules out is cleared, as the panel clears it when a box is clicked; one that no change touches is kept, as the panel only greys it. Showing this page builds Physical Stackup, which stores its stackup at OK: a change here stores the stackup as that page shows it too, so a board with no stackup gets one. A change that leaves the page's values as they were makes no revision, where KiCad's OK would still store the stackup.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Board Stackup > Board Finish: the copper finish, the board's edges, and how its
//! vias are protected (IPC-4761).

use lf_board::BoardDesignSettings;
use lf_board::EdgeConnectorConstraints;
use lf_board::board_stackup::COPPER_FINISHES;
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, physical_stackup};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct BoardFinish;

const NAME: &str = "board_finish";

/// "Edge card connectors:" choices.
const EDGE_CONNECTORS: &[&str] = &["None", "Yes", "Yes, bevelled"];

/// The via protection check boxes, in `viaProtectionControls`' order.
const VIA_PROTECTION: &[&str] = &[
    "fill_vias",
    "cap_vias",
    "plug_vias_front",
    "plug_vias_back",
    "tent_vias_front",
    "tent_vias_back",
    "cover_vias_front",
    "cover_vias_back",
];

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// The via protection settings, in [`VIA_PROTECTION`]'s order.
fn flags(bds: &BoardDesignSettings) -> [bool; 8] {
    [
        bds.fill_vias,
        bds.cap_vias,
        bds.plug_vias_front,
        bds.plug_vias_back,
        bds.tent_vias_front,
        bds.tent_vias_back,
        bds.cover_vias_front,
        bds.cover_vias_back,
    ]
}

fn set_flags(bds: &mut BoardDesignSettings, f: [bool; 8]) {
    [
        bds.fill_vias,
        bds.cap_vias,
        bds.plug_vias_front,
        bds.plug_vias_back,
        bds.tent_vias_front,
        bds.tent_vias_back,
        bds.cover_vias_front,
        bds.cover_vias_back,
    ] = f;
}

/// `enableViaProtection`: which boxes the others leave enabled, with the rule that greys each.
fn enabled(f: &[bool; 8]) -> [Option<&'static str>; 8] {
    const CAP: &str = "a cap is copper plated over a filled hole, so it needs fill_vias";
    const PLUG: &str = "a plug is a partial fill from one side, and a filled hole has nothing \
                        left to plug";
    const COVER: &str = "a cover is a second coat over a tent, a plug or a fill, and IPC-4761 \
                         has no cover over an open hole";
    let filled = f[0];
    let cover = |tented: bool, plugged: bool| (!(filled || tented || plugged)).then_some(COVER);
    [
        None,
        (!filled).then_some(CAP),
        filled.then_some(PLUG),
        filled.then_some(PLUG),
        None,
        None,
        cover(f[4], f[2]),
        cover(f[5], f[3]),
    ]
}

/// The page's values: the finish, the edge choice, the plating and the via protection.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    finish: &'static str,
    edge: usize,
    plated: bool,
    flags: [bool; 8],
}

impl Shown {
    /// `synchronizeWithBoard`.
    fn of(bds: &BoardDesignSettings) -> Shown {
        let stackup = &bds.stackup;
        Shown {
            finish: stackup.finish_through_page(),
            edge: stackup.edge_connector_constraints as usize,
            plated: stackup.edge_plating,
            flags: flags(bds),
        }
    }
}

impl SetupPage for BoardFinish {
    const NAME: &'static str = NAME;

    fn get(doc: &Document) -> Value {
        let shown = Shown::of(&doc.board.design_settings);
        let mut fields = Map::new();
        fields.insert("plated_board_edge".into(), json!(shown.plated));
        fields.insert("copper_finish".into(), json!(shown.finish));
        fields.insert(
            "edge_card_connectors".into(),
            json!(EDGE_CONNECTORS[shown.edge]),
        );
        for (field, on) in VIA_PROTECTION.iter().zip(shown.flags) {
            fields.insert((*field).into(), json!(on));
        }
        Value::Object(fields)
    }

    /// The boxes as given (`onViaProtectionChanged`), then `TransferDataFromWindow`, with
    /// Physical Stackup's.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let known: Vec<&str> = ["plated_board_edge", "copper_finish", "edge_card_connectors"]
            .into_iter()
            .chain(VIA_PROTECTION.iter().copied())
            .collect();
        let fields = fields_of(NAME, fields, &known)?;
        let flag = |field: &str| -> Result<Option<bool>, ApiError> {
            fields
                .get(field)
                .map(|v| {
                    v.as_bool()
                        .ok_or_else(|| invalid(format!("{field} must be true or false")))
                })
                .transpose()
        };
        let choice = |field: &str, choices: &[&'static str]| -> Result<Option<usize>, ApiError> {
            fields
                .get(field)
                .map(|v| {
                    choices
                        .iter()
                        .position(|c| Some(*c) == v.as_str())
                        .ok_or_else(|| {
                            invalid(format!("{field} must be one of {}", choices.join(", ")))
                        })
                })
                .transpose()
        };

        let bds = &doc.board.design_settings;
        let old = Shown::of(bds);
        let mut new = old.clone();
        if let Some(at) = choice("copper_finish", COPPER_FINISHES)? {
            new.finish = COPPER_FINISHES[at];
        }
        if let Some(at) = choice("edge_card_connectors", EDGE_CONNECTORS)? {
            new.edge = at;
        }
        if let Some(v) = flag("plated_board_edge")? {
            new.plated = v;
        }
        let mut given = [false; 8];
        for (n, field) in VIA_PROTECTION.iter().enumerate() {
            if let Some(v) = flag(field)? {
                new.flags[n] = v;
                given[n] = true;
            }
        }
        if new.flags != old.flags {
            let greyed = enabled(&new.flags);
            for n in 0..VIA_PROTECTION.len() {
                if let Some(rule) = greyed[n]
                    && new.flags[n]
                {
                    // A box given as it was stored, as when the page read is given back, is
                    // not a choice the call makes.
                    if given[n] && !old.flags[n] {
                        return Err(invalid(format!(
                            "{} can't be set: {rule}",
                            VIA_PROTECTION[n]
                        )));
                    }
                    // A choice just ruled out is cleared; a stored one is only greyed.
                    new.flags[n] = false;
                }
            }
        }
        if new == old {
            return Ok(StagedSetup::default());
        }

        let mut after = doc.board.setup();
        physical_stackup::store_unedited(doc, &mut after);
        let bds = &mut after.design_settings;
        bds.stackup.finish_type = new.finish.to_string();
        bds.stackup.edge_connector_constraints = match new.edge {
            0 => EdgeConnectorConstraints::None,
            1 => EdgeConnectorConstraints::InUse,
            _ => EdgeConnectorConstraints::Bevelled,
        };
        bds.stackup.edge_plating = new.plated;
        set_flags(bds, new.flags);
        Ok(StagedSetup {
            board: Some(after),
            ..StagedSetup::default()
        })
    }
}
