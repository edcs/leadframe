// Ported from KiCad: pcbnew/pcb_dimension.h, pcbnew/pcb_dimension.cpp (PCB_DIMENSION_BASE, PCB_DIM_ALIGNED, PCB_DIM_ORTHOGONAL, PCB_DIM_LEADER, PCB_DIM_CENTER, PCB_DIM_RADIAL: the constructors, GetStart, GetEnd, SetStart, SetEnd, GetValueText, updateText, updateGeometry's measured value and text placement, Mirror, Flip, OnFootprintTransformed, UpdateHeight), common/eda_units.cpp (ToUserUnit, GetText), common/eda_text.cpp (GetEffectiveTextPenWidth), libs/kimath/include/math/vector2d.h (Resize), qa/tests/pcbnew/test_dimension_zero_suppression.cpp @ 2608f6001b
// Deliberate differences: a dimension keeps the values its file holds and the ones `Update` works out that the file stores again: the measured value, the text and the text's place and angle. The shapes `Update` draws (extension lines, the crossbar with its knockout around the text, arrows) aren't kept, since no file stores them. A dimension on the board is placed by the file alone: only a dimension in a footprint is moved, turned and flipped, so `Move`, `Rotate` and the board-level `Flip` aren't ported. The user units a dimension in automatic mode takes are millimetres, which is what a board read from a file has. The text's size and thickness follow the footprint's scale as `PCB_TEXT::GetTextSize` and `GetTextThickness` do, though the footprint's scale isn't baked into other children.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;

use lf_geom::{
    EdaAngle, FlipDirection, TransformTrs, Vector2I, arc::angle_of_vector, ki_round, mirror_val,
};

use crate::eda_text::orientation;
use crate::pcb_text::{Text, is_side_specific};
use crate::{LayerType, PcbLayerId};

const MM_IU: f64 = 1e6;
/// `IU_PER_MILS`.
const IU_PER_MILS: f64 = 1e6 * 0.0254;

/// `s_arrowAngle`.
const ARROW_ANGLE: EdaAngle = EdaAngle(27.5);

/// The unit a dimension shows its value in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimUnits {
    Inch,
    Mils,
    Mm,
}

impl DimUnits {
    /// `EDA_UNIT_UTILS::GetText`.
    fn label(self) -> &'static str {
        match self {
            DimUnits::Inch => " in",
            DimUnits::Mils => " mils",
            DimUnits::Mm => " mm",
        }
    }

    /// `EDA_UNIT_UTILS::UI::ToUserUnit` for a distance.
    fn to_user_unit(self, value: f64) -> f64 {
        match self {
            DimUnits::Mm => value / MM_IU,
            DimUnits::Mils => value / IU_PER_MILS,
            DimUnits::Inch => value / IU_PER_MILS / 1000.0,
        }
    }
}

/// `DIM_ARROW_DIRECTION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowDirection {
    Inward,
    Outward,
}

/// `PCB_DIM_ORTHOGONAL::DIR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimOrientation {
    Horizontal = 0,
    Vertical = 1,
}

/// The five dimension classes, with what each holds beyond `PCB_DIMENSION_BASE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimensionKind {
    /// `PCB_DIM_ALIGNED`.
    Aligned,
    /// `PCB_DIM_ORTHOGONAL`.
    Orthogonal,
    /// `PCB_DIM_LEADER`.
    Leader,
    /// `PCB_DIM_CENTER`.
    Center,
    /// `PCB_DIM_RADIAL`.
    Radial,
}

