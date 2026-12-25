// Ported from KiCad: common/project/project_file.cpp (the PARAM_LAMBDA getters and setters of PROJECT_FILE::PROJECT_FILE), common/project/board_project_settings.cpp (PARAM_LAYER_PRESET, PARAM_VIEWPORT, PARAM_VIEWPORT3D, PARAM_LAYER_PAIRS), common/settings/layer_settings_utils.cpp, common/project/net_settings.cpp (NET_SETTINGS::NET_SETTINGS's lambdas, saveNetclass, readNetClass, getInPcbUnits, getInSchUnits, addSinglePatternAssignment), common/netclass.cpp (NETCLASS::NETCLASS), common/gal/color4d.cpp (to_json, from_json, ToCSSString), common/project/component_class_settings.cpp (saveAssignment, loadAssignment), common/project/tuning_profiles.cpp (TUNING_PROFILES::TUNING_PROFILES's lambdas), pcbnew/board_design_settings.cpp (BOARD_DESIGN_SETTINGS::BOARD_DESIGN_SETTINGS's lambdas), pcbnew/router/pns_meander.cpp (MEANDER_SETTINGS::MEANDER_SETTINGS), common/widgets/ui_common.cpp (SeverityFromString, SeverityToString), common/template_fieldnames.cpp (TEMPLATES::parse, TEMPLATE_FIELDNAME::Parse, TEMPLATES::AddTemplateFieldName), common/mdw/client/mdw_library_sources.cpp (WithoutCredentials, StripCredentials), mdw/runtime/src/mdw_strings.cpp (MdwUrlWithoutSecrets), common/remote_provider_utils.cpp (RemoteProviderJsonString), common/mdw/client/mdw_file_lock.cpp (MdwUnknownKeys) @ 717864d
// Deliberate differences: each setter and getter pair is one function from the JSON read to the JSON stored. A setter that throws part way (nlohmann's `get` of the wrong type) stops where KiCad's would, keeping what it had set. A colour is read from `rgb()`, `rgba()` or `#rrggbb`; a colour name, which wxWidgets looks up in its colour database, is taken as unreadable. Field name templates in their string form are read by a small tokenizer rather than the DSN lexer.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `PARAM_LAMBDA` parameters: what each stores, given what it reads.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::layer::PcbLayerId;
use serde_json::{Map, Value, json};

use crate::bus::for_each_bus_member;
use crate::drc::Exclusion;
use crate::json::{float, get_double, get_int};
use crate::params::{iu_to_mm, mm_to_iu, sch_iu_to_mils, sch_mils_to_iu};

pub(crate) fn nil_uuid() -> String {
    "00000000-0000-0000-0000-000000000000".to_string()
}

/// `nlohmann::json::empty()`: `null`, or a container with nothing in it.
fn json_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// `json::contains( key )`: false for anything but an object.
fn has(v: &Value, key: &str) -> bool {
    v.as_object().is_some_and(|o| o.contains_key(key))
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object()?.get(key)
}

/// `get<double>()` of a number only, as `getInPcbUnits` checks `is_number()` first.
fn number(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| v.is_number()).and_then(get_double)
}

// ---------------------------------------------------------------------------------------------
// PROJECT_FILE

