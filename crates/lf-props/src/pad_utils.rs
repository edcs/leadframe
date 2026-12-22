// Ported from KiCad: pcbnew/pad_utils.cpp (checkPadLayer, CheckPad, GetPadAttributeString), pcbnew/drc/drc_item.cpp (ConvertPadCheckToDrcCode: which checks are errors) @ 2608f6001b
// Deliberate differences: `check_pad` runs the errors only, for the command to call once per pad, as the pad dialog does on OK, and leaves out the warnings, which never refuse. Of the errors, "custom pad shape must resolve to a single polygon" isn't checked, as Leadframe doesn't merge a custom pad's primitives into one polygon, and the trapezoid check compares the library-frame delta with the library-frame size. Messages are in millimetres always, the API's unit, where KiCad words them in the user's units, and each message several layers share is given once, where the dialog repeats it per layer.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PAD_UTILS::CheckPad`, the checks the pad dialog counts as errors.

use lf_board::padstack::{DrillShape, PadShape};
use lf_board::{Board, BoardItem, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId};
use lf_geom::TransformTrs;

use crate::classes::board_item;
use crate::desc::PropError;

fn pad(item: &BoardItem) -> Option<&Pad> {
    match item {
        BoardItem::Pad(p) => Some(p),
        _ => None,
    }
}

fn transform(board: &Board, id: &ItemId) -> Option<TransformTrs> {
    board_item::owner_transform(board, id)
}

/// `PAD_UTILS::GetPadAttributeString`.
fn attribute_string(attribute: PadAttrib) -> &'static str {
    match attribute {
        PadAttrib::Pth => "Through-hole",
        PadAttrib::Smd => "SMD",
        PadAttrib::Npth => "NPTH",
        PadAttrib::Conn => "Connector",
        PadAttrib::NonComponent => "Non-component",
    }
}

/// The errors of `checkPadLayer` for one of the padstack's layers.
fn check_pad_layer(p: &Pad, layer: PcbLayerId, t: Option<&TransformTrs>, errors: &mut Vec<String>) {
    let shape = p.shape(layer);
    let size = p.size(layer, t);
    // A custom pad's size is its bounding box, which a pad always has.
    if shape != PadShape::Custom && (size.x <= 0 || (size.y <= 0 && shape != PadShape::Circle)) {
        errors.push("Pad must have a positive size".into());
    }
    let drill = p.drill_size(t);
    // `IsOnCopperLayer`.
    let on_copper = p.layer_set().0 & LayerSet::all_cu_mask().0 != 0;
    if on_copper && drill.x > 0 {
        // The smallest hole a polygon can be built from: 4 IU.
        const MIN_DRILL_SIZE: i32 = 4;
        if drill.x <= MIN_DRILL_SIZE || drill.y <= MIN_DRILL_SIZE {
            errors.push(format!(
                "PTH pad hole size must be larger than {} mm",
                crate::value::number(f64::from(MIN_DRILL_SIZE) / lf_geom::IU_PER_MM)
            ));
        }
    }
    match shape {
        PadShape::RoundRect if p.padstack.round_rect_radius_ratio(layer) < 0.0 => {
            errors.push("negative corner radius is not allowed".into());
        }
        PadShape::ChamferedRect => {
            let ratio = p.padstack.chamfer_ratio(layer);
            if ratio < 0.0 {
                errors.push("negative corner chamfer is not allowed".into());
            } else if ratio > 50.0 {
                errors.push("corner chamfer is too large".into());
            }
        }
        PadShape::Trapezoid => {
            let delta = p.padstack.trapezoid_delta_size(layer);
            let size = p.padstack.size(layer);
            if (delta.x < 0 && delta.x < -size.y)
                || (delta.x > 0 && delta.x > size.y)
                || (delta.y < 0 && delta.y < -size.x)
                || (delta.y > 0 && delta.y > size.x)
            {
                errors.push("trapezoid delta is too large".into());
            }
        }
        _ => {}
    }
}

/// `PAD_UTILS::CheckPad` as the pad dialog runs it on OK: the checks it counts as errors
/// (`DRCE_PADSTACK_INVALID` and `DRCE_PAD_TH_WITH_NO_HOLE`) refuse the pad with KiCad's
/// message, several joined by `; `. Its warnings (`DRCE_PADSTACK`: a hole that leaves no
/// copper, mask or paste on the wrong side, a fabrication property that doesn't suit the type,
/// and the like) never refuse, and aren't checked.
///
/// The property setters don't call it, as KiCad's panel doesn't. A command calls it once per
/// pad, after it has set all of that pad's properties, so that a change that needs several
/// properties (`Pad Type` to through-hole, then `Hole Shape` and `Hole Size X`) is checked as
/// a whole.
pub fn check_pad(board: &Board, id: &ItemId, item: &BoardItem) -> Result<(), PropError> {
    let Some(p) = pad(item) else {
        return Ok(());
    };
    let t = transform(board, id);
    let t = t.as_ref();
    let mut errors = Vec::new();
    for layer in p.padstack.unique_layers() {
        check_pad_layer(p, layer, t, &mut errors);
    }
    let layers = p.layer_set();
    let drill = p.drill_size(t);
    let kind = attribute_string(p.attribute());
    match p.attribute() {
        PadAttrib::Npth | PadAttrib::Pth => {
            if drill.x <= 0 || (drill.y <= 0 && p.padstack.drill.shape == DrillShape::Oblong) {
                errors.push("Through hole pad has no hole.".into());
            }
        }
        PadAttrib::Conn | PadAttrib::Smd => {
            if drill.x > 0 || drill.y > 0 {
                errors.push(format!("{kind} pad has a hole"));
            }
        }
        PadAttrib::NonComponent => {
            if drill.x > 0 || drill.y > 0 {
                errors.push(format!("{kind} pad has a hole"));
            }
            let copper = LayerSet(layers.0 & LayerSet::all_cu_mask().0);
            if copper.count() == 0 {
                errors.push(format!("{kind} pad has no copper layers"));
            } else {
                let outer = copper.contains(PcbLayerId::F_CU) || copper.contains(PcbLayerId::B_CU);
                let tech = [
                    PcbLayerId::F_MASK,
                    PcbLayerId::B_MASK,
                    PcbLayerId::F_PASTE,
                    PcbLayerId::B_PASTE,
                ]
                .into_iter()
                .any(|l| layers.contains(l));
                if !outer && tech {
                    errors.push(format!(
                        "{kind} pad on an inner layer cannot have mask or paste layers"
                    ));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        // The padstack's layers share most messages; each is said once, in the order first met.
        let mut seen = Vec::new();
        errors.retain(|e| {
            let new = !seen.contains(e);
            if new {
                seen.push(e.clone());
            }
            new
        });
        Err(PropError::BadValue(errors.join("; ")))
    }
}
