// Ported from KiCad: pcbnew/pcb_edit_frame.cpp (PCB_EDIT_FRAME::redrawNetnames), common/view/view.cpp (VIEW::redrawRect's viewport query, VIEW::IsShownAtScale), pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PAD, PCB_VIA, PCB_TRACK and PCB_ARC on the net-name layers, renderNetNameForSegment, MAX_FONT_SIZE), pcbnew/pad.cpp (PAD::ViewGetLayers for the net-name layers, PAD::ViewGetLOD, PAD::IsNoConnectPad, PAD::IsFreePad), pcbnew/pcb_track.cpp (PCB_TRACK::ViewGetLOD, PCB_VIA::ViewGetLOD, PCB_ARC::GetRadius, GetAngle and IsDegenerated), pcbnew/pcb_track.h (PCB_ARC::GetLength), common/view/view_item.cpp (VIEW_ITEM::lodScaleForThreshold), common/gal/graphics_abstraction_layer.cpp (GAL::BitmapText), pcbnew/netinfo_item.cpp and pcbnew/netinfo_list.cpp (the short and display net names, RebuildDisplayNetnames), common/string_utils.cpp (PrintableCharCount) @ 97647cd
// Deliberate differences: names are triangles, tagged with their item's `ViewGetLOD` scale so the renderer leaves them out below it, laid out for a view rather than drawn each frame. A layout takes the items whose box meets the viewport grown by half its size on each side and whose level is below the top of the view scale's band, a factor of √2 wide, where KiCad's `VIEW` queries the viewport itself and tests each item at the exact scale; the items are scanned in level order rather than through an R-tree. A layout stands until the view leaves its region or band or changes size by more than √2, where KiCad lays track names out again on idle after any viewport change (`redrawNetnames`); a new layout is built a slice at a time over the frames that follow, the names drawn before staying until it is swapped in whole, and the layout of the band shown before is kept to swap back in; a track's names are spaced by the viewport at layout time and kept inside the region rather than the viewport, and `ViewGetLOD`'s test that a track crosses the view is the box test against the region. Text is KiCad's stroke font as `GAL::BitmapText` lays it out for Cairo, not the OpenGL canvas's bitmap font, and its strokes end square rather than round. A pad's box is the box of the copper and hole triangles drawn for it on the board's enabled layers, not `PAD::GetBoundingBox`. The net-name layer is passed to the padstack as KiCad does, which comes to its F.Cu (`ALL_LAYERS`) shape and size. High contrast, the footprint side switches and a pad being edited (`IsEntered`) aren't modelled; pad numbers and the pads' and vias' net names switch through the scene's options, and the other display options are KiCad's defaults. The viewer's via net-name switch is `m_NetNames` for vias, so a blind via's layer pair stays with it off; hiding `LAYER_VIA_NETNAMES` itself, which hides the pair too, isn't offered. `wxSplit`'s backslash escape isn't honoured when display names are told apart. A net renamed later doesn't redraw the names of other nets that shared its short name.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pad numbers and net names on pads, vias and tracks, which show only when zoomed in.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lf_board::font;
use lf_board::padstack::PadShape;
use lf_board::text_vars::unescape_string;
use lf_board::{
    Board, BoardItem, HorizAlign, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId, ShapeKind,
    TextAttributes, Track, VertAlign, Via, ViaType,
};
use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::transform_trs::rotate_point_f64;
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use super::{Context, LayerMesh, Sink, Span, next_stamp};
use crate::layers::RenderLayer;
use crate::tessellate::NO_OFFSET;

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
#[derive(Debug, Clone)]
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
pub(crate) fn printable_char_count(text: &str) -> usize {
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

/// `PAD::GetBoundingBox`, as whole board units: `(x, y, width, height)` of `extent`, the box
/// of what the pad drew on its copper and hole layers.
fn pad_box(extent: Option<[f64; 4]>) -> Option<(i64, i64, i64, i64)> {
    let [x0, y0, x1, y1] = extent.filter(|e| e[0] <= e[2] && e[1] <= e[3])?;
    let (bx, by) = (x0.floor() as i64, y0.floor() as i64);
    Some((bx, by, x1.ceil() as i64 - bx, y1.ceil() as i64 - by))
}

/// `PAD::ViewGetLOD`: names show once the pad's smaller side is half a millimetre on the
/// view's scale.
fn pad_lod((_, _, bw, bh): (i64, i64, i64, i64)) -> f64 {
    lod_scale_for_threshold(bw.min(bh), PAD_NAME_THRESHOLD)
}

/// `PAD::IsNoConnectPad`.
fn is_no_connect(pad: &Pad) -> bool {
    pad.pin_type.contains("no_connect")
}

/// `draw( const PAD* )` on its net-name layer: the pad number over the net name, fitted to
/// the pad's box and turned upright to its longer side. `extent` is the box of what the pad
/// drew on its copper and hole layers.
fn draw_pad_netname(
    ctx: &Context,
    sink: &mut Sink,
    pad: &Pad,
    t: Option<&TransformTrs>,
    extent: Option<[f64; 4]>,
) {
    let Some(layer) = pad_netname_layer(pad) else {
        return;
    };
    let Some((bx, by, bw, bh)) = pad_box(extent) else {
        return;
    };
    let mut pad_number = unescape_string(&pad.number);
    // `m_NetNames` and `m_DisplayPadNumbers` each blank their text, and the rest takes the room.
    let mut netname = if ctx.options.hide_pad_net_names {
        String::new()
    } else {
        display_netname(ctx, pad.net.as_deref())
    };
    // `PAD::IsNoConnectPad` and `PAD::IsFreePad` mark the pad whatever `m_NetNames` says.
    if is_no_connect(pad) {
        netname = "x".to_string();
    } else if pad.is_free_pad() {
        netname = "*".to_string();
    }
    if ctx.options.hide_pad_numbers {
        pad_number.clear();
    }
    if netname.is_empty() && pad_number.is_empty() {
        return;
    }

    let lod = pad_lod((bx, by, bw, bh));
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
            let s = &lf_board::pad_shape::rebake_primitive(
                &number_box.shape,
                pad.primitive_lib_scale(t),
                ctx.max_error,
            );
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

/// `PCB_VIA::ViewGetLOD` on `LAYER_VIA_NETNAMES`: names show once the via is 10 mm wide on
/// the view's scale. The width is `GetWidth( ToLAYER_ID( LAYER_VIA_NETNAMES ) )`, which the
/// padstack answers with its F.Cu size.
fn via_lod(via: &Via) -> f64 {
    lod_scale_for_threshold(i64::from(via.width(PcbLayerId::F_CU)), VIA_NAME_THRESHOLD)
}

/// `draw( const PCB_VIA* )` on `LAYER_VIA_NETNAMES`: the net name in the via, and for a
/// blind, buried or micro via the copper layers it spans (`1-4`) above it.
fn draw_via_netname(ctx: &Context, sink: &mut Sink, via: &Via) {
    let show_nets =
        !ctx.options.hide_via_net_names && via.net.as_deref().is_some_and(|n| !n.is_empty());
    let show_layers = via.via_type != ViaType::Through;
    if !show_nets && !show_layers {
        return;
    }
    let width = via.width(PcbLayerId::F_CU);
    let lod = via_lod(via);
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

/// The view a track's names are laid out for: `renderNetNameForSegment` spaces them by the
/// viewport's size and draws those inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TrackView {
    /// The viewport's width and height in board units.
    pub(super) size: (f64, f64),
    /// The box a name's position must be inside to be drawn, in board units.
    pub(super) clip: [f64; 4],
}

/// `renderNetNameForSegment`'s placements for a track from `start` to `end`: one name per
/// viewport length, evenly spaced, along the track and turned to read left to right or
/// upwards, keeping those inside `view.clip`. None when the track is shorter than its name.
pub(super) fn segment_name_positions(
    start: Vector2I,
    end: Vector2I,
    width: i32,
    name: &str,
    view: &TrackView,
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
    let (view_w, view_h) = view.size;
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
    let [x0, y0, x1, y1] = view.clip;
    (1..divisions)
        .map(|ii| {
            let k = f64::from(ii) / f64::from(divisions);
            Vector2I::new(
                (f64::from(start.x) + dx * k) as i32,
                (f64::from(start.y) + dy * k) as i32,
            )
        })
        // "if( viewport.Contains( textPosition ) )".
        .filter(|at| {
            let (x, y) = (f64::from(at.x), f64::from(at.y));
            x >= x0 && x <= x1 && y >= y0 && y <= y1
        })
        .map(|at| (at, orientation))
        .collect()
}

/// `PCB_TRACK::ViewGetLOD` on its net-name layer: names show once the track is 4 mm wide on
/// the view's scale. `None` for a track that draws no name: one on no net or off copper.
fn track_lod(track: &Track) -> Option<f64> {
    // `GetNetCode() <= NETINFO_LIST::UNCONNECTED`.
    if track.net.as_deref().is_none_or(str::is_empty) || !track.layer.is_copper() {
        return None;
    }
    let lod = lod_scale_for_threshold(i64::from(track.width), TRACK_NAME_THRESHOLD);
    (lod != LOD_HIDE).then_some(lod)
}

/// `draw( const PCB_TRACK* )` and `draw( const PCB_ARC* )` on the track's net-name layer:
/// the net name along a track, laid out for `view`, or once at an arc's middle along its
/// tangent.
fn draw_track_netname(
    ctx: &Context,
    sink: &mut Sink,
    track: &Track,
    mid: Option<Vector2I>,
    view: &TrackView,
) {
    let Some(lod) = track_lod(track) else {
        return;
    };
    let netname = display_netname(ctx, track.net.as_deref());
    if netname.is_empty() {
        return;
    }
    let width = track.width;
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
            ArcName::Chord => segment_name_positions(track.start, track.end, width, &netname, view),
            ArcName::At(at, angle) => vec![(at, angle)],
            ArcName::None => Vec::new(),
        },
        None => segment_name_positions(track.start, track.end, width, &netname, view),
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

/// An item that draws a pad number or a net name, as the scene build found it: the names
/// themselves are drawn only when a view needs them (see [`Names`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NameItem {
    /// The top-level item that drew it: the footprint of a pad.
    owner: ItemId,
    /// The pad, via or track.
    item: ItemId,
    /// A track or arc, whose names depend on the view.
    track: bool,
    /// Where its names can be, `[x_min, y_min, x_max, y_max]` in board units.
    bbox: [f64; 4],
    /// Its `ViewGetLOD` scale.
    lod: f64,
}

/// Notes the pad the sink is drawing, whose holes and copper took up `extent`.
pub(super) fn note_pad(sink: &mut Sink, pad: &Pad, extent: Option<[f64; 4]>) {
    if pad_netname_layer(pad).is_none() {
        return;
    }
    if pad.number.is_empty() && pad.net.as_deref().is_none_or(str::is_empty) && !is_no_connect(pad)
    {
        return;
    }
    let Some(b) = pad_box(extent) else {
        return;
    };
    let lod = pad_lod(b);
    if lod == LOD_HIDE {
        return;
    }
    let (x, y, w, h) = (b.0 as f64, b.1 as f64, b.2 as f64, b.3 as f64);
    let (owner, item) = (sink.owner, sink.item);
    sink.names.push(NameItem {
        owner,
        item,
        track: false,
        bbox: [x, y, x + w, y + h],
        lod,
    });
}

/// Notes the via the sink is drawing.
pub(super) fn note_via(sink: &mut Sink, via: &Via) {
    let show_nets = via.net.as_deref().is_some_and(|n| !n.is_empty());
    if !show_nets && via.via_type == ViaType::Through {
        return;
    }
    let lod = via_lod(via);
    if lod == LOD_HIDE {
        return;
    }
    let r = f64::from(via.width(PcbLayerId::F_CU)) / 2.0;
    let (x, y) = (f64::from(via.position.x), f64::from(via.position.y));
    let (owner, item) = (sink.owner, sink.item);
    sink.names.push(NameItem {
        owner,
        item,
        track: false,
        bbox: [x - r, y - r, x + r, y + r],
        lod,
    });
}

/// Notes the track or arc the sink is drawing. An arc's name sits at its middle, so the box
/// of its ends and middle holds it.
pub(super) fn note_track(sink: &mut Sink, track: &Track, mid: Option<Vector2I>) {
    let Some(lod) = track_lod(track) else {
        return;
    };
    let r = f64::from(track.width) / 2.0;
    let mut bbox = [f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY];
    for p in [Some(track.start), Some(track.end), mid]
        .into_iter()
        .flatten()
    {
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        bbox = [
            bbox[0].min(x - r),
            bbox[1].min(y - r),
            bbox[2].max(x + r),
            bbox[3].max(y + r),
        ];
    }
    let (owner, item) = (sink.owner, sink.item);
    sink.names.push(NameItem {
        owner,
        item,
        track: true,
        bbox,
        lod,
    });
}

/// The view a layout is for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Laid {
    /// The viewport asked for, in board units.
    viewport: [f64; 4],
    /// The view scale asked for.
    scale: f64,
    /// The band `scale` is in: see [`band_of`].
    band: i32,
    /// The viewport grown by half its size on each side: the names of what is in here are
    /// drawn.
    region: [f64; 4],
    /// The viewport's width and height, which a track's names are spaced by.
    size: (f64, f64),
}

