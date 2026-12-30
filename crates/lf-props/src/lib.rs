// Ported from KiCad: none (Leadframe's property tables)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's item properties: for each kind of item, the properties its classes register with
//! `PROPERTY_MANAGER`, in KiCad's order, with when each shows and can be written, and how each
//! is read and set. `get_item` reads them, and the editing commands set them on a copy of the
//! item that a commit then puts on the board.
//!
//! The coordinate frames a request reads and writes positions in live here too, as both the
//! query core and the tables need them.

pub mod classes;
pub mod desc;
pub mod frame;
pub mod pad_utils;
pub mod registry;
pub mod value;

pub use classes::footprint::{footprint_children, set_user_field, user_field_text, user_fields};
pub use classes::pcb_via::check_via_diameter;
pub use desc::{Linked, PropError, PropType, PropertyDesc};
pub use pad_utils::check_pad;
pub use registry::{dynamic_at, item_properties, kind_name, ported, properties_of, table_of};
pub use value::{PropValue, Property, number, parse_value};