/// `PCB_DIMENSION_BASE` and its five subclasses. The dimension is a text: `text` holds the
/// dimension's UUID, layer, lock and custom properties, and the text's place (in the library
/// frame inside a footprint) and attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct Dimension {
    pub text: Text,
    pub kind: DimensionKind,
    pub override_text_enabled: bool,
    /// `m_valueString`: the override text.
    pub override_text: String,
    pub units: DimUnits,
    pub auto_units: bool,
    /// `DIM_UNITS_FORMAT`: 0 none, 1 bare suffix, 2 parenthesised suffix. A file can give 3,
    /// which shows no suffix and is written back.
    pub units_format: i32,
    pub arrow_direction: ArrowDirection,
    /// `DIM_PRECISION`, as the file gave it.
    pub precision: i32,
    pub suppress_zeroes: bool,
    pub line_thickness: i32,
    pub arrow_length: i32,
    pub extension_offset: i32,
    /// `DIM_TEXT_POSITION`: 0 outside, 1 inline, 2 manual. A file can give 3, which places
    /// nothing and is written back.
    pub text_position: i32,
    pub keep_text_aligned: bool,
    pub measured_value: i32,
    pub prefix: String,
    pub suffix: String,
    /// `m_start`: in the library frame inside a footprint.
    pub start: Vector2I,
    /// `m_end`: in the library frame inside a footprint.
    pub end: Vector2I,
    /// `PCB_DIM_ALIGNED::m_height`; aligned and orthogonal only.
    pub height: i32,
    /// `PCB_DIM_ALIGNED::m_extensionHeight`; aligned and orthogonal only.
    pub extension_height: i32,
    /// `PCB_DIM_ORTHOGONAL::m_orientation`.
    pub orientation: DimOrientation,
    /// `PCB_DIM_LEADER::m_textBorder`: `DIM_TEXT_BORDER` as the file gave it.
    pub text_border: i32,
    /// `PCB_DIM_RADIAL::m_leaderLength`.
    pub leader_length: i32,
}

/// `sign`.
fn sign(v: i32) -> i32 {
    i32::from(v > 0) - i32::from(v < 0)
}

/// `rescale( int64_t, int64_t, int64_t )`.
fn rescale(numerator: i64, value: i64, denominator: i64) -> i64 {
    let n = i128::from(numerator) * i128::from(value);
    let d = i128::from(denominator);
    let half = d / 2;
    let r = if (n < 0) ^ (d < 0) {
        (n - half) / d
    } else {
        (n + half) / d
    };
    r as i64
}

/// `VECTOR2I::Resize`.
fn resize(v: Vector2I, new_length: i32) -> Vector2I {
    if v.x == 0 && v.y == 0 {
        return Vector2I::default();
    }
    let (new_x, new_y) = if v.x.abs() == v.y.abs() {
        let n = f64::from(new_length.abs()) * std::f64::consts::FRAC_1_SQRT_2;
        (n, n)
    } else {
        let x_sq = i64::from(v.x) * i64::from(v.x);
        let y_sq = i64::from(v.y) * i64::from(v.y);
        let l_sq = x_sq + y_sq;
        let len_sq = i64::from(new_length) * i64::from(new_length);
        (
            (rescale(len_sq, x_sq, l_sq) as f64).sqrt(),
            (rescale(len_sq, y_sq, l_sq) as f64).sqrt(),
        )
    };
    let s = sign(new_length);
    Vector2I::new(
        (if v.x < 0 {
            -ki_round(new_x)
        } else {
            ki_round(new_x)
        })
        .wrapping_mul(s),
        (if v.y < 0 {
            -ki_round(new_y)
        } else {
            ki_round(new_y)
        })
        .wrapping_mul(s),
    )
}

/// `VECTOR2I::EuclideanNorm`.
fn norm(v: Vector2I) -> f64 {
    ((i64::from(v.x) * i64::from(v.x) + i64::from(v.y) * i64::from(v.y)) as f64).sqrt()
}

/// `EDA_ANGLE( const VECTOR2I& )`.
fn angle_of(v: Vector2I) -> EdaAngle {
    angle_of_vector(f64::from(v.x), f64::from(v.y))
}

