// Ported from KiCad: pcbnew/board_item.cpp, pcbnew/board_connected_item.cpp, pcbnew/pcb_track.cpp, pcbnew/pad.cpp, pcbnew/footprint.cpp, pcbnew/pcb_shape.cpp, common/eda_shape.cpp, pcbnew/zone.cpp, common/eda_text.cpp, pcbnew/pcb_text.cpp, pcbnew/pcb_field.cpp (the property descriptions each registers with PROPERTY_MANAGER), common/properties/property_mgr.cpp (CLASS_DESC::collectPropsRecur: a base class's properties come first, and a replaced property keeps its base's place) @ 2608f6001b
// Deliberate differences: a read-only list of the properties a board file sets, not the editable property grid: each type gives the properties KiCad's panel shows for it that the board model holds, in the order its classes register them, with KiCad's groups flattened into that order. Properties that need DRC, connectivity, the project's net classes or a user interface setting (colours, teardrops, post-machining, backdrills, simulation) are left out. Values are strings: lengths and coordinates in millimetres in the caller's frame, angles in degrees, flags as `true` or `false`, choices with KiCad's display names.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item properties, as KiCad's Properties panel lists them.

use lf_board::eda_text::{HorizAlign, VertAlign};
use lf_board::padstack::DrillShape;
use lf_board::{
    ArrowDirection, Board, BoardItem, ConstraintAnchor, ConstraintType, DimUnits, Dimension,
    DimensionKind, EdaText, FillMode, Footprint, ItemId, LineStyle, Pad, PadAttrib, PadShape,
    PcbLayerId, Shape, ShapeKind, Text, Track, Via, ViaType, Zone,
};
use lf_geom::{EdaAngle, IU_PER_MM, TransformTrs, Vector2I};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::ResolvedFrame;
use crate::geometry::owner_footprint;

/// One property: its name as KiCad's panel shows it, its value, and the value's unit (`mm`
/// or `deg`) when it has one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Property {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// A number with no more than six decimals and no trailing zeros.
fn number(v: f64) -> String {
    let mut s = format!("{v:.6}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_string() } else { s }
}

/// The list being built, in the frame.
struct Props<'a> {
    frame: &'a ResolvedFrame,
    list: Vec<Property>,
}

impl Props<'_> {
    fn add(&mut self, name: &str, value: impl Into<String>, unit: Option<&str>) {
        self.list.push(Property {
            name: name.to_string(),
            value: value.into(),
            unit: unit.map(str::to_string),
        });
    }

    fn text(&mut self, name: &str, value: impl Into<String>) {
        self.add(name, value, None);
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.add(name, value.to_string(), None);
    }

    fn length(&mut self, name: &str, iu: f64) {
        self.add(name, number(iu / IU_PER_MM), Some("mm"));
    }

    fn angle(&mut self, name: &str, a: EdaAngle) {
        let deg = self.frame.angle_to_frame(a);
        self.add(name, number(deg), Some("deg"));
    }

    /// An `X` and `Y` pair of a board point, in the frame.
    fn point(&mut self, x_name: &str, y_name: &str, p: Vector2I) {
        let q = self.frame.to_frame(p);
        self.add(x_name, number(q.x), Some("mm"));
        self.add(y_name, number(q.y), Some("mm"));
    }

    fn layer(&mut self, name: &str, layer: PcbLayerId) {
        self.text(name, layer.name());
    }

    fn net(&mut self, net: &Option<String>) {
        self.text("Net", net.clone().unwrap_or_default());
    }
}

