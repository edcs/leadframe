// Ported from KiCad: pcbnew/dialogs/panel_setup_mask_and_paste.cpp (PANEL_SETUP_MASK_AND_PASTE::TransferDataToWindow, TransferDataFromWindow, firstInvalidField, writeEditedDefaults, RefreshDefaults), pcbnew/dialogs/panel_setup_mask_and_paste_base.cpp (the labels), pcbnew/board_design_settings.cpp (ValidateDesignRules' mask and paste ranges, the rules.solder_mask_to_copper_clearance parameter), include/settings/parameters.h (PARAM_SCALED::Load) @ 717864d
// Deliberate differences: the panel's one "Solder paste clearance:" box takes a distance and a percentage together ("-0.1mm - 5%"); here they are two fields, `solder_paste_clearance` in millimetres and `solder_paste_relative_clearance` in percent, the label of the ratio box the panel hides. Only the fields given are checked, so a stored value the panel would refuse doesn't block a change to another. A change that leaves every value as it was makes no revision.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Design Rules > Mask and Paste > Solder Mask/Paste: the board's solder mask and
//! paste clearances, and the project's solder mask to copper clearance.

use lf_geom::{iu_to_mm, mm_to_iu};
use serde_json::{Value, json};

use super::defaults::mm_text;
use super::{SetupPage, StagedSetup, fields_of, length_cell, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct SolderMaskPaste;

const NAME: &str = "solder_mask_paste";

const EXPANSION: &str = "solder_mask_expansion";
const MIN_WIDTH: &str = "solder_mask_minimum_web_width";
const TO_COPPER: &str = "solder_mask_to_copper_clearance";
const BRIDGES: &str = "allow_bridged_solder_mask_apertures_between_pads_within_footprints";
const PASTE: &str = "solder_paste_clearance";
const PASTE_RATIO: &str = "solder_paste_relative_clearance";

/// The project key of the solder mask to copper clearance.
const TO_COPPER_PATH: [&str; 3] = ["board", "design_settings", "rules"];
const TO_COPPER_KEY: &str = "solder_mask_to_copper_clearance";

/// `DEFAULT_SOLDERMASK_TO_COPPER_CLEARANCE` and the parameter's range, in millimetres.
const TO_COPPER_DEFAULT_MM: f64 = 0.0;
const TO_COPPER_MAX_MM: f64 = 25.0;

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// The solder mask to copper clearance the project gives, as `PARAM_SCALED::Load` reads it: the
/// default when it's missing or out of range.
fn to_copper(tree: &Value) -> i32 {
    let default = mm_to_iu(TO_COPPER_DEFAULT_MM);
    let Some(mm) = tree["board"]["design_settings"]["rules"][TO_COPPER_KEY].as_f64() else {
        return default;
    };
    let iu = (mm * 1e6).round();
    if iu < 0.0 || iu > f64::from(mm_to_iu(TO_COPPER_MAX_MM)) {
        default
    } else {
        iu as i32
    }
}

/// The page's values: the board's, and the project's clearance.
#[derive(Debug, Clone, PartialEq)]
struct Values {
    expansion: i32,
    min_width: i32,
    to_copper: i32,
    bridges: bool,
    paste: i32,
    paste_ratio: f64,
}

impl Values {
    fn of(doc: &Document) -> Values {
        let bds = &doc.board.design_settings;
        Values {
            expansion: bds.solder_mask_expansion,
            min_width: bds.solder_mask_min_width,
            to_copper: to_copper(doc.project().settings()),
            bridges: bds.allow_soldermask_bridges_in_fps,
            paste: bds.solder_paste_margin,
            paste_ratio: bds.solder_paste_margin_ratio,
        }
    }
}

/// `ValidateDesignRules`' range check, with its message.
fn in_range(field: &str, value: i32, min_mm: f64, max_mm: f64) -> Result<(), ApiError> {
    let (min, max) = (mm_to_iu(min_mm), mm_to_iu(max_mm));
    if value < min || value > max {
        return Err(invalid(format!(
            "{field}: Value must be between {} and {}.",
            mm_text(min),
            mm_text(max)
        )));
    }
    Ok(())
}

impl SetupPage for SolderMaskPaste {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`.
    fn get(doc: &Document) -> Value {
        let v = Values::of(doc);
        json!({
            EXPANSION: iu_to_mm(v.expansion),
            MIN_WIDTH: iu_to_mm(v.min_width),
            TO_COPPER: iu_to_mm(v.to_copper),
            BRIDGES: v.bridges,
            PASTE: iu_to_mm(v.paste),
            PASTE_RATIO: v.paste_ratio * 100.0,
        })
    }

    /// `firstInvalidField`, then `TransferDataFromWindow`.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(
            NAME,
            fields,
            &[EXPANSION, MIN_WIDTH, TO_COPPER, BRIDGES, PASTE, PASTE_RATIO],
        )?;
        let length = |field: &str| -> Result<Option<i32>, ApiError> {
            match fields.get(field) {
                None => Ok(None),
                Some(cell) => length_cell(NAME, field, cell)?
                    .map(Some)
                    .ok_or_else(|| invalid(format!("{field} must be millimetres"))),
            }
        };
        let old = Values::of(doc);
        let mut new = old.clone();
        // The order `ValidateDesignRules` checks them in; the first refused is the one shown.
        if let Some(v) = length(EXPANSION)? {
            in_range(EXPANSION, v, -25.0, 25.0)?;
            new.expansion = v;
        }
        if let Some(v) = length(MIN_WIDTH)? {
            in_range(MIN_WIDTH, v, 0.0, 25.0)?;
            new.min_width = v;
        }
        if let Some(v) = length(PASTE)? {
            in_range(PASTE, v, -25.0, 25.0)?;
            new.paste = v;
        }
        if let Some(v) = length(TO_COPPER)? {
            new.to_copper = v;
        }
        if let Some(v) = fields.get(BRIDGES) {
            new.bridges = v
                .as_bool()
                .ok_or_else(|| invalid(format!("{BRIDGES} must be true or false")))?;
        }
        if let Some(v) = fields.get(PASTE_RATIO) {
            // A percentage, as the box reads it: the number over 100. The page reads the ratio
            // times 100, which can carry float noise (0.07 reads 7.000000000000001), so a
            // percentage that matches the stored one to well under the box's precision keeps
            // the stored ratio and a page given back makes no revision.
            let percent = v
                .as_f64()
                .filter(|f| f.is_finite())
                .ok_or_else(|| invalid(format!("{PASTE_RATIO} must be a percentage")))?;
            if (percent - old.paste_ratio * 100.0).abs() > 1e-9 {
                new.paste_ratio = percent / 100.0;
            }
        }
        if new == old {
            return Ok(StagedSetup::default());
        }

        let mut staged = StagedSetup::default();
        let before = doc.board.setup();
        let mut after = before.clone();
        let bds = &mut after.design_settings;
        bds.solder_mask_expansion = new.expansion;
        bds.solder_mask_min_width = new.min_width;
        bds.solder_paste_margin = new.paste;
        bds.solder_paste_margin_ratio = new.paste_ratio;
        bds.allow_soldermask_bridges_in_fps = new.bridges;
        if after != before {
            staged.board = Some(after);
        }
        if new.to_copper != old.to_copper {
            let mut tree = doc.project().settings().clone();
            object_at(&mut tree, &TO_COPPER_PATH)
                .insert(TO_COPPER_KEY.into(), json!(iu_to_mm(new.to_copper)));
            staged.project = Some(tree);
        }
        Ok(staged)
    }
}
