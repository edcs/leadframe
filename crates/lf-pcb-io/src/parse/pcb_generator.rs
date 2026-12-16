// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseGENERATOR, parseGENERATOR_templates, the generator half of resolveGroups) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". `parseGENERATOR` returns the generator, where KiCad queues a `GENERATOR_INFO` and `resolveGroups` makes the object after the whole file is read; the object is made here, from the layer and properties the file gave, and the members are resolved by `resolve_groups`. The generator's name token is read and dropped, as `resolveGroups` never uses it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `generated`: tuning patterns, via stacks and via stitching areas.

use std::collections::BTreeMap;

use lf_board::{Generator, GeneratorKind, GeneratorValue, PcbLayerId, Via};
use lf_geom::{ShapeLineChain, Vector2I};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{atom, bad, child_list, double, end, int, symbol, symbol_or_number};
use super::item_tokens::{
    parse_board_item_layer, parse_custom_property, parse_outline_points, parse_point,
};
use super::pcb_group::parse_members;
use super::pcb_track::parse_pcb_via;
use crate::reader::ReadError;

/// `parseGENERATOR_templates`: the named items of `(templates (template (name ..) (via ..)))`.
fn parse_templates(
    args: &[Node],
    ctx: &mut ReadContext,
    section: &str,
) -> Result<Vec<(String, Via)>, ReadError> {
    let mut out = Vec::new();
    for template in args {
        let (head, parts) = child_list(template, section)?;
        if head != "template" {
            return Err(bad(section, "expecting template"));
        }
        let mut name = String::new();
        let mut parsed = None;
        for part in parts {
            let (inner, a) = child_list(part, section)?;
            match inner {
                "name" => {
                    name = symbol_or_number(a.first(), section, "template name")?;
                    end(a, 1, section)?;
                }
                // A duplicate item in the same block replaces the previous one.
                "via" => parsed = Some(parse_pcb_via(part, ctx)?),
                _ => return Err(bad(section, "expecting name or via")),
            }
        }
        if let Some(via) = parsed {
            out.push((name, via));
        }
    }
    Ok(out)
}

/// `parseGENERATOR`, and the object `resolveGroups` makes from it. `None` for a ghost the
/// previous versions could save: a tuning pattern or via stack with no members.
pub(crate) fn parse_generator(
    node: &Node,
    ctx: &mut ReadContext,
) -> Result<Option<Generator>, ReadError> {
    let section = "generated";
    let children = node.children();

    // The first token is the UUID. For formats [20231007, 20231215) it was `id`.
    let first = children
        .first()
        .ok_or_else(|| bad(section, "expecting uuid"))?;
    let (head, a) = child_list(first, section)?;
    if head != "uuid" && head != "id" {
        return Err(bad(section, "expecting uuid"));
    }
    let uuid = match a.first().and_then(atom) {
        Some(text) => lf_board::Kiid::parse(text),
        None => return Err(bad(section, "expecting a UUID")),
    };
    end(a, 1, section)?;

    let mut generator_type = String::new();
    let mut layer = PcbLayerId::F_CU;
    let mut locked = false;
    let mut members = Vec::new();
    let mut templates = Vec::new();
    let mut custom_properties = BTreeMap::new();
    let mut properties: BTreeMap<String, GeneratorValue> = BTreeMap::new();

    for child in &children[1..] {
        let (head, a) = child_list(child, section)?;
        match head {
            "type" => {
                generator_type = symbol(a.first(), section, "generator type")?;
                end(a, 1, section)?;
            }
            // The name is the class's, not the file's.
            "name" => {
                symbol(a.first(), section, "generator name")?;
                end(a, 1, section)?;
            }
            "locked" => {
                locked = matches!(a.first(), Some(Node::Symbol(s)) if s == "yes");
                end(a, 1, section)?;
            }
            "layer" => layer = parse_board_item_layer(a, ctx, section)?,
            "members" => members = parse_members(a, section)?,
            "templates" => templates = parse_templates(a, ctx, section)?,
            "custom_property" => parse_custom_property(a, &mut custom_properties, section)?,
            name => {
                let value = parse_property_value(a, section)?;
                // `emplace`: the first value a name gets stays.
                properties.entry(name.to_string()).or_insert(value);
            }
        }
    }

    // Previous versions had bugs which could save ghost tuning patterns. Ignore them, and
    // ignore member-less microvia stacks already sitting in files for the same reason.
    if members.is_empty() && (generator_type == "tuning_pattern" || generator_type == "via_stack") {
        crate::reader::note_drop(crate::reader::DROP_GENERATOR_WITHOUT_MEMBERS);
        return Ok(None);
    }

    let kind = GeneratorKind::from_type(&generator_type).ok_or_else(|| {
        bad(
            section,
            format!("Cannot create generated object of type '{generator_type}'"),
        )
    })?;
    // `SetTemplateItem( "via", ... )` is the only template a generator takes.
    let template = templates
        .into_iter()
        .rev()
        .find(|(name, _)| name == "via")
        .map(|(_, via)| via);
    let mut generator = Generator::from_file(kind, layer, &properties, template);
    generator.uuid = uuid;
    generator.locked = locked;
    generator.members = members;
    generator.custom_properties = custom_properties;
    Ok(Some(generator))
}

/// The value of a property `(name value)`: a bool, a number, a string, `(xy ..)`, `(pts ..)`
/// or `(cells ..)`.
fn parse_property_value(args: &[Node], section: &str) -> Result<GeneratorValue, ReadError> {
    let value = match args.first() {
        Some(Node::Symbol(s)) if s == "yes" => GeneratorValue::Bool(true),
        Some(Node::Symbol(s)) if s == "no" => GeneratorValue::Bool(false),
        Some(n @ Node::Number(_)) => GeneratorValue::Number(double(Some(n), section, "value")?),
        Some(Node::Str(s)) => GeneratorValue::Text(s.clone()),
        Some(list @ Node::List(_)) => match list.head() {
            Some("xy") => GeneratorValue::Point(parse_point(list.children(), section)?),
            Some("pts") => {
                let mut chain = ShapeLineChain::new();
                for point in list.children() {
                    parse_outline_points(point, &mut chain, section)?;
                }
                GeneratorValue::Chain(chain)
            }
            Some("cells") => {
                let mut cells = Vec::new();
                for cell in list.children() {
                    let (head, a) = child_list(cell, section)?;
                    if head != "ij" {
                        return Err(bad(section, "expecting ij"));
                    }
                    let column = int(a.first(), section, "column index")?;
                    let row = int(a.get(1), section, "row index")?;
                    end(a, 2, section)?;
                    cells.push(Vector2I::new(column, row));
                }
                GeneratorValue::Cells(cells)
            }
            _ => return Err(bad(section, "expecting xy, pts or cells")),
        },
        _ => {
            return Err(bad(section, "expecting a number, symbol, string or ("));
        }
    };
    // After the value the property's own list has nothing more.
    end(args, 1, section)?;
    Ok(value)
}
