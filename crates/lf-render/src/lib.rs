//! The wgpu board renderer: a scene of triangle meshes built from the board model, drawn in
//! KiCad's layer order and colours, and footprint picking.

mod camera;
mod colors;
mod convert_basic_shapes_to_polygon;
pub mod font;
mod layers;
mod mesh_split;
mod pad_shape;
mod pick;
mod pipeline;
mod scene;
mod tessellate;
mod text_vars;

pub use camera::Camera;
pub use colors::{Color, ColorTheme, Opacity};
pub use layers::{LayerMask, RenderLayer, draw_order};
pub use pick::pick_footprint;
#[cfg(any(test, feature = "fault-injection"))]
#[doc(hidden)]
pub use pipeline::time_out_next_readback;
pub use pipeline::{RenderError, Renderer};
pub use scene::{LayerMesh, Scene};