impl Dimension {
    /// The constructor of the class `kind` names, for a dimension with no parent footprint:
    /// on `Dwgs.User`, in inches, with 50 mil arrows.
    pub fn new(kind: DimensionKind) -> Dimension {
        let arrow_length = ki_round(50.0 * IU_PER_MILS);
        let mut text = Text {
            layer: PcbLayerId::DWGS_USER,
            ..Text::default()
        };
        text.text.attributes.keep_upright = false;
        let mut dim = Dimension {
            text,
            kind,
            override_text_enabled: false,
            override_text: String::new(),
            units: DimUnits::Inch,
            auto_units: false,
            units_format: 1,
            arrow_direction: ArrowDirection::Outward,
            precision: 4,
            suppress_zeroes: false,
            line_thickness: ki_round(0.2 * MM_IU),
            arrow_length,
            extension_offset: 0,
            text_position: 0,
            keep_text_aligned: true,
            measured_value: 0,
            prefix: String::new(),
            suffix: String::new(),
            start: Vector2I::default(),
            end: Vector2I::default(),
            height: 0,
            extension_height: 0,
            orientation: DimOrientation::Horizontal,
            text_border: 0,
            leader_length: 0,
        };
        match kind {
            DimensionKind::Aligned | DimensionKind::Orthogonal => {
                // To preserve the look of old dimensions, the extension height follows the
                // default arrow length.
                dim.extension_height = (f64::from(arrow_length) * ARROW_ANGLE.sin()) as i32;
            }
            DimensionKind::Leader => {
                dim.units_format = 0;
                dim.override_text_enabled = true;
                dim.keep_text_aligned = false;
                dim.override_text = "Leader".to_string();
            }
            DimensionKind::Radial => {
                dim.units_format = 0;
                dim.override_text_enabled = false;
                dim.keep_text_aligned = true;
                dim.prefix = "R ".to_string();
                dim.leader_length = arrow_length * 3;
            }
            DimensionKind::Center => {
                dim.units_format = 0;
                dim.override_text_enabled = true;
            }
        }
        dim
    }

    /// `GetUnitsMode`, as the file writes it.
    pub fn units_mode(&self) -> i32 {
        if self.auto_units {
            3
        } else {
            match self.units {
                DimUnits::Inch => 0,
                DimUnits::Mils => 1,
                DimUnits::Mm => 2,
            }
        }
    }

    /// `SetUnitsMode`: a mode no case names changes nothing.
    pub fn set_units_mode(&mut self, mode: i32) {
        match mode {
            0 => {
                self.auto_units = false;
                self.units = DimUnits::Inch;
            }
            1 => {
                self.auto_units = false;
                self.units = DimUnits::Mils;
            }
            2 => {
                self.auto_units = false;
                self.units = DimUnits::Mm;
            }
            3 => {
                self.auto_units = true;
                // `GetBoard()->GetUserUnits()`, which is millimetres on a board read from a
                // file.
                self.units = DimUnits::Mm;
            }
            _ => {}
        }
    }

    /// `PCB_DIMENSION_BASE::GetStart`: the board frame.
    pub fn board_start(&self, fp: Option<&TransformTrs>) -> Vector2I {
        fp.map_or(self.start, |t| t.apply(self.start))
    }

    /// `PCB_DIMENSION_BASE::GetEnd`: the board frame.
    pub fn board_end(&self, fp: Option<&TransformTrs>) -> Vector2I {
        fp.map_or(self.end, |t| t.apply(self.end))
    }

    /// `SetStart`: from a board-frame point.
    pub fn set_board_start(&mut self, fp: Option<&TransformTrs>, point: Vector2I) {
        self.start = fp.map_or(point, |t| t.inverse_apply(point));
    }

    /// `SetEnd`: from a board-frame point.
    pub fn set_board_end(&mut self, fp: Option<&TransformTrs>, point: Vector2I) {
        self.end = fp.map_or(point, |t| t.inverse_apply(point));
    }

    /// `PCB_TEXT::GetTextPos`.
    pub fn text_pos(&self, fp: Option<&TransformTrs>) -> Vector2I {
        fp.map_or(self.text.text.pos, |t| t.apply(self.text.text.pos))
    }

    /// `EDA_TEXT::SetTextPos` with the footprint's offset: from a board-frame point.
    pub fn set_text_pos(&mut self, fp: Option<&TransformTrs>, pos: Vector2I) {
        self.text.text.pos = fp.map_or(pos, |t| t.inverse_apply(pos));
    }

    /// `PCB_TEXT::GetTextAngle`.
    pub fn text_angle(&self, fp: Option<&TransformTrs>) -> EdaAngle {
        match fp {
            Some(t) => self.text.fp_text_angle(t),
            None => self.text.text.attributes.angle,
        }
    }

    /// `PCB_TEXT::SetTextAngle`.
    pub fn set_text_angle(&mut self, fp: Option<&TransformTrs>, angle: EdaAngle) {
        match fp {
            Some(t) => self.text.fp_set_text_angle(t, angle),
            None => self.text.text.attributes.angle = orientation(angle),
        }
    }

