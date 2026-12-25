// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatHeader, formatGeneral, formatBoardLayers, formatSetup, formatDrillSymbolProfile, formatProperties, formatVariants, format( const ZONE_LAYER_PROPERTIES& ), the net chains block of format( const BOARD* )), common/page_info.cpp (PAGE_INFO::Format), common/title_block.cpp (TITLE_BLOCK::Format), common/io/kicad/kicad_io_utils.cpp (FormatBool) @ 717864d
// Deliberate differences: KiCad prints each section to the output formatter; these functions build the section's node and the board writer prettifies the whole tree. A net's terminal pad counts as present when the net holds the pad's UUID, because pads aren't looked up while the nets are typed apart from the items. Text for a replica (`write_board_transport`) carries a legacy board's own net classes as `(net_class ...)` sections, which a save leaves to the project file, and the board's maximum error as the legacy `(max_error ...)` setup token when it isn't the default.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writers for the board-level sections.

use lf_board::{
    Board, DrillMarkMode, DrillSymbolProfile, LayerType, NetInfo, NetSettings, PcbLayerId,
};
use lf_geom::{format_double, format_iu};
use lf_sexpr::Node;

use super::plot_params::format_plot_params;
use super::stackup::format_board_stackup;
use super::value_string::value_string_compare;
use crate::writer::Section;

pub(super) fn sym(s: &str) -> Node {
    Node::Symbol(s.to_string())
}

pub(super) fn text(s: &str) -> Node {
    Node::Str(s.to_string())
}

pub(super) fn num(iu: i32) -> Node {
    Node::Number(format_iu(iu))
}

pub(super) fn list(head: &str, mut rest: Vec<Node>) -> Node {
    rest.insert(0, sym(head));
    Node::List(rest)
}

/// `KICAD_FORMAT::FormatBool`.
pub(super) fn boolean(key: &str, value: bool) -> Node {
    list(key, vec![sym(if value { "yes" } else { "no" })])
}

/// `formatHeader` for the sections that come before the items, each with the container it
/// belongs to: general, paper and title block (`formatGeneral`), layers, setup, properties
/// and variants.
pub(crate) fn format_header(board: &Board) -> Vec<(Section, Node)> {
    let mut out = vec![
        (Section::General, format_general(board)),
        (Section::Paper, format_paper(board)),
    ];
    if let Some(tb) = format_title_block(board) {
        out.push((Section::TitleBlock, tb));
    }
    out.push((Section::Layers, format_board_layers(board)));
    out.push((Section::Setup, format_setup(board)));
    for (name, value) in &board.properties {
        out.push((
            Section::Properties,
            list("property", vec![text(name), text(value)]),
        ));
    }
    if let Some(v) = format_variants(board) {
        out.push((Section::Variants, v));
    }
    out
}

/// `formatGeneral`, the `(general ...)` part.
fn format_general(board: &Board) -> Node {
    list(
        "general",
        vec![
            list(
                "thickness",
                vec![num(board.design_settings.board_thickness)],
            ),
            boolean("legacy_teardrops", board.legacy_teardrops),
        ],
    )
}

/// `PAGE_INFO::Format`.
fn format_paper(board: &Board) -> Node {
    let page = &board.page;
    let mut items = vec![text(page.page_type().name())];
    // The page dimensions are only required for user defined page sizes.
    if page.is_custom() {
        items.push(Node::Number(format_double(
            page.width_mils() * 25.4 / 1000.0,
        )));
        items.push(Node::Number(format_double(
            page.height_mils() * 25.4 / 1000.0,
        )));
    }
    if !page.is_custom() && page.is_portrait() {
        items.push(sym("portrait"));
    }
    list("paper", items)
}

/// `TITLE_BLOCK::Format`: nothing when every text is empty.
fn format_title_block(board: &Board) -> Option<Node> {
    let tb = &board.title_block;
    if tb.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for (key, value) in [
        ("title", &tb.title),
        ("date", &tb.date),
        ("rev", &tb.revision),
        ("company", &tb.company),
    ] {
        if !value.is_empty() {
            items.push(list(key, vec![text(value)]));
        }
    }
    for (i, comment) in tb.comments.iter().enumerate() {
        if !comment.is_empty() {
            items.push(list(
                "comment",
                vec![Node::Number((i + 1).to_string()), text(comment)],
            ));
        }
    }
    Some(list("title_block", items))
}

