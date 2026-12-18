//! Geometry and unit types (ported from KiCad's libs/kimath).

pub mod angle;
pub mod arc;
pub mod box2;
pub mod circle;
pub mod collide;
pub mod flatten;
pub mod mirror;
pub mod poly;
pub mod seg;
mod shape_arc;
pub mod shape_polygon;
pub mod transform_trs;
pub mod units;
pub mod vector;

pub use angle::EdaAngle;
pub use box2::Box2I;
pub use circle::Circle;
pub use collide::{Outline, Shape};
pub use mirror::{FlipDirection, mirror_axis, mirror_point, mirror_val};
pub use poly::{Polygon, ShapeArc, ShapeLineChain, ShapePolySet};
pub use seg::Seg;
pub use transform_trs::{TransformTrs, rotate_point_f64};
pub use units::{
    IU_PER_MM, format_angle, format_double, format_g, format_iu, iu_to_mm, ki_round, mm_to_iu,
};
pub use vector::Vector2I;
