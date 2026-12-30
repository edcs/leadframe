// Ported from KiCad: pcbnew/dialogs/dialog_pad_properties.cpp (DIALOG_PAD_PROPERTIES::transferDataToPad, padValuesOK, TransferDataFromWindow), pcbnew/dialogs/dialog_track_via_properties.cpp (DIALOG_TRACK_VIA_PROPERTIES::TransferDataFromWindow: a via's padstack), pcbnew/padstack.cpp (PADSTACK::Serialize, Deserialize: the fields of KiCad's API message) @ 97647cd
// Deliberate differences: the message holds the mode, the layers and the copper shapes; the hole, the clearances and the other settings are pad properties, and a custom shape's primitives are kept as they are. Sizes and offsets are on the board, where KiCad's API gives the library's. A value left out of a layer keeps what the layer had, where KiCad's API reads it as zero. The dialog's own tidying (no offset on a circle, no chamfer on a plain rectangle) is the caller's. A via takes only the mode, the unconnected layers and a diameter for each shape; its layers are its `Layer Top` and `Layer Bottom` properties.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `set_padstack`: a pad's layers and copper shapes, or a via's diameters, replaced as one change.

use lf_board::padstack::{
    PadShape, Padstack, PadstackMode, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT,
    RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT, ShapeProps, UnconnectedLayerMode,
};
use lf_board::{Board, BoardItem, ItemId, LayerSet, Pad, PcbLayerId, Via};
use lf_commit::Change;
use lf_geom::{IU_PER_MM, TransformTrs, Vector2I, ki_round};

use lf_inspect::{ResolvedFrame, pad_by_ref};
use lf_props::{check_pad, check_via_diameter};

use crate::command::Command;
use crate::dispatch::resolve;
use crate::edit::{is_locked, locked_refusal};
use crate::error::ApiError;
use crate::result::{
    ChamferedCorners, PadStack, PadStackLayer, PadStackMode, PadStackShape, PadVectorMm,
    UnconnectedLayers,
};

/// Every copper layer, as a board file writes it.
const ALL_COPPER: &str = "*.Cu";

const SHAPES: [(PadShape, PadStackShape); 7] = [
    (PadShape::Circle, PadStackShape::Circle),
    (PadShape::Rectangle, PadStackShape::Rectangle),
    (PadShape::Oval, PadStackShape::Oval),
    (PadShape::Trapezoid, PadStackShape::Trapezoid),
    (PadShape::RoundRect, PadStackShape::Roundrect),
    (PadShape::ChamferedRect, PadStackShape::ChamferedRect),
    (PadShape::Custom, PadStackShape::Custom),
];

const MODES: [(PadstackMode, PadStackMode); 3] = [
    (PadstackMode::Normal, PadStackMode::Normal),
    (PadstackMode::FrontInnerBack, PadStackMode::FrontInnerBack),
    (PadstackMode::Custom, PadStackMode::Custom),
];

const UNCONNECTED: [(UnconnectedLayerMode, UnconnectedLayers); 4] = [
    (UnconnectedLayerMode::KeepAll, UnconnectedLayers::KeepAll),
    (
        UnconnectedLayerMode::RemoveExceptStartAndEnd,
        UnconnectedLayers::RemoveExceptStartAndEnd,
    ),
    (
        UnconnectedLayerMode::RemoveAll,
        UnconnectedLayers::RemoveAll,
    ),
    (
        UnconnectedLayerMode::StartEndOnly,
        UnconnectedLayers::StartEndOnly,
    ),
];

fn mode_out(mode: PadstackMode) -> PadStackMode {
    MODES
        .iter()
        .find(|(m, _)| *m == mode)
        .map_or(PadStackMode::Normal, |(_, m)| *m)
}

fn mode_in(mode: PadStackMode) -> PadstackMode {
    MODES
        .iter()
        .find(|(_, m)| *m == mode)
        .map_or(PadstackMode::Normal, |(m, _)| *m)
}

