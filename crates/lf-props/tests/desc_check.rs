// Ported from KiCad: none (a check of Leadframe's property tables against KiCad's `_DESC` blocks)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every property KiCad registers in a `_DESC` block under `pcbnew/` or `common/` is either in
//! Leadframe's tables, with KiCad's group, type and choices, or listed in `desc_pending.toml`
//! with what will bring it.
//!
//! The C++ is read as text: comments are stripped, each `static struct ..._DESC { ... }` block
//! is found by its braces, and each `AddProperty( ... )` and `ReplaceProperty( ... )` call in
//! it is split into its arguments. The property is the `new PROPERTY<CLASS, TYPE>( _HKI( name ),
//! ..., PT_DISPLAY )` expression (or the variable that holds one), and the group is the
//! argument after it, a literal or a `const wxString` named in the file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lf_props::{PropType, PropertyDesc};
use serde::Deserialize;

/// The caption KiCad's panel gives properties registered without a group.
const NO_GROUP: &str = "Basic Properties";

/// One property as a `_DESC` block registers it.
#[derive(Debug, Clone)]
struct KicadProperty {
    class: String,
    name: String,
    /// `PROPERTY`, `PROPERTY_ENUM`, or a property class of its own.
    kind: String,
    ty: String,
    display: Option<String>,
    group: String,
    file: String,
}

#[derive(Debug, Deserialize)]
struct Pending {
    pending: Vec<PendingEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingEntry {
    class: String,
    /// The properties left; absent for a class left whole.
    properties: Option<Vec<String>>,
    owner: String,
}

fn vendor() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad")
}

fn cpp_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("vendor/kicad is checked out")
        .map(|e| e.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            cpp_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "cpp") {
            out.push(path);
        }
    }
}

/// The source with comments blanked out, string literals kept.
fn strip_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                out.push_str(&src[start..i.min(b.len())]);
            }
            b'\'' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'\'' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                out.push_str(&src[start..i.min(b.len())]);
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
                out.push(' ');
            }
            _ => {
                let start = i;
                while i < b.len() && !matches!(b[i], b'"' | b'\'' | b'/') {
                    i += 1;
                }
                if i == start {
                    i += 1;
                }
                out.push_str(&src[start..i]);
            }
        }
    }
    out
}

/// The index just past the bracket that closes the one at `open`, skipping string literals.
fn close(text: &str, open: usize, l: u8, r: u8) -> usize {
    let b = text.as_bytes();
    let mut depth = 0;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            c if c == l => depth += 1,
            c if c == r => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    panic!("unbalanced {} at {open}", l as char)
}

/// The arguments between the parenthesis at `open` and its match, split at top-level commas.
fn args(text: &str, open: usize) -> Vec<String> {
    let end = close(text, open, b'(', b')');
    let inner = &text[open + 1..end - 1];
    let b = inner.as_bytes();
    let (mut out, mut depth, mut start, mut i) = (Vec::new(), 0i32, 0, 0);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            // `->` is no closing angle bracket.
            b'-' if b.get(i + 1) == Some(&b'>') => i += 1,
            b'(' | b'<' | b'{' | b'[' => depth += 1,
            b')' | b'>' | b'}' | b']' => depth -= 1,
            b',' if depth == 0 => {
                out.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        out.push(last.to_string());
    }
    out
}

/// The text of `_HKI( "x" )` or `wxT( "x" )`, or `None` when the expression isn't a literal.
fn literal(expr: &str) -> Option<String> {
    let expr = expr.trim();
    let inner = ["_HKI", "wxT", "wxS", "_"].iter().find_map(|m| {
        let rest = expr.strip_prefix(m)?.trim_start();
        let rest = rest.strip_prefix('(')?.strip_suffix(')')?;
        Some(rest.trim())
    });
    let s = inner.unwrap_or(expr);
    let s = s.strip_prefix('"')?.strip_suffix('"')?;
    Some(s.to_string())
}

