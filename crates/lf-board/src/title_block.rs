// Ported from KiCad: common/title_block.cpp, include/title_block.h @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

/// `TITLE_BLOCK`: the text boxes of the drawing sheet. Nine comment lines, numbered from 1 in
/// the file and from 0 here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TitleBlock {
    pub title: String,
    pub date: String,
    pub revision: String,
    pub company: String,
    pub comments: [String; 9],
}

impl TitleBlock {
    /// True when every text is empty: `TITLE_BLOCK::Format` then writes nothing.
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.date.is_empty()
            && self.revision.is_empty()
            && self.company.is_empty()
            && self.comments.iter().all(|c| c.is_empty())
    }
}