/// The via's padstack: its mode, its unconnected layers and a circle for each shape.
pub fn via_stack(via: &Via) -> PadStack {
    let stack = &via.padstack;
    let copper_layers = stack
        .unique_layers()
        .into_iter()
        .map(|layer| {
            let width = via.width(layer);
            PadStackLayer {
                layer: layer.name(),
                shape: PadStackShape::Circle,
                size_mm: mm(Vector2I::new(width, width)),
                corner_rounding_ratio: None,
                chamfer_ratio: None,
                chamfered_corners: None,
                offset_mm: None,
                trapezoid_delta_mm: None,
                custom_anchor_shape: None,
            }
        })
        .collect();
    PadStack {
        mode: mode_out(stack.mode()),
        layers: Vec::new(),
        copper_layers,
        unconnected_layers: UNCONNECTED
            .iter()
            .find(|(m, _)| *m == stack.unconnected_layer_mode)
            .map(|(_, u)| *u),
    }
}

fn shape_out(shape: PadShape) -> PadStackShape {
    SHAPES
        .iter()
        .find(|(s, _)| *s == shape)
        .map_or(PadStackShape::Circle, |(_, s)| *s)
}

fn shape_in(shape: PadStackShape) -> PadShape {
    SHAPES
        .iter()
        .find(|(_, s)| *s == shape)
        .map_or(PadShape::Circle, |(s, _)| *s)
}

fn mm(v: Vector2I) -> PadVectorMm {
    PadVectorMm {
        x: f64::from(v.x) / IU_PER_MM,
        y: f64::from(v.y) / IU_PER_MM,
    }
}

fn corners(bits: i32) -> ChamferedCorners {
    ChamferedCorners {
        top_left: bits & RECT_CHAMFER_TOP_LEFT != 0,
        top_right: bits & RECT_CHAMFER_TOP_RIGHT != 0,
        bottom_left: bits & RECT_CHAMFER_BOTTOM_LEFT != 0,
        bottom_right: bits & RECT_CHAMFER_BOTTOM_RIGHT != 0,
    }
}

fn corner_bits(c: ChamferedCorners) -> i32 {
    [
        (c.top_left, RECT_CHAMFER_TOP_LEFT),
        (c.top_right, RECT_CHAMFER_TOP_RIGHT),
        (c.bottom_left, RECT_CHAMFER_BOTTOM_LEFT),
        (c.bottom_right, RECT_CHAMFER_BOTTOM_RIGHT),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |bits, (_, bit)| bits | bit)
}

fn layer_names(layers: LayerSet) -> Vec<String> {
    let copper = LayerSet::all_cu_mask();
    let all = layers.0 & copper.0 == copper.0;
    let mut names: Vec<String> = all.then(|| ALL_COPPER.to_string()).into_iter().collect();
    names.extend(
        layers
            .seq()
            .into_iter()
            .filter(|l| !(all && copper.contains(*l)))
            .map(PcbLayerId::name),
    );
    names
}

/// The pad's padstack, in a footprint placed by `fp`.
pub fn pad_stack(pad: &Pad, fp: Option<&TransformTrs>) -> PadStack {
    let stack = &pad.padstack;
    let copper_layers = stack
        .unique_layers()
        .into_iter()
        .map(|layer| PadStackLayer {
            layer: layer.name(),
            shape: shape_out(stack.shape(layer)),
            size_mm: mm(pad.size(layer, fp)),
            corner_rounding_ratio: Some(stack.round_rect_radius_ratio(layer)),
            chamfer_ratio: Some(stack.chamfer_ratio(layer)),
            chamfered_corners: Some(corners(stack.chamfer_positions(layer))),
            offset_mm: Some(mm(pad.offset(layer, fp))),
            trapezoid_delta_mm: Some(mm(stack.trapezoid_delta_size(layer))),
            custom_anchor_shape: Some(shape_out(stack.anchor_shape(layer))),
        })
        .collect();
    PadStack {
        mode: mode_out(stack.mode()),
        layers: layer_names(pad.layer_set()),
        copper_layers,
        unconnected_layers: None,
    }
}

