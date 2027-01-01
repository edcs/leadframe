// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The JSON Schemas of interface v0, derived from the Rust types.
//!
//! `cargo xtask schema` writes [`files`] to `schemas/v0/`. The same per-command schemas and
//! descriptions make the MCP tool list.

use schemars::{JsonSchema, schema_for};
use serde_json::{Map, Value, json};

use crate::command::{Envelope, FRAME_COMMANDS};
use crate::error::ApiError;
use crate::result::{
    AddItemsResult, BoardInfo, BoardSetupPage, BoardSummary, ChangeSet, ChangeTrackLayerResult,
    ChangeTrackWidthResult, CleanupTracksAndViasResult, ConnectedList, CopyItemsResult,
    DuplicateItemsResult, EditTextAndGraphicsResult, EditTracksAndViasResult, ExchangeReport,
    FootprintList, FootprintSearch, FoundItems, GroupItemsResult, ItemDetail, LibraryFootprint,
    LibraryList, Measured, MirrorItemsResult, Mutation, NetList, OpenBoards, OutlineResult,
    PasteResult, PlaceFootprintResult, PropertyList, RemoveUnusedPadsResult, RenderedPng, Saved,
    SetPropertiesResult, SetupMutation, UnconnectedList,
};

/// The interface version the schemas describe.
pub const VERSION: &str = "v0";

/// One command, as an MCP tool or a reader of the schemas sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandInfo {
    /// The `command` tag, such as `move_footprint`.
    pub name: String,
    /// The variant's doc comment, as one paragraph per blank-line-separated block.
    pub description: String,
    /// The schema of an envelope holding this command: its fields, the `command` tag, and the
    /// optional `board` and `expected_revision`, and `frame` for a command with coordinates.
    pub input_schema: Value,
    /// The name of its result schema, or `None` when it has no result yet.
    pub result: Option<&'static str>,
}

/// The result schema a command returns.
fn result_of(command: &str) -> Option<&'static str> {
    Some(match command {
        "open_board" | "new_board" => "board_info",
        "list_open" => "open_boards",
        "board_summary" => "board_summary",
        "list_footprints" => "footprint_list",
        "get_item" => "item_detail",
        "move_footprint"
        | "rotate_footprint"
        | "move_group"
        | "batch"
        | "undo"
        | "redo"
        | "delete_items"
        | "set_footprint_models"
        | "set_padstack"
        | "set_zone_settings"
        | "move_items"
        | "move_items_to"
        | "rotate_items"
        | "flip_items"
        | "align_items"
        | "distribute_items"
        | "position_relative"
        | "swap_positions"
        | "swap_pad_nets"
        | "ungroup"
        | "justify_text"
        | "rename_net"
        | "delete_net" => "mutation",
        "mirror_items" => "mirror_items_result",
        "duplicate_items" => "duplicate_items_result",
        "group_items" => "group_items_result",
        "copy_items" => "copy_items_result",
        "paste" => "paste_result",
        "edit_tracks_and_vias" => "edit_tracks_and_vias_result",
        "edit_text_and_graphics" => "edit_text_and_graphics_result",
        "cleanup_tracks_and_vias" => "cleanup_tracks_and_vias_result",
        "remove_unused_pads" => "remove_unused_pads_result",
        "change_track_width" => "change_track_width_result",
        "change_track_layer" => "change_track_layer_result",
        "save" => "saved",
        "render_png" => "rendered_png",
        "find_items" => "found_items",
        "list_nets" => "net_list",
        "measure" => "measured",
        "board_outline" => "board_outline",
        "list_unconnected" => "unconnected_list",
        "list_connected" => "connected_list",
        "describe_properties" => "property_list",
        "set_properties" => "set_properties_result",
        "add_items" => "add_items_result",
        "list_libraries" => "library_list",
        "get_library_footprint" => "library_footprint",
        "search_footprints" => "footprint_search",
        "place_footprint" => "place_footprint_result",
        "exchange_footprints" => "exchange_report",
        "set_library_table" => "library_list",
        "get_board_setup" => "board_setup_page",
        "set_board_setup" => "setup_mutation",
        _ => return None,
    })
}

fn schema_value<T: JsonSchema>() -> Value {
    let mut value = schema_for!(T).to_value();
    unwrap_descriptions(&mut value);
    value
}

/// Joins the lines of each paragraph of every description, so a doc comment's line breaks
/// don't reach agents.
fn unwrap_descriptions(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "description"
                    && let Value::String(text) = v
                {
                    *text = text
                        .split("\n\n")
                        .map(|p| p.split('\n').map(str::trim).collect::<Vec<_>>().join(" "))
                        .collect::<Vec<_>>()
                        .join("\n\n");
                } else {
                    unwrap_descriptions(v);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(unwrap_descriptions),
        _ => {}
    }
}

