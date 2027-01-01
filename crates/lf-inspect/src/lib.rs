// Ported from KiCad: none (Leadframe's query core)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The query core that the server and the browser share: coordinate frames, item geometry and
//! item properties, the board's nets, the board outline and its holes, all read from the board model, with the
//! outline chaining and image header reading they rest on, and the `Inspector`, which indexes a
//! board for hit testing and `find`.

pub mod chain;
mod distance;
pub mod geometry;
pub mod hit;
pub mod image_decode;
pub mod image_header;
pub mod index;
pub mod measure;
pub mod nets;
pub mod outline;
pub mod properties;
pub mod query;
pub mod select;

/// Coordinate frames, which live with the property tables that read and write in them.
pub use lf_props::frame;

pub use frame::{BoxMm, Frame, FrameError, Origin, PointMm, ResolvedFrame};
pub use geometry::{
    Geometry, GeometryOptions, UNREADABLE_IMAGE_SIZE, barcode_quad, footprint_owners,
    is_approximate, is_approximate_with_variables, item_geometry, item_geometry_with_owner,
    item_geometry_with_variables, pad_outline, reference_image_quad,
};
pub use hit::{Hit, HitOptions};
pub use index::Inspector;
pub use measure::{Delta, MeasureError, MeasureTarget, Measurement, anchor, measure};
pub use nets::{
    ConnectedItem, ConnectedList, ConnectionError, NetInfo, NetList, UnconnectedEnd,
    UnconnectedItem, UnconnectedList, connected_list, missing_connections, net_list, net_list_with,
    pad_by_ref, unconnected_item, unconnected_list,
};
pub use outline::{
    BoardOutline, EdgeShape, Hole, HoleClass, HoleDrill, OpenSegment, Outline, OutlineError,
    OutlineOptions, board_outline, board_polygon_rings,
};
pub use properties::{Property, item_properties};
pub use query::{Area, Found, FoundItem, KINDS, Query, QueryError, item_net, kind_name};
pub use select::{Candidates, SelectOptions};