/// `RemoteProviderJsonString`: a string member, or empty.
fn json_string(v: &Value, key: &str) -> String {
    field(v, key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// `MdwUnknownKeys`: the members other than `known`, or `null` when none.
fn unknown_keys(v: &Value, known: &[&str]) -> Value {
    let Some(obj) = v.as_object() else {
        return Value::Null;
    };
    let rest: Map<String, Value> = obj
        .iter()
        .filter(|(k, _)| !known.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if rest.is_empty() {
        Value::Null
    } else {
        Value::Object(rest)
    }
}

fn is_url_scheme(scheme: &str) -> bool {
    scheme
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
        && scheme
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"+-.".contains(&c))
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("0");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn is_secret_parameter(parameter: &str) -> bool {
    const SECRETS: [&str; 11] = [
        "token",
        "access_token",
        "private_token",
        "job_token",
        "password",
        "passwd",
        "key",
        "api_key",
        "apikey",
        "secret",
        "auth",
    ];
    let name = &parameter[..parameter.find('=').unwrap_or(parameter.len())];
    let decoded = percent_decoded(name).to_ascii_lowercase();
    SECRETS.iter().any(|s| s.as_bytes() == decoded.as_slice())
}

/// `MdwUrlWithoutSecrets`: a URL with an HTTP user and password, and secret query parameters,
/// taken out.
pub(crate) fn url_without_secrets(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let scheme_start = url
        .find(|c: char| !" \t\r\n\x0c\x0b".contains(c))
        .unwrap_or(scheme_end)
        .min(scheme_end);
    let scheme = url[scheme_start..scheme_end].to_ascii_lowercase();
    if !is_url_scheme(&scheme) {
        return url.to_string();
    }
    let authority_start = scheme_end + 3;
    let authority_end = url[authority_start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |n| n + authority_start);
    let mut authority = url[authority_start..authority_end].to_string();
    if let Some(at) = authority.rfind('@') {
        let user_end = authority.find(':').unwrap_or(at).min(at);
        let user = authority[..user_end].to_string();
        let host = authority[at + 1..].to_string();
        authority = if scheme == "http" || scheme == "https" || user.is_empty() {
            host
        } else {
            format!("{user}@{host}")
        };
    }
    let mut rest = url[authority_end..].to_string();
    let fragment = rest.find('#').unwrap_or(rest.len());
    let query = rest.find('?');
    if scheme != "file"
        && let Some(query) = query.filter(|&q| q < fragment)
    {
        let mut kept = String::new();
        let mut removed = false;
        let mut start = query + 1;
        while start <= fragment {
            let end = rest[start..]
                .find('&')
                .map_or(fragment, |n| (n + start).min(fragment));
            let parameter = &rest[start..end];
            if is_secret_parameter(parameter) {
                removed = true;
            } else if !parameter.is_empty() {
                if !kept.is_empty() {
                    kept.push('&');
                }
                kept.push_str(parameter);
            }
            start = end + 1;
        }
        if removed {
            let q = if kept.is_empty() {
                String::new()
            } else {
                format!("?{kept}")
            };
            rest = format!("{}{q}{}", &rest[..query], &rest[fragment..]);
        }
    }
    format!("{}{authority}{rest}", &url[..authority_start])
}

/// `MDW_LIBRARY_SOURCES::WithoutCredentials`.
fn without_credentials(entry: &Value) -> Value {
    if let Some(s) = entry.as_str() {
        return json!(url_without_secrets(s));
    }
    let mut entry = entry.clone();
    if let Some(Value::String(locator)) = entry.as_object_mut().and_then(|o| o.get_mut("locator")) {
        *locator = url_without_secrets(locator);
    }
    entry
}

/// `workspace.library_sources`.
pub(crate) fn library_sources(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out = Vec::new();
    let mut kept = Vec::new();
    let Some(Value::Array(entries)) = input else {
        return json!([]);
    };
    let mut seen = BTreeSet::new();
    for entry in entries {
        let id = json_string(entry, "id");
        let backend_id = json_string(entry, "backend_id");
        let locator = url_without_secrets(&json_string(entry, "locator"));
        let name = json_string(entry, "name");
        let prefix = json_string(entry, "prefix");
        let mut token = String::new();
        let mut label = String::new();
        let mut pin_extra = Value::Null;
        if let Some(pin) = field(entry, "pin").filter(|p| p.is_object()) {
            token = json_string(pin, "token");
            label = json_string(pin, "label");
            pin_extra = unknown_keys(pin, &["token", "label"]);
        }
        if backend_id.is_empty() || locator.is_empty() {
            kept.push(without_credentials(entry));
            continue;
        }
        if !seen.insert((backend_id.clone(), locator.clone())) {
            continue;
        }
        let mut extra = unknown_keys(
            entry,
            &["id", "backend_id", "locator", "name", "prefix", "pin"],
        );
        if !pin_extra.is_null() {
            crate::json::set(&mut extra, "pin", pin_extra);
        }
        // The getter: the extra keys, updated with the known ones.
        let mut stored = extra;
        let known = json!({
            "id": id, "backend_id": backend_id, "locator": locator, "name": name, "prefix": prefix
        });
        crate::json::update(&mut stored, known.as_object().unwrap(), false);
        if !token.is_empty()
            && let Some(slot) = crate::json::entry(&mut stored, "pin")
        {
            let pin = json!({"token": token, "label": label});
            crate::json::update(slot, pin.as_object().unwrap(), false);
        }
        out.push(stored);
    }
    out.extend(kept);
    Value::Array(out)
}

/// `GetDefaultFieldName` of each of `MANDATORY_FIELDS`, untranslated.
const MANDATORY_FIELDS: [&str; 5] = [
    "Reference",
    "Value",
    "Footprint",
    "Datasheet",
    "Description",
];

/// A template field name: `(name, visible, url)`.
type FieldName = (String, bool, bool);

/// `TEMPLATES::AddTemplateFieldName`.
fn add_field_name(list: &mut Vec<FieldName>, f: FieldName) {
    if MANDATORY_FIELDS
        .iter()
        .any(|m| m.to_lowercase() == f.0.to_lowercase())
    {
        return;
    }
    if let Some(existing) = list.iter_mut().find(|e| e.0 == f.0) {
        *existing = f;
        return;
    }
    list.push(f);
}

#[derive(PartialEq)]
enum Tok {
    Left,
    Right,
    Atom(String),
}

fn tokenize(s: &str) -> Vec<Tok> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '(' => {
                out.push(Tok::Left);
                i += 1;
            }
            ')' => {
                out.push(Tok::Right);
                i += 1;
            }
            c if c.is_whitespace() => i += 1,
            '"' => {
                let mut text = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    text.push(chars[i]);
                    i += 1;
                }
                i += 1;
                out.push(Tok::Atom(text));
            }
            _ => {
                let mut text = String::new();
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && chars[i] != '('
                    && chars[i] != ')'
                {
                    text.push(chars[i]);
                    i += 1;
                }
                out.push(Tok::Atom(text));
            }
        }
    }
    out
}

/// `TEMPLATES::AddTemplateFieldNames`: the fields of a `(templatefields ...)` string, added
/// until the first error.
fn parse_template_fields(s: &str, list: &mut Vec<FieldName>) {
    let toks = tokenize(s);
    let mut i = 0;
    let atom = |t: Option<&Tok>| match t {
        Some(Tok::Atom(a)) => Some(a.clone()),
        _ => None,
    };
    loop {
        let Some(mut tok) = toks.get(i) else { return };
        i += 1;
        if *tok == Tok::Right {
            return;
        }
        if *tok == Tok::Left {
            let Some(t) = toks.get(i) else { return };
            tok = t;
            i += 1;
        }
        match atom(Some(tok)).as_deref() {
            Some("templatefields") => {}
            Some("field") => {
                // TEMPLATE_FIELDNAME::Parse
                if toks.get(i) != Some(&Tok::Left) {
                    return;
                }
                i += 1;
                if atom(toks.get(i)).as_deref() != Some("name") {
                    return;
                }
                i += 1;
                let Some(name) = atom(toks.get(i)) else {
                    return;
                };
                i += 1;
                if toks.get(i) != Some(&Tok::Right) {
                    return;
                }
                i += 1;
                let (mut visible, mut url) = (false, false);
                while let Some(mut t) = toks.get(i) {
                    i += 1;
                    if *t == Tok::Right {
                        break;
                    }
                    if *t == Tok::Left {
                        let Some(n) = toks.get(i) else { return };
                        t = n;
                        i += 1;
                    }
                    match atom(Some(t)).as_deref() {
                        Some("value") => {
                            if atom(toks.get(i)).is_none() || toks.get(i + 1) != Some(&Tok::Right) {
                                return;
                            }
                            i += 2;
                        }
                        Some("visible") => visible = true,
                        Some("url") => url = true,
                        _ => return,
                    }
                }
                if !name.is_empty() {
                    add_field_name(list, (name, visible, url));
                }
            }
            _ => return,
        }
    }
}

