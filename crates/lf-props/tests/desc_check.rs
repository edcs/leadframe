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
    /// For `ReplaceProperty`, the base class whose property of that name it replaces.
    replaces: Option<(String, String)>,
    /// The class `IsAvailableFor` looks an override up by: the template's third argument, or
    /// the class.
    base: String,
}

/// A class's `InheritsAfter` bases, in order, and the base properties it masks.
#[derive(Debug, Default, Clone)]
struct ClassInfo {
    bases: Vec<String>,
    masked: BTreeSet<(String, String)>,
    /// `OverrideAvailability( this, base, name, []{ return false; } )`: never shown for an item
    /// of this class.
    never: BTreeSet<(String, String)>,
}

/// What the `_DESC` blocks register.
struct Kicad {
    props: Vec<KicadProperty>,
    enums: BTreeMap<String, Vec<String>>,
    classes: BTreeMap<String, ClassInfo>,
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
                replaces: None,
                base: "FOOTPRINT".into(),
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
        replaces: None,
        base: template.get(2).unwrap_or(&template[0]).clone(),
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
fn kicad_properties() -> Kicad {
    let mut files = Vec::new();
    cpp_files(&vendor().join("pcbnew"), &mut files);
    cpp_files(&vendor().join("common"), &mut files);
    let mut props = Vec::new();
    let mut enums = BTreeMap::new();
    let mut classes = BTreeMap::new();
    for path in files {
        let src = std::fs::read_to_string(&path).expect("the file reads");
        if !src.contains("_DESC") && !src.contains("ENUM_MAP<") {
            continue;
        }
        let text = without_undefined(&strip_comments(&src));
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
            class_info(block, &mut classes);
        }
    }
    Kicad {
        props,
        enums,
        classes,
    }
}

/// Macros no KiCad build defines: a `_DESC` block inside `#ifdef` one of them registers
/// nothing (`PCB_GENERATOR_DESC` is inside `#ifdef GENERATOR_ORDER`).
const UNDEFINED_MACROS: &[&str] = &["GENERATOR_ORDER"];

/// The text without the parts inside `#ifdef` an undefined macro.
fn without_undefined(text: &str) -> String {
    let mut out = text.to_string();
    for m in UNDEFINED_MACROS {
        let open = format!("#ifdef {m}");
        while let Some(at) = out.find(&open) {
            let end = out[at..]
                .find("#endif")
                .map_or(out.len(), |e| at + e + "#endif".len());
            out.replace_range(at..end, "");
        }
    }
    out
}

/// The class in `TYPE_HASH( X )`.
fn type_hash(expr: &str) -> Option<String> {
    let rest = expr.trim().strip_prefix("TYPE_HASH")?.trim_start();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner.trim().to_string())
}

