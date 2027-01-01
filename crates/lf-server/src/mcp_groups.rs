// Ported from KiCad: none (Leadframe's MCP interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The grouped MCP tools: the edit actions and board-wide tools are listed as a few tools that
//! take an `action`, so the tool list stays small. Each `action` is a v0 command's name and the
//! rest of the arguments are that command's, so a call runs exactly the v0 command. Everywhere
//! else (the schemas, the WebSocket, batches) the commands stay separate.

use lf_api::schema::{CommandInfo, commands};
use lf_api::{ApiError, Command, Envelope};
use serde_json::{Map, Value, json};

use crate::ws::envelope_from;

/// One grouped tool: its name, its description, and the v0 commands it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolGroup {
    pub name: &'static str,
    pub description: &'static str,
    pub actions: &'static [&'static str],
}

/// Every grouped tool. A group lists only the actions that exist; one with none isn't listed.
pub const GROUPS: &[ToolGroup] = &[
    ToolGroup {
        name: "transform_items",
        description: "All take `ids`. \
            `action`: `move_items` (`dx`, `dy`), \
            `move_items_to` (`x`, `y`: where the centre goes), `rotate_items` (`angle`, degrees \
            ccw), `flip_items` (`direction`, optional) or `mirror_items` \
            (`direction`; skips footprints). The last three take `about` (\"centre\", \
            \"anchor\" or {x, y}) and `grid` (snaps the centre). Locked items need \
            `include_locked`. Errors: `invalid_argument`, `not_found`, `ambiguous_ref`, \
            `unsupported`, `revision_mismatch`.",
        actions: &[
            "move_items",
            "move_items_to",
            "rotate_items",
            "flip_items",
            "mirror_items",
        ],
    },
    ToolGroup {
        name: "arrange_items",
        description: "Align, distribute, place, swap or justify items. All take \
            `ids`; `include_locked` takes locked ones. `action`: `align_items` (`to`), \
            `distribute_items` (`by`), `position_relative` (`reference`: an item, \"origin\" \
            or \"grid_origin\"; `dx`, `dy`), `swap_positions`, `swap_pad_nets` (pads) or \
            `justify_text` (`justify`). Errors: `invalid_argument`, `not_found`, \
            `ambiguous_ref`, `unsupported`, `revision_mismatch`.",
        actions: &[
            "align_items",
            "distribute_items",
            "position_relative",
            "swap_positions",
            "swap_pad_nets",
            "justify_text",
        ],
    },
    ToolGroup {
        name: "duplicate_items",
        description: "`action`: `duplicate_items`, with `ids` \
            (a pad stands for its footprint) and `dx`, `dy` (mm, default 0) to move the copies. \
            Copies get new UUIDs, keep references and join the original's group; `added` lists \
            them. Locked items need `include_locked`. Errors: \
            `invalid_argument`, `not_found`, `ambiguous_ref`, `unsupported`, \
            `revision_mismatch`.",
        actions: &["duplicate_items"],
    },
    ToolGroup {
        name: "group_items",
        description: "`action`: `group_items` (`ids`, \
            `name`; a grouped item stands for its top group; gives `group`) or \
            `ungroup` (`ids`: groups, by UUID or name; a locked one needs `include_locked`). \
            Errors: `invalid_argument`, `not_found`, `ambiguous_ref`, `revision_mismatch`.",
        actions: &["group_items", "ungroup"],
    },
    ToolGroup {
        name: "clipboard",
        description: "Copy items as KiCad's clipboard text, and paste it. `action`: \
            `copy_items` (`ids`; `x`, `y`: the origin, by default the selection's centre; \
            gives `text`) or `paste` (`text` from copy_items or KiCad's Copy; `x`, `y`: where \
            the origin goes; `references`: unique (default), keep or remove; `clear_nets`; \
            `angle`, `flip`: turn, then flip, about (`x`, `y`)). \
            Pasted items get new UUIDs and nets by name; `added`, `nets_added` list what \
            was new. Errors: `invalid_argument`, `not_found`, `ambiguous_ref`, `unsupported`, \
            `revision_mismatch`.",
        actions: &["copy_items", "paste"],
    },
    ToolGroup {
        name: "board_tools",
        description: "`action`: `edit_tracks_and_vias`, `edit_text_and_graphics` (`filter`, `set`: \
            values, \"net_class\"/\"layer_defaults\"); `cleanup_tracks_and_vias` \
            (delete_*, merge_segments, `dry_run`; refuses stale fills); `remove_unused_pads` (`mode`); \
            `change_track_width`, `change_track_layer` (`ids`,`direction`); `rename_net` \
            (`net`, `name`), `delete_net` (`net`); `set_padstack`, `set_zone_settings` \
            (`id`, `padstack`/`settings`). Locked: renames take, cleanup keeps, deletes\
            /one-item edits refuse, rest skip unless `include_locked`. Errors: \
            `invalid_argument`, `not_found`, `ambiguous_ref`, `revision_mismatch`.",
        actions: &[
            "edit_tracks_and_vias",
            "edit_text_and_graphics",
            "cleanup_tracks_and_vias",
            "remove_unused_pads",
            "change_track_width",
            "change_track_layer",
            "rename_net",
            "delete_net",
            "set_padstack",
            "set_zone_settings",
        ],
    },
    ToolGroup {
        name: "libraries",
        description: "KiCad footprint libraries (global table, then the board's \
            `fp-lib-table`; `.pretty` folders only). `action`: `list_libraries`, \
            `search_footprints` (`query`, `library`, `limit` max 1000), \
            `get_library_footprint` (`library`, `name`), `place_footprint` (`library`, `name`, \
            `x`, `y`, `side`, `angle`, `reference`), `exchange_footprints` (`dry_run`), \
            `set_footprint_models` (`id`, `models`) and \
            `set_library_table` (add/change/remove; `global`). Errors: \
            `invalid_argument`, \
            `not_found`, `ambiguous_ref`, `io`, `unsupported`, `revision_mismatch`.",
        actions: &[
            "list_libraries",
            "search_footprints",
            "get_library_footprint",
            "place_footprint",
            "exchange_footprints",
            "set_footprint_models",
            "set_library_table",
        ],
    },
    ToolGroup {
        name: "board_setup",
        description: "Board Setup, by page: KiCad's page title in snake case, such as \
            `text_variables`. `action`: `get_board_setup` (`page`; gives `fields`), \
            `set_board_setup` (`page`, `fields`: those given change, a grid given replaces its \
            list; KiCad's checks apply; one undo step; gives `removed`) or `new_board` (`path` \
            of a new .kicad_pcb, `copper_layers`; writes it and its .kicad_pro as KiCad's New \
            Project does and opens it; refuses files already there). Rule, zone and tuning \
            pages are refused. Errors: `invalid_argument`, `not_found`, `io`, \
            `revision_mismatch`.",
        actions: &["get_board_setup", "set_board_setup", "new_board"],
    },
];