/// Every `PT_` display named in the text, the first one.
fn display(text: &str) -> Option<String> {
    let at = text.find("PT_")?;
    let rest = &text[at..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

/// The value of `ident` where the file sets it: `ident = <value>;`.
fn assigned<'a>(text: &'a str, ident: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = text[from..].find(ident) {
        let at = from + at;
        from = at + ident.len();
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let rest = text[from..].trim_start();
        if let Some(rest) = rest.strip_prefix('=') {
            if rest.starts_with('=') {
                continue;
            }
            let end = rest.find(';')?;
            return Some(rest[..end].trim());
        }
    }
    None
}

/// `FIELD_T` names as `GetDefaultFieldName` gives them, untranslated.
fn field_name(field: &str) -> String {
    match field.trim().trim_start_matches("FIELD_T::") {
        "REFERENCE" => "Reference",
        "VALUE" => "Value",
        "FOOTPRINT" => "Footprint",
        "DATASHEET" => "Datasheet",
        "DESCRIPTION" => "Description",
        other => panic!("an unknown field {other}"),
    }
    .to_string()
}

/// The properties one `new ...( ... )` expression registers. `before` is the block's text up
/// to the call, for the loop a field property sits in.
fn properties_of_expr(
    expr: &str,
    block: &str,
    before: &str,
    group: &str,
    file: &str,
) -> Vec<KicadProperty> {
    let expr = expr.trim();
    let expr = match expr.strip_prefix("new ") {
        Some(e) => e.trim(),
        None => {
            let value = assigned(block, expr)
                .unwrap_or_else(|| panic!("{file}: can't find the property {expr}"));
            value
                .strip_prefix("new ")
                .unwrap_or_else(|| panic!("{file}: {expr} isn't a new property"))
                .trim()
        }
    };
    let kind_end = expr
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(expr.len());
    let kind = &expr[..kind_end];
    if kind == "PCB_FOOTPRINT_FIELD_PROPERTY" {
        // `for( FIELD_T fieldType : { FIELD_T::VALUE, ... } )` just before the call.
        let at = before.rfind("FIELD_T fieldType").expect("the field loop");
        let list = &before[at..];
        let open = list.find('{').expect("the field list");
        let end = close(list, open, b'{', b'}');
        return list[open + 1..end - 1]
            .split(',')
            .map(|f| KicadProperty {
                class: "FOOTPRINT".into(),
                name: field_name(f),
                kind: kind.into(),
                ty: "wxString".into(),
                display: None,
                group: group.into(),
                file: file.into(),
            })
            .collect();
    }
    let rest = &expr[kind_end..];
    let lt = rest.find('<').unwrap_or_else(|| panic!("{file}: {expr}"));
    let gt = close(rest, lt, b'<', b'>');
    let template = args(&format!("({})", &rest[lt + 1..gt - 1]), 0);
    let paren = rest[gt..].find('(').expect("the property's arguments") + gt;
    let inner = args(rest, paren);
    let name = literal(&inner[0])
        .unwrap_or_else(|| panic!("{file}: the property name {} isn't a literal", inner[0]));
    vec![KicadProperty {
        class: template[0].clone(),
        name,
        kind: kind.into(),
        ty: template[1].clone(),
        display: display(&inner[1..].join(",")),
        group: group.into(),
        file: file.into(),
    }]
}

/// The group argument as text: a literal, or a variable the file sets to one.
fn group_of(expr: Option<&String>, text: &str, file: &str) -> String {
    let Some(expr) = expr else {
        return NO_GROUP.to_string();
    };
    if let Some(s) = literal(expr) {
        return s;
    }
    let value = assigned(text, expr).unwrap_or_else(|| panic!("{file}: the group {expr}"));
    literal(value).unwrap_or_else(|| panic!("{file}: the group {expr} = {value}"))
}

/// Every property registered in every `_DESC` block.
fn kicad_properties() -> (Vec<KicadProperty>, BTreeMap<String, Vec<String>>) {
    let mut files = Vec::new();
    cpp_files(&vendor().join("pcbnew"), &mut files);
    cpp_files(&vendor().join("common"), &mut files);
    let mut props = Vec::new();
    let mut enums = BTreeMap::new();
    for path in files {
        let src = std::fs::read_to_string(&path).expect("the file reads");
        if !src.contains("_DESC") && !src.contains("ENUM_MAP<") {
            continue;
        }
        let text = strip_comments(&src);
        let file = path
            .strip_prefix(vendor())
            .unwrap_or(&path)
            .display()
            .to_string();
        enum_maps(&text, &mut enums);
        let mut from = 0;
        while let Some(at) = text[from..].find("static struct ") {
            let at = from + at;
            from = at + 1;
            let head = &text[at + "static struct ".len()..];
            let ident_end = head
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(head.len());
            if !head[..ident_end].ends_with("_DESC") {
                continue;
            }
            let Some(open) = head[ident_end..].find('{').map(|o| o + ident_end) else {
                continue;
            };
            if head[ident_end..open].contains(';') {
                continue;
            }
            let end = close(head, open, b'{', b'}');
            let block = &head[open..end];
            props.extend(block_properties(block, &text, &file));
        }
    }
    (props, enums)
}

fn block_properties(block: &str, text: &str, file: &str) -> Vec<KicadProperty> {
    let mut out = Vec::new();
    let mut from = 0;
    loop {
        let add = block[from..].find("AddProperty(").map(|a| (a, false));
        let replace = block[from..].find("ReplaceProperty(").map(|a| (a, true));
        let next = match (add, replace) {
            (Some(a), Some(r)) => Some(if a.0 < r.0 { a } else { r }),
            (a, r) => a.or(r),
        };
        let Some((at, is_replace)) = next else {
            break;
        };
        let at = from + at;
        let open = block[at..].find('(').expect("the call") + at;
        let a = args(block, open);
        let (expr, group) = if is_replace {
            (&a[2], a.get(3))
        } else {
            (&a[0], a.get(1))
        };
        let group = group_of(group, text, file);
        out.extend(properties_of_expr(expr, block, &block[..at], &group, file));
        from = open;
    }
    out
}

/// `ENUM_MAP<T>::Instance().Map( x, _HKI( "name" ) )...`: each enum's names in order, as
/// a chain on `Instance()` or on a variable that holds it.
fn enum_maps(text: &str, maps: &mut BTreeMap<String, Vec<String>>) {
    let mut from = 0;
    while let Some(at) = text[from..].find("ENUM_MAP<") {
        let at = from + at;
        from = at + 1;
        let lt = at + "ENUM_MAP".len();
        let gt = close(text, lt, b'<', b'>');
        let ty = text[lt + 1..gt - 1].trim().to_string();
        let rest = &text[gt..];
        let mut chains = Vec::new();
        // The map's variable: `ENUM_MAP<T>& var = ENUM_MAP<T>::Instance();` names it after the
        // type, and `auto& var = ENUM_MAP<T>::Instance();` before it.
        let declared = if let Some(var) = rest.strip_prefix('&') {
            let var = var.trim_start();
            let end = var
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(var.len());
            Some(var[..end].to_string())
        } else if rest.starts_with("::Instance()") {
            let before = text[..at].trim_end();
            before.strip_suffix('=').and_then(|b| {
                let b = b.trim_end();
                let start = b
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(0, |i| i + 1);
                let var = &b[start..];
                (!var.is_empty()).then(|| var.to_string())
            })
        } else {
            None
        };
        if let Some(var) = declared {
            let mut search = 0;
            let pattern = format!("{var}.");
            while let Some(p) = rest[search..].find(&pattern) {
                let p = search + p + var.len();
                let chain = &rest[p..];
                chains.push(&chain[..chain.find(';').unwrap_or(chain.len())]);
                search = p;
            }
        } else if let Some(chain) = rest.strip_prefix("::Instance()") {
            chains.push(&chain[..chain.find(';').unwrap_or(chain.len())]);
        }
        let mut names = Vec::new();
        for chain in chains {
            let mut c = 0;
            while let Some(m) = chain[c..].find(".Map(") {
                let open = c + m + ".Map".len();
                let a = args(chain, open);
                if let Some(name) = a.get(1).and_then(|n| literal(n)) {
                    names.push(name);
                }
                c = open;
            }
        }
        // A chain that starts at `Choices()` and one that starts at the first `Map` overlap.
        let mut seen = BTreeSet::new();
        names.retain(|n| seen.insert(n.clone()));
        if !names.is_empty() {
            maps.entry(ty).or_insert(names);
        }
    }
}

/// The type a ported property must have, from KiCad's C++ type and display.
fn expected_type(p: &KicadProperty) -> Option<PropType> {
    let display = p.display.as_deref();
    if display == Some("PT_NET") {
        return Some(PropType::Net);
    }
    if p.kind == "PROPERTY_ENUM" {
        return Some(if p.ty == "PCB_LAYER_ID" {
            PropType::Layer
        } else {
            PropType::Choice
        });
    }
    let ty = p.ty.replace(' ', "");
    let ty = ty
        .strip_prefix("std::optional<")
        .and_then(|t| t.strip_suffix('>'))
        .unwrap_or(&ty);
    match ty {
        "bool" => Some(PropType::Bool),
        "wxString" => Some(PropType::Text),
        "EDA_ANGLE" => Some(PropType::Angle),
        "LSET" => Some(PropType::LayerSet),
        "COLOR4D" | "KIGFX::COLOR4D" => Some(PropType::Color),
        "int" | "unsignedint" | "longlong" | "long" => match display {
            Some("PT_SIZE") => Some(PropType::Length),
            Some("PT_COORD") => Some(PropType::Coord),
            Some("PT_DEGREE" | "PT_DECIDEGREE") => Some(PropType::Angle),
            None | Some("PT_DEFAULT") => Some(PropType::Int),
            _ => None,
        },
        "double" | "float" => match display {
            Some("PT_RATIO") => Some(PropType::Ratio),
            Some("PT_DEGREE" | "PT_DECIDEGREE") => Some(PropType::Angle),
            None | Some("PT_DEFAULT") => Some(PropType::Float),
            _ => None,
        },
        _ => None,
    }
}

fn pending() -> Vec<PendingEntry> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("desc_pending.toml");
    let text = std::fs::read_to_string(path).expect("desc_pending.toml reads");
    toml::from_str::<Pending>(&text)
        .expect("desc_pending.toml parses")
        .pending
}

