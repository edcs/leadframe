// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseZONE, parseZoneLayerProperty, and parseOutlinePoints through item_tokens.rs; the zone cases of parseBOARD_unchecked and parseFOOTPRINT_unchecked) @ 97647cd
// Deliberate differences: (1) KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". (2) A zone read from a file older than 20250210 that has no `filled_areas_thickness` holds a stroked fill, which KiCad turns into polygons with `InflateWithLinkedHoles`; that and the legacy `fill_segments` (`TransformOvalToPolygon` and a boolean union) need polygon offsetting and booleans that aren't ported, so such a fill keeps its polygons as written and the segments are read and dropped; `read_board_reporting` counts each zone that differs from KiCad's this way. Neither occurs in a file at the current format. (3) A teardrop zone without a UUID gets KiCad's name-based one as its `uuid`, which the writer leaves out as KiCad does; the arena key follows from it. (4) KiCad adds a legacy zone's net to the board; the context records its name and the reader adds it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `zone`: a copper zone, a rule area or a teardrop area, on the board or in a footprint.

use std::collections::BTreeMap;

use lf_board::{
    CornerSmoothing, IslandRemovalMode, Kiid, PcbLayerId, PlacementSource, TeardropType,
    ThievingPattern, Zone, ZoneBorderDisplayStyle, ZoneConnection, ZoneFillMode,
    ZoneLayerProperties,
};
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, mm_to_iu};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{atom, bad, child_list, double, end, int, symbol, symbol_or_number, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_board_item_layers_as_mask, parse_bool,
    parse_custom_property, parse_net, parse_outline_points, parse_uuid, parse_xy,
};
use crate::reader::ReadError;

const S: &str = "zone";

/// `ZONE::GetDefaultHatchPitch`.
fn default_hatch_pitch() -> i32 {
    mm_to_iu(0.5)
}

/// `parseZoneLayerProperty`: a layer and the hatch position on it. A layer that already has
/// properties keeps them, as `std::map::emplace` does.
pub(crate) fn parse_zone_layer_property(
    node: &Node,
    ctx: &ReadContext,
    properties: &mut BTreeMap<PcbLayerId, ZoneLayerProperties>,
) -> Result<(), ReadError> {
    let mut layer = PcbLayerId::UNDEFINED;
    let mut props = ZoneLayerProperties::default();
    for child in node.children() {
        let (head, args) = child_list(child, S)?;
        match head {
            "layer" => layer = parse_board_item_layer(args, ctx, S)?,
            "hatch_position" => {
                let p = parse_xy(args.first(), S)?;
                end(args, 1, S)?;
                props.hatching_offset = Some((p.x, p.y));
            }
            _ => return Err(bad(S, format!("unexpected `{head}`"))),
        }
    }
    properties.entry(layer).or_insert(props);
    Ok(())
}

/// One of `allowed` or `not_allowed`: whether the keepout forbids the thing.
fn not_allowed(args: &[Node]) -> Result<bool, ReadError> {
    match args.first() {
        Some(Node::Symbol(s)) if s == "allowed" => Ok(false),
        Some(Node::Symbol(s)) if s == "not_allowed" => Ok(true),
        _ => Err(bad(S, "expecting allowed or not_allowed")),
    }
}

/// The zone `parseZONE` starts from, before it reads any token.
pub(crate) fn new_zone() -> Zone {
    let mut zone = Zone::default();
    zone.priority = 0;
    // This is the default for board files, and the tokens omitted from the file when they are
    // at their defaults are reset.
    zone.island_removal_mode = IslandRemovalMode::Always;
    zone.pad_connection = ZoneConnection::Thermal;
    zone.set_fill_mode(ZoneFillMode::Polygons);
    zone.corner_smoothing = CornerSmoothing::NoSmoothing;
    zone.corner_radius = 0;
    zone.hatch_smoothing_level = 0;
    zone.locked = false;
    zone
}

