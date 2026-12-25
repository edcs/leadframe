// Ported from KiCad: pcbnew/dialogs/panel_assign_component_classes.cpp (PANEL_ASSIGN_COMPONENT_CLASSES::TransferDataToWindow, TransferDataFromWindow, Validate; CONDITION_DATA::GetPrimaryField, GetSecondaryField; PANEL_COMPONENT_CLASS_ASSIGNMENT::GenerateAssignmentData, GetConditionsOperator; the side and rotation choices), pcbnew/dialogs/panel_assign_component_classes_base.cpp (the labels), common/project/component_class_settings.cpp (COMPONENT_CLASS_ASSIGNMENT_DATA::GetAssignmentInDRCLanguage, GetConditionType; COMPONENT_CLASS_SETTINGS's parameters, loadAssignment), pcbnew/component_classes/component_class_manager.cpp (COMPONENT_CLASS_MANAGER::CompileAssignmentRule), pcbnew/drc/drc_rule_parser.cpp (DRC_RULES_PARSER::ParseComponentClassAssignmentRules, parseComponentClassAssignment, checkUnresolvedTextVariable), pcbnew/drc/drc_rule.cpp (IsComponentClassSelector), common/dsnlexer.cpp (DSNLEXER::NextTok, isSpace, isNumber, IsSymbol), common/richio.cpp (STRING_LINE_READER::ReadLine) @ 717864d
// Deliberate differences: the assignments are a list given whole, each condition a row of its type and its boxes, with KiCad's stored names for the types and the operator. The check compiles the rule KiCad builds from an assignment as far as its rule parser goes, but not a condition's expression, which KiCad's expression compiler checks (design rule checks' work): a custom expression KiCad can't compile is taken. Only the assignments given are checked, where the panel checks every one it shows. A side other than Any, Front or Back, a second value on a condition other than a footprint field, or an unknown type is refused, where the panel's controls can't hold one. The conditions come back in the order the project file keeps them (by type), as KiCad reads them; KiCad's dialog shows them in the order they were added until the project is read again. Which footprints an assignment gives its class is left to design rule checks.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Design Rules > Component Classes: the project's `component_class_settings`,
//! the rules that give footprints component classes.

use lf_project::{CONDITION_NAMES, save_component_class_assignment};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct ComponentClasses;

const NAME: &str = "component_classes";

/// The page's fields.
const FIELDS: &[&str] = &["assign_component_class_per_sheet", "custom_assignments"];

/// An assignment's fields.
const ASSIGNMENT_FIELDS: &[&str] = &["component_class", "conditions_operator", "conditions"];

/// A condition's fields.
const CONDITION_FIELDS: &[&str] = &["type", "primary", "secondary"];

/// The side box's choices (`PANEL_COMPONENT_CLASS_CONDITION_SIDE`'s read-only list).
const SIDES: &[&str] = &["Any", "Front", "Back"];

/// One condition: its type's stored name, and its primary and secondary data.
struct Condition {
    kind: &'static str,
    primary: String,
    secondary: String,
}

/// One assignment, as `GenerateAssignmentData` makes it.
struct Assignment {
    class: String,
    match_all: bool,
    conditions: Vec<Condition>,
}