/// `formatBoardLayers`.
pub(crate) fn format_board_layers(board: &Board) -> Node {
    let layers = &board.layers;
    let mut items = vec![sym("layers")];

    // Save only the used copper layers from front to back.
    for id in layers.cu_stack() {
        let mut entry = vec![
            Node::Number(id.0.to_string()),
            text(&id.name()),
            sym(layers.layer_type(id).show()),
        ];
        let name = layers.layer_name(id);
        if id.name() != name {
            entry.push(text(&name));
        }
        items.push(Node::List(entry));
    }

    // Save used non-copper layers in the order they are defined.
    for id in layers.tech_and_user_order() {
        // User layers (layer id >= User_1) have a qualifier; the default is "user", but
        // layers off the board's front or back say so.
        let mut print_type = false;
        if id >= PcbLayerId::USER_1 {
            if id.is_copper() {
                print_type = true;
            }
            if matches!(layers.layer_type(id), LayerType::Front | LayerType::Back) {
                print_type = true;
            }
        }
        let mut entry = vec![
            Node::Number(id.0.to_string()),
            text(&id.name()),
            sym(if print_type {
                layers.layer_type(id).show()
            } else {
                "user"
            }),
        ];
        let name = layers.layer_name(id);
        if name != id.name() {
            entry.push(text(&name));
        }
        items.push(Node::List(entry));
    }
    Node::List(items)
}

/// `formatSetup`.
fn format_setup(board: &Board) -> Node {
    let bds = &board.design_settings;
    let mut items = vec![sym("setup")];

    // The stackup comes first, when the board has one.
    if bds.has_stackup
        && let Some(stackup) = format_board_stackup(&bds.stackup)
    {
        items.push(stackup);
    }

    items.push(list(
        "pad_to_mask_clearance",
        vec![num(bds.solder_mask_expansion)],
    ));
    if bds.solder_mask_min_width != 0 {
        items.push(list(
            "solder_mask_min_width",
            vec![num(bds.solder_mask_min_width)],
        ));
    }
    if bds.solder_paste_margin != 0 {
        items.push(list(
            "pad_to_paste_clearance",
            vec![num(bds.solder_paste_margin)],
        ));
    }
    if bds.solder_paste_margin_ratio != 0.0 {
        items.push(list(
            "pad_to_paste_clearance_ratio",
            vec![Node::Number(format_double(bds.solder_paste_margin_ratio))],
        ));
    }
    items.push(boolean(
        "allow_soldermask_bridges_in_footprints",
        bds.allow_soldermask_bridges_in_fps,
    ));
    items.push(list(
        "tenting",
        vec![
            boolean("front", bds.tent_vias_front),
            boolean("back", bds.tent_vias_back),
        ],
    ));
    items.push(list(
        "covering",
        vec![
            boolean("front", bds.cover_vias_front),
            boolean("back", bds.cover_vias_back),
        ],
    ));
    items.push(list(
        "plugging",
        vec![
            boolean("front", bds.plug_vias_front),
            boolean("back", bds.plug_vias_back),
        ],
    ));
    items.push(boolean("capping", bds.cap_vias));
    items.push(boolean("filling", bds.fill_vias));

    if !bds.zone_layer_properties.is_empty() {
        let mut zone_defaults = vec![sym("zone_defaults")];
        for (layer, props) in &bds.zone_layer_properties {
            // Do not store the layer properties if no value is actually set.
            if let Some((x, y)) = props.hatching_offset {
                zone_defaults.push(list(
                    "property",
                    vec![
                        list("layer", vec![text(&layer.name())]),
                        list("hatch_position", vec![list("xy", vec![num(x), num(y)])]),
                    ],
                ));
            }
        }
        items.push(Node::List(zone_defaults));
    }

    if bds.aux_origin != (0, 0) {
        items.push(list(
            "aux_axis_origin",
            vec![num(bds.aux_origin.0), num(bds.aux_origin.1)],
        ));
    }
    if bds.grid_origin != (0, 0) {
        items.push(list(
            "grid_origin",
            vec![num(bds.grid_origin.0), num(bds.grid_origin.1)],
        ));
    }

    if let Some(profile) = format_drill_symbol_profile(&bds.drill_symbol_profile) {
        items.push(profile);
    }

    // A replica draws shapes at the board's maximum error, which a file leaves to the project.
    if crate::writer::replica_text()
        && bds.legacy.max_error != lf_board::LegacyDesignSettings::default().max_error
    {
        items.push(list("max_error", vec![num(bds.legacy.max_error)]));
    }

    items.push(format_plot_params(&bds.plot_params));
    Node::List(items)
}

