// Ported from KiCad: pcbnew/drc/drc_exclusion.cpp (DRC_EXCLUSION::FromLegacyStrings, GetSortKey, canonicalizeExclusion, to_json, from_json), pcbnew/pcb_marker.cpp (PCB_MARKER::FromLegacyString, PCB_MARKER::PCB_MARKER, PCB_MARKER::ToProto), pcbnew/drc/drc_item.cpp (the settings key of each DRC item), pcbnew/api/api_pcb_enums.cpp (ToProtoEnum for PCB_DRC_CODE and PCB_LAYER_ID), api/proto/board/board_rules.proto (DrcMarker, DrcExclusion, DrcErrorType), api/proto/board/board_types.proto (BoardLayer), api/proto/common/types/base_types.proto (Vector2, KIID, MarkerType) @ 717864d
// Deliberate differences: an exclusion goes between its protobuf JSON form and a small struct rather than through the protobuf message; members the message doesn't know are dropped, where protobuf's parser rejects the whole entry. An empty item id in a legacy string is no item, where KiCad makes a random one.
// SPDX-License-Identifier: GPL-3.0-or-later

//! DRC exclusions as the design settings store them: a marker in protobuf's JSON form.

use lf_board::layer::PcbLayerId;
use serde_json::{Map, Value, json};

use crate::params::kiid;

