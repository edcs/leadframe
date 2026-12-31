// Ported from KiCad: pcbnew/footprint.cpp (FOOTPRINT_DESC, SetLayerAndFlip, GetFootprintType, SetFootprintType, GetComponentClassAsString), pcbnew/footprint.h (SetOrientationDegrees, GetOrientationDegrees, GetScaleX, GetScaleY, SetReference, GetReferenceAsString, GetFPIDAsString, GetLibDescription, GetKeywords, SetHeight, GetHeight, SetBoardOnly, SetExcludedFromPosFiles, SetExcludedFromBOM, SetExcludedFromSim, SetDNP, SetAllowMissingCourtyard, SetLocalClearance, SetLocalSolderPasteMargin, SetLocalSolderPasteMarginRatio, SetLocalZoneConnection), pcbnew/pcb_footprint_field_property.h (PCB_FOOTPRINT_FIELD_PROPERTY), pcbnew/component_classes/component_class_manager.cpp (GetFullClassNameForConstituents) @ 97647cd
// Deliberate differences: KiCad's `SetPosition`, `SetOrientation` and `Flip` move the footprint's children with it; here the setters of `Position X`, `Position Y`, `Orientation` and `Layer` change the footprint alone, and `footprint_children` works out the children afterwards, through lf-board's footprint transforms on a scratch board, so a command commits them with the footprint. A position out of the board's range is refused there, not by the setter. `Scale X` and `Scale Y` are read; a different scale is refused until rescaling comes with the footprint editor, as `OnFootprintRescaled` isn't ported. The field properties (`Reference`, `Value`, `Datasheet`, `Description`) set the field's text, which is another item, so they are set through `apply_linked`; a footprint without the field reads it as empty and refuses a change. `Component Class` is the footprint's own classes joined as KiCad names a composite class; classes that custom rules assign wait for custom rules. A footprint's user fields are its dynamic properties (`GetDynamicProperties`), not in the tables: [`user_fields`] names them and [`set_user_field`] sets one. A user field named as a property in the footprint's table isn't one, so the name always means that property, and custom properties are left out. A board here is never a footprint holder, so every property shows.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `FOOTPRINT`'s properties, the footprint table, and the children a footprint's change moves.

use lf_board::footprint::{
    FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM, FP_EXCLUDE_FROM_POS_FILES, FP_EXCLUDE_FROM_SIM,
    FP_SMD, FP_THROUGH_HOLE, cmp_no_case,
};
use lf_board::{Board, BoardError, BoardItem, Footprint, ItemId};
use lf_geom::{EdaAngle, FlipDirection};

use crate::classes::board_item::{self, BASIC, layer_value, parse_layer};
use crate::classes::pad::ZONE_CONNECTIONS;
use crate::desc::{Linked, PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, angle, as_angle, as_bool, as_number, as_text, choice, choice_name, length,
    optional_length, optional_length_iu, size_iu,
};

const CLASS: &str = "FOOTPRINT";
const FIELDS: &str = "Fields";
const PROPERTIES_GROUP: &str = "Footprint Properties";
const ATTRIBUTES: &str = "Attributes";
const OVERRIDES: &str = "Overrides";
/// Who brings a change of a footprint's scale.
pub const SCALE_OWNER: &str = "the footprint editor";

/// The layers a footprint can be placed on.
pub const FOOTPRINT_LAYERS: &[&str] = &["F.Cu", "B.Cu"];
/// `ENUM_MAP<FOOTPRINT_TYPE>`.
pub const FOOTPRINT_TYPES: &[&str] = &["Through hole", "SMD", "Unspecified"];
const FOOTPRINT_TYPE_BITS: &[u32] = &[FP_THROUGH_HOLE, FP_SMD, 0];
const ZONE_CONNECTION_VALUES: &[i32] = &[-1, 0, 1, 2, 3];

fn footprint(item: &BoardItem) -> Option<&Footprint> {
    match item {
        BoardItem::Footprint(fp) => Some(fp),
        _ => None,
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Footprint) -> PropValue) -> PropValue {
    footprint(item).map_or(PropValue::Unset, f)
}

