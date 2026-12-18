// Ported from KiCad: none (tests for Leadframe's renderer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Selection, highlighting and the view options, as pixels on the software adapter.
//!
//! Each frame is 128 pixels square at 0.1 mm a pixel, centred on the origin, so the board
//! point `(x, y)` mm lands in pixel `(64 + 10 x, 64 + 10 y)`. Without a GPU adapter the frame
//! tests say so and pass, unless `LEADFRAME_REQUIRE_RENDER` is set (as on CI).

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use lf_board::{Board, BoardItem, Group, Header, ItemId, Kiid, LayerDef, PcbLayerId, Track, Zone};
use lf_geom::{ShapeLineChain, ShapePolySet, Vector2I, mm_to_iu};
use lf_render::{
    Camera, Color, Emphasis, HighContrast, LayerMask, LayerPreset, RenderLayer, Renderer, Scene,
    ViewOptions, ZoneDisplay, preset_layers,
};

const SIZE: u32 = 128;

fn board() -> Board {
    Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    })
}

fn id(n: u8) -> ItemId {
    Kiid::from_bytes([n; 16])
}

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

fn track(board: &mut Board, n: u8, from: (f64, f64), to: (f64, f64), layer: PcbLayerId, net: &str) {
    let track = Track {
        start: pt(from.0, from.1),
        end: pt(to.0, to.1),
        width: mm_to_iu(1.0),
        layer,
        net: (!net.is_empty()).then(|| net.to_string()),
        ..Track::default()
    };
    board.add_item(id(n), BoardItem::Track(track)).unwrap();
}

/// The one renderer the tests share, each holding it while it draws. A device per test, made
/// and dropped on parallel test threads, crashed Mesa's lavapipe on CI now and then (SIGSEGV).
/// The tests only read the theme, so sharing it leaves each frame as it would be alone.
fn renderer() -> Option<MutexGuard<'static, Renderer>> {
    static SHARED: OnceLock<Result<Mutex<Renderer>, String>> = OnceLock::new();
    let shared = SHARED.get_or_init(|| {
        pollster::block_on(Renderer::new_offscreen((SIZE, SIZE)))
            .map(Mutex::new)
            .map_err(|why| why.to_string())
    });
    match shared {
        // A test that failed while drawing leaves nothing half done that the next one reads.
        Ok(r) => Some(r.lock().unwrap_or_else(PoisonError::into_inner)),
        Err(why) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping the frame: {why}");
            None
        }
    }
}

fn camera() -> Camera {
    Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: f64::from(mm_to_iu(0.1)),
        ..Camera::default()
    }
}

struct Frame(Vec<u8>);

impl Frame {
    fn draw(r: &mut Renderer, scene: &Scene, opts: &ViewOptions, emphasis: &Emphasis) -> Frame {
        Frame::draw_shown(r, scene, &LayerMask::all(), opts, emphasis)
    }

    fn draw_shown(
        r: &mut Renderer,
        scene: &Scene,
        visible: &LayerMask,
        opts: &ViewOptions,
        emphasis: &Emphasis,
    ) -> Frame {
        r.draw(scene, &camera(), visible, opts, emphasis)
            .expect("a frame");
        Frame(r.read_pixels().expect("the pixels"))
    }

    /// The pixel over board point `(x, y)` mm.
    fn at(&self, x: f64, y: f64) -> [i32; 3] {
        let (px, py) = ((64.0 + 10.0 * x) as usize, (64.0 + 10.0 * y) as usize);
        let i = 4 * (py * SIZE as usize + px);
        [0, 1, 2].map(|k| i32::from(self.0[i + k]))
    }
}

fn rgb(c: Color) -> [i32; 3] {
    [c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32)
}

/// `c` drawn with its alpha over `under`.
fn over(c: Color, under: Color) -> [i32; 3] {
    rgb(Color {
        r: c.r * c.a + under.r * (1.0 - c.a),
        g: c.g * c.a + under.g * (1.0 - c.a),
        b: c.b * c.a + under.b * (1.0 - c.a),
        a: 1.0,
    })
}