/// `parseZONE`. The caller drops a zone with no outline vertices.
pub(crate) fn parse_zone(node: &Node, ctx: &mut ReadContext) -> Result<Zone, ReadError> {
    let mut hatch_style = ZoneBorderDisplayStyle::NoHatch;
    let mut hatch_pitch = default_hatch_pitch();
    let mut legacy_netname = String::new();
    // Each filled_polygon is concatenated per layer.
    let mut fills: BTreeMap<PcbLayerId, ShapePolySet> = BTreeMap::new();
    let mut added_filled_polygons = false;
    // A fill from before 20250210 is drawn with a stroke, unless `filled_areas_thickness` says no.
    let mut is_stroked_fill = ctx.version < 20250210;
    let mut has_fill_segments = false;
    let mut fill_islands: Vec<(PcbLayerId, usize)> = Vec::new();

    let mut zone = new_zone();

    for child in node.children() {
        // Legacy locked.
        if matches!(child, Node::Symbol(s) if s == "locked") {
            zone.locked = true;
            continue;
        }
        let (head, args) = child_list(child, S)?;
        match head {
            "net" => {
                let net = parse_net(args, ctx, S)?;
                zone.set_net(net);
            }
            "net_name" => {
                legacy_netname = symbol_or_number(args.first(), S, "a net name")?;
                end(args, 1, S)?;
            }
            // A zone on only one layer.
            "layer" => {
                let layer = parse_board_item_layer(args, ctx, S)?;
                zone.set_layer(layer);
            }
            // A zone that can live on a set of layers.
            "layers" => {
                let mask = parse_board_item_layers_as_mask(args, S)?;
                zone.set_layer_set(mask);
            }
            "property" => parse_zone_layer_property(child, ctx, &mut zone.layer_properties)?,
            "tstamp" | "uuid" => zone.uuid = parse_uuid(args, S)?,
            "hatch" => {
                hatch_style = match args.first() {
                    Some(Node::Symbol(s)) if s == "none" => ZoneBorderDisplayStyle::NoHatch,
                    Some(Node::Symbol(s)) if s == "edge" => ZoneBorderDisplayStyle::DiagonalEdge,
                    Some(Node::Symbol(s)) if s == "full" => ZoneBorderDisplayStyle::DiagonalFull,
                    _ => return Err(bad(S, "expecting none, edge, or full")),
                };
                hatch_pitch = units(args.get(1), S, "hatch pitch")?;
                end(args, 2, S)?;
            }
            "priority" => {
                zone.priority = int(args.first(), S, "zone priority")? as u32;
                end(args, 1, S)?;
            }
            "connect_pads" => parse_connect_pads(args, &mut zone)?,
            "min_thickness" => {
                zone.min_thickness = units(args.first(), S, "min_thickness")?;
                end(args, 1, S)?;
            }
            "filled_areas_thickness" => {
                // The change was made as a new token, so only `no` matters, not its absence.
                if !parse_bool(args, S)? {
                    is_stroked_fill = false;
                }
            }
            "fill" => parse_fill(args, ctx, &mut zone)?,
            "placement" => parse_placement(args, &mut zone)?,
            "keepout" => {
                // "keepout" now means rule area, but the file token stays the same.
                zone.is_rule_area = true;
                // These two tokens won't appear in older files.
                zone.do_not_allow_pads = false;
                zone.do_not_allow_footprints = false;
                for entry in args {
                    let (name, a) = child_list(entry, S)?;
                    let value = not_allowed(a)?;
                    end(a, 1, S)?;
                    match name {
                        "tracks" => zone.do_not_allow_tracks = value,
                        "vias" => zone.do_not_allow_vias = value,
                        "copperpour" => zone.do_not_allow_zone_fills = value,
                        "pads" => zone.do_not_allow_pads = value,
                        "footprints" => zone.do_not_allow_footprints = value,
                        _ => return Err(bad(S, "expecting tracks, vias or copperpour")),
                    }
                }
            }
            "polygon" => {
                let mut outline = ShapeLineChain::new();
                match args {
                    [pts] if pts.head() == Some("pts") => {
                        for point in pts.children() {
                            parse_outline_points(point, &mut outline, S)?;
                        }
                    }
                    [] => return Err(bad(S, "expecting (")),
                    [first, ..] if first.head() != Some("pts") => {
                        return Err(bad(S, "expecting pts"));
                    }
                    _ => return Err(bad(S, "expecting )")),
                }
                outline.set_closed(true);
                // The first polygon is the main outline. Others are holes inside it.
                if outline.point_count() != 0 {
                    zone.add_polygon(outline);
                }
            }
            "filled_polygon" => {
                parse_filled_polygon(
                    args,
                    ctx,
                    &zone,
                    &mut fills,
                    &mut fill_islands,
                    &mut added_filled_polygons,
                )?;
            }
            // Legacy segment fill: each segment is two points; the fill isn't converted.
            "fill_segments" => {
                for seg in args {
                    let (name, a) = child_list(seg, S)?;
                    if name != "pts" {
                        return Err(bad(S, "expecting pts"));
                    }
                    parse_xy(a.first(), S)?;
                    parse_xy(a.get(1), S)?;
                    end(a, 2, S)?;
                    has_fill_segments = true;
                }
            }
            "name" => {
                zone.name = match args.first().and_then(atom) {
                    Some(s) => s.to_string(),
                    None => return Err(bad(S, "expecting a name")),
                };
                end(args, 1, S)?;
            }
            "attr" => {
                for attr in args {
                    let (name, a) = child_list(attr, S)?;
                    if name != "teardrop" {
                        return Err(bad(S, "expecting teardrop"));
                    }
                    for entry in a {
                        let (key, v) = child_list(entry, S)?;
                        if key != "type" {
                            return Err(bad(S, "expecting type"));
                        }
                        zone.teardrop_type = match v.first() {
                            Some(Node::Symbol(s)) if s == "padvia" => TeardropType::ViaPad,
                            Some(Node::Symbol(s)) if s == "track_end" => TeardropType::TrackEnd,
                            _ => return Err(bad(S, "expecting padvia or track_end")),
                        };
                        end(v, 1, S)?;
                    }
                }
            }
            "locked" => zone.locked = parse_bool(args, S)?,
            "custom_property" => parse_custom_property(args, &mut zone.custom_properties, S)?,
            _ => {
                return Err(bad(
                    S,
                    "expecting net, layer/layers, tstamp, hatch, priority, connect_pads, min_thickness, fill, polygon, filled_polygon, fill_segments, attr, locked, uuid, or name",
                ));
            }
        }
    }

    if zone.num_corners() > 2 {
        if !zone.is_on_copper_layer() {
            zone.set_unconnected();
        }
        // Set the hatch here, after the outline corners are read.
        zone.set_border_display_style(hatch_style, hatch_pitch);
    }

    if added_filled_polygons {
        // KiCad grows a stroked fill by half the stroke width (see the header).
        if is_stroked_fill && !zone.is_rule_area && zone.min_thickness > 0 {
            crate::reader::note_drop(crate::reader::DROP_LEGACY_STROKED_FILL);
        }
        for (layer, polys) in fills {
            zone.set_filled_polys_list(layer, polys);
        }
        for (layer, idx) in fill_islands {
            zone.set_is_island(layer, idx);
        }
    } else if has_fill_segments {
        // KiCad turns the segments into the fill when the zone has no fill polygons.
        crate::reader::note_drop(crate::reader::DROP_FILL_SEGMENTS);
    }

    // Ensure keepout and non copper zones do not have a net (which has no sense for them).
    let zone_has_net = zone.is_on_copper_layer() && !zone.is_rule_area;
    if !zone_has_net {
        zone.set_unconnected();
    }

    // In legacy files, ensure the zone net name is valid and matches the net code.
    if !legacy_netname.is_empty() && zone.net.as_deref().unwrap_or("") != legacy_netname {
        ctx.net_refs.push(legacy_netname.clone());
        zone.set_net(Some(legacy_netname));
    }

    if zone.is_teardrop_area() && ctx.version < 20230517 {
        ctx.legacy_teardrops = true;
    }

    // The writer omits teardrop UUIDs so refills don't churn the file, and a random one per
    // load would make every DRC report differ.
    if zone.is_teardrop_area() && zone.uuid.is_none() {
        let mut uuid = Kiid::from_name(&teardrop_uuid_name(&zone));
        while !ctx.teardrop_uuids.insert(uuid) {
            uuid.increment();
        }
        zone.uuid = Some(uuid);
    }

    Ok(zone)
}