/// An item's properties in KiCad's Properties panel order for its type. Empty when the board
/// has no item with that id.
pub fn item_properties(board: &Board, id: &ItemId, frame: &ResolvedFrame) -> Vec<Property> {
    let mut p = Props {
        frame,
        list: Vec::new(),
    };
    let Some(item) = board.item(id) else {
        return p.list;
    };
    let fp = match item {
        BoardItem::Footprint(_) | BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => {
            None
        }
        _ => owner_footprint(board, id),
    };
    let t = fp.map(|f| &f.transform);
    match item {
        BoardItem::Track(track) => track_props(&mut p, track),
        BoardItem::Arc(arc) => track_props(&mut p, &arc.track),
        BoardItem::Via(via) => via_props(&mut p, board, via),
        BoardItem::Pad(pad) => pad_props(&mut p, pad, fp),
        BoardItem::Footprint(fp) => footprint_props(&mut p, board, fp),
        BoardItem::Shape(shape) => shape_props(&mut p, shape, t),
        BoardItem::Text(text) => text_props(&mut p, text, t),
        BoardItem::Field(field) => text_props(&mut p, &field.text, t),
        BoardItem::Zone(zone) => zone_props(&mut p, zone),
        BoardItem::TextBox(tb) => {
            p.layer("Layer", tb.shape.layer);
            p.flag("Locked", tb.locked);
            eda_text_props(&mut p, &tb.text, None);
            p.flag("Border", tb.border);
            p.flag("Knockout", tb.knockout);
        }
        BoardItem::Table(table) => {
            p.layer("Layer", table.layer);
            p.flag("Locked", table.locked);
            p.text("Columns", table.col_count.to_string());
            p.text("Rows", table.row_count().to_string());
        }
        BoardItem::DrillChart(chart) => {
            p.layer("Layer", chart.table.layer);
            p.flag("Locked", chart.table.locked);
        }
        BoardItem::Dimension(dim) => {
            p.point("Position X", "Position Y", dim.board_start(t));
            p.layer("Layer", dim.text.layer);
            p.flag("Locked", dim.text.locked);
            dimension_props(&mut p, board, dim);
        }
        BoardItem::Point(point) => {
            p.point("Position X", "Position Y", point.position(t));
            p.layer("Layer", point.layer);
            p.length("Size", f64::from(point.size));
        }
        BoardItem::Target(target) => {
            p.point("Position X", "Position Y", target.pos);
            p.layer("Layer", target.layer);
            p.length("Size", f64::from(target.size));
            p.length("Line Width", f64::from(target.width));
            p.text("Shape", if target.shape == 0 { "Plus" } else { "Cross" });
        }
        BoardItem::Barcode(barcode) => {
            p.point("Position X", "Position Y", barcode.position(t));
            p.layer("Layer", barcode.layer);
            p.flag("Locked", barcode.locked);
            p.angle("Orientation", barcode.angle(t));
            p.text("Text", barcode.text.clone());
            p.length("Width", f64::from(barcode.width));
            p.length("Height", f64::from(barcode.height));
            p.flag("Show Text", barcode.show_text);
            p.flag("Knockout", barcode.knockout);
        }
        BoardItem::ReferenceImage(image) => {
            p.point("Position X", "Position Y", image.pos);
            p.layer("Layer", image.layer);
            p.flag("Locked", image.locked);
            p.angle("Orientation", image.orientation);
            p.text("Scale", number(image.scale));
            p.text("Opacity", number(image.opacity));
        }
        BoardItem::Group(group) => {
            p.flag("Locked", group.locked);
            p.text("Name", group.name.clone());
        }
        BoardItem::Generator(generator) => {
            p.layer("Layer", generator.layer);
            p.flag("Locked", generator.locked);
            p.text("Type", generator.name());
        }
        BoardItem::DrillMap(map) => {
            p.layer("Layer", map.layer);
            p.flag("Locked", map.locked);
        }
        BoardItem::Constraint(constraint) => {
            p.text("Type", constraint.constraint_type.token());
            if let Some(value) = constraint.value {
                p.text("Value", number(value));
            }
            p.flag("Driving", constraint.driving);
        }
    }
    p.list
}

/// `PCB_TRACK`: `Start X` and `Start Y` replace the base position.
fn track_props(p: &mut Props, track: &Track) {
    p.point("Start X", "Start Y", track.start);
    p.layer("Layer", track.layer);
    p.flag("Locked", track.locked);
    p.net(&track.net);
    p.length("Width", f64::from(track.width));
    p.point("End X", "End Y", track.end);
    if track.layer == PcbLayerId::F_CU || track.layer == PcbLayerId::B_CU {
        p.flag("Soldermask", track.has_solder_mask);
        if let Some(margin) = track.solder_mask_margin {
            p.length("Soldermask Margin Override", f64::from(margin));
        }
    }
}

