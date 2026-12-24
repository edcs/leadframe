// Ported from KiCad: common/eda_text.cpp (EDA_TEXT_DESC, SetText, SetTextThickness, SetAutoThickness, SetTextAngle, SetItalic, SetBold, SetVisible, SetMirrored, SetHorizJustify, SetVertJustify, SetTextWidth, SetTextHeight, GetFontProp, SetFontProp, GetEffectiveTextPenWidth), include/eda_text.h (GetTextThicknessProperty), pcbnew/pcb_text.cpp (GetTextSize, GetTextThickness, SetTextThickness, SetTextAngle), pcbnew/pcb_textbox.cpp (GetTextAngle, GetTextSize, GetTextThickness, SetTextThickness), common/gr_text.cpp (GetPenSizeForNormal) @ 717864d
// Deliberate differences: `Text` is the only property that doesn't clear the render cache in KiCad; every other setter does, and a text in an outline font answers `Unsupported` for those, since its glyphs can't be laid out again yet. A text in the stroke font has no cache, so the setter clears nothing. `Font` takes any face name (KiCad lists the fonts the machine has) and `KiCad Font` is the empty name the file leaves for the stroke font. `Width` and `Height` set the library size as `EDA_TEXT::SetTextWidth` does, without undoing a footprint's scale, as KiCad doesn't. A text box in a footprint can't change `Orientation` yet (KiCad rotates the box about its position). `Color` and `Hyperlink` are masked by every board class (see desc_pending.toml).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EDA_TEXT`'s properties, which board text, fields, text boxes and table cells share.

use lf_board::eda_text::{HorizAlign, TEXT_MAX_SIZE_MM, TEXT_MIN_SIZE_MM, VertAlign, orientation};
use lf_board::pcb_text::{scaled_size, scaled_thickness};
use lf_board::{Board, BoardItem, EdaText, ItemId};
use lf_geom::{EdaAngle, IU_PER_MM, TransformTrs, Vector2I, ki_round};

use crate::classes::board_item::owner_transform;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, angle, as_angle, as_bool, as_text, length, length_iu, size_iu};

pub(crate) const CLASS: &str = "EDA_TEXT";
const BASIC: &str = "Basic Properties";
/// `textProps`.
pub(crate) const GROUP: &str = "Text Properties";

/// KiCad's name for the stroke font.
const KICAD_FONT_NAME: &str = "KiCad Font";
/// `ENUM_MAP<GR_TEXT_H_ALIGN_T>`.
pub const HORIZONTAL: &[&str] = &["Left", "Center", "Right"];
/// `ENUM_MAP<GR_TEXT_V_ALIGN_T>`.
pub const VERTICAL: &[&str] = &["Top", "Center", "Bottom"];

/// The text of a board text, a field, a text box or a dimension.
pub(crate) fn text(item: &BoardItem) -> Option<&EdaText> {
    match item {
        BoardItem::Text(t) => Some(&t.text),
        BoardItem::Field(f) => Some(&f.text.text),
        BoardItem::TextBox(tb) => Some(&tb.text),
        BoardItem::Dimension(d) => Some(&d.text.text),
        _ => None,
    }
}

pub(crate) fn text_mut(item: &mut BoardItem) -> Result<&mut EdaText, PropError> {
    match item {
        BoardItem::Text(t) => Ok(&mut t.text),
        BoardItem::Field(f) => Ok(&mut f.text.text),
        BoardItem::TextBox(tb) => Ok(&mut tb.text),
        BoardItem::Dimension(d) => Ok(&mut d.text.text),
        _ => Err(PropError::Unsupported("not a text".into())),
    }
}

/// `ClearRenderCache` before a change: a stroke-font text has no cache to clear, and an
/// outline-font one can't be laid out again yet.
pub(crate) fn clearing(item: &mut BoardItem) -> Result<&mut EdaText, PropError> {
    let text = text_mut(item)?;
    if !lf_board::eda_text::is_stroke_font_name(&text.attributes.font_name) {
        return Err(outline_unsupported());
    }
    text.render_cache = None;
    Ok(text)
}

/// Whether a change that clears the item's render cache can be made: refused, as by every
/// such setter here, for a text in an outline font. An item without text passes.
pub fn check_clearable(item: &BoardItem) -> Result<(), PropError> {
    match text(item) {
        Some(t) if !lf_board::eda_text::is_stroke_font_name(&t.attributes.font_name) => {
            Err(outline_unsupported())
        }
        _ => Ok(()),
    }
}