/// The schema of [`Envelope`]: any command, with `board` and `expected_revision`.
pub fn envelope_schema() -> Value {
    schema_value::<Envelope>()
}

/// Every command, in the order the interface defines them.
pub fn commands() -> Vec<CommandInfo> {
    let envelope = envelope_schema();
    let empty = Map::new();
    let envelope_props = envelope["properties"].as_object().unwrap_or(&empty);
    let defs = envelope.get("$defs").cloned().unwrap_or(json!({}));
    let variants = envelope["oneOf"].as_array().cloned().unwrap_or_default();
    variants
        .iter()
        .filter_map(|variant| {
            let name = variant["properties"]["command"]["const"]
                .as_str()?
                .to_string();
            let description = variant["description"].as_str().unwrap_or("").to_string();
            let mut properties = variant["properties"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            // The envelope's fields: on the wire a batch's expected revision is the envelope's.
            for (key, value) in envelope_props {
                if key == "frame" && !FRAME_COMMANDS.contains(&name.as_str()) {
                    continue;
                }
                properties.insert(key.clone(), value.clone());
            }
            let properties = Value::Object(properties);
            let defs = used_defs(&properties, &defs);
            let mut input_schema = json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "title": name,
                "description": description,
                "type": "object",
                "properties": properties,
                "required": variant["required"].clone(),
            });
            if !defs.is_empty() {
                input_schema["$defs"] = Value::Object(defs);
            }
            Some(CommandInfo {
                result: result_of(&name),
                name,
                description,
                input_schema,
            })
        })
        .collect()
}

/// The definitions `value` refers to, directly or through other definitions.
fn used_defs(value: &Value, defs: &Value) -> Map<String, Value> {
    let mut used = Map::new();
    let mut pending = Vec::new();
    collect_refs(value, &mut pending);
    while let Some(name) = pending.pop() {
        if used.contains_key(&name) {
            continue;
        }
        if let Some(def) = defs.get(&name) {
            collect_refs(def, &mut pending);
            used.insert(name, def.clone());
        }
    }
    used
}

/// The names of the `#/$defs/...` references in `value`.
fn collect_refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                if key == "$ref"
                    && let Some(name) = v.as_str().and_then(|r| r.strip_prefix("#/$defs/"))
                {
                    out.push(name.to_string());
                }
                collect_refs(v, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| collect_refs(v, out)),
        _ => {}
    }
}

/// Every result schema, by name.
pub fn results() -> Vec<(&'static str, Value)> {
    vec![
        ("board_info", schema_value::<BoardInfo>()),
        ("open_boards", schema_value::<OpenBoards>()),
        ("board_summary", schema_value::<BoardSummary>()),
        ("footprint_list", schema_value::<FootprintList>()),
        ("item_detail", schema_value::<ItemDetail>()),
        ("mutation", schema_value::<Mutation>()),
        ("saved", schema_value::<Saved>()),
        ("rendered_png", schema_value::<RenderedPng>()),
        ("found_items", schema_value::<FoundItems>()),
        ("net_list", schema_value::<NetList>()),
        ("measured", schema_value::<Measured>()),
        ("board_outline", schema_value::<OutlineResult>()),
        ("unconnected_list", schema_value::<UnconnectedList>()),
        ("connected_list", schema_value::<ConnectedList>()),
        ("property_list", schema_value::<PropertyList>()),
        (
            "set_properties_result",
            schema_value::<SetPropertiesResult>(),
        ),
        ("add_items_result", schema_value::<AddItemsResult>()),
        ("library_list", schema_value::<LibraryList>()),
        ("library_footprint", schema_value::<LibraryFootprint>()),
        ("footprint_search", schema_value::<FootprintSearch>()),
        (
            "place_footprint_result",
            schema_value::<PlaceFootprintResult>(),
        ),
        ("exchange_report", schema_value::<ExchangeReport>()),
        ("mirror_items_result", schema_value::<MirrorItemsResult>()),
        (
            "duplicate_items_result",
            schema_value::<DuplicateItemsResult>(),
        ),
        ("group_items_result", schema_value::<GroupItemsResult>()),
        ("copy_items_result", schema_value::<CopyItemsResult>()),
        ("paste_result", schema_value::<PasteResult>()),
        (
            "edit_tracks_and_vias_result",
            schema_value::<EditTracksAndViasResult>(),
        ),
        (
            "edit_text_and_graphics_result",
            schema_value::<EditTextAndGraphicsResult>(),
        ),
        (
            "cleanup_tracks_and_vias_result",
            schema_value::<CleanupTracksAndViasResult>(),
        ),
        (
            "remove_unused_pads_result",
            schema_value::<RemoveUnusedPadsResult>(),
        ),
        (
            "change_track_width_result",
            schema_value::<ChangeTrackWidthResult>(),
        ),
        (
            "change_track_layer_result",
            schema_value::<ChangeTrackLayerResult>(),
        ),
        ("board_setup_page", schema_value::<BoardSetupPage>()),
        ("setup_mutation", schema_value::<SetupMutation>()),
        ("api_error", schema_value::<ApiError>()),
        ("change_set", schema_value::<ChangeSet>()),
    ]
}

