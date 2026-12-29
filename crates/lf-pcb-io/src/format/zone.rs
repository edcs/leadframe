// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const ZONE* ), formatCopperOrGraphicalZone, formatRuleArea, formatZoneHeader, formatZonePolygon, format( const ZONE_LAYER_PROPERTIES& ), formatPolyPts, formatLayers), common/io/kicad/kicad_io_utils.cpp (FormatBool, FormatUuid, FormatCustomProperties) @ e3efa3e
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. The zone's net is written only when the zone has a name for it (KiCad checks the net code is above zero), and the layers are cut to those the board has enabled only when a board is given, as `GetBoard()` is null for a zone on its own.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `zone`.

use std::cmp::Ordering;

use lf_board::{
    Board, CornerSmoothing, IslandRemovalMode, ItemId, LayerSet, PcbLayerId, PlacementSource,
    TeardropType, ThievingPattern, Zone, ZoneBorderDisplayStyle, ZoneConnection, ZoneFillMode,
    cmp_zones,
};
use lf_geom::format_double;
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_layer, format_layers_for, format_poly_pts, format_uuid,
};
use super::footprint::str_num_cmp_strict;
use super::header::{boolean, list, num, sym, text};

/// `ZONE::cmp_zones`, ending on the UUID: KiCad ends on the pointer after that, which the
/// stable sort stands in for. A zone without a UUID, a teardrop, compares by its arena key.
pub(crate) fn compare_zones(a: (&Zone, ItemId), b: (&Zone, ItemId)) -> Ordering {
    cmp_zones(a.0, b.0, &str_num_cmp_strict)
        .then_with(|| a.0.uuid.unwrap_or(a.1).cmp(&b.0.uuid.unwrap_or(b.1)))
}

fn double(v: f64) -> Node {
    Node::Number(format_double(v))
}

fn allowed(not_allowed: bool) -> Node {
    sym(if not_allowed {
        "not_allowed"
    } else {
        "allowed"
    })
}

/// `format( const ZONE* )`: a rule area, or a copper or graphical zone. A zone in a footprint
/// is written in the library frame, as it is stored.
pub(crate) fn format_zone(zone: &Zone, board: Option<&Board>) -> Node {
    if zone.is_rule_area {
        format_rule_area(zone, board)
    } else {
        format_copper_or_graphical_zone(zone, board)
    }
}

/// `formatCopperOrGraphicalZone`.
fn format_copper_or_graphical_zone(zone: &Zone, board: Option<&Board>) -> Node {
    let mut items = vec![sym("zone")];

    if zone.is_on_copper_layer()
        && let Some(net) = &zone.net
    {
        items.push(list("net", vec![text(net)]));
    }

    format_zone_header(zone, board, &mut items);

    if zone.priority > 0 {
        // KiCad prints the unsigned priority with `%d` (pcb_io_kicad_sexpr.cpp), so a value
        // above `i32::MAX` comes out negative.
        items.push(list(
            "priority",
            vec![Node::Number((zone.priority as i32).to_string())],
        ));
    }

    // Add teardrop keywords in file: (attr (teardrop (type xxx))).
    if zone.is_teardrop_area() {
        let kind = if zone.teardrop_type == TeardropType::ViaPad {
            "padvia"
        } else {
            "track_end"
        };
        items.push(list(
            "attr",
            vec![list("teardrop", vec![list("type", vec![sym(kind)])])],
        ));
    }

    let mut connect = vec![sym("connect_pads")];
    match zone.pad_connection {
        // The default option is not saved or loaded.
        ZoneConnection::Thermal => {}
        ZoneConnection::ThtThermal => connect.push(sym("thru_hole_only")),
        ZoneConnection::Full => connect.push(sym("yes")),
        ZoneConnection::None => connect.push(sym("no")),
    }
    connect.push(list("clearance", vec![num(zone.local_clearance())]));
    items.push(Node::List(connect));

    items.push(list("min_thickness", vec![num(zone.min_thickness)]));

    items.push(format_fill(zone));

    for (layer, properties) in &zone.layer_properties {
        // Do not store the layer properties if no value is actually set.
        if let Some((x, y)) = properties.hatching_offset {
            items.push(list(
                "property",
                vec![
                    list("layer", vec![text(&layer.name())]),
                    list("hatch_position", vec![list("xy", vec![num(x), num(y)])]),
                ],
            ));
        }
    }

    format_zone_polygon(zone, &mut items);

    // Save the PolysList (filled areas).
    for layer in zone.layer_set().seq() {
        let Some(fill) = zone.filled.get(&layer) else {
            continue;
        };
        for (ii, polygon) in fill.polys.iter().enumerate() {
            let mut node = vec![
                sym("filled_polygon"),
                list("layer", vec![text(&layer.name())]),
            ];
            if zone.is_island(layer, ii) {
                node.push(boolean("island", true));
            }
            node.push(format_poly_pts(&polygon[0]));
            items.push(Node::List(node));
        }
    }

    format_custom_properties(&zone.custom_properties, &mut items);
    Node::List(items)
}

