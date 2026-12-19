// Ported from KiCad: pcbnew/pcb_dimension.cpp (DIMENSION_DESC, ALIGNED_DIMENSION_DESC, ORTHOGONAL_DIMENSION_DESC, RADIAL_DIMENSION_DESC, LEADER_DIMENSION_DESC, CENTER_DIMENSION_DESC, GetValueMode, ChangeValueMode, GetValueFieldText, ChangeValueFieldText, ChangeTextAngleDegrees, ChangeKeepTextAligned, SetStart), pcbnew/pcb_dimension.h (ChangeOverrideText, ChangePrefix, ChangeSuffix, ChangeArrowDirection, ChangeUnitsMode, ChangeUnitsFormat, ChangePrecision, ChangeSuppressZeroes, ChangeTextPositionMode, ChangeArrowLength, ChangeExtensionOffset, ChangeLineThickness, ChangeHeight, ChangeExtensionHeight, ChangeLeaderLength, ChangeTextBorder), pcbnew/constraints/constraint_utils.cpp (DimensionHasValueMode, DimensionValueMode) @ 2608f6001b
// Deliberate differences: a dimension whose value a driving constraint sets reads `Value` as its measured value, where KiCad formats the constraint's length; making a dimension driving, or setting a driving dimension's value, changes a constraint, another item, so it is refused until edit actions come (milestone 2). A file can give a units format or a text position no choice names; it reads as the number and is kept until a choice is set. The `EDA_TEXT` and `PCB_TEXT` properties a dimension inherits are the text's, and change the text alone, without `Update`, as KiCad's do. An orthogonal dimension and a centre mark list their text properties before their dimension properties, as KiCad's panel does, since neither class registers a group of its own.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The dimensions' properties, and their tables.

use lf_board::{
    ArrowDirection, Board, BoardItem, ConstraintAnchor, ConstraintMember, ConstraintType,
    Dimension, DimensionKind, ItemId,
};
use lf_geom::TransformTrs;

use crate::classes::board_item::{self, owner_transform};
use crate::classes::{eda_text, pcb_text};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_number, as_text, choice, length, size_iu};

const BASE: &str = "PCB_DIMENSION_BASE";
const ALIGNED: &str = "PCB_DIM_ALIGNED";
const RADIAL: &str = "PCB_DIM_RADIAL";
const LEADER: &str = "PCB_DIM_LEADER";
const GROUP: &str = "Dimension Properties";
const TEXT_GROUP: &str = "Text Properties";
/// Who brings a driving dimension's changes.
pub const DRIVING_OWNER: &str = "milestone 2: edit actions";

/// `ENUM_MAP<DIM_VALUE_MODE>`.
pub const VALUE_MODES: &[&str] = &["Driven", "Driving", "Arbitrary"];
/// `ENUM_MAP<DIM_UNITS_MODE>`, for `GetUnitsMode` 0 to 3.
pub const UNITS: &[&str] = &["Inches", "Mils", "Millimeters", "Automatic"];
/// `ENUM_MAP<DIM_UNITS_FORMAT>`.
pub const UNITS_FORMATS: &[&str] = &["1234.0", "1234.0 mm", "1234.0 (mm)"];
/// `ENUM_MAP<DIM_PRECISION>`.
pub const PRECISIONS: &[&str] = &[
    "0",
    "0.0",
    "0.00",
    "0.000",
    "0.0000",
    "0.00000",
    "0.00 in / 0 mils / 0.0 mm",
    "0.000 / 0 / 0.00",
    "0.0000 / 0.0 / 0.000",
    "0.00000 / 0.00 / 0.0000",
];
/// `ENUM_MAP<DIM_ARROW_DIRECTION>`.
pub const ARROW_DIRECTIONS: &[&str] = &["Inward", "Outward"];
/// `ENUM_MAP<DIM_TEXT_POSITION>`.
pub const TEXT_POSITIONS: &[&str] = &["Outside", "Inline", "Manual"];
/// `ENUM_MAP<DIM_TEXT_BORDER>`.
pub const TEXT_FRAMES: &[&str] = &["None", "Rectangle", "Circle"];

