// Ported from KiCad: none (Leadframe's query core)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The query core that the server and the browser share: coordinate frames, item geometry and
//! item properties, all read from the board model, with the outline chaining and image header
//! reading they rest on.

pub mod chain;
pub mod frame;
pub mod geometry;
pub mod image_header;
pub mod properties;

pub use frame::{BoxMm, Frame, FrameError, Origin, PointMm, ResolvedFrame};
pub use geometry::{
    Geometry, GeometryOptions, footprint_owners, is_approximate, item_geometry,
    item_geometry_with_owner,
};
pub use properties::{Property, item_properties};
