// Ported from KiCad: common/io/kicad/kicad_io_utils.cpp @ 2608f6001b
// Deliberate differences: the next non-blank byte is cached per whitespace run instead of rescanned per byte; works on `&str` and returns a new `String` instead of editing in place; scans bytes, which is safe because every character it acts on is ASCII and `column` counts bytes as the C++ counts `char`s. `element_text`, which isn't KiCad's, gives the text of one element of a list as `Prettify` writes it inside the list, so a writer can keep that text and put the list together again.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{Node, write_compact};

/// Mirrors `KICAD_FORMAT::FORMAT_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatMode {
    Normal,
    CompactTextProperty,
    LibraryTable,
}

/// KiCad's `KICAD_FORMAT::Prettify`, plus nothing else: the trailing newline is part of it.
pub fn prettify(compact: &str, mode: FormatMode) -> String {
    const QUOTE_CHAR: u8 = b'"';
    const INDENT_CHAR: u8 = b'\t';
    const INDENT_SIZE: usize = 1;
    const XY_SPECIAL_CASE_COLUMN_LIMIT: i64 = 99;
    const CONSECUTIVE_TOKEN_WRAP_THRESHOLD: i64 = 72;

    let src = compact.as_bytes();
    let n = src.len();

    let text_special_case = mode == FormatMode::CompactTextProperty;
    let lib_special_case = mode == FormatMode::LibraryTable;

    // Room for the indents and line breaks it adds, so it seldom grows.
    let mut formatted: Vec<u8> = Vec::with_capacity(n + n / 2);

    let mut cursor = 0usize;

    let mut list_depth: usize = 0;
    let mut lib_depth: usize = 0;
    let mut last_non_whitespace: u8 = 0;
    let mut in_quote = false;
    let mut has_inserted_space = false;
    let mut in_multi_line_list = false;
    let mut in_xy = false;
    let mut in_short_form = false;
    let mut in_lib_row = false;
    let mut short_form_depth: usize = 0;
    let mut column: i64 = 0;
    let mut backslash_count: u32 = 0;

    let is_whitespace = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');

    // End of the current whitespace run: every byte before it, from where the scan started, is
    // whitespace, so a later cursor inside the run shares the answer.
    let mut run_end = 0usize;

    let is_xy = |at: usize| -> bool {
        src.get(at + 1) == Some(&b'x')
            && src.get(at + 2) == Some(&b'y')
            && src.get(at + 3) == Some(&b' ')
    };

    let token_after = |at: usize| -> &[u8] {
        let mut end = at + 1;
        while end < n && src[end].is_ascii_alphabetic() {
            end += 1;
        }
        &src[(at + 1).min(n)..end]
    };

    let is_short_form = |at: usize| -> bool {
        matches!(
            token_after(at),
            b"font" | b"stroke" | b"fill" | b"teardrop" | b"offset" | b"rotate" | b"scale"
        )
    };

    let is_lib = |at: usize| -> bool { token_after(at) == b"lib" };

    let indent = |depth: usize| vec![INDENT_CHAR; depth * INDENT_SIZE];

    while cursor < n {
        // A comment line is not s-expression syntax and must keep its spacing, quotes and parens
        if list_depth == 0
            && src[cursor] == b'#'
            && (formatted.is_empty() || formatted.last() == Some(&b'\n'))
        {
            let line_end = src[cursor..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(n, |p| cursor + p);

            formatted.extend_from_slice(&src[cursor..line_end]);
            formatted.push(b'\n');

            if line_end == n {
                break;
            }

            cursor = line_end + 1;
            continue;
        }

        let c = src[cursor];

        if is_whitespace(c) && !in_quote {
            if cursor >= run_end {
                run_end = cursor;
                while run_end < n && is_whitespace(src[run_end]) {
                    run_end += 1;
                }
            }
            let next = if run_end == n { 0 } else { src[run_end] };
            if !has_inserted_space
                && list_depth > 0
                && last_non_whitespace != b'('
                && next != b')'
                && next != b'('
            {
                #[allow(clippy::if_same_then_else)]
                // kept as in KiCad: only the column bookkeeping differs
                if in_xy || column < CONSECUTIVE_TOKEN_WRAP_THRESHOLD {
                    formatted.push(b' ');
                    column += 1;
                } else if in_short_form || in_lib_row {
                    formatted.push(b' ');
                } else {
                    formatted.push(b'\n');
                    formatted.extend(indent(list_depth));
                    column = (list_depth * INDENT_SIZE) as i64;
                    in_multi_line_list = true;
                }

                has_inserted_space = true;
            }
        } else {
            has_inserted_space = false;

            if c == b'(' && !in_quote {
                let current_is_xy = is_xy(cursor);
                let current_is_short_form = text_special_case && is_short_form(cursor);
                let current_is_lib = lib_special_case && is_lib(cursor);

                #[allow(clippy::if_same_then_else)] // kept as in KiCad: separate branches
                if formatted.is_empty() || formatted.last() == Some(&b'\n') {
                    formatted.push(b'(');
                    column += 1;
                } else if in_xy && current_is_xy && column < XY_SPECIAL_CASE_COLUMN_LIMIT {
                    formatted.extend_from_slice(b" (");
                    column += 2;
                } else if in_short_form || in_lib_row {
                    formatted.extend_from_slice(b" (");
                    column += 2;
                } else {
                    formatted.push(b'\n');
                    formatted.extend(indent(list_depth));
                    formatted.push(b'(');
                    column = (list_depth * INDENT_SIZE) as i64 + 1;
                }

                in_xy = current_is_xy;

                if current_is_short_form {
                    in_short_form = true;
                    short_form_depth = list_depth;
                } else if current_is_lib {
                    in_lib_row = true;
                    lib_depth = list_depth;
                }

                list_depth += 1;
            } else if c == b')' && !in_quote {
                list_depth = list_depth.saturating_sub(1);

                if in_short_form {
                    formatted.push(b')');
                    column += 1;
                } else if in_lib_row && list_depth == lib_depth {
                    formatted.push(b')');
                    in_lib_row = false;
                } else if last_non_whitespace == b')' || in_multi_line_list {
                    formatted.push(b'\n');
                    formatted.extend(indent(list_depth));
                    formatted.push(b')');
                    column = (list_depth * INDENT_SIZE) as i64 + 1;
                    in_multi_line_list = false;
                } else {
                    formatted.push(b')');
                    column += 1;
                }

                if short_form_depth == list_depth {
                    in_short_form = false;
                    short_form_depth = 0;
                }
            } else {
                // The output formatter escapes double-quotes (like \")
                // But a corner case is a sequence like \\"
                // therefore a '\' is attached to a '"' if a odd number of '\' is detected
                if c == b'\\' {
                    backslash_count += 1;
                } else if c == QUOTE_CHAR && (backslash_count & 1) == 0 {
                    in_quote = !in_quote;
                }

                if c != b'\\' {
                    backslash_count = 0;
                }

                formatted.push(c);
                column += 1;
            }

            last_non_whitespace = c;
        }

        cursor += 1;
    }

    // newline required at end of line / file for POSIX compliance. Keeps git diffs clean.
    formatted.push(b'\n');

    // Only ASCII bytes were inserted or removed, so UTF-8 sequences stay intact.
    String::from_utf8(formatted).expect("prettify keeps UTF-8 sequences whole")
}

/// The text KiCad writes for a node: compact output, prettified, with the trailing newline.
pub fn to_kicad_text(node: &Node) -> String {
    prettify(&write_compact(node), FormatMode::Normal)
}

/// The text a list `node` takes inside [`to_kicad_text`] of a list holding it, when it follows
/// a list element or the list's head and the list is the top level: a new line, one indent,
/// then the node. Nothing written before such an element changes how it is written (the
/// opening parenthesis of a list that isn't `(xy` always starts a new line and resets the
/// column), so the text of a top-level list can be put together from its elements' texts.
/// `None` for an atom, whose text depends on the column it starts at.
pub fn element_text(node: &Node) -> Option<String> {
    if !matches!(node, Node::List(_)) {
        return None;
    }
    let mut compact = String::with_capacity(1024);
    compact.push_str("(x ");
    crate::writer::write_compact_to(node, &mut compact);
    compact.push(')');
    let mut text = prettify(&compact, FormatMode::Normal);
    if !(text.starts_with("(x") && text.ends_with("\n)\n")) || text.len() < 5 {
        return None;
    }
    text.truncate(text.len() - 3);
    text.replace_range(..2, "");
    Some(text)
}
