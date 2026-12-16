// Ported from KiCad: include/stroke_params.h, common/stroke_params.cpp (STROKE_PARAMS, LINE_STYLE, GetLineStyleToken), common/line_ending.cpp (LINE_ENDING, StyleToToken) @ 2608f6001b
// Deliberate differences: a stroke colour is four f64 channels as in COLOR4D, without its text form. A stroke holds no line-pattern lookups or drawing helpers, only the data a file carries.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Stroke parameters and line endings.

/// `LINE_STYLE`. The discriminants are KiCad's, which `EDA_SHAPE::Compare` orders by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineStyle {
    #[default]
    Default = -1,
    Solid = 0,
    Dash = 1,
    Dot = 2,
    DashDot = 3,
    DashDotDot = 4,
}

impl LineStyle {
    /// `STROKE_PARAMS::GetLineStyleToken`.
    pub fn token(self) -> &'static str {
        match self {
            LineStyle::Dash => "dash",
            LineStyle::Dot => "dot",
            LineStyle::DashDot => "dash_dot",
            LineStyle::DashDotDot => "dash_dot_dot",
            LineStyle::Solid => "solid",
            LineStyle::Default => "default",
        }
    }

    /// The style a `(type ...)` token names.
    pub fn from_token(token: &str) -> Option<LineStyle> {
        Some(match token {
            "dash" => LineStyle::Dash,
            "dot" => LineStyle::Dot,
            "dash_dot" => LineStyle::DashDot,
            "dash_dot_dot" => LineStyle::DashDotDot,
            "solid" => LineStyle::Solid,
            "default" => LineStyle::Default,
            _ => return None,
        })
    }
}

/// `KIGFX::COLOR4D`: red, green, blue and alpha, each a fraction of 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Color4 {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color4 {
    /// `COLOR4D::UNSPECIFIED`.
    pub const UNSPECIFIED: Color4 = Color4 {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    pub fn is_unspecified(&self) -> bool {
        *self == Color4::UNSPECIFIED
    }
}

/// `STROKE_PARAMS`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub width: i32,
    pub style: LineStyle,
    pub color: Color4,
}

impl Default for Stroke {
    /// `STROKE_PARAMS()`: width 0, the default style, no colour.
    fn default() -> Self {
        Stroke::new(0, LineStyle::Default)
    }
}

impl Stroke {
    pub const fn new(width: i32, style: LineStyle) -> Stroke {
        Stroke {
            width,
            style,
            color: Color4::UNSPECIFIED,
        }
    }
}

/// `LINE_ENDING_STYLE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEndingStyle {
    #[default]
    None,
    Arrow,
    Circle,
    Square,
    ArrowOpen,
}

impl LineEndingStyle {
    /// `LINE_ENDING::StyleToToken`.
    pub fn token(self) -> &'static str {
        match self {
            LineEndingStyle::None => "none",
            LineEndingStyle::Arrow => "arrow",
            LineEndingStyle::Circle => "circle",
            LineEndingStyle::Square => "square",
            LineEndingStyle::ArrowOpen => "arrow_open",
        }
    }

    pub fn from_token(token: &str) -> Option<LineEndingStyle> {
        Some(match token {
            "arrow" => LineEndingStyle::Arrow,
            "circle" => LineEndingStyle::Circle,
            "square" => LineEndingStyle::Square,
            "arrow_open" => LineEndingStyle::ArrowOpen,
            "none" => LineEndingStyle::None,
            _ => return None,
        })
    }
}

/// `LINE_ENDING`: the shape at one end of an open line.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LineEnding {
    pub style: LineEndingStyle,
    pub length: i32,
    pub width: i32,
    pub stroke: Stroke,
}