#[track_caller]
fn assert_close(got: [i32; 3], want: [i32; 3], what: &str) {
    assert!(
        got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3),
        "{what}: got {got:?}, want {want:?}"
    );
}

/// `COLOR4D::Brightened`.
fn brightened(c: Color, f: f64) -> Color {
    Color {
        r: c.r * (1.0 - f) + f,
        g: c.g * (1.0 - f) + f,
        b: c.b * (1.0 - f) + f,
        a: c.a,
    }
}

/// `RENDER_SETTINGS::update`'s selection colour for a layer colour away from white.
fn selected(c: Color) -> Color {
    let brightness = c.r * 0.299 + c.g * 0.587 + c.b * 0.117;
    let factor = (0.5 * 0.5 + brightness.powi(3)).min(1.0);
    brightened(c, factor)
}

fn fcu(r: &Renderer) -> Color {
    r.theme.render_color(RenderLayer::Board(PcbLayerId::F_CU))
}

#[test]
fn selected_item_brightens() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-5.0, -2.0),
        (5.0, -2.0),
        PcbLayerId::F_CU,
        "",
    );
    track(&mut board, 2, (-5.0, 2.0), (5.0, 2.0), PcbLayerId::F_CU, "");
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let opts = ViewOptions::default();
    let base = rgb(fcu(&r));
    let emphasis = Emphasis {
        selected: BTreeSet::from([id(1)]),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &emphasis);
    assert_close(
        frame.at(0.0, -2.0),
        rgb(selected(fcu(&r))),
        "the selected track",
    );
    assert_ne!(rgb(selected(fcu(&r))), base);
    // Selection alone dims nothing: `GetLayerDim` fades only for a net highlight.
    assert_close(frame.at(0.0, 2.0), base, "the other track");
    assert_close(
        frame.at(0.0, 5.0),
        rgb(r.theme.background),
        "the background",
    );

    // An item `highlighted` on its own is brightened by the selection factor at 0.8 alpha.
    let emphasis = Emphasis {
        highlighted: BTreeSet::from([id(2)]),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &emphasis);
    let bright = brightened(fcu(&r), 0.5).with_alpha(0.8);
    assert_close(
        frame.at(0.0, 2.0),
        over(bright, r.theme.background),
        "the brightened track",
    );
    assert_close(frame.at(0.0, -2.0), base, "the plain track");

    // Clearing the selection draws the same scene plainly again.
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), base, "the deselected track");
}

#[test]
fn highlight_net_dims_others() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-5.0, -2.0),
        (5.0, -2.0),
        PcbLayerId::F_CU,
        "SIG",
    );
    track(
        &mut board,
        2,
        (-5.0, 2.0),
        (5.0, 2.0),
        PcbLayerId::F_CU,
        "GND",
    );
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let emphasis = Emphasis {
        highlight_net: Some("SIG".into()),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &ViewOptions::default(), &emphasis);
    // `m_layerColorsHi`: brightened by `m_highlightFactor`, 0.5.
    let c = fcu(&r);
    assert_close(
        frame.at(0.0, -2.0),
        rgb(brightened(c, 0.5)),
        "the highlighted net",
    );
    // `GetLayerDim`: every other item fades towards black, keeping `m_highlightFactor`.
    let dark = Color {
        r: c.r * 0.5,
        g: c.g * 0.5,
        b: c.b * 0.5,
        a: c.a,
    };
    assert_close(frame.at(0.0, 2.0), rgb(dark), "the other net");
    assert_close(
        frame.at(0.0, 5.0),
        rgb(r.theme.background),
        "the background",
    );
}

