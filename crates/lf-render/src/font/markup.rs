// Ported from KiCad: include/markup_parser.h, common/markup_parser.cpp @ 2608f6001b
// Deliberate differences: KiCad parses with a PEG grammar (PEGTL) and builds a parse tree; this is a hand-written recursive descent that accepts the same language and gives the same tree. Each markup start is tried once and remembered, as a packed parser would, so unbalanced input can't make it exponential. Markup nests at most 64 deep, past which it stays text. Nodes carry no source positions, and an input that isn't UTF-8 can't reach it because Rust strings are UTF-8.
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's text markup: `~{overbar}`, `_{subscript}`, `^{superscript}`, and the run-of-text
//! and URL nodes between them.
//!
//! The grammar (`MARKUP::grammar`):
//!
//! ```text
//! markup      = subscript / superscript / overbar
//! anyString   = ( !markup !url any )+
//! escapeSeq   = "{" identifier "}"
//! inBraces    = ( !markup ( escapeSeq / [^}] ) )+
//! url         = ( "http://" / "https://" ) [^ ]+
//! braces<C>   = C "{" until( "}", inBraces / subscript / superscript / overbar )
//! anything    = anyString / url / subscript / superscript / overbar
//! grammar     = until( eof, anything )
//! ```
//!
//! So a markup that never closes isn't markup: its `~{` stays in the text. Content inside
//! braces nests, and `{name}` inside braces is kept whole so that `~{a{b}c}` is one run.
//! A markup node with nothing inside (`~{}`) is dropped (`parse_tree::discard_empty`).

use std::collections::HashMap;
use std::rc::Rc;

/// `MARKUP::NODE`'s type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The tree's root: no text of its own.
    Root,
    /// `anyString` or `anyStringWithinBraces`.
    Text,
    Url,
    Subscript,
    Superscript,
    Overbar,
}

/// `MARKUP::NODE`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub kind: Kind,
    /// The run of text a `Text` or `Url` node holds; empty for the others.
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    /// `NODE::is_root`.
    pub fn is_root(&self) -> bool {
        self.kind == Kind::Root
    }

    /// `NODE::has_content`: the nodes whose text was stored.
    pub fn has_content(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Url)
    }
}

/// How deep markup may nest before the rest is left as text. KiCad has no limit; this keeps
/// a hostile string from using up the stack.
const MAX_NESTING: usize = 64;

/// What `markup_at` finds: the node (none when it was empty and dropped) and where it ends.
struct Matched {
    node: Option<Node>,
    end: usize,
}

struct Parser<'a> {
    s: &'a [char],
    depth: usize,
    memo: HashMap<usize, Option<Rc<Matched>>>,
}

/// `MARKUP_PARSER::Parse`.
pub(crate) fn parse(source: &str) -> Node {
    let chars: Vec<char> = source.chars().collect();
    let mut p = Parser {
        s: &chars,
        depth: 0,
        memo: HashMap::new(),
    };
    let mut root = Node {
        kind: Kind::Root,
        text: String::new(),
        children: Vec::new(),
    };
    let mut pos = 0;
    while pos < chars.len() {
        // anyString
        let mut j = pos;
        while j < chars.len() && p.markup_at(j).is_none() && p.url_at(j).is_none() {
            j += 1;
        }
        if j > pos {
            root.children.push(text_node(Kind::Text, &chars[pos..j]));
            pos = j;
        } else if let Some(end) = p.url_at(pos) {
            root.children.push(text_node(Kind::Url, &chars[pos..end]));
            pos = end;
        } else if let Some(m) = p.markup_at(pos) {
            if let Some(node) = &m.node {
                root.children.push(node.clone());
            }
            pos = m.end;
        } else {
            // Unreachable: a position that starts neither markup nor a URL is text. Step
            // over it rather than loop.
            pos += 1;
        }
    }
    root
}

fn text_node(kind: Kind, chars: &[char]) -> Node {
    Node {
        kind,
        text: chars.iter().collect(),
        children: Vec::new(),
    }
}