fn layer_set(names: &[String]) -> Result<LayerSet, ApiError> {
    let mut layers = LayerSet::new();
    for name in names {
        if name == ALL_COPPER {
            layers = layers | LayerSet::all_cu_mask();
        } else {
            let layer = PcbLayerId::from_name(name)
                .ok_or_else(|| ApiError::invalid(format!("no layer is named {name:?}")))?;
            layers.set(layer);
        }
    }
    Ok(layers)
}

/// A length in internal units, or the refusal of one the board can't hold.
fn iu(what: &str, v: f64) -> Result<i32, ApiError> {
    let v = v * IU_PER_MM;
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) {
        return Err(ApiError::invalid(format!("{what} is out of range")));
    }
    Ok(ki_round(v))
}

fn point(what: &str, p: PadVectorMm) -> Result<Vector2I, ApiError> {
    Ok(Vector2I::new(iu(what, p.x)?, iu(what, p.y)?))
}

/// A ratio from 0 to 0.5, or the one the layer has, which a file can put outside that.
fn ratio(what: &str, given: Option<f64>, had: f64) -> Result<f64, ApiError> {
    match given {
        None => Ok(had),
        Some(r) if r == had || (0.0..=0.5).contains(&r) => Ok(r),
        Some(r) => Err(ApiError::invalid(format!(
            "{what} goes from 0 to 0.5, not {r}"
        ))),
    }
}

/// The copper layers the padstack's mode takes, checked against those given.
fn copper_layers(
    board: &Board,
    old: &Padstack,
    stack: &PadStack,
) -> Result<Vec<PcbLayerId>, ApiError> {
    let mut layers = Vec::with_capacity(stack.copper_layers.len());
    for entry in &stack.copper_layers {
        let name = &entry.layer;
        let layer = PcbLayerId::from_name(name)
            .filter(|l| LayerSet::all_cu_mask().contains(*l))
            .ok_or_else(|| ApiError::invalid(format!("{name:?} isn't a copper layer")))?;
        if layers.contains(&layer) {
            return Err(ApiError::invalid(format!("{name} is given twice")));
        }
        layers.push(layer);
    }
    let has = |l: &PcbLayerId| layers.contains(l);
    let wanted = match stack.mode {
        PadStackMode::Normal => (layers == [PcbLayerId::F_CU])
            .then_some(())
            .ok_or("F.Cu alone"),
        PadStackMode::FrontInnerBack => (layers.len() == 3
            && [PcbLayerId::F_CU, PcbLayerId::IN1_CU, PcbLayerId::B_CU]
                .iter()
                .all(has))
        .then_some(())
        .ok_or("F.Cu, In1.Cu (the inner layers) and B.Cu"),
        PadStackMode::Custom => {
            if let Some(layer) = layers.iter().find(|l| {
                !board.layers.is_enabled(**l) && !old.has_explicit_definition_for_layer(**l)
            }) {
                return Err(ApiError::invalid(format!(
                    "the board has no layer {}",
                    layer.name()
                )));
            }
            has(&PcbLayerId::F_CU)
                .then_some(())
                .ok_or("F.Cu among them")
        }
    };
    match wanted {
        Ok(()) => Ok(layers),
        Err(wanted) => Err(ApiError::invalid(format!(
            "this padstack mode takes copper_layers for {wanted}"
        ))),
    }
}