impl SetupPage for ComponentClasses {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`: the sheet box, then one assignment a stored one, its conditions
    /// as `loadAssignment` reads them from the project's map.
    fn get(doc: &Document) -> Value {
        let settings = doc.project().settings().get("component_class_settings");
        let per_sheet = settings
            .and_then(|s| s.get("sheet_component_classes"))
            .and_then(|s| s.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let assignments: Vec<Value> = settings
            .and_then(|s| s.get("assignments"))
            .and_then(Value::as_array)
            .map(|list| list.iter().map(shown_assignment).collect())
            .unwrap_or_default();
        json!({
            "assign_component_class_per_sheet": per_sheet,
            "custom_assignments": assignments,
        })
    }

    /// `TransferDataFromWindow`: `Validate` compiles each assignment's rule, then the sheet box
    /// and the assignments replace the project's.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(NAME, fields, FIELDS)?;
        let per_sheet = match fields.get("assign_component_class_per_sheet") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => {
                return Err(ApiError::invalid(format!(
                    "{NAME}: assign_component_class_per_sheet is true or false"
                )));
            }
        };
        let assignments = match fields.get("custom_assignments") {
            None => None,
            Some(Value::Array(rows)) => Some(
                rows.iter()
                    .enumerate()
                    .map(|(i, row)| assignment_of(i, row))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => {
                return Err(ApiError::invalid(format!(
                    "{NAME}: custom_assignments is a list of assignments"
                )));
            }
        };
        for (i, assignment) in assignments.iter().flatten().enumerate() {
            if !rule_compiles(&assignment.drc_language()) {
                return Err(ApiError::invalid(format!(
                    "{NAME}: custom_assignments[{i}]: Error with conditions for component \
                     class assignment {}",
                    assignment.class
                )));
            }
        }

        let mut tree = doc.project().settings().clone();
        let settings = object_at(&mut tree, &["component_class_settings"]);
        if let Some(enabled) = per_sheet {
            settings.insert(
                "sheet_component_classes".into(),
                json!({ "enabled": enabled }),
            );
        }
        if let Some(assignments) = assignments {
            let stored = assignments
                .iter()
                .map(|a| {
                    save_component_class_assignment(
                        &a.class,
                        a.match_all,
                        a.conditions
                            .iter()
                            .map(|c| (c.kind, c.primary.as_str(), c.secondary.as_str())),
                    )
                })
                .collect();
            settings.insert("assignments".into(), Value::Array(stored));
        }
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}

/// A stored assignment as the panel shows it.
fn shown_assignment(stored: &Value) -> Value {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_string();
    let operator = match stored.get("conditions_operator").and_then(Value::as_str) {
        Some("ALL") => "ALL",
        _ => "ANY",
    };
    let conditions: Vec<Value> = stored
        .get("conditions")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, data)| {
                    let kind = condition_type(key.split('-').next().unwrap_or_default());
                    let mut row = Map::new();
                    row.insert("type".into(), json!(kind));
                    row.insert("primary".into(), json!(text(data.get("primary"))));
                    // Only the footprint field condition has a second box.
                    if kind == "FOOTPRINT_FIELD" {
                        row.insert("secondary".into(), json!(text(data.get("secondary"))));
                    }
                    Value::Object(row)
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "component_class": text(stored.get("component_class")),
        "conditions_operator": operator,
        "conditions": conditions,
    })
}

/// `GetConditionType`: the type a stored name stands for, the reference condition for a name
/// it doesn't know.
fn condition_type(name: &str) -> &'static str {
    CONDITION_NAMES
        .iter()
        .find(|n| **n == name)
        .copied()
        .unwrap_or("REFERENCE")
}

/// An assignment row, as the panel's controls would hold it and `GenerateAssignmentData` reads
/// them.
fn assignment_of(i: usize, row: &Value) -> Result<Assignment, ApiError> {
    let at = format!("custom_assignments[{i}]");
    let Value::Object(row) = row else {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at} is an object of {}",
            ASSIGNMENT_FIELDS.join(", ")
        )));
    };
    if let Some(key) = row
        .keys()
        .find(|k| !ASSIGNMENT_FIELDS.contains(&k.as_str()))
    {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at} has no field {key:?}; its fields are {}",
            ASSIGNMENT_FIELDS.join(", ")
        )));
    }
    // The class box is read as it is, untrimmed.
    let class = row
        .get("component_class")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::invalid(format!("{NAME}: {at}.component_class is text")))?
        .to_string();
    let match_all = match row.get("conditions_operator") {
        None => true,
        Some(Value::String(s)) if s == "ALL" => true,
        Some(Value::String(s)) if s == "ANY" => false,
        Some(_) => {
            return Err(ApiError::invalid(format!(
                "{NAME}: {at}.conditions_operator is ALL or ANY"
            )));
        }
    };
    let conditions = match row.get("conditions") {
        None => Vec::new(),
        Some(Value::Array(list)) => list
            .iter()
            .enumerate()
            .map(|(j, c)| condition_of(&format!("{at}.conditions[{j}]"), c))
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(ApiError::invalid(format!(
                "{NAME}: {at}.conditions is a list of conditions"
            )));
        }
    };
    Ok(Assignment {
        class,
        match_all,
        conditions,
    })
}

/// A condition row, its boxes read as `GetPrimaryField` and `GetSecondaryField` read them:
/// trimmed, and without quotes but in a custom expression.
fn condition_of(at: &str, row: &Value) -> Result<Condition, ApiError> {
    let Value::Object(row) = row else {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at} is an object of {}",
            CONDITION_FIELDS.join(", ")
        )));
    };
    if let Some(key) = row.keys().find(|k| !CONDITION_FIELDS.contains(&k.as_str())) {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at} has no field {key:?}; its fields are {}",
            CONDITION_FIELDS.join(", ")
        )));
    }
    let kind = row.get("type").and_then(Value::as_str).unwrap_or_default();
    let Some(kind) = CONDITION_NAMES.iter().copied().find(|n| *n == kind) else {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at}.type is one of {}",
            CONDITION_NAMES.join(", ")
        )));
    };
    let text = |key: &str| -> Result<String, ApiError> {
        match row.get(key) {
            None => Ok(String::new()),
            Some(Value::String(s)) => {
                let s = trim(s);
                Ok(if kind == "CUSTOM" {
                    s.to_string()
                } else {
                    s.replace(['"', '\''], "")
                })
            }
            Some(_) => Err(ApiError::invalid(format!("{NAME}: {at}.{key} is text"))),
        }
    };
    let mut primary = text("primary")?;
    let secondary = text("secondary")?;
    if kind != "FOOTPRINT_FIELD" && !secondary.is_empty() {
        return Err(ApiError::invalid(format!(
            "{NAME}: {at}: only a FOOTPRINT_FIELD condition has a secondary value (the field's \
             value); the panel shows no second box for {kind}"
        )));
    }
    match kind {
        // A new side or rotation condition starts at Any; the side's box offers nothing else.
        "SIDE" | "ROTATION" if primary.is_empty() => primary = "Any".to_string(),
        "SIDE" if !SIDES.contains(&primary.as_str()) => {
            return Err(ApiError::invalid(format!(
                "{NAME}: {at}: the side is Any, Front or Back, as the panel's box offers"
            )));
        }
        _ => {}
    }
    Ok(Condition {
        kind,
        primary,
        secondary,
    })
}

/// `wxString::Trim` from both ends: ASCII white space only.
fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'))
}

/// `wxSplit( aRefs, ',' )`: a comma after a backslash is kept, without the backslash.
fn split_commas(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut curr = String::new();
    let mut prev = '\0';
    for ch in s.chars() {
        if ch == ',' {
            if prev == '\\' {
                curr.pop();
                curr.push(',');
            } else {
                out.push(std::mem::take(&mut curr));
            }
        } else {
            curr.push(ch);
        }
        prev = ch;
    }
    if !curr.is_empty() || prev == ',' {
        out.push(curr);
    }
    out
}

impl Assignment {
    /// `GetAssignmentInDRCLanguage`: the rule KiCad compiles for the assignment, empty when it
    /// has no class.
    fn drc_language(&self) -> String {
        let class = &self.class;
        if class.is_empty() {
            return String::new();
        }
        let always = format!("(version 2) (assign_component_class \"{class}\")");
        let exprs: Vec<String> = self
            .conditions
            .iter()
            .filter_map(|c| {
                let primary = trim(&c.primary);
                let expr = match c.kind {
                    "REFERENCE" => {
                        let refs = split_commas(primary);
                        if refs.is_empty() {
                            return None;
                        }
                        let refs: Vec<String> = refs
                            .iter()
                            .map(|r| format!("A.Reference == '{}'", trim(r)))
                            .collect();
                        format!("( {} )", refs.join(" || "))
                    }
                    "FOOTPRINT" if !primary.is_empty() => {
                        format!("( A.Library_Link == '{primary}' )")
                    }
                    "SIDE" if primary != "Any" => format!(
                        "( A.Layer == '{}' )",
                        if primary == "Front" { "F.Cu" } else { "B.Cu" }
                    ),
                    "ROTATION"
                        if !primary.is_empty()
                            && primary != "Any"
                            && primary.parse::<i32>().is_ok() =>
                    {
                        format!("( A.Orientation == {primary} deg )")
                    }
                    "FOOTPRINT_FIELD" => {
                        let value = trim(&c.secondary);
                        if primary.is_empty() || value.is_empty() {
                            return None;
                        }
                        format!("( A.getField('{primary}') == '{value}' )")
                    }
                    "CUSTOM" if !primary.is_empty() => format!("( {primary} )"),
                    "SHEET_NAME" if !primary.is_empty() => {
                        format!("( A.memberOfSheet('{primary}') )")
                    }
                    _ => return None,
                };
                Some(expr)
            })
            .collect();
        if exprs.is_empty() {
            return always;
        }
        let joined = exprs.join(if self.match_all { " && " } else { " || " });
        format!("(version 2) (assign_component_class \"{class}\" (condition \"{joined}\" ) )")
    }
}

/// A token of KiCad's rule lexer, as far as the component class rule needs one.
#[derive(Debug, PartialEq)]
enum Token {
    Left,
    Right,
    Number,
    /// A quoted string, with its escapes taken.
    Str(String),
    /// An unquoted word: a keyword or a symbol.
    Word(String),
    Eof,
}

/// `DSNLEXER` over a string, in KiCad mode: one line at a time, a string ends on its line.
struct Lexer<'a> {
    lines: std::iter::Peekable<std::str::SplitInclusive<'a, char>>,
    line: &'a [u8],
    at: usize,
}

/// `isSpace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t' | b'\0')
}

