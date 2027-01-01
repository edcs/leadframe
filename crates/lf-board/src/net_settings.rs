// Ported from KiCad: common/project/net_settings.cpp (NET_SETTINGS::NET_SETTINGS's classes, net_colors, net_chain_classes, net_chain_netclasses, netclass_assignments and netclass_patterns lambdas, saveNetclass, readNetClass, operator==, CopyFrom, the netclass, assignment, pattern, chain and colour setters and getters, RenameNetPathPrefix, RenameNets, GetEffectiveNetClass, makeEffectiveNetclass, addMissingDefaults), include/project/net_settings.h (SetNetChainClass, GetNetChainClass, SetNetChainNetclass, GetNetChainNetclass, HasChainPatternAssignments), common/netclass.cpp (NETCLASS::GetName of a composite), common/eda_pattern_match.cpp (EDA_COMBINED_MATCHER in CTX_NETCLASS) @ 97647cd
// Deliberate differences: the settings are a value, not a settings object holding a JSON cache: `to_json` and `from_json` stand for `Store` and `Load`, and `copy_from` is a clone that drops the chain-derived patterns. The classes are kept in one list, the default class first and the rest by name, as KiCad writes them. A net's effective class is worked out each time it is asked for, so there are no caches to clear; it is an `EffectiveClass` with every value resolved and the names of the classes it came from, not a `NETCLASS` with per-value parents. Patterns are compiled with the `regex` crate, which lacks the look-around and back-references of wxRegEx's advanced syntax: such a pattern matches nothing, as an invalid one does in KiCad. Schematic widths are kept in mils as the file gives them. Colours are eight bits a channel.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A project's net classes, the rules that give each net its classes, and the net colours.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use lf_geom::{iu_to_mm, mm_to_iu};

use crate::css_color::{self, Rgba, UNSPECIFIED};
use crate::net_bus::for_each_bus_member;
use crate::project::NetClass;

/// `NET_CHAIN_SOURCE`: which editor derived a chain pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NetChainSource {
    Schematic,
    Board,
}

/// `NET_SETTINGS`.
#[derive(Debug, Clone)]
pub struct NetSettings {
    /// `m_defaultNetClass` then `m_netClasses`: the default class first, the others by name.
    /// A list built by hand may hold them in any order; the last entry of a name wins, and a
    /// list without a default class has KiCad's built-in one.
    pub classes: Vec<NetClass>,
    /// `m_netClassPatternAssignments`: `(class, pattern)` pairs, in order, bus patterns
    /// expanded to one pattern a member.
    pub patterns: Vec<(String, String)>,
    /// `m_netClassLabelAssignments`: a net name to the classes assigned to it, sorted and
    /// unique.
    pub assignments: BTreeMap<String, Vec<String>>,
    /// `m_netColorAssignments`: a net name to the colour the board draws it in.
    pub net_colors: BTreeMap<String, Rgba>,
    /// `m_netChainClasses`: a net chain to its class.
    pub net_chain_classes: BTreeMap<String, String>,
    /// `m_netChainNetClasses`: a net chain to the net class its nets take.
    pub net_chain_netclasses: BTreeMap<String, String>,
    /// `m_netClassChainPatternAssignments`: patterns derived from the chains, by the editor
    /// that derived them. Not saved, and not compared.
    pub chain_patterns: BTreeMap<NetChainSource, Vec<(String, String)>>,
}

impl Default for NetSettings {
    /// `NET_SETTINGS::NET_SETTINGS`: the built-in default class and nothing else.
    fn default() -> NetSettings {
        NetSettings {
            classes: vec![NetClass::new_default()],
            patterns: Vec::new(),
            assignments: BTreeMap::new(),
            net_colors: BTreeMap::new(),
            net_chain_classes: BTreeMap::new(),
            net_chain_netclasses: BTreeMap::new(),
            chain_patterns: BTreeMap::new(),
        }
    }
}

/// The priority of a class a file gives none: `NETCLASS`'s constructor sets `-1`.
const UNSET_PRIORITY: i32 = -1;

/// The priority of an implicit class (one an assignment or pattern names but the project
/// doesn't configure): more than any configured class, less than the default class.
const IMPLICIT_PRIORITY: i32 = i32::MAX - 1;

/// A net's effective class: `GetEffectiveNetClass`'s answer, with every value resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveClass {
    /// `GetName`: the class's name, or a composite's constituents joined by commas.
    pub name: String,
    /// The classes the values came from, in priority order (the first wins a value), the
    /// default class last when it fills a value no other sets.
    pub constituents: Vec<String>,
    pub clearance: i32,
    pub track_width: i32,
    pub via_diameter: i32,
    pub via_drill: i32,
    pub microvia_diameter: i32,
    pub microvia_drill: i32,
    pub diff_pair_width: i32,
    pub diff_pair_gap: i32,
    /// Only the default class has one by default, and the default doesn't fill it in.
    pub diff_pair_via_gap: Option<i32>,
    /// Schematic wire width, mils.
    pub wire_width: i32,
    /// Schematic bus width, mils.
    pub bus_width: i32,
    pub line_style: Option<i32>,
    /// `COLOR4D::UNSPECIFIED` when no constituent but the default class sets it.
    pub pcb_color: Rgba,
    pub schematic_color: Rgba,
    pub tuning_profile: String,
}

