// Ported from KiCad: none (Leadframe's coordinate frames for the public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Coordinate frames: where positions are measured from, and which way Y points.
//!
//! A frame changes coordinates only. Angles keep their on-screen sense in every frame:
//! degrees, positive anticlockwise as seen on screen, as KiCad shows them.

use std::borrow::Cow;
use std::fmt;

use lf_board::Board;
use lf_geom::{Box2I, EdaAngle, IU_PER_MM, Vector2I, ki_round};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A point in millimetres, in the request's frame (page coordinates, Y down, when no frame is
/// given).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PointMm {
    pub x: f64,
    pub y: f64,
}

/// An axis-aligned box in millimetres, in the request's frame (page coordinates, Y down, when
/// no frame is given; `y_min` is then the top edge).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoxMm {
    pub x_min: f64,
    pub y_min: f64,
    pub x_max: f64,
    pub y_max: f64,
}

/// Where a frame measures from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Origin {
    /// The page's top-left corner: board coordinates as the file holds them.
    #[default]
    Page,
    /// The drill/place origin.
    Aux,
    /// The grid origin.
    Grid,
    /// A point in page millimetres.
    Point(f64, f64),
}

/// A named origin, as the interface spells it.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum NamedOrigin {
    Page,
    Aux,
    Grid,
}

/// How `Origin` reads and writes: a name, or `[x, y]` in page millimetres.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
enum OriginRepr {
    Named(NamedOrigin),
    Point([f64; 2]),
}

impl From<Origin> for OriginRepr {
    fn from(o: Origin) -> OriginRepr {
        match o {
            Origin::Page => OriginRepr::Named(NamedOrigin::Page),
            Origin::Aux => OriginRepr::Named(NamedOrigin::Aux),
            Origin::Grid => OriginRepr::Named(NamedOrigin::Grid),
            Origin::Point(x, y) => OriginRepr::Point([x, y]),
        }
    }
}

impl From<OriginRepr> for Origin {
    fn from(o: OriginRepr) -> Origin {
        match o {
            OriginRepr::Named(NamedOrigin::Page) => Origin::Page,
            OriginRepr::Named(NamedOrigin::Aux) => Origin::Aux,
            OriginRepr::Named(NamedOrigin::Grid) => Origin::Grid,
            OriginRepr::Point([x, y]) => Origin::Point(x, y),
        }
    }
}

impl Serialize for Origin {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        OriginRepr::from(*self).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Origin {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Origin, D::Error> {
        OriginRepr::deserialize(d).map(Origin::from)
    }
}

impl JsonSchema for Origin {
    fn schema_name() -> Cow<'static, str> {
        "FrameOrigin".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        OriginRepr::json_schema(generator)
    }
}

/// A coordinate frame: `{"origin": "page" | "aux" | "grid" | [x, y], "y_up": false}`. The
/// default, the page with Y down, is board coordinates as the file holds them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Frame {
    /// Where positions are measured from: `page`, `aux` (the drill/place origin), `grid`
    /// (the grid origin), or `[x, y]`, a point in page millimetres.
    pub origin: Origin,
    /// Y points up, as most mechanical CAD has it. Angles keep their on-screen sense.
    pub y_up: bool,
}

impl Frame {
    /// Whether the frame's origin is a place on a board: a point origin must be finite and
    /// within ±2147.483647 mm (an `i32` of nanometres) of the page's corner.
    pub fn check(&self) -> Result<(), FrameError> {
        if let Origin::Point(x, y) = self.origin {
            if !x.is_finite() || !y.is_finite() {
                return Err(FrameError::NotFinite);
            }
            let max = f64::from(i32::MAX) / IU_PER_MM;
            if x.abs() > max || y.abs() > max {
                return Err(FrameError::OutOfRange);
            }
        }
        Ok(())
    }

