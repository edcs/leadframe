//! Commits and undo history over the board model.
//!
//! A [`Commit`] is a set of [`Change`]s, one per arena item, that [`apply`] puts on a
//! [`lf_board::Board`] all or nothing. A [`History`] keeps the commits that were applied so
//! they can be undone and redone, and counts a revision for each step.

pub mod commit;
pub mod history;

pub use commit::{Change, Commit, CommitError, Origin, apply, revert};
pub use history::History;
