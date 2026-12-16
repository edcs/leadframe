// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PAD, PCB_VIA, PCB_TRACK and PCB_ARC on the net-name layers, renderNetNameForSegment, MAX_FONT_SIZE), pcbnew/pad.cpp (PAD::ViewGetLayers for the net-name layers, PAD::ViewGetLOD, PAD::IsNoConnectPad, PAD::IsFreePad), pcbnew/pcb_track.cpp (PCB_TRACK::ViewGetLOD, PCB_VIA::ViewGetLOD, PCB_ARC::GetRadius, GetAngle and IsDegenerated), pcbnew/pcb_track.h (PCB_ARC::GetLength), common/view/view_item.cpp (VIEW_ITEM::lodScaleForThreshold), common/gal/graphics_abstraction_layer.cpp (GAL::BitmapText), pcbnew/netinfo_item.cpp and pcbnew/netinfo_list.cpp (the short and display net names, RebuildDisplayNetnames), common/string_utils.cpp (PrintableCharCount) @ 2608f6001b
// Deliberate differences: names are triangles in the scene, tagged with their item's `ViewGetLOD` scale so the renderer leaves them out below it, rather than drawn each frame. Text is KiCad's stroke font as `GAL::BitmapText` lays it out for Cairo, not the OpenGL canvas's bitmap font, and its strokes end square rather than round. A track's names repeat at the spacing `renderNetNameForSegment` picks for a 1920 by 1080 pixel view at the scale where the names appear, and all of them are drawn, where KiCad spaces them by the view on screen and draws only those inside it; `ViewGetLOD`'s test that the track crosses the view is left out with it. A pad's box is the box of the copper and hole triangles drawn for it on the board's enabled layers, not `PAD::GetBoundingBox`. The net-name layer is passed to the padstack as KiCad does, which comes to its F.Cu (`ALL_LAYERS`) shape and size. High contrast, the footprint side switches and a pad being edited (`IsEntered`) aren't modelled; display options are KiCad's defaults (names on pads and tracks, pad numbers shown). `wxSplit`'s backslash escape isn't honoured when display names are told apart. A net renamed later doesn't redraw the names of other nets that shared its short name.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pad numbers and net names on pads, vias and tracks, which show only when zoomed in.

use std::collections::HashMap;

use lf_board::font;
use lf_board::padstack::PadShape;
use lf_board::text_vars::unescape_string;
use lf_board::{
    Board, HorizAlign, LayerSet, Pad, PadAttrib, PcbLayerId, ShapeKind, TextAttributes, Track,
    VertAlign, Via, ViaType,
};
use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::transform_trs::rotate_point_f64;
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use super::{Context, Sink};
use crate::camera::Camera;
use crate::layers::RenderLayer;

/// `VIEW_ITEM::LOD_HIDE`.
const LOD_HIDE: f64 = f64::MAX;

/// `PCB_RENDER_SETTINGS::MAX_FONT_SIZE`: 10 mm.
const MAX_FONT_SIZE: f64 = 10_000_000.0;

/// `pcbIUScale.mmToIU( 0.5 )`: the pad size, over the view scale, that pad names show at.
const PAD_NAME_THRESHOLD: i64 = 500_000;
/// `pcbIUScale.mmToIU( 10 )`, for via names.
const VIA_NAME_THRESHOLD: i64 = 10_000_000;
/// `pcbIUScale.mmToIU( 4.0 )`, for track names.
const TRACK_NAME_THRESHOLD: i64 = 4_000_000;

/// The view, in pixels, that a track's name spacing is worked out for.
const REFERENCE_SCREEN_PX: (f64, f64) = (1920.0, 1080.0);

/// `Xscale_for_stroked_font` in `draw( const PAD* )`.
const XSCALE_FOR_STROKED_FONT: f64 = 0.9;

/// `VIEW_ITEM::lodScaleForThreshold`: the scale an item `what` board units across shows above.
fn lod_scale_for_threshold(what: i64, threshold: i64) -> f64 {
    if what == 0 {
        return LOD_HIDE;
    }
    threshold as f64 / what as f64
}

/// `NETINFO_ITEM::GetDisplayNetname` for every net on the board, as
/// `NETINFO_LIST::RebuildDisplayNetnames` works them out: the short name (after the last
/// `/`), or, where nets share a short name, the path from the first part they don't share.
pub(super) struct DisplayNames(HashMap<String, String>);

