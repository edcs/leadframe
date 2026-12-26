// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseGeneralSection, parsePAGE_INFO, parseTITLE_BLOCK, parseLayer, parseLayers, parseBoardProperty, parseVariants, parseSetup (with parseBoardStackup and the plot parameter parser in their own files), parseDrillSymbolProfile, parseZoneDefaults, parseZoneLayerProperty, parseDefaults, parseDefaultTextDims, parseNETINFO_ITEM, parseNET_CHAINS_SECTION, parseNETCLASS, parseFrontBackOptBool, parseBoardUnits), common/string_utils.cpp (ConvertToNewOverbarNotation), common/page_info.cpp (PAGE_INFO::SetType) @ 717864d
// Deliberate differences: (1) KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". Where the lexer would have accepted a token the tree reader reaches as a different node kind (a bare number where a symbol is needed), it errors the same way. (2) The `(stackup ...)` and `(pcbplotparams ...)` sub-nodes of `setup` are parsed in `stackup.rs` and `plot_params.rs`; parseSetup acts on the legacy `viasonmask` value they report. (3) A net named only by a `net_chains` member is added to the board's net list when no net has that name yet, because nets are registered by the items that use them and items aren't typed yet. KiCad would drop such a member. (4) A terminal pad is kept by UUID without looking up the pad. (5) The undefined-layer (Rescue) handling and the legacy visible-layers set at the end of parseLayers are left out; neither is written. (6) `setup` values that only feed the project file are kept in `LegacyDesignSettings` and `NetSettings`, as parsed.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Parsers for the board-level sections: everything `parseBOARD_unchecked` handles that isn't
//! an item.

use lf_board::{
    Board, DrillGroupKey, DrillMarkMode, DrillMarkPolicy, DrillSymbolAssignment, DrillTolerance,
    LayerDef, LayerTable, LayerType, NetClass, PageInfo, PageSizeType, PcbLayerId, Variant,
    ZoneLayerProperties,
};
use lf_geom::ki_round;
use lf_sexpr::Node;

use super::ReadContext;
use crate::reader::ReadError;

/// `INT_LIMIT`: the largest length a board value may take.
const INT_LIMIT: f64 = (i32::MAX - 10) as f64;

pub(crate) fn bad(section: &str, why: impl Into<String>) -> ReadError {
    ReadError::BadSection {
        section: section.to_string(),
        message: why.into(),
    }
}

/// The text of a symbol, quoted string or number: what `NeedSYMBOLorNUMBER` and `NextTok` +
/// `FromUTF8` read.
pub(crate) fn atom(node: &Node) -> Option<&str> {
    match node {
        Node::Symbol(s) | Node::Str(s) | Node::Number(s) => Some(s),
        Node::List(_) => None,
    }
}

/// `NeedSYMBOL`: a symbol or a quoted string, not a number.
pub(crate) fn symbol(node: Option<&Node>, section: &str, what: &str) -> Result<String, ReadError> {
    match node {
        Some(Node::Symbol(s) | Node::Str(s)) => Ok(s.clone()),
        _ => Err(bad(section, format!("expecting {what} as a symbol"))),
    }
}

/// `NeedSYMBOLorNUMBER`.
pub(crate) fn symbol_or_number(
    node: Option<&Node>,
    section: &str,
    what: &str,
) -> Result<String, ReadError> {
    match node.and_then(atom) {
        Some(s) => Ok(s.to_string()),
        None => Err(bad(section, format!("expecting {what}"))),
    }
}

/// `parseDouble( aExpected )`: a number. `DSNLEXER::parseDouble` reads it with
/// `fast_float::from_chars`, which reports a value too large for a double, or one whose
/// nonzero digits round to zero, as out of range, and KiCad refuses the file.
pub(crate) fn double(node: Option<&Node>, section: &str, what: &str) -> Result<f64, ReadError> {
    match node {
        Some(Node::Number(n)) => {
            let v = n
                .parse::<f64>()
                .map_err(|_| bad(section, format!("`{n}` is not a number for {what}")))?;
            let mantissa = n.split(['e', 'E']).next().unwrap_or("");
            let underflow = v == 0.0 && mantissa.bytes().any(|b| (b'1'..=b'9').contains(&b));
            if !v.is_finite() || underflow {
                return Err(bad(
                    section,
                    format!("invalid floating point number `{n}` for {what}"),
                ));
            }
            Ok(v)
        }
        _ => Err(bad(section, format!("expecting a number for {what}"))),
    }
}

/// `parseBoardUnits( aExpected )`: millimetres to internal units, clamped and rounded.
pub(crate) fn units(node: Option<&Node>, section: &str, what: &str) -> Result<i32, ReadError> {
    let v = double(node, section, what)? * lf_geom::IU_PER_MM;
    Ok(ki_round(v.clamp(-INT_LIMIT, INT_LIMIT)))
}

/// `parseInt( aExpected )`: a number read with `strtol`.
pub(crate) fn int(node: Option<&Node>, section: &str, what: &str) -> Result<i32, ReadError> {
    match node {
        Some(Node::Number(n)) => Ok(strtol(n, 10) as i32),
        _ => Err(bad(section, format!("expecting a number for {what}"))),
    }
}

