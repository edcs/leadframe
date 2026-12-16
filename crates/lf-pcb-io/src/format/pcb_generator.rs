// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_GENERATOR* )) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A generator without a UUID in the file writes none.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `generated`.

use lf_board::{Board, Generator, GeneratorKind, GeneratorValue};
use lf_geom::format_angle;
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_poly_pts, format_uuid};
use super::header::{boolean, list, num, sym, text};
use super::pcb_group::sorted_member_ids;
use super::pcb_track::format_via;

/// `format( const PCB_GENERATOR* )`. `None` for the ghost tuning patterns and microvia stacks
/// KiCad doesn't write: ones with no members.
pub(crate) fn format_generator(generator: &Generator, board: Option<&Board>) -> Option<Node> {
    if generator.members.is_empty()
        && matches!(
            generator.kind,
            GeneratorKind::TuningPattern | GeneratorKind::ViaStack
        )
    {
        return None;
    }
    let mut items = vec![sym("generated")];
    if let Some(uuid) = &generator.uuid {
        items.push(format_uuid(uuid));
    }
    items.push(list("type", vec![sym(generator.kind.type_token())]));
    items.push(list("name", vec![text(generator.name())]));
    items.push(list("layer", vec![text(&generator.layer.name())]));
    if generator.locked {
        items.push(boolean("locked", true));
    }

    for (key, value) in &generator.properties {
        items.push(match value {
            // Numbers aren't quoted, and are written to ten significant digits.
            GeneratorValue::Number(n) => list(key, vec![Node::Number(format_angle(*n))]),
            GeneratorValue::Bool(b) => boolean(key, *b),
            GeneratorValue::Point(p) => list(key, vec![list("xy", vec![num(p.x), num(p.y)])]),
            GeneratorValue::Chain(chain) => list(key, vec![format_poly_pts(chain)]),
            // Unitless integer pairs.
            GeneratorValue::Cells(cells) => {
                let mut cells_node = vec![sym("cells")];
                for c in cells {
                    cells_node.push(list(
                        "ij",
                        vec![Node::Number(c.x.to_string()), Node::Number(c.y.to_string())],
                    ));
                }
                list(key, vec![Node::List(cells_node)])
            }
            GeneratorValue::Text(s) => list(key, vec![text(s)]),
        });
    }

    if !generator.templates.is_empty() {
        let mut templates = vec![sym("templates")];
        for (name, via) in &generator.templates {
            templates.push(list(
                "template",
                vec![list("name", vec![text(name)]), format_via(via, board)],
            ));
        }
        items.push(Node::List(templates));
    }

    let mut members = vec![sym("members")];
    members.extend(
        sorted_member_ids(&generator.members, board, false)
            .iter()
            .map(|id| text(id)),
    );
    items.push(Node::List(members));
    format_custom_properties(&generator.custom_properties, &mut items);
    Some(Node::List(items))
}