impl EffectiveClass {
    /// The class's board colour, or `None`.
    pub fn pcb_color(&self) -> Option<Rgba> {
        (self.pcb_color != UNSPECIFIED).then_some(self.pcb_color)
    }

    /// One class's values: `netclassPtrs.size() == 1`, the class itself.
    fn of(class: &NetClass) -> EffectiveClass {
        let colour = |c: Rgba| if class.is_default() { UNSPECIFIED } else { c };
        EffectiveClass {
            name: class.name.clone(),
            constituents: vec![class.name.clone()],
            clearance: class.clearance.unwrap_or(0),
            track_width: class.track_width.unwrap_or(0),
            via_diameter: class.via_diameter.unwrap_or(0),
            via_drill: class.via_drill.unwrap_or(0),
            microvia_diameter: class.microvia_diameter.unwrap_or(0),
            microvia_drill: class.microvia_drill.unwrap_or(0),
            diff_pair_width: class.diff_pair_width.unwrap_or(0),
            diff_pair_gap: class.diff_pair_gap.unwrap_or(0),
            diff_pair_via_gap: class.diff_pair_via_gap,
            wire_width: class.wire_width.unwrap_or(0),
            bus_width: class.bus_width.unwrap_or(0),
            line_style: class.line_style,
            pcb_color: colour(class.pcb_color),
            schematic_color: colour(class.schematic_color),
            tuning_profile: class.tuning_profile.clone(),
        }
    }
}

impl NetSettings {
    /// `GetDefaultNetclass`.
    pub fn default_netclass(&self) -> &NetClass {
        static BUILT_IN: std::sync::OnceLock<NetClass> = std::sync::OnceLock::new();
        self.classes
            .iter()
            .rev()
            .find(|c| c.is_default())
            .unwrap_or_else(|| BUILT_IN.get_or_init(NetClass::new_default))
    }

    /// `GetDefaultNetclass()`, to edit in place.
    pub fn default_netclass_mut(&mut self) -> &mut NetClass {
        self.normalize();
        &mut self.classes[0]
    }

    /// `SetDefaultNetclass`.
    pub fn set_default_netclass(&mut self, class: NetClass) {
        *self.default_netclass_mut() = NetClass {
            name: NetClass::DEFAULT_NAME.to_string(),
            ..class
        };
    }

    /// The class of a name, the default class included; the last entry of a name wins.
    pub fn net_class(&self, name: &str) -> Option<&NetClass> {
        if name == NetClass::DEFAULT_NAME {
            return Some(self.default_netclass());
        }
        self.classes.iter().rev().find(|c| c.name == name)
    }

    /// [`NetSettings::net_class`], to edit in place.
    pub fn net_class_mut(&mut self, name: &str) -> Option<&mut NetClass> {
        self.normalize();
        self.classes.iter_mut().find(|c| c.name == name)
    }

    /// `HasNetclass`: whether a class other than the default has this name.
    pub fn has_netclass(&self, name: &str) -> bool {
        name != NetClass::DEFAULT_NAME && self.net_class(name).is_some()
    }

    /// `GetNetclasses`: the classes other than the default, by name.
    pub fn net_classes(&self) -> impl Iterator<Item = &NetClass> {
        let names: BTreeSet<&str> = self
            .classes
            .iter()
            .filter(|c| !c.is_default())
            .map(|c| c.name.as_str())
            .collect();
        names.into_iter().filter_map(|n| self.net_class(n))
    }

    /// `SetNetclasses`: replaces every class but the default.
    pub fn set_net_classes(&mut self, classes: Vec<NetClass>) {
        let default = self.default_netclass().clone();
        self.classes = std::iter::once(default).chain(classes).collect();
        self.normalize();
    }

    /// `SetNetclass`: adds a class, or replaces the one of that name. A class named `Default`
    /// replaces the default class, where KiCad's `SetNetclass` would add a second class of that
    /// name beside it.
    pub fn set_net_class(&mut self, class: NetClass) {
        if class.is_default() {
            self.set_default_netclass(class);
            return;
        }
        self.classes.push(class);
        self.normalize();
    }

    /// `ClearNetclasses`: every class but the default goes.
    pub fn clear_net_classes(&mut self) {
        self.set_net_classes(Vec::new());
    }