/// `PCB_VIA`: the base layer is masked; the via names its two ends.
fn via_props(p: &mut Props, board: &Board, via: &Via) {
    p.point("Position X", "Position Y", via.position);
    p.flag("Locked", via.locked);
    p.net(&via.net);
    p.flag("Automatically Update Net", !via.is_free);
    let (top, bottom) = via.layer_pair();
    let netclass = &board.design_settings.net_settings.default_netclass;
    p.length("Diameter", f64::from(via.width(top)));
    p.length(
        "Hole",
        f64::from(via.drill_value((netclass.via_drill, netclass.microvia_drill))),
    );
    p.layer("Layer Top", top);
    p.layer("Layer Bottom", bottom);
    p.text(
        "Via Type",
        match via.via_type {
            ViaType::Through => "Through",
            ViaType::Blind => "Blind",
            ViaType::Buried => "Buried",
            ViaType::Microvia => "Micro",
        },
    );
}

fn pad_shape_name(shape: PadShape) -> &'static str {
    match shape {
        PadShape::Circle => "Circle",
        PadShape::Rectangle => "Rectangle",
        PadShape::Oval => "Oval",
        PadShape::Trapezoid => "Trapezoid",
        PadShape::RoundRect => "Rounded rectangle",
        PadShape::ChamferedRect => "Chamfered rectangle",
        PadShape::Custom => "Custom",
    }
}

/// `PAD`: layer and lock are masked; sizes are those of its first copper layer.
fn pad_props(p: &mut Props, pad: &Pad, fp: Option<&Footprint>) {
    let t = fp.map(|f| &f.transform);
    p.point("Position X", "Position Y", pad.position(t));
    p.net(&pad.net);
    p.angle("Orientation", pad.orientation(t));
    p.text(
        "Pad Type",
        match pad.attribute() {
            PadAttrib::Pth => "Through-hole",
            PadAttrib::Smd => "SMD",
            PadAttrib::Conn => "Edge connector",
            PadAttrib::Npth => "NPTH, mechanical",
            PadAttrib::NonComponent => "Non-component",
        },
    );
    let layer = PcbLayerId::F_CU;
    let shape = pad.shape(layer);
    p.text("Pad Shape", pad_shape_name(shape));
    p.text("Pad Number", pad.number.clone());
    p.text("Pin Name", pad.pin_function.clone());
    p.text("Pin Type", pad.pin_type.clone());
    let size = pad.size(layer, t);
    p.length("Size X", f64::from(size.x));
    p.length("Size Y", f64::from(size.y));
    if matches!(shape, PadShape::RoundRect | PadShape::ChamferedRect) {
        let ratio = pad.padstack.round_rect_radius_ratio(layer);
        p.text("Corner Radius Ratio", number(ratio));
        p.length(
            "Corner Radius Size",
            f64::from(lf_board::pad_shape::round_rect_radius(pad, layer, size)),
        );
    }
    let drill = pad.drill_size(t);
    if drill.x > 0 && drill.y > 0 {
        p.text(
            "Hole Shape",
            match pad.padstack.drill.shape {
                DrillShape::Oblong => "Oblong",
                _ => "Round",
            },
        );
        p.length("Hole Size X", f64::from(drill.x));
        p.length("Hole Size Y", f64::from(drill.y));
    }
    let copper: Vec<String> = pad
        .layer_set()
        .seq()
        .into_iter()
        .filter(|l| l.is_copper())
        .map(|l| l.name())
        .collect();
    p.text("Copper Layers", copper.join(", "));
    p.length("Pad To Die Length", f64::from(pad.length_pad_to_die));
    let outer = &pad.padstack.front_outer;
    if let Some(m) = pad.padstack.copper_layer(layer).clearance {
        p.length("Clearance Override", f64::from(m));
    }
    if let Some(m) = outer.solder_mask_margin {
        p.length("Soldermask Margin Override", f64::from(m));
    }
    if let Some(m) = outer.solder_paste_margin {
        p.length("Solderpaste Margin Override", f64::from(m));
    }
    if let Some(r) = outer.solder_paste_margin_ratio {
        p.text("Solderpaste Margin Ratio Override", number(r));
    }
}

