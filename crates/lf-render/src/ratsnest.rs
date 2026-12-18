// Ported from KiCad: pcbnew/ratsnest/ratsnest_view_item.cpp (CROSS_SIZE, CURVE_BOW, drawCross, RATSNEST_VIEW_ITEM::CurveControlPoint, RATSNEST_VIEW_ITEM::ViewDraw), pcbnew/pcbnew_settings.cpp (the defaults of m_RatsnestThickness and m_DisplayRatsnestLinesCurved), pcbnew/pcbnew_settings.h (RATSNEST_MODE) @ 2608f6001b
// Deliberate differences: the lines are built into two GPU buffers, the static lines' and the dynamic lines', kept through pans and zooms while the vertex shader keeps their width in pixels; neither part culls to the viewport, as KiCad's cached board part doesn't. A line is `m_RatsnestThickness` (half a pixel) wide, widened to the GAL's least line width of a pixel, with square ends where the GAL's are round. A curve is cut into straight pieces once, to the tolerance KiCad's pixel-padded stroke uses (a 512th of its span). Every line takes `LAYER_RATSNEST`'s colour: the net and net-class colours of `NET_COLOR_MODE` aren't ported. Nets go by name, so a hidden net the board doesn't have hides nothing. An end's `GetLocalRatsnestVisible` is held as whether it keeps the ratsnest's own setting (`a_shown`, `b_shown`), which is the flag with `m_ShowGlobalRatsnest` on and its opposite with it off, as KiCad sets every item's flag to `m_ShowGlobalRatsnest` whenever that changes; the local ratsnest tool's switches are the browser's alone, so `render_png` draws every end as shown. `RatsnestMode::None` stands for `m_ShowGlobalRatsnest` off: a line draws when either end was switched on, as KiCad's does, with no layer test, where KiCad's still follows the `RATSNEST_MODE` chosen before the ratsnest went off. `All` and `Visible` draw with it on, so both ends must show their lines. The visible-layers mode tests each end's `Board::item_layer_set`, KiCad's `GetLayerSet` (flashing plays no part, and technical layers count, as for an active F.Mask in hidden high contrast), except that a via's set lacks the F.Mask and B.Mask KiCad adds for an untented via. The anchors a drag marks `GetNoLine` are given as the items they are on (`from_connectivity_blocked`), and edges not `IsVisible` are for a drag too; its lines come in `Ratsnest::dynamic`. The dynamic lines draw in every mode, `None` too, as KiCad draws them on a UI layer of their own (`LOCAL_LAYER`). The caller works out the engine's missing connections before it takes the lines, so there is no dirty net or lock to skip a frame for. The lines draw above every board layer, where KiCad's `GAL_LAYER_ORDER` puts net names and the user layers over `LAYER_RATSNEST`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ratsnest: a line for each missing connection, between the two places it would join.
//!
//! [`Ratsnest`] holds the lines to draw: the static ones, from the connectivity engine, and the
//! dynamic ones, which follow a drag. The renderer keeps each set in a GPU buffer of its own,
//! in board units, so a pan or a zoom uploads neither and a drag uploads only the dynamic set.

use std::collections::{BTreeSet, HashSet};

use lf_board::{Board, ItemId, LayerSet};
use lf_connectivity::Connectivity;
use lf_geom::Vector2I;

use crate::colors::Color;
use crate::emphasis::{brightened, brightness, darkened};
use crate::layers::LayerMask;
use crate::view_options::{HighContrast, ViewOptions};

/// `CROSS_SIZE`: a line of no length draws as a cross reaching this far along each axis, in
/// board units.
pub const CROSS_SIZE: i32 = 200_000;

/// `CURVE_BOW`: how far a curved line's control point sits off the chord, as a fraction of the
/// span.
pub const CURVE_BOW: f64 = 0.1;

/// `m_RatsnestThickness`'s default: the width of a line, in pixels.
pub const RATSNEST_THICKNESS_PX: f64 = 0.5;

/// `GAL::SetMinLineWidth( 1.0f )`: no stroke draws thinner than a pixel.
const MIN_LINE_PX: f64 = 1.0;

/// The tolerance a curve is cut to, as a fraction of its span: `curveFilter` for a
/// pixel-padded stroke.
const CURVE_TOLERANCE: f64 = 1.0 / 512.0;