/// The pad with `stack` for its padstack.
fn with_stack(
    board: &Board,
    pad: &Pad,
    fp: Option<&TransformTrs>,
    stack: &PadStack,
) -> Result<Pad, ApiError> {
    if stack.unconnected_layers.is_some() {
        return Err(ApiError::invalid(
            "a pad takes no unconnected_layers: set its Copper Layers property",
        ));
    }
    let layers = copper_layers(board, &pad.padstack, stack)?;
    let mode = mode_in(stack.mode);
    let old = &pad.padstack;
    let mut shapes = Vec::with_capacity(layers.len());
    for (layer, entry) in layers.iter().copied().zip(&stack.copper_layers) {
        let what = |field: &str| format!("{}: {field}", entry.layer);
        // What the layer had: its own entry, or the one it read.
        let had = old.copper_layer(layer).shape;
        let anchor_shape = match entry.custom_anchor_shape {
            None => had.anchor_shape,
            Some(s @ (PadStackShape::Circle | PadStackShape::Rectangle)) => shape_in(s),
            Some(s) if shape_in(s) == had.anchor_shape => had.anchor_shape,
            Some(_) => {
                return Err(ApiError::invalid(what(
                    "custom_anchor_shape is circle or rectangle",
                )));
            }
        };
        let delta = match entry.trapezoid_delta_mm {
            None => had.trapezoid_delta_size,
            Some(d) => point(&what("trapezoid_delta_mm"), d)?,
        };
        if delta.x != 0 && delta.y != 0 {
            return Err(ApiError::invalid(what(
                "trapezoid_delta_mm has one axis, so x or y is 0",
            )));
        }
        shapes.push((
            layer,
            ShapeProps {
                shape: shape_in(entry.shape),
                anchor_shape,
                round_rect_radius_ratio: ratio(
                    &what("corner_rounding_ratio"),
                    entry.corner_rounding_ratio,
                    had.round_rect_radius_ratio,
                )?,
                chamfered_rect_ratio: ratio(
                    &what("chamfer_ratio"),
                    entry.chamfer_ratio,
                    had.chamfered_rect_ratio,
                )?,
                chamfered_rect_positions: entry
                    .chamfered_corners
                    .map_or(had.chamfered_rect_positions, corner_bits),
                trapezoid_delta_size: delta,
                // Size and offset are set below, once the shape says how they scale.
                ..had
            },
        ));
    }
    let mut after = pad.clone();
    after.padstack.replace_copper_layers(mode, shapes);
    after.padstack.layer_set = layer_set(&stack.layers)?;
    for (layer, entry) in layers.iter().copied().zip(&stack.copper_layers) {
        let what = |field: &str| format!("{}: {field}", entry.layer);
        let size = point(&what("size_mm"), entry.size_mm)?;
        if size.x < 0 || size.y < 0 {
            return Err(ApiError::invalid(what("size_mm can't be negative")));
        }
        // A value the board already shows keeps the library's, which scaling rounds.
        if size != pad.size(layer, fp) {
            after.set_size(layer, size, fp);
        }
        if let Some(offset) = entry.offset_mm {
            let offset = point(&what("offset_mm"), offset)?;
            if offset != pad.offset(layer, fp) {
                let (sx, sy) = after.primitive_lib_scale(fp);
                *after.padstack.offset_mut(layer) = Vector2I::new(
                    ki_round(f64::from(offset.x) / sx),
                    ki_round(f64::from(offset.y) / sy),
                );
            }
        }
    }
    Ok(after)
}