/// `formatRuleArea`: the shared header, the keepout and placement settings and the outline.
/// The copper zone's settings (priority, pad connection, fill and its polygons) aren't
/// written for a rule area.
fn format_rule_area(zone: &Zone, board: Option<&Board>) -> Node {
    let mut items = vec![sym("zone")];

    format_zone_header(zone, board, &mut items);

    // Keepout settings.
    items.push(list(
        "keepout",
        vec![
            list("tracks", vec![allowed(zone.do_not_allow_tracks)]),
            list("vias", vec![allowed(zone.do_not_allow_vias)]),
            list("pads", vec![allowed(zone.do_not_allow_pads)]),
            list("copperpour", vec![allowed(zone.do_not_allow_zone_fills)]),
            list("footprints", vec![allowed(zone.do_not_allow_footprints)]),
        ],
    ));

    // Multichannel settings.
    let mut placement = vec![sym("placement")];
    placement.push(boolean("enabled", zone.placement_area_enabled));
    let source = |name: &str| list(name, vec![text(&zone.placement_area_source)]);
    match zone.placement_area_source_type {
        PlacementSource::Sheetname => placement.push(source("sheetname")),
        PlacementSource::ComponentClass => placement.push(source("component_class")),
        PlacementSource::GroupPlacement => placement.push(source("group")),
        // These are transitory and should not be saved.
        PlacementSource::DesignBlock => {}
    }
    if let Some(link) = &zone.link_set {
        let opts = &zone.repeat_options;
        let mut l = vec![
            sym("link"),
            text(&link.as_string()),
            boolean("placement", opts.copy_placement),
            boolean("routing", opts.copy_routing),
            boolean("connected_routing", opts.connected_routing_only),
            boolean("other_items", opts.copy_other_items),
            boolean("group_items", opts.group_items),
            boolean("locked_items", opts.include_locked_items),
        ];
        if let Some(anchor) = &opts.anchor {
            l.push(list("anchor", vec![text(&anchor.as_string())]));
        }
        placement.push(Node::List(l));
    }
    items.push(Node::List(placement));

    format_zone_polygon(zone, &mut items);

    format_custom_properties(&zone.custom_properties, &mut items);
    Node::List(items)
}

/// `formatZoneHeader`: what rule areas and other zones share.
fn format_zone_header(zone: &Zone, board: Option<&Board>, items: &mut Vec<Node>) {
    if zone.locked {
        items.push(boolean("locked", true));
    }

    // If a zone exists on multiple layers, format accordingly.
    let mut layers = zone.layer_set();
    if let Some(board) = board {
        layers = LayerSet::from_layers(
            &layers
                .seq()
                .into_iter()
                .filter(|l| board.layers.is_enabled(*l))
                .collect::<Vec<PcbLayerId>>(),
        );
    }
    // Always enumerate every layer for a zone on a copper layer.
    if layers.count() > 1 {
        items.push(format_layers_for(
            layers,
            board,
            zone.is_on_copper_layer(),
            true,
        ));
    } else {
        items.push(format_layer(zone.first_layer(), false));
    }

    if (!zone.is_teardrop_area() || crate::writer::transport_ids())
        && let Some(uuid) = &zone.uuid
    {
        items.push(format_uuid(uuid));
    }

    if !zone.name.is_empty() && !zone.is_teardrop_area() {
        items.push(list("name", vec![text(&zone.name)]));
    }

    // Save the outline aux info.
    let hatch = match zone.border_style {
        ZoneBorderDisplayStyle::DiagonalEdge => "edge",
        ZoneBorderDisplayStyle::DiagonalFull => "full",
        ZoneBorderDisplayStyle::NoHatch | ZoneBorderDisplayStyle::InvisibleBorder => "none",
    };
    items.push(list(
        "hatch",
        vec![sym(hatch), num(zone.border_hatch_pitch)],
    ));
}