#[test]
fn highlight_empty_net_is_noop() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-5.0, -2.0),
        (5.0, -2.0),
        PcbLayerId::F_CU,
        "",
    );
    track(
        &mut board,
        2,
        (-5.0, 2.0),
        (5.0, 2.0),
        PcbLayerId::F_CU,
        "GND",
    );
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let opts = ViewOptions::default();
    let plain = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    let empty = Emphasis {
        highlight_net: Some(String::new()),
        ..Emphasis::default()
    };
    let highlighted = Frame::draw(&mut r, &scene, &opts, &empty);
    assert!(plain.0 == highlighted.0, "the empty net changed the frame");
}

#[test]
fn high_contrast_dims_inactive_layers() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-5.0, -2.0),
        (5.0, -2.0),
        PcbLayerId::F_CU,
        "",
    );
    track(&mut board, 2, (-5.0, 2.0), (5.0, 2.0), PcbLayerId::B_CU, "");
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let theme = r.theme.clone();
    let bg = theme.background;
    // `HIGH_CONTRAST_MODE::DIMMED`: an inactive layer mixes with the background, keeping
    // `m_hiContrastFactor`, 1 - 0.8.
    let dimmed = |c: Color| {
        rgb(Color {
            r: c.r * 0.2 + bg.r * 0.8,
            g: c.g * 0.2 + bg.g * 0.8,
            b: c.b * 0.2 + bg.b * 0.8,
            a: 1.0,
        })
    };
    let f = theme.render_color(RenderLayer::Board(PcbLayerId::F_CU));
    let b = theme.render_color(RenderLayer::Board(PcbLayerId::B_CU));
    let mut opts = ViewOptions {
        high_contrast: HighContrast::Dimmed,
        active_layer: Some(PcbLayerId::F_CU),
        ..ViewOptions::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), rgb(f), "F.Cu, active");
    assert_close(frame.at(0.0, 2.0), dimmed(b), "B.Cu, inactive");

    opts.active_layer = Some(PcbLayerId::B_CU);
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), dimmed(f), "F.Cu, inactive");
    assert_close(frame.at(0.0, 2.0), rgb(b), "B.Cu, active");

    // A selected item is exempt from the dimming.
    let emphasis = Emphasis {
        selected: BTreeSet::from([id(1)]),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &emphasis);
    assert_close(frame.at(0.0, -2.0), rgb(selected(f)), "selected on F.Cu");

    // Without high contrast nothing dims, whatever the active layer.
    opts.high_contrast = HighContrast::Normal;
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), rgb(f), "F.Cu, normal");
}

/// `HIGH_CONTRAST_MODE::HIDDEN`: only the active layer draws. Selected items stay bright, as
/// `GetColor` skips the high-contrast block for them.
#[test]
fn hidden_high_contrast_draws_only_active_layers() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-5.0, -2.0),
        (5.0, -2.0),
        PcbLayerId::F_CU,
        "",
    );
    track(&mut board, 2, (-5.0, 2.0), (5.0, 2.0), PcbLayerId::B_CU, "");
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let bg = rgb(r.theme.background);
    let f = rgb(r.theme.render_color(RenderLayer::Board(PcbLayerId::F_CU)));
    let b_color = r.theme.render_color(RenderLayer::Board(PcbLayerId::B_CU));
    let b = rgb(b_color);
    let mut opts = ViewOptions {
        high_contrast: HighContrast::Hidden,
        active_layer: Some(PcbLayerId::F_CU),
        ..ViewOptions::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), f, "F.Cu, active");
    assert_close(frame.at(0.0, 2.0), bg, "B.Cu, hidden");
    let emphasis = Emphasis {
        selected: BTreeSet::from([id(2)]),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &emphasis);
    assert_close(
        frame.at(0.0, 2.0),
        rgb(selected(b_color)),
        "selected on hidden B.Cu stays bright",
    );

    opts.active_layer = Some(PcbLayerId::B_CU);
    let frame = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(frame.at(0.0, -2.0), bg, "F.Cu, hidden");
    assert_close(frame.at(0.0, 2.0), b, "B.Cu, active");
}