/// Each DRC item's settings key, its `DrcErrorType` name and number. An item with no
/// `DrcErrorType` stores none.
const DRC_ITEMS: &[(&str, &str, i32)] = &[
    ("unconnected_items", "DRCET_UNCONNECTED_ITEMS", 1),
    ("shorting_items", "DRCET_SHORTING_ITEMS", 2),
    ("items_not_allowed", "DRCET_ALLOWED_ITEMS", 3),
    ("text_on_edge_cuts", "DRCET_TEXT_ON_EDGECUTS", 4),
    ("clearance", "DRCET_CLEARANCE", 5),
    ("creepage", "DRCET_CREEPAGE", 6),
    ("tracks_crossing", "DRCET_TRACKS_CROSSING", 7),
    ("copper_edge_clearance", "DRCET_EDGE_CLEARANCE", 8),
    ("copper_outside_board", "DRCET_COPPER_OUTSIDE_BOARD", 77),
    ("isolated_copper", "DRCET_ISOLATED_COPPER", 10),
    ("starved_thermal", "DRCET_STARVED_THERMAL", 11),
    ("via_dangling", "DRCET_DANGLING_VIA", 12),
    ("track_dangling", "DRCET_DANGLING_TRACK", 13),
    ("hole_clearance", "DRCET_HOLE_CLEARANCE", 16),
    ("hole_to_hole", "DRCET_DRILLED_HOLES_TOO_CLOSE", 14),
    ("holes_co_located", "DRCET_DRILLED_HOLES_COLOCATED", 15),
    ("connection_width", "DRCET_CONNECTION_WIDTH", 17),
    ("track_width", "DRCET_TRACK_WIDTH", 18),
    ("track_angle", "DRCET_TRACK_ANGLE", 19),
    ("track_segment_length", "DRCET_TRACK_SEGMENT_LENGTH", 20),
    ("annular_width", "DRCET_ANNULAR_WIDTH", 21),
    ("drill_out_of_range", "DRCET_DRILL_OUT_OF_RANGE", 22),
    ("via_diameter", "DRCET_VIA_DIAMETER", 23),
    ("padstack", "DRCET_PADSTACK", 24),
    ("padstack_invalid", "DRCET_PADSTACK_INVALID", 25),
    (
        "microvia_drill_out_of_range",
        "DRCET_MICROVIA_DRILL_OUT_OF_RANGE",
        26,
    ),
    (
        "malformed_microvia_stack_span",
        "DRCET_MALFORMED_MICROVIA_STACK_SPAN",
        72,
    ),
    (
        "microvia_stack_not_filled",
        "DRCET_MICROVIA_STACK_NOT_FILLED",
        73,
    ),
    ("microvia_stack_depth", "DRCET_MICROVIA_STACK_DEPTH", 74),
    ("hole_aspect_ratio", "DRCET_HOLE_ASPECT_RATIO", 75),
    ("microvia_crosses_core", "DRCET_MICROVIA_CROSSES_CORE", 76),
    (
        "microvia_spans_dielectrics",
        "DRCET_MICROVIA_SPANS_DIELECTRICS",
        78,
    ),
    ("courtyards_overlap", "DRCET_OVERLAPPING_FOOTPRINTS", 27),
    ("missing_courtyard", "DRCET_MISSING_COURTYARD", 28),
    ("malformed_courtyard", "DRCET_MALFORMED_COURTYARD", 29),
    ("pth_inside_courtyard", "DRCET_PTH_IN_COURTYARD", 30),
    ("npth_inside_courtyard", "DRCET_NPTH_IN_COURTYARD", 31),
    ("item_on_disabled_layer", "DRCET_DISABLED_LAYER_ITEM", 32),
    ("invalid_outline", "DRCET_INVALID_OUTLINE", 33),
    ("duplicate_footprints", "DRCET_DUPLICATE_FOOTPRINT", 35),
    ("missing_footprint", "DRCET_MISSING_FOOTPRINT", 34),
    ("extra_footprint", "DRCET_EXTRA_FOOTPRINT", 37),
    ("net_conflict", "DRCET_NET_CONFLICT", 36),
    ("footprint_symbol_mismatch", "DRCET_SCHEMATIC_PARITY", 38),
    ("footprint_filters_mismatch", "DRCET_FOOTPRINT_FILTERS", 40),
    (
        "footprint_symbol_field_mismatch",
        "DRCET_SCHEMATIC_FIELDS_PARITY",
        39,
    ),
    ("via_stitch_overlap", "", 0),
    ("lib_footprint_issues", "DRCET_LIB_FOOTPRINT_ISSUES", 41),
    ("lib_footprint_mismatch", "DRCET_LIB_FOOTPRINT_MISMATCH", 42),
    ("unresolved_variable", "DRCET_UNRESOLVED_VARIABLE", 43),
    ("assertion_failure", "DRCET_ASSERTION_FAILURE", 44),
    ("generic_warning", "DRCET_GENERIC_WARNING", 45),
    ("generic_error", "DRCET_GENERIC_ERROR", 46),
    ("copper_sliver", "DRCET_COPPER_SLIVER", 47),
    ("solder_mask_bridge", "DRCET_SOLDERMASK_BRIDGE", 51),
    ("silk_over_copper", "DRCET_SILK_MASK_CLEARANCE", 49),
    ("silk_edge_clearance", "DRCET_SILK_EDGE_CLEARANCE", 50),
    ("silk_overlap", "DRCET_SILK_CLEARANCE", 48),
    ("line_width", "DRCET_LINE_WIDTH", 53),
    ("text_height", "DRCET_TEXT_HEIGHT", 52),
    ("length_out_of_range", "DRCET_LENGTH_OUT_OF_RANGE", 54),
    ("net_chain_stub_length", "DRCET_NET_CHAIN_STUB_TOO_LONG", 69),
    (
        "net_chain_return_path",
        "DRCET_NET_CHAIN_RETURN_PATH_BREAK",
        70,
    ),
    (
        "net_chain_tuning_profiles",
        "DRCET_NET_CHAIN_TUNING_PROFILES",
        71,
    ),
    ("skew_out_of_range", "DRCET_SKEW_OUT_OF_RANGE", 55),
    ("too_many_vias", "DRCET_VIA_COUNT_OUT_OF_RANGE", 56),
    (
        "diff_pair_gap_out_of_range",
        "DRCET_DIFF_PAIR_GAP_OUT_OF_RANGE",
        57,
    ),
    (
        "diff_pair_uncoupled_length_too_long",
        "DRCET_DIFF_PAIR_UNCOUPLED_LENGTH_TOO_LONG",
        58,
    ),
    ("footprint", "DRCET_FOOTPRINT", 59),
    (
        "footprint_type_mismatch",
        "DRCET_FOOTPRINT_TYPE_MISMATCH",
        60,
    ),
    (
        "through_hole_pad_without_hole",
        "DRCET_PAD_TH_WITH_NO_HOLE",
        61,
    ),
    (
        "footprint_scaled_with_pads",
        "DRCET_FOOTPRINT_SCALED_WITH_PADS",
        68,
    ),
    (
        "mirrored_text_on_front_layer",
        "DRCET_MIRRORED_TEXT_ON_FRONT_LAYER",
        62,
    ),
    (
        "nonmirrored_text_on_back_layer",
        "DRCET_NONMIRRORED_TEXT_ON_BACK_LAYER",
        63,
    ),
    ("missing_tuning_profile", "DRCET_MISSING_TUNING_PROFILE", 64),
    (
        "tuning_profile_track_geometries",
        "DRCET_TUNING_PROFILE_IMPLICIT_RULES",
        65,
    ),
    (
        "track_on_post_machined_layer",
        "DRCET_TRACK_ON_POST_MACHINED_LAYER",
        66,
    ),
    (
        "track_not_centered_on_via",
        "DRCET_TRACK_NOT_CENTERED_ON_VIA",
        67,
    ),
];

