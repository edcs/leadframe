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

#[test]
fn deep_nesting_is_a_parse_error_not_a_crash() {
    // Run on a small stack, like a tokio blocking thread, so unbounded recursion would abort.
    let handle = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let deep = "(a ".repeat(20_000) + &")".repeat(20_000);
            parse(&deep)
        })
        .unwrap();
    let err = handle.join().unwrap().unwrap_err();
    assert!(err.message.contains("nested too deeply"), "{err}");
    assert_eq!(err.line, 1);
}

#[test]
fn nesting_up_to_the_limit_parses() {
    let ok = "(a ".repeat(256) + &")".repeat(256);
    assert!(parse(&ok).is_ok());
    let over = "(a ".repeat(257) + &")".repeat(257);
    assert!(parse(&over).is_err());
}

#[test]
fn a_raw_newline_inside_a_string_is_unterminated() {
    // dsnlexer.cpp:737: a string cannot span lines.
    let err = parse("(a \"x\ny\")").unwrap_err();
    assert!(
        err.message.contains("Unterminated delimited string"),
        "{err}"
    );
    assert!(parse("(a \"x\\\ny\")").is_err());
    // A carriage return stays inside the string.
    let node = parse("(a \"x\ry\")").unwrap();
    assert_eq!(node.children()[0], Node::Str("x\ry".into()));
}

#[test]
fn many_hash_tokens_on_one_line_parse_in_linear_time() {
    let src = format!("(a{})", " #x".repeat(200_000));
    let start = std::time::Instant::now();
    let node = parse(&src).unwrap();
    assert_eq!(node.children().len(), 200_000);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "parse took {:?}",
        start.elapsed()
    );
}

#[test]
fn a_hash_starts_a_comment_only_at_the_start_of_a_line() {
    let node = parse("(a #x\n  # comment (\n  #y\n b)").unwrap();
    assert_eq!(write_compact(&node), "(a #x b)");
}

#[test]
fn an_escape_that_is_not_utf8_is_an_error() {
    let err = parse(r#"(a "\xff")"#).unwrap_err();
    assert!(err.message.contains("String is not valid UTF-8"), "{err}");
}

#[test]
fn octal_escapes_truncate_to_a_byte() {
    // `(char) strtoul( "777", nullptr, 8 )` keeps the low 8 bits: 0xFF.
    let err = parse(r#"(a "\777")"#).unwrap_err();
    assert!(err.message.contains("String is not valid UTF-8"), "{err}");
    let node = parse(r#"(a "\101")"#).unwrap();
    assert_eq!(node.children()[0], Node::Str("A".into()));
}

#[test]
fn a_goofed_hex_escape_reads_as_x() {
    let node = parse(r#"(a "\xg")"#).unwrap();
    assert_eq!(node.children()[0], Node::Str("xg".into()));
}

#[test]
fn a_nul_byte_separates_tokens() {
    let node = parse("(a\0b)").unwrap();
    assert_eq!(node.children(), &[Node::Symbol("b".into())],);
    assert_eq!(node.head(), Some("a"));
}