const INDICES: &[i32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

fn dim(item: &BoardItem) -> Option<&Dimension> {
    match item {
        BoardItem::Dimension(d) => Some(d),
        _ => None,
    }
}

fn kind_is(item: &BoardItem, f: impl FnOnce(DimensionKind) -> bool) -> bool {
    dim(item).is_some_and(|d| f(d.kind))
}

/// A setter of a dimension property: the change, then `Update`.
macro_rules! setter {
    ($name:ident, |$d:ident, $v:ident, $board:ident, $id:ident, $t:ident, $frame:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            $frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $t: Option<TransformTrs> = owner_transform($board, $id);
            let $d = match item {
                BoardItem::Dimension(d) => d,
                _ => return Err(board_item::unported(item)),
            };
            $body
            $d.update($t.as_ref());
            Ok(())
        }
    };
}

macro_rules! getter {
    ($name:ident, |$d:ident, $board:ident, $id:ident, $frame:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &BoardItem,
            $frame: &ResolvedFrame,
        ) -> PropValue {
            dim(item).map_or(PropValue::Unset, |$d| $body)
        }
    };
}

fn text(s: &str) -> PropValue {
    PropValue::Text(s.to_string())
}

/// The name `choices` gives `n`, or the number for one it doesn't name.
fn named(choices: &[&str], n: i32) -> PropValue {
    usize::try_from(n)
        .ok()
        .and_then(|i| choices.get(i))
        .map_or_else(|| PropValue::Text(n.to_string()), |c| text(c))
}

// Availability and writeability.

fn is_leader(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| k == DimensionKind::Leader)
}

fn is_not_leader(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| k != DimensionKind::Leader)
}

fn is_not_center(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| k != DimensionKind::Center)
}

/// `isMultiArrowDirection`: a `PCB_DIM_ALIGNED`, which an orthogonal dimension is too.
fn is_aligned(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| {
        matches!(k, DimensionKind::Aligned | DimensionKind::Orthogonal)
    })
}

fn is_radial(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| k == DimensionKind::Radial)
}

/// `DimensionHasValueMode`.
fn has_value_mode(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    kind_is(item, |k| {
        matches!(
            k,
            DimensionKind::Aligned | DimensionKind::Orthogonal | DimensionKind::Radial
        )
    })
}

/// `usesOverrideText`: a centre mark.
fn uses_override_text(b: &Board, id: &ItemId, item: &BoardItem) -> bool {
    !is_leader(b, id, item) && !has_value_mode(b, id, item)
}

/// `Value` is writable when the mode isn't driven.
fn value_writable(b: &Board, _: &ItemId, item: &BoardItem) -> bool {
    dim(item).is_some_and(|d| value_mode(b, d) != ValueMode::Driven)
}

/// `isTextOrientationWriteable`.
fn orientation_writable(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    dim(item).is_some_and(|d| !d.keep_text_aligned)
}

// The value mode.

/// `DIM_VALUE_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueMode {
    Driven,
    Driving,
    Arbitrary,
}

/// `DimensionValueMode`: driving when a driving fixed-length constraint holds exactly the
/// dimension's two ends, arbitrary when the text is overridden, otherwise driven.
fn value_mode(board: &Board, d: &Dimension) -> ValueMode {
    let ends = |members: &[ConstraintMember]| {
        let uuid = d.text.uuid;
        let is = |m: &ConstraintMember, a: ConstraintAnchor| Some(m.item) == uuid && m.anchor == a;
        members.len() == 2
            && ((is(&members[0], ConstraintAnchor::Start)
                && is(&members[1], ConstraintAnchor::End))
                || (is(&members[0], ConstraintAnchor::End)
                    && is(&members[1], ConstraintAnchor::Start)))
    };
    let driving = d.text.uuid.is_some()
        && board.items().any(|(_, item)| {
            matches!(item, BoardItem::Constraint(c)
                if c.constraint_type == ConstraintType::FixedLength && c.driving && ends(&c.members))
        });
    if driving {
        ValueMode::Driving
    } else if d.override_text_enabled {
        ValueMode::Arbitrary
    } else {
        ValueMode::Driven
    }
}

fn driving_refused() -> PropError {
    PropError::Unsupported(format!(
        "a driving dimension changes its constraint, which waits for {DRIVING_OWNER}"
    ))
}

// The dimension properties.

