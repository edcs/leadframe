// Ported from KiCad: common/commit.cpp, pcbnew/board_commit.cpp @ 2608f6001b
// Deliberate differences: KiCad keeps undo and redo lists of PICKED_ITEMS_LIST per frame; this History keeps whole commits, shared by every client of one board, and counts a revision for each step.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::Board;

use crate::commit::{Commit, CommitError, apply};

/// The commits applied to a board, with undo and redo.
#[derive(Debug, Clone, Default)]
pub struct History {
    undo: Vec<Commit>,
    redo: Vec<Commit>,
    revision: u64,
}

impl History {
    /// An empty history whose revision starts at `revision`, for a board that replaces one
    /// whose clients already hold revisions up to it.
    pub fn starting_at(revision: u64) -> History {
        History {
            revision,
            ..History::default()
        }
    }

    /// Records a commit that was already applied to the board. Clears redo.
    pub fn push(&mut self, commit: Commit) {
        self.undo.push(commit);
        self.redo.clear();
        self.revision += 1;
    }

    /// Applies the commit to the board and records it. On an error nothing changes.
    pub fn commit(&mut self, board: &mut Board, commit: Commit) -> Result<(), CommitError> {
        if commit.changes.is_empty() {
            return Ok(());
        }
        apply(board, &commit)?;
        self.push(commit);
        Ok(())
    }

    /// Reverts the latest commit and gives the inverse commit that was applied. `None` when
    /// there is nothing to undo, or when the board no longer matches the commit (something
    /// changed it outside the history): then the board and the history are left as they were.
    pub fn undo(&mut self, board: &mut Board) -> Option<Commit> {
        let commit = self.undo.pop()?;
        let inverse = commit.inverse();
        if apply(board, &inverse).is_err() {
            self.undo.push(commit);
            return None;
        }
        self.redo.push(commit);
        self.revision += 1;
        Some(inverse)
    }

    /// Applies the latest undone commit again; it then becomes [`History::latest`]. Gives
    /// true when a commit was redone, and false when there is nothing to redo or the board no
    /// longer matches the commit: then nothing changes.
    pub fn redo(&mut self, board: &mut Board) -> bool {
        let Some(commit) = self.redo.pop() else {
            return false;
        };
        if apply(board, &commit).is_err() {
            self.redo.push(commit);
            return false;
        }
        self.undo.push(commit);
        self.revision += 1;
        true
    }

    /// The commit applied last, which after a redo is the one that was redone, whose changes
    /// are the ones to report.
    pub fn latest(&self) -> Option<&Commit> {
        self.undo.last()
    }

    /// Rises by one on every push, undo and redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
