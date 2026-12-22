// Ported from KiCad: common/richio.cpp @ 2608f6001b
// Deliberate differences: KiCad chooses quoting at each Print call site; here every Str is quoted with OUTPUTFORMATTER::Quotes and every Symbol and Number is written bare.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::node::Node;

/// KiCad's pre-prettify output: single spaces between items, strings quoted by `OUTPUTFORMATTER::Quotes`.
pub fn write_compact(node: &Node) -> String {
    let mut out = String::new();
    write_node(node, &mut out);
    out
}

/// [`write_compact`] onto the end of `out`.
pub(crate) fn write_compact_to(node: &Node, out: &mut String) {
    write_node(node, out);
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::List(items) => {
            out.push('(');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                write_node(item, out);
            }
            out.push(')');
        }
        Node::Symbol(s) | Node::Number(s) => out.push_str(s),
        Node::Str(s) => quote(s, out),
    }
}

/// `OUTPUTFORMATTER::Quotes`: escapes newline, carriage return, backslash and double quote.
fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
}