fn square(half: f64) -> ShapePolySet {
    let mut set = ShapePolySet::default();
    set.add_outline(ShapeLineChain::from_points(
        vec![
            pt(-half, -half),
            pt(half, -half),
            pt(half, half),
            pt(-half, half),
        ],
        true,
    ));
    set
}

#[test]
fn zone_outline_mode_has_no_fill() {
    let mut board = board();
    // Edges at 4.05 mm and 3.05 mm sit on pixel centres.
    let mut zone = Zone::default();
    zone.outline = square(4.05);
    zone.is_filled = true;
    zone.set_layer(PcbLayerId::F_CU);
    zone.set_filled_polys_list(PcbLayerId::F_CU, square(3.05));
    board
        .add_item(id(1), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let bg = rgb(r.theme.background);
    let fill = over(
        r.theme.render_color(RenderLayer::Zone(PcbLayerId::F_CU)),
        r.theme.background,
    );
    let mode = |r: &mut Renderer, zone_display| {
        let opts = ViewOptions {
            zone_display,
            ..ViewOptions::default()
        };
        Frame::draw(r, &scene, &opts, &Emphasis::default())
    };
    let filled = mode(&mut r, ZoneDisplay::Filled);
    assert_close(filled.at(0.0, 0.0), fill, "the fill");
    // The zone's outline is drawn as a hairline whatever the mode.
    assert_ne!(filled.at(4.05, 0.0), bg, "the outline, filled");

    let outline = mode(&mut r, ZoneDisplay::Outline);
    assert_close(outline.at(0.0, 0.0), bg, "inside the fill's outline");
    assert_ne!(outline.at(3.05, 0.0), bg, "the fill's outline");
    assert_ne!(outline.at(4.05, 0.0), bg, "the zone's outline");

    let hidden = mode(&mut r, ZoneDisplay::Hidden);
    assert_close(hidden.at(0.0, 0.0), bg, "no fill");
    assert_close(hidden.at(3.05, 0.0), bg, "no fill outline");
    assert_ne!(hidden.at(4.05, 0.0), bg, "the zone's outline, hidden fill");
}

/// The zones switch hides a zone's outline with its fill, in every zone display mode, and with
/// a net highlight on (which draws the emphasis meshes too).
#[test]
fn zones_off_hides_zone_outlines() {
    let mut board = board();
    let mut zone = Zone::default();
    zone.outline = square(4.05);
    zone.is_filled = true;
    zone.set_layer(PcbLayerId::F_CU);
    zone.set_filled_polys_list(PcbLayerId::F_CU, square(3.05));
    zone.net = Some("GND".into());
    board
        .add_item(id(1), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let bg = rgb(r.theme.background);
    let off = LayerMask {
        zones: false,
        ..LayerMask::all()
    };
    let gnd = Emphasis {
        highlight_net: Some("GND".into()),
        ..Emphasis::default()
    };
    for zone_display in [
        ZoneDisplay::Filled,
        ZoneDisplay::Outline,
        ZoneDisplay::Hidden,
    ] {
        let opts = ViewOptions {
            zone_display,
            ..ViewOptions::default()
        };
        for emphasis in [&Emphasis::default(), &gnd] {
            let frame = Frame::draw_shown(&mut r, &scene, &off, &opts, emphasis);
            let what = format!("{zone_display:?}, {:?}", emphasis.highlight_net);
            assert_close(frame.at(4.05, 0.0), bg, &format!("no outline: {what}"));
            assert_close(frame.at(3.05, 0.0), bg, &format!("no fill edge: {what}"));
            assert_close(frame.at(0.0, 0.0), bg, &format!("no fill: {what}"));
        }
    }
    // With zones on, the outline draws.
    let on = Frame::draw(
        &mut r,
        &scene,
        &ViewOptions::default(),
        &Emphasis::default(),
    );
    assert_ne!(on.at(4.05, 0.0), bg);
}

/// Seen from the back, text on a layer of neither side still reads: a centred "F" on
/// Dwgs.User draws the same pixels from either side, as `draw( const PCB_TEXT* )` mirrors it
/// again on a flipped view, while the same text on F.SilkS is mirrored.
#[test]
fn from_back_keeps_sideless_text_readable() {
    let text_on = |layer: PcbLayerId| {
        let mut board = board();
        let mut text = lf_board::Text::default();
        text.text.text = "F".into();
        text.text.pos = pt(0.0, 0.0);
        text.text.attributes.size = Vector2I::new(mm_to_iu(4.0), mm_to_iu(4.0));
        text.text.attributes.stroke_width = mm_to_iu(0.5);
        text.text.attributes.h_align = lf_board::HorizAlign::Center;
        text.text.attributes.v_align = lf_board::VertAlign::Center;
        text.layer = layer;
        board
            .add_item(id(1), BoardItem::Text(Box::new(text)))
            .unwrap();
        Scene::build(&board)
    };
    let Some(mut r) = renderer() else { return };
    let back = ViewOptions {
        from_back: true,
        ..ViewOptions::default()
    };
    let lit = |f: &Frame| -> Vec<bool> {
        let bg = rgb(r_background());
        f.0.as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[0], p[1], p[2]].map(i32::from) != bg)
            .collect()
    };
    let mirrored = |v: &[bool]| -> Vec<bool> {
        let n = SIZE as usize;
        (0..v.len())
            .map(|i| v[(i / n) * n + (n - 1 - i % n)])
            .collect()
    };
    let user = text_on(PcbLayerId::DWGS_USER);
    let front = lit(&Frame::draw(
        &mut r,
        &user,
        &ViewOptions::default(),
        &Emphasis::default(),
    ));
    let from_back = lit(&Frame::draw(&mut r, &user, &back, &Emphasis::default()));
    assert!(front.iter().filter(|p| **p).count() > 100, "the text draws");
    let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    // The view is mirrored about the pixel grid's centre line, a half pixel from the text's:
    // a few edge pixels may move.
    assert!(
        differ(&front, &from_back) < differ(&front, &mirrored(&front)) / 4,
        "Dwgs.User text reads the same from the back: {} pixels differ, {} when mirrored",
        differ(&front, &from_back),
        differ(&front, &mirrored(&front))
    );

    let silk = text_on(PcbLayerId::F_SILKS);
    let front = lit(&Frame::draw(
        &mut r,
        &silk,
        &ViewOptions::default(),
        &Emphasis::default(),
    ));
    let from_back = lit(&Frame::draw(&mut r, &silk, &back, &Emphasis::default()));
    assert!(
        differ(&from_back, &mirrored(&front)) < differ(&from_back, &front) / 4,
        "F.SilkS text is mirrored from the back"
    );
}