/// What `parseZONE` hashes into a teardrop zone's UUID: `teardrop:`, the first layer's name,
/// then `;x,y` for every vertex of every outline and hole.
pub(crate) fn teardrop_uuid_name(zone: &Zone) -> String {
    let mut key = format!("teardrop:{}", zone.first_layer().name());
    for chain in zone.outline.polys.iter().flatten() {
        for p in &chain.points {
            key.push_str(&format!(";{},{}", p.x, p.y));
        }
    }
    key
}

/// The `connect_pads` list: the connection and the clearance.
fn parse_connect_pads(args: &[Node], zone: &mut Zone) -> Result<(), ReadError> {
    for arg in args {
        match arg {
            Node::Symbol(s) if s == "yes" => zone.pad_connection = ZoneConnection::Full,
            Node::Symbol(s) if s == "no" => zone.pad_connection = ZoneConnection::None,
            Node::Symbol(s) if s == "thru_hole_only" => {
                zone.pad_connection = ZoneConnection::ThtThermal;
            }
            Node::List(_) => {
                let (head, a) = child_list(arg, S)?;
                if head != "clearance" {
                    return Err(bad(S, "expecting yes, no, or clearance"));
                }
                zone.zone_clearance = units(a.first(), S, "zone clearance")?;
                end(a, 1, S)?;
            }
            _ => return Err(bad(S, "expecting yes, no, or clearance")),
        }
    }
    Ok(())
}