/// The group a v0 command is listed under, if any.
pub fn group_of(command: &str) -> Option<&'static ToolGroup> {
    GROUPS.iter().find(|g| g.actions.contains(&command))
}

/// The group named `name` that has actions to list.
pub fn listed_group(name: &str) -> Option<&'static ToolGroup> {
    GROUPS
        .iter()
        .find(|g| g.name == name && !g.actions.is_empty())
}

/// The group's listing. Its inputSchema is one flat object, as some clients take no `oneOf`,
/// `anyOf` or `allOf` at its top: `action` (an enum of the v0 names) and the union of the
/// commands' arguments. The tool's description says which arguments each action takes, and the
/// call is checked against the action's own command.
pub fn group_listing(group: &ToolGroup) -> Value {
    group_listing_from(group, &commands())
}

fn group_listing_from(group: &ToolGroup, all: &[CommandInfo]) -> Value {
    let mut defs = Map::new();
    // Each argument, with the actions that take it and each one's schema for it.
    let mut arguments: Vec<(String, Vec<(&str, Value)>)> = Vec::new();
    let mut required: Option<Vec<String>> = None;
    for action in group.actions {
        let Some(info) = all.iter().find(|c| c.name == *action) else {
            continue;
        };
        if let Some(Value::Object(own)) = info.input_schema.get("$defs") {
            defs.extend(own.clone());
        }
        if let Some(properties) = info.input_schema["properties"].as_object() {
            for (name, schema) in properties {
                if name == "command" {
                    continue;
                }
                match arguments.iter_mut().find(|(n, _)| n == name) {
                    Some((_, uses)) => uses.push((action, schema.clone())),
                    None => arguments.push((name.clone(), vec![(action, schema.clone())])),
                }
            }
        }
        let own: Vec<String> = info.input_schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str())
            .filter(|r| *r != "command")
            .map(str::to_string)
            .collect();
        required = Some(match required {
            None => own,
            Some(all) => all.into_iter().filter(|r| own.contains(r)).collect(),
        });
    }
    let mut properties = Map::new();
    properties.insert(
        "action".to_string(),
        json!({
            "description": "The command to run. The other arguments are its own; the tool's \
                description says which each action takes.",
            "type": "string",
            "enum": group.actions,
        }),
    );
    for (name, uses) in arguments {
        properties.insert(name, merged(&uses, group.actions.len()));
    }
    let mut required_all = vec!["action".to_string()];
    required_all.extend(required.unwrap_or_default());
    let mut input_schema = json!({
        "type": "object",
        "properties": properties,
        "required": required_all,
    });
    if !defs.is_empty() {
        input_schema["$defs"] = Value::Object(defs);
    }
    json!({
        "name": group.name,
        "description": group.description,
        "inputSchema": input_schema,
    })
}

