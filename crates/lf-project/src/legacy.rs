// Ported from KiCad: common/project/project_file.cpp (PROJECT_FILE::MigrateFromLegacy), common/settings/json_settings.cpp (JSON_SETTINGS::LoadFromFile's migrateFromLegacy, fromLegacy, fromLegacyString), thirdparty/nlohmann_json (json_pointer::get_unchecked, which `Set` of a `legacy` key runs into) @ 97647cd, with what those call outside KiCad: wxWidgets src/common/fileconf.cpp (wxFileConfig::Parse, SetPath, DeleteEntry, DoReadLong, FilterInEntryName, FilterInValue), src/common/config.cpp (wxConfigBase::Read, DoReadDouble, DoReadBool), src/common/string.cpp (wxString::ToCDouble, ToLong) and src/common/arrstr.cpp (wxSplit), which aren't vendored
// Deliberate differences: `wxConfigBase::Read` expands environment variables (`$NAME`, `${NAME}`, `$(NAME)`) in every value it reads. Only `KIPRJMOD`, which KiCad itself sets to the project's folder, is expanded here; any other is left as written, as if unset, since the server's environment isn't the one KiCad runs in. A hexadecimal number, which `strtod` reads, is not: for `ViaDrill`, `dPairGap` and `dPairViaGap`, which keep a partly read value, it reads the `0` before the `x`, and every other key skips the value and keeps its default. `KIPRJMOD` is the folder of the board's canonical path, where KiCad uses the path as it was opened, so a board reached through a link gets the link's target folder. A file with a UTF-16 or UTF-32 byte order mark, which `wxConvAuto` decodes, is read as Latin-1.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A KiCad 5 `.pro` file, read as `wxFileConfig` reads it, and migrated into a project as
//! `PROJECT_FILE::MigrateFromLegacy` migrates it.

use serde_json::{Value, json};

use crate::ProjectFile;
use crate::json;

/// A legacy `.pro` file as `wxFileConfig` holds it: groups by path, each with its entries and
/// its subgroups, both kept in case-insensitive order and looked up without regard to case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyConfig {
    root: Group,
    /// The project's folder, which KiCad sets as `KIPRJMOD` before it reads the file.
    project_dir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Group {
    name: String,
    entries: Vec<(String, String)>,
    groups: Vec<Group>,
}

