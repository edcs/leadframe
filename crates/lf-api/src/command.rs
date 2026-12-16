// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of interface v0.
//!
//! Each variant's doc comment is the description agents see for it (it becomes the MCP tool
//! description), so it says what the command does, its units and its errors.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One command of the public interface, tagged by `command`.
/// The most commands a `batch` may hold.
pub const MAX_BATCH_STEPS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Open a `.kicad_pcb` board file inside the workspace directory and return its handle
    /// (`board`), revision and whether it can be saved without loss. `path` is relative to the
    /// workspace directory. The sibling `.kicad_pro` is read if there is one, and never
    /// written. Opening a board that is already open returns it as it is. Errors: `not_found`
    /// (no such file), `invalid_argument` (not a `.kicad_pcb`, or outside the workspace), `io`
    /// (the file can't be read or parsed).
    OpenBoard {
        /// The board file, relative to the workspace directory.
        path: String,
    },
    /// List the open boards with their handles, revisions and unsaved state.
    ListOpen,
    /// Summarise the board: its layers, the bounding box of its board outline (Edge.Cuts) in
    /// millimetres, item counts by type, the number of nets, the revision, and the auxiliary
    /// and grid origins in millimetres. Coordinates are absolute, from the page's top-left
    /// corner with Y pointing down.
    BoardSummary,
    /// List the board's footprints: UUID, reference, value, library ID, position (mm),
    /// rotation (degrees, counter-clockwise), side and bounding box (mm). `filter` keeps the
    /// footprints whose reference, value or library ID contains it, ignoring case.
    ListFootprints {
        /// Case-insensitive text to look for in the reference, value or library ID.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// Describe one item in full: its kind, its owner if it has one, and its KiCad
    /// S-expression, in which every item carries its id as `(uuid ...)`, as in change sets,
    /// even where the file gave it none. A footprint also gets its fields and its pads with their board positions
    /// (mm); a pad gets its position, rotation, size and net. `id` is the item's UUID, or a
    /// footprint's reference designator when only one footprint has it. Errors: `not_found`,
    /// `ambiguous_ref`.
    GetItem {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
    },
    /// Move a footprint so that its anchor is at (`x`, `y`): absolute board coordinates in
    /// millimetres, from the page's top-left corner with Y pointing down. Not a delta. Its pads
    /// and other children move with it. Returns the new revision and the changed items.
    /// Errors: `not_found`, `ambiguous_ref`, `invalid_argument` (not a footprint, or a
    /// coordinate that isn't finite or lies beyond ±2147.483647 mm), `unsupported` (the
    /// footprint holds a part that can't move yet), `revision_mismatch`.
    MoveFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The anchor's X in millimetres.
        x: f64,
        /// The anchor's Y in millimetres, pointing down.
        y: f64,
    },
    /// Turn a footprint about its anchor to the absolute orientation `angle`, in degrees,
    /// counter-clockwise as KiCad shows it. Not a delta. The stored angle is folded into
    /// (-180, 180]. Returns the new revision and the changed items. Errors: as
    /// `move_footprint`.
    RotateFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The orientation in degrees, counter-clockwise.
        angle: f64,
    },
    /// Apply `move_footprint` and `rotate_footprint` commands as one change: one new revision
    /// and one undo step. Each command sees the effect of the ones before it. If any command
    /// fails, none is applied and the error is `batch_failed`, with `failed_index` naming the
    /// command and the message giving its own error. Other commands can't go in a batch. A
    /// batch holds at most 1000 commands; a longer one is `invalid_argument`.
    Batch {
        /// The commands, applied in order: `move_footprint` and `rotate_footprint` only, at
        /// most 1000 of them.
        #[schemars(with = "Vec<BatchStep>")]
        commands: Vec<Command>,
        /// The revision the batch expects the board to be at; on the wire it is the
        /// envelope's `expected_revision`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    /// Undo the latest change to the board, whoever made it: the history is shared by every
    /// agent and browser. Returns the new revision (undo counts as a change) and the changed
    /// items. Errors: `nothing_to_undo`, `revision_mismatch`.
    Undo,
    /// Redo the latest undone change. Returns the new revision and the changed items. Errors:
    /// `nothing_to_redo`, `revision_mismatch`.
    Redo,
    /// Write the board to its file. Only the `.kicad_pcb` is written; the project file is not.
    /// Errors: `save_conflict` when the file changed on disk since it was opened or saved
    /// (`force: true` writes over it), `lossy_save` when this board can't be written without
    /// losing data (`force` doesn't override that), `io`.
    Save {
        /// Write over a file that changed on disk.
        #[serde(default)]
        force: bool,
    },
    /// Draw the board as a PNG picture, so you can see what you are editing.
    ///
    /// Returns `png` (the image, base64), `width` and `height` in pixels, `center`, `width_mm`
    /// and `height_mm` of the view drawn (millimetres, in the same sheet coordinates every
    /// other command uses: origin at the top-left, Y pointing down), the `layers` shown and the
    /// board's `revision`.
    ///
    /// With no arguments it draws the whole board, fitted to the Edge.Cuts outline (to
    /// everything drawn when there is none), with the layers the board shows by default on
    /// KiCad's dark background. `px` is the length of the picture's longer side, 1024 by
    /// default: the width for a wide board, the height for a tall one. The other side follows
    /// the board's shape, and is never under a quarter of `px`.
    ///
    /// To zoom in, give `center` and `width_mm`: the picture then shows that many millimetres
    /// across. Either can be left out alone: `center` then stays on the board's middle and
    /// `width_mm` on the board's width. `center` may be up to 2000 mm from the origin on each
    /// axis, and `width_mm` up to 2000.
    ///
    /// The default view fits Edge.Cuts, so items that hang past the outline can be clipped.
    /// Give a larger `width_mm` and a `center` to see them.
    ///
    /// Rendering is slow compared with other commands: the first one starts the renderer, and
    /// a large board takes a few seconds. It doesn't block other commands. It shows the board
    /// as it is now, including unsaved edits.
    ///
    /// Errors: `invalid_argument` (`px` 0 or over 4096, a `width_mm` that is not above 0 and at
    /// most 2000, a `center` out of range, or a layer the board doesn't have, which the message
    /// names), `revision_mismatch`, `unsupported` when the server has no graphics adapter, not
    /// even a software one.
    RenderPng {
        /// The board point at the middle of the picture, as `[x, y]` in millimetres. Left out,
        /// the middle of the board.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<(f64, f64)>,
        /// How many millimetres the picture's width covers, up to 2000. Left out, the whole board
        /// fits.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_mm: Option<f64>,
        /// The layers to draw, by name (such as `F.Cu` or `Edge.Cuts`); the layers the board
        /// shows by default when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<Vec<String>>,
        /// The length in pixels of the picture's longer side, 1 to 4096. Default 1024.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        px: Option<u32>,
    },
}