getter!(get_prefix, |d, _b, _i, _f| text(&d.prefix));
setter!(set_prefix, |d, v, _b, _i, _t, _f| {
    d.prefix = as_text(&PREFIX, &v)?.to_string();
});
getter!(get_suffix, |d, _b, _i, _f| text(&d.suffix));
setter!(set_suffix, |d, v, _b, _i, _t, _f| {
    d.suffix = as_text(&SUFFIX, &v)?.to_string();
});

getter!(get_override_text, |d, _b, _i, _f| text(&d.override_text));
// `ChangeOverrideText`: the override is turned on too.
setter!(set_override_text, |d, v, _b, _i, _t, _f| {
    d.override_text_enabled = true;
    d.override_text = as_text(&OVERRIDE_TEXT, &v)?.to_string();
});
setter!(set_leader_text, |d, v, _b, _i, _t, _f| {
    d.override_text_enabled = true;
    d.override_text = as_text(&LEADER_TEXT, &v)?.to_string();
});

getter!(get_value_mode, |d, board, _i, _f| text(
    VALUE_MODES[value_mode(board, d) as usize]
));
// `valueModeValidator`, then `ChangeValueMode`: the override is on for the arbitrary mode.
setter!(set_value_mode, |d, v, board, _i, _t, _f| {
    let mode = choice(
        &VALUE_MODE,
        &[ValueMode::Driven, ValueMode::Driving, ValueMode::Arbitrary],
        &v,
    )?;
    if mode == ValueMode::Driving && value_mode(board, d) != ValueMode::Driving {
        return Err(driving_refused());
    }
    d.override_text_enabled = mode == ValueMode::Arbitrary;
});

// `GetValueFieldText`: the override text in the arbitrary mode, else the measured value.
getter!(get_value, |d, board, _i, _f| match value_mode(board, d) {
    ValueMode::Arbitrary => text(&d.override_text),
    ValueMode::Driven | ValueMode::Driving => PropValue::Text(d.value_text()),
});
// `ChangeValueFieldText`: only the arbitrary mode keeps the text.
setter!(set_value, |d, v, board, _i, _t, _f| {
    let s = as_text(&VALUE, &v)?.to_string();
    match value_mode(board, d) {
        ValueMode::Arbitrary => d.override_text = s,
        ValueMode::Driving => return Err(driving_refused()),
        ValueMode::Driven => {}
    }
});

getter!(get_units, |d, _b, _i, _f| named(UNITS, d.units_mode()));
setter!(set_units, |d, v, _b, _i, _t, _f| {
    d.set_units_mode(choice(&UNITS_PROP, INDICES, &v)?);
});
getter!(get_units_format, |d, _b, _i, _f| named(
    UNITS_FORMATS,
    d.units_format
));
setter!(set_units_format, |d, v, _b, _i, _t, _f| {
    d.units_format = choice(&UNITS_FORMAT, INDICES, &v)?;
});
getter!(get_precision, |d, _b, _i, _f| named(
    PRECISIONS,
    d.precision
));
setter!(set_precision, |d, v, _b, _i, _t, _f| {
    d.precision = choice(&PRECISION, INDICES, &v)?;
});
getter!(get_suppress, |d, _b, _i, _f| PropValue::Bool(
    d.suppress_zeroes
));
setter!(set_suppress, |d, v, _b, _i, _t, _f| {
    d.suppress_zeroes = as_bool(&SUPPRESS_ZEROES, &v)?;
});
getter!(get_arrow_direction, |d, _b, _i, _f| text(
    match d.arrow_direction {
        ArrowDirection::Inward => "Inward",
        ArrowDirection::Outward => "Outward",
    }
));
setter!(set_arrow_direction, |d, v, _b, _i, _t, _f| {
    d.arrow_direction = choice(
        &ARROW_DIRECTION,
        &[ArrowDirection::Inward, ArrowDirection::Outward],
        &v,
    )?;
});

macro_rules! size {
    ($get:ident, $set:ident, $desc:ident, $field:ident) => {
        getter!($get, |d, _b, _i, _f| length(d.$field));
        setter!($set, |d, v, _b, _i, _t, _f| {
            d.$field = size_iu(&$desc, &v)?;
        });
    };
}