    /// `PCB_TEXT::GetTextSize`: the library size scaled by the footprint's scale.
    fn text_size(&self, fp: Option<&TransformTrs>) -> Vector2I {
        let lib = self.text.text.attributes.size;
        match fp {
            Some(t) => Vector2I::new(
                ki_round(f64::from(lib.x) * t.scale_x.abs()),
                ki_round(f64::from(lib.y) * t.scale_y.abs()),
            ),
            None => lib,
        }
    }

    /// `PCB_TEXT::GetTextThickness`.
    fn text_thickness(&self, fp: Option<&TransformTrs>) -> i32 {
        let lib = self.text.text.attributes.stroke_width;
        match fp {
            Some(t) => {
                let factor = (t.scale_x.abs() + t.scale_y.abs()) * 0.5;
                ki_round(f64::from(lib) * factor)
            }
            None => lib,
        }
    }

    /// `EDA_TEXT::GetEffectiveTextPenWidth( 0 )`.
    fn effective_pen_width(&self, fp: Option<&TransformTrs>) -> i32 {
        self.text
            .text
            .effective_pen_width(self.text_size(fp), self.text_thickness(fp))
    }

    /// `GetValueText`: the measured value with the precision and zero suppression, with no
    /// units.
    pub fn value_text(&self) -> String {
        let mut precision = self.precision;
        if precision >= 6 {
            precision = match self.units {
                DimUnits::Inch => precision - 4,
                DimUnits::Mils => (precision - 7).max(0),
                DimUnits::Mm => precision - 5,
            };
        }
        let digits = usize::try_from(precision).unwrap_or(0);
        let mut text = format!(
            "{:.digits$}",
            self.units.to_user_unit(f64::from(self.measured_value))
        );
        if self.suppress_zeroes && precision > 0 {
            while text.ends_with('0') {
                text.pop();
                if text.ends_with('.') {
                    text.pop();
                    break;
                }
            }
        }
        text
    }

    /// `PCB_DIMENSION_BASE::updateText`: the text the dimension shows.
    fn update_text_value(&mut self) {
        let mut text = if self.override_text_enabled {
            self.override_text.clone()
        } else {
            self.value_text()
        };
        match self.units_format {
            1 => text.push_str(self.units.label()),
            2 => {
                text.push_str(" (");
                text.push_str(self.units.label().trim_start());
                text.push(')');
            }
            _ => {}
        }
        text.insert_str(0, &self.prefix);
        text.push_str(&self.suffix);
        self.text.text.text = text;
    }

    /// `Update`: works out the measured value, the text, and where the text sits.
    pub fn update(&mut self, fp: Option<&TransformTrs>) {
        match self.kind {
            DimensionKind::Aligned => self.update_aligned(fp, false),
            DimensionKind::Orthogonal => self.update_aligned(fp, true),
            // Only the text: `PCB_DIM_LEADER::updateGeometry`.
            DimensionKind::Leader => self.update_text_value(),
            DimensionKind::Radial => self.update_radial(fp),
            DimensionKind::Center => {
                // `SetTextPos( GetStart() )`: so a user of the text position gets a valid one.
                let start = self.board_start(fp);
                self.set_text_pos(fp, start);
                self.update_text_value();
            }
        }
    }

