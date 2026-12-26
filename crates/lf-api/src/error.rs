// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The errors every command can return.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Why a command was refused. A refused command changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// `expected_revision` isn't the board's revision; `current_revision` says what it is.
    RevisionMismatch,
    /// No board, item, reference or file matches.
    NotFound,
    /// The reference designator names more than one footprint; use its UUID.
    AmbiguousRef,
    /// No `board` was given and more than one board is open.
    AmbiguousBoard,
    /// A command in a batch failed; `failed_index` says which, and nothing was applied.
    BatchFailed,
    /// The file changed on disk since it was opened or last saved; `save` with `force` writes
    /// over it.
    SaveConflict,
    /// Saving would lose data from this board, so it is refused, with or without `force`.
    LossySave,
    /// Reading or writing a file failed.
    Io,
    /// The command, or what it asks of this item, isn't supported yet.
    Unsupported,
    /// An argument is out of range or of the wrong kind: a coordinate that isn't finite or is
    /// off the board's range, an item that isn't a footprint, a path outside the workspace.
    InvalidArgument,
    /// `undo` with nothing to undo.
    NothingToUndo,
    /// `redo` with nothing to redo.
    NothingToRedo,
    /// The server's state is inconsistent; this is a bug, and the board is unchanged.
    Internal,
}

impl ErrorCode {
    /// The code as it appears in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::RevisionMismatch => "revision_mismatch",
            ErrorCode::NotFound => "not_found",
            ErrorCode::AmbiguousRef => "ambiguous_ref",
            ErrorCode::AmbiguousBoard => "ambiguous_board",
            ErrorCode::BatchFailed => "batch_failed",
            ErrorCode::SaveConflict => "save_conflict",
            ErrorCode::LossySave => "lossy_save",
            ErrorCode::Io => "io",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::InvalidArgument => "invalid_argument",
            ErrorCode::NothingToUndo => "nothing_to_undo",
            ErrorCode::NothingToRedo => "nothing_to_redo",
            ErrorCode::Internal => "internal",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A refused command: the code to act on, a message for people, and the context some codes
/// carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    /// The board's revision, with `revision_mismatch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<u64>,
    /// The index of the failed command in the batch, with `batch_failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_index: Option<usize>,
    /// The file the error is about, as a path in the workspace: with `save_conflict`, the first
    /// file that changed on disk (see `files`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Every file the error is about, as paths in the workspace: with `save_conflict`, each
    /// file `save` would write that changed on disk (the board first). `file` is the first.
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub files: Box<[String]>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> ApiError {
        ApiError {
            code,
            message: message.into(),
            current_revision: None,
            failed_index: None,
            file: None,
            files: Box::default(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::NotFound, message)
    }

    pub fn invalid(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::InvalidArgument, message)
    }

    pub fn unsupported(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Unsupported, message)
    }

    pub fn internal(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Internal, message)
    }

    pub fn io(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Io, message)
    }

    pub fn revision_mismatch(expected: u64, current: u64) -> ApiError {
        ApiError {
            current_revision: Some(current),
            ..ApiError::new(
                ErrorCode::RevisionMismatch,
                format!("expected revision {expected}, but the board is at revision {current}"),
            )
        }
    }

    /// The error of command `index` in a batch, wrapped as `batch_failed`.
    pub fn in_batch(self, index: usize) -> ApiError {
        ApiError {
            failed_index: Some(index),
            ..ApiError::new(
                ErrorCode::BatchFailed,
                format!(
                    "command {index} failed ({}): {}; nothing was applied",
                    self.code, self.message
                ),
            )
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}
