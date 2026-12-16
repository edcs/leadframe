//! The board model (ported from KiCad's pcbnew BOARD and BOARD_ITEM family).
//!
//! A [`Board`] holds its top-level children in file order. Each child is either a typed item,
//! stored in the board's arena and referred to by its [`ItemId`], or a raw S-expression node
//! kept as read until its item family is typed.

pub mod arena;
pub mod board;
pub mod board_item;
pub mod footprint;
pub mod kiid;
pub mod pad;
pub mod pcb_shape;
pub mod pcb_text;
pub mod pcb_textbox;
pub mod pcb_track;
pub mod typeinfo;
pub mod zone;

pub use arena::Arena;
pub use board::{Board, BoardChild, BoardError, Header};
pub use board_item::BoardItem;
pub use footprint::Footprint;
pub use kiid::{ItemId, Kiid};
pub use pad::Pad;
pub use pcb_shape::Shape;
pub use pcb_text::Text;
pub use pcb_textbox::TextBox;
pub use pcb_track::{Arc, Track, Via};
pub use typeinfo::KicadT;
pub use zone::Zone;