/// The most pieces a curve is cut into.
const MAX_CURVE_PIECES: u32 = 64;

/// One line of the ratsnest: a missing connection on `net`, from `a` to `b`, in board units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatsnestLine {
    pub net: String,
    pub a: Vector2I,
    pub b: Vector2I,
    /// The layers of the item at each end (`GetLayerSet`), for the visible-layers mode.
    pub a_layers: LayerSet,
    pub b_layers: LayerSet,
    /// Whether each end's item keeps the ratsnest's own setting: false for an item the local
    /// ratsnest tool switched, off with the ratsnest on and on with it off
    /// (`GetLocalRatsnestVisible`).
    pub a_shown: bool,
    pub b_shown: bool,
}

/// The lines a frame can draw: the static ratsnest, the dynamic one of a drag
/// (`GetLocalRatsnest`), and the nets whose lines are hidden (`GetHiddenNets`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ratsnest {
    pub lines: Vec<RatsnestLine>,
    pub dynamic: Vec<RatsnestLine>,
    pub hidden_nets: BTreeSet<String>,
}

impl Ratsnest {
    /// The static lines of the board's missing connections as `connectivity` has them, in its
    /// order, with no dynamic lines and no hidden nets.
    pub fn from_connectivity(board: &Board, connectivity: &Connectivity) -> Ratsnest {
        Ratsnest::from_connectivity_blocked(board, connectivity, &HashSet::new(), &HashSet::new())
    }

    /// [`Ratsnest::from_connectivity`] without the lines that have an end on a `blocked` item:
    /// those of the items being dragged (`GetNoLine`). An end on a `switched` item, one the
    /// local ratsnest tool switched, isn't shown (`a_shown`, `b_shown`).
    pub fn from_connectivity_blocked(
        board: &Board,
        connectivity: &Connectivity,
        blocked: &HashSet<ItemId>,
        switched: &HashSet<ItemId>,
    ) -> Ratsnest {
        let lines = connectivity
            .unconnected()
            .filter(|line| !blocked.contains(&line.from.id) && !blocked.contains(&line.to.id))
            .map(|line| RatsnestLine {
                net: connectivity.net_name(line.net).to_string(),
                a: line.from.pos,
                b: line.to.pos,
                a_layers: board.item_layer_set(&line.from.id),
                b_layers: board.item_layer_set(&line.to.id),
                a_shown: !switched.contains(&line.from.id),
                b_shown: !switched.contains(&line.to.id),
            })
            .collect();
        Ratsnest {
            lines,
            ..Ratsnest::default()
        }
    }
}

/// `RATSNEST_MODE`, and whether the ratsnest shows at all. As JSON it is `"all"`, `"visible"`
/// or `"none"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RatsnestMode {
    /// `RATSNEST_MODE::ALL`: every line.
    All,
    /// `RATSNEST_MODE::VISIBLE`: the lines whose ends are both on a visible layer.
    Visible,
    /// `m_ShowGlobalRatsnest` off: only the lines the local ratsnest tool switched on.
    #[default]
    None,
}

/// `CurveControlPoint`: where both control points of a curved line's cubic sit, off the chord
/// by a tenth of the span.
pub fn curve_control_point(source: (f64, f64), target: (f64, f64)) -> (f64, f64) {
    let span = (target.0 - source.0, target.1 - source.1);
    (
        source.0 + 0.5 * span.0 - CURVE_BOW * span.1,
        source.1 + 0.5 * span.1 + CURVE_BOW * span.0,
    )
}

/// The layers that count as visible for [`RatsnestMode::Visible`]: the active layer alone, of
/// whatever kind, in hidden high contrast ("other layers off"), else the shown copper layers.
pub(crate) fn visible_copper(opts: &ViewOptions, mask: &LayerMask) -> LayerSet {
    if opts.high_contrast == HighContrast::Hidden {
        LayerSet::from_layers(&[opts.active()])
    } else {
        LayerSet(mask.layers.0 & LayerSet::all_cu_mask().0)
    }
}

/// The colours the lines draw in, from `LAYER_RATSNEST`'s colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineColors {
    pub plain: Color,
    /// The static lines of the highlighted net.
    pub highlighted: Color,
    pub dynamic: Color,
}