fn is_sep(c: u8) -> bool {
    is_space(c) || c == b'(' || c == b')'
}

/// `DSNLEXER::isNumber`.
fn is_number(s: &[u8]) -> bool {
    let mut i = 0;
    let mut saw = false;
    if matches!(s.first(), Some(b'-' | b'+')) {
        i += 1;
    }
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
        saw = true;
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            saw = true;
        }
    }
    if saw && i < s.len() && matches!(s[i], b'e' | b'E') {
        i += 1;
        saw = false;
        if i < s.len() && matches!(s[i], b'-' | b'+') {
            i += 1;
        }
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            saw = true;
        }
    }
    saw && i == s.len()
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Lexer {
            lines: source.split_inclusive('\n').peekable(),
            line: &[],
            at: 0,
        }
    }

    /// `NextTok`: the next token, or `Err` where KiCad throws (an unterminated string).
    fn next(&mut self) -> Result<Token, ()> {
        loop {
            if self.at >= self.line.len() {
                let Some(line) = self.lines.next() else {
                    return Ok(Token::Eof);
                };
                self.line = line.as_bytes();
                self.at = 0;
                while self.at < self.line.len() && is_space(self.line[self.at]) {
                    self.at += 1;
                }
                // A line whose first non-blank character is # is a comment.
                if self.line.get(self.at) == Some(&b'#') {
                    self.at = self.line.len();
                    continue;
                }
            }
            while self.at < self.line.len() && is_space(self.line[self.at]) {
                self.at += 1;
            }
            if self.at < self.line.len() {
                break;
            }
        }
        let line = self.line;
        let c = line[self.at];
        self.at += 1;
        match c {
            b'(' => return Ok(Token::Left),
            b')' => return Ok(Token::Right),
            b'"' => {
                let mut text = Vec::new();
                while self.at < line.len() {
                    let c = line[self.at];
                    self.at += 1;
                    match c {
                        b'\\' => {
                            if self.at >= line.len() {
                                break;
                            }
                            let e = line[self.at];
                            self.at += 1;
                            match e {
                                b'"' | b'\\' => text.push(e),
                                b'a' => text.push(0x07),
                                b'b' => text.push(0x08),
                                b'f' => text.push(0x0c),
                                b'n' => text.push(b'\n'),
                                b'r' => text.push(b'\r'),
                                b't' => text.push(0x09),
                                b'v' => text.push(0x0b),
                                b'x' => {
                                    let digits = line[self.at..]
                                        .iter()
                                        .take(2)
                                        .take_while(|d| d.is_ascii_hexdigit())
                                        .count();
                                    if digits == 0 {
                                        text.push(b'x');
                                    } else {
                                        let hex =
                                            std::str::from_utf8(&line[self.at..self.at + digits])
                                                .unwrap();
                                        text.push(u8::from_str_radix(hex, 16).unwrap());
                                    }
                                    self.at += digits;
                                }
                                _ => {
                                    self.at -= 1;
                                    let digits = line[self.at..]
                                        .iter()
                                        .take(3)
                                        .take_while(|d| (b'0'..=b'7').contains(d))
                                        .count();
                                    if digits == 0 {
                                        text.push(b'\\');
                                    } else {
                                        let oct =
                                            std::str::from_utf8(&line[self.at..self.at + digits])
                                                .unwrap();
                                        text.push(u32::from_str_radix(oct, 8).unwrap() as u8);
                                    }
                                    self.at += digits;
                                }
                            }
                        }
                        b'"' => return Ok(Token::Str(String::from_utf8_lossy(&text).into())),
                        _ => text.push(c),
                    }
                }
                // Unterminated delimited string.
                return Err(());
            }
            _ => {}
        }
        let start = self.at - 1;
        while self.at < line.len() && !is_sep(line[self.at]) {
            self.at += 1;
        }
        let word = &line[start..self.at];
        if is_number(word) {
            return Ok(Token::Number);
        }
        Ok(Token::Word(String::from_utf8_lossy(word).into()))
    }
}