/// The `fill` list.
fn parse_fill(args: &[Node], ctx: &ReadContext, zone: &mut Zone) -> Result<(), ReadError> {
    let version = ctx.version;
    for arg in args {
        if matches!(arg, Node::Symbol(s) if s == "yes") {
            zone.is_filled = true;
            continue;
        }
        let (head, a) = child_list(arg, S)?;
        match head {
            "mode" => {
                let mode = match a.first() {
                    Some(Node::Symbol(s)) if s == "hatch" => ZoneFillMode::HatchPattern,
                    Some(Node::Symbol(s)) if s == "thieving" => {
                        if version < 20260513 {
                            return Err(bad(
                                S,
                                "expecting segment, hatch or polygon (thieving requires file version >= 20260513)",
                            ));
                        }
                        ZoneFillMode::CopperThieving
                    }
                    // `segment` is deprecated and converts to polygons.
                    Some(Node::Symbol(s)) if s == "segment" || s == "polygon" => {
                        ZoneFillMode::Polygons
                    }
                    _ => return Err(bad(S, "expecting segment, hatch, polygon or thieving")),
                };
                zone.set_fill_mode(mode);
                end(a, 1, S)?;
            }
            "hatch_thickness" => {
                zone.hatch_thickness = units(a.first(), S, "hatch_thickness")?;
                end(a, 1, S)?;
            }
            "hatch_gap" => {
                zone.hatch_gap = units(a.first(), S, "hatch_gap")?;
                end(a, 1, S)?;
            }
            "hatch_orientation" => {
                zone.hatch_orientation = EdaAngle(double(a.first(), S, "hatch_orientation")?);
                end(a, 1, S)?;
            }
            "hatch_smoothing_level" => {
                zone.hatch_smoothing_level = double(a.first(), S, "hatch_smoothing_level")? as i32;
                end(a, 1, S)?;
            }
            "hatch_smoothing_value" => {
                zone.hatch_smoothing_value = double(a.first(), S, "hatch_smoothing_value")?;
                end(a, 1, S)?;
            }
            "hatch_border_algorithm" => {
                zone.hatch_border_algorithm = match a.first() {
                    Some(Node::Symbol(s)) if s == "hatch_thickness" => 1,
                    Some(Node::Symbol(s)) if s == "min_thickness" => 0,
                    _ => return Err(bad(S, "expecting hatch_thickness or min_thickness")),
                };
                end(a, 1, S)?;
            }
            "hatch_min_hole_area" => {
                zone.hatch_hole_min_area = double(a.first(), S, "hatch_min_hole_area")?;
                end(a, 1, S)?;
            }
            "thieving" => {
                if version < 20260513 {
                    return Err(bad(S, "thieving requires file version >= 20260513"));
                }
                parse_thieving(a, zone)?;
            }
            "arc_segments" => {
                int(a.first(), S, "arc segment count")?;
                end(a, 1, S)?;
            }
            "thermal_gap" => {
                zone.thermal_relief_gap = units(a.first(), S, "thermal_gap")?;
                end(a, 1, S)?;
            }
            "thermal_bridge_width" => {
                zone.thermal_relief_spoke_width = units(a.first(), S, "thermal_bridge_width")?;
                end(a, 1, S)?;
            }
            "smoothing" => {
                let smoothing = match a.first() {
                    Some(Node::Symbol(s)) if s == "none" => CornerSmoothing::NoSmoothing,
                    Some(Node::Symbol(s)) if s == "chamfer" => CornerSmoothing::Chamfer,
                    Some(Node::Symbol(s)) if s == "fillet" => CornerSmoothing::Fillet,
                    _ => return Err(bad(S, "expecting none, chamfer, or fillet")),
                };
                // Smoothing has meaning only for filled zones.
                if smoothing == CornerSmoothing::NoSmoothing || !zone.is_rule_area {
                    zone.corner_smoothing = smoothing;
                }
                end(a, 1, S)?;
            }
            "radius" => {
                let radius = units(a.first(), S, "corner radius")?;
                if !zone.is_rule_area {
                    zone.corner_radius = radius;
                }
                end(a, 1, S)?;
            }
            "island_removal_mode" => {
                let mode = int(a.first(), S, "island_removal_mode")?;
                zone.island_removal_mode = match mode {
                    0 => IslandRemovalMode::Always,
                    1 => IslandRemovalMode::Never,
                    2 => IslandRemovalMode::Area,
                    _ => zone.island_removal_mode,
                };
                end(a, 1, S)?;
            }
            "island_area_min" => {
                let area = units(a.first(), S, "island_area_min")?;
                zone.min_island_area = (f64::from(area) * lf_geom::IU_PER_MM) as i64;
                end(a, 1, S)?;
            }
            _ => {
                return Err(bad(
                    S,
                    "expecting mode, arc_segments, thermal_gap, thermal_bridge_width, hatch_thickness, hatch_gap, hatch_orientation, hatch_smoothing_level, hatch_smoothing_value, hatch_border_algorithm, hatch_min_hole_area, thieving, smoothing, radius, island_removal_mode, or island_area_min",
                ));
            }
        }
    }
    Ok(())
}