/// The files of `schemas/v0/`, as paths relative to it and their text: `envelope.json`,
/// `commands/<name>.json`, `results/<name>.json`, and `index.json`, which lists the commands
/// with their descriptions and result schemas.
pub fn files() -> Vec<(String, String)> {
    let mut out = vec![("envelope.json".to_string(), pretty(&envelope_schema()))];
    let commands = commands();
    let index: Vec<Value> = commands
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "description": c.description,
                "schema": format!("commands/{}.json", c.name),
                "result": c.result.map(|r| format!("results/{r}.json")),
            })
        })
        .collect();
    for command in &commands {
        out.push((
            format!("commands/{}.json", command.name),
            pretty(&command.input_schema),
        ));
    }
    for (name, schema) in results() {
        out.push((format!("results/{name}.json"), pretty(&schema)));
    }
    out.push((
        "index.json".to_string(),
        pretty(&json!({
            "version": VERSION,
            "envelope": "envelope.json",
            "error": "results/api_error.json",
            "change_set": "results/change_set.json",
            "commands": index,
        })),
    ));
    out
}

fn pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_a_schema_a_description_and_a_result() {
        let commands = commands();
        let names: Vec<&str> = commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "open_board",
                "list_open",
                "board_summary",
                "list_footprints",
                "get_item",
                "move_footprint",
                "rotate_footprint",
                "move_group",
                "batch",
                "undo",
                "redo",
                "save",
                "render_png",
                "find_items",
                "list_nets",
                "measure",
                "board_outline",
                "list_unconnected",
                "list_connected",
                "describe_properties",
                "set_properties",
                "add_items",
                "delete_items",
                "set_footprint_models",
                "set_padstack",
                "set_zone_settings",
                "move_items",
                "move_items_to",
                "rotate_items",
                "flip_items",
                "mirror_items",
                "duplicate_items",
                "align_items",
                "distribute_items",
                "position_relative",
                "swap_positions",
                "swap_pad_nets",
                "group_items",
                "ungroup",
                "justify_text",
                "copy_items",
                "paste",
                "edit_tracks_and_vias",
                "edit_text_and_graphics",
                "cleanup_tracks_and_vias",
                "remove_unused_pads",
                "change_track_width",
                "change_track_layer",
                "rename_net",
                "delete_net",
                "list_libraries",
                "get_library_footprint",
                "search_footprints",
                "place_footprint",
                "exchange_footprints",
                "set_library_table",
                "get_board_setup",
                "set_board_setup",
                "new_board"
            ]
        );
        for c in &commands {
            assert!(!c.description.is_empty(), "{}", c.name);
            assert!(!c.description.contains(" \n"), "{}", c.name);
            assert!(
                c.input_schema["properties"]["board"].is_object(),
                "{}",
                c.name
            );
            assert!(c.result.is_some(), "{}", c.name);
            assert_eq!(
                c.input_schema["properties"]["frame"].is_object(),
                FRAME_COMMANDS.contains(&c.name.as_str()),
                "{}",
                c.name
            );
        }
    }

    #[test]
    fn the_batch_schema_resolves_its_commands() {
        let batch = commands().into_iter().find(|c| c.name == "batch").unwrap();
        let reference = batch.input_schema["properties"]["commands"]["items"]["$ref"]
            .as_str()
            .unwrap()
            .to_string();
        let def = reference.strip_prefix("#/$defs/").unwrap();
        assert!(batch.input_schema["$defs"][def].is_object());
        // A command defines only what it uses: the frame for a move, nothing for an undo.
        let mv = commands()
            .into_iter()
            .find(|c| c.name == "move_footprint")
            .unwrap();
        let defs = mv.input_schema["$defs"].as_object().unwrap();
        assert!(defs.contains_key("Frame"), "{defs:?}");
        assert!(!defs.contains_key("BatchStep"), "{defs:?}");
        let undo = commands().into_iter().find(|c| c.name == "undo").unwrap();
        assert!(
            undo.input_schema.get("$defs").is_none(),
            "nothing to define"
        );
    }

    #[test]
    fn the_files_are_the_same_every_time() {
        assert_eq!(files(), files());
    }
}