    /// The classes as KiCad holds them: the default first, then the others by name, one
    /// a name.
    fn normalize(&mut self) {
        let default = self.default_netclass().clone();
        let mut by_name: BTreeMap<String, NetClass> = BTreeMap::new();
        for class in self.classes.drain(..) {
            if !class.is_default() {
                by_name.insert(class.name.clone(), class);
            }
        }
        self.classes = std::iter::once(default)
            .chain(by_name.into_values())
            .collect();
    }

    /// `SetNetclassLabelAssignment`: the classes assigned to a net, replacing any it had.
    pub fn set_netclass_label_assignment<I>(&mut self, net: &str, classes: I)
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let classes: BTreeSet<String> = classes.into_iter().map(Into::into).collect();
        self.assignments
            .insert(net.to_string(), classes.into_iter().collect());
    }

    /// `ClearNetclassLabelAssignment`.
    pub fn clear_netclass_label_assignment(&mut self, net: &str) {
        self.assignments.remove(net);
    }

    /// `ClearNetclassLabelAssignments`.
    pub fn clear_netclass_label_assignments(&mut self) {
        self.assignments.clear();
    }

    /// `SetNetclassPatternAssignment`: a pattern, each member of a bus pattern on its own,
    /// leaving out a pair the list already holds.
    pub fn set_netclass_pattern_assignment(&mut self, pattern: &str, class: &str) {
        add_patterns(&mut self.patterns, pattern, class);
    }

    /// `ClearNetclassPatternAssignments`.
    pub fn clear_netclass_pattern_assignments(&mut self) {
        self.patterns.clear();
    }

    /// `SetChainPatternAssignment`.
    pub fn set_chain_pattern_assignment(
        &mut self,
        source: NetChainSource,
        pattern: &str,
        class: &str,
    ) {
        add_patterns(
            self.chain_patterns.entry(source).or_default(),
            pattern,
            class,
        );
    }

    /// `ClearChainPatternAssignments`: the patterns one editor derived; the user's stay.
    pub fn clear_chain_pattern_assignments(&mut self, source: NetChainSource) {
        self.chain_patterns.entry(source).or_default().clear();
    }

    /// `HasChainPatternAssignments`.
    pub fn has_chain_pattern_assignments(&self, source: NetChainSource) -> bool {
        self.chain_patterns
            .get(&source)
            .is_some_and(|p| !p.is_empty())
    }

    /// `SetNetChainClass`: an empty class takes the chain out.
    pub fn set_net_chain_class(&mut self, chain: &str, class: &str) {
        set_or_erase(&mut self.net_chain_classes, chain, class);
    }

    /// `GetNetChainClass`: empty for none.
    pub fn net_chain_class(&self, chain: &str) -> &str {
        self.net_chain_classes.get(chain).map_or("", String::as_str)
    }

    /// `ClearNetChainClasses`.
    pub fn clear_net_chain_classes(&mut self) {
        self.net_chain_classes.clear();
    }

    /// `SetNetChainNetclass`: an empty class takes the chain out.
    pub fn set_net_chain_netclass(&mut self, chain: &str, class: &str) {
        set_or_erase(&mut self.net_chain_netclasses, chain, class);
    }

    /// `GetNetChainNetclass`: empty for none.
    pub fn net_chain_netclass(&self, chain: &str) -> &str {
        self.net_chain_netclasses
            .get(chain)
            .map_or("", String::as_str)
    }

    /// `ClearNetChainNetclasses`.
    pub fn clear_net_chain_netclasses(&mut self) {
        self.net_chain_netclasses.clear();
    }

    /// `SetNetColorAssignment`.
    pub fn set_net_color(&mut self, net: &str, color: Rgba) {
        self.net_colors.insert(net.to_string(), color);
    }

    /// `ClearNetColorAssignments`.
    pub fn clear_net_color_assignments(&mut self) {
        self.net_colors.clear();
    }

    /// `RenameNetPathPrefix`: patterns and net colours under a sheet path follow it to its new
    /// path. Whether anything changed.
    pub fn rename_net_path_prefix(&mut self, old: &str, new: &str) -> bool {
        if old.is_empty() || old == new {
            return false;
        }
        let mut changed = false;
        for (_, pattern) in &mut self.patterns {
            if let Some(rest) = pattern.strip_prefix(old) {
                *pattern = format!("{new}{rest}");
                changed = true;
            }
        }
        let mut colours = BTreeMap::new();
        for (net, colour) in std::mem::take(&mut self.net_colors) {
            match net.strip_prefix(old) {
                Some(rest) => {
                    colours.insert(format!("{new}{rest}"), colour);
                    changed = true;
                }
                None => {
                    colours.insert(net, colour);
                }
            }
        }
        self.net_colors = colours;
        changed
    }

    /// `RenameNets`: a pattern that names one net outright, and a net's colour, follow the
    /// net's new name. Whether anything changed.
    pub fn rename_nets(&mut self, new_names: &BTreeMap<String, String>) -> bool {
        let mut changed = false;
        for (_, pattern) in &mut self.patterns {
            if let Some(renamed) = new_names.get(pattern.as_str())
                && renamed != pattern
            {
                *pattern = renamed.clone();
                changed = true;
            }
        }
        let mut colours = BTreeMap::new();
        for (net, colour) in std::mem::take(&mut self.net_colors) {
            match new_names.get(&net) {
                Some(renamed) if *renamed != net => {
                    colours.insert(renamed.clone(), colour);
                    changed = true;
                }
                _ => {
                    colours.insert(net, colour);
                }
            }
        }
        self.net_colors = colours;
        changed
    }

    /// `CopyFrom`: the other's saved settings, and none of this one's derived patterns.
    pub fn copy_from(&mut self, other: &NetSettings) {
        *self = NetSettings::from_json(&other.to_json());
    }

    /// `GetEffectiveNetClass`: the class `net` takes.
    ///
    /// The classes a net is explicitly assigned and those whose pattern (the user's or a
    /// chain's) it matches are gathered. One class is the answer as it is. More are merged:
    /// sorted by priority, lowest number first, then by name, each value comes from the first
    /// that sets it, and the default class fills what none sets. A net nothing assigns or
    /// matches is in the default class, unless it is a bus whose members share a class.
    pub fn effective_class(&self, net: &str) -> EffectiveClass {
        let user: Vec<Vec<Regex>> = self
            .patterns
            .iter()
            .map(|(_, p)| compile_pattern(p))
            .collect();
        let chain: Vec<Vec<Vec<Regex>>> = self
            .chain_patterns
            .values()
            .map(|list| list.iter().map(|(_, p)| compile_pattern(p)).collect())
            .collect();
        self.resolve(net, &user, &chain)
    }

    fn resolve(&self, net: &str, user: &[Vec<Regex>], chain: &[Vec<Vec<Regex>>]) -> EffectiveClass {
        // <no net> is forced to be part of the default netclass.
        if net.is_empty() {
            return EffectiveClass::of(self.default_netclass());
        }

        let mut resolved: BTreeSet<&str> = BTreeSet::new();
        if let Some(names) = self.assignments.get(net) {
            resolved.extend(names.iter().map(String::as_str));
        }
        for ((class, _), matchers) in self.patterns.iter().zip(user) {
            if matchers.iter().any(|re| matches_from_start(re, net)) {
                resolved.insert(class);
            }
        }
        for (list, compiled) in self.chain_patterns.values().zip(chain) {
            for ((class, _), matchers) in list.iter().zip(compiled) {
                if matchers.iter().any(|re| matches_from_start(re, net)) {
                    resolved.insert(class);
                }
            }
        }

        if resolved.is_empty() {
            // A bus takes the class its members share, when that isn't the default.
            let mut shared: Option<EffectiveClass> = None;
            let mut all_same = true;
            let mut is_bus = false;
            for_each_bus_member(net, &mut |member| {
                if member == net {
                    return;
                }
                is_bus = true;
                if !all_same {
                    return;
                }
                let class = self.resolve(member, user, chain);
                match &shared {
                    None => shared = Some(class),
                    Some(s) if s.name != class.name => all_same = false,
                    Some(_) => {}
                }
            });
            if is_bus
                && all_same
                && let Some(class) = shared
                && class.name != NetClass::DEFAULT_NAME
            {
                return class;
            }
            return EffectiveClass::of(self.default_netclass());
        }

        let implicit: Vec<NetClass> = resolved
            .iter()
            .filter(|n| self.net_class(n).is_none())
            .map(|n| NetClass {
                priority: Some(IMPLICIT_PRIORITY),
                ..NetClass::new(*n)
            })
            .collect();
        let mut members: Vec<&NetClass> = resolved
            .iter()
            .map(|n| {
                self.net_class(n)
                    .unwrap_or_else(|| implicit.iter().find(|c| c.name == *n).unwrap())
            })
            .collect();
        members.sort_by(|a, b| {
            priority(a)
                .cmp(&priority(b))
                .then_with(|| a.name.cmp(&b.name))
        });
        self.make_effective(&members)
    }

    /// `makeEffectiveNetclass` and `addMissingDefaults`, on classes in priority order.
    fn make_effective(&self, members: &[&NetClass]) -> EffectiveClass {
        let first = |get: fn(&NetClass) -> Option<i32>| members.iter().find_map(|c| get(c));
        let colour = |get: fn(&NetClass) -> Rgba| {
            members
                .iter()
                .filter(|c| !c.is_default())
                .map(|c| get(c))
                .find(|c| *c != UNSPECIFIED)
                .unwrap_or(UNSPECIFIED)
        };
        let default = self.default_netclass();
        let mut added_default = false;
        let mut fill = |value: Option<i32>, from: Option<i32>| {
            value.unwrap_or_else(|| {
                added_default = true;
                from.unwrap_or(0)
            })
        };
        let clearance = fill(first(|c| c.clearance), default.clearance);
        let track_width = fill(first(|c| c.track_width), default.track_width);
        let via_diameter = fill(first(|c| c.via_diameter), default.via_diameter);
        let via_drill = fill(first(|c| c.via_drill), default.via_drill);
        let microvia_diameter = fill(first(|c| c.microvia_diameter), default.microvia_diameter);
        let microvia_drill = fill(first(|c| c.microvia_drill), default.microvia_drill);
        let diff_pair_width = fill(first(|c| c.diff_pair_width), default.diff_pair_width);
        let diff_pair_gap = fill(first(|c| c.diff_pair_gap), default.diff_pair_gap);
        let wire_width = fill(first(|c| c.wire_width), default.wire_width);
        let bus_width = fill(first(|c| c.bus_width), default.bus_width);
        let mut tuning_profile = members
            .iter()
            .map(|c| &c.tuning_profile)
            .find(|p| !p.is_empty())
            .cloned()
            .unwrap_or_default();
        if tuning_profile.is_empty() && !default.tuning_profile.is_empty() {
            added_default = true;
            tuning_profile = default.tuning_profile.clone();
        }

        let mut constituents: Vec<String> = members.iter().map(|c| c.name.clone()).collect();
        if added_default {
            constituents.push(NetClass::DEFAULT_NAME.to_string());
        }
        if constituents.len() == 1 {
            // No defaults were added: the one class as it is.
            return EffectiveClass::of(members[0]);
        }
        EffectiveClass {
            name: constituents.join(","),
            constituents,
            clearance,
            track_width,
            via_diameter,
            via_drill,
            microvia_diameter,
            microvia_drill,
            diff_pair_width,
            diff_pair_gap,
            diff_pair_via_gap: first(|c| c.diff_pair_via_gap),
            wire_width,
            bus_width,
            line_style: first(|c| c.line_style),
            pcb_color: colour(|c| c.pcb_color),
            schematic_color: colour(|c| c.schematic_color),
            tuning_profile,
        }
    }

    /// `Load`: reads a `.kicad_pro` `net_settings` object. What is missing or the wrong shape
    /// is left out, as each parameter's setter leaves it.
    pub fn from_json(value: &Value) -> NetSettings {
        let mut settings = NetSettings::default();
        if let Some(classes) = value.get("classes").and_then(Value::as_array) {
            let mut read: Vec<NetClass> = classes.iter().filter_map(read_net_class).collect();
            if !read.iter().any(NetClass::is_default) {
                read.insert(0, NetClass::new_default());
            }
            settings.classes = read;
            settings.normalize();
        }
        if let Some(colours) = value.get("net_colors").and_then(Value::as_object) {
            for (net, colour) in colours {
                if let Some(text) = colour.as_str() {
                    settings
                        .net_colors
                        .insert(net.clone(), css_color::read_colour(text));
                }
            }
        }
        for (key, map) in [
            ("net_chain_classes", &mut settings.net_chain_classes),
            ("net_chain_netclasses", &mut settings.net_chain_netclasses),
        ] {
            if let Some(entries) = value.get(key).and_then(Value::as_object) {
                for (chain, class) in entries {
                    if let Some(class) = class.as_str().filter(|c| !c.is_empty()) {
                        map.insert(chain.clone(), class.to_string());
                    }
                }
            }
        }
        if let Some(map) = value.get("netclass_assignments").and_then(Value::as_object) {
            for (net, classes) in map {
                // A net's value is a list of class names; a lone name reads as one.
                let names: BTreeSet<String> = match classes {
                    Value::String(name) => BTreeSet::from([name.clone()]),
                    Value::Array(list) => list
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    _ => continue,
                };
                if !names.is_empty() {
                    settings
                        .assignments
                        .insert(net.clone(), names.into_iter().collect());
                }
            }
        }
        if let Some(patterns) = value.get("netclass_patterns").and_then(Value::as_array) {
            for entry in patterns {
                let class = entry.get("netclass").and_then(Value::as_str);
                let pattern = entry.get("pattern").and_then(Value::as_str);
                if let (Some(class), Some(pattern)) = (class, pattern) {
                    settings.set_netclass_pattern_assignment(pattern, class);
                }
            }
        }
        settings
    }

    /// `Store`: the `.kicad_pro` shape [`NetSettings::from_json`] reads.
    pub fn to_json(&self) -> Value {
        let mut classes = vec![write_net_class(self.default_netclass())];
        classes.extend(self.net_classes().map(write_net_class));
        let colours: Map<String, Value> = self
            .net_colors
            .iter()
            .map(|(net, c)| (net.clone(), json!(css_color::css(*c))))
            .collect();
        json!({
            "classes": classes,
            "net_colors": colours,
            "net_chain_classes": self.net_chain_classes,
            "net_chain_netclasses": self.net_chain_netclasses,
            "netclass_assignments": self.assignments,
            "netclass_patterns": self
                .patterns
                .iter()
                .map(|(class, pattern)| json!({"pattern": pattern, "netclass": class}))
                .collect::<Vec<_>>(),
        })
    }
}

