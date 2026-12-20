// Ported from KiCad: common/project/project_file.cpp, common/project/net_settings.cpp, pcbnew/netclass.h @ 2608f6001b
// Deliberate differences: only the parts of a project file a board needs are modelled. Lengths are in internal units (the file gives millimetres). Nothing writes a project file.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use crate::net_settings::NetSettings;

/// `NETCLASS`: the routing rules shared by a group of nets. A field is `None` when the class
/// leaves it to the default class.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetClass {
    pub name: String,
    /// `GetDescription`; only legacy board files carry one.
    pub description: String,
    pub priority: Option<i32>,
    pub clearance: Option<i32>,
    pub track_width: Option<i32>,
    pub via_diameter: Option<i32>,
    pub via_drill: Option<i32>,
    pub microvia_diameter: Option<i32>,
    pub microvia_drill: Option<i32>,
    pub diff_pair_width: Option<i32>,
    pub diff_pair_gap: Option<i32>,
    pub diff_pair_via_gap: Option<i32>,
    /// `GetWireWidth`, a schematic width, kept in mils as the file gives it. Only whether it
    /// is set matters here: it decides whether a net's classes need the default class.
    pub wire_width: Option<i32>,
    /// `GetBusWidth`, as `wire_width`.
    pub bus_width: Option<i32>,
    /// `GetTuningProfile`; empty when the class has none.
    pub tuning_profile: String,
}

impl NetClass {
    pub fn new(name: impl Into<String>) -> NetClass {
        NetClass {
            name: name.into(),
            ..NetClass::default()
        }
    }

    /// `NETCLASS::Default`, the name of the class every net belongs to.
    pub const DEFAULT_NAME: &'static str = "Default";

    pub fn is_default(&self) -> bool {
        self.name == Self::DEFAULT_NAME
    }
}

/// What a `.kicad_pro` file says that a board needs: `PROJECT_FILE` and `NET_SETTINGS`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectSettings {
    /// `text_variables`.
    pub text_variables: BTreeMap<String, String>,
    /// `net_settings.classes`, in file order (the default class comes first in a file KiCad
    /// wrote).
    pub net_classes: Vec<NetClass>,
    /// `board.design_settings.rules`: the board's design rule minima, as the JSON the file
    /// holds. `Null` when the file has none.
    pub design_rules: serde_json::Value,
    /// `board.design_settings.defaults`: the line widths and text styles new drawings take,
    /// by layer class, as the JSON the file holds. `Null` when the file has none.
    pub design_defaults: serde_json::Value,
    /// `net_settings`: the classes plus the pattern and explicit assignments that give each
    /// net its classes.
    pub net_settings: NetSettings,
}
