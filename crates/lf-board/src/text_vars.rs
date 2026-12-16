// Ported from KiCad: common/common.cpp (ExpandTextVars, ResolveTextVars, FinalizeTextVarExpansion), common/string_utils.cpp (UnescapeString, wxStringSplit), common/title_block.cpp (TITLE_BLOCK::TextVarResolver), common/project.cpp (PROJECT::TextVarResolver), pcbnew/footprint.cpp (FOOTPRINT::ResolveTextVar), pcbnew/board.cpp (BOARD::ResolveTextVar), pcbnew/pcb_text.cpp and pcbnew/pcb_field.cpp (GetShownText) @ 2608f6001b
// Deliberate differences: `@{ ... }` math expressions stay as written, with the variables inside them expanded, because there is no expression evaluator. Variants are not resolved (the board's current variant is the default one). Tokens that need the world outside the board stay as `${NAME}`: `CURRENT_DATE`, `CURRENT_TIME_*`, `VCSHASH`, `VCSSHORTHASH`, `FILENAME`, `FILEPATH`, `PROJECTNAME`, `VARIANT`, `VARIANT_DESC`, the `DRILL_*` totals, `NET_CLASS(n)` and `PROPERTY.name`. A `${UUID:TOKEN}` reference is looked up by arena key or file UUID, then `${REF:TOKEN}` by reference designator. The project's variables come in as a map, in place of a PROJECT, and are applied wherever KiCad asks the project (as the project file's `text_variables`).
// SPDX-License-Identifier: GPL-3.0-or-later

//! Text variables: what a text item shows once its `${...}` references are resolved.
//!
//! A reference that can't be resolved stays in the text as written, as KiCad shows it.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::{Board, BoardItem, Footprint, Kiid, PcbLayerId};

/// `ADVANCED_CFG::m_ResolveTextRecursionDepth`.
const MAX_DEPTH: i32 = 6;

const ESC_DOLLAR: &str = "<<<ESC_DOLLAR:";
const ESC_AT: &str = "<<<ESC_AT:";

/// What the text of an item is resolved against.
#[derive(Clone, Copy)]
pub struct TextEnv<'a> {
    pub board: &'a Board,
    /// The project's `text_variables`.
    pub variables: &'a BTreeMap<String, String>,
}

/// `RESOLUTION_CONTEXT`, for the two ways a result is finished.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    /// `FOR_CANVAS`: an escaped `\${` shows as `${`.
    Canvas,
    /// `INTERNAL`: the escape stays, for an outer text to finish.
    Internal,
}

/// `PCB_TEXT::GetShownText( FOR_CANVAS )` and `PCB_FIELD::GetShownText( FOR_CANVAS )`: the
/// text with escapes undone and variables resolved. `layer` is the item's layer (`${LAYER}`),
/// and `fp` its footprint.
pub fn shown_text(env: &TextEnv, raw: &str, layer: PcbLayerId, fp: Option<&Footprint>) -> String {
    shown(env, raw, layer, fp, 0, Finish::Canvas, None)
}

/// [`shown_text`] for a table cell: `extra` resolves `ROW`, `COL` and `ADDR` first
/// (`tableCellResolver`).
pub fn shown_cell_text(
    env: &TextEnv,
    raw: &str,
    layer: PcbLayerId,
    fp: Option<&Footprint>,
    extra: &dyn Fn(&mut String) -> bool,
) -> String {
    shown(env, raw, layer, fp, 0, Finish::Canvas, Some(extra))
}

fn shown(
    env: &TextEnv,
    raw: &str,
    layer: PcbLayerId,
    fp: Option<&Footprint>,
    depth: i32,
    finish: Finish,
    extra: Option<&dyn Fn(&mut String) -> bool>,
) -> String {
    let text = unescape_string(raw);
    if !(text.contains("${") || text.contains("@{")) {
        return text;
    }
    let depth = Cell::new(depth);
    let resolver = |token: &mut String| -> bool {
        if let Some(extra) = extra
            && extra(token)
        {
            return true;
        }
        if token == "LAYER" {
            *token = env.board.layers.layer_name(layer);
            return true;
        }
        if let Some(fp) = fp
            && resolve_footprint(env, fp, token, depth.get() + 1)
        {
            return true;
        }
        resolve_board(env, token, depth.get() + 1)
    };
    let mut text = resolve_text_vars(&text, &resolver, &depth);
    finalize(&mut text, finish);
    text
}

