// Ported from KiCad: none (Leadframe's property values: how they are read from a request and written for `get_item`)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Property values. A value is a number (millimetres for lengths and coordinates, in the
//! request's frame, degrees for angles), a flag or text (choices, layers and nets by name). An
//! override that isn't set (KiCad's empty `std::optional`) is `Unset`, which `get_item`
//! leaves out and `null` sets.
//!
//! A request may send a number as a JSON number or as the string `get_item` reports, and a
//! flag as a JSON boolean or `"true"`/`"false"`, so an agent can send back what it read.

use lf_geom::{EdaAngle, IU_PER_MM, Vector2I, ki_round};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::{PointMm, ResolvedFrame};

/// A property's value.
#[derive(Debug, Clone, PartialEq)]
pub enum PropValue {
    Number(f64),
    Bool(bool),
    Text(String),
    /// An override that isn't set.
    Unset,
}

/// One property: its name as KiCad's panel shows it, its value, and the value's unit (`mm`
/// or `deg`) when it has one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Property {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// A number with no more than six decimals and no trailing zeros.
pub fn number(v: f64) -> String {
    let mut s = format!("{v:.6}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_string() } else { s }
}

impl PropValue {
    /// The value as `get_item` writes it; `None` for `Unset`.
    pub fn display(&self) -> Option<String> {
        match self {
            PropValue::Number(v) => Some(number(*v)),
            PropValue::Bool(b) => Some(b.to_string()),
            PropValue::Text(t) => Some(t.clone()),
            PropValue::Unset => None,
        }
    }

    /// The value as `get_item` writes it for a property of type `ty`: lengths, coordinates,
    /// areas and whole numbers to six decimals, which is exact for nanometres; floats, ratios
    /// and angles in the shortest form that reads back as the same number, so a value read can
    /// be sent back unchanged.
    pub fn display_as(&self, ty: PropType) -> Option<String> {
        match (self, ty) {
            (PropValue::Number(v), PropType::Float | PropType::Ratio | PropType::Angle) => {
                let s = format!("{v}");
                Some(if s == "-0" { "0".to_string() } else { s })
            }
            _ => self.display(),
        }
    }
}

fn bad(desc: &PropertyDesc, what: &str) -> PropError {
    PropError::BadValue(format!("{} takes {what}", desc.name))
}

/// A request's value for a property, checked against its type and choices. `null` is
/// `Unset`, which only an override takes; its setter refuses it otherwise.
pub fn parse_value(desc: &PropertyDesc, raw: &serde_json::Value) -> Result<PropValue, PropError> {
    use serde_json::Value as J;
    if raw.is_null() {
        return Ok(PropValue::Unset);
    }
    match desc.ty {
        PropType::Length
        | PropType::Coord
        | PropType::Angle
        | PropType::Area
        | PropType::Int
        | PropType::Float
        | PropType::Ratio => {
            let v = match raw {
                J::Number(n) => n.as_f64(),
                J::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            }
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad(desc, "a number"))?;
            if desc.ty == PropType::Int && v.fract() != 0.0 {
                return Err(bad(desc, "a whole number"));
            }
            Ok(PropValue::Number(v))
        }
        PropType::Bool => match raw {
            J::Bool(b) => Ok(PropValue::Bool(*b)),
            J::String(s) if s == "true" => Ok(PropValue::Bool(true)),
            J::String(s) if s == "false" => Ok(PropValue::Bool(false)),
            _ => Err(bad(desc, "true or false")),
        },
        PropType::Choice => match raw {
            J::String(s) if desc.choices.contains(&s.as_str()) => Ok(PropValue::Text(s.clone())),
            _ => Err(bad(desc, &format!("one of {}", desc.choices.join(", ")))),
        },
        PropType::Text | PropType::Layer | PropType::LayerSet | PropType::Net | PropType::Color => {
            match raw {
                J::String(s) => Ok(PropValue::Text(s.clone())),
                _ => Err(bad(desc, "text")),
            }
        }
    }
}

// What setters take out of a value.

pub(crate) fn as_bool(desc: &PropertyDesc, v: &PropValue) -> Result<bool, PropError> {
    match v {
        PropValue::Bool(b) => Ok(*b),
        _ => Err(bad(desc, "true or false")),
    }
}

pub(crate) fn as_text<'a>(desc: &PropertyDesc, v: &'a PropValue) -> Result<&'a str, PropError> {
    match v {
        PropValue::Text(t) => Ok(t),
        _ => Err(bad(desc, "text")),
    }
}

pub(crate) fn as_number(desc: &PropertyDesc, v: &PropValue) -> Result<f64, PropError> {
    match v {
        PropValue::Number(n) => Ok(*n),
        _ => Err(bad(desc, "a number")),
    }
}