/// `m_netname.AfterLast( '/' )`.
fn short_netname(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

impl DisplayNames {
    pub(super) fn of(board: &Board) -> DisplayNames {
        let mut by_short: HashMap<&str, Vec<&str>> = HashMap::new();
        for net in &board.nets {
            by_short
                .entry(short_netname(&net.name))
                .or_default()
                .push(&net.name);
        }
        let mut names = HashMap::with_capacity(board.nets.len());
        for net in &board.nets {
            let short = short_netname(&net.name);
            let group = &by_short[short];
            let shown = if group.len() == 1 {
                unescape_string(short)
            } else {
                let parts: Vec<&str> = net.name.split('/').collect();
                let others: Vec<Vec<&str>> = group.iter().map(|n| n.split('/').collect()).collect();
                let mut first_non_common = None;
                for (ii, part) in parts.iter().enumerate() {
                    if others.iter().any(|o| ii >= o.len() || o[ii] != *part) {
                        first_non_common = Some(ii);
                        break;
                    }
                }
                match first_non_common {
                    Some(ii) if ii > 0 && ii < parts.len() => {
                        unescape_string(&parts[ii..].join("/"))
                    }
                    _ => unescape_string(&net.name),
                }
            };
            names.insert(net.name.clone(), shown);
        }
        DisplayNames(names)
    }

    /// The display name of net `name`; a net the board doesn't list shows its short name.
    fn get(&self, name: &str) -> String {
        match self.0.get(name) {
            Some(shown) => shown.clone(),
            None => unescape_string(short_netname(name)),
        }
    }
}

/// `BOARD_CONNECTED_ITEM::GetDisplayNetname`: empty for an item on no net.
fn display_netname(ctx: &Context, net: Option<&str>) -> String {
    match net {
        Some(name) if !name.is_empty() => ctx
            .display_names
            .get_or_init(|| DisplayNames::of(ctx.board))
            .get(name),
        _ => String::new(),
    }
}

/// `PrintableCharCount`: the characters a text shows, leaving out tabs and the markup of
/// overbars, superscripts and subscripts.
fn printable_char_count(text: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut count = 0;
    let mut overbar_depth: i32 = -1;
    let mut super_sub_depth: i32 = -1;
    let mut brace_nesting: i32 = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let opens = chars.get(i + 1) == Some(&'{');
        if c == '\t' {
            i += 1;
            continue;
        } else if (c == '^' || c == '_') && super_sub_depth == -1 && opens {
            i += 2;
            super_sub_depth = brace_nesting;
            brace_nesting += 1;
            continue;
        } else if c == '~' && overbar_depth == -1 && opens {
            i += 2;
            overbar_depth = brace_nesting;
            brace_nesting += 1;
            continue;
        } else if c == '{' {
            brace_nesting += 1;
        } else if c == '}' {
            if brace_nesting > 0 {
                brace_nesting -= 1;
            }
            if brace_nesting == super_sub_depth {
                super_sub_depth = -1;
                i += 1;
                continue;
            }
            if brace_nesting == overbar_depth {
                overbar_depth = -1;
                i += 1;
                continue;
            }
        }
        count += 1;
        i += 1;
    }
    count
}

/// The GAL state a name is drawn with: `SetGlyphSize`, `SetLineWidth` and the frame
/// `Translate` and `Rotate` set up.
struct Gal {
    glyph: (f64, f64),
    line_width: f64,
    /// The frame's origin on the board.
    origin: (f64, f64),
    /// `GAL::Rotate`: radians, turning +X towards +Y.
    rotation: f64,
}

impl Gal {
    /// `GAL::BitmapText` drawn with the stroke font: the glyph height shrunk by 5%, the pen at
    /// 74% of the line width, centred on `pos` in the frame and turned by `angle`.
    fn bitmap_text(
        &self,
        sink: &mut Sink,
        layer: RenderLayer,
        text: &str,
        pos: Vector2I,
        angle: EdaAngle,
    ) {
        if text.is_empty() {
            return;
        }
        // `SetGlyphSize( VECTOR2I )` truncates, as does each conversion below.
        let size = Vector2I::new(self.glyph.0 as i32, self.glyph.1 as i32);
        let attrs = TextAttributes {
            size: Vector2I::new(size.x, (f64::from(size.y) * 0.95) as i32),
            stroke_width: (self.line_width * 0.74) as i32,
            h_align: HorizAlign::Center,
            v_align: VertAlign::Center,
            ..TextAttributes::default()
        };
        let pen = f64::from(attrs.stroke_width.max(1));
        let lines = font::stroke_polylines(text, &attrs, pos, angle);
        if lines.is_empty() {
            return;
        }
        let (sin, cos) = self.rotation.sin_cos();
        let (ox, oy) = self.origin;
        let to_board = |(x, y): (f64, f64)| (ox + x * cos - y * sin, oy + x * sin + y * cos);
        // Square ends: at the scales these names show, a round cap is a pixel or so across,
        // and there are a great many of them.
        sink.draw(layer, |m| {
            for line in &lines {
                let pts: Vec<(f64, f64)> = line.iter().copied().map(to_board).collect();
                m.add_square_stroke(&pts, pen);
            }
        });
    }
}