/// `schematic.drawing.field_names`.
pub(crate) fn field_names(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut list: Vec<FieldName> = current
        .as_array()
        .map(|a| {
            a.iter()
                .map(|f| {
                    (
                        json_string(f, "name"),
                        field(f, "visible")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        field(f, "url").and_then(Value::as_bool).unwrap_or(false),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    match input {
        Some(Value::String(s)) => {
            list.clear();
            parse_template_fields(s, &mut list);
        }
        Some(Value::Array(entries)) => {
            list.clear();
            for entry in entries {
                if has(entry, "name") && has(entry, "url") && has(entry, "visible") {
                    let (Some(name), Some(url), Some(visible)) = (
                        entry["name"].as_str(),
                        entry["url"].as_bool(),
                        entry["visible"].as_bool(),
                    ) else {
                        break;
                    };
                    add_field_name(&mut list, (name.to_string(), visible, url));
                }
            }
        }
        _ => {}
    }
    Value::Array(
        list.into_iter()
            .map(|(name, visible, url)| json!({"name": name, "visible": visible, "url": url}))
            .collect(),
    )
}

/// `schematic.legacy_lib_list`.
pub(crate) fn legacy_lib_list(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input.filter(|v| !json_empty(v)) else {
        return current.clone();
    };
    let mut out = Vec::new();
    for e in entries {
        match e.as_str() {
            Some(s) => out.push(json!(s)),
            None => break,
        }
    }
    Value::Array(out)
}

/// `wxString::Strip( wxString::both )`.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || ('\t'..='\r').contains(&c))
}

/// `schematic.bus_aliases`: `null` until a table is defined.
pub(crate) fn bus_aliases(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Object(map)) = input else {
        return Value::Null;
    };
    let mut aliases: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (key, members) in map {
        let Some(members) = members.as_array() else {
            continue;
        };
        let members: Vec<Value> = members
            .iter()
            .filter_map(Value::as_str)
            .map(strip)
            .filter(|m| !m.is_empty())
            .map(|m| json!(m))
            .collect();
        let name = strip(key);
        if !name.is_empty() {
            aliases.entry(name.to_string()).or_insert(members);
        }
    }
    Value::Object(
        aliases
            .into_iter()
            .map(|(k, v)| (k, Value::Array(v)))
            .collect(),
    )
}

/// The `VISIBILITY_LAYER`s by their names, with each one's offset from `GAL_LAYER_ID_START`.
const VISIBILITY_LAYERS: [(&str, i64); 25] = [
    ("tracks", 19),
    ("vias", 0),
    ("pads", 32),
    ("zones", 33),
    ("shapes", 41),
    ("bitmaps", 30),
    ("footprints_front", 15),
    ("footprints_back", 16),
    ("footprint_values", 17),
    ("footprint_references", 18),
    ("footprint_text", 6),
    ("footprint_anchors", 8),
    ("ly_points", 45),
    ("via_stitching", 48),
    ("ratsnest", 11),
    ("drc_warnings", 36),
    ("drc_errors", 23),
    ("drc_exclusions", 37),
    ("locked_item_shadows", 39),
    ("conflict_shadows", 40),
    ("constraint_shadows", 46),
    ("board_outline_area", 44),
    ("drawing_sheet", 24),
    ("grid", 12),
    ("subgrids", 47),
];

/// `VisibilityLayerToString( *VisibilityLayerFromRenderLayer( id ) )`, by offset.
pub(crate) fn visibility_name(offset: i64) -> Option<&'static str> {
    VISIBILITY_LAYERS
        .iter()
        .find(|(_, o)| *o == offset)
        .map(|(n, _)| *n)
}

/// `RenderLayerFromVisbilityString`, as an offset: the name matched ignoring case.
fn render_layer(name: &str) -> Option<i64> {
    VISIBILITY_LAYERS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, o)| *o)
}

/// `board.layer_presets`.
pub(crate) fn layer_presets(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let mut out = Vec::new();
    for preset in entries {
        if !has(preset, "name") {
            continue;
        }
        let Some(name) = preset["name"].as_str() else {
            break;
        };
        let mut flip = false;
        let mut active: i64 = -2;
        let mut layers: BTreeSet<i64> = (0..128).collect();
        let mut render: BTreeSet<i64> = VISIBILITY_LAYERS.iter().map(|(_, o)| *o).collect();
        if let Some(Value::Bool(b)) = field(preset, "flipBoard") {
            flip = *b;
        }
        if let Some(a) = field(preset, "activeLayer").filter(|v| v.is_i64() || v.is_u64())
            && let Some(a) = get_int(a)
            && (0..128).contains(&a)
        {
            active = i64::from(a);
        }
        if let Some(Value::Array(list)) = field(preset, "layers") {
            layers.clear();
            for l in list {
                if (l.is_i64() || l.is_u64())
                    && let Some(n) = get_int(l)
                    && (0..128).contains(&n)
                {
                    layers.insert(i64::from(n));
                }
            }
        }
        if let Some(Value::Array(list)) = field(preset, "renderLayers") {
            render.clear();
            for l in list {
                if let Some(o) = l.as_str().and_then(render_layer) {
                    render.insert(o);
                }
            }
        }
        out.push(json!({
            "name": name,
            "activeLayer": active,
            "flipBoard": flip,
            "layers": layers.into_iter().collect::<Vec<_>>(),
            "renderLayers": render.into_iter().filter_map(visibility_name).collect::<Vec<_>>(),
        }));
    }
    Value::Array(out)
}

/// `board.viewports`.
pub(crate) fn viewports(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input.filter(|v| !json_empty(v)) else {
        return json!([]);
    };
    let mut out = Vec::new();
    for v in entries {
        if !has(v, "name") {
            continue;
        }
        let Some(name) = v["name"].as_str() else {
            break;
        };
        let mut rect = [0.0f64; 4];
        let mut failed = false;
        for (slot, key) in rect.iter_mut().zip(["x", "y", "w", "h"]) {
            if let Some(n) = field(v, key) {
                match get_double(n) {
                    Some(d) => *slot = d,
                    None => failed = true,
                }
            }
        }
        if failed {
            break;
        }
        out.push(json!({
            "name": name,
            "x": float(rect[0]),
            "y": float(rect[1]),
            "w": float(rect[2]),
            "h": float(rect[3]),
        }));
    }
    Value::Array(out)
}

/// `board.3dviewports`.
pub(crate) fn viewports_3d(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    const KEYS: [&str; 16] = [
        "xx", "xy", "xz", "xw", "yx", "yy", "yz", "yw", "zx", "zy", "zz", "zw", "wx", "wy", "wz",
        "ww",
    ];
    let Some(Value::Array(entries)) = input.filter(|v| !json_empty(v)) else {
        return json!([]);
    };
    let mut out = Vec::new();
    'entries: for v in entries {
        if !has(v, "name") {
            continue;
        }
        let Some(name) = v["name"].as_str() else {
            break;
        };
        let mut obj = Map::new();
        obj.insert("name".into(), json!(name));
        for (n, key) in KEYS.iter().enumerate() {
            // An identity matrix to start with.
            let mut value = if n % 5 == 0 { 1.0 } else { 0.0 };
            if let Some(x) = field(v, key) {
                match get_double(x) {
                    Some(d) => value = d,
                    None => break 'entries,
                }
            }
            obj.insert((*key).into(), float(value));
        }
        out.push(Value::Object(obj));
    }
    Value::Array(out)
}