impl Parser<'_> {
    /// `url` at `pos`: the end of the match.
    fn url_at(&self, pos: usize) -> Option<usize> {
        if self.s.get(pos) != Some(&'h') {
            return None;
        }
        let rest = &self.s[pos..];
        let prefix = ["http://", "https://"]
            .iter()
            .find(|p| rest.len() >= p.len() && p.chars().zip(rest).all(|(a, b)| a == *b))?
            .len();
        let mut end = pos + prefix;
        while self.s.get(end).is_some_and(|&c| c != ' ') {
            end += 1;
        }
        (end > pos + prefix).then_some(end)
    }

    /// `{identifier}` at `pos`: its length.
    fn escape_sequence_at(&self, pos: usize) -> Option<usize> {
        if self.s.get(pos) != Some(&'{') {
            return None;
        }
        let first = *self.s.get(pos + 1)?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
        let mut i = pos + 2;
        while self
            .s
            .get(i)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            i += 1;
        }
        (self.s.get(i) == Some(&'}')).then_some(i + 1 - pos)
    }

    /// `markup` at `pos`, remembered.
    fn markup_at(&mut self, pos: usize) -> Option<Rc<Matched>> {
        let kind = match self.s.get(pos)? {
            '^' => Kind::Superscript,
            '_' => Kind::Subscript,
            '~' => Kind::Overbar,
            _ => return None,
        };
        if self.s.get(pos + 1) != Some(&'{') {
            return None;
        }
        if let Some(m) = self.memo.get(&pos) {
            return m.clone();
        }
        if self.depth >= MAX_NESTING {
            return None;
        }
        self.depth += 1;
        let m = self.braces(pos, kind).map(Rc::new);
        self.depth -= 1;
        self.memo.insert(pos, m.clone());
        m
    }

    /// `braces<C>`: the control character, `{`, then until `}` any of `anyStringWithinBraces`
    /// or a nested markup.
    fn braces(&mut self, pos: usize, kind: Kind) -> Option<Matched> {
        let mut i = pos + 2;
        let mut children = Vec::new();
        loop {
            let c = *self.s.get(i)?;
            if c == '}' {
                i += 1;
                break;
            }
            // anyStringWithinBraces
            let mut j = i;
            while let Some(&c) = self.s.get(j) {
                if self.markup_at(j).is_some() {
                    break;
                }
                if let Some(len) = self.escape_sequence_at(j) {
                    j += len;
                } else if c != '}' {
                    j += 1;
                } else {
                    break;
                }
            }
            if j > i {
                children.push(text_node(Kind::Text, &self.s[i..j]));
                i = j;
                continue;
            }
            // Otherwise a nested markup starts here.
            let nested = self.markup_at(i)?;
            if let Some(node) = &nested.node {
                children.push(node.clone());
            }
            i = nested.end;
        }
        let node = (!children.is_empty()).then_some(Node {
            kind,
            text: String::new(),
            children,
        });
        Some(Matched { node, end: i })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(n: &Node) -> Vec<(Kind, String)> {
        n.children
            .iter()
            .map(|c| (c.kind, c.text.clone()))
            .collect()
    }

    #[test]
    fn plain_text_is_one_run() {
        let n = parse("hello world");
        assert_eq!(kinds(&n), vec![(Kind::Text, "hello world".into())]);
    }

    #[test]
    fn overbar_sub_and_super() {
        let n = parse("a~{b}_{c}^{d}");
        let k: Vec<Kind> = n.children.iter().map(|c| c.kind).collect();
        assert_eq!(
            k,
            vec![
                Kind::Text,
                Kind::Overbar,
                Kind::Subscript,
                Kind::Superscript
            ]
        );
        assert_eq!(n.children[1].children[0].text, "b");
    }

    #[test]
    fn unbalanced_markup_stays_text() {
        let n = parse("~{abc");
        assert_eq!(kinds(&n), vec![(Kind::Text, "~{abc".into())]);
        let n = parse("a_{b ~{c}");
        // The outer never closes, the inner does.
        assert_eq!(n.children[0].text, "a_{b ");
        assert_eq!(n.children[1].kind, Kind::Overbar);
    }

    #[test]
    fn empty_markup_is_dropped() {
        let n = parse("a~{}b");
        assert_eq!(
            kinds(&n),
            vec![(Kind::Text, "a".into()), (Kind::Text, "b".into())]
        );
    }

    #[test]
    fn nesting_and_escape_sequences() {
        let n = parse("~{a_{b}c}");
        let over = &n.children[0];
        assert_eq!(over.kind, Kind::Overbar);
        assert_eq!(over.children.len(), 3);
        assert_eq!(over.children[1].kind, Kind::Subscript);
        let n = parse("~{a{b}c}");
        assert_eq!(n.children[0].children.len(), 1);
        assert_eq!(n.children[0].children[0].text, "a{b}c");
    }

    #[test]
    fn urls_are_their_own_node() {
        let n = parse("see https://x.org/~{a} now");
        let k: Vec<Kind> = n.children.iter().map(|c| c.kind).collect();
        assert_eq!(k, vec![Kind::Text, Kind::Url, Kind::Text]);
        assert_eq!(n.children[1].text, "https://x.org/~{a}");
    }

    #[test]
    fn deep_unbalanced_nesting_is_not_exponential() {
        let s = "~{".repeat(300);
        let n = parse(&s);
        assert_eq!(n.children.len(), 1);
    }
}
