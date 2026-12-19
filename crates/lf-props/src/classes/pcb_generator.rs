// Ported from KiCad: pcbnew/pcb_generator.h (GetPosition, SetPosition), pcbnew/generators/pcb_via_stack.cpp (PCB_VIA_STACK_DESC, GetNetCode), pcbnew/generators/pcb_via_stack.h (GetStartLayer, GetEndLayer, GetStyle, GetUseNetclass, GetViaSize, GetViaDrill, GetPitch, IsFilled, IsCapped), pcbnew/generators/pcb_via_stitch.cpp (PCB_VIA_STITCH_DESC, GetPosition, GetViaSize, GetViaDrill) @ 2608f6001b
// Deliberate differences: `PCB_GENERATOR_DESC` is compiled out in KiCad (`GENERATOR_ORDER` is never defined), so a generator has only its own class's properties and `BOARD_ITEM`'s. A via stitching area's properties are read, and a change to any of them, or to its position, is refused until zones and fills come (project 5): its vias are placed again from them, which isn't ported. A via stack's properties are read-only, as in KiCad; with no member on a net, its net reads as none (KiCad falls back to the net it stored, which the file doesn't keep). A tuning pattern's properties wait for length tuning (project 7), so a tuning pattern lists only `BOARD_ITEM`'s.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The generators' properties: a microvia stack's and a via stitching area's.

use lf_board::{Board, BoardItem, Generator, GeneratorKind, GeneratorValue, ItemId, PcbLayerId};
use lf_geom::Vector2I;

use crate::classes::board_item::{self, BASIC};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::PropValue;

const STACK: &str = "PCB_VIA_STACK";
const STITCH: &str = "PCB_VIA_STITCH";
const STACK_GROUP: &str = "Microvia Stack Properties";
/// Who brings a change to a via stitching area.
pub const STITCH_OWNER: &str = "project 5: zones and fills";

/// `ENUM_MAP<VIA_STACK_STYLE>`.
pub const STACK_STYLES: &[&str] = &["Stacked", "Staggered"];
/// `ENUM_MAP<PCB_VIA_STITCH_LAYOUT>`.
pub const STITCH_LAYOUTS: &[&str] = &["Plain grid", "Staggered grid", "Poisson disk"];
/// `ENUM_MAP<PCB_VIA_STITCH_MODE>`.
pub const STITCH_MODES: &[&str] = &["Stitch", "Guard"];

fn value<'a>(g: &'a Generator, key: &str) -> Option<&'a GeneratorValue> {
    g.properties.get(key)
}

fn number(g: &Generator, key: &str) -> f64 {
    match value(g, key) {
        Some(GeneratorValue::Number(n)) => *n,
        _ => 0.0,
    }
}

fn flag(g: &Generator, key: &str) -> bool {
    matches!(value(g, key), Some(GeneratorValue::Bool(true)))
}

fn text<'a>(g: &'a Generator, key: &str) -> &'a str {
    match value(g, key) {
        Some(GeneratorValue::Text(t)) => t,
        _ => "",
    }
}

fn origin(g: &Generator) -> Vector2I {
    match value(g, "origin") {
        Some(GeneratorValue::Point(p)) => *p,
        _ => Vector2I::default(),
    }
}

/// `GetPosition`: the origin, or for a via stitching area the first vertex of its outline.
pub(crate) fn position(g: &Generator) -> Option<Vector2I> {
    if g.kind == GeneratorKind::ViaStitch
        && let Some(GeneratorValue::Chain(chain)) = value(g, "outline")
        && let Some(p) = chain.points.first()
    {
        return Some(*p);
    }
    Some(origin(g))
}

/// `PCB_GENERATOR::SetPosition`: the origin.
pub(crate) fn set_position(g: &mut Generator, p: Vector2I) -> Result<(), PropError> {
    if g.kind == GeneratorKind::ViaStitch {
        return Err(stitch_refused());
    }
    g.properties
        .insert("origin".into(), GeneratorValue::Point(p));
    Ok(())
}

fn stitch_refused() -> PropError {
    PropError::Unsupported(format!(
        "changing a via stitching area waits for {STITCH_OWNER}"
    ))
}

fn read(
    item: &BoardItem,
    kind: GeneratorKind,
    f: impl FnOnce(&Generator) -> PropValue,
) -> PropValue {
    match item {
        BoardItem::Generator(g) if g.kind == kind => f(g),
        _ => PropValue::Unset,
    }
}

fn is(item: &BoardItem, kind: GeneratorKind) -> bool {
    matches!(item, BoardItem::Generator(g) if g.kind == kind)
}

fn iu(g: &Generator, key: &str) -> PropValue {
    PropValue::Number(number(g, key) / lf_geom::IU_PER_MM)
}

macro_rules! stack_getter {
    ($name:ident, |$g:ident, $board:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name($board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            read(item, GeneratorKind::ViaStack, |$g| $body)
        }
    };
}