/// `FOOTPRINT`.
fn footprint_props(p: &mut Props, board: &Board, fp: &Footprint) {
    p.point("Position X", "Position Y", fp.position());
    p.layer("Layer", fp.layer);
    p.flag("Locked", fp.locked);
    p.angle("Orientation", fp.orientation());
    let field = |name: &str| {
        fp.fields.iter().find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.name() == name => {
                Some(field.text.text.text.clone())
            }
            _ => None,
        })
    };
    p.text("Reference", field("Reference").unwrap_or_default());
    p.text("Value", field("Value").unwrap_or_default());
    p.text("Library Link", fp.fpid.format());
    p.text("Library Description", fp.lib_description.clone());
    p.text("Keywords", fp.keywords.clone());
    p.flag(
        "Exclude From Position Files",
        fp.is_excluded_from_pos_files(),
    );
    p.flag("Exclude From Bill of Materials", fp.is_excluded_from_bom());
    p.flag("Exclude From Simulation", fp.is_excluded_from_sim());
    p.flag("Do not Populate", fp.is_dnp());
    p.flag(
        "Exempt From Courtyard Requirement",
        fp.allow_missing_courtyard,
    );
    if let Some(m) = fp.local_clearance {
        p.length("Clearance Override", f64::from(m));
    }
    if let Some(m) = fp.local_solder_paste_margin {
        p.length("Solderpaste Margin Override", f64::from(m));
    }
    if let Some(r) = fp.local_solder_paste_margin_ratio {
        p.text("Solderpaste Margin Ratio Override", number(r));
    }
}

/// `PCB_SHAPE` and `EDA_SHAPE`: the shape's own points stand in for the base position.
fn shape_props(p: &mut Props, shape: &Shape, t: Option<&TransformTrs>) {
    let at = |v: Vector2I| t.map_or(v, |t| t.apply(v));
    p.layer("Layer", shape.layer);
    p.flag("Locked", shape.locked);
    if shape.layer.is_copper() {
        p.net(&shape.net);
    }
    p.text(
        "Shape",
        match shape.kind {
            ShapeKind::Segment => "Segment",
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::Arc => "Arc",
            ShapeKind::Circle => "Circle",
            ShapeKind::Poly => "Polygon",
            ShapeKind::Bezier => "Bezier",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::EllipseArc => "Elliptical Arc",
        },
    );
    match shape.kind {
        ShapeKind::Segment | ShapeKind::Rectangle | ShapeKind::Bezier => {
            p.point("Start X", "Start Y", at(shape.start));
            p.point("End X", "End Y", at(shape.end));
        }
        ShapeKind::Arc => {
            p.point("Start X", "Start Y", at(shape.start));
            p.point(
                "Center X",
                "Center Y",
                at(lf_geom::arc::calc_arc_center(
                    shape.start,
                    shape.arc_mid,
                    shape.end,
                )),
            );
            p.point("End X", "End Y", at(shape.end));
        }
        ShapeKind::Circle => {
            p.point("Center X", "Center Y", at(shape.start));
            let r = f64::from(shape.start.x - shape.end.x)
                .hypot(f64::from(shape.start.y - shape.end.y));
            p.length("Radius", t.map_or(r, |t| t.apply_linear_scale(r)));
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let e = &shape.ellipse;
            p.point("Center X", "Center Y", at(e.center));
            let scale = |v: i32| t.map_or(f64::from(v), |t| t.apply_linear_scale(f64::from(v)));
            p.length("Major Radius", scale(e.major_radius));
            p.length("Minor Radius", scale(e.minor_radius));
            p.angle("Ellipse Rotation", e.rotation);
            if shape.kind == ShapeKind::EllipseArc {
                p.angle("Arc Start Angle", e.start_angle);
                p.angle("Arc End Angle", e.end_angle);
            }
        }
        ShapeKind::Poly => {}
    }
    if shape.kind == ShapeKind::Rectangle {
        p.length("Corner Radius", f64::from(shape.corner_radius));
    }
    p.length("Line Width", f64::from(shape.width(t)));
    p.text(
        "Line Style",
        match shape.stroke.style {
            LineStyle::Default => "Default",
            LineStyle::Solid => "Solid",
            LineStyle::Dash => "Dashed",
            LineStyle::Dot => "Dotted",
            LineStyle::DashDot => "Dash-Dot",
            LineStyle::DashDotDot => "Dash-Dot-Dot",
        },
    );
    if shape.is_closed() {
        p.text(
            "Fill",
            match shape.fill {
                FillMode::NoFill => "None",
                FillMode::FilledShape => "Solid",
                FillMode::Hatch => "Hatch",
                FillMode::ReverseHatch => "Reverse Hatch",
                FillMode::CrossHatch => "Cross-hatch",
            },
        );
    }
    if shape.layer == PcbLayerId::F_CU || shape.layer == PcbLayerId::B_CU {
        p.flag("Soldermask", shape.has_solder_mask);
        if let Some(m) = shape.solder_mask_margin {
            p.length("Soldermask Margin Override", f64::from(m));
        }
    }
}