/// `formatZonePolygon`: the outline's first polygon, its outline and holes.
fn format_zone_polygon(zone: &Zone, items: &mut Vec<Node>) {
    if zone.num_corners() > 0 {
        for chain in &zone.outline.polys[0] {
            if chain.point_count() == 0 {
                continue;
            }
            items.push(list("polygon", vec![format_poly_pts(chain)]));
        }
    }
}

/// The `fill` list.
fn format_fill(zone: &Zone) -> Node {
    let mut fill = vec![sym("fill")];

    // Default is not filled.
    if zone.is_filled {
        fill.push(sym("yes"));
    }

    // Default is polygon filled.
    match zone.fill_mode() {
        ZoneFillMode::HatchPattern => fill.push(list("mode", vec![sym("hatch")])),
        ZoneFillMode::CopperThieving => fill.push(list("mode", vec![sym("thieving")])),
        ZoneFillMode::Polygons => {}
    }

    if !zone.is_teardrop_area() {
        fill.push(list("thermal_gap", vec![num(zone.thermal_relief_gap)]));
        fill.push(list(
            "thermal_bridge_width",
            vec![num(zone.thermal_relief_spoke_width)],
        ));
    }

    if zone.corner_smoothing != CornerSmoothing::NoSmoothing {
        fill.push(list(
            "smoothing",
            vec![sym(match zone.corner_smoothing {
                CornerSmoothing::Chamfer => "chamfer",
                _ => "fillet",
            })],
        ));
        if zone.corner_radius != 0 {
            fill.push(list("radius", vec![num(zone.corner_radius)]));
        }
    }

    fill.push(list(
        "island_removal_mode",
        vec![Node::Number(
            match zone.island_removal_mode {
                IslandRemovalMode::Always => 0,
                IslandRemovalMode::Never => 1,
                IslandRemovalMode::Area => 2,
            }
            .to_string(),
        )],
    ));

    if zone.island_removal_mode == IslandRemovalMode::Area {
        // `GetMinIslandArea() / IU_PER_MM`, truncated to the integer the formatter takes.
        fill.push(list(
            "island_area_min",
            vec![num(
                (zone.min_island_area as f64 / lf_geom::IU_PER_MM) as i32
            )],
        ));
    }

    if zone.fill_mode() == ZoneFillMode::HatchPattern {
        fill.push(list("hatch_thickness", vec![num(zone.hatch_thickness)]));
        fill.push(list("hatch_gap", vec![num(zone.hatch_gap)]));
        fill.push(list(
            "hatch_orientation",
            vec![double(zone.hatch_orientation.0)],
        ));
        if zone.hatch_smoothing_level > 0 {
            fill.push(list(
                "hatch_smoothing_level",
                vec![Node::Number(zone.hatch_smoothing_level.to_string())],
            ));
            fill.push(list(
                "hatch_smoothing_value",
                vec![double(zone.hatch_smoothing_value)],
            ));
        }
        fill.push(list(
            "hatch_border_algorithm",
            vec![sym(if zone.hatch_border_algorithm != 0 {
                "hatch_thickness"
            } else {
                "min_thickness"
            })],
        ));
        fill.push(list(
            "hatch_min_hole_area",
            vec![double(zone.hatch_hole_min_area)],
        ));
    } else if zone.fill_mode() == ZoneFillMode::CopperThieving {
        let t = &zone.thieving;
        let pattern = match t.pattern {
            ThievingPattern::Squares => "squares",
            ThievingPattern::Hatch => "hatch",
            ThievingPattern::Dots => "dots",
        };
        fill.push(list(
            "thieving",
            vec![
                list("type", vec![sym(pattern)]),
                list("size", vec![num(t.element_size)]),
                list("gap", vec![num(t.gap)]),
                list("width", vec![num(t.line_width)]),
                list("stagger", vec![sym(if t.stagger { "yes" } else { "no" })]),
                list("orientation", vec![double(t.orientation.0)]),
            ],
        ));
    }

    Node::List(fill)
}
