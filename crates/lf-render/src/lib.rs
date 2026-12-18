//! The wgpu board renderer: a scene of triangle meshes built from the board model, drawn in
//! KiCad's layer order and colours.

mod camera;
mod clock;
mod colors;
mod emphasis;
pub use lf_board::font;
mod layers;
mod mesh_split;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
mod overlay;
mod pipeline;
mod ratsnest;
mod scene;
mod tessellate;
mod view_options;
pub use lf_board::text_vars;

pub use camera::Camera;
pub use clock::now_ms;
pub use colors::{Color, ColorTheme, Opacity};
pub use emphasis::Emphasis;
pub use layers::{LayerMask, RenderLayer, draw_order};
pub use overlay::{
    OVERLAY_LABEL_PX, OVERLAY_LINE_PX, OVERLAY_MARKER_PX, Overlay, OverlayGeometry, OverlayShape,
};
#[cfg(any(test, feature = "fault-injection"))]
#[doc(hidden)]
pub use pipeline::time_out_next_readback;
pub use pipeline::{RenderError, Renderer};
pub use ratsnest::{
    CROSS_SIZE, CURVE_BOW, RATSNEST_THICKNESS_PX, Ratsnest, RatsnestLine, RatsnestMode,
    curve_control_point,
};
pub use scene::{
    LayerMesh, LodRuns, PREVIEW_SETTLE_MS, Preview, Scene, SceneImage, SceneOptions, StepResult,
};
pub use view_options::{HighContrast, LayerPreset, ViewOptions, ZoneDisplay, preset_layers};