/// The orientation as the board has it: a footprint's text turns with the footprint.
fn orientation_of(t: &Option<TransformTrs>, item: &BoardItem) -> Option<EdaAngle> {
    match (item, t) {
        (BoardItem::Text(x), Some(t)) => Some(x.fp_text_angle(t)),
        (BoardItem::Text(x), None) => Some(x.text_angle()),
        (BoardItem::Field(x), Some(t)) => Some(x.text.fp_text_angle(t)),
        (BoardItem::Field(x), None) => Some(x.text.text_angle()),
        (BoardItem::TextBox(tb), t) => Some(tb.text_angle(t.as_ref())),
        _ => None,
    }
}

fn size_of(t: &Option<TransformTrs>, text: &EdaText) -> Vector2I {
    scaled_size(text.attributes.size, t.as_ref())
}

fn thickness_of(t: &Option<TransformTrs>, text: &EdaText) -> i32 {
    scaled_thickness(text.attributes.stroke_width, t.as_ref())
}

/// The factor a footprint's scale puts on a thickness.
fn thickness_factor(t: &Option<TransformTrs>) -> f64 {
    t.map_or(1.0, |t| (t.scale_x.abs() + t.scale_y.abs()) * 0.5)
}

macro_rules! getter {
    ($name:ident, |$board:ident, $id:ident, $x:ident, $t:ident, $frame:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &BoardItem,
            $frame: &ResolvedFrame,
        ) -> PropValue {
            let $t = owner_transform($board, $id);
            text(item).map_or(PropValue::Unset, |$x| $body)
        }
    };
}

/// A setter of a property that clears the render cache.
macro_rules! clearing_setter {
    ($name:ident, |$board:ident, $id:ident, $x:ident, $t:ident, $v:ident, $frame:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            $frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $t = owner_transform($board, $id);
            let $x = clearing(item)?;
            $body
        }
    };
}

// Orientation.

fn get_orientation(
    board: &Board,
    id: &ItemId,
    item: &BoardItem,
    frame: &ResolvedFrame,
) -> PropValue {
    let t = owner_transform(board, id);
    orientation_of(&t, item).map_or(PropValue::Unset, |a| angle(frame, a))
}

/// `SetTextAngleDegrees`: `PCB_TEXT::SetTextAngle` keeps the library angle, the board one less
/// the footprint's turn; a text box turns about its position.
fn set_orientation(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let t = owner_transform(board, id);
    let a = as_angle(&ORIENTATION, frame, &v)?;
    match item {
        BoardItem::TextBox(tb) => {
            if !lf_board::eda_text::is_stroke_font_name(&tb.text.attributes.font_name) {
                return Err(outline_unsupported());
            }
            if t.is_some() {
                return Err(PropError::Unsupported(
                    "a text box in a footprint can't be turned yet".into(),
                ));
            }
            tb.text.render_cache = None;
            let delta = a.normalized() - tb.text_angle(None);
            let centre = tb.shape.start;
            tb.rotate(centre, delta);
        }
        BoardItem::Text(_) | BoardItem::Field(_) => {
            let text = clearing(item)?;
            let lib = match &t {
                Some(t) => orientation(a - t.rotate),
                None => orientation(a),
            };
            text.attributes.angle = lib;
        }
        _ => return Err(PropError::Unsupported("not a text".into())),
    }
    Ok(())
}

fn outline_unsupported() -> PropError {
    PropError::Unsupported("outline-font text can't be changed until text layout is ported".into())
}

// The text itself.

getter!(get_text, |_b, _i, x, _t, _f| PropValue::Text(
    x.text.clone()
));

/// `SetText`: KiCad doesn't clear the render cache here.
fn set_text(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let s = as_text(&TEXT, &v)?.to_string();
    text_mut(item)?.text = s;
    Ok(())
}

// The font.

getter!(get_font, |_b, _i, x, _t, _f| PropValue::Text(
    if x.attributes.font_name.is_empty() {
        KICAD_FONT_NAME.to_string()
    } else {
        x.attributes.font_name.clone()
    }
));