size!(
    get_line_thickness,
    set_line_thickness,
    LINE_THICKNESS,
    line_thickness
);
size!(
    get_arrow_length,
    set_arrow_length,
    ARROW_LENGTH,
    arrow_length
);
size!(
    get_extension_offset,
    set_extension_offset,
    EXTENSION_OFFSET,
    extension_offset
);
size!(
    get_leader_length,
    set_leader_length,
    LEADER_LENGTH,
    leader_length
);
size!(
    get_overshoot,
    set_overshoot,
    EXTENSION_OVERSHOOT,
    extension_height
);

// `GetHeight`: the crossbar's distance, which can be negative.
getter!(get_height, |d, _b, _i, _f| length(d.height));
setter!(set_height, |d, v, _b, _i, _t, _f| {
    d.height = crate::value::length_iu(&CROSSBAR_HEIGHT, &v)?;
});

getter!(get_text_frame, |d, _b, _i, _f| named(
    TEXT_FRAMES,
    d.text_border
));
setter!(set_text_frame, |d, v, _b, _i, _t, _f| {
    d.text_border = choice(&TEXT_FRAME, INDICES, &v)?;
});

// The text properties.

getter!(get_text_position, |d, _b, _i, _f| named(
    TEXT_POSITIONS,
    d.text_position
));
setter!(set_text_position, |d, v, _b, _i, _t, _f| {
    d.text_position = choice(&TEXT_POSITION, INDICES, &v)?;
});
getter!(get_keep_aligned, |d, _b, _i, _f| PropValue::Bool(
    d.keep_text_aligned
));
setter!(set_keep_aligned, |d, v, _b, _i, _t, _f| {
    d.keep_text_aligned = as_bool(&KEEP_ALIGNED, &v)?;
});
// `GetTextAngleDegrees`: `PCB_TEXT::GetTextAngle`, the board angle, which in a footprint is
// the library angle plus the footprint's turn.
getter!(get_orientation, |d, b, i, frame| PropValue::Number(
    frame.angle_to_frame(match owner_transform(b, i) {
        Some(t) => d.text.fp_text_angle(&t),
        None => d.text.text_angle(),
    })
));
// `ChangeTextAngleDegrees`: `SetTextAngle`, which takes a footprint's turn off, then
// `Update`.
setter!(set_orientation, |d, v, _b, _i, t, frame| {
    let degrees = as_number(&ORIENTATION, &v)?;
    if !degrees.is_finite() {
        return Err(PropError::BadValue(
            "Orientation takes a finite number".into(),
        ));
    }
    d.set_text_angle(t.as_ref(), frame.angle_from_frame(degrees));
});

pub static PREFIX: PropertyDesc =
    PropertyDesc::new("Prefix", GROUP, BASE, PropType::Text, get_prefix)
        .with_set(set_prefix)
        .with_available(is_not_leader, NOT_LEADER);
pub static SUFFIX: PropertyDesc =
    PropertyDesc::new("Suffix", GROUP, BASE, PropType::Text, get_suffix)
        .with_set(set_suffix)
        .with_available(is_not_leader, NOT_LEADER);
pub static OVERRIDE_TEXT: PropertyDesc = PropertyDesc::new(
    "Override Text",
    GROUP,
    BASE,
    PropType::Text,
    get_override_text,
)
.with_set(set_override_text)
.with_available(uses_override_text, "the dimension is a centre mark");
pub static VALUE_MODE: PropertyDesc =
    PropertyDesc::new("Value Mode", GROUP, BASE, PropType::Choice, get_value_mode)
        .with_set(set_value_mode)
        .with_choices(VALUE_MODES)
        .with_available(has_value_mode, VALUE_BEARING);
pub static VALUE: PropertyDesc = PropertyDesc::new("Value", GROUP, BASE, PropType::Text, get_value)
    .with_set(set_value)
    .with_available(has_value_mode, VALUE_BEARING)
    .with_writable(value_writable);
pub static LEADER_TEXT: PropertyDesc =
    PropertyDesc::new("Text", GROUP, BASE, PropType::Text, get_override_text)
        .with_set(set_leader_text)
        .with_available(is_leader, "the dimension is a leader");
pub static UNITS_PROP: PropertyDesc =
    PropertyDesc::new("Units", GROUP, BASE, PropType::Choice, get_units)
        .with_set(set_units)
        .with_choices(UNITS)
        .with_available(is_not_leader, NOT_LEADER);