/// `DSNLEXER::IsSymbol`: a symbol, a string, or a keyword.
fn is_symbol(token: &Token) -> bool {
    matches!(token, Token::Str(_) | Token::Word(_))
}

fn is_keyword(token: &Token, keyword: &str) -> bool {
    matches!(token, Token::Word(w) if w == keyword)
}

/// The token's text, for `checkUnresolvedTextVariable`.
fn text_of(token: &Token) -> &str {
    match token {
        Token::Str(s) | Token::Word(s) => s,
        _ => "",
    }
}

/// `checkUnresolvedTextVariable`: whether `text` holds a `${...}` other than a component class
/// selector (`${CLASS:...}`).
fn has_unresolved_variable(text: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find("${").map(|p| p + from) {
        let Some(end) = text[pos + 2..].find('}').map(|e| e + pos + 2) else {
            return true;
        };
        if !text[pos + 2..end].to_uppercase().starts_with("CLASS:") {
            return true;
        }
        from = pos + 2;
    }
    false
}

/// `CompileAssignmentRule`: whether KiCad's rule parser takes `source` with no error and gives
/// one rule. The condition's expression isn't compiled.
fn rule_compiles(source: &str) -> bool {
    if source.is_empty() {
        return false;
    }
    parse_rules(source) == Ok(1)
}

