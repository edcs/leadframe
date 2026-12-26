// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks that KiCad's Board Setup dialog shows what Leadframe set, in
//! `corpus/setup-checks/<page>/`. Each `check.toml` gives a board, the `set_board_setup`
//! commands Leadframe runs on a copy of it, and the `kicad` steps that open the dialog at the
//! page in KiCad's board editor. [`leadframe_files`] makes and saves the change;
//! `cargo xtask kicad-refs --only setup-checks` writes what it saved as `board.kicad_pcb` and
//! `board.kicad_pro`, opens them in the board editor and runs the steps. A check does one or
//! both of:
//!
//! - Read: a `save_widgets` step writes the page's labels, text boxes, lists and check boxes
//!   to `shown.txt`, and [`check_shown`] compares each `[[shown]]` entry's control with the
//!   field the command set.
//! - Resave (`resave = true`): for what isn't on the accessibility bus (a grid KiCad draws),
//!   the steps end with OK, the board editor saves, and its files become `resaved.kicad_pcb`
//!   and `resaved.kicad_pro`, which [`check_resaved`] compares with Leadframe's. The page's
//!   `TransferDataToWindow` and `TransferDataFromWindow` run between the two, so a value the
//!   page reads or stores differently, drops or reorders comes back different; one it keeps as
//!   it is passes, which the page's edit pairs check against KiCad's own edit. Equal files
//!   would also pass if the steps never reached the page, so a resaving check reads the page
//!   too: some of its values, or labels only it shows (`shows`).

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use lf_api::{Envelope, Workspace};
use lf_commit::Origin;
use serde_json::Value;

/// The files a check's directory holds besides `check.toml`.
pub const BOARD: &str = "board.kicad_pcb";
pub const PROJECT: &str = "board.kicad_pro";
pub const SHOWN: &str = "shown.txt";
pub const RESAVED_BOARD: &str = "resaved.kicad_pcb";
pub const RESAVED_PROJECT: &str = "resaved.kicad_pro";

/// One check: a page set by Leadframe and opened in KiCad.
#[derive(Debug, Clone)]
pub struct SetupCheck {
    /// The check's directory name under `corpus/setup-checks`.
    pub name: String,
    /// The board Leadframe changes, relative to the workspace, with its project beside it.
    pub source: String,
    /// The KiCad package that last read Leadframe's files, once kicad-refs has run.
    pub kicad_build: Option<String>,
    /// Whether a `save_widgets` step reads the page.
    pub read: bool,
    /// Whether KiCad saves after the steps (`resave = true`).
    pub resave: bool,
    /// The `set_board_setup` commands, as the public interface takes them.
    pub leadframe: Vec<Value>,
    /// The steps KiCad's board editor runs on Leadframe's files.
    pub kicad: Vec<Value>,
    /// For a `read` check: where the page shows each field that was set.
    pub shown: Vec<ShownField>,
    /// Labels the page shows (`shows`), which `shown.txt` must hold: they show the steps reached
    /// the page, for a page whose values aren't on the accessibility bus.
    pub shows: Vec<String>,
}

/// A `[[shown]]` entry: a field the commands set and the control that shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownField {
    /// The field, as a path into a command's `fields`: `a.b` for a key of an object, and
    /// `rows[key=value].cell` for the row of a list whose cell `key` is `value`.
    pub field: String,
    /// The widget the control is found from: the first whose name is this (a label, or a check
    /// box's own label), or whose text is this (a text box, such as a layer's name in a row of
    /// boxes).
    pub label: String,
    /// The control's role (`text`, `combo box`, `check box`...). Without it, the control is the
    /// widget itself when that is a check box or radio button, else the first text box, list or
    /// spin box after it.
    pub role: Option<String>,
    /// Controls of that role after the widget to pass over first, for a row of controls that
    /// only its first label names.
    pub skip: usize,
    /// For a radio button: the field's value it stands for. It is ticked when the field has it.
    pub means: Option<String>,
    /// For KiCad's paste clearance box, which shows an offset and a percentage together, such as
    /// `-0.03 - 5%`: the field holding the percentage, `field` holding the offset.
    pub percent_field: Option<String>,
}