pub static UNITS_FORMAT: PropertyDesc = PropertyDesc::new(
    "Units Format",
    GROUP,
    BASE,
    PropType::Choice,
    get_units_format,
)
.with_set(set_units_format)
.with_choices(UNITS_FORMATS)
.with_available(is_not_leader, NOT_LEADER);
pub static PRECISION: PropertyDesc =
    PropertyDesc::new("Precision", GROUP, BASE, PropType::Choice, get_precision)
        .with_set(set_precision)
        .with_choices(PRECISIONS)
        .with_available(is_not_leader, NOT_LEADER);
pub static SUPPRESS_ZEROES: PropertyDesc = PropertyDesc::new(
    "Suppress Trailing Zeroes",
    GROUP,
    BASE,
    PropType::Bool,
    get_suppress,
)
.with_set(set_suppress)
.with_available(is_not_leader, NOT_LEADER);
pub static ARROW_DIRECTION: PropertyDesc = PropertyDesc::new(
    "Arrow Direction",
    GROUP,
    BASE,
    PropType::Choice,
    get_arrow_direction,
)
.with_set(set_arrow_direction)
.with_choices(ARROW_DIRECTIONS)
.with_available(is_aligned, ALIGNED_WORDS);
pub static LINE_THICKNESS: PropertyDesc = PropertyDesc::new(
    "Line Thickness",
    GROUP,
    BASE,
    PropType::Length,
    get_line_thickness,
)
.with_set(set_line_thickness);
pub static ARROW_LENGTH: PropertyDesc = PropertyDesc::new(
    "Arrow Length",
    GROUP,
    BASE,
    PropType::Length,
    get_arrow_length,
)
.with_set(set_arrow_length)
.with_available(is_not_center, NOT_CENTER);
pub static EXTENSION_OFFSET: PropertyDesc = PropertyDesc::new(
    "Extension Line Offset",
    GROUP,
    BASE,
    PropType::Length,
    get_extension_offset,
)
.with_set(set_extension_offset)
.with_available(is_not_center, NOT_CENTER);
pub static CROSSBAR_HEIGHT: PropertyDesc = PropertyDesc::new(
    "Crossbar Height",
    GROUP,
    ALIGNED,
    PropType::Length,
    get_height,
)
.with_set(set_height)
.with_available(is_aligned, ALIGNED_WORDS);
pub static EXTENSION_OVERSHOOT: PropertyDesc = PropertyDesc::new(
    "Extension Line Overshoot",
    GROUP,
    ALIGNED,
    PropType::Length,
    get_overshoot,
)
.with_set(set_overshoot)
.with_available(is_aligned, ALIGNED_WORDS);
pub static LEADER_LENGTH: PropertyDesc = PropertyDesc::new(
    "Leader Length",
    GROUP,
    RADIAL,
    PropType::Length,
    get_leader_length,
)
.with_set(set_leader_length)
.with_available(is_radial, "the dimension is radial");
pub static TEXT_FRAME: PropertyDesc = PropertyDesc::new(
    "Text Frame",
    GROUP,
    LEADER,
    PropType::Choice,
    get_text_frame,
)
.with_set(set_text_frame)
.with_choices(TEXT_FRAMES)
.with_available(is_leader, "the dimension is a leader");
pub static TEXT_POSITION: PropertyDesc = PropertyDesc::new(
    "Text Position",
    TEXT_GROUP,
    BASE,
    PropType::Choice,
    get_text_position,
)
.with_set(set_text_position)
.with_choices(TEXT_POSITIONS)
.with_available(is_not_leader, NOT_LEADER);
pub static KEEP_ALIGNED: PropertyDesc = PropertyDesc::new(
    "Keep Aligned with Dimension",
    TEXT_GROUP,
    BASE,
    PropType::Bool,
    get_keep_aligned,
)
.with_set(set_keep_aligned);
pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    TEXT_GROUP,
    BASE,
    PropType::Angle,
    get_orientation,
)
.with_set(set_orientation)
.with_writable(orientation_writable);

const NOT_LEADER: &str = "the dimension isn't a leader";
const NOT_CENTER: &str = "the dimension isn't a centre mark";
const VALUE_BEARING: &str = "the dimension is aligned, orthogonal or radial";
const ALIGNED_WORDS: &str = "the dimension is aligned or orthogonal";