#[test]
fn every_kicad_property_is_ported_or_pending() {
    let (kicad, enums) = kicad_properties();
    assert!(kicad.len() > 300, "the parser finds KiCad's properties");
    let ported: Vec<&PropertyDesc> = lf_props::ported().collect();
    let pending = pending();
    let mut problems = Vec::new();

    let kicad_names: BTreeSet<(&str, &str)> = kicad
        .iter()
        .map(|p| (p.class.as_str(), p.name.as_str()))
        .collect();
    let kicad_classes: BTreeSet<&str> = kicad.iter().map(|p| p.class.as_str()).collect();

    for p in &kicad {
        let port = ported
            .iter()
            .find(|d| d.class == p.class && d.name == p.name);
        let waits = pending.iter().any(|e| {
            e.class == p.class
                && e.properties
                    .as_ref()
                    .is_none_or(|names| names.contains(&p.name))
        });
        match port {
            None if !waits => problems.push(format!(
                "{} {:?} ({}) is neither ported nor pending",
                p.class, p.name, p.file
            )),
            None => {}
            Some(d) => {
                if waits {
                    problems.push(format!(
                        "{} {:?} is ported but still pending",
                        p.class, p.name
                    ));
                }
                match expected_type(p) {
                    Some(ty) if ty == d.ty => {}
                    ty => problems.push(format!(
                        "{} {:?}: KiCad's {} {} {:?} is {ty:?}, ported as {:?}",
                        p.class, p.name, p.kind, p.ty, p.display, d.ty
                    )),
                }
                if d.group != p.group {
                    problems.push(format!(
                        "{} {:?}: group {:?}, KiCad's is {:?}",
                        p.class, p.name, d.group, p.group
                    ));
                }
                if d.ty == PropType::Choice {
                    match enums.get(&p.ty) {
                        Some(names) if names.iter().eq(d.choices.iter()) => {}
                        names => problems.push(format!(
                            "{} {:?}: choices {:?}, KiCad's {} has {names:?}",
                            p.class, p.name, d.choices, p.ty
                        )),
                    }
                }
            }
        }
    }

    for d in &ported {
        if !kicad_names.contains(&(d.class, d.name)) {
            problems.push(format!(
                "{} {:?} is ported but KiCad has no such property",
                d.class, d.name
            ));
        }
    }

    for e in &pending {
        if e.owner.trim().is_empty() {
            problems.push(format!("{}: a pending entry names no owner", e.class));
        }
        if !kicad_classes.contains(e.class.as_str()) {
            problems.push(format!("{}: KiCad registers no such class", e.class));
        }
        match &e.properties {
            None => {
                if ported.iter().any(|d| d.class == e.class) {
                    problems.push(format!(
                        "{} is pending as a whole but has ported properties",
                        e.class
                    ));
                }
            }
            Some(names) => {
                for n in names {
                    if !kicad_names.contains(&(e.class.as_str(), n.as_str())) {
                        problems.push(format!("{} {n:?} is pending but not in KiCad", e.class));
                    }
                }
            }
        }
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