    /// `PCB_DIM_ALIGNED::updateGeometry` and `PCB_DIM_ORTHOGONAL::updateGeometry`, less the
    /// shapes: the measured value, the crossbar and the text.
    fn update_aligned(&mut self, fp: Option<&TransformTrs>, orthogonal: bool) {
        let start = self.board_start(fp);
        let end = self.board_end(fp);
        let (cross_start, cross_end);
        if orthogonal {
            let horizontal = self.orientation == DimOrientation::Horizontal;
            let measurement = if horizontal {
                end.x.wrapping_sub(start.x)
            } else {
                end.y.wrapping_sub(start.y)
            };
            self.measured_value = ki_round(f64::from(measurement.wrapping_abs()));
            let extension = if horizontal {
                Vector2I::new(0, self.height)
            } else {
                Vector2I::new(self.height, 0)
            };
            let distance = scale(resize(extension, self.height), sign(self.height));
            cross_start = start + distance;
            cross_end = if horizontal {
                Vector2I::new(end.x, cross_start.y)
            } else {
                Vector2I::new(cross_start.x, end.y)
            };
        } else {
            let dimension = end - start;
            self.measured_value = ki_round(norm(dimension));
            let extension = if self.height > 0 {
                Vector2I::new(dimension.y.wrapping_neg(), dimension.x)
            } else {
                Vector2I::new(dimension.y, dimension.x.wrapping_neg())
            };
            let distance = scale(resize(extension, self.height), sign(self.height));
            cross_start = start + distance;
            cross_end = end + distance;
        }
        // `VECTOR2I / 2` divides as a double and rounds.
        let center = Vector2I::new(
            ki_round(f64::from(cross_end.x.wrapping_sub(cross_start.x)) / 2.0),
            ki_round(f64::from(cross_end.y.wrapping_sub(cross_start.y)) / 2.0),
        );

        if orthogonal {
            // `PCB_DIM_ORTHOGONAL::updateText`, which then hands over to the aligned one.
            if self.text_position == 0 {
                let distance = self.effective_pen_width(fp) + self.text_size(fp).y;
                let mut offset = Vector2I::default();
                if self.orientation == DimOrientation::Horizontal {
                    offset.y = -distance;
                } else {
                    offset.x = -distance;
                }
                offset = offset + center;
                self.set_text_pos(fp, cross_start + offset);
            } else if self.text_position == 1 {
                self.set_text_pos(fp, cross_start + center);
            }
            if self.keep_text_aligned {
                let angle = if center.x.abs() > center.y.abs() {
                    EdaAngle::ANGLE_0
                } else {
                    EdaAngle::ANGLE_90
                };
                self.set_text_angle(fp, angle);
            }
        }

        // `PCB_DIM_ALIGNED::updateText`.
        if self.text_position == 0 {
            let distance = self.effective_pen_width(fp) + self.text_size(fp).y;
            let rotation = if center.x == 0 {
                EdaAngle(90.0 * f64::from(sign(-center.y)))
            } else if center.x < 0 {
                EdaAngle(-90.0)
            } else {
                EdaAngle::ANGLE_90
            };
            let mut offset = center.rotate(rotation);
            offset = center + resize(offset, distance);
            self.set_text_pos(fp, cross_start + offset);
        } else if self.text_position == 1 {
            self.set_text_pos(fp, cross_start + center);
        }
        if self.keep_text_aligned {
            let mut angle = EdaAngle(360.0) - angle_of(center);
            angle.normalize();
            if angle.0 > 90.0 && angle.0 <= 270.0 {
                angle = angle - EdaAngle::ANGLE_180;
            }
            self.set_text_angle(fp, angle);
        }
        self.update_text_value();
    }

    /// The board-frame values `update` forms in `i32` arithmetic once the footprint is placed
    /// by `fp`, worked out in `f64`: the ends and their difference, the crossbar an aligned
    /// or orthogonal dimension pushes out by its height and its half length, the corners of
    /// the box the text can land in, and a radial dimension's knee. A footprint transform
    /// that puts any of them outside the `i32` range is refused before it is applied.
    pub fn derived_board_values(&self, fp: &TransformTrs) -> Vec<(f64, f64)> {
        let place = |p: Vector2I| fp.apply_f64(f64::from(p.x), f64::from(p.y));
        let (s, e) = (place(self.start), place(self.end));
        let d = (e.0 - s.0, e.1 - s.1);
        let mut out = vec![s, e, d];
        let unit = |v: (f64, f64)| {
            let len = v.0.hypot(v.1);
            if len == 0.0 {
                (0.0, 0.0)
            } else {
                (v.0 / len, v.1 / len)
            }
        };
        match self.kind {
            DimensionKind::Aligned | DimensionKind::Orthogonal => {
                let h = f64::from(self.height);
                let (cs, ce) = if self.kind == DimensionKind::Orthogonal {
                    if self.orientation == DimOrientation::Horizontal {
                        let cs = (s.0, s.1 + h);
                        (cs, (e.0, cs.1))
                    } else {
                        let cs = (s.0 + h, s.1);
                        (cs, (cs.0, e.1))
                    }
                } else {
                    let ext = if self.height > 0 {
                        (-d.1, d.0)
                    } else {
                        (d.1, -d.0)
                    };
                    let u = unit(ext);
                    let dist = (u.0 * h.abs(), u.1 * h.abs());
                    ((s.0 + dist.0, s.1 + dist.1), (e.0 + dist.0, e.1 + dist.1))
                };
                let center = ((ce.0 - cs.0) / 2.0, (ce.1 - cs.1) / 2.0);
                let mid = (cs.0 + center.0, cs.1 + center.1);
                let reach = f64::from(self.effective_pen_width(Some(fp)))
                    + f64::from(self.text_size(Some(fp)).y);
                out.extend([cs, ce, center]);
                out.extend([
                    (mid.0 - reach, mid.1 - reach),
                    (mid.0 + reach, mid.1 + reach),
                ]);
            }
            DimensionKind::Radial => {
                let u = unit(d);
                let leader = f64::from(self.leader_length);
                let knee = (e.0 + u.0 * leader, e.1 + u.1 * leader);
                let text = place(self.text.text.pos);
                out.extend([knee, (text.0 - knee.0, text.1 - knee.1)]);
            }
            DimensionKind::Leader | DimensionKind::Center => {}
        }
        out
    }

