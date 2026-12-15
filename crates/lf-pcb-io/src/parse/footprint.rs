// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseFOOTPRINT, parseFOOTPRINT_unchecked, parseFootprintStackup, parseFootprintVariant, parse3DModel, parsePCB_TEXT's footprint branch, parsePCB_TEXT_effects' footprint placement), common/embedded_files.cpp (EMBEDDED_FILES_PARSER::ParseEmbedded), pcbnew/footprint.cpp (FOOTPRINT constructor, GetNextFieldOrdinal), pcbnew/pcb_text.cpp (StyleFromSettings), pcbnew/component_classes/component_class_manager.cpp (GetEffectiveStaticComponentClass, sortClassNames) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". Children of families that aren't typed yet (a dimension in the format before 6.0) stay raw inside the footprint. A group's members and a constraint's members are resolved after the whole board is read, by the reader. A zone is typed; the legacy conversion of its outline into the library frame moves the outline's points and its arcs' points, where KiCad moves the vertices. Pads get their arena keys as they are read, after the footprint's. A footprint scale other than 1 is read and written, but the children's sizes and widths aren't baked by it (`SetLibTextSize`, `SetLibStrokeWidth`, `OnFootprintRescaled`): they keep the values the file gave. An embedded file's data can't be read, as the lexer doesn't read `|` bars; its name, type and checksum are kept, and its hash isn't checked. The footprint `version`, `generator` and `generator_version` tokens aren't checked against the newest version, since the reader already refuses a board newer than that. Component class names are kept as names, sorted and deduplicated as the effective class orders them, where KiCad shares class objects across the board.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `footprint` (and the legacy `module`): a footprint and everything it owns.

use std::collections::BTreeSet;

use lf_board::footprint::{
    FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM, FP_EXCLUDE_FROM_POS_FILES, FP_EXCLUDE_FROM_SIM,
    FP_SMD, FP_THROUGH_HOLE,
};
use lf_board::padstack::is_back_layer;
use lf_board::pcb_field::user_field_name;
use lf_board::{
    BoardItem, BodyLayer, Color4, EmbeddedFile, EmbeddedFileType, ExtrudedBody, ExtrusionMaterial,
    Field, FieldId, Footprint, FootprintStackup, FpUnitInfo, ItemId, Kiid, LayerSet, LibId,
    Model3D, PadAttrib, PcbLayerId, Text,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I};
use lf_sexpr::Node;

use super::header::{atom, bad, child_list, double, end, int, symbol, symbol_or_number, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid,
};
use super::pad::parse_pad;
use super::pcb_barcode::parse_pcb_barcode;
use super::pcb_dimension::parse_pcb_dimension;
use super::pcb_group::{parse_constraint, parse_group};
use super::pcb_point::parse_pcb_point;
use super::pcb_reference_image::parse_pcb_reference_image;
use super::pcb_shape::{Parent, parse_pcb_shape};
use super::pcb_table::parse_pcb_table;
use super::pcb_text::{FpTextKind, TextEffects, parse_pcb_text, parse_pcb_text_effects};
use super::pcb_textbox::parse_pcb_textbox;
use super::zone::parse_zone;
use super::{ParsedItem, ReadContext, file_uuid};
use crate::reader::ReadError;

/// `FIRST_FP_AFFINE_TRANSFORM`: the first version that stores footprint children in the
/// library frame.
pub(crate) const FIRST_FP_AFFINE_TRANSFORM: u32 = 20260616;

/// `LEGACY_NET_TIES`: the last version to mark net ties with the keywords field.
const LEGACY_NET_TIES: u32 = 20220815;

const SECTION: &str = "footprint";

/// A field being read, and its arena key once it has one.
struct FieldSlot {
    key: Option<ItemId>,
    field: Field,
}

/// The footprint and its typed children while they are read: `FOOTPRINT`'s `m_fields` and
/// `m_drawings`.
struct Building {
    fp: Footprint,
    fields: Vec<FieldSlot>,
    drawings: Vec<(ItemId, BoardItem)>,
    /// `m_pads`, in file order.
    pads: Vec<(ItemId, BoardItem)>,
    /// `m_zones`, in file order.
    zones: Vec<(ItemId, BoardItem)>,
    /// `m_points`, in file order.
    points: Vec<(ItemId, BoardItem)>,
    /// `m_groups`, in file order.
    groups: Vec<(ItemId, BoardItem)>,
    /// `m_constraints`, in file order.
    constraints: Vec<(ItemId, BoardItem)>,
}

impl Building {
    /// `FOOTPRINT( m_board )`: the four mandatory fields, without keys yet.
    fn new() -> Building {
        let mandatory = |id, layer, visible| {
            let mut text = Text::new_in_footprint(false);
            text.layer = layer;
            text.text.visible = visible;
            FieldSlot {
                key: None,
                field: Field {
                    text,
                    id,
                    name: String::new(),
                    ordinal: 0,
                },
            }
        };
        Building {
            fp: Footprint::default(),
            fields: vec![
                mandatory(FieldId::Reference, PcbLayerId::F_SILKS, true),
                mandatory(FieldId::Value, PcbLayerId::F_FAB, true),
                mandatory(FieldId::Datasheet, PcbLayerId::F_FAB, false),
                mandatory(FieldId::Description, PcbLayerId::F_FAB, false),
            ],
            drawings: Vec::new(),
            pads: Vec::new(),
            zones: Vec::new(),
            points: Vec::new(),
            groups: Vec::new(),
            constraints: Vec::new(),
        }
    }

    /// `GetNextFieldOrdinal`.
    fn next_field_ordinal(&self) -> i32 {
        // Arbitrarily larger than any mandatory FIELD_T id.
        let mut ordinal = 42;
        for slot in &self.fields {
            ordinal = ordinal.max(slot.field.ordinal + 1);
        }
        ordinal
    }

    /// `GetField( name )`.
    fn field_named(&mut self, name: &str) -> Option<&mut FieldSlot> {
        self.fields.iter_mut().find(|s| s.field.name() == name)
    }

    /// `GetField( id )`: a mandatory field is always there.
    fn field_by_id(&mut self, id: FieldId) -> &mut FieldSlot {
        let at = self
            .fields
            .iter()
            .position(|s| s.field.id == id)
            .unwrap_or_else(|| {
                let mut text = Text::new_in_footprint(false);
                text.layer = PcbLayerId::F_FAB;
                self.fields.push(FieldSlot {
                    key: None,
                    field: Field {
                        text,
                        id,
                        name: String::new(),
                        ordinal: 0,
                    },
                });
                self.fields.len() - 1
            });
        &mut self.fields[at]
    }