    /// The frame on a board: its origin in board units.
    pub fn resolve(&self, board: &Board) -> ResolvedFrame {
        let ds = &board.design_settings;
        let origin = match self.origin {
            Origin::Page => (0.0, 0.0),
            Origin::Aux => (f64::from(ds.aux_origin.0), f64::from(ds.aux_origin.1)),
            Origin::Grid => (f64::from(ds.grid_origin.0), f64::from(ds.grid_origin.1)),
            Origin::Point(x, y) => (x * IU_PER_MM, y * IU_PER_MM),
        };
        ResolvedFrame {
            frame: *self,
            origin,
        }
    }
}

/// A point that has no place on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// A coordinate is NaN or infinite.
    NotFinite,
    /// A coordinate lies outside what a board can hold (an `i32` of nanometres).
    OutOfRange,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FrameError::NotFinite => write!(f, "a coordinate isn't a finite number"),
            FrameError::OutOfRange => write!(f, "a coordinate lies outside the board's range"),
        }
    }
}

impl std::error::Error for FrameError {}

/// A frame placed on a board, ready to convert between board units and the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedFrame {
    frame: Frame,
    /// The origin in board units.
    origin: (f64, f64),
}

impl ResolvedFrame {
    /// The frame this was resolved from, for results to echo.
    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    fn y_sign(&self) -> f64 {
        if self.frame.y_up { -1.0 } else { 1.0 }
    }

    /// A board point in the frame, in millimetres.
    pub fn to_frame(&self, p: Vector2I) -> PointMm {
        self.to_frame_f64(f64::from(p.x), f64::from(p.y))
    }

    /// A board point given in board units as floats, in the frame.
    pub fn to_frame_f64(&self, x: f64, y: f64) -> PointMm {
        PointMm {
            x: (x - self.origin.0) / IU_PER_MM,
            y: self.y_sign() * (y - self.origin.1) / IU_PER_MM,
        }
    }

    /// A point in the frame as a board point, rounded to the nearest nanometre.
    pub fn from_frame(&self, p: PointMm) -> Result<Vector2I, FrameError> {
        if !p.x.is_finite() || !p.y.is_finite() {
            return Err(FrameError::NotFinite);
        }
        let x = p.x * IU_PER_MM + self.origin.0;
        let y = self.y_sign() * p.y * IU_PER_MM + self.origin.1;
        let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
        if !x.is_finite() || !y.is_finite() || !range.contains(&x) || !range.contains(&y) {
            return Err(FrameError::OutOfRange);
        }
        Ok(Vector2I::new(ki_round(x), ki_round(y)))
    }

    /// A board box in the frame. With Y up the box's corners swap, so `y_min` stays the
    /// smaller value.
    pub fn box_to_frame(&self, b: Box2I) -> BoxMm {
        let mut b = b;
        b.normalize();
        let a = self.to_frame(b.origin);
        let c = self.to_frame_f64(
            f64::from(b.origin.x) + f64::from(b.size.x),
            f64::from(b.origin.y) + f64::from(b.size.y),
        );
        BoxMm {
            x_min: a.x.min(c.x),
            y_min: a.y.min(c.y),
            x_max: a.x.max(c.x),
            y_max: a.y.max(c.y),
        }
    }

    /// An angle in the frame, in degrees. Every frame keeps the on-screen sense of an angle,
    /// so this is the angle as it is; it is the one place to change if that ever differs.
    pub fn angle_to_frame(&self, a: EdaAngle) -> f64 {
        a.as_degrees()
    }

    /// The board angle for an angle given in the frame: the inverse of [`angle_to_frame`].
    ///
    /// [`angle_to_frame`]: ResolvedFrame::angle_to_frame
    pub fn angle_from_frame(&self, degrees: f64) -> EdaAngle {
        EdaAngle::from_degrees(degrees)
    }

    /// A length in millimetres. Frames don't scale, so this is only the unit change.
    pub fn length_to_frame(&self, iu: f64) -> f64 {
        iu / IU_PER_MM
    }
}