impl PartialEq for NetSettings {
    /// `operator==`: the saved settings. A class's description and the chain-derived
    /// patterns don't count.
    fn eq(&self, other: &NetSettings) -> bool {
        let classes_equal = self.net_classes().count() == other.net_classes().count()
            && self
                .net_classes()
                .zip(other.net_classes())
                .all(|(a, b)| a.name == b.name && a.equals_by_persisted_fields(b));
        classes_equal
            && self
                .default_netclass()
                .equals_by_persisted_fields(other.default_netclass())
            && self.patterns == other.patterns
            && self.assignments == other.assignments
            && self.net_colors == other.net_colors
            && self.net_chain_classes == other.net_chain_classes
            && self.net_chain_netclasses == other.net_chain_netclasses
    }
}

impl Eq for NetSettings {}

impl Serialize for NetSettings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for NetSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<NetSettings, D::Error> {
        Ok(NetSettings::from_json(&Value::deserialize(deserializer)?))
    }
}

fn priority(class: &NetClass) -> i32 {
    class.priority.unwrap_or(UNSET_PRIORITY)
}

fn set_or_erase(map: &mut BTreeMap<String, String>, key: &str, value: &str) {
    if value.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.to_string(), value.to_string());
    }
}

/// `ForEachBusMember` then `addSinglePatternAssignment` for each member.
fn add_patterns(list: &mut Vec<(String, String)>, pattern: &str, class: &str) {
    for_each_bus_member(pattern, &mut |member| {
        if !list.iter().any(|(c, p)| p == member && c == class) {
            list.push((class.to_string(), member.to_string()));
        }
    });
}