fn footprint_mut(item: &mut BoardItem) -> Result<&mut Footprint, PropError> {
    match item {
        BoardItem::Footprint(fp) => Ok(fp),
        _ => Err(board_item::unported(item)),
    }
}

macro_rules! getter {
    ($name:ident, |$fp:ident, $frame:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name(_: &Board, _: &ItemId, item: &BoardItem, $frame: &ResolvedFrame) -> PropValue {
            read(item, |$fp| $body)
        }
    };
}

macro_rules! setter {
    ($name:ident, |$fp:ident, $v:ident, $frame:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            $frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $fp = footprint_mut(item)?;
            $body
            Ok(())
        }
    };
}

fn board_error(e: BoardError) -> PropError {
    match e {
        BoardError::OutOfRange { .. } => PropError::BadValue(e.to_string()),
        e => PropError::Unsupported(e.to_string()),
    }
}

/// Every child a footprint lists.
fn children(fp: &Footprint) -> impl Iterator<Item = &ItemId> {
    fp.fields
        .iter()
        .chain(&fp.drawings)
        .chain(&fp.pads)
        .chain(&fp.zones)
        .chain(&fp.points)
        .chain(&fp.groups)
}

/// A board holding only the footprint `fp` as `id` and its children, each as `linked` has it
/// or else as `board` has it, for lf-board's footprint transforms to work on.
fn scratch(
    board: &Board,
    id: &ItemId,
    fp: &Footprint,
    linked: &Linked,
) -> Result<Board, PropError> {
    let mut b = Board::new(board.header.clone());
    b.layers = board.layers.clone();
    b.design_settings = board.design_settings.clone();
    b.add_item(*id, BoardItem::Footprint(Box::new(fp.clone())))
        .map_err(board_error)?;
    for child in children(fp) {
        if let Some(item) = linked.get(child).or_else(|| board.item(child)) {
            b.add_owned_item(*child, item.clone())
                .map_err(board_error)?;
        }
    }
    Ok(b)
}

/// The children a footprint's change moves: from the board's footprint `id` to `new`, the
/// footprint's clone after its properties are set, replays `Flip` (when the layer changed),
/// `SetOrientation` and `SetPosition` on a scratch board, starting from each child as `linked`
/// has it (a field whose text was set) or else as the board has it, and puts each child that
/// moved into `linked`.
///
/// A command calls it once per footprint, after setting all that footprint's
/// properties with the same `linked`, as it calls `check_pad` for a pad. It then commits one
/// set: the footprint and every item in `linked`. The footprint itself goes into `linked` only
/// after this call, so `linked` must not hold `id` when it runs (a debug build asserts it).
pub fn footprint_children(
    board: &Board,
    id: &ItemId,
    new: &BoardItem,
    linked: &mut Linked,
) -> Result<(), PropError> {
    debug_assert!(
        !linked.contains_key(id),
        "footprint_children runs once per footprint, before the footprint goes into linked"
    );
    let Some(BoardItem::Footprint(old)) = board.item(id) else {
        return Err(PropError::Unsupported(format!(
            "item {id} isn't a footprint"
        )));
    };
    let new = footprint(new)
        .ok_or_else(|| PropError::Unsupported(format!("item {id} isn't a footprint")))?;
    let mut b = scratch(board, id, old, linked)?;
    if new.layer != old.layer {
        b.flip_footprint(id, old.position(), FlipDirection::LeftRight)
            .map_err(board_error)?;
    }
    let now = |b: &Board| match b.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.transform,
        _ => unreachable!("the scratch board holds the footprint"),
    };
    if now(&b).rotate != new.orientation() {
        b.set_footprint_orientation(id, new.orientation())
            .map_err(board_error)?;
    }
    if now(&b).translate != new.position() {
        b.set_footprint_position(id, new.position())
            .map_err(board_error)?;
    }
    for child in children(old) {
        let Some(after) = b.item(child) else {
            continue;
        };
        if linked.get(child).or_else(|| board.item(child)) != Some(after) {
            linked.insert(*child, after.clone());
        }
    }
    Ok(())
}

// The basic properties.

getter!(get_layer, |fp, _f| layer_value(Some(fp.layer)));

