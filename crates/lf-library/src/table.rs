// Ported from KiCad: include/libraries/library_table_grammar.h, common/libraries/library_table_parser.cpp (LIBRARY_TABLE_PARSER::ParseBuffer), common/libraries/library_table.cpp (LIBRARY_TABLE::initFromIR, LIBRARY_TABLE::Format), common/xnode.cpp (XNODE::Format), common/richio.cpp (OUTPUTFORMATTER::Quotes), common/lib_table_grid_tricks.cpp (LIB_TABLE_GRID_TRICKS::VerifyTable), common/lib_id.cpp (LIB_ID::FindIllegalLibraryNameChar) @ 717864d
// Deliberate differences: the PEGTL grammar is a hand-written reader that reports the same line and column at each point where the grammar raises (the position PEGTL leaves its input at when a `must` rule fails); only footprint tables are accepted, and any other kind is refused with KiCad's wrong-type message once the table has parsed; `format_table` builds the XNODE text directly and always writes `version 7`, as `LIBRARY_TABLE::Format` does; `verify_rows` works on a list of rows with no grid, reports an empty URI as an error where the grid silently deletes the row, and returns the row's index in the list it was given.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_sexpr::{FormatMode, prettify};

/// The kinds of table KiCad has. Only footprint tables are read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Footprint,
}

/// `LIBRARY_TABLE_ROW`: one `(lib ...)` row. `kind` is the file's `type`, such as `KiCad`,
/// `Table` or `Eagle`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableRow {
    pub name: String,
    pub kind: String,
    pub uri: String,
    pub options: String,
    pub description: String,
    pub disabled: bool,
    pub hidden: bool,
}

/// `LIBRARY_TABLE`: the rows of one table file and the version it declared, if it was a number.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryTable {
    pub version: Option<i32>,
    pub rows: Vec<TableRow>,
}

/// A table that didn't parse. `line` is 0 when KiCad reports no position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TableError {}

/// A row that `verify_rows` refuses, by its index in the rows given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowError {
    pub row: usize,
    pub message: String,
}

impl std::fmt::Display for RowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RowError {}

/// A syntax error: the failing byte offset, which `TableError` turns into a line and column.
struct Raised(usize);

/// The characters of PEGTL's `space`.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// The characters a `TOKEN` can't hold.
fn is_token_byte(b: u8) -> bool {
    !matches!(b, b'(' | b')' | b' ' | b'\t' | b'\n' | b'\r')
}