/// `FinalizeTextVarExpansion`.
fn finalize(text: &mut String, finish: Finish) {
    match finish {
        Finish::Canvas => {
            *text = text.replace(ESC_DOLLAR, "${").replace(ESC_AT, "@{");
        }
        Finish::Internal => {
            *text = text.replace(ESC_DOLLAR, "\\${").replace(ESC_AT, "\\@{");
        }
    }
}

/// `UnescapeString`: `{dblquote}`, `{quote}`, `{lt}`, `{gt}`, `{backslash}`, `{slash}`,
/// `{bar}`, `{comma}`, `{colon}`, `{space}`, `{dollar}`, `{tab}`, `{return}` and `{brace}` turn
/// into the character they name, except straight after `$`, `~`, `^` or `_`.
pub fn unescape_string(source: &str) -> String {
    let s: Vec<char> = source.chars().collect();
    // The smallest escape is three characters.
    if s.len() <= 2 {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len());
    let mut ch = '\0';
    let mut i = 0;
    while i < s.len() {
        let prev = ch;
        ch = s[i];
        if ch == '{' {
            let mut token = String::new();
            let mut depth = 1;
            let mut terminated = false;
            i += 1;
            while i < s.len() {
                ch = s[i];
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                }
                if depth <= 0 {
                    terminated = true;
                    break;
                }
                token.push(ch);
                i += 1;
            }
            if !terminated {
                out.push('{');
                out.push_str(&unescape_string(&token));
            } else if matches!(prev, '$' | '~' | '^' | '_') {
                out.push('{');
                out.push_str(&unescape_string(&token));
                out.push('}');
            } else {
                match token.as_str() {
                    "dblquote" => out.push('"'),
                    "quote" => out.push('\''),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "backslash" => out.push('\\'),
                    "slash" => out.push('/'),
                    "bar" => out.push('|'),
                    "comma" => out.push(','),
                    "colon" => out.push(':'),
                    "space" => out.push(' '),
                    "dollar" => out.push('$'),
                    "tab" => out.push('\t'),
                    "return" => out.push('\n'),
                    "brace" => out.push('{'),
                    _ => {
                        out.push('{');
                        out.push_str(&unescape_string(&token));
                        out.push('}');
                    }
                }
            }
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// `ResolveTextVars`: expands again until no `${` or `@{` is left, or the depth runs out.
fn resolve_text_vars(
    source: &str,
    resolver: &dyn Fn(&mut String) -> bool,
    depth: &Cell<i32>,
) -> String {
    let mut text = source.to_string();
    while text.contains("${") || text.contains("@{") {
        depth.set(depth.get() + 1);
        if depth.get() > MAX_DEPTH {
            break;
        }
        let next = expand_text_vars(&text, resolver, 0);
        // With no evaluator, an `@{` that survives would be expanded for ever.
        let done = next == text;
        text = next;
        if done {
            break;
        }
    }
    text
}

fn starts_with_at(s: &[char], i: usize, pat: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    s.len() >= i + p.len() && s[i..i + p.len()] == p[..]
}

/// Copies an escape marker and what it holds, to its closing brace, starting after the marker.
fn copy_marker(s: &[char], i: &mut usize, out: &mut String) {
    let mut braces = 1;
    while *i < s.len() && braces > 0 {
        if s[*i] == '{' {
            braces += 1;
        } else if s[*i] == '}' {
            braces -= 1;
        }
        out.push(s[*i]);
        *i += 1;
    }
}

/// `ExpandTextVars` with the `INTERNAL` context.
fn expand_text_vars(source: &str, resolver: &dyn Fn(&mut String) -> bool, depth: i32) -> String {
    let s: Vec<char> = source.chars().collect();
    let len = s.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        // Escape markers already in the text are copied without looking inside.
        if starts_with_at(&s, i, ESC_DOLLAR) {
            out.push_str(ESC_DOLLAR);
            i += ESC_DOLLAR.chars().count();
            copy_marker(&s, &mut i, &mut out);
            continue;
        }
        if starts_with_at(&s, i, ESC_AT) {
            out.push_str(ESC_AT);
            i += ESC_AT.chars().count();
            copy_marker(&s, &mut i, &mut out);
            continue;
        }

        // `\${...}` and `\@{...}` become markers.
        if s[i] == '\\' && i + 2 < len && (s[i + 1] == '$' || s[i + 1] == '@') && s[i + 2] == '{' {
            out.push_str(if s[i + 1] == '$' { ESC_DOLLAR } else { ESC_AT });
            i += 3;
            copy_marker(&s, &mut i, &mut out);
            continue;
        }

        if (s[i] == '$' || s[i] == '@') && i + 1 < len && s[i + 1] == '{' {
            let is_math = s[i] == '@';
            let mut token = String::new();
            let mut braces = 1;
            i += 2;
            while i < len {
                if starts_with_at(&s, i, ESC_DOLLAR) {
                    token.push_str(ESC_DOLLAR);
                    i += ESC_DOLLAR.chars().count();
                    copy_marker(&s, &mut i, &mut token);
                    continue;
                }
                if starts_with_at(&s, i, ESC_AT) {
                    token.push_str(ESC_AT);
                    i += ESC_AT.chars().count();
                    copy_marker(&s, &mut i, &mut token);
                    continue;
                }
                if s[i] == '{' {
                    braces += 1;
                    token.push('{');
                } else if s[i] == '}' {
                    braces -= 1;
                    if braces == 0 {
                        break;
                    }
                    token.push('}');
                } else {
                    token.push(s[i]);
                }
                i += 1;
            }
            // `i` is on the closing brace, or past the end for an unclosed one; either way
            // the loop's step moves on.
            i += 1;

            if token.is_empty() {
                continue;
            }
            let nested = (token.contains("${") || token.contains("@{")) && depth < MAX_DEPTH;
            if is_math {
                if nested {
                    token = expand_text_vars(&token, resolver, depth + 1);
                }
                out.push_str("@{");
                out.push_str(&token);
                out.push('}');
            } else {
                if nested {
                    token = expand_text_vars(&token, resolver, depth + 1);
                }
                let user_diag = ["ERC_WARNING", "ERC_ERROR", "DRC_WARNING", "DRC_ERROR"]
                    .iter()
                    .any(|p| token.starts_with(p));
                if user_diag {
                    // Shown only during ERC and DRC, which aren't ported: nothing here.
                } else if resolver(&mut token) {
                    out.push_str(&token);
                } else {
                    // Not resolved: the reference stays as written.
                    out.push_str("${");
                    out.push_str(&token);
                    out.push('}');
                }
            }
            continue;
        }

        out.push(s[i]);
        i += 1;
    }
    out
}

/// What a text's `${...}` tokens read, by where `ResolveTextVar` finds each: in the text's own
/// footprint, in another footprint (`BOARD::ResolveTextVar`'s `REF:TOKEN`), or on the board
/// (title block, project variables and board properties).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextReads {
    /// Reference designators of other footprints the text reads, lower-cased; `*` when the
    /// designator is itself computed.
    pub cross: std::collections::BTreeSet<String>,
    /// A token the footprint doesn't resolve, which falls through to the board.
    pub board: bool,
}