/// The block's `InheritsAfter` and `Mask` calls.
fn class_info(block: &str, classes: &mut BTreeMap<String, ClassInfo>) {
    let mut from = 0;
    while let Some(at) = block[from..].find("OverrideAvailability(") {
        let open = from + at + "OverrideAvailability".len();
        from = open + 1;
        let a = args(block, open);
        let never = a
            .get(3)
            .is_some_and(|f| f.replace(' ', "").ends_with("{returnfalse;}"));
        if let (true, Some(derived), Some(base), Some(name)) =
            (never, type_hash(&a[0]), type_hash(&a[1]), literal(&a[2]))
        {
            classes
                .entry(derived)
                .or_default()
                .never
                .insert((base, name));
        }
    }
    for (call, mask) in [("InheritsAfter(", false), (".Mask(", true)] {
        let mut from = 0;
        while let Some(at) = block[from..].find(call) {
            let open = from + at + call.len() - 1;
            from = open + 1;
            let a = args(block, open);
            let (Some(derived), Some(base)) = (
                a.first().and_then(|e| type_hash(e)),
                a.get(1).and_then(|e| type_hash(e)),
            ) else {
                continue;
            };
            let info = classes.entry(derived).or_default();
            if mask {
                let name = literal(&a[2]).expect("a masked property's name");
                info.masked.insert((base, name));
            } else {
                info.bases.push(base);
            }
        }
    }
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
        let mut found = properties_of_expr(expr, block, &block[..at], &group, file);
        if is_replace {
            let base = type_hash(&a[0]).expect("the replaced property's class");
            let name = literal(&a[1]).expect("the replaced property's name");
            for p in &mut found {
                p.replaces = Some((base.clone(), name.clone()));
            }
        }
        out.extend(found);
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

/// Ported properties whose type isn't the one KiCad's C++ type gives, each with the reason.
const TYPE_EXCEPTIONS: &[(&str, &str, PropType, &str)] = &[(
    "PCB_DRILL_MAP",
    "Hole Span",
    PropType::Int,
    "its choices are the board's drill spans, which the panel fills in from the stackup, so it \
     reads as the span's index until board-wide tools come",
)];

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
        "int" | "unsigned" | "unsignedint" | "uint32_t" | "longlong" | "longlongint" | "long" => {
            match display {
                Some("PT_SIZE") => Some(PropType::Length),
                Some("PT_COORD") => Some(PropType::Coord),
                Some("PT_AREA") => Some(PropType::Area),
                Some("PT_DEGREE" | "PT_DECIDEGREE") => Some(PropType::Angle),
                None | Some("PT_DEFAULT") => Some(PropType::Int),
                _ => None,
            }
        }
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
    let Kicad {
        props: kicad,
        enums,
        ..
    } = kicad_properties();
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
                let excepted = TYPE_EXCEPTIONS
                    .iter()
                    .any(|(c, n, ty, _)| *c == p.class && *n == p.name && *ty == d.ty);
                match expected_type(p) {
                    _ if excepted => {}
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

/// One property as the panel knows it: its class and name.
type Key = (String, String);

/// What `PROPERTY_MANAGER::CLASS_DESC` holds for one class: its own properties in the order it
/// added them (a second one with a name already taken is dropped, as `AddProperty` drops it),
/// its groups in the order it first used them, after the unnamed one, and the base
/// properties it replaces.
struct ClassDesc {
    /// Name, group and the class overrides look it up by.
    own: Vec<(String, String, String)>,
    groups: Vec<String>,
    replaced: BTreeSet<Key>,
    info: ClassInfo,
}

fn class_descs(kicad: &Kicad) -> BTreeMap<String, ClassDesc> {
    let mut out: BTreeMap<String, ClassDesc> = BTreeMap::new();
    let mut names: BTreeSet<String> = kicad.classes.keys().cloned().collect();
    names.extend(kicad.props.iter().map(|p| p.class.clone()));
    for info in kicad.classes.values() {
        names.extend(info.bases.iter().cloned());
    }
    for name in names {
        out.insert(
            name.clone(),
            ClassDesc {
                own: Vec::new(),
                groups: vec![NO_GROUP.to_string()],
                replaced: BTreeSet::new(),
                info: kicad.classes.get(&name).cloned().unwrap_or_default(),
            },
        );
    }
    for p in &kicad.props {
        let c = out.get_mut(&p.class).expect("the class");
        if let Some(r) = &p.replaces {
            c.replaced.insert(r.clone());
        }
        if c.own.iter().any(|(n, _, _)| *n == p.name) {
            continue;
        }
        c.own
            .push((p.name.clone(), p.group.clone(), p.base.clone()));
        if !c.groups.contains(&p.group) {
            c.groups.push(p.group.clone());
        }
    }
    out
}

/// `CLASS_DESC::collectPropsRecur`: the class's own properties take numbers below every one
/// given so far, then its bases are walked in reverse. A replaced or masked property is left
/// out from the moment the class that replaces or masks it has been walked, so a base walked
/// earlier on another path still lists it. A property walked twice keeps its later number.
fn collect(
    classes: &BTreeMap<String, ClassDesc>,
    class: &str,
    result: &mut Vec<Key>,
    order: &mut BTreeMap<Key, i64>,
    replaced: &mut BTreeSet<Key>,
    masked: &mut BTreeSet<Key>,
) {
    let c = &classes[class];
    replaced.extend(c.replaced.iter().cloned());
    masked.extend(c.info.masked.iter().cloned());
    let start = order.values().min().map_or(0, |m| m - c.own.len() as i64);
    let mut idx = 0;
    for (name, _, _) in &c.own {
        let key = (class.to_string(), name.clone());
        if replaced.contains(&key) || masked.contains(&key) {
            continue;
        }
        order.insert(key.clone(), start + idx);
        idx += 1;
        result.push(key);
    }
    for base in c.info.bases.iter().rev() {
        collect(classes, base, result, order, replaced, masked);
    }
}

/// `CLASS_DESC::rebuild`'s group order: the class's own groups, then each base's, depth
/// first in `InheritsAfter` order, each once.
fn group_order(classes: &BTreeMap<String, ClassDesc>, class: &str, out: &mut Vec<String>) {
    let c = &classes[class];
    for g in &c.groups {
        if !out.contains(g) {
            out.push(g.clone());
        }
    }
    for base in &c.info.bases {
        group_order(classes, base, out);
    }
}

/// The properties `PROPERTIES_PANEL::rebuildProperties` lists for one item of `class`, hidden
/// or not: by group in the class's group order, and in display order within a group. Two
/// properties that share a name are one row; the one walked first (the most derived) is kept.
/// KiCad keeps the one at the lower address, so this is a choice where KiCad's is arbitrary;
/// only a dimension has such a pair (`EDA_TEXT`'s and its own `Text`), and the `EDA_TEXT` one
/// is never shown for a dimension. A property the class overrides to never show is dropped.
fn panel_order(classes: &BTreeMap<String, ClassDesc>, class: &str) -> Vec<Key> {
    let (mut result, mut order) = (Vec::new(), BTreeMap::new());
    collect(
        classes,
        class,
        &mut result,
        &mut order,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
    );
    let mut seen = BTreeSet::new();
    result.retain(|k| seen.insert(k.1.clone()));
    let never = &classes[class].info.never;
    result.retain(|k| {
        let base = &classes[&k.0]
            .own
            .iter()
            .find(|(n, _, _)| *n == k.1)
            .expect("an own property")
            .2;
        !never.contains(&(base.clone(), k.1.clone()))
    });
    let mut groups = Vec::new();
    group_order(classes, class, &mut groups);
    let group_of = |k: &Key| {
        let g = &classes[&k.0]
            .own
            .iter()
            .find(|(n, _, _)| *n == k.1)
            .expect("an own property")
            .1;
        groups.iter().position(|x| x == g).expect("a known group")
    };
    result.sort_by_key(|k| (group_of(k), order[k]));
    result
}

/// Each kind of item and the C++ classes an item of it can be.
const KIND_CLASSES: &[(&str, &[&str])] = &[
    ("footprint", &["FOOTPRINT"]),
    ("pad", &["PAD"]),
    ("track", &["PCB_TRACK"]),
    ("arc", &["PCB_ARC"]),
    ("via", &["PCB_VIA"]),
    ("shape", &["PCB_SHAPE"]),
    ("text", &["PCB_TEXT"]),
    ("field", &["PCB_FIELD"]),
    ("text_box", &["PCB_TEXTBOX"]),
    ("zone", &["ZONE"]),
    ("point", &["PCB_POINT"]),
    ("target", &["PCB_TARGET"]),
    ("group", &["PCB_GROUP"]),
    (
        "generator",
        &["PCB_VIA_STACK", "PCB_VIA_STITCH", "PCB_TUNING_PATTERN"],
    ),
    ("constraint", &["PCB_CONSTRAINT"]),
    ("drill_chart", &["PCB_DRILL_CHART"]),
    ("drill_map", &["PCB_DRILL_MAP"]),
    ("barcode", &["PCB_BARCODE"]),
    ("reference_image", &["PCB_REFERENCE_IMAGE"]),
    ("table", &["PCB_TABLE"]),
    (
        "dimension",
        &[
            "PCB_DIM_ALIGNED",
            "PCB_DIM_ORTHOGONAL",
            "PCB_DIM_RADIAL",
            "PCB_DIM_LEADER",
            "PCB_DIM_CENTER",
        ],
    ),
];

/// The table an item of `kind` that is a `class` lists: a generator's and a dimension's depend on
/// the class.
fn class_table(kind: &str, class: &str) -> &'static [&'static PropertyDesc] {
    use lf_props::classes::{pcb_dimension, pcb_generator};
    match class {
        "PCB_VIA_STACK" => pcb_generator::STACK_TABLE,
        "PCB_VIA_STITCH" => pcb_generator::STITCH_TABLE,
        "PCB_TUNING_PATTERN" => pcb_generator::TUNING_TABLE,
        "PCB_DIM_CENTER" | "PCB_DIM_ORTHOGONAL" => pcb_dimension::TEXT_FIRST_TABLE,
        _ => lf_props::properties_of(kind),
    }
}

/// Each kind's table lists its properties as KiCad's panel does: for every class an item of
/// the kind can be, every property the panel can show for it is in the table or pending, and
/// the table's properties that class has come in the panel's order, each from the class KiCad
/// registers it in.
#[test]
fn tables_list_properties_in_kicads_panel_order() {
    let kicad = kicad_properties();
    let classes = class_descs(&kicad);
    let pending = pending();
    let mut problems = Vec::new();
    for (kind, kind_classes) in KIND_CLASSES {
        if lf_props::properties_of(kind).is_empty() {
            problems.push(format!("{kind} has no table"));
            continue;
        }
        let mut covered = BTreeSet::new();
        let tables: Vec<_> = kind_classes.iter().map(|c| class_table(kind, c)).collect();
        for (class, table) in kind_classes.iter().zip(&tables) {
            let table = *table;
            let panel = panel_order(&classes, class);
            let expected: Vec<Key> = panel
                .iter()
                .filter(|(c, n)| table.iter().any(|d| d.class == c && d.name == n))
                .cloned()
                .collect();
            let actual: Vec<Key> = table
                .iter()
                .filter(|d| panel.iter().any(|(c, n)| d.class == c && d.name == n))
                .map(|d| (d.class.to_string(), d.name.to_string()))
                .collect();
            covered.extend(actual.iter().cloned());
            for (c, n) in &panel {
                let in_table = table.iter().any(|d| d.class == c && d.name == n);
                let waits = pending.iter().any(|e| {
                    e.class == *c && e.properties.as_ref().is_none_or(|ps| ps.contains(n))
                });
                if !in_table && !waits {
                    problems.push(format!("{kind} as {class}: {c} {n:?} is missing"));
                }
            }
            if expected != actual {
                problems.push(format!(
                    "{kind} as {class}:\n  KiCad's panel: {:?}\n  the table:     {:?}",
                    expected.iter().map(|k| &k.1).collect::<Vec<_>>(),
                    actual.iter().map(|k| &k.1).collect::<Vec<_>>()
                ));
            }
        }
        for d in tables.iter().flat_map(|t| t.iter()) {
            if !covered.contains(&(d.class.to_string(), d.name.to_string())) {
                problems.push(format!(
                    "{kind}: {} {:?} isn't a property of {kind_classes:?}",
                    d.class, d.name
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Every pending entry names the work that brings it by subject ("custom rules"), not by a
/// number in a plan.
#[test]
fn desc_pending_names_an_owner_for_every_entry() {
    for e in pending() {
        let owner = e.owner.to_lowercase();
        assert!(
            !owner.trim().is_empty()
                && !owner.chars().any(|c| c.is_ascii_digit())
                && !["milestone", "project", "task"]
                    .iter()
                    .any(|w| owner.contains(w)),
            "{}: the owner {:?} should name the work by subject",
            e.class,
            e.owner
        );
    }
}