impl Command {
    /// The command's name, as its `command` tag gives it.
    pub fn name(&self) -> &'static str {
        match self {
            Command::OpenBoard { .. } => "open_board",
            Command::ListOpen => "list_open",
            Command::BoardSummary => "board_summary",
            Command::ListFootprints { .. } => "list_footprints",
            Command::GetItem { .. } => "get_item",
            Command::MoveFootprint { .. } => "move_footprint",
            Command::RotateFootprint { .. } => "rotate_footprint",
            Command::Batch { .. } => "batch",
            Command::Undo => "undo",
            Command::Redo => "redo",
            Command::Save { .. } => "save",
            Command::RenderPng { .. } => "render_png",
        }
    }
}

// The schema of a batch's commands. `Command::Batch` holds `Command`s, and the dispatcher
// refuses any kind but these two with `batch_failed`.
/// A command that can go in a batch: `move_footprint` or `rotate_footprint`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum BatchStep {
    /// As the `move_footprint` command: the anchor to (`x`, `y`) in millimetres.
    MoveFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The anchor's X in millimetres.
        x: f64,
        /// The anchor's Y in millimetres, pointing down.
        y: f64,
    },
    /// As the `rotate_footprint` command: the orientation to `angle` degrees.
    RotateFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The orientation in degrees, counter-clockwise.
        angle: f64,
    },
}

/// A command with what every command may carry: the board it goes to and the revision it
/// expects. On the wire the command's fields sit beside these, as in
/// `{"board": "main.kicad_pcb", "expected_revision": 4, "command": "move_footprint", "id": "U3", "x": 10, "y": 20}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Envelope {
    /// The board's handle, as `open_board` or `list_open` gives it. Left out, the command goes
    /// to the only open board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// The revision the board must be at, or the command is refused with
    /// `revision_mismatch` and changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    #[serde(flatten)]
    pub command: Command,
}

impl Envelope {
    /// The command, for the only open board, at any revision.
    pub fn new(command: Command) -> Envelope {
        Envelope {
            board: None,
            expected_revision: None,
            command,
        }
    }

    /// The same envelope, for the board with this handle.
    pub fn on_board(mut self, board: impl Into<String>) -> Envelope {
        self.board = Some(board.into());
        self
    }

    /// The same envelope, expecting this revision.
    pub fn at_revision(mut self, revision: u64) -> Envelope {
        self.expected_revision = Some(revision);
        self
    }
}