    /// The `OnFootprintTransformed` that `SetPosition` and `SetOrientation` call on the texts
    /// read so far.
    fn on_transformed(&mut self) {
        let t = self.fp.transform;
        for slot in &mut self.fields {
            slot.field.text.fp_on_footprint_transformed(&t);
        }
        for (_, item) in &mut self.drawings {
            match item {
                BoardItem::Text(text) => text.fp_on_footprint_transformed(&t),
                BoardItem::TextBox(text_box) => text_box.text.render_cache = None,
                BoardItem::Table(table) => table.on_footprint_transformed(),
                BoardItem::Dimension(dim) => dim.fp_on_footprint_transformed(&t),
                _ => {}
            }
        }
    }

    /// `SetPosition`.
    fn set_position(&mut self, pos: Vector2I) {
        self.fp.transform.translate = pos;
        self.on_transformed();
    }

    /// `SetOrientation`: stored in `(-180, 180]`.
    fn set_orientation(&mut self, angle: EdaAngle) {
        let mut a = angle;
        a.normalize180();
        self.fp.transform.rotate = a;
        self.on_transformed();
    }
}

/// The tail of `parsePCB_TEXT_effects` for a text inside a footprint: puts the `at` values
/// the file wrote into the library frame. Files from 20260616 store library values; older
/// ones store an absolute angle and a position relative to the footprint that hasn't been
/// turned with it.
fn place_footprint_text(text: &mut Text, effects: &TextEffects, fp: &TransformTrs, version: u32) {
    if let Some(pos) = effects.pos {
        if version >= FIRST_FP_AFFINE_TRANSFORM {
            text.text.pos = pos;
        } else {
            text.fp_set_text_pos(fp, pos);
        }
    }
    // If there is no orientation defined, then it is the default value of 0 degrees.
    text.fp_set_text_angle(fp, EdaAngle(effects.angle.unwrap_or(0.0)));

    if version < FIRST_FP_AFFINE_TRANSFORM {
        // Legacy files stored an absolute board-frame angle and an FP-relative position with
        // the parent FP transform un-applied. Rotate and move the text into board
        // coordinates.
        let angle = text.fp_text_angle(fp) - fp.rotate;
        text.fp_set_text_angle(fp, angle);
        text.fp_rotate(fp, Vector2I::default(), fp.rotate);
        // Only move offset from parent position if we read a position from the file. These
        // positions are relative to the parent footprint. If we don't have a position then
        // the text defaults to the parent position and moving again will double it.
        if effects.pos.is_some() {
            text.fp_offset(fp, fp.translate);
        }
    }
}

/// `PCB_TEXT::StyleFromSettings( settings, true )` for a field of a footprint.
fn style_from_settings(text: &mut Text, ctx: &ReadContext) {
    let class = layer_class(text.layer);
    let d = &ctx.text_defaults;
    let (w, h) = d.text_size[class];
    text.text.set_text_size(Vector2I::new(w, h));
    text.text.attributes.stroke_width = d.text_thickness[class];
    text.text.attributes.italic = d.text_italic[class];
    text.text.attributes.keep_upright = d.text_upright[class];
    text.text.attributes.mirrored = is_back_layer(text.layer);
}

/// `BOARD_DESIGN_SETTINGS::GetLayerClass`.
fn layer_class(layer: PcbLayerId) -> usize {
    use lf_board::LayerClass;
    let class = if layer == PcbLayerId::F_SILKS || layer == PcbLayerId::B_SILKS {
        LayerClass::Silk
    } else if layer.is_copper() {
        LayerClass::Copper
    } else if layer == PcbLayerId::EDGE_CUTS {
        LayerClass::Edges
    } else if layer == PcbLayerId::F_CRTYD || layer == PcbLayerId::B_CRTYD {
        LayerClass::Courtyard
    } else if layer == PcbLayerId::F_FAB || layer == PcbLayerId::B_FAB {
        LayerClass::Fab
    } else {
        LayerClass::Others
    };
    class as usize
}