/// The `thieving` list of a fill. A non-positive length keeps the zone's setting.
fn parse_thieving(args: &[Node], zone: &mut Zone) -> Result<(), ReadError> {
    let mut thieving = zone.thieving;
    for arg in args {
        let (head, a) = child_list(arg, S)?;
        match head {
            "type" => {
                thieving.pattern = match a.first() {
                    Some(Node::Symbol(s)) if s == "dots" => ThievingPattern::Dots,
                    Some(Node::Symbol(s)) if s == "squares" => ThievingPattern::Squares,
                    Some(Node::Symbol(s)) if s == "hatch" => ThievingPattern::Hatch,
                    _ => return Err(bad(S, "expecting dots, squares or hatch")),
                };
                end(a, 1, S)?;
            }
            "size" | "gap" | "width" => {
                let value = units(a.first(), S, head)?;
                end(a, 1, S)?;
                if value > 0 {
                    match head {
                        "size" => thieving.element_size = value,
                        "gap" => thieving.gap = value,
                        _ => thieving.line_width = value,
                    }
                }
            }
            "stagger" => thieving.stagger = parse_bool(a, S)?,
            "orientation" => {
                thieving.orientation = EdaAngle(double(a.first(), S, "orientation")?);
                end(a, 1, S)?;
            }
            _ => {
                return Err(bad(
                    S,
                    "expecting type, size, gap, width, stagger or orientation",
                ));
            }
        }
    }
    zone.thieving = thieving;
    Ok(())
}

