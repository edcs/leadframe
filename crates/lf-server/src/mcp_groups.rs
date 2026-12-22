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
        description: "Move, turn, flip or mirror items, by UUID or reference, as KiCad's editor \
            does a selection; `action` picks one: `move_items` (`dx`, `dy`), `move_items_to` \
            (the centre to `x`, `y`), `rotate_items` (`angle`, degrees counter-clockwise), \
            `flip_items` (to the other side) or `mirror_items` (`direction`; footprints are \
            skipped). `about`: \"centre\" (default), \"anchor\" or {x, y}; `grid` snaps the \
            centre. A locked item refuses the call unless `include_locked`. Errors: \
            `invalid_argument`, `not_found`, `ambiguous_ref`, `unsupported`, \
            `revision_mismatch`.",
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
        description: "Align, distribute, place relative and swap items.",
        actions: &[],
    },
    ToolGroup {
        name: "duplicate_items",
        description: "Duplicate items.",
        actions: &[],
    },
    ToolGroup {
        name: "group_items",
        description: "Group and ungroup items.",
        actions: &[],
    },
    ToolGroup {
        name: "clipboard",
        description: "Copy items as KiCad's clipboard text, and paste it.",
        actions: &[],
    },
    ToolGroup {
        name: "board_tools",
        description: "KiCad's board-wide tools.",
        actions: &[],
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

/// The group's listing: an inputSchema with `action` (an enum of the v0 names) and a `oneOf` of
/// each command's arguments, `action` standing for its `command` tag.
pub fn group_listing(group: &ToolGroup) -> Value {
    group_listing_from(group, &commands())
}

fn group_listing_from(group: &ToolGroup, all: &[CommandInfo]) -> Value {
    let mut defs = Map::new();
    let mut branches = Vec::new();
    for action in group.actions {
        let Some(info) = all.iter().find(|c| c.name == *action) else {
            continue;
        };
        let mut schema = info.input_schema.clone();
        if let Some(object) = schema.as_object_mut() {
            object.remove("$schema");
            if let Some(Value::Object(own)) = object.remove("$defs") {
                defs.extend(own);
            }
        }
        if let Some(properties) = schema["properties"].as_object_mut() {
            properties.remove("command");
            properties.insert("action".to_string(), json!({"const": action}));
        }
        if let Some(required) = schema["required"].as_array_mut() {
            required.retain(|r| r != "command");
            required.insert(0, json!("action"));
        }
        branches.push(schema);
    }
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "description": "The command to run; the other arguments are its own.",
                "enum": group.actions,
            },
        },
        "required": ["action"],
        "oneOf": branches,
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
/// call's `board`, `expected_revision` and `frame`.
pub fn envelope_for(group: &str, arguments: &Value) -> Result<Envelope, ApiError> {
    envelope_from(&command_arguments(group, arguments)?)
}

/// The v0 command a call to `group` stands for.
pub fn command_for(group: &str, arguments: &Value) -> Result<Command, ApiError> {
    envelope_for(group, arguments).map(|e| e.command)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(GROUPS.len(), 6);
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
        let e = command_for("arrange_items", &json!({"action": "align_items"})).unwrap_err();
        assert!(e.message.contains("no grouped tool"), "{e:?}");
    }

    #[test]
    fn the_listing_has_an_action_and_a_branch_per_command() {
        let group = listed_group("transform_items").unwrap();
        let listing = group_listing(group);
        let schema = &listing["inputSchema"];
        assert_eq!(schema["properties"]["action"]["enum"], json!(group.actions));
        let branches = schema["oneOf"].as_array().unwrap();
        assert_eq!(branches.len(), group.actions.len());
        for (branch, action) in branches.iter().zip(group.actions) {
            assert_eq!(branch["properties"]["action"]["const"], *action);
            assert!(branch["properties"].get("command").is_none());
            assert_eq!(branch["required"][0], "action");
            assert!(branch["properties"]["board"].is_object());
        }
        // The definitions the branches refer to come along.
        assert!(schema["$defs"]["About"].is_object(), "{schema}");
    }
}