// `SetFontProp`: `KiCad Font` is no font of its own.
clearing_setter!(set_font, |_b, _i, x, _t, v, _f| {
    let name = as_text(&FONT, &v)?;
    x.attributes.font_name = if name == KICAD_FONT_NAME {
        String::new()
    } else {
        name.to_string()
    };
    Ok(())
});

// The thickness.

getter!(get_auto_thickness, |_b, _i, x, _t, _f| PropValue::Bool(
    x.auto_thickness()
));

// `SetAutoThickness`: turning it on clears the thickness, turning it off freezes the pen size
// the text has now (`GetPenSizeForNormal` of its width).
clearing_setter!(set_auto_thickness, |_b, _i, x, t, v, _f| {
    let auto = as_bool(&AUTO_THICKNESS, &v)?;
    if x.auto_thickness() != auto {
        let board_width = if auto {
            0
        } else {
            ki_round(f64::from(size_of(&t, x).x) / 8.0)
        };
        x.attributes.stroke_width = ki_round(f64::from(board_width) / thickness_factor(&t));
    }
    Ok(())
});

// `GetTextThicknessProperty`: the pen width the text is drawn with while it is automatic.
getter!(get_thickness, |_b, _i, x, t, _f| length(
    if x.auto_thickness() {
        x.effective_pen_width(size_of(&t, x), thickness_of(&t, x))
    } else {
        thickness_of(&t, x)
    }
));

clearing_setter!(set_thickness, |_b, _i, x, t, v, _f| {
    let w = size_iu(&THICKNESS, &v)?;
    x.attributes.stroke_width = ki_round(f64::from(w) / thickness_factor(&t));
    Ok(())
});

// Flags.

getter!(get_italic, |_b, _i, x, _t, _f| PropValue::Bool(
    x.attributes.italic
));
getter!(get_bold, |_b, _i, x, _t, _f| PropValue::Bool(
    x.attributes.bold
));
getter!(get_mirrored, |_b, _i, x, _t, _f| PropValue::Bool(
    x.attributes.mirrored
));
getter!(get_visible, |_b, _i, x, _t, _f| PropValue::Bool(x.visible));

clearing_setter!(set_italic, |_b, _i, x, _t, v, _f| {
    x.attributes.italic = as_bool(&ITALIC, &v)?;
    Ok(())
});
clearing_setter!(set_bold, |_b, _i, x, _t, v, _f| {
    x.attributes.bold = as_bool(&BOLD, &v)?;
    Ok(())
});
clearing_setter!(set_mirrored, |_b, _i, x, _t, v, _f| {
    x.attributes.mirrored = as_bool(&MIRRORED, &v)?;
    Ok(())
});
clearing_setter!(set_visible, |_b, _i, x, _t, v, _f| {
    x.visible = as_bool(&VISIBLE, &v)?;
    Ok(())
});

// Size.

getter!(get_width, |_b, _i, x, t, _f| length(size_of(&t, x).x));
getter!(get_height, |_b, _i, x, t, _f| length(size_of(&t, x).y));

/// The size a text takes, within `TEXT_MIN_SIZE_MM` and `TEXT_MAX_SIZE_MM`.
fn clamped(desc: &PropertyDesc, v: &PropValue) -> Result<i32, PropError> {
    let iu = length_iu(desc, v)?;
    let min = ki_round(TEXT_MIN_SIZE_MM * IU_PER_MM);
    let max = ki_round(TEXT_MAX_SIZE_MM * IU_PER_MM);
    Ok(iu.clamp(min, max))
}

clearing_setter!(set_width, |_b, _i, x, _t, v, _f| {
    let w = clamped(&WIDTH, &v)?;
    let h = x.attributes.size.y;
    x.set_text_size(Vector2I::new(w, h));
    Ok(())
});
clearing_setter!(set_height, |_b, _i, x, _t, v, _f| {
    let h = clamped(&HEIGHT, &v)?;
    let w = x.attributes.size.x;
    x.set_text_size(Vector2I::new(w, h));
    Ok(())
});

// Justification.

getter!(get_horizontal, |_b, _i, x, _t, _f| PropValue::Text(
    match x.attributes.h_align {
        HorizAlign::Left => HORIZONTAL[0],
        HorizAlign::Center => HORIZONTAL[1],
        HorizAlign::Right => HORIZONTAL[2],
    }
    .to_string()
));
getter!(get_vertical, |_b, _i, x, _t, _f| PropValue::Text(
    match x.attributes.v_align {
        VertAlign::Top => VERTICAL[0],
        VertAlign::Center => VERTICAL[1],
        VertAlign::Bottom => VERTICAL[2],
    }
    .to_string()
));