/// Draws `draw` on the sink at level of detail `lod`, in the board frame.
fn at_lod(sink: &mut Sink, lod: f64, draw: impl FnOnce(&mut Sink)) {
    let transform = sink.transform.take();
    let previous = std::mem::replace(&mut sink.lod, lod);
    draw(sink);
    sink.lod = previous;
    sink.transform = transform;
}

/// The net-name layer `PAD::ViewGetLayers` puts a pad's number and name on, if any.
fn pad_netname_layer(pad: &Pad) -> Option<RenderLayer> {
    let layers = pad.layer_set();
    let copper = LayerSet(layers.0 & LayerSet::all_cu_mask().0).seq().len();
    // A plated pad on one outer layer uses the plated pads' layer, so its hole doesn't hide
    // its name.
    let plated = pad.attribute() == PadAttrib::Pth;
    if copper > 1 {
        Some(RenderLayer::PadNetnames)
    } else if layers.contains(PcbLayerId::F_CU) {
        Some(if plated {
            RenderLayer::PadNetnames
        } else {
            RenderLayer::PadFrNetnames
        })
    } else if layers.contains(PcbLayerId::B_CU) {
        Some(if plated {
            RenderLayer::PadNetnames
        } else {
            RenderLayer::PadBkNetnames
        })
    } else if copper == 1 {
        Some(RenderLayer::PadNetnames)
    } else {
        None
    }
}