impl Laid {
    fn of(viewport: [f64; 4], scale: f64) -> Laid {
        let size = (viewport[2] - viewport[0], viewport[3] - viewport[1]);
        Laid {
            viewport,
            scale,
            band: band_of(scale),
            region: [
                viewport[0] - size.0 / 2.0,
                viewport[1] - size.1 / 2.0,
                viewport[2] + size.0 / 2.0,
                viewport[3] + size.1 / 2.0,
            ],
            size,
        }
    }

    /// Whether a layout for this view stands for `view`: same band, a viewport inside the
    /// region, and a size within √2.
    fn covers(&self, view: &Laid) -> bool {
        let similar = |a: f64, b: f64| (a / b).max(b / a) <= std::f64::consts::SQRT_2;
        self.band == view.band
            && contains(self.region, view.viewport)
            && similar(self.size.0, view.size.0)
            && similar(self.size.1, view.size.1)
    }
}

/// Scales in one band, a factor of √2 wide, share a layout: `floor( 2 log2( scale ) )`.
fn band_of(scale: f64) -> i32 {
    (2.0 * scale.max(1e-12).log2()).floor() as i32
}

/// The top of band `band`: items whose level is below it are drawn for a view in it.
fn band_top(band: i32) -> f64 {
    (f64::from(band + 1) / 2.0).exp2()
}

