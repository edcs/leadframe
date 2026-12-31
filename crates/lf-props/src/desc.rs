// Ported from KiCad: include/properties/property.h (PROPERTY_BASE: name, group, display, choices, availability and writeability functions), common/properties/property_mgr.cpp (PROPERTY_MANAGER::IsAvailableFor, IsWriteableFor) @ 97647cd
// Deliberate differences: a property is a static description with plain functions, not a registered C++ object: its owner class is named as text, its value type is one of a few kinds that carry their unit (`PropType`), and the getter and setter work on a `BoardItem` and the coordinate frame of the request. KiCad's validators run inside the setter, which refuses a bad value with a message.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a property is: its name, group, type and choices, when it shows and when it can be
//! written, and how it is read and set.

use std::collections::BTreeMap;
use std::fmt;

use lf_board::{Board, BoardItem, ItemId, PcbLayerId};

use crate::frame::ResolvedFrame;
use crate::value::PropValue;

/// A property's kind of value. Lengths and coordinates are millimetres and angles degrees, in
/// the request's frame; the rest have no unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropType {
    /// A size (`PT_SIZE`).
    Length,
    /// A coordinate (`PT_COORD`), in the frame.
    Coord,
    /// An angle in degrees (`PT_DEGREE`, `PT_DECIDEGREE`, `EDA_ANGLE`).
    Angle,
    /// An area in square millimetres (`PT_AREA`).
    Area,
    Int,
    Float,
    /// `PT_RATIO`.
    Ratio,
    Bool,
    Text,
    /// One of `choices`, as KiCad's `ENUM_MAP` names them.
    Choice,
    /// A layer by its canonical name (`F.Cu`).
    Layer,
    LayerSet,
    /// A net by its name; the empty name is no net.
    Net,
    Color,
}

impl PropType {
    /// The name `describe_properties` gives the type.
    pub fn name(self) -> &'static str {
        match self {
            PropType::Length => "length",
            PropType::Coord => "coord",
            PropType::Angle => "angle",
            PropType::Area => "area",
            PropType::Int => "int",
            PropType::Float => "float",
            PropType::Ratio => "ratio",
            PropType::Bool => "bool",
            PropType::Text => "text",
            PropType::Choice => "choice",
            PropType::Layer => "layer",
            PropType::LayerSet => "layerset",
            PropType::Net => "net",
            PropType::Color => "color",
        }
    }

    /// The unit `get_item` reports with a value of this type.
    pub fn unit(self) -> Option<&'static str> {
        match self {
            PropType::Length | PropType::Coord => Some("mm"),
            PropType::Angle => Some("deg"),
            PropType::Area => Some("mm2"),
            _ => None,
        }
    }
}

/// Why a property can't be set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropError {
    /// The property has no setter, or isn't writable for this item now.
    ReadOnly,
    /// The property isn't shown for this item now.
    NotShown,
    /// The value isn't one the property takes; the message says why.
    BadValue(String),
    /// The change needs something Leadframe doesn't do yet; the message says what.
    Unsupported(String),
    /// The value names a net the board doesn't have. The command decides: it refuses the
    /// change, or adds the net and sets it again.
    UnknownNet(String),
}

impl fmt::Display for PropError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            PropError::ReadOnly => write!(f, "the property is read-only"),
            PropError::NotShown => write!(f, "the property isn't shown for this item"),
            PropError::BadValue(m) | PropError::Unsupported(m) => write!(f, "{m}"),
            PropError::UnknownNet(name) => write!(f, "the board has no net named {name}"),
        }
    }
}

impl std::error::Error for PropError {}

/// Whether a property shows, or can be written, for an item.
pub type Rule = fn(&Board, &ItemId, &BoardItem) -> bool;
/// Reads a property's value from an item, in the frame.
pub type Getter = fn(&Board, &ItemId, &BoardItem, &ResolvedFrame) -> PropValue;
/// Sets a property's value on an item (a copy, to be committed), given in the frame.
pub type Setter =
    fn(&Board, &ItemId, &mut BoardItem, PropValue, &ResolvedFrame) -> Result<(), PropError>;