/// `draw( const PAD* )` on its net-name layer: the pad number over the net name, fitted to
/// the pad's box and turned upright to its longer side. `extent` is the box of what the pad
/// drew on its copper and hole layers.
pub(super) fn draw_pad_netname(
    ctx: &Context,
    sink: &mut Sink,
    pad: &Pad,
    t: Option<&TransformTrs>,
    extent: Option<[f64; 4]>,
) {
    let Some(layer) = pad_netname_layer(pad) else {
        return;
    };
    let Some([x0, y0, x1, y1]) = extent.filter(|e| e[0] <= e[2] && e[1] <= e[3]) else {
        return;
    };
    let pad_number = unescape_string(&pad.number);
    let mut netname = display_netname(ctx, pad.net.as_deref());
    // `PAD::IsNoConnectPad` and `PAD::IsFreePad`.
    if pad.pin_type.contains("no_connect") {
        netname = "x".to_string();
    } else if pad
        .net
        .as_deref()
        .map(short_netname)
        .is_some_and(|s| s.starts_with("unconnected-("))
        && pad.pin_type == "free"
    {
        netname = "*".to_string();
    }
    if netname.is_empty() && pad_number.is_empty() {
        return;
    }

    // `PAD::GetBoundingBox`, as whole board units.
    let (bx, by) = (x0.floor() as i64, y0.floor() as i64);
    let (bw, bh) = (x1.ceil() as i64 - bx, y1.ceil() as i64 - by);
    // `PAD::ViewGetLOD`: names show once the pad's smaller side is half a millimetre on the
    // view's scale.
    let lod = lod_scale_for_threshold(bw.min(bh), PAD_NAME_THRESHOLD);
    if lod == LOD_HIDE {
        return;
    }
    // `BOX2I::Centre`.
    let mut position = ((bx + bw / 2) as f64, (by + bh / 2) as f64);
    let mut padsize = (bw as f64, bh as f64);

    // The net-name layer goes to the padstack as a layer of its own, which comes to F.Cu.
    let shape_layer = PcbLayerId::F_CU;
    let shape = pad.shape(shape_layer);
    if shape == PadShape::Custom {
        // A number box, if the pad has one.
        if let Some(number_box) = pad
            .padstack
            .primitives(shape_layer)
            .iter()
            .find(|p| p.is_proxy_item && p.shape.kind == ShapeKind::Rectangle)
        {
            let s = &number_box.shape;
            let centre = Vector2I::new(
                s.start.x.wrapping_add(s.end.x) / 2,
                s.start.y.wrapping_add(s.end.y) / 2,
            );
            let (rx, ry) =
                rotate_point_f64(f64::from(centre.x), f64::from(centre.y), pad.orientation(t));
            let at = lf_board::pad_shape::shape_pos(pad, shape_layer, t);
            position = (rx + f64::from(at.x), ry + f64::from(at.y));
            // "We normally draw a bit outside the pad".
            padsize = (
                f64::from((s.end.x - s.start.x).abs()) * 0.9,
                f64::from((s.end.y - s.start.y).abs()) * 0.9,
            );
        }
    } else {
        // "Don't allow a 45° rotation to bloat a pad's bounding box unnecessarily".
        let size = pad.size(shape_layer, t);
        let limit = f64::from(size.x.min(size.y)) * 1.1;
        if padsize.0 > limit && padsize.1 > limit {
            padsize = (limit, limit);
        }
    }

    let mut size = padsize.1;
    let mut rotation = 0.0;
    // Keep the size ratio for the font, but make it smaller.
    if padsize.0 < padsize.1 * 0.95 {
        rotation = -std::f64::consts::FRAC_PI_2;
        size = padsize.0;
        padsize = (padsize.1, padsize.0);
    }
    size = size.min(MAX_FONT_SIZE);

    // Divide the space between the number and the name.
    let mut y_offset_numpad = 0;
    let mut y_offset_netname = 0;
    if !netname.is_empty() && !pad_number.is_empty() {
        size /= 2.5;
        y_offset_netname = (size / 1.4) as i32;
        y_offset_numpad = (size / 1.7) as i32;
    }

    let round = matches!(shape, PadShape::Circle | PadShape::Oval);
    at_lod(sink, lod, |sink| {
        let mut gal = Gal {
            glyph: (0.0, 0.0),
            line_width: 0.0,
            origin: position,
            rotation,
        };
        if !netname.is_empty() {
            // "We use a size for at least 5 chars".
            let chars = (printable_char_count(&netname) + 1).max(5);
            let mut tsize = (1.5 * padsize.0 / chars as f64).min(size);
            tsize *= 0.85;
            // Round and oval pads have less room.
            if round {
                tsize *= 0.9;
            }
            gal.glyph = (tsize * XSCALE_FOR_STROKED_FONT, tsize);
            gal.line_width = gal.glyph.0 / 6.0;
            let y = ki_round((tsize * 1.4).min(f64::from(y_offset_netname)));
            gal.bitmap_text(
                sink,
                layer,
                &netname,
                Vector2I::new(0, y),
                EdaAngle::ANGLE_0,
            );
        }
        if !pad_number.is_empty() {
            // "We use a size for at least 3 chars".
            let chars = printable_char_count(&pad_number).max(3);
            let mut tsize = (1.5 * padsize.0 / chars as f64).min(size);
            tsize *= 0.85;
            tsize = tsize.min(size);
            gal.glyph = (tsize * XSCALE_FOR_STROKED_FONT, tsize);
            gal.line_width = gal.glyph.0 / 6.0;
            gal.bitmap_text(
                sink,
                layer,
                &pad_number,
                Vector2I::new(0, -y_offset_numpad),
                EdaAngle::ANGLE_0,
            );
        }
    });
}

