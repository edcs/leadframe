//! Geometry and unit types (ported from KiCad's libs/kimath).

pub mod angle;
pub mod arc;
pub mod box2;
pub mod poly;
pub mod transform_trs;
pub mod units;
pub mod vector;

pub use angle::EdaAngle;
pub use box2::Box2I;
pub use poly::{Polygon, ShapeArc, ShapeLineChain, ShapePolySet};
pub use transform_trs::{TransformTrs, rotate_point_f64};
pub use units::{IU_PER_MM, format_angle, format_double, format_iu, iu_to_mm, ki_round, mm_to_iu};
pub use vector::Vector2I;