/// [`NetSettings`] with its patterns compiled once, for callers that ask about many nets.
#[derive(Debug, Clone, Default)]
pub struct CompiledNetSettings {
    settings: NetSettings,
    /// Each user pattern's compiled forms, in the order of `settings.patterns`.
    matchers: Vec<Vec<Regex>>,
    /// Each chain pattern's, in the order of `settings.chain_patterns`.
    chain_matchers: Vec<Vec<Vec<Regex>>>,
}

impl CompiledNetSettings {
    pub fn new(settings: NetSettings) -> CompiledNetSettings {
        let matchers = settings
            .patterns
            .iter()
            .map(|(_, pattern)| compile_pattern(pattern))
            .collect();
        let chain_matchers = settings
            .chain_patterns
            .values()
            .map(|list| list.iter().map(|(_, p)| compile_pattern(p)).collect())
            .collect();
        CompiledNetSettings {
            settings,
            matchers,
            chain_matchers,
        }
    }

    /// The settings the patterns were compiled from.
    pub fn settings(&self) -> &NetSettings {
        &self.settings
    }

    /// [`NetSettings::effective_class`], without compiling a pattern.
    pub fn effective_class(&self, net: &str) -> EffectiveClass {
        self.settings
            .resolve(net, &self.matchers, &self.chain_matchers)
    }