struct Reader<'a> {
    src: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn skip_spaces(&mut self) {
        while self.src.get(self.pos).is_some_and(|&b| is_space(b)) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, text: &str) -> bool {
        if self.src[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            true
        } else {
            false
        }
    }

    /// `PROPERTY_VALUE`: quoted text, unescaped as the parser's action does, or a token.
    /// `Ok(None)` when neither matches. An unterminated quote is raised at the end of the input.
    fn value(&mut self) -> Result<Option<String>, Raised> {
        if self.src.get(self.pos) == Some(&b'"') {
            let start = self.pos + 1;
            let mut i = start;
            loop {
                match self.src.get(i) {
                    None => return Err(Raised(self.src.len())),
                    Some(b'"') => break,
                    // ESCAPE: a backslash and the byte after it.
                    Some(b'\\') if i + 1 < self.src.len() => i += 2,
                    Some(_) => i += 1,
                }
            }
            self.pos = i + 1;
            return Ok(Some(unescape(&self.src[start..i])));
        }

        let start = self.pos;
        while self.src.get(self.pos).is_some_and(|&b| is_token_byte(b)) {
            self.pos += 1;
        }
        if self.pos == start {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&self.src[start..self.pos]).into_owned(),
        ))
    }

    /// `(key value)` for one of the five row keys. Rewinds and gives `Ok(None)` when it doesn't
    /// match.
    fn property(&mut self) -> Result<Option<(&'static str, String)>, Raised> {
        let start = self.pos;
        if !self.eat("(") {
            return Ok(None);
        }
        for key in ["name", "type", "uri", "options", "descr"] {
            if self.eat(key) {
                let spaces = self.pos;
                self.skip_spaces();
                if self.pos > spaces
                    && let Some(value) = self.value()?
                    && self.eat(")")
                {
                    return Ok(Some((key, value)));
                }
                break;
            }
        }
        self.pos = start;
        Ok(None)
    }

    /// `(version value)`, rewinding when it doesn't match.
    fn version(&mut self) -> Result<Option<String>, Raised> {
        let start = self.pos;
        if self.eat("(version") {
            let spaces = self.pos;
            self.skip_spaces();
            if self.pos > spaces
                && let Some(value) = self.value()?
                && self.eat(")")
            {
                return Ok(Some(value));
            }
        }
        self.pos = start;
        Ok(None)
    }

    /// `LIB_ROW`, once its opening parenthesis and `lib` are read. The members are a `must`
    /// rule: a failure of the first one is left where PEGTL leaves its input, after the
    /// parenthesis it had consumed, and a later one at the member's start.
    fn row_members(&mut self) -> Result<TableRow, Raised> {
        let mut row = TableRow::default();
        let mut first = true;
        loop {
            let before = self.pos;
            self.skip_spaces();
            if let Some((key, value)) = self.property()? {
                match key {
                    "name" => row.name = value,
                    "type" => row.kind = value,
                    "uri" => row.uri = value,
                    "options" => row.options = value,
                    _ => row.description = value,
                }
            } else if self.eat("(hidden)") {
                row.hidden = true;
            } else if self.eat("(disabled)") {
                row.disabled = true;
            } else if first {
                // The last alternative, `(disabled)`, consumes its parenthesis before it fails.
                if self.src.get(self.pos) == Some(&b'(') {
                    self.pos += 1;
                }
                return Err(Raised(self.pos));
            } else {
                self.pos = before;
                break;
            }
            first = false;
            self.skip_spaces();
        }
        self.skip_spaces();
        if !self.eat(")") {
            return Err(Raised(self.pos));
        }
        self.skip_spaces();
        Ok(row)
    }
}

