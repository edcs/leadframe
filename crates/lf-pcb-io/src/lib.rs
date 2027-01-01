//! Reader and writer for .kicad_pcb files.
//!
//! [`read_board`] turns a file into a [`lf_board::Board`]; [`write_board`] writes it back in
//! KiCad's layout, and [`save_board`] writes it as a save does, its generated tables brought
//! up to date first. Item families that aren't typed yet travel as raw nodes and come back out
//! unchanged.

mod base64;
pub mod clipboard;
mod embedded;
mod format;
pub mod normalise;
mod parse;
pub mod project;
pub mod raw;
pub mod reader;
#[cfg(not(target_arch = "wasm32"))]
pub mod save;
pub mod writer;

pub use base64::{decode as decode_base64, encode as encode_base64};
pub use embedded::{embed_file, embedded_file_content};
pub use format::footprint::{str_num_cmp, str_num_cmp_strict};
pub use normalise::{normalise_as_saved, normalise_as_saved_keeping_keys};
pub use parse::embedded_files::fill_footprint_embedded_data;
pub use project::parse_project;
#[cfg(not(target_arch = "wasm32"))]
pub use project::{read_board_project, read_project};
pub use reader::{
    DROP_ARC_OFF_COPPER, DROP_FILL_SEGMENTS, DROP_GENERATOR_WITHOUT_MEMBERS,
    DROP_LEGACY_STROKED_FILL, DROP_PAD_ORPHANED_NET, DROP_STRAIGHT_ARC, DROP_TRACK_OFF_COPPER,
    DROP_UNKNOWN_LAYER, DROP_ZONE_WITHOUT_OUTLINE, ItemTree, ReadDrop, ReadError,
    item_from_node_in, item_from_sexpr, item_from_sexpr_in, read_board, read_board_reporting,
    read_footprint,
};
#[cfg(not(target_arch = "wasm32"))]
pub use save::{save_atomic, stray_temp_files};
pub use writer::{
    CURRENT_FORMAT_VERSION, FootprintTexts, GENERATOR, GENERATOR_VERSION, SEXPR_BOARD_FILE_VERSION,
    WriteError, item_to_sexpr, item_to_sexpr_in, item_to_sexpr_in_keyed,
    item_to_sexpr_in_transport, item_to_sexpr_transport, save_board, write_board,
    write_board_embedded_transport, write_board_header_transport, write_board_keyed,
    write_board_transport,
};
