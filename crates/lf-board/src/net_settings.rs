// Ported from KiCad: common/project/net_settings.cpp (GetEffectiveNetClass, makeEffectiveNetclass, addMissingDefaults, readNetClass), common/eda_pattern_match.cpp (EDA_COMBINED_MATCHER in CTX_NETCLASS) @ 2608f6001b
// Deliberate differences: only the names of a net's classes are produced, not a merged composite class with per-value parents. Bus-vector inheritance (a bus label taking the class its members share) and chain patterns are not ported, so a net that nothing assigns or matches is `Default`. Patterns are compiled with the `regex` crate, which lacks the look-around and back-references of wxRegEx's advanced syntax: such a pattern matches nothing, as an invalid one does in KiCad. Implicit classes (named by an assignment or pattern but not configured) are kept with priority `i32::MAX - 1`, as KiCad does. Schematic widths are kept in mils as the file gives them; line style and colours are not read. The JSON form is the `.kicad_pro` `net_settings` object, so a browser can send it back unchanged.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A project's net classes and the rules that give each net its classes.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use lf_geom::{iu_to_mm, mm_to_iu};

use crate::project::NetClass;

/// `NET_SETTINGS`, the part that answers "which classes does net X have".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetSettings {
    /// `net_settings.classes`, in file order.
    pub classes: Vec<NetClass>,
    /// `net_settings.netclass_patterns`: `(class, pattern)` pairs, in file order.
    pub patterns: Vec<(String, String)>,
    /// `net_settings.netclass_assignments`: a net name to the classes assigned to it.
    pub assignments: BTreeMap<String, Vec<String>>,
}

/// `NETCLASS` priority of a class a file doesn't give one.
const UNSET_PRIORITY: i32 = -1;

impl NetSettings {
    /// `GetEffectiveNetClass`: the names of the classes that apply to `net`, in the order
    /// KiCad keeps them in the composite class, or `["Default"]`.
    ///
    /// The classes a net is explicitly assigned and those whose pattern it matches are
    /// gathered into one set. They are ordered by priority, lowest first (the highest
    /// priority wins a value), then by name. When the classes between them leave a value
    /// unset, the default class follows them.
    pub fn effective_classes(&self, net: &str) -> Vec<String> {
        self.resolve(net, |n, net| {
            compile_pattern(&self.patterns[n].1)
                .iter()
                .any(|re| matches_from_start(re, net))
        })
    }