impl TextReads {
    /// Adds what the tokens of `source` read. A `${NAME}` that `FOOTPRINT::ResolveTextVar`
    /// answers (the footprint's own `REFERENCE`, `VALUE`, `LAYER`, library and name, flags,
    /// net and pin lookups) reads nothing outside the owner, which is redrawn with it. A token
    /// with a colon is `BOARD::ResolveTextVar`'s `REF:TOKEN`. The rest are the title block's,
    /// the project's or the board's; a footprint's own field names land here too, which at
    /// worst redraws them for a title-block change they don't need.
    pub fn note(&mut self, source: &str) {
        let chars: Vec<char> = source.chars().collect();
        let mut i = 0;
        while i + 1 < chars.len() {
            if chars[i] == '$' && chars[i + 1] == '{' && (i == 0 || chars[i - 1] != '\\') {
                let mut depth = 1;
                let mut j = i + 2;
                let mut token = String::new();
                while j < chars.len() {
                    match chars[j] {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    token.push(chars[j]);
                    j += 1;
                }
                self.note_token(&token);
            }
            i += 1;
        }
    }

    fn note_token(&mut self, token: &str) {
        const OWN: [&str; 14] = [
            "REFERENCE",
            "VALUE",
            "LAYER",
            "FOOTPRINT_LIBRARY",
            "FOOTPRINT_NAME",
            "EXCLUDE_FROM_BOM",
            "EXCLUDE_FROM_POS_FILES",
            "EXCLUDE_FROM_BOARD",
            "EXCLUDE_FROM_SIM",
            "DNP",
            // A table cell's own position.
            "ROW",
            "COL",
            "ADDR",
            "",
        ];
        if token.contains("${") || token.contains("@{") {
            // Computed: the inner tokens are noted on their own; the outcome is unknown.
            self.cross.insert("*".into());
            self.board = true;
        } else if OWN.contains(&token)
            || ["SHORT_NET_NAME(", "NET_NAME(", "PIN_NAME("]
                .iter()
                .any(|p| token.starts_with(p))
        {
        } else if let Some((reference, _)) = token.split_once(':') {
            self.cross.insert(reference.to_lowercase());
        } else {
            self.board = true;
        }
    }

    /// Whether the text reads anything outside its owner.
    pub fn is_empty(&self) -> bool {
        self.cross.is_empty() && !self.board
    }
}

/// `FOOTPRINT::GetField( name )`.
fn field_text<'a>(board: &'a Board, fp: &Footprint, name: &str) -> Option<&'a crate::Field> {
    fp.fields.iter().find_map(|id| match board.item(id) {
        Some(BoardItem::Field(f)) if f.name() == name => Some(&**f),
        _ => None,
    })
}

