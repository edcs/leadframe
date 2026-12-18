// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_RENDER_SETTINGS::GetColor's brightened, selected and net-highlight paths, PCB_RENDER_SETTINGS::IsDimExempt, PCB_PAINTER::draw( const PCB_GROUP* )), common/render_settings.cpp (RENDER_SETTINGS::RENDER_SETTINGS's m_highlightFactor and m_selectFactor, RENDER_SETTINGS::update's m_layerColorsSel and m_layerColorsHi), include/gal/color4d.h (COLOR4D::Brightened, Darkened, GetBrightness), common/gr_text.cpp (GetPenSizeForNormal), pcbnew/tools/pcb_selection_tool.cpp (highlightInternal: a selected footprint or group selects its children) @ 2608f6001b
// Deliberate differences: emphasised items are drawn again, in their emphasis colour, just before their layer's plain draw and at its depth, so they take the place of their plain copy; KiCad recolours the item in its cached group. Items are matched by id: a selected footprint emphasises its children, and a selected group or generator its members, as KiCad's selection flags them. `NET_COLOR_MODE::RATSNEST`, KiCad's default, colours no copper by net, and the net and net-class colours of `NET_COLOR_MODE::ALL` aren't ported. A group's box is the box of what its members drew, where KiCad unions their `GetBoundingBox`. A generator draws its members' box like a group, with no name, where KiCad's painter draws nothing for a generator and a tuning pattern draws its own dashed outline. The group-edit opacity and table selection wash aren't ported.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Selection and highlighting: what is emphasised, and the colours KiCad gives it.

use std::collections::{BTreeSet, HashSet};

use lf_board::font;
use lf_board::{HorizAlign, ItemId, TextAttributes, VertAlign};
use lf_geom::{EdaAngle, Vector2I, ki_round};

use crate::colors::Color;
use crate::layers::RenderLayer;
use crate::scene::{Scene, printable_char_count};
use crate::tessellate::Mesh;

/// What a frame emphasises. Changing it doesn't touch the scene: the renderer draws the
/// emphasised items again from the scene's meshes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Emphasis {
    /// Selected items (`IsSelected`): drawn in the selection colour. A footprint selects its
    /// children, and a group or generator its members and draws its box.
    pub selected: BTreeSet<ItemId>,
    /// Items brightened on their own (`IsBrightened`, as cross-probing and the selection
    /// disambiguation menu mark them): brightened, at 0.8 alpha.
    pub highlighted: BTreeSet<ItemId>,
    /// The net to highlight: its items on copper are brightened and everything else is
    /// darkened. An empty name highlights nothing.
    pub highlight_net: Option<String>,
}

impl Emphasis {
    /// Whether it emphasises nothing.
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty() && self.highlighted.is_empty() && self.net().is_none()
    }

    /// The highlighted net, if it has a name.
    pub(crate) fn net(&self) -> Option<&str> {
        self.highlight_net.as_deref().filter(|n| !n.is_empty())
    }
}

/// How an item is emphasised, in `GetColor`'s order of precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Class {
    /// `IsBrightened`: `color.Brightened( m_selectFactor ).WithAlpha( 0.8 )`.
    Brightened,
    /// `IsSelected`: `m_layerColorsSel`, which overrides a net highlight.
    Selected,
    /// On the highlighted net: `m_layerColorsHi`.
    NetHighlight,
}

/// `m_selectFactor`.
const SELECT_FACTOR: f64 = 0.5;

/// `COLOR4D::GetBrightness`: the weighted W3C formula.
pub(crate) fn brightness(c: Color) -> f64 {
    c.r * 0.299 + c.g * 0.587 + c.b * 0.117
}

/// `COLOR4D::Brightened`.
pub(crate) fn brightened(c: Color, f: f64) -> Color {
    Color {
        r: c.r * (1.0 - f) + f,
        g: c.g * (1.0 - f) + f,
        b: c.b * (1.0 - f) + f,
        a: c.a,
    }
}

/// `COLOR4D::Darkened`.
pub(crate) fn darkened(c: Color, f: f64) -> Color {
    Color {
        r: c.r * (1.0 - f),
        g: c.g * (1.0 - f),
        b: c.b * (1.0 - f),
        a: c.a,
    }
}

/// `RENDER_SETTINGS::update`'s `m_layerColorsSel` for a layer drawn in `c`.
pub(crate) fn selected_color(c: Color, netname: bool) -> Color {
    // Skip selection brightening for things close to black, and net-name text.
    if netname || brightness(c) < 0.05 {
        return c;
    }
    // Linear brightening doesn't work well for colours near white.
    let factor = (SELECT_FACTOR * 0.5 + brightness(c).powi(3)).min(1.0);
    let sel = brightened(c, factor);
    if (brightness(sel) - brightness(c)).abs() < 0.05 {
        // Maxed out: darken instead, keeping the blue that glows.
        let k = 1.0 - SELECT_FACTOR * 0.4;
        return Color {
            r: c.r * k,
            g: c.g * k,
            b: c.b * (1.0 - factor) + factor,
            a: c.a,
        };
    }
    sel
}