/// One argument's schema from the schemas of the actions that take it. Where they differ, the
/// first one's shape is kept, made to take `null` if any does, unless one of them refers to a
/// definition or is a choice of shapes: then the argument is any of the distinct shapes, as a
/// `filter` of one action has fields another's lacks. Each action's description is given under
/// its name. An argument only some actions take says which.
fn merged(uses: &[(&str, Value)], actions: usize) -> Value {
    let without_description = |v: &Value| {
        let mut v = v.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("description");
        }
        v
    };
    let mut schema = without_description(&uses[0].1);
    let compound = |s: &Value| s.get("$ref").is_some() || s.get("anyOf").is_some();
    if uses.iter().any(|(_, s)| without_description(s) != schema)
        && uses.iter().any(|(_, s)| compound(s))
    {
        let mut shapes: Vec<Value> = Vec::new();
        for (_, s) in uses {
            let mut shape = without_description(s);
            if let Some(o) = shape.as_object_mut() {
                o.remove("default");
            }
            if !shapes.contains(&shape) {
                shapes.push(shape);
            }
        }
        schema = json!({ "anyOf": shapes });
    } else if uses.iter().any(|(_, s)| without_description(s) != schema) {
        let nullable = |s: &Value| match &s["type"] {
            Value::Array(types) => types.iter().any(|t| t == "null"),
            _ => s["anyOf"]
                .as_array()
                .is_some_and(|a| a.iter().any(|b| b["type"] == "null")),
        };
        if uses.iter().any(|(_, s)| nullable(s))
            && let Some(Value::String(t)) = schema.get("type").cloned()
        {
            schema["type"] = json!([t, "null"]);
        }
    }
    let descriptions: Vec<(&str, &str)> = uses
        .iter()
        .filter_map(|(a, s)| s["description"].as_str().map(|d| (*a, d)))
        .collect();
    let same = descriptions.windows(2).all(|w| w[0].1 == w[1].1);
    let mut description = if same {
        descriptions
            .first()
            .map(|(_, d)| d.to_string())
            .unwrap_or_default()
    } else {
        descriptions
            .iter()
            .map(|(a, d)| format!("`{a}`: {d}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if uses.len() < actions && same {
        let names: Vec<String> = uses.iter().map(|(a, _)| format!("`{a}`")).collect();
        description = format!("{} only. {description}", names.join(", "));
    }
    if !description.is_empty() {
        schema["description"] = Value::String(description);
    }
    schema
}

/// The arguments of a call to `group` as a v0 command's envelope fields: `action` becomes the
/// `command` tag. Refused when the group is unknown or the action isn't one of its own.
pub fn command_arguments(group: &str, arguments: &Value) -> Result<Value, ApiError> {
    let Some(tool) = listed_group(group) else {
        return Err(ApiError::invalid(format!("no grouped tool {group:?}")));
    };
    let Value::Object(fields) = arguments else {
        return Err(ApiError::invalid("the arguments aren't an object"));
    };
    if fields.contains_key("command") {
        return Err(ApiError::invalid(
            "unknown keys in the command: command (`action` names the command)",
        ));
    }
    let mut fields = fields.clone();
    let action = match fields.remove("action") {
        Some(Value::String(action)) => action,
        Some(_) | None => {
            return Err(ApiError::invalid(format!(
                "give the `action`: one of {}",
                tool.actions.join(", ")
            )));
        }
    };
    if !tool.actions.contains(&action.as_str()) {
        return Err(ApiError::invalid(format!(
            "{group} has no action {action:?}; its actions are {}",
            tool.actions.join(", ")
        )));
    }
    fields.insert("command".to_string(), Value::String(action));
    Ok(Value::Object(fields))
}

/// The envelope a call to `group` stands for: the v0 command its `action` names, with the
/// call's `board`, `expected_revision` and `frame`. The arguments are checked against that
/// command alone, so one another action takes, or one the action needs and lacks, is
/// `invalid_argument` naming the action.
pub fn envelope_for(group: &str, arguments: &Value) -> Result<Envelope, ApiError> {
    let fields = command_arguments(group, arguments)?;
    let action = fields["command"].as_str().unwrap_or_default().to_string();
    envelope_from(&fields).map_err(|mut e| {
        e.message = format!("{action}: {}", e.message);
        e
    })
}

/// The v0 command a call to `group` stands for.
pub fn command_for(group: &str, arguments: &Value) -> Result<Command, ApiError> {
    envelope_for(group, arguments).map(|e| e.command)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clipboard tool's description names each option `paste` takes.
    #[test]
    fn the_clipboard_description_names_every_paste_option() {
        let group = listed_group("clipboard").unwrap();
        for option in ["`references`", "`clear_nets`", "`angle`", "`flip`"] {
            assert!(group.description.contains(option), "{option}");
        }
        // `flip` flips to the other side, as `flip_items` does; mirroring is another command.
        assert!(!group.description.contains("mirror"));
    }

    #[test]
    fn every_action_is_a_command_in_one_group() {
        let names: Vec<String> = commands().into_iter().map(|c| c.name).collect();
        let mut seen = Vec::new();
        for group in GROUPS {
            for action in group.actions {
                assert!(
                    names.iter().any(|n| n == action),
                    "{action} isn't a command"
                );
                assert!(!seen.contains(action), "{action} is in two groups");
                seen.push(*action);
            }
            assert!(group.description.chars().count() <= 600, "{}", group.name);
        }
        assert_eq!(GROUPS.len(), 8);
    }

    #[test]
    fn a_call_reads_as_its_command() {
        let command = command_for(
            "transform_items",
            &json!({"action": "rotate_items", "ids": ["U1"], "angle": 90, "board": "b"}),
        )
        .unwrap();
        assert_eq!(command.name(), "rotate_items");
        let e = command_for("transform_items", &json!({"action": "save"})).unwrap_err();
        assert!(e.message.contains("no action"), "{e:?}");
        let e = command_for("transform_items", &json!({"ids": []})).unwrap_err();
        assert!(e.message.contains("action"), "{e:?}");
        let e = command_for("board_tools", &json!({"action": "save"})).unwrap_err();
        assert!(e.message.contains("no action"), "{e:?}");
        let e = command_for("no_such_tool", &json!({"action": "save"})).unwrap_err();
        assert!(e.message.contains("no grouped tool"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "edit_tracks_and_vias", "filter": {"net": "GND"}, "set": "net_class"}),
        )
        .unwrap();
        assert_eq!(command.name(), "edit_tracks_and_vias");
        let e = command_for(
            "board_tools",
            &json!({"action": "edit_tracks_and_vias", "set": {"width": 0.2}}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("edit_tracks_and_vias:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "edit_text_and_graphics", "filter": {"references": true},
                    "set": "layer_defaults"}),
        )
        .unwrap();
        assert_eq!(command.name(), "edit_text_and_graphics");
        let e = command_for(
            "board_tools",
            &json!({"action": "edit_text_and_graphics", "set": "net_class"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("edit_text_and_graphics:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "cleanup_tracks_and_vias", "merge_segments": false,
                    "dry_run": true}),
        )
        .unwrap();
        assert_eq!(command.name(), "cleanup_tracks_and_vias");
        let e = command_for(
            "board_tools",
            &json!({"action": "cleanup_tracks_and_vias", "set": "net_class"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("cleanup_tracks_and_vias:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "remove_unused_pads", "mode": "remove_all", "vias": true}),
        )
        .unwrap();
        assert_eq!(command.name(), "remove_unused_pads");
        let e = command_for(
            "board_tools",
            &json!({"action": "remove_unused_pads", "mode": "remove_all", "direction": "next"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("remove_unused_pads:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "change_track_width", "ids": ["T1"]}),
        )
        .unwrap();
        assert_eq!(command.name(), "change_track_width");
        let e = command_for(
            "board_tools",
            &json!({"action": "change_track_width", "ids": ["T1"], "mode": "remove_all"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("change_track_width:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "change_track_layer", "ids": ["T1"], "direction": "next"}),
        )
        .unwrap();
        assert_eq!(command.name(), "change_track_layer");
        let e = command_for(
            "board_tools",
            &json!({"action": "change_track_layer", "ids": ["T1"]}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("change_track_layer:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "rename_net", "net": "GND", "name": "AGND"}),
        )
        .unwrap();
        assert_eq!(command.name(), "rename_net");
        let e = command_for(
            "board_tools",
            &json!({"action": "rename_net", "net": "GND", "ids": ["T1"]}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("rename_net:"), "{e:?}");
        let command = command_for(
            "board_tools",
            &json!({"action": "delete_net", "net": "GND"}),
        )
        .unwrap();
        assert_eq!(command.name(), "delete_net");
        let e = command_for(
            "board_tools",
            &json!({"action": "delete_net", "net": "GND", "name": "AGND"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("delete_net:"), "{e:?}");
        let command = command_for(
            "arrange_items",
            &json!({"action": "align_items", "ids": ["U1", "U2"], "to": "top"}),
        )
        .unwrap();
        assert_eq!(command.name(), "align_items");
        let e = command_for(
            "arrange_items",
            &json!({"action": "align_items", "ids": ["U1"], "by": "vertical_gaps"}),
        )
        .unwrap_err();
        assert!(e.message.starts_with("align_items:"), "{e:?}");
    }

    #[test]
    fn the_listing_is_one_flat_object() {
        let group = listed_group("transform_items").unwrap();
        let listing = group_listing(group);
        let schema = &listing["inputSchema"];
        assert_eq!(schema["type"], "object");
        for combinator in ["oneOf", "anyOf", "allOf"] {
            assert!(schema.get(combinator).is_none(), "{combinator}: {schema}");
        }
        assert_eq!(schema["properties"]["action"]["enum"], json!(group.actions));
        assert!(schema["properties"].get("command").is_none());
        assert_eq!(schema["required"], json!(["action", "ids"]));
        let properties = schema["properties"].as_object().unwrap();
        for name in [
            "ids",
            "dx",
            "dy",
            "x",
            "y",
            "angle",
            "about",
            "grid",
            "direction",
            "include_locked",
            "board",
            "expected_revision",
            "frame",
        ] {
            let p = &properties[name];
            assert!(
                p["description"].as_str().is_some_and(|d| !d.is_empty()),
                "{name}: {p}"
            );
        }
        // Only some actions take `angle`, and the two `direction`s differ.
        let angle = properties["angle"]["description"].as_str().unwrap();
        assert!(angle.contains("`rotate_items` only"), "{angle}");
        let direction = properties["direction"]["description"].as_str().unwrap();
        assert!(
            direction.contains("`flip_items`") && direction.contains("`mirror_items`"),
            "{direction}"
        );
        assert_eq!(properties["direction"]["type"], json!(["string", "null"]));
        // The definitions the arguments refer to come along.
        assert!(schema["$defs"]["About"].is_object(), "{schema}");
    }

    #[test]
    fn shared_arguments_take_each_actions_shape() {
        let listing = group_listing(listed_group("board_tools").unwrap());
        let schema = &listing["inputSchema"];
        for combinator in ["oneOf", "anyOf", "allOf"] {
            assert!(schema.get(combinator).is_none(), "{combinator}: {schema}");
        }
        let filter = &schema["properties"]["filter"];
        assert_eq!(
            filter["anyOf"],
            json!([{"$ref": "#/$defs/TrackFilter"}, {"$ref": "#/$defs/GraphicFilter"}]),
            "{filter}"
        );
        let set = &schema["properties"]["set"];
        assert_eq!(set["anyOf"].as_array().unwrap().len(), 2, "{set}");
        let description = set["description"].as_str().unwrap();
        assert!(
            description.contains("`edit_tracks_and_vias`")
                && description.contains("`edit_text_and_graphics`"),
            "{description}"
        );
        for def in ["TrackFilter", "GraphicFilter", "TrackEdit", "GraphicEdit"] {
            assert!(schema["$defs"][def].is_object(), "{def}: {schema}");
        }
    }

    #[test]
    fn a_call_is_checked_against_its_own_action() {
        let e = command_for(
            "transform_items",
            &json!({"action": "rotate_items", "ids": ["U1"], "angle": 90, "dx": 1}),
        )
        .unwrap_err();
        assert_eq!(e.code, lf_api::ErrorCode::InvalidArgument);
        assert!(
            e.message.starts_with("rotate_items:") && e.message.contains("dx"),
            "{e:?}"
        );
        let e = command_for(
            "transform_items",
            &json!({"action": "rotate_items", "ids": ["U1"]}),
        )
        .unwrap_err();
        assert_eq!(e.code, lf_api::ErrorCode::InvalidArgument);
        assert!(
            e.message.starts_with("rotate_items:") && e.message.contains("angle"),
            "{e:?}"
        );
    }
}