    /// `PCB_DIM_RADIAL::updateGeometry`, less the shapes, and `updateText`.
    fn update_radial(&mut self, fp: Option<&TransformTrs>) {
        let start = self.board_start(fp);
        let end = self.board_end(fp);
        self.measured_value = ki_round(norm(end - start));
        if self.keep_text_aligned {
            // `GetKnee`.
            let knee = end + resize(end - start, self.leader_length);
            let mut angle = EdaAngle(360.0) - angle_of(self.text_pos(fp) - knee);
            angle.normalize();
            if angle.0 > 90.0 && angle.0 <= 270.0 {
                angle = angle - EdaAngle::ANGLE_180;
            }
            // Round to nearest degree.
            self.set_text_angle(fp, EdaAngle(f64::from(ki_round(angle.0))));
        }
        self.update_text_value();
    }

    /// `PCB_DIMENSION_BASE::OnFootprintTransformed`: `SetTextAngle( GetTextAngle() )`, then
    /// the dimension is updated and its glyphs dropped.
    pub fn fp_on_footprint_transformed(&mut self, fp: &TransformTrs) {
        let angle = self.text_angle(Some(fp));
        self.set_text_angle(Some(fp), angle);
        self.update(Some(fp));
        self.text.text.render_cache = None;
    }

    /// `PCB_DIMENSION_BASE::Mirror` in a footprint, with the subclasses' own part.
    fn fp_mirror(
        &mut self,
        fp: &TransformTrs,
        axis_pos: Vector2I,
        direction: FlipDirection,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        match self.kind {
            DimensionKind::Aligned => self.height = -self.height,
            // Only reverse the height if the height is aligned with the flip.
            DimensionKind::Orthogonal
                if (self.orientation == DimOrientation::Horizontal
                    && direction == FlipDirection::TopBottom)
                    || (self.orientation == DimOrientation::Vertical
                        && direction == FlipDirection::LeftRight) =>
            {
                self.height = -self.height;
            }
            _ => {}
        }

        let lib_axis = fp.inverse_apply(axis_pos);
        let mirror = |p: Vector2I| match direction {
            FlipDirection::LeftRight => Vector2I::new(mirror_val(p.x, lib_axis.x), p.y),
            FlipDirection::TopBottom => Vector2I::new(p.x, mirror_val(p.y, lib_axis.y)),
        };
        self.start = mirror(self.start);
        self.end = mirror(self.end);
        self.text.text.pos = mirror(self.text.text.pos);

        let lib_angle = self.text.text.attributes.angle;
        let new_angle = match direction {
            FlipDirection::LeftRight => EdaAngle::ANGLE_180 - lib_angle,
            FlipDirection::TopBottom => -lib_angle,
        };
        self.text.text.attributes.angle = orientation(new_angle);

        if is_side_specific(self.text.layer, layer_type) {
            self.text.text.attributes.mirrored = !self.text.text.attributes.mirrored;
        }

        let angle = self.text_angle(Some(fp));
        self.set_text_angle(Some(fp), angle);
        self.update(Some(fp));
    }