/// `adjustColor`: brightened on a dark background and darkened on a light one, by `delta`,
/// with `alpha` capped at 1.
fn adjust(color: Color, delta: f64, alpha: f64, background: Color) -> Color {
    let c = if brightness(background) < 0.5 {
        brightened(color, delta)
    } else {
        darkened(color, delta)
    };
    c.with_alpha(alpha.min(1.0))
}

/// The colours of the lines in `color` over `background`. `dim` (`dimStatic`) is set while
/// there are dynamic lines or a highlighted net: the static lines then keep half their alpha.
pub(crate) fn line_colors(color: Color, background: Color, dim: bool) -> LineColors {
    let dynamic = adjust(color, 0.5, color.a + 0.3, background);
    let plain = if dim {
        adjust(color, 0.0, color.a / 2.0, background)
    } else {
        color
    };
    LineColors {
        plain,
        highlighted: adjust(plain, 0.8, plain.a + 0.4, background),
        dynamic,
    }
}

/// A vertex of a line's triangles: a point on the line, in board units, and how far the vertex
/// lies from it in pixels, along board X and Y. The shader turns the pixels into board units
/// for the frame's zoom.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct LineVertex {
    pub position: [f32; 2],
    pub side_px: [f32; 2],
}

/// Lines as triangles: four vertices and six indices a straight piece.
#[derive(Debug, Clone, Default)]
pub(crate) struct LineMesh {
    pub vertices: Vec<LineVertex>,
    pub indices: Vec<u32>,
}

impl LineMesh {
    /// A straight piece from `a` to `b`, half a line's width past each end. A piece of no
    /// length adds nothing.
    fn add_piece(&mut self, a: (f64, f64), b: (f64, f64)) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len == 0.0 || !len.is_finite() {
            return;
        }
        let half = RATSNEST_THICKNESS_PX.max(MIN_LINE_PX) / 2.0;
        let (ux, uy) = (dx / len * half, dy / len * half);
        let (nx, ny) = (-uy, ux);
        let at = |p: (f64, f64), sx: f64, sy: f64| LineVertex {
            position: [p.0 as f32, p.1 as f32],
            side_px: [sx as f32, sy as f32],
        };
        let base = self.vertices.len() as u32;
        self.vertices.extend([
            at(a, -ux + nx, -uy + ny),
            at(a, -ux - nx, -uy - ny),
            at(b, ux + nx, uy + ny),
            at(b, ux - nx, uy - ny),
        ]);
        self.indices
            .extend([base, base + 1, base + 2, base + 1, base + 3, base + 2]);
    }

    /// One line: `drawCross` for a line of no length, else `DrawCurve` through the control
    /// point when `curved`, else `DrawLine`.
    pub fn add_line(&mut self, a: Vector2I, b: Vector2I, curved: bool) {
        // Doubles, as a cross or a span near the coordinate limit overflows an int.
        let p = (f64::from(a.x), f64::from(a.y));
        let q = (f64::from(b.x), f64::from(b.y));
        if a == b {
            let c = f64::from(CROSS_SIZE);
            self.add_piece((p.0 - c, p.1 - c), (p.0 + c, p.1 + c));
            self.add_piece((p.0 - c, p.1 + c), (p.0 + c, p.1 - c));
        } else if curved {
            let c = curve_control_point(p, q);
            let pieces = curve_pieces(p, c, q);
            let mut from = p;
            for k in 1..=pieces {
                let t = f64::from(k) / f64::from(pieces);
                let to = cubic(p, c, c, q, t);
                self.add_piece(from, to);
                from = to;
            }
        } else {
            self.add_piece(p, q);
        }
    }
}

/// How many straight pieces keep a cubic from `p` to `q` with both control points at `c` within
/// [`CURVE_TOLERANCE`] of its span: a uniform cut strays at most `M / (8 n²)`, where `M` bounds
/// the second derivative, `6 max(|p - c|, |q - c|)`.
fn curve_pieces(p: (f64, f64), c: (f64, f64), q: (f64, f64)) -> u32 {
    let span = (q.0 - p.0).hypot(q.1 - p.1);
    let bend = (p.0 - c.0)
        .hypot(p.1 - c.1)
        .max((q.0 - c.0).hypot(q.1 - c.1));
    let tolerance = span * CURVE_TOLERANCE;
    if tolerance <= 0.0 {
        return 1;
    }
    let n = (6.0 * bend / (8.0 * tolerance)).sqrt().ceil();
    (n as u32).clamp(1, MAX_CURVE_PIECES)
}