/// `board.layer_pairs`.
pub(crate) fn layer_pairs(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input.filter(|v| !json_empty(v)) else {
        return current.clone();
    };
    let layer = |v: &Value| v.is_number().then(|| get_int(v)).flatten();
    let mut out = Vec::new();
    for pair in entries {
        if !(has(pair, "topLayer") && has(pair, "bottomLayer")) {
            continue;
        }
        let (Some(top), Some(bottom)) = (layer(&pair["topLayer"]), layer(&pair["bottomLayer"]))
        else {
            break;
        };
        let mut enabled = true;
        if let Some(e) = field(pair, "enabled") {
            match e.as_bool() {
                Some(b) => enabled = b,
                None => break,
            }
        }
        let mut js = json!({"topLayer": top, "bottomLayer": bottom, "enabled": enabled});
        if let Some(n) = field(pair, "name") {
            match n.as_str() {
                Some(s) => js["name"] = json!(s),
                None => break,
            }
        }
        out.push(js);
    }
    Value::Array(out)
}

/// The `board.ipc2581.sections` string the file gives, or empty.
fn ipc_sections(section: &Value) -> String {
    crate::json::get(section, "board.ipc2581.sections")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// `board.ipc2581.sections`.
pub(crate) fn ipc2581_sections(_current: &Value, _input: Option<&Value>, section: &Value) -> Value {
    json!(ipc_sections(section))
}

/// `board.ipc2581.custom_sections`: true for an explicitly empty choice of sections.
pub(crate) fn ipc2581_custom_sections(
    _current: &Value,
    input: Option<&Value>,
    section: &Value,
) -> Value {
    json!(ipc_sections(section).is_empty() && input == Some(&Value::Bool(true)))
}

// ---------------------------------------------------------------------------------------------
// NET_SETTINGS

/// A colour as `(red, green, blue, alpha)`, each 0 to 255.
type Rgba = (i64, i64, i64, i64);

/// `COLOR4D::UNSPECIFIED`.
const UNSPECIFIED: Rgba = (0, 0, 0, 0);

/// A `COLOR4D` made with its default constructor: opaque black.
const BLACK: Rgba = (0, 0, 0, 255);

/// `( %d , %d , %d` read the way `sscanf` reads it: the integers and what follows.
fn scan_ints(mut s: &str, count: usize) -> Option<(Vec<i64>, &str)> {
    let mut out = Vec::new();
    s = s.trim_start().strip_prefix('(')?;
    for n in 0..count {
        s = s.trim_start();
        if n > 0 {
            s = s.strip_prefix(',')?.trim_start();
        }
        let end = s
            .char_indices()
            .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+'))))
            .map_or(s.len(), |(i, _)| i);
        out.push(s[..end].parse().ok()?);
        s = &s[end..];
    }
    Some((out, s))
}

/// `wxColour::Set( wxString )` for the forms KiCad writes.
fn parse_colour(s: &str) -> Option<Rgba> {
    let clip = |v: i64| v.clamp(0, 255);
    // Byte-wise, so a file's non-ASCII text can't split a character.
    if s.as_bytes()
        .get(..3)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"rgb"))
    {
        if let Some(after) = s[3..].strip_prefix(['a', 'A']) {
            let (v, rest) = scan_ints(after, 3)?;
            let rest = rest.trim_start().strip_prefix(',')?;
            let rest = rest.strip_suffix(')')?.trim();
            let a: f64 = rest.trim_start().parse().ok()?;
            let alpha = (a * 255.0).round() as i64;
            return Some((clip(v[0]), clip(v[1]), clip(v[2]), clip(alpha)));
        }
        let (v, rest) = scan_ints(&s[3..], 3)?;
        rest.trim_start().strip_prefix(')')?;
        return Some((clip(v[0]), clip(v[1]), clip(v[2]), 255));
    }
    if let Some(hex) = s.strip_prefix('#')
        && s.chars().count() == 7
    {
        let end = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        let tmp = u64::from_str_radix(&hex[..end], 16).ok()?;
        return Some((
            ((tmp >> 16) & 0xff) as i64,
            ((tmp >> 8) & 0xff) as i64,
            (tmp & 0xff) as i64,
            255,
        ));
    }
    None
}

/// `COLOR4D::ToCSSString`.
fn css(c: Rgba) -> String {
    if c.3 == 255 {
        format!("rgb({}, {}, {})", c.0, c.1, c.2)
    } else {
        format!("rgba({}, {}, {}, {:.3})", c.0, c.1, c.2, c.3 as f64 / 255.0)
    }
}

/// `json.get<COLOR4D>()` of a string: a default (black) colour that `SetFromWxString` sets when
/// it can.
fn read_colour(s: &str) -> Rgba {
    parse_colour(s).unwrap_or(BLACK)
}

/// A net class in the form `saveNetclass` writes.
struct NetClassJson {
    name: String,
    priority: i64,
    tuning_profile: String,
    pcb_color: String,
    schematic_color: String,
    /// The optional values, in internal units, by key.
    pcb: BTreeMap<&'static str, i32>,
    wire_width: Option<i32>,
    bus_width: Option<i32>,
    line_style: Option<i32>,
}

const PCB_KEYS: [&str; 9] = [
    "clearance",
    "track_width",
    "via_diameter",
    "via_drill",
    "microvia_diameter",
    "microvia_drill",
    "diff_pair_width",
    "diff_pair_gap",
    "diff_pair_via_gap",
];

/// The default class's values, in millimetres, from `netclass.h`.
const PCB_DEFAULTS: [f64; 9] = [0.2, 0.2, 0.6, 0.3, 0.3, 0.1, 0.2, 0.25, 0.25];

impl NetClassJson {
    /// `NETCLASS( aName, aInitWithDefaults )`.
    fn new(name: &str) -> NetClassJson {
        let is_default = name == "Default";
        let mut nc = NetClassJson {
            name: name.to_string(),
            priority: -1,
            tuning_profile: String::new(),
            pcb_color: css(UNSPECIFIED),
            schematic_color: css(UNSPECIFIED),
            pcb: BTreeMap::new(),
            wire_width: None,
            bus_width: None,
            line_style: None,
        };
        if is_default {
            for (key, mm) in PCB_KEYS.iter().zip(PCB_DEFAULTS) {
                nc.pcb.insert(key, mm_to_iu(mm));
            }
            nc.wire_width = Some(sch_mils_to_iu(6));
            nc.bus_width = Some(sch_mils_to_iu(12));
            nc.line_style = Some(0);
        }
        nc
    }