macro_rules! stitch_getter {
    ($name:ident, |$g:ident| $body:expr) => {
        fn $name(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            read(item, GeneratorKind::ViaStitch, |$g| $body)
        }
    };
}

fn layer_name(name: &str) -> PropValue {
    PropValue::Text(PcbLayerId::from_name(name).map_or_else(|| name.to_string(), |l| l.name()))
}

stack_getter!(get_start_layer, |g, _b| layer_name(text(g, "start_layer")));
stack_getter!(get_end_layer, |g, _b| layer_name(text(g, "end_layer")));
stack_getter!(get_style, |g, _b| PropValue::Text(
    STACK_STYLES[usize::from(text(g, "style") == "staggered")].to_string()
));
// `GetNetCode`: the first member on a net's.
stack_getter!(get_stack_net, |g, board| PropValue::Text(
    g.members
        .iter()
        .find_map(|m| board
            .item(m)
            .filter(|i| is_connected(i))
            .map(|i| i.net().unwrap_or_default()))
        .unwrap_or_default()
        .to_string()
));
stack_getter!(get_use_netclass, |g, _b| PropValue::Bool(flag(
    g,
    "use_netclass"
)));
stack_getter!(get_via_diameter, |g, _b| iu(g, "via_size"));
stack_getter!(get_via_hole, |g, _b| iu(g, "via_drill"));
stack_getter!(get_stack_pitch, |g, _b| iu(g, "pitch"));
stack_getter!(get_filled, |g, _b| PropValue::Bool(flag(g, "filled")));
stack_getter!(get_capped, |g, _b| PropValue::Bool(flag(g, "capped")));

/// A `BOARD_CONNECTED_ITEM`.
fn is_connected(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Pad(_)
            | BoardItem::Track(_)
            | BoardItem::Arc(_)
            | BoardItem::Via(_)
            | BoardItem::Shape(_)
            | BoardItem::Zone(_)
            | BoardItem::TextBox(_)
    )
}

fn staggered(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Generator(g)
        if g.kind == GeneratorKind::ViaStack && text(g, "style") == "staggered")
}

/// The via template's `GetWidth( ALL_LAYERS )` and `GetDrillValue`, never below zero.
fn template(g: &Generator) -> Option<&lf_board::Via> {
    g.templates.iter().find(|(k, _)| k == "via").map(|(_, v)| v)
}

stitch_getter!(get_size, |g| template(g).map_or(PropValue::Unset, |v| {
    crate::value::length(v.width(PcbLayerId::F_CU))
}));
/// `GetDrillValue`, with the board's default net class, never below zero.
fn get_drill(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    let class = &board.design_settings.net_settings.default_netclass;
    read(item, GeneratorKind::ViaStitch, |g| {
        template(g).map_or(PropValue::Unset, |v| {
            crate::value::length(
                v.drill_value((class.via_drill, class.microvia_drill))
                    .max(0),
            )
        })
    })
}
stitch_getter!(get_stitch_pitch, |g| iu(g, "pitch"));
stitch_getter!(get_layout, |g| choice_at(
    STITCH_LAYOUTS,
    number(g, "layout")
));
stitch_getter!(get_mode, |g| choice_at(STITCH_MODES, number(g, "mode")));
stitch_getter!(get_seed, |g| PropValue::Number(number(g, "seed")));
stitch_getter!(get_stitch_net, |g| PropValue::Text(
    text(g, "net_name").to_string()
));
stitch_getter!(get_guarded_net, |g| PropValue::Text(
    text(g, "guarded_net_name").to_string()
));

fn choice_at(choices: &[&str], n: f64) -> PropValue {
    choices
        .get(n as usize)
        .filter(|_| n >= 0.0)
        .map_or(PropValue::Unset, |c| PropValue::Text((*c).to_string()))
}

fn refuse_stitch(
    _: &Board,
    _: &ItemId,
    _: &mut BoardItem,
    _: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    Err(stitch_refused())
}

fn stitching(item: &BoardItem) -> bool {
    is(item, GeneratorKind::ViaStitch)
}

fn stitch_mode(item: &BoardItem) -> f64 {
    match item {
        BoardItem::Generator(g) => number(g, "mode"),
        _ => 0.0,
    }
}

/// Shown in the stitch mode.
fn stitch_mode_shown(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    !stitching(item) || stitch_mode(item) == 0.0
}

/// Shown in the stitch mode with the Poisson disk layout.
fn seed_shown(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    match item {
        BoardItem::Generator(g) if g.kind == GeneratorKind::ViaStitch => {
            number(g, "mode") == 0.0 && number(g, "layout") == 2.0
        }
        _ => true,
    }
}

/// Shown in the guard mode.
fn guard_shown(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    !stitching(item) || stitch_mode(item) == 1.0
}

pub static STACK_NET: PropertyDesc =
    PropertyDesc::new("Net", BASIC, STACK, PropType::Net, get_stack_net);
