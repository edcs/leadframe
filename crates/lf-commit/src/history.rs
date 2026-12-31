// Ported from KiCad: common/commit.cpp, pcbnew/board_commit.cpp (Push, its orphaned generators, Revert), pcbnew/pcb_edit_frame.cpp (OnModify's RefreshGeneratedTables), pcbnew/api/headless_pcb_context.cpp (SetContentModified) @ 97647cd
// Deliberate differences: KiCad keeps undo and redo lists of PICKED_ITEMS_LIST per frame; this History keeps whole commits, shared by every client of one board, and counts a revision for each step. KiCad rebuilds generated tables after a commit, an undo or a redo outside the undo list; here the rebuilt tables join the commit, so its undo restores them, every client is sent them with the rest of the step, and a redo still finds the board its commit expects. The drill symbols a rebuild assigns into the board's profile are board settings, which no commit holds, as in KiCad. `BOARD_COMMIT::Push` spreads nets and adds the items whose net changed to the commit itself; here the caller does it in `commit_with`, and what it gives joins the commit.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::{Board, ItemId};

use crate::commit::{Change, Commit, CommitError, apply, restore};

/// `RefreshGeneratedTables` after a step, as the changes it made.
fn refresh_tables(board: &mut Board) -> Vec<Change> {
    board
        .refresh_generated_tables_reporting()
        .into_iter()
        .map(|(id, before)| Change {
            id,
            after: board.item(&id).cloned(),
            before: Some(before),
        })
        .collect()
}

/// Folds tables rebuilt after `changes` were applied into them: a table the step changed ends
/// in its rebuilt state, and any other rebuilt table is a change of its own.
fn fold_after(changes: &mut Vec<Change>, rebuilt: Vec<Change>) {
    for extra in rebuilt {
        match changes.iter_mut().find(|c| c.id == extra.id) {
            Some(change) => change.after = extra.after,
            None => changes.push(extra),
        }
    }
}

/// `BOARD_COMMIT::Push`'s orphaned generators: once `commit` is applied to the board, every
/// generator that `RequiresMembers` (a tuning pattern or a microvia stack) and has none goes
/// too, whatever the commit did, so a board read with an empty one loses it on its next commit. The
/// removals join the commit, so one undo takes back both. To record where each removed
/// generator sat before the commit, the board is put back, the removals are folded in and
/// the whole commit is applied again; that happens only when some generator is left empty.
fn drop_orphaned_generators(board: &mut Board, commit: Commit) -> Result<Commit, CommitError> {
    let orphans = Commit::orphaned_generators(board);
    if orphans.is_empty() {
        return Ok(commit);
    }
    let removals = Commit::removal_changes(board, &orphans)?;
    restore(board, &commit.inverse())?;
    let mut commit = commit;
    fold_after(&mut commit.changes, removals);
    // A generator the commit added and that goes again is no change at all.
    commit
        .changes
        .retain(|c| c.before.is_some() || c.after.is_some());
    let commit = commit.with_places(board);
    apply(board, &commit)?;
    Ok(commit)
}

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
        self.commit_with(board, commit, |_, _| Vec::new())
    }

    /// `commit`, then `after` on the board with the changed items' IDs. What it gives joins the
    /// commit, so one undo takes back both: an item the commit changed keeps one change, from
    /// its first state to its last. `after` isn't called when the commit is refused.
    pub fn commit_with(
        &mut self,
        board: &mut Board,
        commit: Commit,
        after: impl FnOnce(&mut Board, &[ItemId]) -> Vec<Change>,
    ) -> Result<(), CommitError> {
        if commit.is_empty() {
            return Ok(());
        }
        apply(board, &commit)?;
        let mut commit = drop_orphaned_generators(board, commit)?;
        let ids: Vec<ItemId> = commit.changes.iter().map(|c| c.id).collect();
        // `BOARD_COMMIT::Push` spreads nets before the frame's `OnModify`.
        fold_after(&mut commit.changes, after(board, &ids));
        // `OnModify`: a generated table reports the board, so any edit may have made it wrong.
        fold_after(&mut commit.changes, refresh_tables(board));
        self.push(commit);
        Ok(())
    }

    /// Reverts the latest commit and gives the inverse commit that was applied, with the
    /// generated tables rebuilt after it. `None` when there is nothing to undo, or when the
    /// board no longer matches the commit (something changed it outside the history): then the
    /// board and the history are left as they were.
    pub fn undo(&mut self, board: &mut Board) -> Option<Commit> {
        let mut commit = self.undo.pop()?;
        let mut inverse = commit.inverse();
        if restore(board, &inverse).is_err() {
            self.undo.push(commit);
            return None;
        }
        // `BOARD_COMMIT::Revert`. A table the commit changed now starts its redo from its
        // rebuilt state; one it didn't is left for the redo's own refresh.
        let rebuilt = refresh_tables(board);
        for extra in &rebuilt {
            if let Some(change) = commit.changes.iter_mut().find(|c| c.id == extra.id) {
                change.before = extra.after.clone();
            }
        }
        fold_after(&mut inverse.changes, rebuilt);
        self.redo.push(commit);
        self.revision += 1;
        Some(inverse)
    }

    /// Applies the latest undone commit again; it then becomes [`History::latest`]. Gives
    /// true when a commit was redone, and false when there is nothing to redo or the board no
    /// longer matches the commit: then nothing changes.
    pub fn redo(&mut self, board: &mut Board) -> bool {
        let Some(mut commit) = self.redo.pop() else {
            return false;
        };
        if apply(board, &commit).is_err() {
            self.redo.push(commit);
            return false;
        }
        fold_after(&mut commit.changes, refresh_tables(board));
        self.undo.push(commit);
        self.revision += 1;
        true
    }

    /// `RefreshGeneratedTables` again after a commit or a redo, once the caller has given the
    /// board what the step's setup changes outside the commit (the project's net classes, which
    /// a drill chart reads through a via with no drill of its own). What it rebuilds joins the
    /// latest commit, as the step's own refresh does, and is returned for the caller to report.
    pub fn refresh_latest(&mut self, board: &mut Board) -> Vec<Change> {
        let rebuilt = refresh_tables(board);
        if let Some(commit) = self.undo.last_mut() {
            fold_after(&mut commit.changes, rebuilt.clone());
        }
        rebuilt
    }

    /// [`History::refresh_latest`] after an undo: what it rebuilds joins `inverse`, the commit
    /// the undo gave, and a table the undone commit changed starts its redo from it, as the
    /// undo's own refresh does.
    pub fn refresh_undone(&mut self, board: &mut Board, inverse: &mut Commit) -> Vec<Change> {
        let rebuilt = refresh_tables(board);
        if let Some(commit) = self.redo.last_mut() {
            for extra in &rebuilt {
                if let Some(change) = commit.changes.iter_mut().find(|c| c.id == extra.id) {
                    change.before = extra.after.clone();
                }
            }
        }
        fold_after(&mut inverse.changes, rebuilt.clone());
        rebuilt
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