/// The colour an emphasised item on `layer` draws in, from the layer's plain colour `c`.
pub(crate) fn emphasis_color(class: Class, layer: RenderLayer, c: Color) -> Color {
    match class {
        Class::Brightened => brightened(c, SELECT_FACTOR).with_alpha(0.8),
        Class::Selected => selected_color(c, layer.is_netname()),
        Class::NetHighlight => brightened(c, crate::view_options::HIGHLIGHT_FACTOR),
    }
}

/// The deepest groups nest that a selection follows, as `item_layers` caps it.
pub(crate) const MAX_GROUP_DEPTH: usize = 50;

/// An [`Emphasis`] resolved against a scene: groups expanded to their members.
pub(crate) struct Resolved<'a> {
    scene: &'a Scene,
    selected: HashSet<ItemId>,
    brightened: HashSet<ItemId>,
    net: Option<&'a str>,
    /// The selected groups and generators, whose boxes draw.
    pub groups: Vec<ItemId>,
}

impl<'a> Resolved<'a> {
    pub(crate) fn new(scene: &'a Scene, emphasis: &'a Emphasis) -> Resolved<'a> {
        let mut groups = Vec::new();
        let expand = |ids: &BTreeSet<ItemId>, groups: &mut Vec<ItemId>| {
            let mut out: HashSet<ItemId> = HashSet::new();
            let mut stack: Vec<(ItemId, usize)> = ids.iter().map(|id| (*id, 0)).collect();
            while let Some((id, depth)) = stack.pop() {
                if !out.insert(id) {
                    continue;
                }
                if let Some(group) = scene.group(&id)
                    && depth < MAX_GROUP_DEPTH
                {
                    groups.push(id);
                    stack.extend(group.members.iter().map(|m| (*m, depth + 1)));
                }
            }
            out
        };
        let selected = expand(&emphasis.selected, &mut groups);
        // Only selected groups draw their box (`draw( const PCB_GROUP* )`); a nested group
        // selected by its parent is a member, and draws its own box too, as it is selected.
        let mut ignored = Vec::new();
        let brightened = expand(&emphasis.highlighted, &mut ignored);
        Resolved {
            scene,
            selected,
            brightened,
            net: emphasis.net(),
            groups,
        }
    }

    /// The items selected and brightened, groups expanded, in order: what the emphasis
    /// meshes were built from, which a group's membership can change.
    pub(crate) fn members(&self) -> (Vec<ItemId>, Vec<ItemId>) {
        let sorted = |set: &HashSet<ItemId>| {
            let mut v: Vec<ItemId> = set.iter().copied().collect();
            v.sort_unstable();
            v
        };
        (sorted(&self.selected), sorted(&self.brightened))
    }

    /// How the triangles a span's `owner` drew for `item` are emphasised, if they are.
    pub(crate) fn class(&self, owner: &ItemId, item: &ItemId) -> Option<Class> {
        // A footprint child's, or a pad's name (whose owner is the pad), footprint.
        let parent = self.scene.parent(owner);
        let hit = |set: &HashSet<ItemId>| {
            set.contains(item) || set.contains(owner) || parent.is_some_and(|p| set.contains(&p))
        };
        if hit(&self.brightened) {
            Some(Class::Brightened)
        } else if hit(&self.selected) {
            Some(Class::Selected)
        } else if self.net.is_some() && self.scene.net(item) == self.net {
            Some(Class::NetHighlight)
        } else {
            None
        }
    }

    /// The boxes of the selected groups, with their names, as `draw( const PCB_GROUP* )`
    /// strokes them on LAYER_ANCHOR. `iu_per_px` is the view's zoom, which scales the name.
    pub(crate) fn group_boxes(&self, iu_per_px: f64, max_error: i32) -> Mesh {
        let mut mesh = Mesh::default();
        for id in &self.groups {
            let Some(group) = self.scene.group(id) else {
                continue;
            };
            let mut members = HashSet::new();
            let mut stack: Vec<(ItemId, usize)> = group.members.iter().map(|m| (*m, 0)).collect();
            while let Some((m, depth)) = stack.pop() {
                if members.insert(m)
                    && depth < MAX_GROUP_DEPTH
                    && let Some(inner) = self.scene.group(&m)
                {
                    stack.extend(inner.members.iter().map(|x| (*x, depth + 1)));
                }
            }
            if let Some(bbox) = self.scene.bounds_of(&members) {
                group_box(&mut mesh, bbox, &group.name, iu_per_px, max_error);
            }
        }
        mesh
    }
}

/// `RENDER_SETTINGS::m_outlineWidth * 2`: a group box's line width, which the renderer widens
/// to a pixel.
const GROUP_LINE_WIDTH: f64 = 2.0;