/// Millimetres as internal units, `KiROUND` as KiCad converts a panel's value.
pub(crate) fn length_iu(desc: &PropertyDesc, v: &PropValue) -> Result<i32, PropError> {
    let iu = as_number(desc, v)? * IU_PER_MM;
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&iu) {
        return Err(bad(desc, "a length a board can hold"));
    }
    Ok(ki_round(iu))
}

/// A size, which KiCad's panel takes as an unsigned value (`PGPROPERTY_SIZE`).
pub(crate) fn size_iu(desc: &PropertyDesc, v: &PropValue) -> Result<i32, PropError> {
    let iu = length_iu(desc, v)?;
    if iu < 0 {
        return Err(bad(desc, "a length of zero or more"));
    }
    Ok(iu)
}

/// An optional length: `Unset` clears it.
pub(crate) fn optional_length_iu(
    desc: &PropertyDesc,
    v: &PropValue,
) -> Result<Option<i32>, PropError> {
    match v {
        PropValue::Unset => Ok(None),
        v => length_iu(desc, v).map(Some),
    }
}

/// A choice's value: the item of `values` at the place of its name in `desc.choices`.
pub(crate) fn choice<T: Copy>(
    desc: &PropertyDesc,
    values: &[T],
    v: &PropValue,
) -> Result<T, PropError> {
    let name = as_text(desc, v)?;
    desc.choices
        .iter()
        .position(|n| *n == name)
        .map(|i| values[i])
        .ok_or_else(|| bad(desc, &format!("one of {}", desc.choices.join(", "))))
}

/// The name a choice gives `x`: the name at its place in `values`.
pub(crate) fn choice_name<T: PartialEq>(choices: &[&str], values: &[T], x: &T) -> PropValue {
    values
        .iter()
        .position(|v| v == x)
        .and_then(|i| choices.get(i))
        .map_or(PropValue::Unset, |n| PropValue::Text((*n).to_string()))
}

/// An area in square internal units as a value, in square millimetres.
pub(crate) fn area(iu2: i64) -> PropValue {
    PropValue::Number(iu2 as f64 / (IU_PER_MM * IU_PER_MM))
}

/// Square millimetres as square internal units, rounded as `KiROUND` rounds.
pub(crate) fn area_iu(desc: &PropertyDesc, v: &PropValue) -> Result<i64, PropError> {
    let iu2 = (as_number(desc, v)? * IU_PER_MM * IU_PER_MM).round();
    if !(0.0..=i64::MAX as f64).contains(&iu2) {
        return Err(bad(desc, "an area of zero or more"));
    }
    Ok(iu2 as i64)
}

/// A length in internal units as a value.
pub(crate) fn length(iu: i32) -> PropValue {
    PropValue::Number(f64::from(iu) / IU_PER_MM)
}

pub(crate) fn optional_length(iu: Option<i32>) -> PropValue {
    iu.map_or(PropValue::Unset, length)
}

/// An angle as a value, in degrees in the frame.
pub(crate) fn angle(frame: &ResolvedFrame, a: EdaAngle) -> PropValue {
    PropValue::Number(frame.angle_to_frame(a))
}

/// The board angle for an angle value given in the frame.
pub(crate) fn as_angle(
    desc: &PropertyDesc,
    frame: &ResolvedFrame,
    v: &PropValue,
) -> Result<EdaAngle, PropError> {
    Ok(frame.angle_from_frame(as_number(desc, v)?))
}

/// The X of a board point, in the frame.
pub(crate) fn coord_x(frame: &ResolvedFrame, p: Vector2I) -> PropValue {
    PropValue::Number(frame.to_frame(p).x)
}

/// The Y of a board point, in the frame.
pub(crate) fn coord_y(frame: &ResolvedFrame, p: Vector2I) -> PropValue {
    PropValue::Number(frame.to_frame(p).y)
}

fn point_in(desc: &PropertyDesc, frame: &ResolvedFrame, p: PointMm) -> Result<Vector2I, PropError> {
    frame
        .from_frame(p)
        .map_err(|e| PropError::BadValue(format!("{}: {e}", desc.name)))
}

/// `p` with its X set from a frame value; its Y stays as it is.
pub(crate) fn with_x(
    desc: &PropertyDesc,
    frame: &ResolvedFrame,
    p: Vector2I,
    v: &PropValue,
) -> Result<Vector2I, PropError> {
    let mut q = frame.to_frame(p);
    q.x = as_number(desc, v)?;
    Ok(Vector2I::new(point_in(desc, frame, q)?.x, p.y))
}

/// `p` with its Y set from a frame value; its X stays as it is.
pub(crate) fn with_y(
    desc: &PropertyDesc,
    frame: &ResolvedFrame,
    p: Vector2I,
    v: &PropValue,
) -> Result<Vector2I, PropError> {
    let mut q = frame.to_frame(p);
    q.y = as_number(desc, v)?;
    Ok(Vector2I::new(p.x, point_in(desc, frame, q)?.y))
}