const MARKER_TYPES: [&str; 7] = [
    "MT_UNKNOWN",
    "MT_ERC",
    "MT_DRC",
    "MT_DRAWING_SHEET",
    "MT_RATSNEST",
    "MT_PARITY",
    "MT_SIMULATION",
];

/// The `BoardLayer` names from number 3 on, in their numbering.
fn board_layer_names() -> Vec<String> {
    let mut names = vec!["F_Cu".to_string()];
    names.extend((1..=30).map(|n| format!("In{n}_Cu")));
    names.extend(
        [
            "B_Cu",
            "B_Adhes",
            "F_Adhes",
            "B_Paste",
            "F_Paste",
            "B_SilkS",
            "F_SilkS",
            "B_Mask",
            "F_Mask",
            "Dwgs_User",
            "Cmts_User",
            "Eco1_User",
            "Eco2_User",
            "Edge_Cuts",
            "Margin",
            "B_CrtYd",
            "F_CrtYd",
            "B_Fab",
            "F_Fab",
        ]
        .map(str::to_string),
    );
    names.extend((1..=9).map(|n| format!("User_{n}")));
    names.push("Rescue".to_string());
    names.extend((10..=45).map(|n| format!("User_{n}")));
    names
}

/// `ToProtoEnum<PCB_LAYER_ID, BoardLayer>`: the number of a board layer.
fn board_layer_number(layer: PcbLayerId) -> i32 {
    match layer.0 {
        -2 => 2,
        -1 => 1,
        _ => {
            let name = layer.name().replace('.', "_");
            board_layer_names()
                .iter()
                .position(|n| *n == name)
                .map_or(0, |i| i as i32 + 3)
        }
    }
}

fn board_layer_name(number: i32) -> Option<String> {
    match number {
        1 => Some("BL_UNDEFINED".to_string()),
        2 => Some("BL_UNSELECTED".to_string()),
        n if n >= 3 => board_layer_names()
            .get((n - 3) as usize)
            .map(|s| format!("BL_{s}")),
        _ => None,
    }
}

/// A `DrcMarker` less the fields `canonicalizeExclusion` clears.
#[derive(Debug, Clone, Default, PartialEq)]
struct Marker {
    error_type: i32,
    position: Option<(i64, i64)>,
    items: Vec<String>,
    layer: i32,
    marker_type: i32,
}

/// A `DrcExclusion`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Exclusion {
    marker: Option<Marker>,
    comment: String,
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn length_delimited(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    varint(out, body.len() as u64);
    out.extend_from_slice(body);
}

/// A proto3 `int64` or `string` field of protobuf's JSON: a number or a string of one.
fn json_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