/// The theme's background, for helpers without a renderer.
fn r_background() -> Color {
    lf_render::ColorTheme::default().background
}

#[test]
fn from_back_mirrors_x() {
    let mut board = board();
    track(&mut board, 1, (2.0, 0.0), (5.0, 0.0), PcbLayerId::F_CU, "");
    let scene = Scene::build(&board);
    let opts = ViewOptions {
        from_back: true,
        ..ViewOptions::default()
    };
    // Picking goes through the same mirrored camera: the left of the view is the right of
    // the board.
    let seen = opts.camera(&camera());
    let p = seen.viewport_to_board((29.5, 64.5), (128.0, 128.0));
    assert!((p.x - mm_to_iu(3.45)).abs() <= 1, "{p:?}");
    let back = seen.board_to_screen(pt(3.45, 0.0));
    assert!((back.0 + 34.5).abs() < 1e-6, "{back:?}");
    assert_eq!(
        seen.viewport((128.0, 128.0)),
        camera().viewport((128.0, 128.0))
    );

    let Some(mut r) = renderer() else { return };
    let bg = rgb(r.theme.background);
    let plain = Frame::draw(
        &mut r,
        &scene,
        &ViewOptions::default(),
        &Emphasis::default(),
    );
    assert_close(plain.at(3.5, 0.0), rgb(fcu(&r)), "front: on the right");
    assert_close(plain.at(-3.5, 0.0), bg, "front: nothing on the left");
    let flipped = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    assert_close(flipped.at(-3.5, 0.0), rgb(fcu(&r)), "back: on the left");
    assert_close(flipped.at(3.5, 0.0), bg, "back: nothing on the right");
}

