// Ported from KiCad: include/properties/property.h (PROPERTY_BASE: name, group, display, choices, availability and writeability functions), common/properties/property_mgr.cpp (PROPERTY_MANAGER::IsAvailableFor, IsWriteableFor) @ 2608f6001b
// Deliberate differences: a property is a static description with plain functions, not a registered C++ object: its owner class is named as text, its value type is one of a few kinds that carry their unit (`PropType`), and the getter and setter work on a `BoardItem` and the coordinate frame of the request. KiCad's validators run inside the setter, which refuses a bad value with a message.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a property is: its name, group, type and choices, when it shows and when it can be
//! written, and how it is read and set.

use std::fmt;

use lf_board::{Board, BoardItem, ItemId};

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
    /// The unit `get_item` reports with a value of this type.
    pub fn unit(self) -> Option<&'static str> {
        match self {
            PropType::Length | PropType::Coord => Some("mm"),
            PropType::Angle => Some("deg"),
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
    /// The availability rule in plain words, when the property doesn't always show.
    pub shown_when: Option<&'static str>,
    /// `PROPERTY_BASE::Available`: whether the property shows for this item now.
    pub available: Rule,
    /// `PROPERTY_BASE::Writeable`: whether it can be written for this item now.
    pub writable: Rule,
    pub get: Getter,
    /// `None` for a read-only property (`NO_SETTER`).
    pub set: Option<Setter>,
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
            shown_when: None,
            available: always,
            writable: always,
            get,
            set: None,
        }
    }

    pub const fn with_set(mut self, set: Setter) -> PropertyDesc {
        self.set = Some(set);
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

    /// Whether the property can be written for this item now: it has a setter and its rule
    /// allows it.
    pub fn is_writable(&self, board: &Board, id: &ItemId, item: &BoardItem) -> bool {
        self.set.is_some() && (self.writable)(board, id, item)
    }

    /// Sets the property on `item` as KiCad's panel does: refused when it isn't shown. A value
    /// equal to the one the property reports now, as `get_item` writes it, is no change: the
    /// setter isn't called, as the panel calls a setter only for a value the user edits, so it
    /// is accepted even for a read-only property. Any other value is refused when the property
    /// has no setter or isn't writable for the item now, and otherwise the setter runs.
    pub fn apply(
        &self,
        board: &Board,
        id: &ItemId,
        item: &mut BoardItem,
        value: PropValue,
        frame: &ResolvedFrame,
    ) -> Result<(), PropError> {
        if !(self.available)(board, id, item) {
            return Err(PropError::NotShown);
        }
        if value.display() == (self.get)(board, id, item, frame).display() {
            return Ok(());
        }
        let Some(set) = self.set.filter(|_| (self.writable)(board, id, item)) else {
            return Err(PropError::ReadOnly);
        };
        set(board, id, item, value, frame)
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