/// `strtol( text, nullptr, base )`: the leading integer, 0 when there is none.
pub(crate) fn strtol(text: &str, base: u32) -> i64 {
    let t = text.trim_start();
    let (neg, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let t = if base == 16 {
        t.strip_prefix("0x")
            .or_else(|| t.strip_prefix("0X"))
            .unwrap_or(t)
    } else {
        t
    };
    let digits: String = t.chars().take_while(|c| c.is_digit(base)).collect();
    let v = i64::from_str_radix(&digits, base).unwrap_or(0);
    if neg { -v } else { v }
}

/// `parseBool`: `yes` or `no`.
fn boolean(node: Option<&Node>, section: &str) -> Result<bool, ReadError> {
    match node {
        Some(Node::Symbol(s)) if s == "yes" => Ok(true),
        Some(Node::Symbol(s)) if s == "no" => Ok(false),
        _ => Err(bad(section, "expecting yes or no")),
    }
}

/// `NeedRIGHT`: the list has nothing after the values read.
pub(crate) fn end(args: &[Node], used: usize, section: &str) -> Result<(), ReadError> {
    if args.len() > used {
        Err(bad(section, "expecting )"))
    } else {
        Ok(())
    }
}

/// A child that has to be a list with a head: `if( token != T_LEFT ) Expecting( T_LEFT )`.
pub(crate) fn child_list<'a>(
    child: &'a Node,
    section: &str,
) -> Result<(&'a str, &'a [Node]), ReadError> {
    match child.head() {
        Some(head) => Ok((head, child.children())),
        None => Err(bad(section, "expecting (")),
    }
}

/// `parseGeneralSection`.
pub(crate) fn parse_general(node: &Node, board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "general";
    for child in node.children() {
        let (head, args) = child_list(child, S)?;
        match head {
            "thickness" => {
                board.design_settings.board_thickness = units(args.first(), S, "thickness")?;
                end(args, 1, S)?;
            }
            "legacy_teardrops" => {
                // `parseMaybeAbsentBool( true )`: `(legacy_teardrops)` or `(legacy_teardrops yes)`.
                board.legacy_teardrops = match args {
                    [] => true,
                    [Node::Symbol(s)] if s == "yes" || s == "true" => true,
                    [Node::Symbol(s)] if s == "no" || s == "false" => false,
                    _ => return Err(bad(S, "expecting yes or no")),
                };
            }
            // Skip everything else, as long as it holds only symbols and numbers.
            _ => {
                if args.iter().any(|a| atom(a).is_none()) {
                    return Err(bad(S, "expecting symbol or number"));
                }
            }
        }
    }
    Ok(())
}

/// `parsePAGE_INFO`.
pub(crate) fn parse_paper(node: &Node, board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "paper";
    let args = node.children();
    let type_name = symbol(args.first(), S, "a page type")?;
    let Some(page_type) = PageSizeType::from_name(&type_name) else {
        return Err(bad(S, format!("page type '{type_name}' is not valid")));
    };
    let mut page = PageInfo::new(page_type, false);
    let mut used = 1;
    if page_type == PageSizeType::User {
        let mut width = double(args.get(1), S, "width")?;
        width = width.clamp(
            lf_board::page_info::MIN_PAGE_SIZE_MM,
            lf_board::page_info::MAX_PAGE_SIZE_PCBNEW_MM,
        );
        let mut height = double(args.get(2), S, "height")?;
        height = height.clamp(
            lf_board::page_info::MIN_PAGE_SIZE_MM,
            lf_board::page_info::MAX_PAGE_SIZE_PCBNEW_MM,
        );
        page.set_width_mm(width);
        page.set_height_mm(height);
        used = 3;
    }
    match args.get(used) {
        Some(Node::Symbol(s)) if s == "portrait" => {
            page.set_portrait(true);
            end(args, used + 1, S)?;
        }
        None => {}
        Some(_) => return Err(bad(S, "expecting portrait|)")),
    }
    board.page = page;
    Ok(())
}

/// `parseTITLE_BLOCK`.
pub(crate) fn parse_title_block(node: &Node, board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "title_block";
    let mut tb = lf_board::TitleBlock::default();
    for child in node.children() {
        let (head, args) = child_list(child, S)?;
        // `NextTok(); FromUTF8()` takes whatever token comes next.
        let text = |i: usize| -> Result<String, ReadError> {
            args.get(i)
                .and_then(atom)
                .map(str::to_string)
                .ok_or_else(|| bad(S, "expecting a text"))
        };
        match head {
            "title" => {
                tb.title = text(0)?;
                end(args, 1, S)?;
            }
            "date" => {
                tb.date = text(0)?;
                end(args, 1, S)?;
            }
            "rev" => {
                tb.revision = text(0)?;
                end(args, 1, S)?;
            }
            "company" => {
                tb.company = text(0)?;
                end(args, 1, S)?;
            }
            "comment" => {
                let n = int(args.first(), S, "comment")?;
                if !(1..=9).contains(&n) {
                    return Err(bad(
                        S,
                        format!("{n} is not a valid title block comment number"),
                    ));
                }
                tb.comments[(n - 1) as usize] = text(1)?;
                end(args, 2, S)?;
            }
            _ => {
                return Err(bad(S, "expecting title, date, rev, company, or comment"));
            }
        }
    }
    board.title_block = tb;
    Ok(())
}

/// One entry of the `layers` list, as `parseLayer` reads it.
struct ParsedLayer {
    number: i32,
    name: String,
    user_name: String,
    layer_type: LayerType,
    visible: bool,
}

/// `parseLayer`.
fn parse_layer(node: &Node, version: u32) -> Result<ParsedLayer, ReadError> {
    const S: &str = "layers";
    let Node::List(items) = node else {
        return Err(bad(S, "expecting ("));
    };
    let number = int(items.first(), S, "layer index")?;
    let name = symbol_or_number(items.get(1), S, "a layer name")?;
    let type_text = symbol(items.get(2), S, "a layer type")?;
    let mut visible = true;
    let mut user_name = String::new();
    match items.get(3) {
        Some(Node::Symbol(s)) if s == "hide" => {
            visible = false;
            end(items, 4, S)?;
        }
        Some(Node::Str(s)) => {
            user_name = s.clone();
            end(items, 4, S)?;
        }
        None => {}
        Some(_) => return Err(bad(S, "expecting hide, user defined name, or )")),
    }
    let layer_type = LayerType::parse(&type_text);
    if version >= 20200922 {
        Ok(ParsedLayer {
            number,
            name,
            user_name,
            layer_type,
            visible,
        })
    } else {
        // Older versions didn't have a dedicated user name field.
        Ok(ParsedLayer {
            number,
            user_name: name.clone(),
            name,
            layer_type,
            visible,
        })
    }
}