/// `ParseComponentClassAssignmentRules`, stopping at the first error, as any error discards
/// the rule: how many rules it read.
fn parse_rules(source: &str) -> Result<usize, ()> {
    let mut lexer = Lexer::new(source);
    let mut have_version = false;
    let mut rules = 0;
    loop {
        let token = lexer.next()?;
        if token == Token::Eof {
            return Ok(rules);
        }
        if token != Token::Left {
            return Err(());
        }
        let token = lexer.next()?;
        if !have_version && !is_keyword(&token, "version") {
            return Err(());
        }
        if is_keyword(&token, "version") {
            have_version = true;
            if lexer.next()? != Token::Number || lexer.next()? != Token::Right {
                return Err(());
            }
        } else if is_keyword(&token, "assign_component_class") {
            parse_assignment(&mut lexer)?;
            rules += 1;
        } else {
            return Err(());
        }
    }
}

/// `parseComponentClassAssignment`.
fn parse_assignment(lexer: &mut Lexer) -> Result<(), ()> {
    let token = lexer.next()?;
    if !is_symbol(&token) || has_unresolved_variable(text_of(&token)) {
        return Err(());
    }
    loop {
        let token = lexer.next()?;
        if token == Token::Right {
            return Ok(());
        }
        if token != Token::Left || !is_keyword(&lexer.next()?, "condition") {
            return Err(());
        }
        let expr = lexer.next()?;
        if !is_symbol(&expr) || has_unresolved_variable(text_of(&expr)) {
            return Err(());
        }
        if lexer.next()? != Token::Right {
            return Err(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignment(
        class: &str,
        match_all: bool,
        conditions: &[(&'static str, &str, &str)],
    ) -> Assignment {
        Assignment {
            class: class.to_string(),
            match_all,
            conditions: conditions
                .iter()
                .map(|(kind, p, s)| Condition {
                    kind,
                    primary: p.to_string(),
                    secondary: s.to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_rule_is_kicads_drc_language() {
        assert_eq!(assignment("", true, &[]).drc_language(), "");
        assert_eq!(
            assignment("A", true, &[("SIDE", "Any", ""), ("ROTATION", "x", "")]).drc_language(),
            "(version 2) (assign_component_class \"A\")"
        );
        assert_eq!(
            assignment(
                "Pass",
                false,
                &[
                    ("REFERENCE", "R1, R2\\,3", ""),
                    ("SIDE", "Back", ""),
                    ("ROTATION", "-90", ""),
                    ("FOOTPRINT_FIELD", "Value", "10k"),
                ]
            )
            .drc_language(),
            "(version 2) (assign_component_class \"Pass\" (condition \"( A.Reference == 'R1' || \
             A.Reference == 'R2,3' ) || ( A.Layer == 'B.Cu' ) || ( A.Orientation == -90 deg ) || \
             ( A.getField('Value') == '10k' )\" ) )"
        );
    }

    #[test]
    fn the_rule_parser_takes_what_kicads_takes() {
        assert!(rule_compiles("(version 2) (assign_component_class \"A\")"));
        assert!(rule_compiles(
            "(version 2) (assign_component_class \"A\\\"B\" (condition \"x\" ) )"
        ));
        assert!(!rule_compiles(
            "(version 2) (assign_component_class \"A\"B\")"
        ));
        assert!(!rule_compiles(
            "(version 2) (assign_component_class \"A\\\")"
        ));
        assert!(!rule_compiles(
            "(version 2) (assign_component_class \"A\nB\")"
        ));
        assert!(!rule_compiles(
            "(version 2) (assign_component_class \"${X}\")"
        ));
        assert!(rule_compiles(
            "(version 2) (assign_component_class \"${class:X}\")"
        ));
        assert!(!rule_compiles(
            "(version 2) (assign_component_class \"A\") (assign_component_class \"B\")"
        ));
        assert!(!rule_compiles("(assign_component_class \"A\")"));
    }

    #[test]
    fn wx_split_keeps_an_escaped_comma() {
        assert_eq!(split_commas(""), Vec::<String>::new());
        assert_eq!(split_commas("a,"), vec!["a", ""]);
        assert_eq!(split_commas("a\\,b,c"), vec!["a,b", "c"]);
    }
}