/// The checks in `<corpus>/setup-checks`, by name.
pub fn load_checks(corpus: &Path) -> anyhow::Result<Vec<SetupCheck>> {
    let dir = corpus.join("setup-checks");
    let mut checks = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        let file = path.join("check.toml");
        if !file.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        checks.push(parse_check(name, &file).with_context(|| format!("{}", file.display()))?);
    }
    checks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(checks)
}

fn parse_check(name: String, file: &Path) -> anyhow::Result<SetupCheck> {
    let text = fs::read_to_string(file)?;
    let check: toml::Value = toml::from_str(&text)?;
    let check = serde_json::to_value(check)?;
    let list = |key: &str| -> anyhow::Result<Vec<Value>> {
        match check.get(key) {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => Ok(items.clone()),
            Some(other) => bail!("`{key}` is {other}; it is a list of tables"),
        }
    };
    let source = check
        .get("source")
        .and_then(Value::as_str)
        .context("no `source`")?
        .to_string();
    let kicad_build = check
        .get("kicad_build")
        .and_then(Value::as_str)
        .map(str::to_string);
    let resave = match check.get("resave") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(other) => bail!("`resave` is {other}; it is true or false"),
    };
    let leadframe = list("leadframe")?;
    if leadframe.is_empty() {
        bail!("no `leadframe` commands");
    }
    for command in &leadframe {
        if command.get("command").and_then(Value::as_str) != Some("set_board_setup") {
            bail!("each `leadframe` command is a `set_board_setup`: {command}");
        }
    }
    let kicad = list("kicad")?;
    if kicad.is_empty() {
        bail!("no `kicad` steps");
    }
    for step in &kicad {
        crate::edits::Step::of(step)?;
    }
    let mut shown = Vec::new();
    for entry in list("shown")? {
        let string = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
        let known = ["field", "label", "role", "skip", "means", "percent_field"];
        if let Some(stray) = entry
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k)
            .find(|k| !known.contains(&k.as_str()))
        {
            bail!("a `shown` entry has no key {stray:?}: {entry}");
        }
        shown.push(ShownField {
            field: string("field")
                .with_context(|| format!("a `shown` entry has no field: {entry}"))?,
            label: string("label")
                .with_context(|| format!("a `shown` entry has no label: {entry}"))?,
            role: string("role"),
            skip: entry
                .get("skip")
                .map(|v| {
                    v.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .with_context(|| format!("`skip` is a whole number: {entry}"))
                })
                .transpose()?
                .unwrap_or(0),
            means: string("means"),
            percent_field: string("percent_field"),
        });
    }
    let files: Vec<&str> = kicad
        .iter()
        .filter_map(|s| match crate::edits::Step::of(s) {
            Ok(crate::edits::Step::SaveWidgets { file, .. }) => Some(file),
            _ => None,
        })
        .collect();
    let shows: Vec<String> = match check.get("shows") {
        None => Vec::new(),
        Some(Value::Array(labels)) => labels
            .iter()
            .map(|l| l.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .context("`shows` is a list of labels")?,
        Some(other) => bail!("`shows` is {other}; it is a list of labels"),
    };
    let read = !files.is_empty();
    if read && (files != [SHOWN] || (shown.is_empty() && shows.is_empty())) {
        bail!(
            "a check that reads the page has one `save_widgets` step, writing {SHOWN:?}, and \
             `shown` entries or `shows` labels"
        );
    }
    if !read && !(shown.is_empty() && shows.is_empty()) {
        bail!("`shown` entries and `shows` labels need a `save_widgets` step");
    }
    if !read {
        // Equal files after OK would pass whether or not the steps reached the page.
        bail!(
            "a check reads the page with a `save_widgets` step, resaving or not: its values, or \
             labels only the page shows (`shows`)"
        );
    }
    Ok(SetupCheck {
        name,
        source,
        kicad_build,
        read,
        resave,
        leadframe,
        kicad,
        shown,
        shows,
    })
}