/// A field's shown text for another text to include (`GetShownText( INTERNAL )`).
fn field_shown(env: &TextEnv, fp: &Footprint, field: &crate::Field, depth: i32) -> String {
    shown(
        env,
        &field.text.text.text,
        field.text.layer,
        Some(fp),
        depth,
        Finish::Internal,
        None,
    )
}

/// `FOOTPRINT::GetReference`: the text of the Reference field.
fn reference(board: &Board, fp: &Footprint) -> String {
    field_text(board, fp, "Reference")
        .map(|f| f.text.text.text.clone())
        .unwrap_or_default()
}

/// `FOOTPRINT::ResolveTextVar`.
fn resolve_footprint(env: &TextEnv, fp: &Footprint, token: &mut String, depth: i32) -> bool {
    let board = env.board;
    match token.as_str() {
        "REFERENCE" | "VALUE" => {
            let name = if token == "REFERENCE" {
                "Reference"
            } else {
                "Value"
            };
            *token = match field_text(board, fp, name) {
                Some(field) => field_shown(env, fp, field, depth + 1),
                None => String::new(),
            };
            return true;
        }
        "LAYER" => {
            *token = board.layers.layer_name(fp.layer);
            return true;
        }
        "FOOTPRINT_LIBRARY" => {
            *token = fp.fpid.nickname.clone();
            return true;
        }
        "FOOTPRINT_NAME" => {
            *token = fp.fpid.item_name.clone();
            return true;
        }
        "EXCLUDE_FROM_BOM" => {
            *token = if fp.is_excluded_from_bom() {
                "Excluded from BOM"
            } else {
                ""
            }
            .into();
            return true;
        }
        "EXCLUDE_FROM_POS_FILES" => {
            *token = if fp.is_excluded_from_pos_files() {
                "Excluded from position files"
            } else {
                ""
            }
            .into();
            return true;
        }
        "EXCLUDE_FROM_BOARD" => {
            // Footprints are never excluded from the board by definition.
            token.clear();
            return true;
        }
        "EXCLUDE_FROM_SIM" => {
            *token = if fp.is_excluded_from_sim() {
                "Excluded from simulation"
            } else {
                ""
            }
            .into();
            return true;
        }
        "DNP" => {
            *token = if fp.is_dnp() { "DNP" } else { "" }.into();
            return true;
        }
        _ => {}
    }

    for prefix in ["SHORT_NET_NAME(", "NET_NAME(", "PIN_NAME("] {
        if let Some(rest) = token.strip_prefix(prefix) {
            // `AfterFirst( '(' )` then `BeforeLast( ')' )`.
            let number = rest.rfind(')').map_or(rest, |i| &rest[..i]);
            for id in &fp.pads {
                if let Some(BoardItem::Pad(pad)) = board.item(id)
                    && pad.number == number
                {
                    let net = pad.net.clone().unwrap_or_default();
                    *token = match prefix {
                        "SHORT_NET_NAME(" => net.rsplit('/').next().unwrap_or("").to_string(),
                        "NET_NAME(" => net,
                        _ => pad.pin_function.clone(),
                    };
                    return true;
                }
            }
            // No such pad: the lookup carries on to the field and board tests, as KiCad's does.
            break;
        }
    }

    if let Some(field) = field_text(board, fp, token) {
        *token = field_shown(env, fp, field, depth + 1);
        return true;
    }
    false
}

/// `TITLE_BLOCK::TextVarResolver`, with the project's variables expanded in what it finds.
fn resolve_title_block(env: &TextEnv, token: &mut String) -> bool {
    let tb = &env.board.title_block;
    let original = token.clone();
    let value = match token.as_str() {
        "ISSUE_DATE" => Some(tb.date.clone()),
        "REVISION" => Some(tb.revision.clone()),
        "TITLE" => Some(tb.title.clone()),
        "COMPANY" => Some(tb.company.clone()),
        t => {
            let digit = t.strip_prefix("COMMENT").filter(|d| d.len() == 1);
            digit
                .and_then(|d| d.chars().next())
                .filter(|c| ('1'..='9').contains(c))
                .map(|c| tb.comments[c as usize - '1' as usize].clone())
        }
    };
    let Some(value) = value else {
        return false;
    };
    // `ExpandTextVars( token, project )`: the project's variables only.
    let project = |t: &mut String| resolve_project(env, t);
    *token = expand_text_vars(&value, &project, 0);
    // This is the default fallback, so it isn't claimed as resolved.
    *token != format!("${{{original}}}")
}