/// `EDA_TEXT`'s properties after the base ones.
fn eda_text_props(p: &mut Props, text: &EdaText, angle: Option<EdaAngle>) {
    let a = &text.attributes;
    p.angle("Orientation", angle.unwrap_or(a.angle));
    p.text("Text", text.text.clone());
    p.text(
        "Font",
        if a.font_name.is_empty() {
            "KiCad Font".to_string()
        } else {
            a.font_name.clone()
        },
    );
    p.flag("Auto Thickness", text.auto_thickness());
    p.length("Thickness", f64::from(a.stroke_width));
    p.flag("Italic", a.italic);
    p.flag("Bold", a.bold);
    p.flag("Mirrored", a.mirrored);
    p.flag("Visible", text.visible);
    p.length("Width", f64::from(a.size.x));
    p.length("Height", f64::from(a.size.y));
    p.text(
        "Horizontal Justification",
        match a.h_align {
            HorizAlign::Left => "Left",
            HorizAlign::Center => "Center",
            HorizAlign::Right => "Right",
        },
    );
    p.text(
        "Vertical Justification",
        match a.v_align {
            VertAlign::Top => "Top",
            VertAlign::Center => "Center",
            VertAlign::Bottom => "Bottom",
        },
    );
}

/// `PCB_TEXT` and `PCB_FIELD`. A field's name is hidden from the panel, so it isn't listed.
fn text_props(p: &mut Props, text: &Text, t: Option<&TransformTrs>) {
    p.point(
        "Position X",
        "Position Y",
        t.map_or(text.text.pos, |t| text.fp_text_pos(t)),
    );
    p.layer("Layer", text.layer);
    p.flag("Locked", text.locked);
    let angle = t.map_or(text.text_angle(), |t| text.fp_text_angle(t));
    eda_text_props(p, &text.text, Some(angle));
    p.flag("Knockout", text.knockout);
    if t.is_some() {
        p.flag("Keep Upright", text.text.attributes.keep_upright);
    }
}

/// `ZONE`: its position is hidden; a rule area shows its keep-outs, a copper zone its fill
/// settings.
fn zone_props(p: &mut Props, zone: &Zone) {
    p.layer("Layer", zone.layer());
    p.flag("Locked", zone.locked);
    if zone.is_on_copper_layer() && !zone.is_rule_area {
        p.net(&zone.net);
    }
    p.text("Priority", zone.priority.to_string());
    p.text("Name", zone.name.clone());
    if zone.is_rule_area {
        p.flag("Keep Out Tracks", zone.do_not_allow_tracks);
        p.flag("Keep Out Vias", zone.do_not_allow_vias);
        p.flag("Keep Out Pads", zone.do_not_allow_pads);
        p.flag("Keep Out Zone Fills", zone.do_not_allow_zone_fills);
        p.flag("Keep Out Footprints", zone.do_not_allow_footprints);
        return;
    }
    p.length("Clearance", f64::from(zone.zone_clearance));
    p.length("Minimum Width", f64::from(zone.min_thickness));
    p.text(
        "Pad Connections",
        match zone.pad_connection {
            lf_board::ZoneConnection::None => "None",
            lf_board::ZoneConnection::Thermal => "Thermal reliefs",
            lf_board::ZoneConnection::Full => "Solid",
            lf_board::ZoneConnection::ThtThermal => "Thermal reliefs for PTH",
        },
    );
    p.length("Thermal Relief Gap", f64::from(zone.thermal_relief_gap));
    p.length(
        "Thermal Relief Spoke Width",
        f64::from(zone.thermal_relief_spoke_width),
    );
}

/// `DIM_VALUE_MODE`, as `DimensionValueMode` works it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueMode {
    Driven,
    Driving,
    Arbitrary,
}

/// `DimensionValueMode`: driving when a driving fixed-length constraint holds exactly the
/// dimension's two ends, arbitrary when the text is overridden, otherwise driven.
fn value_mode(board: &Board, dim: &Dimension) -> ValueMode {
    let ends = |members: &[lf_board::ConstraintMember]| {
        let uuid = dim.text.uuid;
        let is = |m: &lf_board::ConstraintMember, a: ConstraintAnchor| {
            Some(m.item) == uuid && m.anchor == a
        };
        members.len() == 2
            && ((is(&members[0], ConstraintAnchor::Start)
                && is(&members[1], ConstraintAnchor::End))
                || (is(&members[0], ConstraintAnchor::End)
                    && is(&members[1], ConstraintAnchor::Start)))
    };
    let driving = dim.text.uuid.is_some()
        && board.items().any(|(_, item)| {
            matches!(item, BoardItem::Constraint(c)
                if c.constraint_type == ConstraintType::FixedLength && c.driving && ends(&c.members))
        });
    if driving {
        ValueMode::Driving
    } else if dim.override_text_enabled {
        ValueMode::Arbitrary
    } else {
        ValueMode::Driven
    }
}

