// Ported from KiCad: common/project/project_file.cpp, common/project/net_settings.cpp, pcbnew/netclass.h @ 717864d
// Deliberate differences: only the parts of a project file a board needs are modelled. Lengths are in internal units (the file gives millimetres); schematic widths are in mils, as the file gives them. A class's colours are eight bits a channel. Nothing here writes a project file: lf-project does.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use crate::css_color::{Rgba, UNSPECIFIED};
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
    /// `GetPcbColor( true )`: the colour the board draws the class's nets in,
    /// `COLOR4D::UNSPECIFIED` (transparent black) for none.
    pub pcb_color: Rgba,
    /// `GetSchematicColor( true )`, as `pcb_color`.
    pub schematic_color: Rgba,
    /// `GetLineStyleOpt`: the schematic wire style, `0` solid to `4` dash-dot-dot.
    pub line_style: Option<i32>,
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

    /// `NETCLASS( Default, true )` as `NET_SETTINGS` makes it: every value at its default, and
    /// the priority that ranks it after every other class.
    pub fn new_default() -> NetClass {
        let mut nc = NetClass::new(Self::DEFAULT_NAME);
        nc.description = "This is the default net class.".to_string();
        nc.priority = Some(i32::MAX);
        nc.fill_defaults();
        nc
    }

    /// `NETCLASS( name, true )`'s values for every value the class leaves unset: what the
    /// default class has when a file leaves a value out.
    pub fn fill_defaults(&mut self) {
        let mm = lf_geom::mm_to_iu;
        let fill = |v: &mut Option<i32>, d: i32| {
            v.get_or_insert(d);
        };
        fill(&mut self.clearance, mm(0.2));
        fill(&mut self.via_drill, mm(0.3));
        fill(&mut self.microvia_drill, mm(0.1));
        fill(&mut self.track_width, mm(0.2));
        fill(&mut self.via_diameter, mm(0.6));
        fill(&mut self.microvia_diameter, mm(0.3));
        fill(&mut self.diff_pair_width, mm(0.2));
        fill(&mut self.diff_pair_gap, mm(0.25));
        fill(&mut self.diff_pair_via_gap, mm(0.25));
        fill(&mut self.wire_width, 6);
        fill(&mut self.bus_width, 12);
        fill(&mut self.line_style, 0);
    }

    /// `EqualsByPersistedFields`: every value but the description, which no project file
    /// holds. A priority the file doesn't give is `NETCLASS`'s `-1`.
    pub fn equals_by_persisted_fields(&self, other: &NetClass) -> bool {
        let strip = |c: &NetClass| NetClass {
            description: String::new(),
            priority: Some(c.priority.unwrap_or(-1)),
            ..c.clone()
        };
        strip(self) == strip(other)
    }

    /// `HasPcbColor`: the default class never has one.
    pub fn has_pcb_color(&self) -> bool {
        !self.is_default() && self.pcb_color != UNSPECIFIED
    }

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