#[test]
fn selected_group_draws_bbox() {
    let mut board = board();
    track(
        &mut board,
        1,
        (-3.95, -1.95),
        (3.95, -1.95),
        PcbLayerId::F_CU,
        "",
    );
    track(
        &mut board,
        2,
        (-3.95, 3.0),
        (3.95, 3.0),
        PcbLayerId::F_CU,
        "",
    );
    let group = Group {
        members: vec![id(1), id(2)],
        ..Group::default()
    };
    board
        .add_item(id(10), BoardItem::Group(Box::new(group)))
        .unwrap();
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let bg = rgb(r.theme.background);
    let opts = ViewOptions::default();
    let plain = Frame::draw(&mut r, &scene, &opts, &Emphasis::default());
    // The box runs round the members' 1 mm wide tracks: x from -4.45 to 4.45 mm, y from
    // -2.45 to 3.5 mm. Its left side and top sit on pixel centres.
    assert_close(plain.at(-4.45, 0.55), bg, "no box unselected");
    let emphasis = Emphasis {
        selected: BTreeSet::from([id(10)]),
        ..Emphasis::default()
    };
    let frame = Frame::draw(&mut r, &scene, &opts, &emphasis);
    let anchor = rgb(selected(r.theme.anchor));
    assert_ne!(frame.at(-4.45, 0.55), bg, "the box's left side");
    assert_ne!(frame.at(0.05, -2.45), bg, "the box's top");
    let side = frame.at(-4.45, 0.55);
    assert!(
        side.iter().zip(anchor).all(|(g, w)| (g - w).abs() <= 8),
        "the box in the selected anchor colour: {side:?} against {anchor:?}"
    );
    assert_close(frame.at(0.05, 0.55), bg, "inside the box");
    // Selecting a group selects its members.
    assert_close(frame.at(0.0, -1.95), rgb(selected(fcu(&r))), "a member");
}