    /// `readNetClass`. `None` where nlohmann would throw.
    fn read(entry: &Value) -> Option<NetClassJson> {
        let name = entry["name"].as_str()?;
        let mut nc = NetClassJson::new(name);
        if let Some(p) = field(entry, "priority").filter(|v| v.is_number()) {
            nc.priority = i64::from(get_int(p)?);
        }
        if let Some(Value::String(t)) = field(entry, "tuning_profile") {
            nc.tuning_profile = t.clone();
        }
        for key in PCB_KEYS {
            if let Some(mm) = number(field(entry, key)) {
                nc.pcb.insert(key, mm_to_iu(mm));
            }
        }
        if let Some(mils) = number(field(entry, "wire_width")) {
            nc.wire_width = Some(sch_mils_to_iu(mils as i32));
        }
        if let Some(mils) = number(field(entry, "bus_width")) {
            nc.bus_width = Some(sch_mils_to_iu(mils as i32));
        }
        if let Some(ls) = field(entry, "line_style").filter(|v| v.is_number()) {
            nc.line_style = Some(get_int(ls)?);
        }
        if let Some(Value::String(c)) = field(entry, "pcb_color") {
            nc.pcb_color = css(read_colour(c));
        }
        if let Some(Value::String(c)) = field(entry, "schematic_color") {
            nc.schematic_color = css(read_colour(c));
        }
        Some(nc)
    }

    /// `saveNetclass`.
    fn save(&self) -> Value {
        let mut js = json!({
            "name": self.name,
            "priority": self.priority,
            "schematic_color": self.schematic_color,
            "pcb_color": self.pcb_color,
            "tuning_profile": self.tuning_profile,
        });
        if let Some(w) = self.wire_width {
            js["wire_width"] = json!(sch_iu_to_mils(w));
        }
        if let Some(w) = self.bus_width {
            js["bus_width"] = json!(sch_iu_to_mils(w));
        }
        if let Some(l) = self.line_style {
            js["line_style"] = json!(l);
        }
        for (key, iu) in &self.pcb {
            js[*key] = float(iu_to_mm(i64::from(*iu)));
        }
        js
    }
}

/// `saveNetclass` of a class a pre-KiCad 6 board file holds. `parseNETCLASS` makes it with
/// `NETCLASS( name )`, which starts from the default class's values, so a value the file
/// doesn't set is that default. A class without a priority has the constructor's -1; the
/// default class `NET_SETTINGS` makes has the one it was given.
pub(crate) fn board_net_class(nc: &lf_board::NetClass) -> Value {
    let mut json = NetClassJson::new("Default");
    json.name = nc.name.clone();
    json.priority = nc.priority.map_or(-1, i64::from);
    json.tuning_profile = nc.tuning_profile.clone();
    let values = [
        nc.clearance,
        nc.track_width,
        nc.via_diameter,
        nc.via_drill,
        nc.microvia_diameter,
        nc.microvia_drill,
        nc.diff_pair_width,
        nc.diff_pair_gap,
        nc.diff_pair_via_gap,
    ];
    for (key, value) in PCB_KEYS.iter().zip(values) {
        if let Some(iu) = value {
            json.pcb.insert(key, iu);
        }
    }
    json.save()
}

/// `net_settings.classes`: the default class, then the others by name.
pub(crate) fn net_classes(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    // The default class stays as it was unless the file gives one.
    let mut default = current
        .as_array()
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or_else(|| NetClassJson::new("Default").save());
    let mut others: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(Value::Array(entries)) = input {
        for entry in entries {
            if !has(entry, "name") {
                continue;
            }
            let Some(nc) = NetClassJson::read(entry) else {
                break;
            };
            if nc.name == "Default" {
                default = nc.save();
            } else {
                others.insert(nc.name.clone(), nc.save());
            }
        }
    }
    let mut out = vec![default];
    out.extend(others.into_values());
    Value::Array(out)
}

/// `net_settings.net_colors`.
pub(crate) fn net_colors(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(map)) = input {
        for (net, colour) in map {
            let Some(s) = colour.as_str() else { break };
            out.insert(net.clone(), json!(css(read_colour(s))));
        }
    }
    Value::Object(out)
}

/// `net_settings.net_chain_classes` and `net_chain_netclasses`: names to names, the empty
/// ones dropped.
pub(crate) fn string_map(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(map)) = input {
        for (key, value) in map {
            let Some(s) = value.as_str() else { break };
            if !s.is_empty() {
                out.insert(key.clone(), json!(s));
            }
        }
    }
    Value::Object(out)
}

/// The elements nlohmann iterates over in a range `for`: an array's or object's members, or
/// a scalar itself, or nothing for `null`.
fn iterated(v: &Value) -> Vec<&Value> {
    match v {
        Value::Null => Vec::new(),
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().collect(),
        v => vec![v],
    }
}

/// `net_settings.netclass_assignments`: each net's classes, sorted and unique.
pub(crate) fn netclass_assignments(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if let Some(Value::Object(map)) = input {
        'nets: for (net, classes) in map {
            for c in iterated(classes) {
                let Some(s) = c.as_str() else { break 'nets };
                out.entry(net.clone()).or_default().insert(s.to_string());
            }
        }
    }
    Value::Object(
        out.into_iter()
            .map(|(k, v)| (k, json!(v.into_iter().collect::<Vec<_>>())))
            .collect(),
    )
}