/// `createOldLayerMapping`: translated layer names of old files.
fn old_layer_name(name: &str) -> Option<&'static str> {
    Some(match name {
        // Italian
        "Adesivo.Retro" => "B.Adhes",
        "Adesivo.Fronte" => "F.Adhes",
        "Pasta.Retro" => "B.Paste",
        "Pasta.Fronte" => "F.Paste",
        "Serigrafia.Retro" => "B.SilkS",
        "Serigrafia.Fronte" => "F.SilkS",
        "Maschera.Retro" => "B.Mask",
        "Maschera.Fronte" => "F.Mask",
        "Grafica" => "Dwgs.User",
        "Commenti" => "Cmts.User",
        "Eco1" => "Eco1.User",
        "Eco2" => "Eco2.User",
        "Contorno.scheda" => "Edge.Cuts",
        // Polish
        "Kleju_Dolna" => "B.Adhes",
        "Kleju_Gorna" => "F.Adhes",
        "Pasty_Dolna" => "B.Paste",
        "Pasty_Gorna" => "F.Paste",
        "Opisowa_Dolna" => "B.SilkS",
        "Opisowa_Gorna" => "F.SilkS",
        "Maski_Dolna" => "B.Mask",
        "Maski_Gorna" => "F.Mask",
        "Rysunkowa" => "Dwgs.User",
        "Komentarzy" => "Cmts.User",
        "ECO1" => "Eco1.User",
        "ECO2" => "Eco2.User",
        "Krawedziowa" => "Edge.Cuts",
        // French
        "Dessous.Adhes" => "B.Adhes",
        "Dessus.Adhes" => "F.Adhes",
        "Dessous.Pate" => "B.Paste",
        "Dessus.Pate" => "F.Paste",
        "Dessous.SilkS" => "B.SilkS",
        "Dessus.SilkS" => "F.SilkS",
        "Dessous.Masque" => "B.Mask",
        "Dessus.Masque" => "F.Mask",
        "Dessin.User" => "Dwgs.User",
        "Contours.Ci" => "Edge.Cuts",
        _ => return None,
    })
}

/// `parseLayers`.
pub(crate) fn parse_layers(
    node: &Node,
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "layers";
    let mut table = LayerTable::empty();
    let children = node.children();

    // The leading layers with a type KiCad knows are the copper stack; the first one without
    // ("user" and the like) starts the non-copper layers.
    let mut cu: Vec<ParsedLayer> = Vec::new();
    let mut first_other = children.len();
    for (i, child) in children.iter().enumerate() {
        let layer = parse_layer(child, ctx.version)?;
        if layer.layer_type == LayerType::Undefined {
            first_other = i;
            break;
        }
        cu.push(layer);
    }

    // The layer numbers in the file are ignored for copper: position in the list decides.
    let cu_count = cu.len();
    if cu_count > 0 {
        for (i, layer) in cu
            .iter_mut()
            .enumerate()
            .take(cu_count.saturating_sub(1))
            .skip(1)
        {
            let mut number = PcbLayerId::name_to_layer(&layer.name);
            if number < 0 {
                number = ((i + 1) * 2) as i32;
            }
            layer.number = number;
        }
        cu[0].number = PcbLayerId::F_CU.0;
        cu[cu_count - 1].number = PcbLayerId::B_CU.0;
        for layer in cu {
            let id = PcbLayerId(layer.number);
            ctx.layer_names.insert(layer.name.clone(), id);
            table.set_layer(
                id,
                LayerDef {
                    name: layer.name,
                    user_name: layer.user_name,
                    layer_type: layer.layer_type,
                    visible: layer.visible,
                },
            );
        }
    }

    // Process non-copper layers.
    for child in &children[first_other..] {
        let mut layer = parse_layer(child, ctx.version)?;
        let mut id = ctx.look_up_fixed_layer(&layer.name);
        if id.is_none()
            && let Some(new_name) = old_layer_name(&layer.name)
        {
            id = ctx.look_up_fixed_layer(new_name);
            if let Some(found) = id {
                // A translated layer name: later items may use it too.
                ctx.layer_names.insert(layer.name.clone(), found);
                layer.name = new_name.to_string();
            }
        }
        let Some(id) = id else {
            return Err(bad(
                S,
                format!("layer '{}' is not in the fixed layer hash", layer.name),
            ));
        };
        table.set_layer(
            id,
            LayerDef {
                name: layer.name,
                user_name: layer.user_name,
                layer_type: layer.layer_type,
                visible: layer.visible,
            },
        );
    }

    // We need at least 2 copper layers and there must be an even number of them.
    if cu_count < 2 || !cu_count.is_multiple_of(2) {
        return Err(bad(S, format!("{cu_count} is not a valid layer count")));
    }

    // `SetEnabledLayers` keeps the layers a board can't do without.
    table.enable_mandatory();
    board.layers = table;
    Ok(())
}

/// `parseBoardProperty`: the name and value of one `(property ...)`.
pub(crate) fn parse_property(node: &Node) -> Result<(String, String), ReadError> {
    const S: &str = "property";
    let args = node.children();
    let name = symbol(args.first(), S, "a name")?;
    let value = symbol(args.get(1), S, "a value")?;
    end(args, 2, S)?;
    Ok((name, value))
}