pub static START_LAYER: PropertyDesc = PropertyDesc::new(
    "Start Layer",
    STACK_GROUP,
    STACK,
    PropType::Layer,
    get_start_layer,
);
pub static END_LAYER: PropertyDesc = PropertyDesc::new(
    "End Layer",
    STACK_GROUP,
    STACK,
    PropType::Layer,
    get_end_layer,
);
pub static STYLE: PropertyDesc =
    PropertyDesc::new("Style", STACK_GROUP, STACK, PropType::Choice, get_style)
        .with_choices(STACK_STYLES);
pub static USE_NETCLASS: PropertyDesc = PropertyDesc::new(
    "Use Netclass Values",
    STACK_GROUP,
    STACK,
    PropType::Bool,
    get_use_netclass,
);
pub static VIA_DIAMETER: PropertyDesc = PropertyDesc::new(
    "Via Diameter",
    STACK_GROUP,
    STACK,
    PropType::Length,
    get_via_diameter,
);
pub static VIA_HOLE: PropertyDesc = PropertyDesc::new(
    "Via Hole",
    STACK_GROUP,
    STACK,
    PropType::Length,
    get_via_hole,
);
pub static STACK_PITCH: PropertyDesc = PropertyDesc::new(
    "Pitch",
    STACK_GROUP,
    STACK,
    PropType::Length,
    get_stack_pitch,
)
.with_available(staggered, "the stack is staggered");
pub static FILLED: PropertyDesc = PropertyDesc::new(
    "Copper-filled",
    STACK_GROUP,
    STACK,
    PropType::Bool,
    get_filled,
);
pub static CAPPED: PropertyDesc =
    PropertyDesc::new("Capped", STACK_GROUP, STACK, PropType::Bool, get_capped);

pub static SIZE: PropertyDesc =
    PropertyDesc::new("Size", BASIC, STITCH, PropType::Length, get_size).with_set(refuse_stitch);
pub static DRILL: PropertyDesc =
    PropertyDesc::new("Drill", BASIC, STITCH, PropType::Length, get_drill).with_set(refuse_stitch);
pub static STITCH_PITCH: PropertyDesc =
    PropertyDesc::new("Pitch", BASIC, STITCH, PropType::Length, get_stitch_pitch)
        .with_set(refuse_stitch);
pub static LAYOUT: PropertyDesc =
    PropertyDesc::new("Layout", BASIC, STITCH, PropType::Choice, get_layout)
        .with_set(refuse_stitch)
        .with_choices(STITCH_LAYOUTS)
        .with_available(stitch_mode_shown, "the mode is Stitch");
pub static MODE: PropertyDesc =
    PropertyDesc::new("Mode", BASIC, STITCH, PropType::Choice, get_mode)
        .with_set(refuse_stitch)
        .with_choices(STITCH_MODES);
pub static SEED: PropertyDesc = PropertyDesc::new("Seed", BASIC, STITCH, PropType::Int, get_seed)
    .with_set(refuse_stitch)
    .with_available(seed_shown, "the mode is Stitch and the layout Poisson disk");
pub static STITCH_NET: PropertyDesc =
    PropertyDesc::new("Net", BASIC, STITCH, PropType::Net, get_stitch_net).with_set(refuse_stitch);
pub static GUARDED_NET: PropertyDesc =
    PropertyDesc::new("Guarded Net", BASIC, STITCH, PropType::Net, get_guarded_net)
        .with_set(refuse_stitch)
        .with_available(guard_shown, "the mode is Guard");

/// The properties `PCB_VIA_STACK_DESC` and `PCB_VIA_STITCH_DESC` register, in their order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &START_LAYER,
    &END_LAYER,
    &STYLE,
    &STACK_NET,
    &USE_NETCLASS,
    &VIA_DIAMETER,
    &VIA_HOLE,
    &STACK_PITCH,
    &FILLED,
    &CAPPED,
    &SIZE,
    &DRILL,
    &STITCH_PITCH,
    &LAYOUT,
    &MODE,
    &SEED,
    &STITCH_NET,
    &GUARDED_NET,
];

/// A microvia stack's properties, in KiCad's panel order.
pub static STACK_TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &STACK_NET,
    &START_LAYER,
    &END_LAYER,
    &STYLE,
    &USE_NETCLASS,
    &VIA_DIAMETER,
    &VIA_HOLE,
    &STACK_PITCH,
    &FILLED,
    &CAPPED,
];

/// A via stitching area's properties, in KiCad's panel order.
pub static STITCH_TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &SIZE,
    &DRILL,
    &STITCH_PITCH,
    &LAYOUT,
    &MODE,
    &SEED,
    &STITCH_NET,
    &GUARDED_NET,
];

/// A tuning pattern's properties: only `BOARD_ITEM`'s it doesn't mask, until length tuning
/// comes.
pub static TUNING_TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
];

/// The table for a generator of this kind.
pub fn table(kind: GeneratorKind) -> &'static [&'static PropertyDesc] {
    match kind {
        GeneratorKind::ViaStack => STACK_TABLE,
        GeneratorKind::ViaStitch => STITCH_TABLE,
        GeneratorKind::TuningPattern => TUNING_TABLE,
    }
}