fn intersects(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

fn contains(outer: [f64; 4], inner: [f64; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

/// An item whose names a set holds, and where they are.
#[derive(Debug, Clone, PartialEq)]
struct Built {
    owner: ItemId,
    /// A track or arc, whose names depend on the view.
    track: bool,
    /// Its spans: each one's layer and place in that layer's spans.
    spans: Vec<(RenderLayer, u32)>,
}

/// Name meshes laid out for one view, and where each item's names are in them.
#[derive(Debug, Clone, Default)]
struct NameSet {
    /// The view; `None` for the empty set a scene starts with.
    laid: Option<Laid>,
    layers: BTreeMap<RenderLayer, LayerMesh>,
    /// The items whose names the meshes hold.
    built: HashMap<ItemId, Built>,
    /// An edit dropped names or added an item the layout would draw.
    dirty: bool,
}

impl NameSet {
    fn new(laid: Laid) -> NameSet {
        NameSet {
            laid: Some(laid),
            ..NameSet::default()
        }
    }

    /// Whether `item` would draw here, below the band's top and meeting the region.
    fn wants(&self, item: &NameItem) -> bool {
        self.laid
            .is_some_and(|l| item.lod < band_top(l.band) && intersects(item.bbox, l.region))
    }

    /// `item`'s names here, if they are what a layout for `target` draws. A pad's or a via's
    /// don't depend on the view. A track's are spaced by the view's size and kept inside its
    /// region, so they hold for the same size and either the same region or two that both
    /// take in the whole track.
    fn holds_for(&self, item: &NameItem, target: &Laid) -> Option<&Built> {
        let built = self.built.get(&item.item)?;
        if !built.track {
            return Some(built);
        }
        let laid = self.laid?;
        let same = laid.size == target.size
            && (laid.region == target.region
                || (contains(laid.region, item.bbox) && contains(target.region, item.bbox)));
        same.then_some(built)
    }

    /// Drops the names of `ids`.
    fn drop_names(&mut self, ids: &BTreeSet<ItemId>) {
        for id in ids {
            self.built.remove(id);
        }
        let mut compacted = false;
        for mesh in self.layers.values_mut() {
            compacted |= mesh.remove_owners(ids);
        }
        self.layers
            .retain(|_, mesh| mesh.spans.iter().any(|span| !span.dead));
        if compacted {
            self.reindex();
        }
    }

    /// Finds each item's spans again, after a compaction moved them.
    fn reindex(&mut self) {
        for built in self.built.values_mut() {
            built.spans.clear();
        }
        for (layer, mesh) in &self.layers {
            for (k, span) in mesh.spans.iter().enumerate() {
                if let Some(built) = self.built.get_mut(&span.item).filter(|_| !span.dead) {
                    built.spans.push((*layer, k as u32));
                }
            }
        }
    }

    /// Puts `item`'s names in this set: copied from the first of `sources` that holds them
    /// for this view, else drawn. Gives whether they were drawn.
    fn place<'s>(
        &mut self,
        ctx: &Context,
        item: &NameItem,
        sources: impl IntoIterator<Item = &'s NameSet>,
    ) -> bool {
        let laid = self.laid.expect("a set being laid out has a view");
        for source in sources {
            if let Some(built) = source.holds_for(item, &laid) {
                let mut spans = Vec::with_capacity(built.spans.len());
                for &(layer, k) in &built.spans {
                    let from = &source.layers[&layer];
                    let span = &from.spans[k as usize];
                    let at = append_span(self.layers.entry(layer).or_default(), from, span);
                    if spans.last() != Some(&(layer, at)) {
                        spans.push((layer, at));
                    }
                }
                self.built.insert(
                    item.item,
                    Built {
                        owner: item.owner,
                        track: item.track,
                        spans,
                    },
                );
                return false;
            }
        }
        let view = TrackView {
            size: laid.size,
            clip: laid.region,
        };
        let (mut images, mut decoded) = (Vec::new(), HashMap::new());
        let mut sink = Sink::new(&mut self.layers, &mut images, &mut decoded, item.item);
        draw_names(ctx, &mut sink, item, &view);
        let drawn = std::mem::take(&mut sink.drawn);
        // An item's spans are the last ones on each layer it drew on.
        let mut spans = Vec::new();
        for layer in drawn {
            let mesh = &self.layers[&layer];
            let first = mesh
                .spans
                .iter()
                .rposition(|s| s.item != item.item)
                .map_or(0, |k| k + 1);
            spans.extend((first..mesh.spans.len()).map(|k| (layer, k as u32)));
        }
        self.built.insert(
            item.item,
            Built {
                owner: item.owner,
                track: item.track,
                spans,
            },
        );
        true
    }
}

/// Appends a span of `from` to `out`, as drawing it there would have, and gives its place in
/// `out`'s spans.
fn append_span(out: &mut LayerMesh, from: &LayerMesh, span: &Span) -> u32 {
    let (v0, v1) = (span.vertices.0 as usize, span.vertices.1 as usize);
    let (i0, i1) = (span.indices.0 as usize, span.indices.1 as usize);
    let base = out.mesh.vertices.len();
    let first = out.mesh.indices.len();
    out.mesh
        .vertices
        .extend_from_slice(&from.mesh.vertices[v0..v1]);
    if !from.mesh.offsets.is_empty() {
        // The earlier vertices get offsets now, which a renderer may not hold.
        if out.mesh.offsets.is_empty() && base > 0 && out.base != 0 {
            out.base = next_stamp();
            out.blanked.clear();
        }
        out.mesh.offsets.resize(base, NO_OFFSET);
        out.mesh
            .offsets
            .extend_from_slice(&from.mesh.offsets[v0..v1]);
    } else if !out.mesh.offsets.is_empty() {
        out.mesh.offsets.resize(out.mesh.vertices.len(), NO_OFFSET);
    }
    let shift = base as u32;
    out.mesh.indices.extend(
        from.mesh.indices[i0..i1]
            .iter()
            .map(|i| i - span.vertices.0 + shift),
    );
    let (v1, i1) = (
        out.mesh.vertices.len() as u32,
        out.mesh.indices.len() as u32,
    );
    match out.spans.last_mut() {
        Some(last)
            if !last.dead
                && last.owner == span.owner
                && last.item == span.item
                && last.lod == span.lod
                && last.flip == span.flip
                && last.vertices.1 == shift =>
        {
            last.vertices.1 = v1;
            last.indices.1 = i1;
        }
        _ => out.spans.push(Span {
            dead: false,
            vertices: (shift, v1),
            indices: (first as u32, i1),
            ..*span
        }),
    }
    (out.spans.len() - 1) as u32
}

/// How far a pending layout has got.
#[derive(Debug, Clone)]
struct Job {
    /// The names laid out so far.
    pending: NameSet,
    /// The view is the previous band's, whose names are swapped back in whole.
    reuse: bool,
    /// The order key ([`order_key`]) of the last item scanned. It stands through edits,
    /// which move the items' places but not their order, so the scan goes on from there.
    cursor: Option<(f64, ItemId)>,
    scan_done: bool,
    /// The items the region holds, in level order as the scan found them; an edit takes its
    /// items out, and puts at the end those the scan has gone past that the region holds now.
    wanted: Vec<NameItem>,
    /// How many of `wanted` have been placed in `pending`.
    next: usize,
    /// Layouts superseded before they finished, whose names are copied where they still
    /// hold.
    salvage: Vec<NameSet>,
}

/// Where an item comes in the items' order: by level, then by item.
fn order_key(item: &NameItem) -> (f64, ItemId) {
    (item.lod, item.item)
}

fn order(a: (f64, ItemId), b: (f64, ItemId)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
}

/// How many items a scan goes through between looks at the clock.
const SCAN_CHUNK: usize = 4096;

/// How many superseded layouts a job keeps to copy from.
const SALVAGE: usize = 2;

impl Job {
    fn new(laid: Laid, salvage: Vec<NameSet>) -> Job {
        Job {
            pending: NameSet::new(laid),
            reuse: false,
            cursor: None,
            scan_done: false,
            wanted: Vec::new(),
            next: 0,
            salvage,
        }
    }

    /// Whether the scan has gone past `item`'s place in the order.
    fn scanned(&self, item: &NameItem) -> bool {
        self.scan_done
            || self
                .cursor
                .is_some_and(|c| order(order_key(item), c).is_le())
    }

    /// Keeps a superseded layout to copy from, the fullest ones when there are too many.
    fn keep(&mut self, set: NameSet) {
        if !set.built.is_empty() {
            self.salvage.push(set);
            if self.salvage.len() > SALVAGE {
                let smallest = (0..self.salvage.len())
                    .min_by_key(|&k| self.salvage[k].built.len())
                    .expect("salvage");
                self.salvage.remove(smallest);
            }
        }
    }
}

/// What [`super::Scene::step`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    /// No layout is pending.
    Idle,
    /// The pending layout went on but isn't done; the names drawn are as they were.
    Working,
    /// The pending layout finished and its names replaced those drawn.
    Swapped,
}

/// Pad numbers and net names, drawn for the items a view needs, as KiCad's `VIEW` draws an
/// item's net-name layer only when a viewport query finds it and `IsShownAtScale` passes, and
/// `PCB_EDIT_FRAME::redrawNetnames` lays out a track's names again as the view moves.
///
/// A layout covers a region, the viewport grown by half its size on each side, and a band of
/// scales a factor of √2 wide: it draws the names of every item whose box meets the region
/// and whose level is below the band's top, and the renderer leaves out those whose level is
/// above the frame's scale. A view is laid out again only when its viewport leaves the
/// region, its scale leaves the band, or its size changes by more than √2; a pan or zoom
/// inside them costs nothing.
///
/// A new layout is a job, built a slice at a time ([`Names::step`]) into meshes of its own
/// while the names shown stay as they are, and swapped in whole once done. It copies the
/// names that still hold from the set shown, from the set of the band shown before it and from
/// layouts it superseded, and draws the rest. A track's names are spaced by the viewport and
/// kept only inside the region, so they are drawn again when the view's size changes, and
/// those that were cut off at the region's edge when the region moves. The names come out in
/// level order, then by item, however they were reached.
///
/// The set shown before the last swap is kept, when its band differs, so zooming back over a
/// band's edge swaps it back in without drawing. An edit (through
/// [`super::Scene::update_items`]) drops what changed from every set and draws it again
/// for the set shown at once.
#[derive(Debug, Clone, Default)]
pub(super) struct Names {
    /// Every item that draws a name, in level order and then by item once `sorted`.
    items: Vec<NameItem>,
    sorted: bool,
    /// The names drawn.
    shown: NameSet,
    /// The names of the band shown before.
    previous: Option<NameSet>,
    /// The layout under way.
    job: Option<Job>,
    /// The nets' display names, kept between a job's steps.
    display: Option<DisplayNames>,
    /// How many items' names have been drawn rather than copied, for tests.
    drawn: usize,
}

impl Names {
    /// The name meshes drawn.
    pub(super) fn layers(&self) -> &BTreeMap<RenderLayer, LayerMesh> {
        &self.shown.layers
    }

    /// How many items' names have been drawn rather than copied.
    #[cfg(test)]
    pub(super) fn drawn(&self) -> usize {
        self.drawn
    }

    /// How many items are below the top of `scale`'s band, and the scan's chunk.
    #[cfg(test)]
    pub(super) fn items_below(&mut self, scale: f64) -> (usize, usize) {
        self.sort();
        let top = band_top(band_of(scale));
        (self.items.partition_point(|i| i.lod < top), SCAN_CHUNK)
    }

    /// Every set of names, drawn or not.
    fn sets_mut(&mut self) -> impl Iterator<Item = &mut NameSet> {
        let job = self.job.as_mut();
        let (pending, salvage) = match job {
            Some(job) => (Some(&mut job.pending), Some(job.salvage.iter_mut())),
            None => (None, None),
        };
        std::iter::once(&mut self.shown)
            .chain(self.previous.as_mut())
            .chain(pending)
            .chain(salvage.into_iter().flatten())
    }

    fn sort(&mut self) {
        if !self.sorted {
            self.items.sort_by(|a, b| order(order_key(a), order_key(b)));
            self.sorted = true;
        }
    }

    /// Puts the items in level order, once a scene is built.
    pub(super) fn settle(&mut self) {
        self.sort();
    }

    /// Takes in the items one top-level item noted while it was drawn.
    pub(super) fn add(&mut self, items: Vec<NameItem>) {
        if items.is_empty() {
            return;
        }
        for set in std::iter::once(&mut self.shown).chain(self.previous.as_mut()) {
            set.dirty |= items.iter().any(|i| set.wants(i));
        }
        if let Some(job) = &mut self.job {
            // What the pending layout would draw of those the scan has gone past, placed after
            // the rest; the scan finds the others.
            let wanted: Vec<NameItem> = items
                .iter()
                .filter(|i| job.scanned(i) && job.pending.wants(i))
                .cloned()
                .collect();
            job.wanted.extend(wanted);
        }
        self.items.extend(items);
        self.sorted = false;
    }

    /// Drops the pads' drawn names, to be laid out again.
    pub(super) fn forget_pads(&mut self) {
        let pads: BTreeSet<ItemId> = self
            .items
            .iter()
            .filter(|i| !i.track)
            .map(|i| i.item)
            .collect();
        // Vias note themselves the same way; dropping their names too only draws them again.
        let mut any = false;
        for set in self.sets_mut() {
            let built: BTreeSet<ItemId> = pads
                .iter()
                .filter(|id| set.built.contains_key(id))
                .copied()
                .collect();
            if !built.is_empty() {
                set.drop_names(&built);
                set.dirty = true;
                any = true;
            }
        }
        // The pads the pending layout placed and lost go after the rest, to be placed again.
        if any && let Some(job) = &mut self.job {
            let (kept, lost): (Vec<NameItem>, Vec<NameItem>) = job
                .wanted
                .drain(..job.next)
                .partition(|i| job.pending.built.contains_key(&i.item));
            job.next = kept.len();
            let rest = std::mem::take(&mut job.wanted);
            job.wanted = kept;
            job.wanted.extend(rest);
            job.wanted.extend(lost);
        }
    }

    /// Forgets what `owners` noted and drew.
    pub(super) fn forget(&mut self, owners: &BTreeSet<ItemId>) {
        let before = self.items.len();
        self.items.retain(|i| !owners.contains(&i.owner));
        if self.items.len() != before
            && let Some(job) = &mut self.job
        {
            let placed = job.wanted[..job.next]
                .iter()
                .filter(|i| owners.contains(&i.owner))
                .count();
            job.wanted.retain(|i| !owners.contains(&i.owner));
            job.next -= placed;
        }
        for set in self.sets_mut() {
            let gone: BTreeSet<ItemId> = set
                .built
                .iter()
                .filter(|(_, b)| owners.contains(&b.owner))
                .map(|(id, _)| *id)
                .collect();
            if !gone.is_empty() {
                set.drop_names(&gone);
                set.dirty = true;
            }
        }
    }

    /// Drops the display names kept between steps if the board's nets are no longer those
    /// they were worked out for: they depend on the set of net names alone.
    pub(super) fn check_display(&mut self, board: &Board) {
        if let Some(display) = &self.display
            && !(display.0.len() == board.nets.len()
                && board.nets.iter().all(|n| display.0.contains_key(&n.name)))
        {
            self.display = None;
        }
    }

    /// The viewport and scale last asked for.
    pub(super) fn view(&self) -> Option<([f64; 4], f64)> {
        self.job
            .as_ref()
            .and_then(|j| j.pending.laid)
            .or(self.shown.laid)
            .map(|l| (l.viewport, l.scale))
    }

    /// Whether a layout is pending.
    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
    }

    /// Lays the shown names out again, at once, if an edit changed what they draw. Gives
    /// whether the meshes changed.
    pub(super) fn refresh(&mut self, ctx: &Context) -> bool {
        let Some(laid) = self.shown.laid.filter(|_| self.shown.dirty) else {
            return false;
        };
        self.shown.dirty = false;
        self.sort();
        let top = band_top(laid.band);
        let shown = self.items.partition_point(|i| i.lod < top);
        let wanted: Vec<usize> = (0..shown)
            .filter(|&k| intersects(self.items[k].bbox, laid.region))
            .collect();
        let wanted_ids: HashSet<ItemId> = wanted.iter().map(|&k| self.items[k].item).collect();
        let stale: BTreeSet<ItemId> = self
            .shown
            .built
            .keys()
            .filter(|id| !wanted_ids.contains(id))
            .copied()
            .collect();
        let mut changed = !stale.is_empty();
        if changed {
            self.shown.drop_names(&stale);
        }
        for k in wanted {
            let item = &self.items[k];
            if !self.shown.built.contains_key(&item.item) {
                self.shown.place(ctx, item, std::iter::empty());
                self.drawn += 1;
                changed |= !self.shown.built[&item.item].spans.is_empty();
            }
        }
        if changed {
            for mesh in self.shown.layers.values_mut() {
                mesh.stamp = next_stamp();
            }
        }
        changed
    }

    /// Asks for the names of a view of `viewport` (board units) at `scale`. Nothing is laid
    /// out here: a job is started, or replaced, for [`Names::step`] to do, unless the names
    /// shown or the job under way already cover the view. Gives whether a job is pending.
    pub(super) fn request(&mut self, viewport: [f64; 4], scale: f64) -> bool {
        let view = Laid::of(viewport, scale);
        if let Some(job) = &self.job
            && job.pending.laid.is_some_and(|l| l.covers(&view))
        {
            return true;
        }
        let old = self.job.take();
        if self.shown.laid.is_some_and(|l| l.covers(&view)) {
            return false;
        }
        let salvage = match old {
            Some(mut old) => {
                let pending = std::mem::take(&mut old.pending);
                old.keep(pending);
                old.salvage
            }
            None => Vec::new(),
        };
        let job = match self.previous.as_ref().and_then(|p| p.laid) {
            Some(laid) if laid.covers(&view) => Job {
                reuse: true,
                ..Job::new(laid, salvage)
            },
            _ => Job::new(view, salvage),
        };
        self.job = Some(job);
        true
    }

    /// Works on the pending layout until `now()` reaches `deadline`, doing at least one piece
    /// of work, and swaps it in once it is done.
    pub(super) fn step(
        &mut self,
        ctx: &Context,
        now: &dyn Fn() -> f64,
        deadline: f64,
    ) -> StepResult {
        let Some(job) = &mut self.job else {
            return StepResult::Idle;
        };
        if job.reuse {
            job.reuse = false;
            if let Some(previous) = self
                .previous
                .take_if(|p| !p.dirty && p.laid == job.pending.laid)
            {
                self.job = None;
                self.install(previous);
                return StepResult::Swapped;
            }
        }
        self.sort();
        let Some(job) = &mut self.job else {
            return StepResult::Idle;
        };
        let laid = job.pending.laid.expect("a job has a view");
        if !job.scan_done {
            let top = band_top(laid.band);
            let shown = self.items.partition_point(|i| i.lod < top);
            // On from the last item scanned, wherever edits have moved it.
            let mut from = match job.cursor {
                Some(c) => self
                    .items
                    .partition_point(|i| order(order_key(i), c).is_le()),
                None => 0,
            };
            while from < shown {
                let end = (from + SCAN_CHUNK).min(shown);
                job.wanted.extend(
                    self.items[from..end]
                        .iter()
                        .filter(|i| intersects(i.bbox, laid.region))
                        .cloned(),
                );
                job.cursor = Some(order_key(&self.items[end - 1]));
                from = end;
                if from < shown && now() >= deadline {
                    return StepResult::Working;
                }
            }
            job.scan_done = true;
            // The scan is a piece of work of its own.
            if now() >= deadline {
                return StepResult::Working;
            }
        }
        let mut work = 0;
        while job.next < job.wanted.len() {
            let item = &job.wanted[job.next];
            if job.pending.built.contains_key(&item.item) {
                job.next += 1;
                continue;
            }
            let sources = std::iter::once(&self.shown)
                .chain(job.salvage.iter().rev())
                .chain(self.previous.as_ref());
            if job.pending.place(ctx, item, sources) {
                self.drawn += 1;
                work += 16;
            } else {
                work += 1;
            }
            job.next += 1;
            if work >= 16 {
                work = 0;
                if job.next < job.wanted.len() && now() >= deadline {
                    return StepResult::Working;
                }
            }
        }
        let done = self.job.take().expect("the job").pending;
        self.install(done);
        StepResult::Swapped
    }

    /// Shows `set`, keeping the set shown before when its band differs.
    fn install(&mut self, mut set: NameSet) {
        for mesh in set.layers.values_mut() {
            mesh.stamp = next_stamp();
        }
        let old = std::mem::replace(&mut self.shown, set);
        if let (Some(was), Some(now)) = (old.laid, self.shown.laid)
            && was.band != now.band
        {
            self.previous = Some(old);
        }
    }

    /// Draws the names of `items` that the names shown would draw, laid out for their view,
    /// into `layers`: what [`Names::refresh`] would add for them were they on the board.
    pub(super) fn draw_shown(
        &self,
        ctx: &Context,
        items: &[NameItem],
        layers: &mut BTreeMap<RenderLayer, LayerMesh>,
    ) {
        let Some(laid) = self.shown.laid else {
            return;
        };
        let view = TrackView {
            size: laid.size,
            clip: laid.region,
        };
        for item in items.iter().filter(|i| self.shown.wants(i)) {
            let (mut images, mut decoded) = (Vec::new(), HashMap::new());
            let mut sink = Sink::new(layers, &mut images, &mut decoded, item.item);
            draw_names(ctx, &mut sink, item, &view);
        }
    }

    /// The display names the job worked out, kept for its next step.
    pub(super) fn take_display(&mut self) -> Option<DisplayNames> {
        self.display.take()
    }

    pub(super) fn keep_display(&mut self, display: DisplayNames) {
        self.display = Some(display);
    }
}