/// The size `draw( const PCB_GROUP* )` gives a group's name at `iu_per_px` board units per
/// pixel: scaled by zoom a bit, but not too much.
pub(crate) fn group_text_size(iu_per_px: f64) -> i32 {
    let pt_size = 12.0;
    // `GetScreenWorldMatrix().GetScale().x`: board units per pixel.
    let scaled = ki_round(iu_per_px * pt_size).abs();
    // `pcbIUScale.MilsToIU( ptSize )`.
    let unscaled = ki_round(pt_size * 25_400.0);
    (scaled + unscaled * 2) / 3
}

/// `draw( const PCB_GROUP* )` for a selected group: its box, and when its name fits above the
/// box, the name in a tab.
fn group_box(mesh: &mut Mesh, bbox: [f64; 4], name: &str, iu_per_px: f64, max_error: i32) {
    let [x0, y0, x1, y1] = bbox.map(|v| f64::from(ki_round(v)));
    let width = x1 - x0;
    let (tl, tr, br, bl) = ((x0, y0), (x1, y0), (x1, y1), (x0, y1));
    for (a, b) in [(tl, tr), (tr, br), (br, bl), (bl, tl)] {
        mesh.add_line(a, b, GROUP_LINE_WIDTH);
    }
    if name.is_empty() {
        return;
    }
    let text_size = group_text_size(iu_per_px);
    let offset = (
        f64::from(ki_round(width / 2.0)),
        f64::from(ki_round(-f64::from(text_size) * 0.5)),
    );
    let title = f64::from(ki_round(f64::from(text_size) * 2.0));
    if (printable_char_count(name) as f64) * f64::from(text_size) >= width {
        return;
    }
    let up = |p: (f64, f64)| (p.0, p.1 - title);
    mesh.add_line(tl, up(tl), GROUP_LINE_WIDTH);
    mesh.add_line(up(tl), up(tr), GROUP_LINE_WIDTH);
    mesh.add_line(up(tr), tr, GROUP_LINE_WIDTH);
    let attrs = TextAttributes {
        size: Vector2I::new(text_size, text_size),
        // `GetPenSizeForNormal`.
        stroke_width: ki_round(f64::from(text_size) / 8.0),
        italic: true,
        h_align: HorizAlign::Center,
        v_align: VertAlign::Bottom,
        ..TextAttributes::default()
    };
    let at = Vector2I::new(ki_round(x0 + offset.0), ki_round(y0 + offset.1));
    let pen = f64::from(attrs.stroke_width);
    for line in font::stroke_polylines(name, &attrs, at, EdaAngle::ANGLE_0) {
        mesh.add_stroke(&line, pen, max_error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_colours_follow_render_settings_update() {
        // F.Cu (200, 52, 52): brightened by 0.25 + brightness³.
        let fcu = Color::from_css_rgba(200, 52, 52, 1.0);
        let s = selected_color(fcu, false);
        let b = brightness(fcu);
        let f = 0.25 + b.powi(3);
        assert!((s.r - (fcu.r * (1.0 - f) + f)).abs() < 1e-12);
        // Near black and net names keep their colour.
        let black = Color::from_css_rgba(5, 5, 5, 1.0);
        assert_eq!(selected_color(black, false), black);
        assert_eq!(selected_color(fcu, true), fcu);
        // White can't brighten, so it darkens and keeps a glowing blue.
        let s = selected_color(Color::WHITE, false);
        assert!(
            (s.r - 0.8).abs() < 1e-12 && (s.b - 1.0).abs() < 1e-12,
            "{s:?}"
        );
        // A brightened item is at 0.8 alpha; a highlighted net's keeps its alpha.
        let zone = fcu.with_alpha(0.6);
        let layer = RenderLayer::Zone(lf_board::PcbLayerId::F_CU);
        assert_eq!(emphasis_color(Class::Brightened, layer, zone).a, 0.8);
        assert_eq!(emphasis_color(Class::NetHighlight, layer, zone).a, 0.6);
    }

    #[test]
    fn a_named_group_has_a_tab_when_its_name_fits() {
        let mut plain = Mesh::default();
        group_box(&mut plain, [0.0, 0.0, 1e7, 1e6], "", 1e4, 1000);
        assert_eq!(plain.indices.len(), 4 * 6);
        let mut named = Mesh::default();
        group_box(&mut named, [0.0, 0.0, 1e7, 1e6], "G", 1e4, 1000);
        let [_, y0, _, _] = named.bounds().unwrap();
        assert!(y0 < -1e5, "the tab rises above the box: {y0}");
        // A name too long for the box leaves the tab out.
        let mut long = Mesh::default();
        group_box(&mut long, [0.0, 0.0, 1e6, 1e6], "A LONG NAME", 1e4, 1000);
        assert_eq!(long.indices.len(), 4 * 6);
    }
}
