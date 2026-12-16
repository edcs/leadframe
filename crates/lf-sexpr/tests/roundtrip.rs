// Ported from KiCad: common/dsnlexer.cpp, common/richio.cpp @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_sexpr::{Node, parse, write_compact};

#[test]
fn quoted_string_escapes_roundtrip() {
    let src = r#"(net 3 "a\"b\\c\nd é")"#;
    let node = parse(src).unwrap();
    assert_eq!(node.head(), Some("net"));
    assert_eq!(
        node.children(),
        &[Node::Number("3".into()), Node::Str("a\"b\\c\nd é".into())]
    );
    assert_eq!(write_compact(&node), src);
}

#[test]
fn numbers_keep_text() {
    let node = parse("(at 1.50 -0 90)").unwrap();
    assert_eq!(
        node.children(),
        &[
            Node::Number("1.50".into()),
            Node::Number("-0".into()),
            Node::Number("90".into())
        ]
    );
    assert_eq!(write_compact(&node), "(at 1.50 -0 90)");
}

#[test]
fn parse_error_reports_position() {
    let err = parse("(a (b)").unwrap_err();
    assert_eq!((err.line, err.column), (1, 7));
}

#[test]
fn symbols_numbers_and_comments() {
    let node = parse("# header\n(a 1e-3 .5 +2 1. x1 \"q\"\n  (b))").unwrap();
    assert_eq!(write_compact(&node), "(a 1e-3 .5 +2 1. x1 \"q\" (b))");
    assert_eq!(node.children()[3], Node::Number("1.".into()));
    assert_eq!(node.children()[4], Node::Symbol("x1".into()));
}

#[test]
fn lexer_escapes() {
    let node = parse(r#"(s "\t\x41\101\q" "\r")"#).unwrap();
    assert_eq!(node.children()[0], Node::Str("\tAA\\q".into()));
    assert_eq!(write_compact(&node), "(s \"\tAA\\\\q\" \"\\r\")");
}

#[test]
fn unterminated_string_and_trailing_text() {
    assert!(parse("(a \"b)").is_err());
    assert!(parse("(a) b").is_err());
    assert!(parse(")").is_err());
}