/// `parseVariants` and `BOARD::AddVariant`, `SetVariantDescription`.
pub(crate) fn parse_variants(node: &Node, board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "variants";
    for child in node.children() {
        let Some("variant") = child.head() else {
            return Err(bad(S, "expecting variant"));
        };
        let mut name = String::new();
        let mut description = String::new();
        for field in child.children() {
            let (head, args) = child_list(field, S)?;
            match head {
                "name" => {
                    name = symbol(args.first(), S, "a name")?;
                    end(args, 1, S)?;
                }
                "description" => {
                    description = symbol(args.first(), S, "a description")?;
                    end(args, 1, S)?;
                }
                _ => return Err(bad(S, "expecting name or description")),
            }
        }
        if name.is_empty() {
            continue;
        }
        // `AddVariant`: not the default variant's name, and not a name taken, ignoring case.
        let lower = name.to_lowercase();
        if lower == DEFAULT_VARIANT_NAME.to_lowercase()
            || board
                .variants
                .iter()
                .any(|v| v.name.to_lowercase() == lower)
        {
            // `SetVariantDescription` still applies to the variant of that name, if any.
            if lower != DEFAULT_VARIANT_NAME.to_lowercase()
                && let Some(v) = board
                    .variants
                    .iter_mut()
                    .find(|v| v.name.to_lowercase() == lower)
            {
                v.description = description;
            }
            continue;
        }
        board.variants.push(Variant { name, description });
    }
    Ok(())
}

/// `GetDefaultVariantName`.
const DEFAULT_VARIANT_NAME: &str = "< Default >";

/// `parseFrontBackOptBool`: `(front yes) (back none)`, or for `tenting` the legacy
/// `front back`. `None` is an unset or `none` side.
fn front_back(
    args: &[Node],
    allow_legacy: bool,
    section: &str,
) -> Result<(Option<bool>, Option<bool>), ReadError> {
    let mut front = None;
    let mut back = None;
    if let Some(first) = args.first()
        && !matches!(first, Node::List(_))
        && allow_legacy
    {
        for tok in args {
            match tok {
                Node::Symbol(s) if s == "front" => front = Some(true),
                Node::Symbol(s) if s == "back" => back = Some(true),
                Node::Symbol(s) if s == "none" => {
                    front = None;
                    back = None;
                }
                _ => return Err(bad(section, "expecting front, back or none")),
            }
        }
        return Ok((front, back));
    }
    for tok in args {
        let (head, vals) = match tok.head() {
            Some(h) => (h, tok.children()),
            None => return Err(bad(section, "expecting (")),
        };
        // `parseOptBool`: yes, no or none.
        let opt = match vals.first() {
            Some(Node::Symbol(s)) if s == "yes" => Some(true),
            Some(Node::Symbol(s)) if s == "no" => Some(false),
            Some(Node::Symbol(s)) if s == "none" => None,
            _ => return Err(bad(section, "expecting yes, no or none")),
        };
        end(vals, 1, section)?;
        match head {
            "front" => front = opt,
            "back" => back = opt,
            _ => return Err(bad(section, "expecting front or back")),
        }
    }
    Ok((front, back))
}

/// The setup tokens KiCad's parser marks `m_LegacyDesignSettingsLoaded` for.
const LEGACY_DESIGN_SETTINGS_TOKENS: [&str; 32] = [
    "user_trace_width",
    "trace_clearance",
    "zone_clearance",
    "zone_45_only",
    "clearance_min",
    "trace_min",
    "via_size",
    "via_drill",
    "via_min_annulus",
    "via_min_size",
    "through_hole_min",
    "hole_to_hole_min",
    "user_via",
    "uvia_size",
    "uvia_drill",
    "uvias_allowed",
    "uvia_min_size",
    "uvia_min_drill",
    "user_diff_pair",
    "segment_width",
    "edge_width",
    "mod_edge_width",
    "pcb_text_width",
    "mod_text_width",
    "pcb_text_size",
    "mod_text_size",
    "defaults",
    "pad_size",
    "pad_drill",
    "max_error",
    "blind_buried_vias_allowed",
    "via_min_drill",
];

