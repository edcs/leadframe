//! The public command interface, version 0: typed commands and results, their JSON Schemas,
//! and the dispatcher that runs them against open boards.
//!
//! Every client, agent or browser, sends the same [`Command`]s, wrapped in an [`Envelope`]
//! that names the board and the revision the client expects. A [`Workspace`] holds the open
//! [`Document`]s and runs each envelope as one atomic step. Commands that change a board also
//! give a [`ChangeSet`] for every other client of that board.
//!
//! Units are millimetres and degrees, in absolute board coordinates: the origin is the page's
//! top-left corner, Y points down, and angles turn counter-clockwise as KiCad shows them.

pub mod actions;
pub mod clipboard;
pub mod command;
pub mod describe;
pub mod dispatch;
pub mod document;
pub mod edit;
pub mod error;
pub mod library;
pub mod new_board;
pub mod result;
pub mod schema;
pub mod setup;
mod stale_zones;
mod text_layout;
pub mod tools;
pub mod view;

pub use command::{
    About, BatchStep, Command, Envelope, FRAME_COMMANDS, FootprintMatch, GraphicEdit,
    GraphicFilter, GraphicValues, HighContrast, Highlight, LayerDefaultValues, LibraryTableRow,
    MAX_BATCH_STEPS, MAX_OVERLAY_SHAPES, MeasureEnd, NetClassValues, NewItem, OverlayColor,
    OverlayShape, TrackEdit, TrackFilter, TrackValues, ZoneDisplay,
};
pub use dispatch::{
    NewBoardPlace, Outcome, Workspace, board_info, locate_board, locate_new_board, resolve,
    resolve_footprint,
};
pub use document::Document;
pub use error::{ApiError, ErrorCode};
pub use new_board::new_board;
pub use result::{
    AddItemsResult, BoardInfo, BoardSetupPage, BoardSummary, BoxMm, ChangeSet,
    ChangeTrackLayerResult, ChangeTrackWidthResult, ChangedItem, CleanupItem,
    CleanupTracksAndViasResult, ConnectedItem, ConnectedList, CopyItemsResult,
    DuplicateItemsResult, EditTextAndGraphicsResult, EditTracksAndViasResult, FieldInfo,
    FootprintDetail, FootprintHit, FootprintList, FootprintSearch, FootprintSummary, FoundItems,
    Frame, GroupItemsResult, ItemDetail, ItemSummary, LayerInfo, LibraryFootprint, LibraryList,
    LibraryPad, LibraryRow, LibraryScope, Measured, MirrorItemsResult, Mutation, NetInfo, NetList,
    OpenBoards, OutlineResult, PadInfo, PasteResult, PointMm, PropertyInfo, PropertyList,
    ReadWarning, RemoveUnusedPadsResult, RenderedPng, ResolvedFrame, Saved, SetPropertiesResult,
    SetupChanged, SetupMutation, Short, Skipped, SkippedItem, UnconnectedEnd, UnconnectedItem,
    UnconnectedList,
};