/// `wxString::CmpNoCase`'s key.
fn fold(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// C's `isspace`.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

impl Group {
    fn entry(&self, key: &str) -> Result<usize, usize> {
        let key = fold(key);
        self.entries.binary_search_by(|(k, _)| fold(k).cmp(&key))
    }

    fn group(&self, name: &str) -> Result<usize, usize> {
        let name = fold(name);
        self.groups.binary_search_by(|g| fold(&g.name).cmp(&name))
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.groups.is_empty()
    }
}

impl LegacyConfig {
    /// Reads `text` as `wxFileConfig` parses a file: a line is a `[group]` path, a
    /// `key = value` entry of the group last named (or of the root, before any), or, blank or
    /// starting with `;` or `#`, nothing. A key given twice keeps its last value.
    pub fn parse(text: &str) -> LegacyConfig {
        let mut cursor = Cursor::default();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let text = text.replace("\r\n", "\n");
        for line in text.split(['\n', '\r']) {
            let line = line.trim_start_matches(is_space);
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                // A group's name runs to the first `]` not escaped; with none, the line is skipped.
                let Some(end) = unescaped(rest, ']') else {
                    continue;
                };
                cursor.set_path(&format!("/{}", filter_in_entry_name(&rest[..end])));
            } else {
                let Some(end) = unescaped(line, '=') else {
                    continue;
                };
                let key = filter_in_entry_name(line[..end].trim_end_matches(is_space));
                let value = filter_in_value(line[end + 1..].trim_start_matches(is_space));
                let group = cursor.current_mut();
                match group.entry(&key) {
                    Ok(i) => group.entries[i].1 = value,
                    Err(i) => group.entries.insert(i, (key, value)),
                }
            }
        }
        LegacyConfig {
            root: cursor.root,
            project_dir: None,
        }
    }

    /// [`LegacyConfig::parse`] of a file's bytes, decoded as `wxConvAuto` decodes them: UTF-8
    /// (without its byte order mark), or Latin-1 when they aren't UTF-8.
    pub fn parse_bytes(bytes: &[u8]) -> LegacyConfig {
        match std::str::from_utf8(bytes) {
            Ok(text) => LegacyConfig::parse(text),
            Err(_) => {
                LegacyConfig::parse(&bytes.iter().map(|&b| char::from(b)).collect::<String>())
            }
        }
    }

    /// The config read for the project in `dir`, absolute: `SETTINGS_MANAGER::LoadProject`
    /// sets `KIPRJMOD` to it before the migration reads the values, which expand it.
    pub fn with_project_dir(mut self, dir: &str) -> LegacyConfig {
        self.project_dir = Some(dir.to_string());
        self
    }

    /// The value of `key` in the group at `path` (`""` for the root, else `/a/b`), as
    /// `wxConfigBase::Read` finds it.
    pub fn get(&self, path: &str, key: &str) -> Option<&str> {
        let group = self.find(path)?;
        group.entry(key).ok().map(|i| group.entries[i].1.as_str())
    }

    /// The names of the subgroups of the group at `path`, in `wxFileConfig`'s order.
    pub fn groups(&self, path: &str) -> Vec<&str> {
        self.find(path)
            .map(|g| g.groups.iter().map(|g| g.name.as_str()).collect())
            .unwrap_or_default()
    }

    fn find(&self, path: &str) -> Option<&Group> {
        let mut group = &self.root;
        for name in path.split('/').filter(|n| !n.is_empty()) {
            group = &group.groups[group.group(name).ok()?];
        }
        Some(group)
    }
}

/// Where the first `target` not escaped by a backslash is in `s`.
fn unescaped(s: &str, target: char) -> Option<usize> {
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == target {
            return Some(i);
        }
    }
    None
}