/// `formatDrillSymbolProfile`: nothing for a profile nobody has configured.
fn format_drill_symbol_profile(profile: &DrillSymbolProfile) -> Option<Node> {
    if *profile == DrillSymbolProfile::default() {
        return None;
    }
    let mut items = vec![sym("drill_symbol_profile")];
    if !profile.name.is_empty() {
        items.push(list("name", vec![text(&profile.name)]));
    }
    items.push(list(
        "group_by",
        profile.group_by.iter().map(|k| sym(k.token())).collect(),
    ));
    items.push(list(
        "default_marks",
        vec![sym(profile.mark_policy.token())],
    ));
    items.push(list("size", vec![num(profile.symbol_size)]));
    items.push(list("width", vec![num(profile.symbol_width)]));
    items.push(boolean("freeze_assignments", profile.freeze_assignments));
    if profile.plated_tolerance.is_some()
        || profile.non_plated_tolerance.is_some()
        || !profile.tolerance_overrides.is_empty()
    {
        let mut tolerance = vec![sym("tolerance")];
        for (token, tol) in [
            ("plated", profile.plated_tolerance),
            ("non_plated", profile.non_plated_tolerance),
        ] {
            if let Some(tol) = tol {
                tolerance.push(list(token, vec![num(tol.plus), num(tol.minus)]));
            }
        }
        for (&(not_plated, diameter), tol) in &profile.tolerance_overrides {
            let class = if not_plated { "non_plated" } else { "plated" };
            tolerance.push(list(
                "drill",
                vec![sym(class), num(diameter), num(tol.plus), num(tol.minus)],
            ));
        }
        items.push(Node::List(tolerance));
    }
    for (key, assignment) in &profile.assignments {
        let mut mark = vec![sym(assignment.mark_mode.token())];
        match assignment.mark_mode {
            DrillMarkMode::Shape => mark.push(Node::Number(assignment.shape_index.to_string())),
            DrillMarkMode::Letter => mark.push(text(&assignment.letter)),
            DrillMarkMode::SizeText => {}
        }
        let mut entry = vec![
            sym("assignment"),
            list("key", vec![text(key)]),
            list("mark", mark),
        ];
        if !assignment.description.is_empty() {
            entry.push(list("descr", vec![text(&assignment.description)]));
        }
        items.push(Node::List(entry));
    }
    Some(Node::List(items))
}

/// `formatVariants`.
fn format_variants(board: &Board) -> Option<Node> {
    if board.variants.is_empty() {
        return None;
    }
    let mut items = vec![sym("variants")];
    for v in &board.variants {
        let mut entry = vec![sym("variant"), list("name", vec![text(&v.name)])];
        if !v.description.is_empty() {
            entry.push(list("description", vec![text(&v.description)]));
        }
        items.push(Node::List(entry));
    }
    Some(Node::List(items))
}