/// `net_settings.netclass_patterns`, a bus pattern expanded into its members.
pub(crate) fn netclass_patterns(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(Value::Array(entries)) = input {
        for entry in entries {
            let (Some(Value::String(pattern)), Some(Value::String(class))) =
                (field(entry, "pattern"), field(entry, "netclass"))
            else {
                continue;
            };
            for_each_bus_member(pattern, &mut |member| {
                if !out.iter().any(|(p, c)| p == member && c == class) {
                    out.push((member.to_string(), class.clone()));
                }
            });
        }
    }
    Value::Array(
        out.into_iter()
            .map(|(pattern, netclass)| json!({"pattern": pattern, "netclass": netclass}))
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// COMPONENT_CLASS_SETTINGS

/// `component_class_settings.sheet_component_classes`.
pub(crate) fn sheet_component_classes(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut enabled = field(current, "enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(Some(b)) = input.and_then(|v| field(v, "enabled")).map(Value::as_bool) {
        enabled = b;
    }
    json!({ "enabled": enabled })
}

const CONDITION_NAMES: [&str; 7] = [
    "REFERENCE",
    "FOOTPRINT",
    "SIDE",
    "ROTATION",
    "FOOTPRINT_FIELD",
    "CUSTOM",
    "SHEET_NAME",
];

/// `loadAssignment` then `saveAssignment`. `None` where nlohmann would throw.
fn component_class_assignment(v: &Value) -> Option<Value> {
    let class = field(v, "component_class")?.as_str()?;
    let op = field(v, "conditions_operator")?.as_str()?;
    let op = if op == "ALL" { "ALL" } else { "ANY" };
    let mut conditions: Vec<(&str, String, String)> = Vec::new();
    if let Some(map) = field(v, "conditions").and_then(Value::as_object) {
        for (key, data) in map {
            let type_name = key.split('-').next().unwrap_or_default();
            let type_name = CONDITION_NAMES
                .iter()
                .find(|n| **n == type_name)
                .copied()
                .unwrap_or("REFERENCE");
            let mut primary = String::new();
            let mut secondary = String::new();
            if let Some(p) = field(data, "primary") {
                primary = p.as_str()?.to_string();
            }
            if let Some(s) = field(data, "secondary") {
                secondary = s.as_str()?.to_string();
            }
            conditions.push((type_name, primary, secondary));
        }
    }
    let mut conditions_json = Value::Null;
    for (type_name, primary, secondary) in conditions {
        let mut condition = Value::Null;
        if !primary.is_empty() {
            crate::json::set(&mut condition, "primary", json!(primary));
        }
        if !secondary.is_empty() {
            crate::json::set(&mut condition, "secondary", json!(secondary));
        }
        let mut unique = type_name.to_string();
        let mut suffix = 1;
        while has(&conditions_json, &unique) {
            unique = format!("{type_name}-{suffix}");
            suffix += 1;
        }
        if conditions_json.is_null() {
            conditions_json = json!({});
        }
        conditions_json[unique] = condition;
    }
    Some(
        json!({"component_class": class, "conditions_operator": op, "conditions": conditions_json}),
    )
}

/// `component_class_settings.assignments`.
pub(crate) fn component_class_assignments(
    current: &Value,
    input: Option<&Value>,
    _: &Value,
) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let mut out = Vec::new();
    for e in entries {
        match component_class_assignment(e) {
            Some(a) => out.push(a),
            None => break,
        }
    }
    Value::Array(out)
}

// ---------------------------------------------------------------------------------------------
// TUNING_PROFILES

/// `LSET::Name( LSET::NameToLayer( name ) )`.
fn canonical_layer(name: &str) -> String {
    PcbLayerId(PcbLayerId::name_to_layer(name)).name()
}

fn req<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    field(v, key)
}

fn req_int(v: &Value, key: &str) -> Option<i64> {
    req(v, key)
        .filter(|v| v.is_number())
        .and_then(get_int)
        .map(i64::from)
}

/// `readUserDefinedProfileConfigurationLine` then `saveUserDefinedProfileConfigurationLine`.
fn tuning_profile(entry: &Value) -> Option<Value> {
    let name = req(entry, "profile_name")?.as_str()?;
    let kind = req_int(entry, "type")?;
    let impedance = number(req(entry, "target_impedance"))?;
    let frequency = number(req(entry, "frequency"))?;
    let solder_mask = req(entry, "model_solder_mask")?.as_bool()?;
    let time_domain = req(entry, "enable_time_domain_tuning")?.as_bool()?;
    let via_delay = req_int(entry, "via_prop_delay")?;
    let bridge_delay = req_int(entry, "net_chain_bridge_prop_delay")?;
    let mut layers = Vec::new();
    for layer in iterated(req(entry, "layer_entries").unwrap_or(&Value::Null)) {
        if !layer.is_object() {
            continue;
        }
        layers.push(json!({
            "signal_layer": canonical_layer(req(layer, "signal_layer")?.as_str()?),
            "top_reference_layer": canonical_layer(req(layer, "top_reference_layer")?.as_str()?),
            "bottom_reference_layer":
                canonical_layer(req(layer, "bottom_reference_layer")?.as_str()?),
            "width": req_int(layer, "width")?,
            "diff_pair_gap": req_int(layer, "diff_pair_gap")?,
            "delay": req_int(layer, "delay")?,
        }));
    }
    let mut vias = Vec::new();
    for via in iterated(req(entry, "via_overrides").unwrap_or(&Value::Null)) {
        if !has(via, "signal_layer_from") {
            continue;
        }
        vias.push(json!({
            "signal_layer_from": canonical_layer(req(via, "signal_layer_from")?.as_str()?),
            "signal_layer_to": canonical_layer(req(via, "signal_layer_to")?.as_str()?),
            "via_layer_from": canonical_layer(req(via, "via_layer_from")?.as_str()?),
            "via_layer_to": canonical_layer(req(via, "via_layer_to")?.as_str()?),
            "delay": req_int(via, "delay")?,
        }));
    }
    Some(json!({
        "profile_name": name,
        "type": kind,
        "target_impedance": float(impedance),
        "frequency": float(frequency),
        "model_solder_mask": solder_mask,
        "enable_time_domain_tuning": time_domain,
        "layer_entries": layers,
        "via_prop_delay": via_delay,
        "via_overrides": vias,
        "net_chain_bridge_prop_delay": bridge_delay,
    }))
}

/// `tuning_profiles.tuning_profiles_impedance_geometric`.
pub(crate) fn tuning_profiles(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let mut out = Vec::new();
    for e in entries {
        if !has(e, "profile_name") {
            continue;
        }
        match tuning_profile(e) {
            Some(p) => out.push(p),
            None => break,
        }
    }
    Value::Array(out)
}

// ---------------------------------------------------------------------------------------------
// BOARD_DESIGN_SETTINGS

/// `SeverityToString( SeverityFromString( s ) )`.
fn severity(s: &str) -> &'static str {
    match s {
        "warning" => "warning",
        "ignore" => "ignore",
        _ => "error",
    }
}