/// `parseSetup`.
pub(crate) fn parse_setup(
    node: &Node,
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "setup";
    let bds = &mut board.design_settings;

    // Missing soldermask min width value means that the user has set the value to 0 and
    // not the default value.
    bds.solder_mask_min_width = 0;

    for child in node.children() {
        let (head, args) = child_list(child, S)?;
        // One length followed by `)`.
        macro_rules! one_unit {
            ($what:expr) => {{
                let v = units(args.first(), S, $what)?;
                end(args, 1, S)?;
                v
            }};
        }
        // `m_LegacyDesignSettingsLoaded`: the tokens that set what a current file keeps in
        // the project file.
        if LEGACY_DESIGN_SETTINGS_TOKENS.contains(&head) {
            board.design_settings.legacy.loaded = true;
        }
        match head {
            "drill_symbol_profile" => parse_drill_symbol_profile(args, board)?,
            "stackup" => super::stackup::parse_board_stackup(child, board, ctx)?,
            // Not used now.
            "last_trace_width" => {
                one_unit!("last_trace_width");
            }
            "user_trace_width" => {
                let w = one_unit!("user_trace_width");
                let bds = bds_mut(board);
                // Make room for the netclass value.
                if bds.legacy.track_width_list.is_empty() {
                    bds.legacy.track_width_list.push(0);
                }
                bds.legacy.track_width_list.push(w);
            }
            "trace_clearance" => {
                bds_mut(board).net_settings.default_netclass.clearance =
                    Some(one_unit!("trace_clearance"));
            }
            "zone_clearance" => {
                bds_mut(board).legacy.zone_clearance = Some(one_unit!("zone_clearance"));
            }
            "zone_45_only" => {
                boolean(args.first(), S)?;
                end(args, 1, S)?;
            }
            "clearance_min" => bds_mut(board).legacy.min_clearance = one_unit!("clearance_min"),
            "trace_min" => bds_mut(board).legacy.track_min_width = one_unit!("trace_min"),
            "via_size" => {
                bds_mut(board).net_settings.default_netclass.via_diameter =
                    Some(one_unit!("via_size"));
            }
            "via_drill" => {
                bds_mut(board).net_settings.default_netclass.via_drill =
                    Some(one_unit!("via_drill"));
            }
            "via_min_annulus" => {
                bds_mut(board).legacy.vias_min_annular_width = one_unit!("via_min_annulus");
            }
            "via_min_size" => bds_mut(board).legacy.vias_min_size = one_unit!("via_min_size"),
            // `via_min_drill` is the legacy token for `through_hole_min`.
            "through_hole_min" | "via_min_drill" => {
                bds_mut(board).legacy.min_through_drill = one_unit!("through_hole_min");
            }
            "hole_to_hole_min" => {
                bds_mut(board).legacy.hole_to_hole_min = one_unit!("hole_to_hole_min");
            }
            "user_via" => {
                let size = units(args.first(), S, "user via size")?;
                let drill = units(args.get(1), S, "user via drill")?;
                end(args, 2, S)?;
                let bds = bds_mut(board);
                // Make room for the netclass value.
                if bds.legacy.vias_dimensions_list.is_empty() {
                    bds.legacy.vias_dimensions_list.push((0, 0));
                }
                bds.legacy.vias_dimensions_list.push((size, drill));
            }
            "uvia_size" => {
                bds_mut(board)
                    .net_settings
                    .default_netclass
                    .microvia_diameter = Some(one_unit!("uvia_size"));
            }
            "uvia_drill" => {
                bds_mut(board).net_settings.default_netclass.microvia_drill =
                    Some(one_unit!("uvia_drill"));
            }
            "uvias_allowed" | "blind_buried_vias_allowed" => {
                boolean(args.first(), S)?;
                end(args, 1, S)?;
            }
            "uvia_min_size" => {
                bds_mut(board).legacy.micro_vias_min_size = one_unit!("uvia_min_size");
            }
            "uvia_min_drill" => {
                bds_mut(board).legacy.micro_vias_min_drill = one_unit!("uvia_min_drill");
            }
            "user_diff_pair" => {
                let width = units(args.first(), S, "user diff-pair width")?;
                let gap = units(args.get(1), S, "user diff-pair gap")?;
                let via_gap = units(args.get(2), S, "user diff-pair via gap")?;
                end(args, 3, S)?;
                bds_mut(board)
                    .legacy
                    .diff_pair_dimensions_list
                    .push((width, gap, via_gap));
            }
            // Legacy (pre-6.0) tokens.
            "segment_width" => {
                bds_mut(board).legacy.line_thickness[lf_board::LayerClass::Copper as usize] =
                    one_unit!("segment_width");
            }
            "edge_width" => {
                bds_mut(board).legacy.line_thickness[lf_board::LayerClass::Edges as usize] =
                    one_unit!("edge_width");
            }
            "mod_edge_width" => {
                bds_mut(board).legacy.line_thickness[lf_board::LayerClass::Silk as usize] =
                    one_unit!("mod_edge_width");
            }
            "pcb_text_width" => {
                bds_mut(board).legacy.text_thickness[lf_board::LayerClass::Copper as usize] =
                    one_unit!("pcb_text_width");
            }
            "mod_text_width" => {
                bds_mut(board).legacy.text_thickness[lf_board::LayerClass::Silk as usize] =
                    one_unit!("mod_text_width");
            }
            "pcb_text_size" => {
                let x = units(args.first(), S, "pcb text width")?;
                let y = units(args.get(1), S, "pcb text height")?;
                end(args, 2, S)?;
                bds_mut(board).legacy.text_size[lf_board::LayerClass::Copper as usize] = (x, y);
            }
            "mod_text_size" => {
                let x = units(args.first(), S, "footprint text width")?;
                let y = units(args.get(1), S, "footprint text height")?;
                end(args, 2, S)?;
                bds_mut(board).legacy.text_size[lf_board::LayerClass::Silk as usize] = (x, y);
            }
            "defaults" => parse_defaults(args, board)?,
            // The master pad size and drill are no longer read.
            "pad_size" => {
                units(args.first(), S, "master pad width")?;
                units(args.get(1), S, "master pad height")?;
                end(args, 2, S)?;
            }
            "pad_drill" => {
                one_unit!("pad_drill");
            }
            "pad_to_mask_clearance" => {
                bds_mut(board).solder_mask_expansion = one_unit!("pad_to_mask_clearance");
            }
            "solder_mask_min_width" => {
                bds_mut(board).solder_mask_min_width = one_unit!("solder_mask_min_width");
            }
            "pad_to_paste_clearance" => {
                bds_mut(board).solder_paste_margin = one_unit!("pad_to_paste_clearance");
            }
            "pad_to_paste_clearance_ratio" => {
                let v = double(args.first(), S, "pad_to_paste_clearance_ratio")?;
                end(args, 1, S)?;
                bds_mut(board).solder_paste_margin_ratio = v;
            }
            "allow_soldermask_bridges_in_footprints" => {
                let v = boolean(args.first(), S)?;
                end(args, 1, S)?;
                bds_mut(board).allow_soldermask_bridges_in_fps = v;
            }
            "tenting" => {
                let (front, back) = front_back(args, true, S)?;
                let bds = bds_mut(board);
                bds.tent_vias_front = front.unwrap_or(false);
                bds.tent_vias_back = back.unwrap_or(false);
            }
            "covering" => {
                let (front, back) = front_back(args, false, S)?;
                let bds = bds_mut(board);
                bds.cover_vias_front = front.unwrap_or(false);
                bds.cover_vias_back = back.unwrap_or(false);
            }
            "plugging" => {
                let (front, back) = front_back(args, false, S)?;
                let bds = bds_mut(board);
                bds.plug_vias_front = front.unwrap_or(false);
                bds.plug_vias_back = back.unwrap_or(false);
            }
            "capping" => {
                let v = boolean(args.first(), S)?;
                end(args, 1, S)?;
                bds_mut(board).cap_vias = v;
            }
            "filling" => {
                let v = boolean(args.first(), S)?;
                end(args, 1, S)?;
                bds_mut(board).fill_vias = v;
            }
            "aux_axis_origin" => {
                let x = units(args.first(), S, "auxiliary origin X")?;
                let y = units(args.get(1), S, "auxiliary origin Y")?;
                end(args, 2, S)?;
                bds_mut(board).aux_origin = (x, y);
            }
            "grid_origin" => {
                let x = units(args.first(), S, "grid origin X")?;
                let y = units(args.get(1), S, "grid origin Y")?;
                end(args, 2, S)?;
                bds_mut(board).grid_origin = (x, y);
            }
            // Stored in the board prior to 6.0: `parseHex` takes any token.
            "visible_elements" => {
                if args.first().and_then(atom).is_none() {
                    return Err(bad(S, "expecting a hex value"));
                }
                end(args, 1, S)?;
            }
            "max_error" => bds_mut(board).legacy.max_error = one_unit!("max_error"),
            // Ignore this value, it is not used anymore.
            "filled_areas_thickness" => {
                boolean(args.first(), S)?;
                end(args, 1, S)?;
            }
            "pcbplotparams" => {
                let plot_params = super::plot_params::parse_plot_params(child, ctx.version)?;
                let bds = bds_mut(board);
                // `GetLegacyPlotViaOnMaskLayer`: old files set via tenting here.
                if let Some(on_mask) = plot_params.plot_via_on_mask_layer {
                    bds.tent_vias_front = !on_mask;
                    bds.tent_vias_back = !on_mask;
                }
                bds.plot_params = plot_params;
            }
            "zone_defaults" => parse_zone_defaults(args, board, ctx)?,
            other => return Err(bad(S, format!("unexpected `{other}`"))),
        }
    }

    // Set up a default stackup in case the file doesn't define one, and now we know the
    // enabled layers.
    if !board.design_settings.has_stackup {
        let layers = &board.layers;
        let bds = &mut board.design_settings;
        let source = bds.stackup.clone();
        bds.stackup.items.clear();
        bds.stackup
            .build_default_stackup_list(layers, bds.board_thickness, &source);
    }
    Ok(())
}