/// `SetLayerAndFlip`: a different side flips the footprint left to right about its position.
/// The footprint's own state is taken from the flip on a scratch board; its children follow
/// in `footprint_children`.
fn set_layer(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(&LAYER, board, &v, board_item::layer(item))?;
    let fp = footprint_mut(item)?;
    if layer == fp.layer {
        return Ok(());
    }
    let mut b = scratch(board, id, fp, &Linked::new())?;
    b.flip_footprint(id, fp.position(), FlipDirection::LeftRight)
        .map_err(board_error)?;
    if let Some(BoardItem::Footprint(flipped)) = b.item(id) {
        *fp = (**flipped).clone();
    }
    Ok(())
}

getter!(get_orientation, |fp, frame| angle(frame, fp.orientation()));
// `SetOrientationDegrees`: stored in `(-180, 180]`.
setter!(set_orientation, |fp, v, frame| {
    let mut a: EdaAngle = as_angle(&ORIENTATION, frame, &v)?;
    a.normalize180();
    fp.transform.rotate = a;
});

getter!(get_scale_x, |fp, _f| PropValue::Number(
    fp.transform.scale_x
));
getter!(get_scale_y, |fp, _f| PropValue::Number(
    fp.transform.scale_y
));

fn refuse_scale(
    _: &Board,
    _: &ItemId,
    _: &mut BoardItem,
    _: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    Err(PropError::Unsupported(format!(
        "rescaling a footprint waits for {SCALE_OWNER}"
    )))
}

// The fields.

/// The id of the footprint's field named `name`.
fn field_id(board: &Board, fp: &Footprint, name: &str) -> Option<ItemId> {
    fp.fields
        .iter()
        .find(|f| matches!(board.item(f), Some(BoardItem::Field(field)) if field.name() == name))
        .copied()
}