    /// [`NetSettings::effective_classes`] with `matches(n, net)` saying whether the `n`th
    /// pattern matches the net.
    fn resolve(&self, net: &str, matches: impl Fn(usize, &str) -> bool) -> Vec<String> {
        let default = NetClass::DEFAULT_NAME;
        // <no net> is forced into the default class.
        if net.is_empty() {
            return vec![default.to_string()];
        }

        let mut resolved: BTreeSet<&str> = BTreeSet::new();
        if let Some(names) = self.assignments.get(net) {
            resolved.extend(names.iter().map(String::as_str));
        }
        for (n, (class, _)) in self.patterns.iter().enumerate() {
            if matches(n, net) {
                resolved.insert(class);
            }
        }
        if resolved.is_empty() {
            return vec![default.to_string()];
        }

        let mut members: Vec<(&str, i32)> = resolved
            .into_iter()
            .map(|name| (name, self.priority_of(name)))
            .collect();
        members.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));

        let has_default = members.iter().any(|(name, _)| *name == default);
        let mut names: Vec<String> = members.iter().map(|(n, _)| (*n).to_string()).collect();
        if !has_default && self.needs_default(members.iter().map(|(n, _)| *n)) {
            names.push(default.to_string());
        }
        names
    }

    /// The class a name stands for. `Default` is always the built-in one; the last entry of
    /// a name wins, as in `m_netClasses`.
    fn class(&self, name: &str) -> Option<&NetClass> {
        if name == NetClass::DEFAULT_NAME {
            return None;
        }
        self.classes.iter().rev().find(|c| c.name == name)
    }

    fn priority_of(&self, name: &str) -> i32 {
        if name == NetClass::DEFAULT_NAME {
            i32::MAX
        } else if let Some(class) = self.class(name) {
            class.priority.unwrap_or(UNSET_PRIORITY)
        } else {
            // An implicit class: more than any configured class, less than the default.
            i32::MAX - 1
        }
    }

    /// `addMissingDefaults`: whether some value no class in `names` sets must come from the
    /// default class. The default class has every value, so nothing else decides.
    fn needs_default<'a>(&self, names: impl Iterator<Item = &'a str>) -> bool {
        let classes: Vec<&NetClass> = names.filter_map(|n| self.class(n)).collect();
        let any = |has: fn(&NetClass) -> bool| classes.iter().any(|c| has(c));
        let default_tuning = self
            .classes
            .iter()
            .rev()
            .find(|c| c.is_default())
            .is_some_and(|c| !c.tuning_profile.is_empty());
        !(any(|c| c.clearance.is_some())
            && any(|c| c.track_width.is_some())
            && any(|c| c.via_diameter.is_some())
            && any(|c| c.via_drill.is_some())
            && any(|c| c.microvia_diameter.is_some())
            && any(|c| c.microvia_drill.is_some())
            && any(|c| c.diff_pair_width.is_some())
            && any(|c| c.diff_pair_gap.is_some())
            && any(|c| c.wire_width.is_some())
            && any(|c| c.bus_width.is_some())
            && (!default_tuning || any(|c| !c.tuning_profile.is_empty())))
    }

    /// Reads a `.kicad_pro` `net_settings` object: `classes`, `netclass_patterns` and
    /// `netclass_assignments`. What is missing or the wrong shape is left out.
    pub fn from_json(value: &Value) -> NetSettings {
        let mut settings = NetSettings::default();
        if let Some(classes) = value.get("classes").and_then(Value::as_array) {
            settings.classes = classes.iter().filter_map(read_net_class).collect();
        }
        if let Some(patterns) = value.get("netclass_patterns").and_then(Value::as_array) {
            for entry in patterns {
                let class = entry.get("netclass").and_then(Value::as_str);
                let pattern = entry.get("pattern").and_then(Value::as_str);
                if let (Some(class), Some(pattern)) = (class, pattern) {
                    settings
                        .patterns
                        .push((class.to_string(), pattern.to_string()));
                }
            }
        }
        if let Some(map) = value.get("netclass_assignments").and_then(Value::as_object) {
            for (net, classes) in map {
                // A net's value is a class name, or a list of them.
                let names: Vec<String> = match classes {
                    Value::String(name) => vec![name.clone()],
                    Value::Array(list) => list
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    _ => continue,
                };
                if !names.is_empty() {
                    settings.assignments.insert(net.clone(), names);
                }
            }
        }
        settings
    }

    /// The `.kicad_pro` shape [`NetSettings::from_json`] reads.
    pub fn to_json(&self) -> Value {
        json!({
            "classes": self.classes.iter().map(write_net_class).collect::<Vec<_>>(),
            "netclass_patterns": self
                .patterns
                .iter()
                .map(|(class, pattern)| json!({"netclass": class, "pattern": pattern}))
                .collect::<Vec<_>>(),
            "netclass_assignments": self.assignments,
        })
    }
}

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

/// [`NetSettings`] with its patterns compiled once, for callers that ask about many nets.
#[derive(Debug, Clone, Default)]
pub struct CompiledNetSettings {
    settings: NetSettings,
    /// Each pattern's compiled forms, in the order of `settings.patterns`.
    matchers: Vec<Vec<Regex>>,
}

impl CompiledNetSettings {
    pub fn new(settings: NetSettings) -> CompiledNetSettings {
        let matchers = settings
            .patterns
            .iter()
            .map(|(_, pattern)| compile_pattern(pattern))
            .collect();
        CompiledNetSettings { settings, matchers }
    }

    /// The settings the patterns were compiled from.
    pub fn settings(&self) -> &NetSettings {
        &self.settings
    }

