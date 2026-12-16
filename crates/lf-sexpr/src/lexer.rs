// Ported from KiCad: common/dsnlexer.cpp @ 2608f6001b
// Deliberate differences: lists nested deeper than `MAX_DEPTH` are a parse error; the lexer builds a node tree directly instead of feeding a per-format parser; parse errors carry 1-based line and column; bytes produced by escapes must form valid UTF-8; the DSN dash, bar and specctra modes are not ported.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::node::Node;
use std::fmt;

/// A parse failure with a 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at line {}, column {}",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for ParseError {}

/// `DSNLEXER::isSpace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t' | 0)
}

/// `DSNLEXER::isSep` without the bar.
fn is_sep(c: u8) -> bool {
    is_space(c) || c == b'(' || c == b')'
}

/// `DSNLEXER::isNumber`.
fn is_number(s: &[u8]) -> bool {
    let mut i = 0;
    let mut saw = false;
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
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
    if saw && i < s.len() && (s[i] == b'E' || s[i] == b'e') {
        i += 1;
        saw = false;
        if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
            i += 1;
        }
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            saw = true;
        }
    }
    saw && i == s.len()
}

/// How deeply lists may nest. KiCad's own files stay under 20 levels; the limit keeps a
/// hostile file from overflowing the stack.
pub const MAX_DEPTH: usize = 256;

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
    /// True while only blanks have been read since the start of the current line.
    line_blank: bool,
}

impl<'a> Lexer<'a> {
    fn error(&self, offset: usize, message: &str) -> ParseError {
        let offset = offset.min(self.src.len());
        let mut line = 1;
        let mut line_start = 0;
        for (i, &b) in self.src[..offset].iter().enumerate() {
            if b == b'\n' {
                line += 1;
                line_start = i + 1;
            }
        }
        let column = String::from_utf8_lossy(&self.src[line_start..offset])
            .chars()
            .count()
            + 1;
        ParseError {
            line,
            column,
            message: message.to_string(),
        }
    }

    /// Skips whitespace and `#` comment lines. A comment is a line whose first
    /// non-blank character is `#`.
    fn skip_blank(&mut self) {
        loop {
            while self.pos < self.src.len() && is_space(self.src[self.pos]) {
                if self.src[self.pos] == b'\n' {
                    self.line_blank = true;
                }
                self.pos += 1;
            }
            if self.pos < self.src.len() && self.src[self.pos] == b'#' && self.line_blank {
                while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            break;
        }
    }

    fn node(&mut self) -> Result<Node, ParseError> {
        self.skip_blank();
        let Some(&c) = self.src.get(self.pos) else {
            return Err(self.error(self.pos, "Unexpected end of input"));
        };
        self.line_blank = false;
        match c {
            b'(' => {
                if self.depth == MAX_DEPTH {
                    return Err(self.error(self.pos, "Lists are nested too deeply"));
                }
                self.depth += 1;
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_blank();
                    match self.src.get(self.pos) {
                        None => return Err(self.error(self.pos, "Unexpected end of input")),
                        Some(b')') => {
                            self.line_blank = false;
                            self.pos += 1;
                            self.depth -= 1;
                            return Ok(Node::List(items));
                        }
                        Some(_) => items.push(self.node()?),
                    }
                }
            }
            b')' => Err(self.error(self.pos, "Unexpected ')'")),
            b'"' => self.string(),
            _ => {
                let start = self.pos;
                while self.pos < self.src.len() && !is_sep(self.src[self.pos]) {
                    self.pos += 1;
                }
                let tok = &self.src[start..self.pos];
                let text = String::from_utf8_lossy(tok).into_owned();
                if is_number(tok) {
                    Ok(Node::Number(text))
                } else {
                    Ok(Node::Symbol(text))
                }
            }
        }
    }

    /// Quoted string with KiCad's escape sequences (`DSNLEXER::NextTok`, dsnlexer.cpp:640-740).
    fn string(&mut self) -> Result<Node, ParseError> {
        let open = self.pos;
        let src = self.src;
        let mut i = open + 1;
        let mut out: Vec<u8> = Vec::new();
        while i < src.len() {
            match src[i] {
                b'\\' => {
                    i += 1;
                    if i >= src.len() {
                        break;
                    }
                    let e = src[i];
                    i += 1;
                    match e {
                        b'"' | b'\\' => out.push(e),
                        b'a' => out.push(0x07),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'v' => out.push(0x0b),
                        b'x' => {
                            let mut n = 0;
                            while n < 2 && i + n < src.len() && src[i + n].is_ascii_hexdigit() {
                                n += 1;
                            }
                            if n > 0 {
                                let h = std::str::from_utf8(&src[i..i + n]).unwrap_or("0");
                                out.push(u8::from_str_radix(h, 16).unwrap_or(0));
                            } else {
                                out.push(b'x');
                            }
                            i += n;
                        }
                        _ => {
                            i -= 1;
                            let mut n = 0;
                            while n < 3 && i + n < src.len() && (b'0'..=b'7').contains(&src[i + n])
                            {
                                n += 1;
                            }
                            if n > 0 {
                                let o = std::str::from_utf8(&src[i..i + n]).unwrap_or("0");
                                // C++ casts to char, which truncates to the low 8 bits.
                                out.push(u32::from_str_radix(o, 8).unwrap_or(0) as u8);
                            } else {
                                out.push(b'\\');
                            }
                            i += n;
                        }
                    }
                }
                b'"' => {
                    self.pos = i + 1;
                    return match String::from_utf8(out) {
                        Ok(s) => Ok(Node::Str(s)),
                        Err(_) => Err(self.error(open, "String is not valid UTF-8")),
                    };
                }
                // DSNLEXER bounds a string by its line: the newline is consumed as a
                // character, then the line ends before the closing quote is found.
                b'\n' => break,
                b => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        Err(self.error(open, "Unterminated delimited string"))
    }
}

/// Parses one S-expression.
pub fn parse(src: &str) -> Result<Node, ParseError> {
    let mut lx = Lexer {
        src: src.as_bytes(),
        pos: 0,
        depth: 0,
        line_blank: true,
    };
    let node = lx.node()?;
    lx.skip_blank();
    if lx.pos < lx.src.len() {
        return Err(lx.error(lx.pos, "Unexpected text after the expression"));
    }
    Ok(node)
}