/// Items other than the one being set that a property's setter changes, by id: each is a
/// clone of the board's item, to be committed with the item. A footprint's `Position`,
/// `Orientation` and `Layer` move its children, and its field properties set its fields'
/// text, as `FOOTPRINT::SetPosition`, `SetOrientation`, `Flip` and `SetReference` do.
pub type Linked = BTreeMap<ItemId, BoardItem>;
/// A setter that changes other items too, which it reads from `Linked` before the board, so
/// that a second change sees the first.
pub type LinkedSetter = fn(
    &Board,
    &ItemId,
    &mut BoardItem,
    PropValue,
    &ResolvedFrame,
    &mut Linked,
) -> Result<(), PropError>;

/// One property as a class's `_DESC` block registers it.
#[derive(Clone, Copy)]
pub struct PropertyDesc {
    /// KiCad's name, as its Properties panel shows it, e.g. `Width`.
    pub name: &'static str,
    /// KiCad's group; `Basic Properties` for a property registered without one.
    pub group: &'static str,
    /// The C++ class that registers it, e.g. `PCB_TRACK`.
    pub class: &'static str,
    pub ty: PropType,
    /// The names a `Choice` takes, in KiCad's order.
    pub choices: &'static [&'static str],
    /// For a `Layer`: the choices are the board's enabled copper layers, as the setter takes
    /// only those; otherwise they are its enabled layers, or `choices` when that lists some.
    pub copper_layers: bool,
    /// For a `Layer`: the choices are the board's enabled documentation layers
    /// (`DocumentationLayers`), as a drill map may be on no other.
    pub documentation_layers: bool,
    /// The availability rule in plain words, when the property doesn't always show.
    pub shown_when: Option<&'static str>,
    /// `PROPERTY_BASE::Available`: whether the property shows for this item now.
    pub available: Rule,
    /// `PROPERTY_BASE::Writeable`: whether it can be written for this item now.
    pub writable: Rule,
    pub get: Getter,
    /// `None` for a read-only property (`NO_SETTER`), or one whose setter changes other items.
    pub set: Option<Setter>,
    /// The setter of a property that changes other items too.
    pub set_linked: Option<LinkedSetter>,
}

/// A rule that always holds.
pub fn always(_: &Board, _: &ItemId, _: &BoardItem) -> bool {
    true
}

impl PropertyDesc {
    /// A property that always shows and is read-only until given a setter.
    pub const fn new(
        name: &'static str,
        group: &'static str,
        class: &'static str,
        ty: PropType,
        get: Getter,
    ) -> PropertyDesc {
        PropertyDesc {
            name,
            group,
            class,
            ty,
            choices: &[],
            copper_layers: false,
            documentation_layers: false,
            shown_when: None,
            available: always,
            writable: always,
            get,
            set: None,
            set_linked: None,
        }
    }

    pub const fn with_set(mut self, set: Setter) -> PropertyDesc {
        self.set = Some(set);
        self
    }

    pub const fn with_set_linked(mut self, set: LinkedSetter) -> PropertyDesc {
        self.set_linked = Some(set);
        self
    }

    pub const fn with_copper_layers(mut self) -> PropertyDesc {
        self.copper_layers = true;
        self
    }

    pub const fn with_documentation_layers(mut self) -> PropertyDesc {
        self.documentation_layers = true;
        self
    }

