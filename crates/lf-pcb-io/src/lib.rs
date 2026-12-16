//! Reader and writer for .kicad_pcb files.
//!
//! [`read_board`] turns a file into a [`lf_board::Board`]; [`write_board`] writes it back in
//! KiCad's layout. Item families that aren't typed yet travel as raw nodes and come back out
//! unchanged.

mod base64;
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

pub use format::footprint::str_num_cmp;
pub use normalise::{normalise_as_saved, normalise_as_saved_keeping_keys};
pub use project::parse_project;
#[cfg(not(target_arch = "wasm32"))]
pub use project::read_project;
pub use reader::{ItemTree, ReadError, item_from_sexpr, item_from_sexpr_in, read_board};
#[cfg(not(target_arch = "wasm32"))]
pub use save::save_atomic;
pub use writer::{
    CURRENT_FORMAT_VERSION, GENERATOR, GENERATOR_VERSION, SEXPR_BOARD_FILE_VERSION, WriteError,
    item_to_sexpr, item_to_sexpr_in, item_to_sexpr_in_transport, item_to_sexpr_transport,
    write_board, write_board_transport,
};
