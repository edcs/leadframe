// Ported from KiCad: pcbnew/constraints/pcb_constraint.h, pcbnew/constraints/pcb_constraint.cpp (PCB_CONSTRAINT_TYPE, CONSTRAINT_ANCHOR, CONSTRAINT_MEMBER, ConstraintTypeToken, ConstraintTypeFromToken, ConstraintAnchorToken, ConstraintAnchorFromToken, ConstraintValueIsLength) @ 2608f6001b
// Deliberate differences: a member names its item by the UUID the file gave, as KiCad does.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use crate::Kiid;

/// `PCB_CONSTRAINT_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConstraintType {
    #[default]
    Undefined,
    Coincident,
    Horizontal,
    Vertical,
    Parallel,
    Perpendicular,
    Collinear,
    Symmetric,
    EqualLength,
    EqualRadius,
    PointOnLine,
    Midpoint,
    FixedPosition,
    FixedLength,
    Concentric,
    FixedRadius,
    AngularDimension,
    Tangent,
    ArcAngle,
}

impl ConstraintType {
    const ALL: [ConstraintType; 19] = [
        ConstraintType::Undefined,
        ConstraintType::Coincident,
        ConstraintType::Horizontal,
        ConstraintType::Vertical,
        ConstraintType::Parallel,
        ConstraintType::Perpendicular,
        ConstraintType::Collinear,
        ConstraintType::Symmetric,
        ConstraintType::EqualLength,
        ConstraintType::EqualRadius,
        ConstraintType::PointOnLine,
        ConstraintType::Midpoint,
        ConstraintType::FixedPosition,
        ConstraintType::FixedLength,
        ConstraintType::Concentric,
        ConstraintType::FixedRadius,
        ConstraintType::AngularDimension,
        ConstraintType::Tangent,
        ConstraintType::ArcAngle,
    ];

    /// `ConstraintTypeToken`.
    pub fn token(self) -> &'static str {
        match self {
            ConstraintType::Coincident => "coincident",
            ConstraintType::Horizontal => "horizontal",
            ConstraintType::Vertical => "vertical",
            ConstraintType::Parallel => "parallel",
            ConstraintType::Perpendicular => "perpendicular",
            ConstraintType::Collinear => "collinear",
            ConstraintType::Symmetric => "symmetric",
            ConstraintType::EqualLength => "equal_length",
            ConstraintType::EqualRadius => "equal_radius",
            ConstraintType::PointOnLine => "point_on_line",
            ConstraintType::Midpoint => "midpoint",
            ConstraintType::FixedPosition => "fixed_position",
            ConstraintType::FixedLength => "fixed_length",
            ConstraintType::Concentric => "concentric",
            ConstraintType::FixedRadius => "fixed_radius",
            ConstraintType::AngularDimension => "angular_dimension",
            ConstraintType::Tangent => "tangent",
            ConstraintType::ArcAngle => "arc_angle",
            ConstraintType::Undefined => "undefined",
        }
    }

    /// `ConstraintTypeFromToken`: an unknown token is `Undefined`.
    pub fn from_token(token: &str) -> ConstraintType {
        Self::ALL
            .into_iter()
            .find(|t| t.token() == token)
            .unwrap_or(ConstraintType::Undefined)
    }

    /// `ConstraintValueIsLength`: a length in internal units, written in millimetres.
    pub fn value_is_length(self) -> bool {
        matches!(
            self,
            ConstraintType::FixedLength | ConstraintType::FixedRadius
        )
    }
}

/// `CONSTRAINT_ANCHOR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConstraintAnchor {
    #[default]
    Whole,
    Start,
    End,
    Mid,
    Center,
    Radius,
    Vertex,
}

impl ConstraintAnchor {
    const ALL: [ConstraintAnchor; 7] = [
        ConstraintAnchor::Whole,
        ConstraintAnchor::Start,
        ConstraintAnchor::End,
        ConstraintAnchor::Mid,
        ConstraintAnchor::Center,
        ConstraintAnchor::Radius,
        ConstraintAnchor::Vertex,
    ];

    /// `ConstraintAnchorToken`.
    pub fn token(self) -> &'static str {
        match self {
            ConstraintAnchor::Whole => "whole",
            ConstraintAnchor::Start => "start",
            ConstraintAnchor::End => "end",
            ConstraintAnchor::Mid => "mid",
            ConstraintAnchor::Center => "center",
            ConstraintAnchor::Radius => "radius",
            ConstraintAnchor::Vertex => "vertex",
        }
    }

    /// `ConstraintAnchorFromToken`: an unknown token is `Whole`.
    pub fn from_token(token: &str) -> ConstraintAnchor {
        Self::ALL
            .into_iter()
            .find(|a| a.token() == token)
            .unwrap_or(ConstraintAnchor::Whole)
    }
}

/// `CONSTRAINT_MEMBER`: an item and the feature of it that takes part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstraintMember {
    pub item: Kiid,
    pub anchor: ConstraintAnchor,
    /// The vertex ordinal; only a `Vertex` anchor has one that counts.
    pub index: i32,
}

/// `PCB_CONSTRAINT`: a geometric constraint, written as `(constraint ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub constraint_type: ConstraintType,
    pub members: Vec<ConstraintMember>,
    /// `m_value`: internal units, as a double, for a length; degrees for an angle.
    pub value: Option<f64>,
    pub driving: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Constraint {
    /// `PCB_CONSTRAINT( nullptr, UNDEFINED )`.
    fn default() -> Self {
        Constraint {
            uuid: None,
            constraint_type: ConstraintType::Undefined,
            members: Vec::new(),
            value: None,
            driving: true,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Constraint {
    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