/// A group inside a footprint draws its box when it is selected on its own, as
/// `draw( const PCB_GROUP* )` does for any group whose parent isn't selected too; a selected
/// footprint doesn't draw its groups' boxes.
#[test]
fn a_footprint_group_selected_draws_its_box() {
    let mut board = board();
    // Two 1 mm lines, as in `selected_group_draws_bbox`: the box runs from x -4.45 mm.
    for (n, y) in [(2, -1.95), (4, 3.0)] {
        let mut line = lf_board::Shape {
            start: pt(-3.95, y),
            end: pt(3.95, y),
            layer: PcbLayerId::F_SILKS,
            ..lf_board::Shape::default()
        };
        line.stroke.width = mm_to_iu(1.0);
        board
            .add_owned_item(id(n), BoardItem::Shape(Box::new(line)))
            .unwrap();
    }
    let group = Group {
        members: vec![id(2), id(4)],
        ..Group::default()
    };
    board
        .add_owned_item(id(3), BoardItem::Group(Box::new(group)))
        .unwrap();
    let fp = lf_board::Footprint {
        drawings: vec![id(2), id(4)],
        groups: vec![id(3)],
        ..lf_board::Footprint::default()
    };
    board
        .add_item(id(1), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let scene = Scene::build(&board);
    let Some(mut r) = renderer() else { return };
    let opts = ViewOptions::default();
    let select = |ids: &[u8]| Emphasis {
        selected: ids.iter().map(|n| id(*n)).collect(),
        ..Emphasis::default()
    };
    let footprint = Frame::draw(&mut r, &scene, &opts, &select(&[1]));
    let grouped = Frame::draw(&mut r, &scene, &opts, &select(&[3]));
    let anchor = rgb(selected(r.theme.anchor));
    let side = grouped.at(-4.45, 0.55);
    assert!(
        side.iter().zip(anchor).all(|(g, w)| (g - w).abs() <= 8),
        "the box in the selected anchor colour: {side:?} against {anchor:?}"
    );
    assert_close(
        footprint.at(-4.45, 0.55),
        rgb(r.theme.background),
        "no box with the footprint selected",
    );
}

#[test]
fn presets_match_kicad() {
    let mut board = board();
    for l in [PcbLayerId::IN1_CU, PcbLayerId(PcbLayerId::IN1_CU.0 + 2)] {
        board.layers.set_layer(l, LayerDef::default_for(l));
    }
    let in2 = PcbLayerId(PcbLayerId::IN1_CU.0 + 2);
    let layers = |p: LayerPreset| -> BTreeSet<PcbLayerId> {
        preset_layers(&board, p).layers.seq().into_iter().collect()
    };
    let set = |l: &[PcbLayerId]| l.iter().copied().collect::<BTreeSet<_>>();
    use PcbLayerId as L;
    assert_eq!(
        layers(LayerPreset::Front),
        set(&[
            L::F_CU,
            L::F_SILKS,
            L::F_MASK,
            L::F_ADHES,
            L::F_PASTE,
            L::F_CRTYD,
            L::F_FAB,
            L::EDGE_CUTS
        ])
    );
    assert_eq!(
        layers(LayerPreset::Back),
        set(&[
            L::B_CU,
            L::B_SILKS,
            L::B_MASK,
            L::B_ADHES,
            L::B_PASTE,
            L::B_CRTYD,
            L::B_FAB,
            L::EDGE_CUTS
        ])
    );
    assert_eq!(
        layers(LayerPreset::Copper),
        set(&[L::F_CU, L::IN1_CU, in2, L::B_CU, L::EDGE_CUTS])
    );
    assert_eq!(
        layers(LayerPreset::InnerCopper),
        set(&[L::IN1_CU, in2, L::EDGE_CUTS])
    );
    // appearance_controls.cpp:400-422, with `LSET::FrontAssembly` and `BackAssembly`
    // (lset.cpp:559-570): silk, mask, fab and courtyard, and Edge.Cuts.
    assert!(layers(LayerPreset::NoLayers).is_empty());
    assert_eq!(
        layers(LayerPreset::FrontAssembly),
        set(&[L::F_SILKS, L::F_MASK, L::F_FAB, L::F_CRTYD, L::EDGE_CUTS])
    );
    assert_eq!(
        layers(LayerPreset::BackAssembly),
        set(&[L::B_SILKS, L::B_MASK, L::B_FAB, L::B_CRTYD, L::EDGE_CUTS])
    );
    assert_eq!(LayerPreset::FrontAssembly.active_layer(), Some(L::F_SILKS));
    assert_eq!(LayerPreset::BackAssembly.active_layer(), Some(L::B_SILKS));
    assert_eq!(LayerPreset::Front.active_layer(), None);
    assert!(LayerPreset::BackAssembly.flips_board());
    assert!(!LayerPreset::FrontAssembly.flips_board() && !LayerPreset::NoLayers.flips_board());
    let enabled: BTreeSet<PcbLayerId> = board.layers.iter().map(|(l, _)| l).collect();
    assert_eq!(layers(LayerPreset::All), enabled);
    // The presets keep the objects shown.
    assert_eq!(
        LayerMask {
            layers: preset_layers(&board, LayerPreset::Front).layers,
            ..LayerMask::all()
        },
        preset_layers(&board, LayerPreset::Front)
    );
    // Only the back preset flips the board view.
    assert!(LayerPreset::Back.flips_board());
    assert!(!LayerPreset::Front.flips_board() && !LayerPreset::All.flips_board());
}