    /// The net's own colour (`GetNetColorAssignments`), or `None`.
    pub fn net_color(&self, net: &str) -> Option<Rgba> {
        self.settings
            .net_colors
            .get(net)
            .copied()
            .filter(|c| *c != UNSPECIFIED)
    }
}

impl PartialEq for CompiledNetSettings {
    fn eq(&self, other: &CompiledNetSettings) -> bool {
        self.settings == other.settings
    }
}

/// `EDA_COMBINED_MATCHER( pattern, CTX_NETCLASS )`: the pattern read as an anchored regular
/// expression, and as an anchored wildcard (`*` and `?`). A form that doesn't compile is
/// dropped, as `AddMatcher` does.
fn compile_pattern(pattern: &str) -> Vec<Regex> {
    let anchored_regex = {
        let mut p = pattern.to_string();
        if !p.starts_with('^') {
            p.insert(0, '^');
        }
        if !p.ends_with('$') {
            p.push('$');
        }
        p
    };
    let mut wildcard = String::from("^");
    for c in pattern.chars() {
        match c {
            '?' => wildcard.push('.'),
            '*' => wildcard.push_str(".*"),
            c => wildcard.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    wildcard.push('$');
    [anchored_regex, wildcard]
        .iter()
        .filter_map(|source| Regex::new(source).ok())
        .collect()
}

/// `StartsWith( net )`: either compiled form matching the whole name counts.
fn matches_from_start(re: &Regex, net: &str) -> bool {
    re.find(net).is_some_and(|m| m.start() == 0)
}

/// `EDA_COMBINED_MATCHER( pattern, CTX_NETCLASS )` `StartsWith( net )`: whether a net class
/// pattern gives the class to the net.
pub fn pattern_matcher(pattern: &str) -> impl Fn(&str) -> bool {
    let matchers = compile_pattern(pattern);
    move |net| matchers.iter().any(|re| matches_from_start(re, net))
}

/// `readNetClass`: an entry must be an object with a name. The default class starts with
/// every value at its default, as `NETCLASS( Default, true )` does.
fn read_net_class(entry: &Value) -> Option<NetClass> {
    let obj = entry.as_object()?;
    let name = obj.get("name")?.as_str()?;
    let mut nc = NetClass::new(name);
    let number = |key: &str| {
        obj.get(key)
            .filter(|v| v.is_number())
            .and_then(Value::as_f64)
    };
    // `getInPcbUnits`: a number in millimetres.
    let length = |key: &str| number(key).map(mm_to_iu);
    nc.priority = obj
        .get("priority")
        .filter(|v| v.is_number())
        .and_then(Value::as_i64)
        .map(|p| p as i32);
    nc.clearance = length("clearance");
    nc.track_width = length("track_width");
    nc.via_diameter = length("via_diameter");
    nc.via_drill = length("via_drill");
    nc.microvia_diameter = length("microvia_diameter");
    nc.microvia_drill = length("microvia_drill");
    nc.diff_pair_width = length("diff_pair_width");
    nc.diff_pair_gap = length("diff_pair_gap");
    nc.diff_pair_via_gap = length("diff_pair_via_gap");
    nc.wire_width = number("wire_width").map(|w| w.round() as i32);
    nc.bus_width = number("bus_width").map(|w| w.round() as i32);
    nc.line_style = obj
        .get("line_style")
        .filter(|v| v.is_number())
        .and_then(Value::as_i64)
        .map(|s| s as i32);
    if let Some(profile) = obj.get("tuning_profile").and_then(Value::as_str) {
        nc.tuning_profile = profile.to_string();
    }
    if let Some(c) = obj.get("pcb_color").and_then(Value::as_str) {
        nc.pcb_color = css_color::read_colour(c);
    }
    if let Some(c) = obj.get("schematic_color").and_then(Value::as_str) {
        nc.schematic_color = css_color::read_colour(c);
    }
    if nc.is_default() {
        nc.fill_defaults();
    }
    Some(nc)
}

/// `saveNetclass`: lengths in millimetres, schematic widths in mils, a value that is unset
/// left out.
fn write_net_class(nc: &NetClass) -> Value {
    let mut obj = Map::new();
    obj.insert("name".into(), json!(nc.name));
    obj.insert("priority".into(), json!(priority(nc)));
    obj.insert(
        "schematic_color".into(),
        json!(css_color::css(nc.schematic_color)),
    );
    obj.insert("pcb_color".into(), json!(css_color::css(nc.pcb_color)));
    obj.insert("tuning_profile".into(), json!(nc.tuning_profile));
    if let Some(w) = nc.wire_width {
        obj.insert("wire_width".into(), json!(w));
    }
    if let Some(w) = nc.bus_width {
        obj.insert("bus_width".into(), json!(w));
    }
    if let Some(s) = nc.line_style {
        obj.insert("line_style".into(), json!(s));
    }
    let lengths = [
        ("clearance", nc.clearance),
        ("track_width", nc.track_width),
        ("via_diameter", nc.via_diameter),
        ("via_drill", nc.via_drill),
        ("microvia_diameter", nc.microvia_diameter),
        ("microvia_drill", nc.microvia_drill),
        ("diff_pair_width", nc.diff_pair_width),
        ("diff_pair_gap", nc.diff_pair_gap),
        ("diff_pair_via_gap", nc.diff_pair_via_gap),
    ];
    for (key, value) in lengths {
        if let Some(iu) = value {
            obj.insert(key.into(), json!(iu_to_mm(iu)));
        }
    }
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full class, so no net needs the default class to complete it.
    fn full(name: &str, priority: i32) -> NetClass {
        NetClass {
            priority: Some(priority),
            clearance: Some(1),
            track_width: Some(1),
            via_diameter: Some(1),
            via_drill: Some(1),
            microvia_diameter: Some(1),
            microvia_drill: Some(1),
            diff_pair_width: Some(1),
            diff_pair_gap: Some(1),
            wire_width: Some(6),
            bus_width: Some(12),
            ..NetClass::new(name)
        }
    }

    fn settings(classes: &[NetClass], patterns: &[(&str, &str)]) -> NetSettings {
        let mut s = NetSettings::default();
        s.set_net_classes(classes.to_vec());
        for (class, pattern) in patterns {
            s.set_netclass_pattern_assignment(pattern, class);
        }
        s
    }

    fn names(s: &NetSettings, net: &str) -> Vec<String> {
        s.effective_class(net).constituents
    }

    #[test]
    fn default_when_unmatched() {
        let s = settings(&[full("Power", 0)], &[("Power", "/PWR*")]);
        assert_eq!(names(&s, "/SIG1"), ["Default"]);
        assert_eq!(names(&s, ""), ["Default"]);
        assert_eq!(names(&NetSettings::default(), "GND"), ["Default"]);
    }

    #[test]
    fn compiled_settings_answer_as_the_patterns_do() {
        let s = settings(
            &[full("Power", 0), full("Bus", 1)],
            &[("Power", "/PWR*"), ("Bus", "D[0-9]+"), ("Bus", "(?=x)bad")],
        );
        let compiled = CompiledNetSettings::new(s.clone());
        for net in ["", "/PWR_3V3", "D12", "D", "X/PWR", "(?=x)bad"] {
            assert_eq!(
                compiled.effective_class(net),
                s.effective_class(net),
                "{net}"
            );
        }
        assert_eq!(compiled.settings(), &s);
    }

    #[test]
    fn wildcard_pattern() {
        let s = settings(&[full("Power", 0)], &[("Power", "/PWR*")]);
        assert_eq!(names(&s, "/PWR_3V3"), ["Power"]);
        // The wildcard is anchored at both ends.
        assert_eq!(names(&s, "X/PWR"), ["Default"]);
        let s = settings(&[full("Power", 0)], &[("Power", "+3.3V")]);
        assert_eq!(names(&s, "+3.3V"), ["Power"]);
        assert_eq!(names(&s, "+3x3V"), ["Default"]);
        let s = settings(&[full("Bus", 0)], &[("Bus", "D?")]);
        assert_eq!(names(&s, "D7"), ["Bus"]);
        assert_eq!(names(&s, "D77"), ["Default"]);
    }

    #[test]
    fn regex_pattern() {
        let s = settings(&[full("IO", 0)], &[("IO", r"in\d+")]);
        assert_eq!(names(&s, "in12"), ["IO"]);
        assert_eq!(names(&s, "in"), ["Default"]);
        assert_eq!(names(&s, "xin12"), ["Default"]);
        let s = settings(&[full("IO", 0)], &[("IO", "^(a|b)[0-9]$")]);
        assert_eq!(names(&s, "b3"), ["IO"]);
        assert_eq!(names(&s, "c3"), ["Default"]);
        // A pattern that isn't a valid regular expression still works as a wildcard.
        let s = settings(&[full("IO", 0)], &[("IO", "*clk")]);
        assert_eq!(names(&s, "sysclk"), ["IO"]);
    }

    #[test]
    fn explicit_assignment_and_pattern_merge_by_priority() {
        let mut s = settings(
            &[full("Power", 5), full("Signal", 1)],
            &[("Signal", "/PWR*")],
        );
        s.set_netclass_label_assignment("/PWR1", ["Power"]);
        // KiCad gathers both; the lower number comes first and wins every value.
        assert_eq!(names(&s, "/PWR1"), ["Signal", "Power"]);
        // An assignment to a class the project doesn't define.
        s.set_netclass_label_assignment("/X", ["Ghost"]);
        assert_eq!(names(&s, "/X"), ["Ghost", "Default"]);
        assert_eq!(s.effective_class("/X").name, "Ghost,Default");
        assert_eq!(names(&s, "/PWR2"), ["Signal"]);
    }

    #[test]
    fn two_patterns_give_two_classes() {
        // Lowest priority first, equal priorities by name, and the default class after them
        // when a value is unset.
        let mut a = full("Alpha", 3);
        let b = full("Beta", 3);
        let c = full("Gamma", 1);
        let s = settings(
            &[a.clone(), b, c],
            &[("Beta", "N*"), ("Alpha", "N1"), ("Gamma", "N?")],
        );
        assert_eq!(names(&s, "N1"), ["Gamma", "Alpha", "Beta"]);
        a.clearance = None;
        let s = settings(&[a, full("Beta", 3)], &[("Beta", "N*"), ("Alpha", "N1")]);
        assert_eq!(names(&s, "N1"), ["Alpha", "Beta"]);
        // A class that leaves values to the default class brings the default along.
        let s = settings(&[NetClass::new("Thin"), full("Wide", 0)], &[("Thin", "N*")]);
        assert_eq!(names(&s, "N1"), ["Thin", "Default"]);
    }

    #[test]
    fn json_round_trips() {
        let value = json!({
            "classes": [{"name": "Default", "priority": 2147483647, "clearance": 0.25,
                          "wire_width": 6, "bus_width": 12, "tuning_profile": ""}],
            "netclass_patterns": [{"netclass": "POWER", "pattern": "GND"}],
            "netclass_assignments": {"A": "X", "B": ["Z", "Y", "Z"]},
        });
        let s = NetSettings::from_json(&value);
        assert_eq!(s.default_netclass().clearance, Some(250_000));
        // Values a file leaves out of the default class take NETCLASS's defaults.
        assert_eq!(s.default_netclass().track_width, Some(200_000));
        assert_eq!(s.assignments["A"], ["X"]);
        assert_eq!(s.assignments["B"], ["Y", "Z"]);
        let back: NetSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }
}