/// A short way to reach `board.design_settings` where the borrow of `bds` above has ended.
fn bds_mut(board: &mut Board) -> &mut lf_board::BoardDesignSettings {
    &mut board.design_settings
}

/// `parseDrillSymbolProfile`.
fn parse_drill_symbol_profile(args: &[Node], board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "drill_symbol_profile";
    let profile = &mut board.design_settings.drill_symbol_profile;
    profile.group_by.clear();
    for child in args {
        let (head, vals) = child_list(child, S)?;
        match head {
            "name" => {
                profile.name = symbol_or_number(vals.first(), S, "a name")?;
                end(vals, 1, S)?;
            }
            "group_by" => {
                for v in vals {
                    if let Some(key) = atom(v).and_then(DrillGroupKey::from_token) {
                        profile.group_by.insert(key);
                    }
                }
            }
            "default_marks" => {
                let token = symbol_or_number(vals.first(), S, "a mark policy")?;
                if let Some(policy) = DrillMarkPolicy::from_token(&token) {
                    profile.mark_policy = policy;
                }
                end(vals, 1, S)?;
            }
            "size" => {
                profile.symbol_size = units(vals.first(), S, "drill symbol size")?;
                end(vals, 1, S)?;
            }
            "width" => {
                profile.symbol_width = units(vals.first(), S, "drill symbol line width")?;
                end(vals, 1, S)?;
            }
            "freeze_assignments" => {
                profile.freeze_assignments = boolean(vals.first(), S)?;
                end(vals, 1, S)?;
            }
            "tolerance" => {
                for entry in vals {
                    let (ehead, evals) = child_list(entry, S)?;
                    if ehead == "drill" {
                        let not_plated = match evals.first().and_then(atom) {
                            Some("plated") => false,
                            Some("non_plated") => true,
                            _ => return Err(bad(S, "expecting plated or non_plated")),
                        };
                        let diameter = units(evals.get(1), S, "drill tolerance diameter")?;
                        let stated = DrillTolerance {
                            plus: units(evals.get(2), S, "drill tolerance plus")?.abs(),
                            minus: units(evals.get(3), S, "drill tolerance minus")?.abs(),
                        };
                        end(evals, 4, S)?;
                        profile.set_tolerance_override(not_plated, diameter, Some(stated));
                        continue;
                    }
                    if ehead != "plated" && ehead != "non_plated" {
                        // `skipCurrent`.
                        continue;
                    }
                    let tol = DrillTolerance {
                        plus: units(evals.first(), S, "drill tolerance plus")?.abs(),
                        minus: units(evals.get(1), S, "drill tolerance minus")?.abs(),
                    };
                    end(evals, 2, S)?;
                    if ehead == "plated" {
                        profile.plated_tolerance = Some(tol);
                    } else {
                        profile.non_plated_tolerance = Some(tol);
                    }
                }
            }
            "assignment" => {
                let mut key = String::new();
                let mut assignment = DrillSymbolAssignment::default();
                for field in vals {
                    let (fhead, fvals) = child_list(field, S)?;
                    match fhead {
                        "key" => {
                            key = symbol_or_number(fvals.first(), S, "a key")?;
                            end(fvals, 1, S)?;
                        }
                        "mark" => {
                            let token = symbol_or_number(fvals.first(), S, "a mark mode")?;
                            if let Some(mode) = DrillMarkMode::from_token(&token) {
                                assignment.mark_mode = mode;
                            }
                            let mut used = 1;
                            match assignment.mark_mode {
                                DrillMarkMode::Shape => {
                                    assignment.shape_index =
                                        int(fvals.get(1), S, "drill symbol shape")?;
                                    used = 2;
                                }
                                DrillMarkMode::Letter => {
                                    assignment.letter =
                                        symbol_or_number(fvals.get(1), S, "a letter")?;
                                    used = 2;
                                }
                                DrillMarkMode::SizeText => {}
                            }
                            end(fvals, used, S)?;
                        }
                        "descr" => {
                            assignment.description =
                                symbol_or_number(fvals.first(), S, "a description")?;
                            end(fvals, 1, S)?;
                        }
                        // `skipCurrent`.
                        _ => {}
                    }
                }
                if !key.is_empty() {
                    profile.assignments.insert(key, assignment);
                }
            }
            // `skipCurrent`.
            _ => {}
        }
    }
    Ok(())
}