/// Opens a copy of the check's source board, with its project, as `board.kicad_pcb` in a scratch
/// folder, runs the check's commands and saves; returns the board and project Leadframe wrote.
pub fn leadframe_files(root: &Path, check: &SetupCheck) -> anyhow::Result<(String, String)> {
    let source = root.join(&check.source);
    let project = source.with_extension("kicad_pro");
    let scratch = crate::scratch::scratch_dir(&format!("setup-check-{}", check.name));
    fs::copy(&source, scratch.join(BOARD))
        .with_context(|| format!("copying {}", source.display()))?;
    // Without a project KiCad shows every page read-only, so each check's board has one.
    fs::copy(&project, scratch.join(PROJECT))
        .with_context(|| format!("copying {}", project.display()))?;
    let mut workspace = Workspace::new(scratch.path());
    let open = serde_json::json!({"command": "open_board", "path": BOARD});
    let save = serde_json::json!({"command": "save"});
    for (step, command) in std::iter::once(&open)
        .chain(&check.leadframe)
        .chain(std::iter::once(&save))
        .enumerate()
    {
        let envelope: Envelope = serde_json::from_value(command.clone())
            .with_context(|| format!("command {step} ({command})"))?;
        workspace
            .execute(envelope, Origin::Server)
            .map_err(|e| anyhow::anyhow!("command {step} ({command}) failed: {e:?}"))?;
    }
    let read = |file: &str| {
        fs::read_to_string(scratch.join(file))
            .with_context(|| format!("reading Leadframe's saved {file}"))
    };
    Ok((read(BOARD)?, read(PROJECT)?))
}

/// One widget as `shown.txt` holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownWidget {
    /// Its accessibility role: `label`, `text`, `combo box`, `check box`, `radio button`...
    pub role: String,
    /// A label's text, a check box's or radio button's label, a drop-down list's current item.
    pub name: String,
    /// A text box's text, or `ticked` or `unticked`; empty for the others.
    pub value: String,
    pub enabled: bool,
}

impl ShownWidget {
    /// The widget as a line of `shown.txt`: role, name, value and `greyed` when it is, separated
    /// by tabs, with tabs, newlines and backslashes in the text escaped.
    pub fn line(&self) -> String {
        let mut line = format!(
            "{}\t{}\t{}",
            self.role,
            escape(&self.name),
            escape(&self.value)
        );
        if !self.enabled {
            line.push_str("\tgreyed");
        }
        line
    }

    /// Reads [`ShownWidget::line`]'s line back.
    pub fn parse(line: &str) -> anyhow::Result<ShownWidget> {
        let cells: Vec<&str> = line.split('\t').collect();
        let (role, name, value, enabled) = match cells[..] {
            [role, name, value] => (role, name, value, true),
            [role, name, value, "greyed"] => (role, name, value, false),
            _ => bail!("a line of {SHOWN} is a role, a name and a value: {line:?}"),
        };
        Ok(ShownWidget {
            role: role.to_string(),
            name: unescape(name),
            value: unescape(value),
            enabled,
        })
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The widgets of a `shown.txt`.
pub fn parse_shown(text: &str) -> anyhow::Result<Vec<ShownWidget>> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(ShownWidget::parse)
        .collect()
}

/// The values the check's commands set, by field path ([`ShownField::field`]'s form), leaves
/// only: each cell of a row, each key of an object. A list of plain values is one leaf.
pub fn set_fields(check: &SetupCheck) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for command in &check.leadframe {
        if let Some(fields) = command.get("fields") {
            leaves("", fields, &mut out);
        }
    }
    out
}

/// The cell that names a row of a list: the first of these that the row has.
const ROW_KEYS: &[&str] = &["layer", "name", "component_class", "type", "pattern"];

/// The cell that names `row`, if it is a row that has one.
fn row_key(row: &Value) -> Option<&'static str> {
    ROW_KEYS
        .iter()
        .find(|k| row.get(**k).is_some_and(Value::is_string))
        .copied()
}

fn leaves(path: &str, value: &Value, out: &mut Vec<(String, Value)>) {
    let join = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    match value {
        Value::Object(fields) => {
            for (key, v) in fields {
                leaves(&join(key), v, out);
            }
        }
        Value::Array(rows) if !rows.is_empty() && rows.iter().all(|r| row_key(r).is_some()) => {
            for row in rows {
                let Some(key) = row_key(row) else { continue };
                let name = row[key].as_str().unwrap_or_default();
                let at = format!("{path}[{key}={name}]");
                for (cell, v) in row.as_object().into_iter().flatten() {
                    leaves(&format!("{at}.{cell}"), v, out);
                }
            }
        }
        other => out.push((path.to_string(), other.clone())),
    }
}