/// `GetField( name )->GetText()`, or empty with no such field.
fn field_text(board: &Board, item: &BoardItem, name: &str) -> PropValue {
    read(item, |fp| {
        PropValue::Text(
            field_id(board, fp, name)
                .and_then(|id| match board.item(&id) {
                    Some(BoardItem::Field(f)) => Some(f.text.text.text.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
        )
    })
}

/// `GetDynamicProperties`: the footprint's user fields, the dynamic properties of its `Fields`
/// group, as each name with the field's id, sorted by name without regard to case. A name the
/// footprint's table has is left out, and of two fields of one name the first stands, as
/// `GetField` finds it. Empty for any other item.
pub fn user_fields(board: &Board, item: &BoardItem) -> Vec<(String, ItemId)> {
    let Some(fp) = footprint(item) else {
        return Vec::new();
    };
    let mut fields: Vec<(String, ItemId)> = Vec::new();
    for id in &fp.fields {
        let Some(BoardItem::Field(field)) = board.item(id) else {
            continue;
        };
        let name = field.name();
        if !field.is_mandatory()
            && !TABLE.iter().any(|d| d.name == name)
            && !fields.iter().any(|(n, _)| *n == name)
        {
            fields.push((name, *id));
        }
    }
    fields.sort_by(|a, b| cmp_no_case(&a.0, &b.0));
    fields
}

/// The text of the field `id`, as `linked` has it or else as the board does.
pub fn user_field_text(board: &Board, id: &ItemId, linked: &Linked) -> String {
    match linked.get(id).or_else(|| board.item(id)) {
        Some(BoardItem::Field(f)) => f.text.text.text.clone(),
        _ => String::new(),
    }
}

/// `PCB_FOOTPRINT_FIELD_PROPERTY::setter`, for a footprint that has the field.
pub fn set_user_field(
    board: &Board,
    item: &BoardItem,
    name: &str,
    text: &str,
    linked: &mut Linked,
) -> Result<(), PropError> {
    if user_fields(board, item).iter().any(|(n, _)| n == name) {
        set_field_text(board, item, name, text, linked)
    } else {
        Err(PropError::NotShown)
    }
}

/// `GetField( name )->SetText( text )`, on the field's clone in `linked`. Like
/// `EDA_TEXT::SetText`, it clears the render cache.
fn set_field_text(
    board: &Board,
    item: &BoardItem,
    name: &str,
    text: &str,
    linked: &mut Linked,
) -> Result<(), PropError> {
    let fp = footprint(item).ok_or_else(|| board_item::unported(item))?;
    let id = field_id(board, fp, name)
        .ok_or_else(|| PropError::Unsupported(format!("the footprint has no {name} field")))?;
    let mut field = match linked.get(&id).or_else(|| board.item(&id)) {
        Some(f) => f.clone(),
        None => return Err(PropError::Unsupported(format!("no item with id {id}"))),
    };
    if let BoardItem::Field(f) = &mut field {
        f.text.text.text = text.to_string();
        f.text.text.render_cache = None;
    }
    linked.insert(id, field);
    Ok(())
}

macro_rules! field_property {
    ($get:ident, $set:ident, $desc:ident, $name:literal) => {
        fn $get(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            field_text(board, item, $name)
        }
        fn $set(
            board: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
            linked: &mut Linked,
        ) -> Result<(), PropError> {
            let text = as_text(&$desc, &v)?.to_string();
            set_field_text(board, item, $name, &text, linked)
        }
    };
}

field_property!(get_reference, set_reference, REFERENCE, "Reference");
field_property!(get_value, set_value, VALUE, "Value");
field_property!(get_datasheet, set_datasheet, DATASHEET, "Datasheet");
field_property!(get_description, set_description, DESCRIPTION, "Description");

// The footprint's library properties.

getter!(get_library_link, |fp, _f| PropValue::Text(fp.fpid.format()));
getter!(get_library_description, |fp, _f| PropValue::Text(
    fp.lib_description.clone()
));
getter!(get_keywords, |fp, _f| PropValue::Text(fp.keywords.clone()));
getter!(get_height, |fp, _f| length(fp.height));
setter!(set_height, |fp, v, _f| {
    fp.height = size_iu(&HEIGHT, &v)?;
});
// `GetComponentClassAsString`: the classes sorted and joined with commas.
getter!(get_component_class, |fp, _f| {
    let mut names = fp.component_classes.clone();
    names.sort();
    names.dedup();
    PropValue::Text(names.join(","))
});

// The attributes.

// `GetFootprintType`: SMD wins over through hole.
getter!(get_footprint_type, |fp, _f| {
    let bits = if fp.attributes & FP_SMD != 0 {
        FP_SMD
    } else if fp.attributes & FP_THROUGH_HOLE != 0 {
        FP_THROUGH_HOLE
    } else {
        0
    };
    choice_name(FOOTPRINT_TYPES, FOOTPRINT_TYPE_BITS, &bits)
});
setter!(set_footprint_type, |fp, v, _f| {
    let bits = choice(&FOOTPRINT_TYPE, FOOTPRINT_TYPE_BITS, &v)?;
    fp.attributes = (fp.attributes & !(FP_THROUGH_HOLE | FP_SMD)) | bits;
});

macro_rules! attribute {
    ($get:ident, $set:ident, $desc:ident, $bit:ident) => {
        getter!($get, |fp, _f| PropValue::Bool(fp.attributes & $bit != 0));
        setter!($set, |fp, v, _f| {
            if as_bool(&$desc, &v)? {
                fp.attributes |= $bit;
            } else {
                fp.attributes &= !$bit;
            }
        });
    };
}

attribute!(
    get_board_only,
    set_board_only,
    NOT_IN_SCHEMATIC,
    FP_BOARD_ONLY
);
attribute!(
    get_no_pos,
    set_no_pos,
    EXCLUDE_FROM_POS_FILES,
    FP_EXCLUDE_FROM_POS_FILES
);
attribute!(
    get_no_bom,
    set_no_bom,
    EXCLUDE_FROM_BOM,
    FP_EXCLUDE_FROM_BOM
);
attribute!(
    get_no_sim,
    set_no_sim,
    EXCLUDE_FROM_SIM,
    FP_EXCLUDE_FROM_SIM
);
attribute!(get_dnp, set_dnp, DO_NOT_POPULATE, FP_DNP);

// The overrides.

getter!(get_courtyard, |fp, _f| PropValue::Bool(
    fp.allow_missing_courtyard
));
setter!(set_courtyard, |fp, v, _f| {
    fp.allow_missing_courtyard = as_bool(&EXEMPT_FROM_COURTYARD, &v)?;
});
getter!(get_clearance, |fp, _f| optional_length(fp.local_clearance));
setter!(set_clearance, |fp, v, _f| {
    fp.local_clearance = optional_length_iu(&CLEARANCE, &v)?;
});
getter!(get_paste_margin, |fp, _f| optional_length(
    fp.local_solder_paste_margin
));
setter!(set_paste_margin, |fp, v, _f| {
    fp.local_solder_paste_margin = optional_length_iu(&SOLDERPASTE_MARGIN, &v)?;
});
getter!(get_paste_ratio, |fp, _f| fp
    .local_solder_paste_margin_ratio
    .map_or(PropValue::Unset, PropValue::Number));
setter!(set_paste_ratio, |fp, v, _f| {
    fp.local_solder_paste_margin_ratio = match v {
        PropValue::Unset => None,
        v => Some(as_number(&SOLDERPASTE_RATIO, &v)?),
    };
});
getter!(get_zone_connection, |fp, _f| choice_name(
    ZONE_CONNECTIONS,
    ZONE_CONNECTION_VALUES,
    &fp.zone_connection
));
setter!(set_zone_connection, |fp, v, _f| {
    fp.zone_connection = choice(&ZONE_CONNECTION, ZONE_CONNECTION_VALUES, &v)?;
});

/// Replaces `BOARD_ITEM`'s `Layer`: the front or the back.
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Layer", BASIC, CLASS, PropType::Layer, get_layer)
        .with_set(set_layer)
        .with_choices(FOOTPRINT_LAYERS);
pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    BASIC,
    CLASS,
    PropType::Angle,
    get_orientation,
)
.with_set(set_orientation);
pub static SCALE_X: PropertyDesc =
    PropertyDesc::new("Scale X", BASIC, CLASS, PropType::Float, get_scale_x).with_set(refuse_scale);
pub static SCALE_Y: PropertyDesc =
    PropertyDesc::new("Scale Y", BASIC, CLASS, PropType::Float, get_scale_y).with_set(refuse_scale);

pub static REFERENCE: PropertyDesc =
    PropertyDesc::new("Reference", FIELDS, CLASS, PropType::Text, get_reference)
        .with_set_linked(set_reference);
pub static VALUE: PropertyDesc =
    PropertyDesc::new("Value", FIELDS, CLASS, PropType::Text, get_value).with_set_linked(set_value);
pub static DATASHEET: PropertyDesc =
    PropertyDesc::new("Datasheet", FIELDS, CLASS, PropType::Text, get_datasheet)
        .with_set_linked(set_datasheet);
pub static DESCRIPTION: PropertyDesc = PropertyDesc::new(
    "Description",
    FIELDS,
    CLASS,
    PropType::Text,
    get_description,
)
.with_set_linked(set_description);

pub static LIBRARY_LINK: PropertyDesc = PropertyDesc::new(
    "Library Link",
    PROPERTIES_GROUP,
    CLASS,
    PropType::Text,
    get_library_link,
);
pub static LIBRARY_DESCRIPTION: PropertyDesc = PropertyDesc::new(
    "Library Description",
    PROPERTIES_GROUP,
    CLASS,
    PropType::Text,
    get_library_description,
);
pub static KEYWORDS: PropertyDesc = PropertyDesc::new(
    "Keywords",
    PROPERTIES_GROUP,
    CLASS,
    PropType::Text,
    get_keywords,
);
pub static HEIGHT: PropertyDesc = PropertyDesc::new(
    "Height",
    PROPERTIES_GROUP,
    CLASS,
    PropType::Length,
    get_height,
)
.with_set(set_height);
pub static COMPONENT_CLASS: PropertyDesc = PropertyDesc::new(
    "Component Class",
    PROPERTIES_GROUP,
    CLASS,
    PropType::Text,
    get_component_class,
);

pub static FOOTPRINT_TYPE: PropertyDesc = PropertyDesc::new(
    "Footprint Type",
    ATTRIBUTES,
    CLASS,
    PropType::Choice,
    get_footprint_type,
)
.with_set(set_footprint_type)
.with_choices(FOOTPRINT_TYPES);
pub static NOT_IN_SCHEMATIC: PropertyDesc = PropertyDesc::new(
    "Not in Schematic",
    ATTRIBUTES,
    CLASS,
    PropType::Bool,
    get_board_only,
)
.with_set(set_board_only);
pub static EXCLUDE_FROM_POS_FILES: PropertyDesc = PropertyDesc::new(
    "Exclude From Position Files",
    ATTRIBUTES,
    CLASS,
    PropType::Bool,
    get_no_pos,
)
.with_set(set_no_pos);
pub static EXCLUDE_FROM_BOM: PropertyDesc = PropertyDesc::new(
    "Exclude From Bill of Materials",
    ATTRIBUTES,
    CLASS,
    PropType::Bool,
    get_no_bom,
)
.with_set(set_no_bom);
pub static EXCLUDE_FROM_SIM: PropertyDesc = PropertyDesc::new(
    "Exclude From Simulation",
    ATTRIBUTES,
    CLASS,
    PropType::Bool,
    get_no_sim,
)
.with_set(set_no_sim);
pub static DO_NOT_POPULATE: PropertyDesc = PropertyDesc::new(
    "Do not Populate",
    ATTRIBUTES,
    CLASS,
    PropType::Bool,
    get_dnp,
)
.with_set(set_dnp);

pub static EXEMPT_FROM_COURTYARD: PropertyDesc = PropertyDesc::new(
    "Exempt From Courtyard Requirement",
    OVERRIDES,
    CLASS,
    PropType::Bool,
    get_courtyard,
)
.with_set(set_courtyard);
pub static CLEARANCE: PropertyDesc = PropertyDesc::new(
    "Clearance Override",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_clearance,
)
.with_set(set_clearance);
pub static SOLDERPASTE_MARGIN: PropertyDesc = PropertyDesc::new(
    "Solderpaste Margin Override",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_paste_margin,
)
.with_set(set_paste_margin);
pub static SOLDERPASTE_RATIO: PropertyDesc = PropertyDesc::new(
    "Solderpaste Margin Ratio Override",
    OVERRIDES,
    CLASS,
    PropType::Ratio,
    get_paste_ratio,
)
.with_set(set_paste_ratio);
pub static ZONE_CONNECTION: PropertyDesc = PropertyDesc::new(
    "Zone Connection Style",
    OVERRIDES,
    CLASS,
    PropType::Choice,
    get_zone_connection,
)
.with_set(set_zone_connection)
.with_choices(ZONE_CONNECTIONS);

/// The properties `FOOTPRINT_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &LAYER,
    &ORIENTATION,
    &SCALE_X,
    &SCALE_Y,
    &REFERENCE,
    &VALUE,
    &DATASHEET,
    &DESCRIPTION,
    &LIBRARY_LINK,
    &LIBRARY_DESCRIPTION,
    &KEYWORDS,
    &HEIGHT,
    &COMPONENT_CLASS,
    &FOOTPRINT_TYPE,
    &NOT_IN_SCHEMATIC,
    &EXCLUDE_FROM_POS_FILES,
    &EXCLUDE_FROM_BOM,
    &EXCLUDE_FROM_SIM,
    &DO_NOT_POPULATE,
    &EXEMPT_FROM_COURTYARD,
    &CLEARANCE,
    &SOLDERPASTE_MARGIN,
    &SOLDERPASTE_RATIO,
    &ZONE_CONNECTION,
];

/// A footprint's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &LAYER,
    &ORIENTATION,
    &SCALE_X,
    &SCALE_Y,
    &REFERENCE,
    &VALUE,
    &DATASHEET,
    &DESCRIPTION,
    &LIBRARY_LINK,
    &LIBRARY_DESCRIPTION,
    &KEYWORDS,
    &HEIGHT,
    &COMPONENT_CLASS,
    &FOOTPRINT_TYPE,
    &NOT_IN_SCHEMATIC,
    &EXCLUDE_FROM_POS_FILES,
    &EXCLUDE_FROM_BOM,
    &EXCLUDE_FROM_SIM,
    &DO_NOT_POPULATE,
    &EXEMPT_FROM_COURTYARD,
    &CLEARANCE,
    &SOLDERPASTE_MARGIN,
    &SOLDERPASTE_RATIO,
    &ZONE_CONNECTION,
];