/// The `placement` list: the multichannel rule area settings. It makes the zone a rule area.
fn parse_placement(args: &[Node], zone: &mut Zone) -> Result<(), ReadError> {
    zone.is_rule_area = true;
    for arg in args {
        let (head, a) = child_list(arg, S)?;
        match head {
            "sheetname" | "component_class" | "group" => {
                zone.placement_area_source_type = match head {
                    "sheetname" => PlacementSource::Sheetname,
                    "component_class" => PlacementSource::ComponentClass,
                    _ => PlacementSource::GroupPlacement,
                };
                zone.placement_area_source = symbol(a.first(), S, "a placement source")?;
                end(a, 1, S)?;
            }
            "enabled" => {
                zone.placement_area_enabled = match a.first() {
                    Some(Node::Symbol(s)) if s == "yes" => true,
                    Some(Node::Symbol(s)) if s == "no" => false,
                    _ => return Err(bad(S, "expecting yes or no")),
                };
                end(a, 1, S)?;
            }
            "link" => {
                let mut opts = lf_board::RepeatLayoutOptions::default();
                zone.link_set = lf_board::Kiid::parse(&symbol(a.first(), S, "a link set")?)
                    .filter(|k| !k.is_nil());
                for option in a.iter().skip(1) {
                    let (name, v) = child_list(option, S)?;
                    match name {
                        "placement" => opts.copy_placement = parse_bool(v, S)?,
                        "routing" => opts.copy_routing = parse_bool(v, S)?,
                        "connected_routing" => opts.connected_routing_only = parse_bool(v, S)?,
                        "other_items" => opts.copy_other_items = parse_bool(v, S)?,
                        "group_items" => opts.group_items = parse_bool(v, S)?,
                        "locked_items" => opts.include_locked_items = parse_bool(v, S)?,
                        "anchor" => {
                            opts.anchor =
                                lf_board::Kiid::parse(&symbol(v.first(), S, "an anchor")?)
                                    .filter(|k| !k.is_nil());
                            end(v, 1, S)?;
                        }
                        _ => {
                            return Err(bad(
                                S,
                                "expecting placement, routing, connected_routing, other_items, group_items, locked_items or anchor",
                            ));
                        }
                    }
                }
                zone.repeat_options = opts;
            }
            _ => {
                return Err(bad(
                    S,
                    "expecting enabled, sheetname, component_class, group or link",
                ));
            }
        }
    }
    Ok(())
}

/// One `filled_polygon`: its layer (the zone's first layer in a legacy single-layer zone),
/// an optional island flag, and its points.
fn parse_filled_polygon(
    args: &[Node],
    ctx: &ReadContext,
    zone: &Zone,
    fills: &mut BTreeMap<PcbLayerId, ShapePolySet>,
    islands: &mut Vec<(PcbLayerId, usize)>,
    added: &mut bool,
) -> Result<(), ReadError> {
    let mut rest = args;
    let layer = match rest.first() {
        Some(first) if first.head() == Some("layer") => {
            rest = &rest[1..];
            parse_board_item_layer(first.children(), ctx, S)?
        }
        // For legacy, single-layer zones.
        _ => zone.first_layer(),
    };
    let mut island = false;
    if let Some(first) = rest.first()
        && first.head() == Some("island")
    {
        island = maybe_absent_bool(first, true, S)?;
        rest = &rest[1..];
    }
    let pts = match rest {
        [pts] if pts.head() == Some("pts") => pts,
        [first, ..] if first.head() != Some("pts") => return Err(bad(S, "expecting pts")),
        [] => return Err(bad(S, "expecting (")),
        _ => return Err(bad(S, "expecting )")),
    };
    let poly = fills.entry(layer).or_default();
    let idx = poly.outline_count();
    let mut chain = ShapeLineChain::new();
    for point in pts.children() {
        parse_outline_points(point, &mut chain, S)?;
    }
    // `NewOutline` gives a closed chain; a last point that repeats the first is merged.
    chain.set_closed(true);
    poly.add_outline(chain);
    if island {
        islands.push((layer, idx));
    }
    *added = true;
    Ok(())
}