/// The text of a quoted value with `\n`, `\r`, `\\` and `\"` turned into their characters,
/// and any other backslash kept.
fn unescape(inner: &[u8]) -> String {
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        if inner[i] != b'\\' || i + 1 == inner.len() {
            out.push(inner[i]);
        } else {
            i += 1;
            match inner[i] {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                other => {
                    out.push(b'\\');
                    out.push(other);
                }
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn syntax_error(src: &[u8], offset: usize) -> TableError {
    let offset = offset.min(src.len());
    let line = 1 + src[..offset].iter().filter(|&&b| b == b'\n').count();
    let line_start = src[..offset]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let column = offset - line_start + 1;
    TableError {
        line,
        message: format!("Syntax error at line {line}, column {column}"),
    }
}

fn unexpected() -> TableError {
    TableError {
        line: 0,
        message: "An unexpected error occurred while reading library table".to_string(),
    }
}

/// `LIBRARY_TABLE_PARSER::ParseBuffer` and `LIBRARY_TABLE::initFromIR`, for a footprint table.
/// Rows of every type, `Table` rows too, come back as ordinary rows.
pub fn parse_table(text: &str) -> Result<LibraryTable, TableError> {
    let src = text.as_bytes();
    let mut reader = Reader { src, pos: 0 };

    if !reader.eat("(") {
        return Err(unexpected());
    }
    let kind = if reader.eat("sym_lib_table") || reader.eat("design_block_lib_table") {
        None
    } else if reader.eat("fp_lib_table") {
        Some(TableKind::Footprint)
    } else {
        return Err(syntax_error(src, reader.pos));
    };

    let body = (|| {
        reader.skip_spaces();
        let version = reader.version()?;
        if version.is_some() {
            reader.skip_spaces();
        }

        let mut rows = Vec::new();
        loop {
            let before = reader.pos;
            reader.skip_spaces();
            if !reader.eat("(") {
                reader.pos = before;
                break;
            }
            if !reader.eat("lib") {
                return Err(Raised(reader.pos));
            }
            let spaces = reader.pos;
            reader.skip_spaces();
            if reader.pos == spaces {
                return Err(Raised(reader.pos));
            }
            rows.push(reader.row_members()?);
        }

        reader.skip_spaces();
        if !reader.eat(")") {
            return Err(Raised(reader.pos));
        }
        reader.skip_spaces();
        Ok((version, rows))
    })();

    let (version, rows) = body.map_err(|Raised(at)| syntax_error(src, at))?;
    if reader.pos != src.len() {
        return Err(unexpected());
    }
    if kind != Some(TableKind::Footprint) {
        return Err(TableError {
            line: 0,
            message: "The library table is of wrong type".to_string(),
        });
    }
    Ok(LibraryTable {
        version: version.and_then(|v| v.parse::<i32>().ok()),
        rows,
    })
}

/// `OUTPUTFORMATTER::Quotes`.
fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `LIBRARY_TABLE::Format` and the library-table prettify KiCad runs on it. The version written
/// is always 7, and backslashes in a URI are written as slashes.
pub fn format_table(table: &LibraryTable) -> String {
    let mut compact = String::from("(fp_lib_table (version 7)");
    for (i, row) in table.rows.iter().enumerate() {
        if i == 0 {
            compact.push('\n');
        }
        compact.push_str("(lib");
        for (key, value) in [
            ("name", row.name.as_str()),
            ("type", row.kind.as_str()),
            ("uri", &row.uri.replace('\\', "/")),
            ("options", row.options.as_str()),
            ("descr", row.description.as_str()),
        ] {
            compact.push_str(" (");
            compact.push_str(key);
            compact.push(' ');
            quote(value, &mut compact);
            compact.push(')');
        }
        let markers: Vec<&str> = [(row.disabled, "disabled"), (row.hidden, "hidden")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        for (m, name) in markers.iter().enumerate() {
            if m == 0 {
                compact.push('\n');
            }
            compact.push('(');
            compact.push_str(name);
            compact.push(')');
            if m + 1 < markers.len() {
                compact.push('\n');
            }
        }
        compact.push(')');
        if i + 1 < table.rows.len() {
            compact.push('\n');
        }
    }
    compact.push(')');
    prettify(&compact, FormatMode::LibraryTable)
}

/// wxString's `Trim`, on both sides, as `VerifyTable` trims a nickname and a URI.
pub fn wx_trim(text: &str) -> &str {
    text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'))
}

/// `LIB_ID::FindIllegalLibraryNameChar`: the first character a nickname can't hold.
fn illegal_nickname_char(nickname: &str) -> Option<char> {
    nickname.chars().find(|&c| c < ' ' || c == '\\' || c == ':')
}

/// `LIB_TABLE_GRID_TRICKS::VerifyTable`: what KiCad checks before a table is saved. Names and
/// URIs are compared trimmed, as it trims them. The error's row is the index in `rows`.
pub fn verify_rows(rows: &[TableRow]) -> Result<(), RowError> {
    for (row, r) in rows.iter().enumerate() {
        let nick = wx_trim(&r.name);
        if wx_trim(&r.uri).is_empty() {
            return Err(RowError {
                row,
                message: "Library must have a URI.".to_string(),
            });
        }
        if nick.is_empty() {
            return Err(RowError {
                row,
                message: "Library must have a nickname.".to_string(),
            });
        }
        if let Some(c) = illegal_nickname_char(nick) {
            return Err(RowError {
                row,
                message: format!("Illegal character '{c}' in nickname '{nick}'."),
            });
        }
    }

    for r1 in 0..rows.len().saturating_sub(1) {
        let nick1 = wx_trim(&rows[r1].name);
        for (r2, other) in rows.iter().enumerate().skip(r1 + 1) {
            if nick1 == wx_trim(&other.name) {
                return Err(RowError {
                    row: r2,
                    message: format!(
                        "Multiple libraries cannot share the same nickname ('{nick1}')."
                    ),
                });
            }
        }
    }
    Ok(())
}