/// `rule_severities`: a severity for every DRC item with a settings key, from `current`.
pub(crate) fn rule_severities(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out = current.clone();
    let Some(Value::Object(map)) = input else {
        return out;
    };
    let Some(state) = out.as_object_mut() else {
        return current.clone();
    };
    // The KiCad 8 key goes first, so that a current `hole_to_hole` wins.
    if let Some(v) = map.get("hole_near_hole") {
        let Some(s) = v.as_str() else { return out };
        state.insert("hole_to_hole".into(), json!(severity(s)));
    }
    let keys: Vec<String> = state.keys().cloned().collect();
    for key in keys {
        if let Some(v) = map.get(&key) {
            let Some(s) = v.as_str() else { break };
            state.insert(key, json!(severity(s)));
        }
    }
    out
}

/// `drc_exclusions`: the exclusion objects that name a marker, canonical, sorted by their
/// marker's bytes and without duplicates.
pub(crate) fn drc_exclusions(_current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut set: BTreeMap<Vec<u8>, Value> = BTreeMap::new();
    if let Some(Value::Array(entries)) = input {
        for entry in entries.iter().filter(|e| e.is_object()) {
            let exclusion = Exclusion::from_json(entry);
            if let Some(key) = exclusion.sort_key().filter(|k| !k.is_empty()) {
                set.entry(key).or_insert_with(|| exclusion.to_json());
            }
        }
    }
    Value::Array(set.into_values().collect())
}

/// `track_widths`.
pub(crate) fn track_widths(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let mut out = Vec::new();
    for e in entries {
        if json_empty(e) {
            continue;
        }
        let Some(mm) = get_double(e) else { break };
        out.push(float(iu_to_mm(i64::from(mm_to_iu(mm)))));
    }
    Value::Array(out)
}

/// The listed members of an entry in millimetres, each through `mmToIU` and back; `None`
/// where `get<double>` throws.
fn mm_fields(entry: &Value, keys: &[&'static str]) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for key in keys {
        let mm = get_double(&entry[*key])?;
        out.insert((*key).into(), float(iu_to_mm(i64::from(mm_to_iu(mm)))));
    }
    Some(out)
}