/// The point at `t` of the cubic Bézier through `p0` to `p3`.
fn cubic(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
        a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
    )
}

/// What the static lines' triangles depend on: the lines (by a count of their changes), the
/// shape of the lines, whether the ratsnest is off, the visible layers in the visible-layers
/// mode, and the highlighted net, whose lines are drawn apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StaticKey {
    pub generation: u64,
    pub curved: bool,
    pub off: bool,
    pub visible: Option<LayerSet>,
    pub highlight: Option<String>,
}

/// The static lines `key` draws, as triangles: the plain lines first, then those of the
/// highlighted net, which start at the index the second value gives.
pub(crate) fn static_mesh(ratsnest: &Ratsnest, key: &StaticKey) -> (LineMesh, u32) {
    let mut mesh = LineMesh::default();
    let drawn = |line: &&RatsnestLine| {
        if ratsnest.hidden_nets.contains(&line.net) {
            return false;
        }
        // With `m_ShowGlobalRatsnest` on either end can turn the line off, and with it off
        // either end can turn it on.
        let show = if key.off {
            !line.a_shown || !line.b_shown
        } else {
            line.a_shown && line.b_shown
        };
        match key.visible {
            Some(visible) => {
                show && line.a_layers.0 & visible.0 != 0 && line.b_layers.0 & visible.0 != 0
            }
            None => show,
        }
    };
    let highlighted = |line: &RatsnestLine| key.highlight.as_deref() == Some(line.net.as_str());
    for line in ratsnest.lines.iter().filter(drawn) {
        if !highlighted(line) {
            mesh.add_line(line.a, line.b, key.curved);
        }
    }
    let plain = mesh.indices.len() as u32;
    for line in ratsnest.lines.iter().filter(drawn) {
        if highlighted(line) {
            mesh.add_line(line.a, line.b, key.curved);
        }
    }
    (mesh, plain)
}

/// The dynamic lines, as triangles. Only hidden nets leave one out: a drag's lines show whatever
/// the mode.
pub(crate) fn dynamic_mesh(ratsnest: &Ratsnest, curved: bool) -> LineMesh {
    let mut mesh = LineMesh::default();
    for line in &ratsnest.dynamic {
        if !ratsnest.hidden_nets.contains(&line.net) {
            mesh.add_line(line.a, line.b, curved);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_point_bows_a_tenth_to_the_left_of_the_chord() {
        let c = curve_control_point((0.0, 0.0), (100.0, 0.0));
        assert_eq!(c, (50.0, 10.0));
    }

    #[test]
    fn a_line_of_no_length_is_a_cross() {
        let mut mesh = LineMesh::default();
        mesh.add_line(Vector2I::new(5, 5), Vector2I::new(5, 5), false);
        assert_eq!(mesh.vertices.len(), 8);
        let xs: Vec<f32> = mesh.vertices.iter().map(|v| v.position[0]).collect();
        assert!(xs.contains(&(5.0 - CROSS_SIZE as f32)));
        assert!(xs.contains(&(5.0 + CROSS_SIZE as f32)));
    }

    #[test]
    fn a_curve_is_cut_into_a_few_pieces_whatever_its_span() {
        for span in [1_000, 100_000_000] {
            let mut mesh = LineMesh::default();
            mesh.add_line(Vector2I::new(0, 0), Vector2I::new(span, 0), true);
            let pieces = mesh.vertices.len() / 4;
            assert!((8..=32).contains(&pieces), "{pieces} pieces");
        }
    }

    #[test]
    fn a_dark_background_brightens_and_a_light_one_darkens() {
        let c = Color::from_css_rgba(0, 248, 255, 0.35);
        let black = Color::from_css_rgba(0, 0, 0, 1.0);
        let dark = line_colors(c, black, false);
        assert_eq!(dark.plain, c);
        assert!((dark.dynamic.a - 0.65).abs() < 1e-9);
        assert!((dark.dynamic.r - 0.5).abs() < 1e-9);
        assert!((dark.highlighted.a - 0.75).abs() < 1e-9);
        let light = line_colors(c, Color::WHITE, true);
        assert!((light.plain.a - 0.175).abs() < 1e-9);
        assert_eq!(light.dynamic.r, 0.0);
        assert!(light.highlighted.g < c.g);
    }
}