/// The via with `stack` for its padstack.
fn via_with_stack(board: &Board, via: &Via, stack: &PadStack) -> Result<Via, ApiError> {
    if !stack.layers.is_empty() {
        return Err(ApiError::invalid(
            "a via's padstack takes empty layers: set its Layer Top and Layer Bottom properties",
        ));
    }
    let layers = copper_layers(board, &via.padstack, stack)?;
    let mut shapes = Vec::with_capacity(layers.len());
    for (layer, entry) in layers.iter().copied().zip(&stack.copper_layers) {
        let what = |field: &str| format!("{}: {field}", entry.layer);
        if entry.shape != PadStackShape::Circle {
            return Err(ApiError::invalid(what("a via's shape is circle")));
        }
        let other = entry.corner_rounding_ratio.is_some()
            || entry.chamfer_ratio.is_some()
            || entry.chamfered_corners.is_some()
            || entry.offset_mm.is_some()
            || entry.trapezoid_delta_mm.is_some()
            || entry.custom_anchor_shape.is_some();
        if other {
            return Err(ApiError::invalid(what(
                "a via's shape takes only layer, shape and size_mm",
            )));
        }
        if entry.size_mm.x != entry.size_mm.y {
            return Err(ApiError::invalid(what(
                "a via's size_mm is its diameter, so x and y are equal",
            )));
        }
        // What the layer had: its own entry, or the one it read.
        shapes.push((layer, via.padstack.copper_layer(layer).shape));
    }
    let mut after = via.clone();
    after
        .padstack
        .replace_copper_layers(mode_in(stack.mode), shapes);
    for (layer, entry) in layers.iter().copied().zip(&stack.copper_layers) {
        let size = point(&format!("{}: size_mm", entry.layer), entry.size_mm)?;
        if size.x != via.width(layer) {
            check_via_diameter(board, &after, size.x)
                .map_err(|e| ApiError::invalid(format!("{}: {e}", entry.layer)))?;
        }
        after.set_width(layer, size.x);
    }
    if let Some(wanted) = stack.unconnected_layers
        && let Some((mode, _)) = UNCONNECTED.iter().find(|(_, u)| *u == wanted)
    {
        after.padstack.unconnected_layer_mode = *mode;
    }
    Ok(after)
}

/// An item by UUID or `REF.PAD`.
fn find<'a>(board: &'a Board, id: &str) -> Result<(ItemId, &'a BoardItem), ApiError> {
    let key = match pad_by_ref(board, id).map_err(|e| crate::dispatch::connection_error(&e))? {
        Some(pad) => pad,
        None => resolve(board, id)?,
    };
    let item = board
        .item(&key)
        .ok_or_else(|| ApiError::internal(format!("{id} has no item")))?;
    Ok((key, item))
}

/// The transform of the footprint that holds a pad.
fn footprint_transform(board: &Board, pad: &ItemId) -> Option<TransformTrs> {
    board
        .index()
        .listed_by(pad)
        .first()
        .and_then(|o| match board.item(o) {
            Some(BoardItem::Footprint(fp)) => Some(fp.transform),
            _ => None,
        })
}

/// The pad as `stack` would leave it, for a dialog's preview, with its footprint's transform.
/// The pad checks don't run, and the board is left alone.
pub fn preview_pad(
    board: &Board,
    id: &str,
    stack: &PadStack,
) -> Result<(Pad, Option<TransformTrs>), ApiError> {
    let (key, item) = find(board, id)?;
    let BoardItem::Pad(pad) = item else {
        return Err(ApiError::invalid(format!("{id} isn't a pad")));
    };
    let fp = footprint_transform(board, &key);
    Ok((with_stack(board, pad, fp.as_ref(), stack)?, fp))
}

/// The change `set_padstack` makes, staged off the board; none when the padstack is the
/// item's already.
pub fn stage_set_padstack(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let Command::SetPadstack {
        id,
        padstack,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal("not set_padstack"));
    };
    let (key, before) = find(board, id)?;
    let after = match before {
        BoardItem::Pad(pad) => {
            let fp = footprint_transform(board, &key);
            if *padstack == pad_stack(pad, fp.as_ref()) {
                return Ok(Vec::new());
            }
            BoardItem::Pad(Box::new(with_stack(board, pad, fp.as_ref(), padstack)?))
        }
        BoardItem::Via(via) => {
            if *padstack == via_stack(via) {
                return Ok(Vec::new());
            }
            BoardItem::Via(Box::new(via_with_stack(board, via, padstack)?))
        }
        _ => return Err(ApiError::invalid(format!("{id} isn't a pad or a via"))),
    };
    if after == *before {
        return Ok(Vec::new());
    }
    if !include_locked.unwrap_or(false) && is_locked(board, &key, before, frame) {
        return Err(locked_refusal(id, "its padstack can't change"));
    }
    if matches!(after, BoardItem::Pad(_)) {
        check_pad(board, &key, &after).map_err(|e| ApiError::invalid(format!("{id}: {e}")))?;
    }
    Ok(vec![Change {
        id: key,
        before: Some(before.clone()),
        after: Some(after),
    }])
}