/// The properties the dimension classes' `_DESC` blocks register, in their order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &PREFIX,
    &SUFFIX,
    &OVERRIDE_TEXT,
    &VALUE_MODE,
    &VALUE,
    &LEADER_TEXT,
    &UNITS_PROP,
    &UNITS_FORMAT,
    &PRECISION,
    &SUPPRESS_ZEROES,
    &ARROW_DIRECTION,
    &LINE_THICKNESS,
    &ARROW_LENGTH,
    &EXTENSION_OFFSET,
    &TEXT_POSITION,
    &KEEP_ALIGNED,
    &ORIENTATION,
    &CROSSBAR_HEIGHT,
    &EXTENSION_OVERSHOOT,
    &LEADER_LENGTH,
    &TEXT_FRAME,
];

/// The `EDA_TEXT` and `PCB_TEXT` properties a dimension shows, in KiCad's panel order.
const TEXT_PROPERTIES: [&PropertyDesc; 11] = [
    &eda_text::FONT,
    &eda_text::AUTO_THICKNESS,
    &eda_text::THICKNESS,
    &eda_text::ITALIC,
    &eda_text::BOLD,
    &eda_text::MIRRORED,
    &eda_text::VISIBLE,
    &eda_text::WIDTH,
    &eda_text::HEIGHT,
    &eda_text::HORIZONTAL_JUSTIFICATION,
    &pcb_text::KEEP_UPRIGHT,
];

/// An aligned, radial or leader dimension's properties, in KiCad's panel order;
/// each class's own show only for it.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &PREFIX,
    &SUFFIX,
    &OVERRIDE_TEXT,
    &VALUE_MODE,
    &VALUE,
    &LEADER_TEXT,
    &UNITS_PROP,
    &UNITS_FORMAT,
    &PRECISION,
    &SUPPRESS_ZEROES,
    &ARROW_DIRECTION,
    &LINE_THICKNESS,
    &ARROW_LENGTH,
    &EXTENSION_OFFSET,
    &CROSSBAR_HEIGHT,
    &EXTENSION_OVERSHOOT,
    &LEADER_LENGTH,
    &TEXT_FRAME,
    TEXT_PROPERTIES[0],
    TEXT_PROPERTIES[1],
    TEXT_PROPERTIES[2],
    TEXT_PROPERTIES[3],
    TEXT_PROPERTIES[4],
    TEXT_PROPERTIES[5],
    TEXT_PROPERTIES[6],
    TEXT_PROPERTIES[7],
    TEXT_PROPERTIES[8],
    TEXT_PROPERTIES[9],
    TEXT_PROPERTIES[10],
    &TEXT_POSITION,
    &KEEP_ALIGNED,
    &ORIENTATION,
];

/// An orthogonal dimension's or a centre mark's properties, in KiCad's panel order: the class
/// registers no group of its own, so the text group, which its first base uses first, comes
/// first.
pub static TEXT_FIRST_TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    TEXT_PROPERTIES[0],
    TEXT_PROPERTIES[1],
    TEXT_PROPERTIES[2],
    TEXT_PROPERTIES[3],
    TEXT_PROPERTIES[4],
    TEXT_PROPERTIES[5],
    TEXT_PROPERTIES[6],
    TEXT_PROPERTIES[7],
    TEXT_PROPERTIES[8],
    TEXT_PROPERTIES[9],
    TEXT_PROPERTIES[10],
    &TEXT_POSITION,
    &KEEP_ALIGNED,
    &ORIENTATION,
    &PREFIX,
    &SUFFIX,
    &OVERRIDE_TEXT,
    &VALUE_MODE,
    &VALUE,
    &LEADER_TEXT,
    &UNITS_PROP,
    &UNITS_FORMAT,
    &PRECISION,
    &SUPPRESS_ZEROES,
    &ARROW_DIRECTION,
    &LINE_THICKNESS,
    &ARROW_LENGTH,
    &EXTENSION_OFFSET,
    &CROSSBAR_HEIGHT,
    &EXTENSION_OVERSHOOT,
];

/// The table for a dimension of this kind.
pub fn table(kind: DimensionKind) -> &'static [&'static PropertyDesc] {
    match kind {
        DimensionKind::Center | DimensionKind::Orthogonal => TEXT_FIRST_TABLE,
        _ => TABLE,
    }
}