/// Text for transport only: the board's own net classes, which only a legacy file carries,
/// as the legacy `(net_class ...)` sections that the reader reads at any version. A save leaves
/// them to the project file, so a reader of the saved text would lose them, and with them the
/// drill a via without its own takes from its net's class. Nothing when the board has the
/// default settings.
pub(crate) fn format_transport_net_classes(board: &Board) -> Vec<Node> {
    let settings = &board.design_settings.net_settings;
    if *settings == NetSettings::default() {
        return Vec::new();
    }
    // A board whose file gave no `Default` section keeps the built-in default class, which
    // reading no section gives back.
    let default = NetSettings::default().default_netclass;
    let classes = std::iter::once(&settings.default_netclass)
        .filter(|c| **c != default)
        .chain(&settings.netclasses);
    classes
        .map(|class| {
            // Only `net_class` sections fill a board's classes, so they hold only the fields
            // that section has, which are all this writes.
            debug_assert!(
                class.priority.is_none()
                    && class.diff_pair_via_gap.is_none()
                    && class.wire_width.is_none()
                    && class.bus_width.is_none()
                    && class.tuning_profile.is_empty(),
                "net class {} has values a `net_class` section can't hold",
                class.name
            );
            let mut items = vec![
                sym("net_class"),
                text(&class.name),
                text(&class.description),
            ];
            let values = [
                ("clearance", class.clearance),
                ("trace_width", class.track_width),
                ("via_dia", class.via_diameter),
                ("via_drill", class.via_drill),
                ("uvia_dia", class.microvia_diameter),
                ("uvia_drill", class.microvia_drill),
                ("diff_pair_width", class.diff_pair_width),
                ("diff_pair_gap", class.diff_pair_gap),
            ];
            for (name, value) in values {
                if let Some(v) = value {
                    items.push(list(name, vec![num(v)]));
                }
            }
            for (net, of) in &settings.netclass_patterns {
                if *of == class.name {
                    items.push(list("add_net", vec![text(net)]));
                }
            }
            Node::List(items)
        })
        .collect()
}

/// The `(net_chains ...)` block at the end of `format( const BOARD* )`: nets grouped by chain
/// name, the chains in `ValueStringCompare` order. `None` when nothing is worth saving.
pub(crate) fn format_net_chains(board: &Board) -> Option<Node> {
    struct Chain<'a> {
        name: String,
        nets: Vec<&'a NetInfo>,
        pads: [Option<lf_board::Kiid>; 2],
    }
    let mut chains: Vec<Chain> = Vec::new();

    // `aBoard->GetNetInfo()` iterates `m_netNames`, a map ordered by net name.
    let mut by_name: Vec<&NetInfo> = board.nets.iter().collect();
    by_name.sort_by(|a, b| a.name.cmp(&b.name));
    for net in by_name {
        // `GetTerminalPad( i )` is null unless the pads were set in this session.
        let has_pad = net.terminal_pads_set && net.terminal_pads.iter().any(Option::is_some);
        if net.net_chain.is_empty() && !has_pad {
            continue; // nothing to aggregate
        }
        let mut name = net.net_chain.clone();
        if name.is_empty() && has_pad {
            name = net.name.clone(); // synthetic name for unnamed terminal association
        }
        let slot = match chains.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                chains.push(Chain {
                    name,
                    nets: Vec::new(),
                    pads: [None, None],
                });
                chains.len() - 1
            }
        };
        let chain = &mut chains[slot];
        chain.nets.push(net);
        for i in 0..2 {
            if net.terminal_pads_set && net.terminal_pads[i].is_some() && chain.pads[i].is_none() {
                chain.pads[i] = net.terminal_pads[i];
            }
        }
    }
    // `std::map` with the `ValueStringCompare` comparator.
    chains.sort_by(|a, b| value_string_compare(&a.name, &b.name));

    // Persist if: multi-net OR terminal pads OR explicit (non-empty) chain name.
    let keep = |c: &Chain| {
        c.nets.len() > 1 || c.pads[0].is_some() || c.pads[1].is_some() || !c.name.is_empty()
    };
    if !chains.iter().any(keep) {
        return None;
    }
    let mut items = vec![sym("net_chains")];
    for chain in chains.iter().filter(|c| keep(c)) {
        let mut entry = vec![sym("net_chain"), list("name", vec![text(&chain.name)])];
        let mut members = vec![sym("members")];
        for n in &chain.nets {
            members.push(list("net", vec![text(&n.name)]));
        }
        entry.push(Node::List(members));
        for pad in chain.pads.iter().flatten() {
            entry.push(list("terminal_pad", vec![text(&pad.as_string())]));
        }
        items.push(Node::List(entry));
    }
    Some(Node::List(items))
}