/// `draw( const PCB_VIA* )` on `LAYER_VIA_NETNAMES`: the net name in the via, and for a
/// blind, buried or micro via the copper layers it spans (`1-4`) above it.
pub(super) fn draw_via_netname(ctx: &Context, sink: &mut Sink, via: &Via) {
    let show_nets = via.net.as_deref().is_some_and(|n| !n.is_empty());
    let show_layers = via.via_type != ViaType::Through;
    if !show_nets && !show_layers {
        return;
    }
    // `GetWidth( ToLAYER_ID( LAYER_VIA_NETNAMES ) )`, which the padstack answers with its
    // F.Cu size.
    let width = via.width(PcbLayerId::F_CU);
    let lod = lod_scale_for_threshold(i64::from(width), VIA_NAME_THRESHOLD);
    if lod == LOD_HIDE {
        return;
    }
    let size = f64::from(width).min(MAX_FONT_SIZE);
    let netname = display_netname(ctx, via.net.as_deref());
    let (top, bottom) = via.layer_pair();
    let number = |l: PcbLayerId| match l {
        PcbLayerId::F_CU => 1,
        PcbLayerId::B_CU => ctx.copper_count as i32,
        _ => (l.0 - PcbLayerId::B_CU.0) / 2 + 1,
    };
    let layer_ids = format!("{}-{}", number(top), number(bottom));

    // "Room for at least 6 chars ... or at least 3 chars for only the netname".
    let min_chars = if show_layers { 6 } else { 3 };
    let chars = printable_char_count(&netname).max(min_chars);
    let mut tsize = (1.5 * size / chars as f64).min(size);
    tsize *= 0.75;
    let mut y = 0.0;
    if show_layers && show_nets {
        y += (tsize * 1.3) / 2.0;
    }
    let gal = Gal {
        glyph: (tsize, tsize),
        line_width: tsize / 10.0,
        origin: (f64::from(via.position.x), f64::from(via.position.y)),
        rotation: 0.0,
    };
    let layer = RenderLayer::ViaNetnames;
    at_lod(sink, lod, |sink| {
        if show_nets {
            let at = Vector2I::new(0, y as i32);
            gal.bitmap_text(sink, layer, &netname, at, EdaAngle::ANGLE_0);
        }
        if show_layers {
            if show_nets {
                y -= tsize * 1.3;
            }
            let at = Vector2I::new(0, y as i32);
            gal.bitmap_text(sink, layer, &layer_ids, at, EdaAngle::ANGLE_0);
        }
    });
}

/// `(int) netname.size() * width`: "the approximate size of the netname (assume square
/// chars)".
fn name_size(name: &str, width: i32) -> i64 {
    name.chars().count() as i64 * i64::from(width)
}

/// `renderNetNameForSegment`'s placements for a track from `start` to `end`: one name per
/// view length, evenly spaced, along the track and turned to read left to right or upwards.
/// None when the track is shorter than its name. `lod` is the track's level of detail: the
/// view is [`REFERENCE_SCREEN_PX`] at that scale.
pub(super) fn segment_name_positions(
    start: Vector2I,
    end: Vector2I,
    width: i32,
    name: &str,
    lod: f64,
) -> Vec<(Vector2I, EdaAngle)> {
    let (dx, dy) = (
        f64::from(end.x) - f64::from(start.x),
        f64::from(end.y) - f64::from(start.y),
    );
    // "Check if the track is long enough to have a netname displayed".
    let size = name_size(name, width) as f64;
    if dx * dx + dy * dy < size * size {
        return Vec::new();
    }
    let iu_per_px = Camera::iu_per_px_at_scale(lod);
    let (view_w, view_h) = (
        REFERENCE_SCREEN_PX.0 * iu_per_px,
        REFERENCE_SCREEN_PX.1 * iu_per_px,
    );
    // `SEG::Length`.
    let length = f64::from(ki_round(dx.hypot(dy)));
    let (orientation, num_names) = if end.y == start.y {
        (EdaAngle::ANGLE_0, ki_round(length / view_w).max(1))
    } else if end.x == start.x {
        (EdaAngle::ANGLE_90, ki_round(length / view_h).max(1))
    } else {
        let mut angle = EdaAngle(-angle_of_vector(dx, dy).0);
        angle.normalize90();
        let min_size = view_w.min(view_h);
        (
            angle,
            ki_round(length / (std::f64::consts::SQRT_2 * min_size)).max(1),
        )
    };
    let divisions = num_names + 1;
    (1..divisions)
        .map(|ii| {
            let k = f64::from(ii) / f64::from(divisions);
            let at = Vector2I::new(
                (f64::from(start.x) + dx * k) as i32,
                (f64::from(start.y) + dy * k) as i32,
            );
            (at, orientation)
        })
        .collect()
}