    /// `PCB_DIMENSION_BASE::Flip` in a footprint: the dimension mirrors about `axis_pos` and
    /// goes to the other side's layer.
    pub fn fp_flip(
        &mut self,
        fp: &TransformTrs,
        axis_pos: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.fp_mirror(fp, axis_pos, direction, layer_type);
        self.text.layer = flip_layer(self.text.layer);
    }

    /// `PCB_DIM_ALIGNED::UpdateHeight`: the height a legacy crossbar gives. `crossbar_start`
    /// and `crossbar_end` are board points.
    pub fn update_height(
        &mut self,
        fp: Option<&TransformTrs>,
        crossbar_start: Vector2I,
        crossbar_end: Vector2I,
    ) {
        let start = self.board_start(fp);
        let height = (
            f64::from(crossbar_start.x) - f64::from(start.x),
            f64::from(crossbar_start.y) - f64::from(start.y),
        );
        let cross_bar = (
            f64::from(crossbar_end.x) - f64::from(crossbar_start.x),
            f64::from(crossbar_end.y) - f64::from(crossbar_start.y),
        );
        let cross = height.0 * cross_bar.1 - height.1 * cross_bar.0;
        let length = (height.0 * height.0 + height.1 * height.1).sqrt();
        self.height = ki_round(if cross > 0.0 { -length } else { length });
        self.update(fp);
    }

    /// `PCB_DIMENSION_BASE::operator==`'s ordering counterpart: a dimension has no comparison
    /// of its own, so the UUID decides.
    pub fn compare(&self, _other: &Dimension) -> Ordering {
        Ordering::Equal
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `VECTOR2I * int`.
fn scale(v: Vector2I, factor: i32) -> Vector2I {
    Vector2I::new(v.x.wrapping_mul(factor), v.y.wrapping_mul(factor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> i32 {
        ki_round(v * MM_IU)
    }

    /// `DimensionZeroSuppressionPreservesIntegerMagnitude`.
    #[test]
    fn zero_suppression_keeps_the_magnitude_of_an_integer() {
        let mut dim = Dimension::new(DimensionKind::Aligned);
        dim.units = DimUnits::Mm;
        dim.suppress_zeroes = true;
        for precision in [0, 3] {
            dim.precision = precision;
            for value in [0, 10, 100, 1000] {
                dim.measured_value = mm(f64::from(value));
                assert_eq!(dim.value_text(), value.to_string());
            }
        }
        dim.precision = 3;
        dim.measured_value = mm(10.25);
        assert_eq!(dim.value_text(), "10.25");
        dim.suppress_zeroes = false;
        assert_eq!(dim.value_text(), "10.250");

        dim.units = DimUnits::Mils;
        dim.precision = 6;
        dim.suppress_zeroes = true;
        dim.measured_value = ki_round(10.0 * IU_PER_MILS);
        assert_eq!(dim.value_text(), "10");
    }

    #[test]
    fn an_aligned_dimension_measures_and_places_its_text() {
        let mut dim = Dimension::new(DimensionKind::Aligned);
        dim.units = DimUnits::Mm;
        dim.start = Vector2I::new(0, 0);
        dim.end = Vector2I::new(mm(10.0), 0);
        dim.height = mm(5.0);
        dim.text.text.attributes.size = Vector2I::new(mm(1.0), mm(1.0));
        dim.update(None);
        assert_eq!(dim.measured_value, mm(10.0));
        assert_eq!(dim.text.text.text, "10.0000 mm");
        assert_eq!(dim.text_angle(None), EdaAngle::ANGLE_0);
    }

    #[test]
    fn a_leader_shows_its_override_text() {
        let mut dim = Dimension::new(DimensionKind::Leader);
        dim.update(None);
        assert_eq!(dim.text.text.text, "Leader");
    }

    #[test]
    fn a_radial_dimension_has_the_radius_prefix() {
        let mut dim = Dimension::new(DimensionKind::Radial);
        dim.units = DimUnits::Mm;
        dim.end = Vector2I::new(mm(2.0), 0);
        dim.update(None);
        assert_eq!(dim.text.text.text, "R 2.0000");
    }
}