/// An enum field of protobuf's JSON: its name, or its number.
fn json_enum(v: Option<&Value>, name_to_number: impl Fn(&str) -> Option<i32>) -> i32 {
    match v {
        Some(Value::String(s)) => name_to_number(s).unwrap_or(0),
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as i32,
        _ => 0,
    }
}

fn error_type_number(name: &str) -> Option<i32> {
    if name == "DRCET_TEXT_THICKNESS" {
        return Some(53);
    }
    DRC_ITEMS
        .iter()
        .find(|(_, n, _)| *n == name)
        .map(|(_, _, v)| *v)
}

fn error_type_name(number: i32) -> Option<&'static str> {
    DRC_ITEMS
        .iter()
        .find(|(_, n, v)| *v == number && !n.is_empty())
        .map(|(_, n, _)| *n)
}

impl Exclusion {
    /// `from_json( DRC_EXCLUSION )` with its canonicalisation.
    pub(crate) fn from_json(v: &Value) -> Exclusion {
        let comment = v
            .get("comment")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let marker = v.get("marker").filter(|m| m.is_object()).map(|m| Marker {
            error_type: json_enum(m.get("error_type"), error_type_number),
            position: m
                .get("position")
                .filter(|p| p.is_object())
                .map(|p| (json_i64(p.get("x_nm")), json_i64(p.get("y_nm")))),
            items: m
                .get("items")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|i| {
                            i.get("value")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        })
                        .collect()
                })
                .unwrap_or_default(),
            layer: json_enum(m.get("layer"), |s| {
                (1..=98).find(|n| board_layer_name(*n).as_deref() == Some(s))
            }),
            marker_type: json_enum(m.get("marker_type"), |s| {
                MARKER_TYPES.iter().position(|t| *t == s).map(|i| i as i32)
            }),
        });
        Exclusion { marker, comment }
    }

    /// `to_json( DRC_EXCLUSION )`: protobuf's JSON, which leaves out fields at their default.
    pub(crate) fn to_json(&self) -> Value {
        let mut out = Map::new();
        if let Some(m) = &self.marker {
            let mut marker = Map::new();
            if let Some(name) = error_type_name(m.error_type) {
                marker.insert("error_type".into(), json!(name));
            }
            if let Some((x, y)) = m.position {
                let mut p = Map::new();
                if x != 0 {
                    p.insert("x_nm".into(), json!(x.to_string()));
                }
                if y != 0 {
                    p.insert("y_nm".into(), json!(y.to_string()));
                }
                marker.insert("position".into(), Value::Object(p));
            }
            if !m.items.is_empty() {
                let items: Vec<Value> = m
                    .items
                    .iter()
                    .map(|i| {
                        if i.is_empty() {
                            json!({})
                        } else {
                            json!({ "value": i })
                        }
                    })
                    .collect();
                marker.insert("items".into(), Value::Array(items));
            }
            if let Some(name) = board_layer_name(m.layer) {
                marker.insert("layer".into(), json!(name));
            }
            if m.marker_type > 0
                && let Some(name) = MARKER_TYPES.get(m.marker_type as usize)
            {
                marker.insert("marker_type".into(), json!(name));
            }
            out.insert("marker".into(), Value::Object(marker));
        }
        if !self.comment.is_empty() {
            out.insert("comment".into(), json!(self.comment));
        }
        Value::Object(out)
    }

    /// `GetSortKey`: the marker's protobuf bytes (without the layer for unconnected items,
    /// which may be reported on several), or empty without a marker.
    pub(crate) fn sort_key(&self) -> Option<Vec<u8>> {
        let m = self.marker.as_ref()?;
        let mut out = Vec::new();
        if m.error_type != 0 {
            out.push(0x08);
            varint(&mut out, m.error_type as i64 as u64);
        }
        if let Some((x, y)) = m.position {
            let mut p = Vec::new();
            if x != 0 {
                p.push(0x08);
                varint(&mut p, x as u64);
            }
            if y != 0 {
                p.push(0x10);
                varint(&mut p, y as u64);
            }
            length_delimited(&mut out, 0x12, &p);
        }
        for item in &m.items {
            let mut k = Vec::new();
            if !item.is_empty() {
                length_delimited(&mut k, 0x0a, item.as_bytes());
            }
            length_delimited(&mut out, 0x1a, &k);
        }
        // DRCET_UNCONNECTED_ITEMS
        if m.layer != 0 && m.error_type != 1 {
            out.push(0x20);
            varint(&mut out, m.layer as i64 as u64);
        }
        if m.marker_type != 0 {
            out.push(0x48);
            varint(&mut out, m.marker_type as i64 as u64);
        }
        Some(out)
    }

    /// `DRC_EXCLUSION::FromLegacyStrings`: a `key|x|y|id|id[|...]` marker and its comment.
    pub(crate) fn from_legacy(marker_data: &str, comment: &str) -> Exclusion {
        Exclusion {
            marker: legacy_marker(marker_data),
            comment: comment.to_string(),
        }
    }
}