/// `parseFOOTPRINT_unchecked`: the footprint, then its fields and drawings as owned items.
pub(crate) fn parse_footprint(node: &Node, ctx: &mut ReadContext) -> Result<ParsedItem, ReadError> {
    let section = SECTION;
    // The owner's key comes first, then each owned item's as it is read.
    let id = ctx.alloc_id(file_uuid(node));
    let mut b = Building::new();
    let mut attributes: u32 = 0;
    let children = node.children();

    let name = match children.first() {
        Some(Node::Symbol(s) | Node::Str(s) | Node::Number(s)) => s.clone(),
        _ => return Err(bad(section, "expecting symbol|number")),
    };
    let fpid = if name.is_empty() {
        LibId::default()
    } else {
        LibId::parse(&name)
    };

    for (index, child) in children.iter().enumerate().skip(1) {
        // Bare flags, as early files wrote them.
        if let Node::Symbol(s) = child {
            match s.as_str() {
                "locked" => b.fp.locked = true,
                "placed" => b.fp.placed = true,
                _ => return Err(bad(section, expecting())),
            }
            continue;
        }
        let (head, a) = child_list(child, section)?;
        match head {
            "version" => {
                // A footprint nested in a board could declare its own version; take the
                // greater one.
                let v = int(a.first(), section, "version")?;
                end(a, 1, section)?;
                ctx.version = ctx.version.max(v.max(0) as u32);
            }
            // The generator is only there to say where the footprint came from.
            "generator" | "generator_version" => {
                symbol(a.first(), section, head)?;
                end(a, 1, section)?;
            }
            "locked" => b.fp.locked = maybe_absent_bool(child, true, section)?,
            "placed" => b.fp.placed = maybe_absent_bool(child, true, section)?,
            "layer" => {
                // Footprints can be only on the front side or the back side.
                let layer = parse_board_item_layer(a, ctx, section)?;
                b.fp.layer = if layer == PcbLayerId::B_CU {
                    PcbLayerId::B_CU
                } else {
                    PcbLayerId::F_CU
                };
            }
            "stackup" => parse_footprint_stackup(a, ctx, &mut b.fp)?,
            "tedit" => {
                symbol_or_number(a.first(), section, "hex value")?;
                end(a, 1, section)?;
            }
            "tstamp" | "uuid" => b.fp.uuid = parse_uuid(a, section)?,
            "at" => {
                let x = units(a.first(), section, "X coordinate")?;
                let y = units(a.get(1), section, "Y coordinate")?;
                b.set_position(Vector2I::new(x, y));
                if a.len() > 2 {
                    let angle = double(a.get(2), section, "angle")?;
                    b.set_orientation(EdaAngle(angle));
                }
                end(a, 3, section)?;
            }
            "transform" => {
                let (translate, rotate, scale) = parse_transform(a, section)?;
                b.set_position(translate);
                b.set_orientation(rotate);
                // `SetTransformScale` refuses a scale that isn't finite and positive; the
                // reader has already turned one into 1.
                b.fp.transform.scale_x = scale.0;
                b.fp.transform.scale_y = scale.1;
            }
            // Some symbols can be 0508, so a number is also a symbol here.
            "descr" => {
                b.fp.lib_description = symbol_or_number(a.first(), section, "description")?;
                end(a, 1, section)?;
            }
            "tags" => {
                b.fp.keywords = symbol_or_number(a.first(), section, "tags")?;
                end(a, 1, section)?;
            }
            "height" => {
                b.fp.height = units(a.first(), section, "footprint height")?;
                end(a, 1, section)?;
            }
            "property" => parse_property(a, ctx, &mut b)?,
            // Paths can be numerical so a number is also a symbol here.
            "path" => {
                let path = symbol_or_number(a.first(), section, "path")?;
                end(a, 1, section)?;
                b.fp.path = kiid_path(&path);
            }
            "sheetname" => {
                b.fp.sheetname = symbol(a.first(), section, "sheet name")?;
                end(a, 1, section)?;
            }
            "sheetfile" => {
                b.fp.sheetfile = symbol(a.first(), section, "sheet file")?;
                end(a, 1, section)?;
            }
            "units" => {
                let units = parse_units(a, section)?;
                if !units.is_empty() {
                    b.fp.unit_info = units;
                }
            }
            "autoplace_cost90" | "autoplace_cost180" => {
                int(a.first(), section, "legacy auto-place cost")?;
                end(a, 1, section)?;
            }
            "private_layers" => {
                let mut layers = LayerSet::new();
                for name in a {
                    match atom(name).and_then(|n| ctx.look_up_fixed_layer(n)) {
                        Some(layer) => layers.set(layer),
                        None => return Err(bad(section, "expecting layer name")),
                    }
                }
                if ctx.version < 20220427 {
                    layers.0 &=
                        !LayerSet::from_layers(&[PcbLayerId::EDGE_CUTS, PcbLayerId::MARGIN]).0;
                }
                b.fp.private_layers = layers;
            }
            "net_tie_pad_groups" => {
                for group in a {
                    let group = atom(group).ok_or_else(|| bad(section, "expecting a pad group"))?;
                    b.fp.net_tie_pad_groups.push(group.to_string());
                }
            }
            "duplicate_pad_numbers_are_jumpers" => {
                b.fp.duplicate_pad_numbers_are_jumpers = parse_bool(a, section)?;
            }
            "jumper_pad_groups" => {
                for group in a {
                    let Node::List(names) = group else {
                        return Err(bad(section, "expecting list of pad names"));
                    };
                    let mut set = BTreeSet::new();
                    for name in names {
                        match name {
                            Node::Str(s) => {
                                set.insert(s.clone());
                            }
                            _ => return Err(bad(section, "expecting list of pad names")),
                        }
                    }
                    b.fp.add_jumper_pad_group(set);
                }
            }
            "solder_mask_margin" => {
                let v = units(a.first(), section, "local solder mask margin value")?;
                end(a, 1, section)?;
                // In pre-9.0 files "0" meant inherit.
                b.fp.local_solder_mask_margin = inherit_zero(v, ctx.version);
            }
            "solder_paste_margin" => {
                let v = units(a.first(), section, "local solder paste margin value")?;
                end(a, 1, section)?;
                b.fp.local_solder_paste_margin = inherit_zero(v, ctx.version);
            }
            // `solder_paste_ratio` is the legacy token.
            "solder_paste_ratio" | "solder_paste_margin_ratio" => {
                let v = double(a.first(), section, "local solder paste margin ratio value")?;
                end(a, 1, section)?;
                b.fp.local_solder_paste_margin_ratio = if ctx.version <= 20240201 && v == 0.0 {
                    None
                } else {
                    Some(v)
                };
            }
            "clearance" => {
                let v = units(a.first(), section, "local clearance value")?;
                end(a, 1, section)?;
                b.fp.local_clearance = inherit_zero(v, ctx.version);
            }
            "zone_connect" => {
                b.fp.zone_connection = int(a.first(), section, "zone connection value")?;
                end(a, 1, section)?;
            }
            // Interestingly, these have never been exposed in the GUI.
            "thermal_width" | "thermal_gap" => {
                units(a.first(), section, head)?;
                end(a, 1, section)?;
            }
            "attr" => {
                for token in a {
                    match token {
                        // Legacy token prior to version 20200826.
                        Node::Symbol(s) if s == "virtual" => {
                            attributes |= FP_EXCLUDE_FROM_POS_FILES | FP_EXCLUDE_FROM_BOM;
                        }
                        Node::Symbol(s) if s == "through_hole" => attributes |= FP_THROUGH_HOLE,
                        Node::Symbol(s) if s == "smd" => attributes |= FP_SMD,
                        Node::Symbol(s) if s == "board_only" => attributes |= FP_BOARD_ONLY,
                        Node::Symbol(s) if s == "exclude_from_pos_files" => {
                            attributes |= FP_EXCLUDE_FROM_POS_FILES;
                        }
                        Node::Symbol(s) if s == "exclude_from_bom" => {
                            attributes |= FP_EXCLUDE_FROM_BOM;
                        }
                        Node::Symbol(s) if s == "exclude_from_sim" => {
                            attributes |= FP_EXCLUDE_FROM_SIM;
                        }
                        Node::Symbol(s) if s == "allow_missing_courtyard" => {
                            b.fp.allow_missing_courtyard = true;
                        }
                        Node::Symbol(s) if s == "dnp" => attributes |= FP_DNP,
                        Node::Symbol(s) if s == "allow_soldermask_bridges" => {
                            b.fp.allow_soldermask_bridges = true;
                        }
                        _ => {
                            return Err(bad(
                                section,
                                "expecting through_hole, smd, virtual, board_only, exclude_from_pos_files, exclude_from_bom, exclude_from_sim or allow_solder_mask_bridges",
                            ));
                        }
                    }
                }
                b.fp.attributes = attributes;
            }
            "fp_text" => parse_fp_text(child, ctx, &mut b)?,
            "fp_text_box" => {
                let text_box = parse_pcb_textbox(child, ctx)?;
                let key = ctx.alloc_id(text_box.uuid);
                b.drawings
                    .push((key, BoardItem::TextBox(Box::new(text_box))));
            }
            "fp_arc" | "fp_circle" | "fp_curve" | "fp_rect" | "fp_line" | "fp_poly"
            | "fp_ellipse" | "fp_ellipse_arc" => {
                let shape = parse_pcb_shape(child, ctx, Parent::Footprint)?;
                let key = ctx.alloc_id(shape.uuid);
                b.drawings.push((key, BoardItem::Shape(Box::new(shape))));
            }
            "pad" => {
                let transform = b.fp.transform;
                let pad = parse_pad(child, ctx, Some(&transform))?;
                let key = ctx.alloc_id(pad.uuid);
                b.pads.push((key, BoardItem::Pad(Box::new(pad))));
            }
            "zone" => {
                let mut zone = parse_zone(child, ctx)?;
                if zone.num_corners() != 0 {
                    // Legacy footprint zone outlines were in the board frame. Convert to the
                    // library frame.
                    if ctx.version < FIRST_FP_AFFINE_TRANSFORM {
                        let t = b.fp.transform;
                        for chain in zone.outline.polys.iter_mut().flatten() {
                            for p in &mut chain.points {
                                *p = t.inverse_apply(*p);
                            }
                            for arc in &mut chain.arcs {
                                arc.start = t.inverse_apply(arc.start);
                                arc.mid = t.inverse_apply(arc.mid);
                                arc.end = t.inverse_apply(arc.end);
                            }
                        }
                    }
                    let key = ctx.alloc_id(zone.uuid);
                    b.zones.push((key, BoardItem::Zone(Box::new(zone))));
                }
            }
            "group" => {
                let group = parse_group(child)?;
                let key = ctx.alloc_id(group.uuid);
                b.groups.push((key, BoardItem::Group(Box::new(group))));
            }
            "constraint" => {
                let constraint = parse_constraint(child)?;
                let key = ctx.alloc_id(constraint.uuid);
                b.constraints
                    .push((key, BoardItem::Constraint(Box::new(constraint))));
            }
            "point" => {
                let mut point = parse_pcb_point(child, ctx)?;
                // Legacy files stored footprint points in board frame.
                if ctx.version < FIRST_FP_AFFINE_TRANSFORM {
                    point.lib_pos = b.fp.transform.inverse_apply(point.lib_pos);
                }
                let key = ctx.alloc_id(point.uuid);
                b.points.push((key, BoardItem::Point(Box::new(point))));
            }
            // Families typed elsewhere: kept as written, in their place.
            "barcode" => {
                let transform = b.fp.transform;
                let barcode = parse_pcb_barcode(child, ctx, Some(&transform))?;
                let key = ctx.alloc_id(barcode.uuid);
                b.drawings
                    .push((key, BoardItem::Barcode(Box::new(barcode))));
            }
            "image" => {
                let image = parse_pcb_reference_image(child, ctx)?;
                let key = ctx.alloc_id(image.uuid);
                b.drawings
                    .push((key, BoardItem::ReferenceImage(Box::new(image))));
            }
            "table" => {
                let flipped = b.fp.is_flipped();
                let table = parse_pcb_table(child, ctx, Some(flipped))?;
                let key = ctx.alloc_id(table.uuid);
                b.drawings.push((key, BoardItem::Table(Box::new(table))));
            }
            "dimension" => {
                let transform = b.fp.transform;
                match parse_pcb_dimension(child, ctx, Some(&transform))? {
                    Some(dim) => {
                        let key = ctx.alloc_id(dim.text.uuid);
                        b.drawings.push((key, BoardItem::Dimension(Box::new(dim))));
                    }
                    // A dimension in the format before 6.0 stays raw.
                    None => b.fp.raw.push((index, child.clone())),
                }
            }
            "model" => parse_model(a, section, &mut b.fp)?,
            "embedded_fonts" => b.fp.embedded_fonts = parse_bool(a, section)?,
            "embedded_files" => parse_embedded_files(a, section, &mut b.fp)?,
            "component_classes" => {
                let mut names = Vec::new();
                for class in a {
                    match class.head() {
                        Some("class") => {
                            let c = class.children();
                            names.push(symbol_or_number(c.first(), section, "class name")?);
                            end(c, 1, section)?;
                        }
                        Some(_) => return Err(bad(section, "expecting class")),
                        None => return Err(bad(section, "expecting (")),
                    }
                }
                // A single class stands alone; several make an effective class whose
                // constituents are sorted by name. Either way a name counts once.
                names.sort();
                names.dedup();
                b.fp.component_classes = names;
            }
            "variant" => parse_footprint_variant(a, section, &mut b.fp)?,
            "custom_property" => parse_custom_property(a, &mut b.fp.custom_properties, section)?,
            _ => return Err(bad(section, expecting())),
        }
    }

    // `FixUpPadsForBoard`: a footprint whose inner layers follow the board's puts its plated
    // pads on every copper layer the board has.
    if b.fp.stackup_mode == FootprintStackup::ExpandInnerLayers {
        let board_copper = cu_mask(ctx.copper_layer_count);
        for (_, item) in &mut b.pads {
            if let BoardItem::Pad(pad) = item
                && pad.attribute() == PadAttrib::Pth
            {
                let layers = pad.layer_set() | board_copper;
                pad.set_layer_set(layers);
            }
        }
    }

    // In legacy files the lack of attributes indicated a through-hole component which was by
    // default excluded from pos files. However there was a hack to look for SMD pads and
    // consider those "mislabeled through-hole components" and therefore include them in
    // place files. We probably don't want to get into that game so we'll just include them
    // by default and let the user change it if required.
    if ctx.version < 20200826 && attributes == 0 {
        attributes |= FP_THROUGH_HOLE;
    }

    if ctx.version <= LEGACY_NET_TIES && b.fp.keywords.starts_with("net tie") {
        let numbers: Vec<&str> = b
            .pads
            .iter()
            .filter_map(|(_, item)| match item {
                BoardItem::Pad(pad) => Some(pad.number.as_str()),
                _ => None,
            })
            .collect();
        let group = numbers.join(", ");
        if !group.is_empty() {
            b.fp.net_tie_pad_groups.push(group);
        }
    }

    b.fp.attributes = attributes;
    b.fp.fpid = fpid;

    // Mandatory fields the file never mentioned get their keys last.
    let mut owned = Vec::new();
    for slot in b.fields {
        let key = match slot.key {
            Some(key) => key,
            None => ctx.alloc_id(slot.field.text.uuid),
        };
        b.fp.fields.push(key);
        owned.push(ParsedItem {
            id: key,
            item: BoardItem::Field(Box::new(slot.field)),
            owned: Vec::new(),
        });
    }
    for (key, item) in b.pads {
        b.fp.pads.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    for (key, item) in b.zones {
        b.fp.zones.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    for (key, item) in b.points {
        b.fp.points.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    for (key, item) in b.groups {
        b.fp.groups.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    for (key, item) in b.constraints {
        b.fp.constraints.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    for (key, item) in b.drawings {
        b.fp.drawings.push(key);
        owned.push(ParsedItem {
            id: key,
            item,
            owned: Vec::new(),
        });
    }
    Ok(ParsedItem {
        id,
        item: BoardItem::Footprint(Box::new(b.fp)),
        owned,
    })
}

fn expecting() -> &'static str {
    "expecting at, descr, locked, placed, tedit, tstamp, uuid, variant, autoplace_cost90, autoplace_cost180, attr, clearance, embedded_files, fp_arc, fp_circle, fp_curve, fp_line, fp_poly, fp_rect, fp_text, pad, group, generator, model, path, solder_mask_margin, solder_paste_margin, solder_paste_margin_ratio, tags, thermal_gap, version, zone, zone_connect, component_classes, or custom_property"
}

/// In pre-9.0 files a margin or clearance of 0 meant inherit.
fn inherit_zero(value: i32, version: u32) -> Option<i32> {
    if version <= 20240201 && value == 0 {
        None
    } else {
        Some(value)
    }
}

/// `KIID_PATH( string )` then `AsString`: each step a UUID. A step that isn't one keeps its
/// text, where KiCad would make up a random UUID.
fn kiid_path(text: &str) -> Vec<String> {
    text.split('/')
        .filter(|s| !s.is_empty())
        .map(|step| Kiid::parse(step).map_or_else(|| step.to_string(), |k| k.as_string()))
        .collect()
}

/// `(transform (translate x y) (rotate a) (scale sx sy))`.
fn parse_transform(
    args: &[Node],
    section: &str,
) -> Result<(Vector2I, EdaAngle, (f64, f64)), ReadError> {
    let mut translate = Vector2I::default();
    let mut rotate = EdaAngle::ANGLE_0;
    let mut scale = (1.0, 1.0);
    for child in args {
        let (head, a) = child_list(child, section)?;
        match head {
            "translate" => {
                translate = Vector2I::new(
                    units(a.first(), section, "translate X")?,
                    units(a.get(1), section, "translate Y")?,
                );
                end(a, 2, section)?;
            }
            "rotate" => {
                rotate = EdaAngle(double(a.first(), section, "rotate angle")?);
                end(a, 1, section)?;
            }
            "scale" => {
                let mut sx = double(a.first(), section, "scale X")?;
                let mut sy = double(a.get(1), section, "scale Y")?;
                // Guard against corrupt files: a zero, negative, or non-finite scale would
                // make the footprint transform degenerate.
                if !sx.is_finite() || sx <= 0.0 {
                    sx = 1.0;
                }
                if !sy.is_finite() || sy <= 0.0 {
                    sy = 1.0;
                }
                scale = (sx, sy);
                end(a, 2, section)?;
            }
            _ => return Err(bad(section, "expecting translate, rotate, or scale")),
        }
    }
    Ok((translate, rotate, scale))
}

/// The `property` branch of `parseFOOTPRINT_unchecked`.
fn parse_property(args: &[Node], ctx: &mut ReadContext, b: &mut Building) -> Result<(), ReadError> {
    let section = SECTION;
    let name = symbol(args.first(), section, "property name")?;
    let value = symbol(args.get(1), section, "property value")?;
    let rest = args.get(2..).unwrap_or(&[]);

    // Prior to PCB fields, we used to use properties for special values instead of using
    // (keyword_example "value").
    if ctx.version < 20230620 {
        // Skip legacy non-field properties sent from symbols that should not be kept in
        // footprints.
        match name.as_str() {
            "ki_keywords" | "ki_locked" => return end(args, 2, section),
            // Description from symbol (not the footprint library description stored in
            // (descr)) used to be stored as a reserved key value.
            "ki_description" => {
                b.field_by_id(FieldId::Description).field.text.text.text = value;
                return end(args, 2, section);
            }
            // Sheet file and name used to be stored as properties invisible to the user.
            "Sheetfile" | "Sheet file" => {
                b.fp.sheetfile = value;
                return end(args, 2, section);
            }
            "Sheetname" | "Sheet name" => {
                b.fp.sheetname = value;
                return end(args, 2, section);
            }
            _ => {}
        }
    }

    let fp_transform = b.fp.transform;
    let fp_layer = b.fp.layer;
    // Hide the field by default if it is a legacy field that did not have text effects
    // applied, since hide is a negative effect.
    let visible = ctx.version >= 20230620;

    // 8.0.0rc3 had a bug where these properties were mistakenly added to the footprint as
    // fields; they set the filters and are otherwise dropped. Until V9 footprints had a
    // Footprint field duplicating the LIB_ID, which is read and dropped too.
    if name == "ki_fp_filters" || name == "Footprint" {
        if name == "ki_fp_filters" {
            b.fp.filters = value.clone();
        }
        let id = if name == "Footprint" {
            FieldId::Footprint
        } else {
            FieldId::User
        };
        let mut unused = Field {
            text: Text::new_in_footprint(false),
            id,
            name: String::new(),
            ordinal: 0,
        };
        unused.text.text.visible = visible;
        let effects =
            parse_pcb_text_effects(rest, &mut unused.text, ctx, Parent::Footprint, section)?;
        place_footprint_text(&mut unused.text, &effects, &fp_transform, ctx.version);
        return Ok(());
    }

    let mut new_field = false;
    if b.field_named(&name).is_none() {
        let ordinal = b.next_field_ordinal();
        let mut text = Text::new_in_footprint(false);
        text.layer = if fp_layer == PcbLayerId::F_CU {
            PcbLayerId::F_FAB
        } else {
            PcbLayerId::B_FAB
        };
        b.fields.push(FieldSlot {
            key: None,
            field: Field {
                text,
                id: FieldId::User,
                name: name.clone(),
                ordinal,
            },
        });
        new_field = true;
    }
    let version = ctx.version;
    let slot = b
        .field_named(&name)
        .ok_or_else(|| bad(section, "expecting a field"))?;
    slot.field.text.text.text = value;
    slot.field.text.text.visible = visible;
    let effects =
        parse_pcb_text_effects(rest, &mut slot.field.text, ctx, Parent::Footprint, section)?;
    place_footprint_text(&mut slot.field.text, &effects, &fp_transform, version);

    // Fields too old to carry effects have no style of their own, so give them the board's.
    // A file that did carry effects has said all it means to say.
    if new_field && !effects.saw_effects {
        style_from_settings(&mut slot.field.text, ctx);
    }
    if slot.key.is_none() {
        slot.key = Some(ctx.alloc_id(slot.field.text.uuid));
    }
    Ok(())
}

/// The `fp_text` branch of `parseFOOTPRINT_unchecked`, with `parsePCB_TEXT`'s footprint
/// handling: reference and value replace the mandatory fields, a hidden user text becomes a
/// user field, and anything else is a drawing.
fn parse_fp_text(node: &Node, ctx: &mut ReadContext, b: &mut Building) -> Result<(), ReadError> {
    let parsed = parse_pcb_text(node, ctx, Parent::Footprint)?;
    let mut text = parsed.text;
    let fp_transform = b.fp.transform;
    place_footprint_text(&mut text, &parsed.effects, &fp_transform, ctx.version);

    let kind = parsed.fp_kind.unwrap_or(FpTextKind::User);
    let id = match kind {
        FpTextKind::Reference => FieldId::Reference,
        FpTextKind::Value => FieldId::Value,
        // Convert hidden footprint text (which is no longer supported) into a hidden field.
        FpTextKind::User if !text.text.visible => {
            let name = user_field_name(b.fields.len());
            let ordinal = b.next_field_ordinal();
            let key = ctx.alloc_id(text.uuid);
            b.fields.push(FieldSlot {
                key: Some(key),
                field: Field {
                    text,
                    id: FieldId::User,
                    name,
                    ordinal,
                },
            });
            return Ok(());
        }
        FpTextKind::User => {
            let key = ctx.alloc_id(text.uuid);
            b.drawings.push((key, BoardItem::Text(Box::new(text))));
            return Ok(());
        }
    };
    let slot = b.field_by_id(id);
    slot.field.text = text;
    if slot.key.is_none() {
        slot.key = Some(ctx.alloc_id(slot.field.text.uuid));
    }
    Ok(())
}

/// `(units (unit (name "A") (pins "1" "2" ...)) ...)`. Unknown entries are skipped.
fn parse_units(args: &[Node], section: &str) -> Result<Vec<FpUnitInfo>, ReadError> {
    let mut units = Vec::new();
    for entry in args {
        if entry.head() != Some("unit") {
            continue;
        }
        let mut info = FpUnitInfo::default();
        for part in entry.children() {
            match part.head() {
                Some("name") => {
                    let c = part.children();
                    info.name = symbol_or_number(c.first(), section, "unit name")?;
                    end(c, 1, section)?;
                }
                Some("pins") => {
                    for pin in part.children() {
                        match pin {
                            Node::Str(s) | Node::Number(s) => info.pins.push(s.clone()),
                            _ => return Err(bad(section, "expecting pin number")),
                        }
                    }
                }
                _ => {}
            }
        }
        units.push(info);
    }
    Ok(units)
}

/// `parseFootprintStackup`.
fn parse_footprint_stackup(
    args: &[Node],
    ctx: &ReadContext,
    fp: &mut Footprint,
) -> Result<(), ReadError> {
    let section = SECTION;
    let mut layers = LayerSet::new();
    for child in args {
        let (head, a) = child_list(child, section)?;
        if head != "layer" {
            return Err(bad(section, "expecting layer"));
        }
        let name = symbol_or_number(a.first(), section, "layer name")?;
        match ctx.look_up_fixed_layer(&name) {
            Some(layer) => layers.set(layer),
            None => return Err(bad(section, "expecting layer name")),
        }
        end(a, 1, section)?;
    }

    // Check that the copper layers are sensible and contiguous.
    let got_cu = LayerSet(layers.0 & LayerSet::all_cu_mask().0);
    let count = got_cu.0.count_ones() as usize;
    if !count.is_multiple_of(2) {
        return Err(bad(
            section,
            format!("Invalid stackup in footprint: odd number of copper layers ({count})."),
        ));
    }
    if got_cu != all_cu_mask(count) {
        return Err(bad(
            section,
            "Invalid stackup in footprint: copper layers are not contiguous.",
        ));
    }
    let tech = LayerSet::from_layers(&[
        PcbLayerId::B_ADHES,
        PcbLayerId::F_ADHES,
        PcbLayerId::B_PASTE,
        PcbLayerId::F_PASTE,
        PcbLayerId::B_SILKS,
        PcbLayerId::F_SILKS,
        PcbLayerId::B_MASK,
        PcbLayerId::F_MASK,
        PcbLayerId::B_CRTYD,
        PcbLayerId::F_CRTYD,
        PcbLayerId::B_FAB,
        PcbLayerId::F_FAB,
    ]);
    if layers.0 & tech.0 != 0 {
        return Err(bad(
            section,
            "Invalid stackup in footprint: technology layers are implicit in footprints and should not be specified in the stackup.",
        ));
    }
    // Set the mode first, so that the layer count is unlocked if needed.
    fp.set_stackup_mode(FootprintStackup::CustomLayers);
    fp.stackup_layers = layers;
    Ok(())
}

/// `LSET::AllCuMask( count )`: the outer layers and the inner ones between.
pub(crate) fn all_cu_mask(count: usize) -> LayerSet {
    if count >= 32 {
        return LayerSet::all_cu_mask();
    }
    if count == 0 {
        return LayerSet::new();
    }
    let mut mask = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    for n in 0..count.saturating_sub(2) {
        mask.set(PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32));
    }
    mask
}

/// `parseFootprintVariant`.
fn parse_footprint_variant(
    args: &[Node],
    section: &str,
    fp: &mut Footprint,
) -> Result<(), ReadError> {
    let mut name = String::new();
    let (mut dnp, mut bom, mut sim, mut pos) = (None, None, None, None);
    let mut fields = Vec::new();
    for child in args {
        let (head, a) = child_list(child, section)?;
        match head {
            "name" => {
                name = symbol(a.first(), section, "variant name")?;
                end(a, 1, section)?;
            }
            "dnp" => dnp = Some(maybe_absent_bool(child, true, section)?),
            "exclude_from_bom" => bom = Some(maybe_absent_bool(child, true, section)?),
            "exclude_from_sim" => sim = Some(maybe_absent_bool(child, true, section)?),
            "exclude_from_pos_files" => pos = Some(maybe_absent_bool(child, true, section)?),
            "field" => {
                let (mut field_name, mut field_value) = (String::new(), String::new());
                for part in a {
                    let (head, p) = child_list(part, section)?;
                    match head {
                        "name" => field_name = symbol(p.first(), section, "field name")?,
                        "value" => field_value = symbol(p.first(), section, "field value")?,
                        _ => return Err(bad(section, "expecting name or value")),
                    }
                    end(p, 1, section)?;
                }
                if !field_name.is_empty() {
                    fields.push((field_name, field_value));
                }
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting name, dnp, exclude_from_bom, exclude_from_sim, exclude_from_pos_files, or field",
                ));
            }
        }
    }
    let Some(variant) = fp.add_variant(&name) else {
        return Ok(());
    };
    if let Some(v) = dnp {
        variant.dnp = v;
    }
    if let Some(v) = bom {
        variant.excluded_from_bom = v;
    }
    if let Some(v) = sim {
        variant.excluded_from_sim = v;
    }
    if let Some(v) = pos {
        variant.excluded_from_pos_files = v;
    }
    for (name, value) in fields {
        variant.fields.insert(name, value);
    }
    Ok(())
}

/// Three numbers of an `(xyz x y z)` node.
fn parse_xyz(args: &[Node], section: &str) -> Result<[f64; 3], ReadError> {
    match args {
        [xyz] if xyz.head() == Some("xyz") => {
            let c = xyz.children();
            let v = [
                double(c.first(), section, "x value")?,
                double(c.get(1), section, "y value")?,
                double(c.get(2), section, "z value")?,
            ];
            end(c, 3, section)?;
            Ok(v)
        }
        _ => Err(bad(section, "expecting xyz")),
    }
}

/// The `model` branch: an extruded body, `(model (type extruded) ...)`, or a model file,
/// `parse3DModel`.
fn parse_model(args: &[Node], section: &str, fp: &mut Footprint) -> Result<(), ReadError> {
    match args.first() {
        Some(Node::List(_)) => parse_extruded_body(args, section, fp),
        Some(first) => {
            let mut model = Model3D {
                filename: atom(first).unwrap_or("").to_string(),
                ..Model3D::default()
            };
            for child in &args[1..] {
                // In older files, the hide token appears bare, and indicates hide==true.
                if matches!(child, Node::Symbol(s) if s == "hide") {
                    model.show = false;
                    continue;
                }
                let (head, a) = child_list(child, section)?;
                match head {
                    // Prior to KiCad v5, model offset was designated by "at", and the units
                    // were in inches.
                    "at" => {
                        let v = parse_xyz(a, section)?;
                        let inch = f64::from(25.4f32);
                        model.offset = [v[0] * inch, v[1] * inch, v[2] * inch];
                    }
                    "hide" => model.show = !maybe_absent_bool(child, true, section)?,
                    "opacity" => {
                        model.opacity = double(a.first(), section, "opacity value")?;
                        end(a, 1, section)?;
                    }
                    "offset" => model.offset = parse_xyz(a, section)?,
                    "scale" => model.scale = parse_xyz(a, section)?,
                    "rotate" => model.rotation = parse_xyz(a, section)?,
                    _ => {
                        return Err(bad(
                            section,
                            "expecting at, hide, opacity, offset, scale, or rotate",
                        ));
                    }
                }
            }
            // `Add3DModel` keeps only a model with a file name.
            if !model.filename.is_empty() {
                fp.models.push(model);
            }
            Ok(())
        }
        None => Err(bad(section, "expecting a model")),
    }
}

/// `(model (type extruded) ...)`: the footprint's one extruded body.
fn parse_extruded_body(args: &[Node], section: &str, fp: &mut Footprint) -> Result<(), ReadError> {
    match args.first().map(|n| (n.head(), n.children())) {
        Some((Some("type"), [Node::Symbol(kind)])) if kind == "extruded" => {}
        Some((Some("type"), _)) => return Err(bad(section, "expecting extruded")),
        _ => return Err(bad(section, "expecting type")),
    }
    let body = fp.body.get_or_insert_with(ExtrudedBody::default);
    for child in &args[1..] {
        let (head, a) = child_list(child, section)?;
        match head {
            "hide" => body.show = !maybe_absent_bool(child, true, section)?,
            "uuid" => body.uuid = parse_uuid(a, section)?,
            "overall_height" => {
                body.height = units(a.first(), section, "overall height")?;
                end(a, 1, section)?;
            }
            "body_pcb_gap" => {
                body.standoff = units(a.first(), section, "body pcb gap")?;
                end(a, 1, section)?;
            }
            "layer" => {
                let name = symbol(a.first(), section, "layer")?;
                body.layer = match name.as_str() {
                    "auto" => BodyLayer::Auto,
                    "pad_bbox" => BodyLayer::PadBbox,
                    other => match PcbLayerId::name_to_layer(other) {
                        n if n >= 0 => BodyLayer::Layer(PcbLayerId(n)),
                        _ => body.layer,
                    },
                };
                end(a, 1, section)?;
            }
            "material" => {
                let name = symbol(a.first(), section, "material")?;
                body.material = match name.as_str() {
                    "matte" => ExtrusionMaterial::Matte,
                    "metal" => ExtrusionMaterial::Metal,
                    "copper" => ExtrusionMaterial::Copper,
                    _ => ExtrusionMaterial::Plastic,
                };
                end(a, 1, section)?;
            }
            "color" => {
                let first = symbol_or_number(a.first(), section, "color")?;
                if first == "unspecified" {
                    body.color = None;
                    end(a, 1, section)?;
                } else {
                    body.color = Some(Color4 {
                        r: double(a.first(), section, "red")?,
                        g: double(a.get(1), section, "green")?,
                        b: double(a.get(2), section, "blue")?,
                        a: double(a.get(3), section, "alpha")?,
                    });
                    end(a, 4, section)?;
                }
            }
            "offset" => body.offset = parse_xyz(a, section)?,
            "scale" => body.scale = parse_xyz(a, section)?,
            "rotate" => body.rotation = parse_xyz(a, section)?,
            _ => {
                return Err(bad(
                    section,
                    "expecting hide, uuid, overall_height, body_pcb_gap, layer, material, color, offset, scale, or rotate",
                ));
            }
        }
    }
    Ok(())
}

/// `EMBEDDED_FILES_PARSER::ParseEmbedded`. Files are kept by name; a later file with a name
/// already taken doesn't replace it, as `AddFile` doesn't.
fn parse_embedded_files(args: &[Node], section: &str, fp: &mut Footprint) -> Result<(), ReadError> {
    for file_node in args {
        let (head, parts) = child_list(file_node, section)?;
        if head != "file" {
            return Err(bad(section, "expecting file"));
        }
        let mut file: Option<EmbeddedFile> = None;
        for part in parts {
            let (head, a) = child_list(part, section)?;
            match head {
                "name" => {
                    file = Some(EmbeddedFile {
                        name: symbol_or_number(a.first(), section, "name")?,
                        ..EmbeddedFile::default()
                    });
                    end(a, 1, section)?;
                }
                "type" => {
                    let f = file
                        .as_mut()
                        .ok_or_else(|| bad(section, "expecting name"))?;
                    f.file_type = match a.first() {
                        Some(Node::Symbol(s)) => match s.as_str() {
                            "datasheet" => EmbeddedFileType::Datasheet,
                            "font" => EmbeddedFileType::Font,
                            "model" => EmbeddedFileType::Model,
                            "worksheet" => EmbeddedFileType::Worksheet,
                            "other" => EmbeddedFileType::Other,
                            _ => {
                                return Err(bad(
                                    section,
                                    "expecting datasheet, font, model, worksheet or other",
                                ));
                            }
                        },
                        _ => {
                            return Err(bad(
                                section,
                                "expecting datasheet, font, model, worksheet or other",
                            ));
                        }
                    };
                    end(a, 1, section)?;
                }
                "checksum" => {
                    let f = file
                        .as_mut()
                        .ok_or_else(|| bad(section, "expecting name"))?;
                    f.checksum = symbol(a.first(), section, "checksum data")?;
                    end(a, 1, section)?;
                }
                // A `(data)` with nothing in it comes from a bug in the 9.0.0 writer. Data
                // between bars can't reach here: the lexer doesn't read them.
                "data" => {
                    let f = file
                        .as_mut()
                        .ok_or_else(|| bad(section, "expecting name"))?;
                    for chunk in a {
                        f.data.push_str(atom(chunk).unwrap_or(""));
                    }
                }
                _ => return Err(bad(section, "expecting checksum, data or name")),
            }
        }
        if let Some(f) = file {
            fp.embedded_files.entry(f.name.clone()).or_insert(f);
        }
    }
    Ok(())
}

/// `LSET::AllCuMask( count )`: F.Cu, the first `count - 2` inner layers and B.Cu.
fn cu_mask(count: usize) -> LayerSet {
    let count = count.clamp(2, 32);
    let mut set = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    for n in 0..count - 2 {
        set.set(PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32));
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, version: u32) -> (Footprint, Vec<ParsedItem>) {
        let node = lf_sexpr::parse(text).unwrap();
        let mut ctx = ReadContext::new(version, &node);
        let parsed = parse_footprint(&node, &mut ctx).unwrap();
        match parsed.item {
            BoardItem::Footprint(fp) => (*fp, parsed.owned),
            other => panic!("{other:?}"),
        }
    }

    fn field<'a>(owned: &'a [ParsedItem], name: &str) -> &'a Field {
        owned
            .iter()
            .find_map(|p| match &p.item {
                BoardItem::Field(f) if f.name() == name => Some(&**f),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no field {name}"))
    }

    #[test]
    fn mandatory_fields_are_always_there() {
        let (fp, owned) = read("(footprint \"Lib:Part\" (layer \"F.Cu\"))", 20261031);
        assert_eq!(fp.fpid.format(), "Lib:Part");
        let names: Vec<String> = owned
            .iter()
            .map(|p| match &p.item {
                BoardItem::Field(f) => f.name(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(names, ["Reference", "Value", "Datasheet", "Description"]);
        assert!(!field(&owned, "Datasheet").text.text.visible);
        assert_eq!(fp.fields.len(), 4);
    }

    #[test]
    fn legacy_text_is_moved_into_the_library_frame() {
        // A 20260206 footprint at (10, 20) turned 90 degrees: its text's position is relative
        // to the footprint but not turned with it, and its angle is the board angle.
        let (_, owned) = read(
            "(footprint \"X\" (layer \"F.Cu\") (at 10 20 90) (property \"Reference\" \"R1\" (at 1 2 90) (layer \"F.SilkS\") (effects (font (size 1 1)))))",
            20260206,
        );
        let r = field(&owned, "Reference");
        // The unturned offset is the library position.
        assert_eq!(r.text.text.pos, Vector2I::new(1_000_000, 2_000_000));
        assert_eq!(r.text.text.attributes.angle, EdaAngle(0.0));
        let t = TransformTrs {
            translate: Vector2I::new(10_000_000, 20_000_000),
            rotate: EdaAngle(90.0),
            ..TransformTrs::default()
        };
        // What the file will say: the same relative offset and absolute angle.
        assert_eq!(
            r.text.fp_text_pos(&t),
            Vector2I::new(12_000_000, 19_000_000)
        );
        assert_eq!(
            r.text.fp_relative_pos(&t),
            Vector2I::new(1_000_000, 2_000_000)
        );
        assert_eq!(r.text.fp_text_angle(&t), EdaAngle(90.0));
    }

    #[test]
    fn current_text_is_already_in_the_library_frame() {
        let (_, owned) = read(
            "(footprint \"X\" (layer \"F.Cu\") (transform (translate 10 20) (rotate 90) (scale 1 1)) (property \"Reference\" \"R1\" (at 1 2 180) (layer \"F.SilkS\") (effects (font (size 1 1)))))",
            20261031,
        );
        let r = field(&owned, "Reference");
        assert_eq!(r.text.text.pos, Vector2I::new(1_000_000, 2_000_000));
        assert_eq!(r.text.text.attributes.angle, EdaAngle(90.0));
    }

    #[test]
    fn hidden_user_text_becomes_a_field() {
        let (fp, owned) = read(
            "(footprint \"X\" (layer \"F.Cu\") (fp_text user \"note\" (at 0 0) (layer \"F.Fab\") (hide yes) (effects (font (size 1 1)))) (fp_text user \"shown\" (at 0 0) (layer \"F.Fab\") (effects (font (size 1 1)))))",
            20261031,
        );
        let f = field(&owned, "Field4");
        assert_eq!(f.text.text.text, "note");
        assert!(!f.text.text.visible);
        assert_eq!(f.ordinal, 42);
        assert_eq!(fp.fields.len(), 5);
        assert_eq!(fp.drawings.len(), 1);
    }

    #[test]
    fn filters_and_the_footprint_field_are_not_fields() {
        let (fp, owned) = read(
            "(footprint \"X\" (layer \"F.Cu\") (property \"ki_fp_filters\" \"R_*\") (property \"Footprint\" \"X\") (property \"MPN\" \"123\"))",
            20261031,
        );
        assert_eq!(fp.filters, "R_*");
        assert_eq!(fp.fields.len(), 5);
        let mpn = field(&owned, "MPN");
        assert_eq!(mpn.text.layer, PcbLayerId::F_FAB);
        assert!(mpn.text.text.visible);
    }

    #[test]
    fn legacy_zero_margins_inherit() {
        let (fp, _) = read(
            "(footprint \"X\" (layer \"F.Cu\") (solder_mask_margin 0) (clearance 0.1))",
            20240201,
        );
        assert_eq!(fp.local_solder_mask_margin, None);
        assert_eq!(fp.local_clearance, Some(100_000));
        let (fp, _) = read(
            "(footprint \"X\" (layer \"F.Cu\") (solder_mask_margin 0))",
            20240202,
        );
        assert_eq!(fp.local_solder_mask_margin, Some(0));
    }

    #[test]
    fn stackups_must_be_contiguous_copper() {
        let node =
            lf_sexpr::parse("(footprint \"X\" (stackup (layer \"F.Cu\") (layer \"In2.Cu\")))")
                .unwrap();
        let mut ctx = ReadContext::new(20261031, &node);
        assert!(parse_footprint(&node, &mut ctx).is_err());
        let (fp, _) = read(
            "(footprint \"X\" (stackup (layer \"F.Cu\") (layer \"B.Cu\")))",
            20261031,
        );
        assert_eq!(fp.stackup_mode, FootprintStackup::CustomLayers);
        assert_eq!(
            fp.stackup_layers,
            LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU])
        );
    }

    #[test]
    fn keys_go_to_the_owner_first() {
        let fp_id = "00000000-0000-0000-0000-000000000001";
        let text = format!(
            "(footprint \"X\" (uuid \"{fp_id}\") (property \"Reference\" \"R1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000002\") (effects (font (size 1 1)))) (fp_line (start 0 0) (end 1 1) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000003\")))"
        );
        let node = lf_sexpr::parse(&text).unwrap();
        let mut ctx = ReadContext::new(20261031, &node);
        let parsed = parse_footprint(&node, &mut ctx).unwrap();
        assert_eq!(parsed.id, Kiid::parse(fp_id).unwrap());
        let keys: Vec<ItemId> = parsed.owned.iter().map(|p| p.id).collect();
        assert_eq!(keys.len(), 5);
        assert_eq!(keys[0].as_string(), "00000000-0000-0000-0000-000000000002");
        assert_eq!(keys[4].as_string(), "00000000-0000-0000-0000-000000000003");
    }
}