clearing_setter!(set_horizontal, |_b, _i, x, _t, v, _f| {
    x.attributes.h_align = match as_text(&HORIZONTAL_JUSTIFICATION, &v)? {
        "Left" => HorizAlign::Left,
        "Center" => HorizAlign::Center,
        "Right" => HorizAlign::Right,
        _ => {
            return Err(PropError::BadValue(format!(
                "Horizontal Justification takes one of {}",
                HORIZONTAL.join(", ")
            )));
        }
    };
    Ok(())
});
clearing_setter!(set_vertical, |_b, _i, x, _t, v, _f| {
    x.attributes.v_align = match as_text(&VERTICAL_JUSTIFICATION, &v)? {
        "Top" => VertAlign::Top,
        "Center" => VertAlign::Center,
        "Bottom" => VertAlign::Bottom,
        _ => {
            return Err(PropError::BadValue(format!(
                "Vertical Justification takes one of {}",
                VERTICAL.join(", ")
            )));
        }
    };
    Ok(())
});

/// `isField`: only a footprint's field can be hidden.
fn is_field(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Field(_))
}

pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    BASIC,
    CLASS,
    PropType::Angle,
    get_orientation,
)
.with_set(set_orientation);
pub static TEXT: PropertyDesc =
    PropertyDesc::new("Text", GROUP, CLASS, PropType::Text, get_text).with_set(set_text);
pub static FONT: PropertyDesc =
    PropertyDesc::new("Font", GROUP, CLASS, PropType::Text, get_font).with_set(set_font);
pub static AUTO_THICKNESS: PropertyDesc = PropertyDesc::new(
    "Auto Thickness",
    GROUP,
    CLASS,
    PropType::Bool,
    get_auto_thickness,
)
.with_set(set_auto_thickness);
pub static THICKNESS: PropertyDesc =
    PropertyDesc::new("Thickness", GROUP, CLASS, PropType::Length, get_thickness)
        .with_set(set_thickness);
pub static ITALIC: PropertyDesc =
    PropertyDesc::new("Italic", GROUP, CLASS, PropType::Bool, get_italic).with_set(set_italic);
pub static BOLD: PropertyDesc =
    PropertyDesc::new("Bold", GROUP, CLASS, PropType::Bool, get_bold).with_set(set_bold);
pub static MIRRORED: PropertyDesc =
    PropertyDesc::new("Mirrored", GROUP, CLASS, PropType::Bool, get_mirrored)
        .with_set(set_mirrored);
pub static VISIBLE: PropertyDesc =
    PropertyDesc::new("Visible", GROUP, CLASS, PropType::Bool, get_visible)
        .with_set(set_visible)
        .with_available(is_field, "the item is a footprint's field");
pub static WIDTH: PropertyDesc =
    PropertyDesc::new("Width", GROUP, CLASS, PropType::Length, get_width).with_set(set_width);
pub static HEIGHT: PropertyDesc =
    PropertyDesc::new("Height", GROUP, CLASS, PropType::Length, get_height).with_set(set_height);
pub static HORIZONTAL_JUSTIFICATION: PropertyDesc = PropertyDesc::new(
    "Horizontal Justification",
    GROUP,
    CLASS,
    PropType::Choice,
    get_horizontal,
)
.with_set(set_horizontal)
.with_choices(HORIZONTAL);
pub static VERTICAL_JUSTIFICATION: PropertyDesc = PropertyDesc::new(
    "Vertical Justification",
    GROUP,
    CLASS,
    PropType::Choice,
    get_vertical,
)
.with_set(set_vertical)
.with_choices(VERTICAL);

/// The properties `EDA_TEXT_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &ORIENTATION,
    &TEXT,
    &FONT,
    &AUTO_THICKNESS,
    &THICKNESS,
    &ITALIC,
    &BOLD,
    &MIRRORED,
    &VISIBLE,
    &WIDTH,
    &HEIGHT,
    &HORIZONTAL_JUSTIFICATION,
    &VERTICAL_JUSTIFICATION,
];