/// `strtol( s, nullptr, 10 )` cast to `int`.
fn strtol_int(s: &str) -> i64 {
    let t = s.trim_start();
    let (sign, digits) = match t.as_bytes().first() {
        Some(b'-') => (-1i64, &t[1..]),
        Some(b'+') => (1, &t[1..]),
        _ => (1, t),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let v = digits[..end]
        .parse::<i64>()
        .unwrap_or(if end == 0 { 0 } else { i64::MAX });
    (sign * v) as i32 as i64
}

/// `PCB_MARKER::FromLegacyString` then `PCB_MARKER::ToProto`, less what
/// `canonicalizeExclusion` clears.
fn legacy_marker(data: &str) -> Option<Marker> {
    const F_CU: i32 = 0;
    let props: Vec<&str> = data.split('|').collect();
    if props.len() < 5 {
        return None;
    }
    let position = (strtol_int(props[1]), strtol_int(props[2]));
    let &(key, _, error_type) = DRC_ITEMS.iter().find(|(k, _, _)| *k == props[0])?;
    let marker_layer = |name: &str| -> i32 {
        (0..PcbLayerId::COUNT)
            .find(|l| PcbLayerId(*l).standard_name() == name)
            .unwrap_or(F_CU)
    };
    let mut layer = F_CU;
    let mut drawing_sheet = false;
    let ids: Vec<&str> = match key {
        "copper_sliver" | "generic_warning" | "generic_error" => {
            layer = marker_layer(props[4]);
            vec![props[3]]
        }
        "unconnected_items" => match props.len() {
            5 => vec![props[3], props[4]],
            n if n >= 7 => vec![props[5], props[6]],
            _ => return None,
        },
        "starved_thermal" => {
            if props.len() == 6 {
                layer = marker_layer(props[5]);
            }
            vec![props[3], props[4]]
        }
        "unresolved_variable" if props[3].is_empty() && props[4].is_empty() => {
            drawing_sheet = true;
            vec![props[3], props[4]]
        }
        _ => vec![props[3], props[4]],
    };
    let items = ids
        .into_iter()
        .map(kiid)
        .filter(|id| !id.is_empty() && *id != "00000000-0000-0000-0000-000000000000")
        .collect();
    // PCB_MARKER::PCB_MARKER: the marker type.
    let marker_type = if drawing_sheet {
        3
    } else {
        match key {
            "unconnected_items" => 4,
            "missing_footprint"
            | "duplicate_footprints"
            | "extra_footprint"
            | "net_conflict"
            | "footprint_symbol_mismatch"
            | "footprint_symbol_field_mismatch"
            | "footprint_filters_mismatch" => 5,
            _ => 2,
        }
    };
    let store_layer = matches!(
        key,
        "copper_sliver"
            | "generic_warning"
            | "generic_error"
            | "unconnected_items"
            | "starved_thermal"
    );
    Some(Marker {
        error_type,
        position: Some(position),
        items,
        layer: if store_layer {
            board_layer_number(PcbLayerId(layer))
        } else {
            0
        },
        marker_type,
    })
}