/// `FilterInEntryName`: a backslash escapes the character after it.
fn filter_in_entry_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(c) => out.push(c),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `FilterInValue`: a value in double quotes loses them, and `\n`, `\r`, `\t`, `\\` and `\"`
/// are unescaped (any other escaped character is dropped with its backslash).
fn filter_in_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let quoted = s.starts_with('"');
    let chars: Vec<char> = s.chars().collect();
    let mut i = usize::from(quoted);
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 1;
            let Some(&next) = chars.get(i) else { break };
            match next {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                _ => {}
            }
        } else if c != '"' || !quoted {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// A `wxFileConfig` with its current path, for the migration, which changes both as KiCad's
/// does.
#[derive(Default)]
struct Cursor {
    root: Group,
    /// The current group's path from the root, by the names its groups hold.
    path: Vec<String>,
    /// `KIPRJMOD`'s value, when the project's folder is known.
    project_dir: Option<String>,
}

impl Cursor {
    fn current(&self) -> &Group {
        let mut group = &self.root;
        for name in &self.path {
            match group.group(name) {
                Ok(i) => group = &group.groups[i],
                Err(_) => break,
            }
        }
        group
    }

    fn current_mut(&mut self) -> &mut Group {
        let mut group = &mut self.root;
        for name in &self.path {
            match group.group(name) {
                Ok(i) => group = &mut group.groups[i],
                Err(_) => break,
            }
        }
        group
    }

    /// `wxFileConfig::SetPath`: an absolute path, or one relative to the current group, split
    /// as [`split_path`] splits it, whose missing groups are made.
    fn set_path(&mut self, path: &str) {
        let parts = if path.is_empty() {
            Vec::new()
        } else if path.starts_with('/') {
            split_path(path)
        } else {
            split_path(&format!("/{}/{path}", self.path.join("/")))
        };
        let mut names = Vec::with_capacity(parts.len());
        let mut group = &mut self.root;
        for part in parts {
            let i = match group.group(&part) {
                Ok(i) => i,
                Err(i) => {
                    group.groups.insert(
                        i,
                        Group {
                            name: part,
                            ..Group::default()
                        },
                    );
                    i
                }
            };
            group = &mut group.groups[i];
            names.push(group.name.clone());
        }
        self.path = names;
    }

    /// `wxConfigBase::Read( key, wxString* )`: the value, with `KIPRJMOD` expanded
    /// ([`expand_env_vars`]).
    fn read(&self, key: &str) -> Option<String> {
        let group = self.current();
        let value = &group.entries[group.entry(key).ok()?].1;
        Some(expand_env_vars(value, self.project_dir.as_deref()))
    }

    /// `wxFileConfig::DeleteEntry( key, true )`: a group left empty is deleted, and its parent
    /// becomes the current group.
    fn delete_entry(&mut self, key: &str) -> bool {
        let group = self.current_mut();
        let Ok(i) = group.entry(key) else {
            return false;
        };
        group.entries.remove(i);
        if group.is_empty() && !self.path.is_empty() {
            let name = self.path.pop().unwrap_or_default();
            let parent = self.current_mut();
            if let Ok(i) = parent.group(&name) {
                parent.groups.remove(i);
            }
        }
        true
    }

    fn group_names(&self) -> Vec<String> {
        self.current()
            .groups
            .iter()
            .map(|g| g.name.clone())
            .collect()
    }

    /// `wxConfigBase::Read( key, double* )`. A value only partly a number stores the part read
    /// and reads as missing, as `wxString::ToCDouble` does.
    fn read_double(&self, key: &str, val: &mut f64) -> bool {
        let Some((x, whole)) = self.read(key).as_deref().and_then(strtod) else {
            return false;
        };
        *val = x;
        whole
    }

    /// `wxConfigBase::Read( key, long* )` (`wxFileConfig::DoReadLong`, which trims the value).
    fn read_long(&self, key: &str) -> Option<i64> {
        let (v, whole) = strtol(self.read(key)?.trim_end_matches(is_space))?;
        whole.then_some(v)
    }
}

/// `strtod` with `wxString::ToCDouble`'s checks: the number read from the start of `s` and
/// whether it was all of `s`, or `None` when nothing was read or it is out of range.
fn strtod(s: &str) -> Option<(f64, bool)> {
    let t = s.trim_start_matches(is_space);
    let b = t.as_bytes();
    let mut i = 0;
    let negative = b.first() == Some(&b'-');
    if matches!(b.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    let starts = |word: &str| {
        b.len() >= i + word.len() && b[i..i + word.len()].eq_ignore_ascii_case(word.as_bytes())
    };
    let sign = if negative { -1.0 } else { 1.0 };
    let (value, end) = if starts("infinity") {
        (sign * f64::INFINITY, i + 8)
    } else if starts("inf") {
        (sign * f64::INFINITY, i + 3)
    } else if starts("nan") {
        let mut end = i + 3;
        if b.get(end) == Some(&b'(') {
            let close = b[end + 1..]
                .iter()
                .position(|c| !(c.is_ascii_alphanumeric() || *c == b'_'));
            if let Some(n) = close
                && b[end + 1 + n] == b')'
            {
                end += n + 2;
            }
        }
        (f64::NAN, end)
    } else {
        let digits = |mut j: usize| {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            j
        };
        let int_end = digits(i);
        let mut end = int_end;
        let mut mantissa_digits = int_end - i;
        if b.get(end) == Some(&b'.') {
            let frac_end = digits(end + 1);
            mantissa_digits += frac_end - end - 1;
            end = frac_end;
        }
        if mantissa_digits == 0 {
            return None;
        }
        let nonzero = t[i..end].bytes().any(|c| (b'1'..=b'9').contains(&c));
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let mut j = end + 1;
            if matches!(b.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            let exp_end = digits(j);
            if exp_end > j {
                end = exp_end;
            }
        }
        let value: f64 = t[..end].parse().ok()?;
        // `ERANGE`: an overflow, or an underflow below the smallest normal double.
        if value.is_infinite() || (nonzero && value.abs() < f64::MIN_POSITIVE) {
            return None;
        }
        (value, end)
    };
    Some((value, end == t.len()))
}

/// `strtol` in base 10 with `wxString::ToLong`'s checks, as [`strtod`].
fn strtol(s: &str) -> Option<(i64, bool)> {
    let t = s.trim_start_matches(is_space);
    let b = t.as_bytes();
    let start = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut end = start;
    while b.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if end == start {
        return None;
    }
    let value: i64 = t[..end].parse().ok()?;
    Some((value, end == t.len()))
}

/// `wxSplit( str, sep )` with its default escape, a backslash: a backslash before the
/// separator or another backslash makes that character plain and is dropped; before anything
/// else, or at the end, it stays. A string that isn't empty always ends with a token.
fn wx_split(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == sep {
            out.push(std::mem::take(&mut current));
        } else if c == '\\' {
            let Some(next) = chars.next() else {
                current.push(c);
                break;
            };
            if next != sep && next != '\\' {
                current.push(c);
            }
            current.push(next);
        } else {
            current.push(c);
        }
    }
    if !s.is_empty() {
        out.push(current);
    }
    out
}

/// `wxSplitPath`: the parts of a `/`-separated path. `..` drops the part before it, and empty
/// parts are skipped. A `.` part is skipped, but the `.` stays at the start of the next part,
/// so `a/./b` is `a` and `.b`.
fn split_path(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = path.chars();
    loop {
        let c = chars.next();
        if c.is_none() || c == Some('/') {
            if current == "." {
                // ignored, and kept
            } else if current == ".." {
                parts.pop();
                current.clear();
            } else if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            if c.is_none() {
                break;
            }
        } else if let Some(c) = c {
            current.push(c);
        }
    }
    parts
}

/// `wxExpandEnvVars` with only `KIPRJMOD` set (to `project_dir`, when known): `$NAME`,
/// `${NAME}` and `$(NAME)`, a name being letters, digits and `_`, become the variable's value;
/// any other is left as written. A backslash before `$` or `%` is dropped.
fn expand_env_vars(s: &str, project_dir: Option<&str>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut n = 0;
    while n < chars.len() {
        match chars[n] {
            '$' => {
                let bracket = match chars.get(n + 1) {
                    Some('(') => {
                        n += 1;
                        Some(')')
                    }
                    Some('{') => {
                        n += 1;
                        Some('}')
                    }
                    _ => None,
                };
                let mut m = n + 1;
                while m < chars.len() && (chars[m].is_alphanumeric() || chars[m] == '_') {
                    m += 1;
                }
                let name: String = chars[n + 1..m].iter().collect();
                let value = project_dir.filter(|_| name == "KIPRJMOD");
                if let Some(value) = value {
                    out.push_str(value);
                } else {
                    if bracket.is_some() {
                        out.push(chars[n - 1]);
                    }
                    out.push(chars[n]);
                    out.push_str(&name);
                }
                if let Some(bracket) = bracket
                    && chars.get(m) == Some(&bracket)
                {
                    if value.is_none() {
                        out.push(bracket);
                    }
                    m += 1;
                }
                n = m;
            }
            '\\' if matches!(chars.get(n + 1), Some('$' | '%')) => {
                out.push(chars[n + 1]);
                n += 2;
            }
            c => {
                out.push(c);
                n += 1;
            }
        }
    }
    out
}

/// `MigrateFromLegacy`'s work: the `.pro` as it reads it, and the settings it sets.
struct Migration {
    cfg: Cursor,
    doc: Value,
}

impl Migration {
    fn set(&mut self, path: &str, value: Value) {
        json::set(&mut self.doc, path, value);
    }

    /// `fromLegacyString`: the value of `key` in the current group, set at `dest`. False when
    /// there is none.
    fn legacy_string(&mut self, key: &str, dest: &str) -> bool {
        let Some(value) = self.cfg.read(key) else {
            return false;
        };
        self.set(dest, json!(value));
        true
    }

    /// `fromLegacy<double>`, as [`Migration::legacy_string`] for a number.
    fn legacy_double(&mut self, key: &str, dest: &str) -> bool {
        let mut value = 0.0;
        if !self.cfg.read_double(key, &mut value) {
            return false;
        }
        self.set(dest, json::float(value));
        true
    }

    /// `fromLegacy<int>`: `Read( key, int* )` truncates the `long` it reads.
    fn legacy_int(&mut self, key: &str, dest: &str) -> bool {
        let Some(value) = self.cfg.read_long(key) else {
            return false;
        };
        self.set(dest, json!(value as i32));
        true
    }

    /// `fromLegacy<bool>`: `DoReadBool` reads a `long`, and any but zero is true.
    fn legacy_bool(&mut self, key: &str, dest: &str) -> bool {
        let Some(value) = self.cfg.read_long(key) else {
            return false;
        };
        self.set(dest, json!(value != 0));
        true
    }

    /// The values of `<base>1`, `<base>2`, ... up to the first missing one.
    fn numbered(&self, base: &str) -> Vec<Value> {
        (1..)
            .map_while(|i| self.cfg.read(&format!("{base}{i}")).map(|s| json!(s)))
            .collect()
    }

    fn load_pinned_libs(&mut self, dest: &str) {
        let mut libs = Vec::new();
        for i in 1.. {
            let key = format!("PinnedItems{i}");
            let Some(lib) = self.cfg.read(&key) else {
                break;
            };
            libs.push(json!(lib));
            self.cfg.delete_entry(&key);
        }
        self.set(dest, Value::Array(libs));
    }

    fn run(&mut self) -> bool {
        let mut ret = true;
        let bp = "board.design_settings.";

        self.cfg.set_path("/LibeditFrame");
        self.load_pinned_libs("libraries.pinned_symbol_libs");
        self.cfg.set_path("/ModEditFrame");
        self.load_pinned_libs("libraries.pinned_footprint_libs");

        self.cfg.set_path("/cvpcb/equfiles");
        let eqs = self.numbered("EquName");
        self.set("cvpcb.equivalence_files", Value::Array(eqs));

        self.cfg.set_path("/eeschema");
        self.legacy_string("LibDir", "schematic.legacy_lib_dir");
        self.cfg.set_path("/eeschema/libraries");
        let libs = self.numbered("LibName");
        self.set("schematic.legacy_lib_list", Value::Array(libs));

        self.cfg.set_path("/text_variables");
        let mut vars = Value::Null;
        for i in 1.. {
            let Some(entry) = self.cfg.read(&i.to_string()) else {
                break;
            };
            if let [name, value] = &wx_split(&entry, ':')[..] {
                vars[name.as_str()] = json!(value);
            }
        }
        self.set("text_variables", vars);

        self.cfg.set_path("/schematic_editor");
        self.legacy_string("PageLayoutDescrFile", "schematic.page_layout_descr_file");
        self.legacy_string("PlotDirectoryName", "schematic.plot_directory");
        self.legacy_string("NetFmtName", "schematic.net_format_name");
        self.legacy_bool(
            "SpiceAjustPassiveValues",
            "schematic.spice_adjust_passive_values",
        );
        self.legacy_int("SubpartIdSeparator", "schematic.subpart_id_separator");
        self.legacy_int("SubpartFirstId", "schematic.subpart_first_id");
        self.legacy_int("LineThickness", "schematic.drawing.default_line_thickness");
        self.legacy_int("WireThickness", "schematic.drawing.default_wire_thickness");
        self.legacy_int("BusThickness", "schematic.drawing.default_bus_thickness");
        self.legacy_int("LabSize", "schematic.drawing.default_text_size");
        if !self.legacy_int("PinSymbolSize", "schematic.drawing.pin_symbol_size") {
            // Eeschema 5's pin symbol size, from the pin name and number size.
            self.set("schematic.drawing.pin_symbol_size", json!(0));
        }
        self.legacy_int("JunctionSize", "schematic.drawing.default_junction_size");
        self.legacy_string("FieldNameTemplates", "schematic.drawing.field_names");
        if !self.legacy_double("TextOffsetRatio", "schematic.drawing.text_offset_ratio") {
            // Eeschema 5's spacing.
            self.set("schematic.drawing.text_offset_ratio", json::float(0.08));
            self.set("schematic.drawing.label_size_ratio", json::float(0.25));
        }

        self.cfg.set_path("/pcbnew");
        for (key, dest) in [
            ("PageLayoutDescrFile", "pcbnew.page_layout_descr_file"),
            ("LastNetListRead", "pcbnew.last_paths.netlist"),
            ("LastSTEPExportPath", "pcbnew.last_paths.step"),
            ("LastIDFExportPath", "pcbnew.last_paths.idf"),
            ("LastVRMLExportPath", "pcbnew.last_paths.vrml"),
            (
                "LastSpecctraDSNExportPath",
                "pcbnew.last_paths.specctra_dsn",
            ),
            ("LastGenCADExportPath", "pcbnew.last_paths.gencad"),
        ] {
            self.legacy_string(key, dest);
        }
        let exclusions = self.numbered("DRCExclusion");
        self.set(&format!("{bp}drc_exclusions"), Value::Array(exclusions));

        self.legacy_bool("AllowMicroVias", &format!("{bp}rules.allow_microvias"));
        self.legacy_bool(
            "AllowBlindVias",
            &format!("{bp}rules.allow_blind_buried_vias"),
        );
        for (key, dest) in [
            ("MinClearance", "rules.min_clearance"),
            ("MinTrackWidth", "rules.min_track_width"),
            ("MinViaAnnulus", "rules.min_via_annulus"),
            ("MinViaDiameter", "rules.min_via_diameter"),
        ] {
            self.legacy_double(key, &format!("{bp}{dest}"));
        }
        // A key, then the old name read when the key is missing.
        let with_fallback = |m: &mut Migration, key: &str, old: &str, dest: &str| {
            let dest = format!("{bp}{dest}");
            if !m.legacy_double(key, &dest) {
                m.legacy_double(old, &dest);
            }
        };
        with_fallback(
            self,
            "MinThroughDrill",
            "MinViaDrill",
            "rules.min_through_hole_diameter",
        );
        for (key, dest) in [
            ("MinMicroViaDiameter", "rules.min_microvia_diameter"),
            ("MinMicroViaDrill", "rules.min_microvia_drill"),
            ("MinHoleToHole", "rules.min_hole_to_hole"),
            ("CopperEdgeClearance", "rules.min_copper_edge_clearance"),
            ("SolderMaskClearance", "rules.solder_mask_clearance"),
            ("SolderMaskMinWidth", "rules.solder_mask_min_width"),
            ("SolderPasteClearance", "rules.solder_paste_clearance"),
            ("SolderPasteRatio", "rules.solder_paste_margin_ratio"),
        ] {
            self.legacy_double(key, &format!("{bp}{dest}"));
        }
        for (key, old, dest) in [
            (
                "SilkLineWidth",
                "ModuleOutlineThickness",
                "defaults.silk_line_width",
            ),
            (
                "SilkTextSizeV",
                "ModuleTextSizeV",
                "defaults.silk_text_size_v",
            ),
            (
                "SilkTextSizeH",
                "ModuleTextSizeH",
                "defaults.silk_text_size_h",
            ),
            (
                "SilkTextSizeThickness",
                "ModuleTextSizeThickness",
                "defaults.silk_text_thickness",
            ),
        ] {
            with_fallback(self, key, old, dest);
        }
        self.legacy_bool("SilkTextItalic", &format!("{bp}defaults.silk_text_italic"));
        self.legacy_bool(
            "SilkTextUpright",
            &format!("{bp}defaults.silk_text_upright"),
        );
        for (key, old, dest) in [
            (
                "CopperLineWidth",
                "DrawSegmentWidth",
                "defaults.copper_line_width",
            ),
            (
                "CopperTextSizeV",
                "PcbTextSizeV",
                "defaults.copper_text_size_v",
            ),
            (
                "CopperTextSizeH",
                "PcbTextSizeH",
                "defaults.copper_text_size_h",
            ),
            (
                "CopperTextThickness",
                "PcbTextThickness",
                "defaults.copper_text_thickness",
            ),
        ] {
            with_fallback(self, key, old, dest);
        }
        self.legacy_bool(
            "CopperTextItalic",
            &format!("{bp}defaults.copper_text_italic"),
        );
        self.legacy_bool(
            "CopperTextUpright",
            &format!("{bp}defaults.copper_text_upright"),
        );
        with_fallback(
            self,
            "EdgeCutLineWidth",
            "BoardOutlineThickness",
            "defaults.board_outline_line_width",
        );
        for (key, dest) in [
            ("CourtyardLineWidth", "defaults.courtyard_line_width"),
            ("FabLineWidth", "defaults.fab_line_width"),
            ("FabTextSizeV", "defaults.fab_text_size_v"),
            ("FabTextSizeH", "defaults.fab_text_size_h"),
            ("FabTextSizeThickness", "defaults.fab_text_thickness"),
        ] {
            self.legacy_double(key, &format!("{bp}{dest}"));
        }
        self.legacy_bool("FabTextItalic", &format!("{bp}defaults.fab_text_italic"));
        self.legacy_bool("FabTextUpright", &format!("{bp}defaults.fab_text_upright"));
        with_fallback(
            self,
            "OthersLineWidth",
            "ModuleOutlineThickness",
            "defaults.other_line_width",
        );
        for (key, dest) in [
            ("OthersTextSizeV", "defaults.other_text_size_v"),
            ("OthersTextSizeH", "defaults.other_text_size_h"),
            ("OthersTextSizeThickness", "defaults.other_text_thickness"),
        ] {
            self.legacy_double(key, &format!("{bp}{dest}"));
        }
        self.legacy_bool(
            "OthersTextItalic",
            &format!("{bp}defaults.other_text_italic"),
        );
        self.legacy_bool(
            "OthersTextUpright",
            &format!("{bp}defaults.other_text_upright"),
        );
        self.legacy_int("DimensionUnits", &format!("{bp}defaults.dimension_units"));
        self.legacy_int(
            "DimensionPrecision",
            &format!("{bp}defaults.dimension_precision"),
        );
        let sev = format!("{bp}rule_severities.");
        self.legacy_bool(
            "RequireCourtyardDefinitions",
            &format!("{sev}legacy_no_courtyard_defined"),
        );
        self.legacy_bool(
            "ProhibitOverlappingCourtyards",
            &format!("{sev}legacy_courtyards_overlap"),
        );
        // 5.1 and earlier always kept external zone fillets.
        self.set(&format!("{bp}zones_allow_external_fillets"), json!(true));

        let mut widths = Vec::new();
        let mut width = 0.0;
        while self
            .cfg
            .read_double(&format!("TrackWidth{}", widths.len() + 1), &mut width)
        {
            widths.push(json::float(width));
        }
        self.set(&format!("{bp}track_widths"), Value::Array(widths));

        let mut vias = Vec::new();
        let mut diameter = 0.0;
        while self
            .cfg
            .read_double(&format!("ViaDiameter{}", vias.len() + 1), &mut diameter)
        {
            let mut drill = 1.0;
            self.cfg
                .read_double(&format!("ViaDrill{}", vias.len() + 1), &mut drill);
            vias.push(json!({"diameter": json::float(diameter), "drill": json::float(drill)}));
        }
        self.set(&format!("{bp}via_dimensions"), Value::Array(vias));

        let mut pairs = Vec::new();
        let mut width = 0.0;
        while self
            .cfg
            .read_double(&format!("dPairWidth{}", pairs.len() + 1), &mut width)
        {
            let n = pairs.len() + 1;
            let (mut gap, mut via_gap) = (1.0, 1.0);
            self.cfg.read_double(&format!("dPairGap{n}"), &mut gap);
            self.cfg
                .read_double(&format!("dPairViaGap{n}"), &mut via_gap);
            pairs.push(json!({
                "width": json::float(width),
                "gap": json::float(gap),
                "via_gap": json::float(via_gap),
            }));
        }
        self.set(&format!("{bp}diff_pair_dimensions"), Value::Array(pairs));

        // Every other group goes under `legacy`, but for the sheet names and the groups whose
        // keys were migrated above. The general group is unused.
        const MIGRATED: [&str; 6] = [
            "/cvpcb",
            "/eeschema",
            "/text_variables",
            "/schematic_editor",
            "/pcbnew",
            "/general",
        ];
        self.cfg.set_path("/");
        let mut groups = vec![String::new()];
        let mut i = 0;
        while i < groups.len() {
            let group = groups[i].clone();
            i += 1;
            self.cfg.set_path(&group);
            if group == "/sheetnames" {
                ret |= self.load_sheet_names();
                continue;
            }
            // A group these empty is deleted, and its parent is the group read below.
            for key in ["last_client", "update", "version"] {
                self.cfg.delete_entry(key);
            }
            ret &= self.load_legacy_pairs();
            for name in self.cfg.group_names() {
                let path = format!("{group}/{name}");
                if !MIGRATED.contains(&path.as_str()) {
                    groups.push(path);
                }
            }
            self.cfg.set_path("/");
        }
        ret
    }

    fn load_sheet_names(&mut self) -> bool {
        self.cfg.set_path("/sheetnames");
        let mut sheets = Vec::new();
        for i in 1.. {
            let Some(entry) = self.cfg.read(&i.to_string()) else {
                break;
            };
            if let [uuid, name] = &wx_split(&entry, ':')[..] {
                sheets.push(json!([uuid, name]));
            }
        }
        self.set("sheets", Value::Array(sheets));
        self.cfg.set_path("/");
        true
    }

    /// `Set( "legacy." + group + "." + key )` for each entry of the current group. The group's
    /// path starts with `/` (the root's is empty), so the pointer's token after `legacy` is
    /// empty: nlohmann makes a missing `legacy` an array for it, then can't index the array
    /// with an empty token and throws. Any entry leaves `legacy` an empty array, and fails.
    fn load_legacy_pairs(&mut self) -> bool {
        if self.cfg.current().entries.is_empty() {
            return true;
        }
        if let Some(slot) = json::entry(&mut self.doc, "legacy")
            && slot.is_null()
        {
            *slot = json!([]);
        }
        false
    }
}

impl ProjectFile {
    /// `JSON_SETTINGS::LoadFromFile` of a project with no `.kicad_pro` and a legacy `.pro`:
    /// `PROJECT_FILE::MigrateFromLegacy` sets what it migrates from `config`, every parameter
    /// is loaded from that and stored back, and the result is the project as loaded. A
    /// migration that fails, as one with a group KiCad can't store under `legacy` does, adds no
    /// top-level sheet.
    pub fn migrate_from_legacy(&mut self, config: &LegacyConfig) {
        let mut migration = Migration {
            cfg: Cursor {
                root: config.root.clone(),
                path: Vec::new(),
                project_dir: config.project_dir.clone(),
            },
            doc: json!({}),
        };
        let success = migration.run();
        *self = ProjectFile::load(migration.doc, Value::Null, self.file_name(), true, success);
        self.saved();
    }
}