/// The `via_dimensions` and `diff_pair_dimensions` shape: objects with every one of `keys`.
fn dimension_list(current: &Value, input: Option<&Value>, keys: &[&'static str]) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let mut out = Vec::new();
    for e in entries {
        if json_empty(e) || !e.is_object() || !keys.iter().all(|k| has(e, k)) {
            continue;
        }
        match mm_fields(e, keys) {
            Some(m) => out.push(Value::Object(m)),
            None => break,
        }
    }
    Value::Array(out)
}

/// `via_dimensions`.
pub(crate) fn via_dimensions(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    dimension_list(current, input, &["diameter", "drill"])
}

/// `diff_pair_dimensions`.
pub(crate) fn diff_pair_dimensions(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    dimension_list(current, input, &["width", "gap", "via_gap"])
}

/// `MAX_MICROVIA_STACK_PITCH_MM`.
const MAX_MICROVIA_STACK_PITCH_MM: f64 = 25.0;

/// `via_stack_presets`.
pub(crate) fn via_stack_presets(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let Some(Value::Array(entries)) = input else {
        return current.clone();
    };
    let copper_layer = |e: &Value, key: &str, fallback: PcbLayerId| -> PcbLayerId {
        let Some(Value::String(name)) = field(e, key) else {
            return fallback;
        };
        let layer = PcbLayerId::name_to_layer(name);
        if (0..128).contains(&layer) && layer & 1 == 0 && PcbLayerId(layer).is_copper() {
            PcbLayerId(layer)
        } else {
            fallback
        }
    };
    let bool_or = |e: &Value, key: &str, fallback: bool| match field(e, key) {
        Some(Value::Bool(b)) => *b,
        _ => fallback,
    };
    let mm_or = |e: &Value, key: &str| -> i32 {
        let Some(mm) = number(field(e, key)) else {
            return 0;
        };
        if mm < 0.0 || mm > iu_to_mm(i64::from(i32::MAX)) {
            return 0;
        }
        mm_to_iu(mm)
    };
    let bounded_mm_or = |e: &Value, key: &str, max: f64| -> i32 {
        let Some(mm) = number(field(e, key)) else {
            return 0;
        };
        mm_to_iu(mm.clamp(0.0, max))
    };
    let mut names: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for e in entries {
        let Some(Value::String(name)) = field(e, "name").filter(|_| !json_empty(e)) else {
            continue;
        };
        let lower = name.to_lowercase();
        if names.contains(&lower) {
            continue;
        }
        names.push(lower);
        let mm = |iu: i32| float(iu_to_mm(i64::from(iu)));
        out.push(json!({
            "name": name,
            "start_layer": copper_layer(e, "start_layer", PcbLayerId::F_CU).name(),
            "end_layer": copper_layer(e, "end_layer", PcbLayerId::IN1_CU).name(),
            "staggered": bool_or(e, "staggered", false),
            "via_size": mm(mm_or(e, "via_size")),
            "via_drill": mm(mm_or(e, "via_drill")),
            "use_netclass": bool_or(e, "use_netclass", false),
            "filled": bool_or(e, "filled", true),
            "capped": bool_or(e, "capped", false),
            "pitch": mm(bounded_mm_or(e, "pitch", MAX_MICROVIA_STACK_PITCH_MM)),
        }));
    }
    Value::Array(out)
}

const TEARDROP_TARGETS: [&str; 3] = ["td_round_shape", "td_rect_shape", "td_track_end"];

/// `teardrop_options`.
pub(crate) fn teardrop_options(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    const KEYS: [&str; 5] = [
        "td_onvia",
        "td_onpthpad",
        "td_onsmdpad",
        "td_ontrackend",
        "td_onroundshapesonly",
    ];
    let mut state = current
        .as_array()
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    if let Some(Value::Array(entries)) = input {
        'entries: for entry in entries {
            if json_empty(entry) || !entry.is_object() {
                continue;
            }
            for key in KEYS {
                if let Some(v) = field(entry, key) {
                    let Some(b) = v.as_bool() else { break 'entries };
                    state[key] = json!(b);
                }
            }
            // The legacy keys go to the parameters, read there.
            if legacy_teardrop_keys(entry, &mut [json!({}), json!({}), json!({})]).is_none() {
                break;
            }
        }
    }
    json!([state])
}

/// The legacy per-target keys of a `teardrop_options` entry, applied to each target's
/// parameters. `None` where nlohmann would throw.
fn legacy_teardrop_keys(entry: &Value, params: &mut [Value; 3]) -> Option<()> {
    for p in params.iter_mut() {
        if let Some(v) = field(entry, "td_allow_use_two_tracks") {
            p["td_allow_use_two_tracks"] = json!(v.as_bool()?);
        }
        if let Some(v) = field(entry, "td_curve_segcount")
            && get_int(v)? > 0
        {
            p["td_curve_segcount"] = json!(1);
        }
        if let Some(v) = field(entry, "td_on_pad_in_zone") {
            p["td_on_pad_in_zone"] = json!(v.as_bool()?);
        }
    }
    Some(())
}

/// `teardrop_parameters`: one entry per target, after `teardrop_options`' legacy keys.
pub(crate) fn teardrop_parameters(
    current: &Value,
    input: Option<&Value>,
    section: &Value,
) -> Value {
    let cur = current.as_array().cloned().unwrap_or_default();
    let mut params: [Value; 3] = std::array::from_fn(|i| {
        cur.iter()
            .find(|e| {
                field(e, "td_target_name").and_then(Value::as_str) == Some(TEARDROP_TARGETS[i])
            })
            .cloned()
            .unwrap_or_else(|| json!({}))
    });
    if let Some(Value::Array(options)) = field(section, "teardrop_options") {
        for entry in options {
            if json_empty(entry) || !entry.is_object() {
                continue;
            }
            if legacy_teardrop_keys(entry, &mut params).is_none() {
                break;
            }
        }
    }
    if let Some(Value::Array(entries)) = input {
        'entries: for entry in entries {
            if json_empty(entry) || !entry.is_object() || !has(entry, "td_target_name") {
                continue;
            }
            let Some(target) = entry["td_target_name"].as_str() else {
                break;
            };
            let Some(idx) = TEARDROP_TARGETS.iter().position(|t| *t == target) else {
                continue;
            };
            let p = &mut params[idx];
            for (key, kind) in [
                ("td_enabled", 'b'),
                ("td_maxlen", 'm'),
                ("td_maxheight", 'm'),
                ("td_length_ratio", 'd'),
                ("td_height_ratio", 'd'),
                ("td_curve_segcount", 'c'),
                ("td_width_to_size_filter_ratio", 'd'),
                ("td_allow_use_two_tracks", 'b'),
                ("td_on_pad_in_zone", 'b'),
            ] {
                let Some(v) = field(entry, key) else { continue };
                match kind {
                    'b' => {
                        let Some(b) = v.as_bool() else { break 'entries };
                        p[key] = json!(b);
                    }
                    'm' => {
                        let Some(mm) = get_double(v) else {
                            break 'entries;
                        };
                        p[key] = float(iu_to_mm(i64::from(mm_to_iu(mm))));
                    }
                    'd' => {
                        let Some(d) = get_double(v) else {
                            break 'entries;
                        };
                        p[key] = float(d);
                    }
                    _ => {
                        let Some(n) = get_int(v) else { break 'entries };
                        if n > 0 {
                            p["td_curve_segcount"] = json!(1);
                        }
                    }
                }
            }
        }
    }
    for (p, target) in params.iter_mut().zip(TEARDROP_TARGETS) {
        p["td_target_name"] = json!(target);
    }
    Value::Array(params.into())
}

/// `PNS::MEANDER_SETTINGS`' defaults in their stored form.
fn meander_defaults() -> Value {
    json!({
        "min_amplitude": 0.2,
        "max_amplitude": 1.0,
        "spacing": 0.6,
        "corner_style": 1,
        "corner_radius_percentage": 80,
        "single_sided": false,
    })
}

/// `read_settings` then `make_settings`. `None` where nlohmann would throw.
fn meander(entry: &Value) -> Option<Value> {
    let mut s = meander_defaults();
    for key in ["min_amplitude", "max_amplitude", "spacing"] {
        if let Some(v) = field(entry, key) {
            s[key] = float(iu_to_mm(i64::from(mm_to_iu(get_double(v)?))));
        }
    }
    if let Some(v) = field(entry, "corner_style") {
        let chamfer = v.is_number() && get_double(v) == Some(0.0);
        s["corner_style"] = json!(if chamfer { 0 } else { 1 });
    }
    if let Some(v) = field(entry, "corner_radius_percentage") {
        s["corner_radius_percentage"] = json!(get_int(v)?);
    }
    if let Some(v) = field(entry, "single_sided") {
        s["single_sided"] = json!(v.as_bool()?);
    }
    Some(s)
}

/// `tuning_pattern_settings`.
pub(crate) fn tuning_pattern_settings(current: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mut out = current.clone();
    if !out.is_object() {
        out = json!({});
    }
    let Some(input) = input else { return out };
    for key in [
        "single_track_defaults",
        "diff_pair_defaults",
        "diff_pair_skew_defaults",
    ] {
        if let Some(entry) = field(input, key) {
            match meander(entry) {
                Some(s) => out[key] = s,
                None => break,
            }
        }
    }
    out
}

/// `defaults.zones.hatch_orientation`.
pub(crate) fn zone_hatch_orientation(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    float(input.and_then(get_double).unwrap_or(0.0))
}

/// `defaults.zones.pad_connection`.
pub(crate) fn zone_pad_connection(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    json!(input.and_then(get_int).unwrap_or(1))
}

/// `defaults.zones.corner_smoothing`: a `CORNER_SMOOTHING` value, or none.
pub(crate) fn zone_corner_smoothing(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    json!(
        input
            .and_then(get_int)
            .filter(|v| (0..=2).contains(v))
            .unwrap_or(0)
    )
}

/// `defaults.zones.corner_radius`.
pub(crate) fn zone_corner_radius(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    let mm = input.and_then(get_double).unwrap_or(0.0);
    float(iu_to_mm(i64::from(mm_to_iu(mm))))
}

/// `defaults.zones.remove_islands`.
pub(crate) fn zone_remove_islands(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    json!(input.and_then(get_int).unwrap_or(0))
}

/// `defaults.zones.min_island_area`: square millimetres through square internal units.
pub(crate) fn zone_min_island_area(_c: &Value, input: Option<&Value>, _: &Value) -> Value {
    let iu_per_mm2 = 1e6 * 1e6;
    let v = input.and_then(get_double).unwrap_or(10.0);
    float((v * iu_per_mm2) as i64 as f64 / iu_per_mm2)
}