    /// [`NetSettings::effective_classes`], without compiling a pattern.
    pub fn effective_classes(&self, net: &str) -> Vec<String> {
        self.settings.resolve(net, |n, net| {
            self.matchers[n]
                .iter()
                .any(|re| matches_from_start(re, net))
        })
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

/// `readNetClass`: an entry must be an object with a name.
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
    if let Some(profile) = obj.get("tuning_profile").and_then(Value::as_str) {
        nc.tuning_profile = profile.to_string();
    }
    Some(nc)
}

/// The class as the file holds it: lengths in millimetres, schematic widths in mils, a value
/// that is unset left out.
fn write_net_class(nc: &NetClass) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), json!(nc.name));
    if let Some(p) = nc.priority {
        obj.insert("priority".into(), json!(p));
    }
    obj.insert("tuning_profile".into(), json!(nc.tuning_profile));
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
    if let Some(w) = nc.wire_width {
        obj.insert("wire_width".into(), json!(w));
    }
    if let Some(w) = nc.bus_width {
        obj.insert("bus_width".into(), json!(w));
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
        NetSettings {
            classes: classes.to_vec(),
            patterns: patterns
                .iter()
                .map(|(c, p)| (c.to_string(), p.to_string()))
                .collect(),
            assignments: BTreeMap::new(),
        }
    }

    #[test]
    fn default_when_unmatched() {
        let s = settings(&[full("Power", 0)], &[("Power", "/PWR*")]);
        assert_eq!(s.effective_classes("/SIG1"), ["Default"]);
        assert_eq!(s.effective_classes(""), ["Default"]);
        assert_eq!(NetSettings::default().effective_classes("GND"), ["Default"]);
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
                compiled.effective_classes(net),
                s.effective_classes(net),
                "{net}"
            );
        }
        assert_eq!(compiled.settings(), &s);
    }

    #[test]
    fn wildcard_pattern() {
        let s = settings(&[full("Power", 0)], &[("Power", "/PWR*")]);
        assert_eq!(s.effective_classes("/PWR_3V3"), ["Power"]);
        // The wildcard is anchored at both ends.
        assert_eq!(s.effective_classes("X/PWR"), ["Default"]);
        let s = settings(&[full("Power", 0)], &[("Power", "+3.3V")]);
        assert_eq!(s.effective_classes("+3.3V"), ["Power"]);
        assert_eq!(s.effective_classes("+3x3V"), ["Default"]);
        let s = settings(&[full("Bus", 0)], &[("Bus", "D?")]);
        assert_eq!(s.effective_classes("D7"), ["Bus"]);
        assert_eq!(s.effective_classes("D77"), ["Default"]);
    }

    #[test]
    fn regex_pattern() {
        let s = settings(&[full("IO", 0)], &[("IO", r"in\d+")]);
        assert_eq!(s.effective_classes("in12"), ["IO"]);
        assert_eq!(s.effective_classes("in"), ["Default"]);
        assert_eq!(s.effective_classes("xin12"), ["Default"]);
        let s = settings(&[full("IO", 0)], &[("IO", "^(a|b)[0-9]$")]);
        assert_eq!(s.effective_classes("b3"), ["IO"]);
        assert_eq!(s.effective_classes("c3"), ["Default"]);
        // A pattern that isn't a valid regular expression still works as a wildcard.
        let s = settings(&[full("IO", 0)], &[("IO", "*clk")]);
        assert_eq!(s.effective_classes("sysclk"), ["IO"]);
    }

    #[test]
    fn explicit_assignment_beats_pattern() {
        // Priority decides which wins a value: the explicit class has the higher priority.
        let mut s = settings(
            &[full("Power", 5), full("Signal", 1)],
            &[("Signal", "/PWR*")],
        );
        s.assignments
            .insert("/PWR1".into(), vec!["Power".to_string()]);
        // KiCad gathers both; the higher priority class comes last, so it supplies the values.
        assert_eq!(s.effective_classes("/PWR1"), ["Signal", "Power"]);
        // An assignment alone, and one to a class the project doesn't define.
        s.assignments.insert("/X".into(), vec!["Ghost".to_string()]);
        assert_eq!(s.effective_classes("/X"), ["Ghost", "Default"]);
        assert_eq!(s.effective_classes("/PWR2"), ["Signal"]);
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
        assert_eq!(s.effective_classes("N1"), ["Gamma", "Alpha", "Beta"]);
        a.clearance = None;
        let s = settings(&[a, full("Beta", 3)], &[("Beta", "N*"), ("Alpha", "N1")]);
        assert_eq!(s.effective_classes("N1"), ["Alpha", "Beta"]);
        // A class that leaves values to the default class brings the default along.
        let s = settings(&[NetClass::new("Thin"), full("Wide", 0)], &[("Thin", "N*")]);
        assert_eq!(s.effective_classes("N1"), ["Thin", "Default"]);
    }

    #[test]
    fn json_round_trips() {
        let value = json!({
            "classes": [{"name": "Default", "priority": 2147483647, "clearance": 0.25,
                          "wire_width": 6, "bus_width": 12, "tuning_profile": ""}],
            "netclass_patterns": [{"netclass": "POWER", "pattern": "GND"}],
            "netclass_assignments": {"A": "X", "B": ["Y", "Z"]},
        });
        let s = NetSettings::from_json(&value);
        assert_eq!(s.classes[0].clearance, Some(250_000));
        assert_eq!(s.assignments["A"], ["X"]);
        assert_eq!(s.assignments["B"], ["Y", "Z"]);
        let back: NetSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }
}