/// `PCB_DIMENSION_BASE`'s "Dimension Properties" and "Text Properties", then
/// `PCB_DIM_ALIGNED`'s own, in the order KiCad registers them, each only where its
/// availability function lets it show.
fn dimension_props(p: &mut Props, board: &Board, dim: &Dimension) {
    let kind = dim.kind;
    let leader = kind == DimensionKind::Leader;
    let center = kind == DimensionKind::Center;
    // `DimensionHasValueMode`.
    let has_value_mode = matches!(
        kind,
        DimensionKind::Aligned | DimensionKind::Orthogonal | DimensionKind::Radial
    );
    // `PCB_DIM_ORTHOGONAL` is a `PCB_DIM_ALIGNED`.
    let aligned = matches!(kind, DimensionKind::Aligned | DimensionKind::Orthogonal);
    if !leader {
        p.text("Prefix", dim.prefix.clone());
        p.text("Suffix", dim.suffix.clone());
    }
    if !leader && !has_value_mode {
        p.text("Override Text", dim.override_text.clone());
    }
    if has_value_mode {
        let mode = value_mode(board, dim);
        p.text(
            "Value Mode",
            match mode {
                ValueMode::Driven => "Driven",
                ValueMode::Driving => "Driving",
                ValueMode::Arbitrary => "Arbitrary",
            },
        );
        // `GetValueFieldText`.
        let value = match mode {
            ValueMode::Arbitrary => dim.override_text.clone(),
            ValueMode::Driven | ValueMode::Driving => dim.value_text(),
        };
        p.text("Value", value);
    }
    if leader {
        p.text("Text", dim.override_text.clone());
    }
    if !leader {
        let units = if dim.auto_units {
            "Automatic"
        } else {
            match dim.units {
                DimUnits::Inch => "Inches",
                DimUnits::Mils => "Mils",
                DimUnits::Mm => "Millimeters",
            }
        };
        p.text("Units", units);
        let format = match dim.units_format {
            0 => "1234.0".to_string(),
            1 => "1234.0 mm".to_string(),
            2 => "1234.0 (mm)".to_string(),
            other => other.to_string(),
        };
        p.text("Units Format", format);
        let precision = match dim.precision {
            0 => "0",
            1 => "0.0",
            2 => "0.00",
            3 => "0.000",
            4 => "0.0000",
            5 => "0.00000",
            6 => "0.00 in / 0 mils / 0.0 mm",
            7 => "0.000 / 0 / 0.00",
            8 => "0.0000 / 0.0 / 0.000",
            9 => "0.00000 / 0.00 / 0.0000",
            _ => "",
        };
        if precision.is_empty() {
            p.text("Precision", dim.precision.to_string());
        } else {
            p.text("Precision", precision);
        }
        p.flag("Suppress Trailing Zeroes", dim.suppress_zeroes);
    }
    if aligned {
        p.text(
            "Arrow Direction",
            match dim.arrow_direction {
                ArrowDirection::Inward => "Inward",
                ArrowDirection::Outward => "Outward",
            },
        );
    }
    p.length("Line Thickness", f64::from(dim.line_thickness));
    if !center {
        p.length("Arrow Length", f64::from(dim.arrow_length));
        p.length("Extension Line Offset", f64::from(dim.extension_offset));
    }
    if !leader {
        let position = match dim.text_position {
            0 => "Outside".to_string(),
            1 => "Inline".to_string(),
            2 => "Manual".to_string(),
            other => other.to_string(),
        };
        p.text("Text Position", position);
    }
    p.flag("Keep Aligned with Dimension", dim.keep_text_aligned);
    p.angle("Orientation", dim.text.text.attributes.angle);
    if aligned {
        p.length("Crossbar Height", f64::from(dim.height));
        p.length("Extension Line Overshoot", f64::from(dim.extension_height));
    }
}