/// `draw( const PCB_TRACK* )` and `draw( const PCB_ARC* )` on the track's net-name layer:
/// the net name along a track, or once at an arc's middle along its tangent.
pub(super) fn draw_track_netname(
    ctx: &Context,
    sink: &mut Sink,
    track: &Track,
    mid: Option<Vector2I>,
) {
    // `GetNetCode() <= NETINFO_LIST::UNCONNECTED`.
    if track.net.as_deref().is_none_or(str::is_empty) || !track.layer.is_copper() {
        return;
    }
    let netname = display_netname(ctx, track.net.as_deref());
    if netname.is_empty() {
        return;
    }
    let width = track.width;
    // `PCB_TRACK::ViewGetLOD`: names show once the track is 4 mm wide on the view's scale.
    let lod = lod_scale_for_threshold(i64::from(width), TRACK_NAME_THRESHOLD);
    if lod == LOD_HIDE {
        return;
    }
    let text_size = f64::from(width);
    let gal = Gal {
        glyph: (text_size * 0.55, text_size * 0.55),
        line_width: text_size / 12.0,
        origin: (0.0, 0.0),
        rotation: 0.0,
    };
    let layer = RenderLayer::TrackNetnames(track.layer);
    let placements = match mid {
        Some(mid) => match arc_name_placement(track.start, mid, track.end, width, &netname) {
            ArcName::Chord => segment_name_positions(track.start, track.end, width, &netname, lod),
            ArcName::At(at, angle) => vec![(at, angle)],
            ArcName::None => Vec::new(),
        },
        None => segment_name_positions(track.start, track.end, width, &netname, lod),
    };
    if placements.is_empty() {
        return;
    }
    at_lod(sink, lod, |sink| {
        for (at, angle) in placements {
            gal.bitmap_text(sink, layer, &netname, at, angle);
        }
    });
}

/// Where an arc's name goes.
enum ArcName {
    /// The arc is degenerate: its name goes along its chord, as a track's would.
    Chord,
    /// At the arc's middle, along its tangent.
    At(Vector2I, EdaAngle),
    /// The arc is shorter than its name.
    None,
}

/// The arc part of `draw( const PCB_ARC* )` on a net-name layer.
fn arc_name_placement(
    start: Vector2I,
    mid: Vector2I,
    end: Vector2I,
    width: i32,
    name: &str,
) -> ArcName {
    let center = calc_arc_center(start, mid, end);
    let d = |a: Vector2I, b: Vector2I| {
        (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y))
    };
    // `PCB_ARC::GetRadius`.
    let half_max = f64::from(i32::MAX) / 2.0;
    let radius = d(center, start).min(half_max);
    // `IsDegenerated( 10 )`.
    if radius >= half_max || (d(mid, start) < 10.0 && d(mid, end) < 10.0) {
        return ArcName::Chord;
    }
    // `PCB_ARC::GetAngle` and `GetLength`.
    let dir = |p: Vector2I| {
        angle_of_vector(
            f64::from(p.x) - f64::from(center.x),
            f64::from(p.y) - f64::from(center.y),
        )
    };
    let (a_start, a_mid, a_end) = (dir(start), dir(mid), dir(end));
    let mut first = EdaAngle(a_mid.0 - a_start.0);
    let mut second = EdaAngle(a_end.0 - a_mid.0);
    let angle = first.normalize180().0 + second.normalize180().0;
    let length = radius * angle.to_radians().abs();
    if length < name_size(name, width) as f64 {
        return ArcName::None;
    }
    // "Tangent at the arc midpoint is perpendicular to the radius there."
    let radial = (
        f64::from(mid.x) - f64::from(center.x),
        f64::from(mid.y) - f64::from(center.y),
    );
    let mut orientation = EdaAngle(-angle_of_vector(-radial.1, radial.0).0);
    orientation.normalize90();
    ArcName::At(mid, orientation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_chars_leave_out_markup() {
        assert_eq!(printable_char_count("GND"), 3);
        assert_eq!(printable_char_count("~{RESET}"), 5);
        assert_eq!(printable_char_count("V_{CC}\t"), 3);
        assert_eq!(printable_char_count("a{b}"), 4);
    }

    #[test]
    fn lod_is_threshold_over_size() {
        assert_eq!(lod_scale_for_threshold(250_000, 4_000_000), 16.0);
        assert_eq!(lod_scale_for_threshold(0, 4_000_000), LOD_HIDE);
    }

    #[test]
    fn display_names_tell_shared_short_names_apart() {
        let mut board = Board::new(lf_board::Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        for name in ["", "/a/CLK", "/b/CLK", "/power/VCC{slash}2"] {
            board.nets.push(lf_board::NetInfo {
                name: name.into(),
                ..Default::default()
            });
        }
        let names = DisplayNames::of(&board);
        assert_eq!(names.get("/a/CLK"), "a/CLK");
        assert_eq!(names.get("/b/CLK"), "b/CLK");
        assert_eq!(names.get("/power/VCC{slash}2"), "VCC/2");
        assert_eq!(names.get("/elsewhere/X"), "X");
    }
}