/// `parseZoneDefaults` and `parseZoneLayerProperty`.
fn parse_zone_defaults(
    args: &[Node],
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "zone_defaults";
    for child in args {
        let (head, vals) = child_list(child, S)?;
        if head != "property" {
            return Err(bad(S, format!("unexpected `{head}`")));
        }
        let mut layer = PcbLayerId::UNDEFINED;
        let mut props = ZoneLayerProperties::default();
        for field in vals {
            let (fhead, fvals) = child_list(field, S)?;
            match fhead {
                "layer" => {
                    let name = symbol_or_number(fvals.first(), S, "a layer")?;
                    layer = ctx.look_up_layer(&name);
                    end(fvals, 1, S)?;
                }
                "hatch_position" => {
                    // `parseXY`: `(xy x y)`.
                    let xy = fvals.first().ok_or_else(|| bad(S, "expecting ("))?;
                    if xy.head() != Some("xy") {
                        return Err(bad(S, "expecting xy"));
                    }
                    let c = xy.children();
                    let x = units(c.first(), S, "X coordinate")?;
                    let y = units(c.get(1), S, "Y coordinate")?;
                    end(c, 2, S)?;
                    end(fvals, 1, S)?;
                    props.hatching_offset = Some((x, y));
                }
                other => return Err(bad(S, format!("unexpected `{other}`"))),
            }
        }
        // `emplace`: the first entry for a layer stays.
        board
            .design_settings
            .zone_layer_properties
            .entry(layer)
            .or_insert(props);
    }
    Ok(())
}

/// `parseDefaults`.
fn parse_defaults(args: &[Node], board: &mut Board) -> Result<(), ReadError> {
    const S: &str = "defaults";
    use lf_board::LayerClass as C;
    for child in args {
        let (head, vals) = child_list(child, S)?;
        let legacy = &mut board.design_settings.legacy;
        let line =
            |class: C, legacy: &mut lf_board::LegacyDesignSettings| -> Result<(), ReadError> {
                legacy.line_thickness[class as usize] = units(vals.first(), S, head)?;
                end(vals, 1, S)
            };
        match head {
            "edge_clearance" => {
                legacy.copper_edge_clearance = units(vals.first(), S, head)?;
                end(vals, 1, S)?;
            }
            "copper_line_width" => line(C::Copper, legacy)?,
            "copper_text_dims" => parse_default_text_dims(vals, legacy, C::Copper)?,
            "courtyard_line_width" => line(C::Courtyard, legacy)?,
            "edge_cuts_line_width" => line(C::Edges, legacy)?,
            "silk_line_width" => line(C::Silk, legacy)?,
            "silk_text_dims" => parse_default_text_dims(vals, legacy, C::Silk)?,
            "fab_layers_line_width" => line(C::Fab, legacy)?,
            "fab_layers_text_dims" => parse_default_text_dims(vals, legacy, C::Fab)?,
            "other_layers_line_width" => line(C::Others, legacy)?,
            "other_layers_text_dims" => parse_default_text_dims(vals, legacy, C::Others)?,
            "dimension_units" => {
                legacy.dimension_units_mode = int(vals.first(), S, "dimension units")?;
                end(vals, 1, S)?;
            }
            "dimension_precision" => {
                legacy.dimension_precision = int(vals.first(), S, "dimension precision")?;
                end(vals, 1, S)?;
            }
            other => return Err(bad(S, format!("unexpected `{other}`"))),
        }
    }
    Ok(())
}

/// `parseDefaultTextDims`.
fn parse_default_text_dims(
    args: &[Node],
    legacy: &mut lf_board::LegacyDesignSettings,
    class: lf_board::LayerClass,
) -> Result<(), ReadError> {
    const S: &str = "defaults";
    let i = class as usize;
    for tok in args {
        match tok {
            Node::List(_) => {
                let vals = tok.children();
                match tok.head() {
                    Some("size") => {
                        let x = units(vals.first(), S, "default text size X")?;
                        let y = units(vals.get(1), S, "default text size Y")?;
                        end(vals, 2, S)?;
                        legacy.text_size[i] = (x, y);
                    }
                    Some("thickness") => {
                        legacy.text_thickness[i] = units(vals.first(), S, "default text width")?;
                        end(vals, 1, S)?;
                    }
                    Some("italic") => legacy.text_italic[i] = true,
                    Some("keep_upright") => legacy.text_upright[i] = true,
                    _ => {
                        return Err(bad(S, "expecting size, thickness, italic or keep_upright"));
                    }
                }
            }
            Node::Symbol(s) if s == "italic" => legacy.text_italic[i] = true,
            Node::Symbol(s) if s == "keep_upright" => legacy.text_upright[i] = true,
            _ => return Err(bad(S, "expecting size, thickness, italic or keep_upright")),
        }
    }
    Ok(())
}

/// `ConvertToNewOverbarNotation`.
pub(crate) fn convert_to_new_overbar_notation(old: &str) -> String {
    // Don't get tripped up by the legacy empty-string token.
    if old == "~" {
        return old.to_string();
    }
    let chars: Vec<char> = old.chars().collect();
    let mut new = String::new();
    let mut in_overbar = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '~' {
            if chars.get(i + 1) == Some(&'~') {
                if chars.get(i + 2) == Some(&'{') {
                    // The following opening brace must not start an overbar.
                    new.push_str("~~{}");
                    i += 1;
                    continue;
                }
                // Two subsequent tildes mean a tilde.
                new.push('~');
                i += 2;
                continue;
            } else if chars.get(i + 1) == Some(&'{') {
                // Probably a double notation conversion. Bail out.
                return old.to_string();
            }
            if in_overbar {
                new.push('}');
                in_overbar = false;
            } else {
                new.push_str("~{");
                in_overbar = true;
            }
            i += 1;
            continue;
        } else if (c == ' ' || c == '}' || c == ')') && in_overbar {
            // Spaces were used to terminate overbar as well.
            new.push('}');
            in_overbar = false;
        }
        new.push(c);
        i += 1;
    }
    if in_overbar {
        new.push('}');
    }
    new
}