/// `PROJECT::TextVarResolver`, for the variables a `.kicad_pro` holds.
fn resolve_project(env: &TextEnv, token: &mut String) -> bool {
    match env.variables.get(token.as_str()) {
        Some(value) => {
            *token = value.clone();
            true
        }
        None => false,
    }
}

/// `BOARD::ResolveTextVar`.
fn resolve_board(env: &TextEnv, token: &mut String, depth: i32) -> bool {
    if let Some((reference_name, remainder)) = token.split_once(':') {
        let (reference_name, remainder) = (reference_name.to_string(), remainder.to_string());
        // `ResolveItem( KIID( ref ), true )`: the item by its id (the arena key, or the UUID
        // the file gave it).
        let by_id = Kiid::parse(&reference_name).and_then(|kiid| {
            env.board.item(&kiid).or_else(|| {
                env.board
                    .items()
                    .find(|(_, item)| item.file_uuid() == Some(kiid))
                    .map(|(_, item)| item)
            })
        });
        let mut inner = remainder.clone();
        match by_id {
            Some(BoardItem::Footprint(fp)) => {
                *token = if resolve_footprint(env, fp, &mut inner, depth + 1) {
                    inner
                } else {
                    format!("<Unresolved: {}:{remainder}>", reference(env.board, fp))
                };
                return true;
            }
            // Another kind of item: neither a footprint nor a reference designator.
            Some(_) => {}
            None => {
                // Then by reference designator, as typing `${U1:VALUE}` does.
                let target = env.board.items().find_map(|(_, item)| match item {
                    BoardItem::Footprint(f)
                        if reference(env.board, f).to_lowercase()
                            == reference_name.to_lowercase() =>
                    {
                        Some(&**f)
                    }
                    _ => None,
                });
                *token = match target {
                    Some(fp) if resolve_footprint(env, fp, &mut inner, depth + 1) => inner,
                    _ => format!("<Unresolved: {reference_name}:{remainder}>"),
                };
                return true;
            }
        }
    }
    if resolve_title_block(env, token) {
        return true;
    }
    if resolve_project(env, token) {
        return true;
    }
    // The board's own properties, for boards that carry ones the project doesn't.
    if let Some(value) = env.board.properties.get(token.as_str()) {
        *token = value.clone();
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_turns_named_characters_back() {
        assert_eq!(unescape_string("a{slash}b{dblquote}"), "a/b\"");
        assert_eq!(unescape_string("~{x}"), "~{x}");
        assert_eq!(unescape_string("${A}"), "${A}");
        assert_eq!(unescape_string("{unknown}"), "{unknown}");
        assert_eq!(unescape_string("ab"), "ab");
    }

    #[test]
    fn expansion_keeps_what_it_cannot_resolve() {
        let resolver = |t: &mut String| {
            if t == "A" {
                *t = "1".into();
                true
            } else {
                false
            }
        };
        assert_eq!(expand_text_vars("x${A}y${B}z", &resolver, 0), "x1y${B}z");
        assert_eq!(expand_text_vars("${B", &resolver, 0), "${B}");
        assert_eq!(
            expand_text_vars("\\${A}", &resolver, 0),
            format!("{ESC_DOLLAR}A}}")
        );
    }

    /// `ExpandTextVars` outside ERC and DRC: a user's `${DRC_ERROR ...}` and its kin show
    /// nothing, resolved or not.
    #[test]
    fn user_diagnostics_show_nothing() {
        let resolver = |_: &mut String| true;
        assert_eq!(expand_text_vars("a${DRC_ERROR oops}b", &resolver, 0), "ab");
        assert_eq!(
            expand_text_vars(
                "${ERC_WARNING x}${DRC_WARNING y}${ERC_ERROR z}",
                &resolver,
                0
            ),
            ""
        );
    }

    #[test]
    fn nested_references_resolve_inside_out() {
        let resolver = |t: &mut String| match t.as_str() {
            "X" => {
                *t = "Y".into();
                true
            }
            "Y" => {
                *t = "done".into();
                true
            }
            _ => false,
        };
        assert_eq!(expand_text_vars("${${X}}", &resolver, 0), "done");
    }
}