/// Compares what `shown.txt` shows with what the check's commands set: for each `[[shown]]`
/// entry, the control's text or state with the field's value. Numbers are compared as numbers
/// in the panel's units (millimetres here), so `2` shows `2.0` and `0.02 mm` shows `0.02`; text
/// is compared exactly. Also fails when a `shows` label is missing, and when a field the commands
/// set has no entry and the check doesn't resave. Each failure is one line of the error.
pub fn check_shown(check: &SetupCheck, shown: &[ShownWidget]) -> Result<(), Vec<String>> {
    let set = set_fields(check);
    let value_of = |field: &str| set.iter().find(|(p, _)| p == field).map(|(_, v)| v);
    let mut errors = Vec::new();
    for label in &check.shows {
        if !shown.iter().any(|w| w.role == "label" && &w.name == label) {
            errors.push(format!(
                "KiCad shows no label {label:?}: the steps didn't reach the page"
            ));
        }
    }
    for entry in &check.shown {
        let Some(value) = value_of(&entry.field) else {
            errors.push(format!("{}: the commands set no such field", entry.field));
            continue;
        };
        let widget = match find_control(shown, entry) {
            Ok(w) => w,
            Err(e) => {
                errors.push(format!("{}: {e}", entry.field));
                continue;
            }
        };
        let percent = match &entry.percent_field {
            None => None,
            Some(field) => match value_of(field) {
                Some(v) => Some((field.as_str(), v)),
                None => {
                    errors.push(format!("{field}: the commands set no such field"));
                    continue;
                }
            },
        };
        if let Err(e) = compare(widget, value, entry, percent) {
            errors.push(format!("{}: {e}", entry.field));
        }
    }
    if !check.resave {
        let named: Vec<&str> = check
            .shown
            .iter()
            .flat_map(|e| std::iter::once(e.field.as_str()).chain(e.percent_field.as_deref()))
            .collect();
        for (path, _) in &set {
            // A row's naming cell is how its row is found, not a value it shows.
            if !is_naming_cell(path) && !named.contains(&path.as_str()) {
                errors.push(format!(
                    "{path}: set but not read, and the check doesn't resave"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Whether `path` is the cell that names its row, as `layers[layer=F.Fab].layer` is.
fn is_naming_cell(path: &str) -> bool {
    let Some(open) = path.rfind('[') else {
        return false;
    };
    let rest = &path[open + 1..];
    match (rest.split_once('='), rest.rsplit_once("].")) {
        (Some((key, _)), Some((_, cell))) => key == cell && !cell.contains(['.', '[']),
        _ => false,
    }
}

/// The widget showing `entry`'s field.
fn find_control<'a>(
    shown: &'a [ShownWidget],
    entry: &ShownField,
) -> Result<&'a ShownWidget, String> {
    let at = shown
        .iter()
        .position(|w| w.name == entry.label || (w.role == "text" && w.value == entry.label))
        .ok_or_else(|| format!("KiCad shows no widget {:?}", entry.label))?;
    let anchor = &shown[at];
    let toggle = |role: &str| matches!(role, "check box" | "radio button" | "toggle button");
    if entry.role.is_none() && entry.skip == 0 && toggle(&anchor.role) {
        return Ok(anchor);
    }
    let wanted = |w: &ShownWidget| match &entry.role {
        Some(role) => &w.role == role,
        None => matches!(w.role.as_str(), "text" | "combo box" | "spin button"),
    };
    shown[at + 1..]
        .iter()
        .filter(|w| wanted(w))
        .nth(entry.skip)
        .ok_or_else(|| {
            format!(
                "KiCad shows no {} {} after {:?}",
                entry.role.as_deref().unwrap_or("text box or list"),
                entry.skip + 1,
                entry.label
            )
        })
}

/// The text a control shows: a text box's text, a list's current item.
fn text_of(widget: &ShownWidget) -> &str {
    if widget.role == "text" {
        &widget.value
    } else {
        &widget.name
    }
}

fn compare(
    widget: &ShownWidget,
    value: &Value,
    entry: &ShownField,
    percent: Option<(&str, &Value)>,
) -> Result<(), String> {
    let toggle = matches!(
        widget.role.as_str(),
        "check box" | "radio button" | "toggle button"
    );
    if toggle {
        let ticked = match widget.value.as_str() {
            "ticked" => true,
            "unticked" => false,
            other => return Err(format!("the {} shows {other:?}", widget.role)),
        };
        let expected = match (&entry.means, value) {
            (Some(means), Value::String(s)) => s == means,
            (Some(_), other) => return Err(format!("set {other}, which isn't text")),
            (None, Value::Bool(b)) => *b,
            (None, other) => return Err(format!("set {other} on a {}", widget.role)),
        };
        return if ticked == expected {
            Ok(())
        } else {
            Err(format!(
                "set {value}, but KiCad shows the {} {}",
                widget.role,
                if ticked { "ticked" } else { "unticked" }
            ))
        };
    }
    let text = text_of(widget);
    if let Some((field, ratio)) = percent {
        let (offset, pct) = offset_and_percent(text)?;
        let (want_offset, want_pct) = (number(value)?, number(ratio)?);
        if offset != want_offset || pct != want_pct {
            return Err(format!(
                "set {want_offset} and {field} {want_pct}, but KiCad shows {text:?}"
            ));
        }
        return Ok(());
    }
    match value {
        Value::Number(_) => {
            let want = number(value)?;
            match shown_number(text) {
                Some(got) if got == want => Ok(()),
                _ => Err(format!("set {want}, but KiCad shows {text:?}")),
            }
        }
        Value::String(want) if text == want => Ok(()),
        Value::String(want) => Err(format!("set {want:?}, but KiCad shows {text:?}")),
        other => Err(format!("set {other}, which a {} can't show", widget.role)),
    }
}

fn number(value: &Value) -> Result<f64, String> {
    value
        .as_f64()
        .ok_or_else(|| format!("set {value}, which isn't a number"))
}

/// A number a text box shows, in the panel's units: the text, or the text and its unit,
/// `mm`, after a space.
fn shown_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let text = text.strip_suffix(" mm").unwrap_or(text);
    text.parse().ok()
}

/// The offset and percentage of KiCad's paste clearance box (`MARGIN_OFFSET_BINDER::formatValue`):
/// `0`, an offset, a percentage such as `-5%`, or both, as `-0.03 - 5%`.
fn offset_and_percent(text: &str) -> Result<(f64, f64), String> {
    let bad = || format!("KiCad shows {text:?}, which isn't an offset and a percentage");
    let text = text.trim();
    let percent = |t: &str| -> Result<f64, String> {
        t.trim()
            .strip_suffix('%')
            .and_then(|n| n.trim().parse().ok())
            .ok_or_else(bad)
    };
    for (sign, separator) in [(1.0, " + "), (-1.0, " - ")] {
        if let Some((offset, pct)) = text.split_once(separator) {
            let offset = shown_number(offset).ok_or_else(bad)?;
            return Ok((offset, sign * percent(pct)?));
        }
    }
    if text.ends_with('%') {
        return Ok((0.0, percent(text)?));
    }
    Ok((shown_number(text).ok_or_else(bad)?, 0.0))
}

/// Compares the board and project KiCad saved after OK with Leadframe's, byte for byte, naming
/// the first line that differs in each.
pub fn check_resaved(
    board: &str,
    project: &str,
    resaved_board: &str,
    resaved_project: &str,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for (file, ours, kicad) in [
        (RESAVED_BOARD, board, resaved_board),
        (RESAVED_PROJECT, project, resaved_project),
    ] {
        if ours != kicad {
            let (o, k): (Vec<&str>, Vec<&str>) =
                (ours.split('\n').collect(), kicad.split('\n').collect());
            let line = (0..o.len().max(k.len()))
                .find(|&i| o.get(i) != k.get(i))
                .unwrap_or(0);
            // A board's line is placed by the sections it is in; a project's by its number.
            let place = match crate::compare::head_path(ours, line + 1) {
                path if path.is_empty() => String::new(),
                path => format!(" ({path})"),
            };
            errors.push(format!(
                "KiCad's {file} differs from Leadframe's at line {}{place}:\n--- Leadframe\n{}\n--- KiCad\n{}",
                line + 1,
                o.get(line).unwrap_or(&"(end)"),
                k.get(line).unwrap_or(&"(end)")
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(role: &str, name: &str, value: &str) -> ShownWidget {
        ShownWidget {
            role: role.to_string(),
            name: name.to_string(),
            value: value.to_string(),
            enabled: true,
        }
    }

    #[test]
    fn a_line_reads_back() {
        let w = ShownWidget {
            role: "text".into(),
            name: "a\tb".into(),
            value: "x\ny\\".into(),
            enabled: false,
        };
        assert_eq!(ShownWidget::parse(&w.line()).unwrap(), w);
        assert!(ShownWidget::parse("label").is_err());
    }

    #[test]
    fn numbers_compare_in_the_panel_s_units() {
        assert_eq!(shown_number("0.02 mm"), Some(0.02));
        assert_eq!(shown_number("2"), Some(2.0));
        assert_eq!(shown_number("2 mils"), None);
        assert_eq!(offset_and_percent("-0.03 - 5%").unwrap(), (-0.03, -5.0));
        assert_eq!(offset_and_percent("0.1 + 2.5%").unwrap(), (0.1, 2.5));
        assert_eq!(offset_and_percent("-5%").unwrap(), (0.0, -5.0));
        assert_eq!(offset_and_percent("0").unwrap(), (0.0, 0.0));
        assert!(offset_and_percent("a - b").is_err());
    }

    #[test]
    fn rows_are_named_by_their_naming_cell() {
        let mut out = Vec::new();
        let fields = serde_json::json!({
            "a": {"b": 1},
            "layers": [{"layer": "F.Mask", "color": "Black"}],
            "list": [1, 2],
        });
        leaves("", &fields, &mut out);
        let paths: Vec<&str> = out.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            [
                "a.b",
                "layers[layer=F.Mask].color",
                "layers[layer=F.Mask].layer",
                "list"
            ]
        );
    }

    #[test]
    fn a_missing_page_label_fails() {
        let check = SetupCheck {
            name: "p".into(),
            source: String::new(),
            kicad_build: None,
            read: true,
            resave: true,
            leadframe: vec![serde_json::json!({"command": "set_board_setup", "fields": {}})],
            kicad: Vec::new(),
            shown: Vec::new(),
            shows: vec!["Tracks".into()],
        };
        assert!(check_shown(&check, &[widget("label", "Tracks", "")]).is_ok());
        let errors = check_shown(&check, &[widget("label", "Units:", "")]).unwrap_err();
        assert!(errors[0].contains("didn't reach the page"), "{errors:?}");
    }

    #[test]
    fn a_row_s_naming_cell_is_known() {
        assert!(is_naming_cell("layers[layer=F.Fab].layer"));
        assert!(is_naming_cell("a[name=X].b[type=REFERENCE].type"));
        assert!(!is_naming_cell("layers[layer=Dielectric 2].type"));
        assert!(!is_naming_cell("a[type=X].b[name=Y].type"));
        assert!(!is_naming_cell("units"));
    }

    #[test]
    fn controls_are_found_from_their_label() {
        let shown = vec![
            widget("label", "Size:", ""),
            widget("text", "", "2"),
            widget("text", "", "0.2 mm"),
            widget("check box", "Keep", "ticked"),
            widget("radio button", "Match any", "unticked"),
        ];
        let entry = |label: &str, role: Option<&str>, skip: usize| ShownField {
            field: "f".into(),
            label: label.into(),
            role: role.map(str::to_string),
            skip,
            means: None,
            percent_field: None,
        };
        let w = find_control(&shown, &entry("Size:", None, 1)).unwrap();
        assert!(compare(w, &serde_json::json!(0.2), &entry("", None, 0), None).is_ok());
        assert!(compare(w, &serde_json::json!(0.25), &entry("", None, 0), None).is_err());
        let keep = find_control(&shown, &entry("Keep", None, 0)).unwrap();
        assert!(compare(keep, &serde_json::json!(true), &entry("", None, 0), None).is_ok());
        assert!(compare(keep, &serde_json::json!(false), &entry("", None, 0), None).is_err());
        let any = find_control(&shown, &entry("Match any", None, 0)).unwrap();
        let mut means = entry("", None, 0);
        means.means = Some("ANY".into());
        assert!(compare(any, &serde_json::json!("ALL"), &means, None).is_ok());
        assert!(compare(any, &serde_json::json!("ANY"), &means, None).is_err());
        assert!(find_control(&shown, &entry("Size:", Some("check box"), 1)).is_err());
        assert!(find_control(&shown, &entry("Nothing", None, 0)).is_err());
    }
}