    pub const fn with_choices(mut self, choices: &'static [&'static str]) -> PropertyDesc {
        self.choices = choices;
        self
    }

    /// `SetAvailableFunc`, with the rule in words for `describe_properties`.
    pub const fn with_available(mut self, rule: Rule, words: &'static str) -> PropertyDesc {
        self.available = rule;
        self.shown_when = Some(words);
        self
    }

    /// `SetWriteableFunc`.
    pub const fn with_writable(mut self, rule: Rule) -> PropertyDesc {
        self.writable = rule;
        self
    }

    /// The names the property takes on this board: a `Choice`'s own; a `Layer`'s own when it
    /// lists some, else the board's enabled layers in KiCad's UI order (copper from the front
    /// to the back, then the technical and user layers), only the copper ones for a property
    /// that takes copper layers and only the documentation layers for one that takes those. A
    /// layer property also takes the item's `current` layer, which is listed last when the rest
    /// doesn't have it, as `SetLayer` accepts an item's own layer whether or not the board
    /// enables it. Empty for any other type, a net included:
    /// `list_nets` gives those. This is the one rule: the setters accept exactly these.
    pub fn choices_on(&self, board: &Board, current: Option<PcbLayerId>) -> Vec<String> {
        let mut names: Vec<String> = match self.ty {
            PropType::Choice => return self.choices.iter().map(|c| c.to_string()).collect(),
            PropType::Layer if !self.choices.is_empty() => {
                self.choices.iter().map(|c| c.to_string()).collect()
            }
            PropType::Layer => {
                let mut layers = board.layers.cu_stack();
                if !self.copper_layers {
                    layers.extend(board.layers.tech_and_user_order());
                }
                if self.documentation_layers {
                    layers.retain(|l| lf_board::is_documentation_layer(*l));
                }
                layers.into_iter().map(|id| id.name()).collect()
            }
            _ => return Vec::new(),
        };
        if let Some(current) = current.map(PcbLayerId::name)
            && !names.contains(&current)
        {
            names.push(current);
        }
        names
    }

    /// Whether the property can be written for this item now: it has a setter and its rule
    /// allows it.
    pub fn is_writable(&self, board: &Board, id: &ItemId, item: &BoardItem) -> bool {
        (self.set.is_some() || self.set_linked.is_some()) && (self.writable)(board, id, item)
    }

    /// Whether the property's setter changes other items too, so it must be set with
    /// [`PropertyDesc::apply_linked`].
    pub fn is_linked(&self) -> bool {
        self.set_linked.is_some()
    }

    /// Sets the property on `item` as KiCad's panel does: refused when it isn't shown. A value
    /// equal to the one the property reports now, as `get_item` writes it, is no change: the
    /// setter isn't called, as the panel calls a setter only for a value the user edits, so it
    /// is accepted even for a read-only property. Any other value is refused when the property
    /// has no setter or isn't writable for the item now, and otherwise the setter runs.
    ///
    /// A property whose setter changes other items too is refused with `Unsupported` for a
    /// changed value; [`PropertyDesc::apply_linked`] sets it.
    pub fn apply(
        &self,
        board: &Board,
        id: &ItemId,
        item: &mut BoardItem,
        value: PropValue,
        frame: &ResolvedFrame,
    ) -> Result<(), PropError> {
        // A read-only property refuses a change as `ReadOnly` whether it is linked or not;
        // `apply_linked` gives that answer.
        if self.is_linked()
            && self.differs(board, id, item, &value, frame)?
            && (self.writable)(board, id, item)
        {
            return Err(PropError::Unsupported(format!(
                "{} changes other items too; set it with apply_linked",
                self.name
            )));
        }
        self.apply_linked(board, id, item, value, frame, &mut Linked::new())
    }

    /// As [`PropertyDesc::apply`], with the other items the setter changes put in `linked`.
    /// A command calls it for each property of an item in turn with the same `linked`, then
    /// commits the item and every item in `linked`.
    pub fn apply_linked(
        &self,
        board: &Board,
        id: &ItemId,
        item: &mut BoardItem,
        value: PropValue,
        frame: &ResolvedFrame,
        linked: &mut Linked,
    ) -> Result<(), PropError> {
        if !self.differs(board, id, item, &value, frame)? {
            return Ok(());
        }
        if !(self.writable)(board, id, item) {
            return Err(PropError::ReadOnly);
        }
        match (self.set, self.set_linked) {
            (Some(set), _) => set(board, id, item, value, frame),
            (None, Some(set)) => set(board, id, item, value, frame, linked),
            (None, None) => Err(PropError::ReadOnly),
        }
    }

    /// Refused when the property isn't shown; otherwise whether `value` differs from the one
    /// it reports now.
    fn differs(
        &self,
        board: &Board,
        id: &ItemId,
        item: &BoardItem,
        value: &PropValue,
        frame: &ResolvedFrame,
    ) -> Result<bool, PropError> {
        if !(self.available)(board, id, item) {
            return Err(PropError::NotShown);
        }
        Ok(value.display_as(self.ty) != (self.get)(board, id, item, frame).display_as(self.ty))
    }
}

impl fmt::Debug for PropertyDesc {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("PropertyDesc")
            .field("name", &self.name)
            .field("group", &self.group)
            .field("class", &self.class)
            .field("ty", &self.ty)
            .finish_non_exhaustive()
    }
}