/// `parseNETINFO_ITEM`: a legacy `(net code "name")`.
pub(crate) fn parse_netinfo_item(
    node: &Node,
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "net";
    let args = node.children();
    let code = int(args.first(), S, "net number")?;
    let mut name = symbol_or_number(args.get(1), S, "a net name")?;
    // Convert overbar syntax from `~...~` to `~{...}`.
    if ctx.version < 20210606 {
        name = convert_to_new_overbar_notation(&name);
    }
    end(args, 2, S)?;
    // Net 0 is the unconnected net, which the net list doesn't hold; `FindOrAddNet` gives it
    // back for an empty name.
    if code > 0 || !name.is_empty() {
        board.find_or_add_net(&name);
        // Store the new code mapping.
        ctx.net_codes.insert(code, name);
    }
    Ok(())
}

/// `parseNET_CHAINS_SECTION`.
pub(crate) fn parse_net_chains(
    node: &Node,
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "net_chains";
    for chain in node.children() {
        if chain.head() != Some("net_chain") {
            // `skipCurrent`.
            continue;
        }
        let mut name = String::new();
        let mut net_codes: Vec<i32> = Vec::new();
        let mut net_names: Vec<String> = Vec::new();
        let mut pads: Vec<lf_board::Kiid> = Vec::new();
        let mut pad_count = 0;
        for field in chain.children() {
            let Some(head) = field.head() else { continue };
            let vals = field.children();
            match head {
                "name" => {
                    name = symbol_or_number(vals.first(), S, "a chain name")?;
                    end(vals, 1, S)?;
                }
                "members" => {
                    for m in vals {
                        // A member is `(net x)` or the legacy `(member (net x))`.
                        let net = match m.head() {
                            Some("net") => Some(m),
                            Some("member") => m.children().iter().find(|c| c.head() == Some("net")),
                            _ => None,
                        };
                        let Some(net) = net else { continue };
                        match net.children().first() {
                            Some(Node::Number(n)) => net_codes.push(strtol(n, 10) as i32),
                            Some(v) => {
                                if let Some(s) = atom(v) {
                                    net_names.push(s.to_string());
                                }
                            }
                            None => {}
                        }
                    }
                }
                "terminal_pad" if pad_count < 2 => {
                    let text = symbol_or_number(vals.first(), S, "a pad UUID")?;
                    end(vals, 1, S)?;
                    pads.push(lf_board::Kiid::parse(&text).unwrap_or_default());
                    pad_count += 1;
                }
                _ => {}
            }
        }

        let mut resolved: Vec<usize> = Vec::new();
        for code in net_codes {
            // Legacy member by net code: through the code mapping of the `net` sections.
            if let Some(n) = ctx.net_codes.get(&code).cloned()
                && let Some(i) = board.find_net(&n)
            {
                resolved.push(i);
            }
        }
        for n in net_names {
            if let Some(i) = board.find_or_add_net(&n) {
                resolved.push(i);
            }
        }
        for i in resolved {
            let net = &mut board.nets[i];
            net.net_chain = name.clone();
            for (slot, pad) in pads.iter().enumerate() {
                net.terminal_pads[slot] = Some(*pad);
            }
        }
    }
    Ok(())
}

/// `parseNETCLASS`: a legacy `(net_class name description ...)`.
pub(crate) fn parse_net_class(
    node: &Node,
    board: &mut Board,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    const S: &str = "net_class";
    let args = node.children();
    let mut nc = NetClass::new(symbol_or_number(args.first(), S, "a net class name")?);
    nc.description = symbol(args.get(1), S, "a description")?;
    for child in args.get(2..).unwrap_or(&[]) {
        let (head, vals) = child_list(child, S)?;
        match head {
            "clearance" => nc.clearance = Some(units(vals.first(), S, head)?),
            "trace_width" => nc.track_width = Some(units(vals.first(), S, head)?),
            "via_dia" => nc.via_diameter = Some(units(vals.first(), S, head)?),
            "via_drill" => nc.via_drill = Some(units(vals.first(), S, head)?),
            "uvia_dia" => nc.microvia_diameter = Some(units(vals.first(), S, head)?),
            "uvia_drill" => nc.microvia_drill = Some(units(vals.first(), S, head)?),
            "diff_pair_width" => nc.diff_pair_width = Some(units(vals.first(), S, head)?),
            "diff_pair_gap" => nc.diff_pair_gap = Some(units(vals.first(), S, head)?),
            "add_net" => {
                let mut net_name = symbol_or_number(vals.first(), S, "a net name")?;
                // Convert overbar syntax from `~...~` to `~{...}`.
                if ctx.version < 20210606 {
                    net_name = convert_to_new_overbar_notation(&net_name);
                }
                board
                    .design_settings
                    .net_settings
                    .netclass_patterns
                    .push((net_name, nc.name.clone()));
                end(vals, 1, S)?;
                continue;
            }
            _ => {
                return Err(bad(
                    S,
                    "expecting clearance, trace_width, via_dia, via_drill, uvia_dia, uvia_drill, diff_pair_width, diff_pair_gap or add_net",
                ));
            }
        }
        end(vals, 1, S)?;
    }

    let settings = &mut board.design_settings.net_settings;
    settings.legacy_loaded = true;
    if settings.has_netclass(&nc.name) {
        // Must have been a name conflict, so a bad board file.
        return Err(bad(S, format!("duplicate net class name '{}'", nc.name)));
    } else if nc.name == settings.default_netclass.name {
        settings.default_netclass = nc;
    } else {
        settings.netclasses.push(nc);
    }
    Ok(())
}
