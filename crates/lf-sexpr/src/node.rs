// Ported from KiCad: common/dsnlexer.cpp @ 2608f6001b
// Deliberate differences: KiCad streams tokens to a hand-written parser per file type; this is a generic node tree.
// SPDX-License-Identifier: GPL-3.0-or-later

/// One node of an S-expression tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    List(Vec<Node>),
    Symbol(String),
    /// A number, keeping the original text exactly.
    Number(String),
    /// A quoted string, holding the unescaped value.
    Str(String),
}

impl Node {
    /// The first child's text when this is a list that starts with a symbol.
    pub fn head(&self) -> Option<&str> {
        match self {
            Node::List(items) => match items.first() {
                Some(Node::Symbol(s)) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }

    /// The children after the head symbol; the whole list when it has no head symbol.
    /// Atoms have no children.
    pub fn children(&self) -> &[Node] {
        match self {
            Node::List(items) => {
                if self.head().is_some() {
                    &items[1..]
                } else {
                    items
                }
            }
            _ => &[],
        }
    }
}