/// Draws one item's names.
fn draw_names(ctx: &Context, sink: &mut Sink, item: &NameItem, view: &TrackView) {
    match ctx.item(&item.item) {
        Some(BoardItem::Pad(pad)) => {
            let t = match ctx.item(&item.owner) {
                Some(BoardItem::Footprint(fp)) => Some(fp.transform),
                _ => None,
            };
            draw_pad_netname(ctx, sink, pad, t.as_ref(), Some(item.bbox));
        }
        Some(BoardItem::Via(via)) => draw_via_netname(ctx, sink, via),
        Some(BoardItem::Track(track)) => draw_track_netname(ctx, sink, track, None, view),
        Some(BoardItem::Arc(arc)) => draw_track_netname(ctx, sink, &arc.track, Some(arc.mid), view),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Copying a stroke span into a layer of fills alone fills in offsets for the vertices
    /// already there, which a renderer holding the layer from earlier doesn't have: the copy
    /// takes a new base, as drawing the stroke there does.
    #[test]
    fn a_copied_stroke_rebases_a_layer_of_fills() {
        let id = lf_board::Kiid::from_bytes([1; 16]);
        let span = |vertices, indices| Span {
            owner: id,
            item: id,
            dead: false,
            lod: 0.0,
            flip: None,
            vertices,
            indices,
        };
        let mut out = LayerMesh {
            base: next_stamp(),
            ..LayerMesh::default()
        };
        out.mesh.vertices = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        out.mesh.indices = vec![0, 1, 2];
        out.spans.push(span((0, 3), (0, 3)));
        let (base, blanked) = (out.base(), out.blanked_count());
        assert!(out.blanked_since(base, blanked).is_some());
        let mut from = LayerMesh::default();
        from.mesh.vertices = vec![[2.0, 0.0], [3.0, 0.0], [2.0, 1.0]];
        from.mesh.offsets = vec![[1, 1]; 3];
        from.mesh.indices = vec![0, 1, 2];
        from.spans.push(span((0, 3), (0, 3)));
        append_span(&mut out, &from, &from.spans[0].clone());
        assert_eq!(out.offsets().len(), 6);
        assert!(
            out.blanked_since(base, blanked).is_none(),
            "the earlier vertices' offsets changed"
        );
        assert_ne!(out.base(), 0);
    }

    #[test]
    fn printable_chars_leave_out_markup() {
        assert_eq!(printable_char_count("GND"), 3);
        assert_eq!(printable_char_count("~{RESET}"), 5);
        assert_eq!(printable_char_count("V_{CC}\t"), 3);
        assert_eq!(printable_char_count("a{b}"), 4);
    }

    #[test]
    fn bands_are_a_root_two_wide() {
        assert_eq!(band_of(1.0), 0);
        assert_eq!(band_of(1.4), 0);
        assert_eq!(band_of(1.5), 1);
        assert!((band_top(0) - std::f64::consts::SQRT_2).abs() < 1e-12);
        assert_eq!(band_top(1), 2.0);
        for scale in [0.3, 1.0, 7.7, 16.2, 300.0] {
            assert!(scale < band_top(band_of(scale)));
        }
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
