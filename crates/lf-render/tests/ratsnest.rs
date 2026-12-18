// Ported from KiCad: none (tests of Leadframe's ratsnest drawing)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ratsnest drawn offscreen: the lines of missing connections, in KiCad's colour and at a
//! fixed width in pixels. Without a graphics adapter each test says so and passes, unless
//! `LEADFRAME_REQUIRE_RENDER` is set (as on CI).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use lf_board::{Board, LayerSet, PcbLayerId};
use lf_connectivity::Connectivity;
use lf_geom::{Vector2I, mm_to_iu};
use lf_render::offscreen::{self, OffscreenError, RgbaImage};
use lf_render::{
    Camera, Color, ColorTheme, Emphasis, HighContrast, LayerMask, Ratsnest, RatsnestLine,
    RatsnestMode, Renderer, Scene, ViewOptions,
};

/// Two nets of two pads each, joined by nothing: N1 from a pad on F.Cu at (90, 100) to one on
/// B.Cu at (110, 100), and N2 between two pads on F.Cu at (90, 110) and (110, 110).
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test") (generator_version "8.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (34 "B.Paste" user) (35 "F.Paste" user) (38 "B.Mask" user) (39 "F.Mask" user) (44 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (net 1 "N1")
  (net 2 "N2")
  (footprint "T:A" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000101") (at 90 100)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "N1") (uuid "00000000-0000-0000-0000-000000000102")))
  (footprint "T:B" (layer "B.Cu") (uuid "00000000-0000-0000-0000-000000000201") (at 110 100)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "B.Cu" "B.Mask") (net 1 "N1") (uuid "00000000-0000-0000-0000-000000000202")))
  (footprint "T:C" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000301") (at 90 110)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "N2") (uuid "00000000-0000-0000-0000-000000000302")))
  (footprint "T:D" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000401") (at 110 110)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "N2") (uuid "00000000-0000-0000-0000-000000000402")))
)"#;

/// The pictures take turns: each draw holds the offscreen renderer anyway, and the test of
/// uploads makes a renderer of its own.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn required() -> bool {
    std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// A picture, or `None` (after saying why) on a machine with no adapter.
fn picture(
    board: &Board,
    view: &offscreen::View,
    layers: &LayerMask,
    px: u32,
    opts: &offscreen::Options,
) -> Option<RgbaImage> {
    match offscreen::render(board, view, layers, px, opts) {
        Ok(image) => Some(image),
        Err(OffscreenError::NoAdapter(why)) => {
            assert!(!required(), "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping: {why}");
            None
        }
        Err(e) => panic!("the picture failed: {e}"),
    }
}

fn board() -> Board {
    lf_pcb_io::read_board(BOARD).expect("the board reads")
}

/// The board, and its ratsnest as the engine has it.
fn board_and_ratsnest() -> (Board, Ratsnest) {
    let board = board();
    let connectivity = Connectivity::build(&board);
    let ratsnest = Ratsnest::from_connectivity(&board, &connectivity);
    (board, ratsnest)
}

/// A square view `px` pixels across at `mm_per_px`, centred on x = 100 mm, with the board point
/// `y_mm` in the middle of pixel row 49.
fn view(y_mm: f64, mm_per_px: f64, px: u32) -> offscreen::View {
    let rows_above = 49.5 - f64::from(px) / 2.0;
    offscreen::View {
        center_mm: Some((100.0, y_mm - rows_above * mm_per_px)),
        width_mm: Some(mm_per_px * f64::from(px)),
        focus: Vec::new(),
        aspect: Some(1.0),
    }
}

fn options(ratsnest: &Ratsnest, view: ViewOptions) -> offscreen::Options {
    offscreen::Options {
        view,
        ratsnest: ratsnest.clone(),
        ..offscreen::Options::default()
    }
}

fn all() -> ViewOptions {
    ViewOptions {
        ratsnest: RatsnestMode::All,
        ..ViewOptions::default()
    }
}

/// The RGB of the pixel at a board point (in millimetres), as a frame seen from the front
/// shows it, or from the back when `mirrored`.
fn rgb_at(image: &RgbaImage, (x_mm, y_mm): (f64, f64), mirrored: bool) -> [f64; 3] {
    let (mut col, row) = image.pixel_of((x_mm * 1e6, y_mm * 1e6));
    if mirrored {
        col = f64::from(image.width) - col;
    }
    let (col, row) = (col.floor() as usize, row.floor() as usize);
    let at = 4 * (row * image.width as usize + col);
    [0, 1, 2].map(|k| f64::from(image.pixels[at + k]) / 255.0)
}

/// `color` at its alpha over `background`.
fn over(color: Color, background: Color) -> [f64; 3] {
    let mix = |c: f64, b: f64| c * color.a + b * (1.0 - color.a);
    [
        mix(color.r, background.r),
        mix(color.g, background.g),
        mix(color.b, background.b),
    ]
}

fn close(got: [f64; 3], want: [f64; 3]) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| (g - w).abs() <= 3.0 / 255.0)
}

fn background() -> Color {
    ColorTheme::kicad_default().background
}

fn is_background(rgb: [f64; 3]) -> bool {
    let bg = background();
    close(rgb, [bg.r, bg.g, bg.b])
}

/// How many pixels wide the line through the pixel column of `x_mm` is near `y_mm`: the sum, down
/// the column, of each pixel's green as a share of the full line's over the background.
fn width_px(image: &RgbaImage, x_mm: f64, y_mm: f64, full: [f64; 3]) -> f64 {
    let bg = background();
    let (col, row) = image.pixel_of((x_mm * 1e6, y_mm * 1e6));
    let col = col.floor() as usize;
    let row = row.floor() as i64;
    (row - 5..=row + 5)
        .map(|r| {
            let at = 4 * (r as usize * image.width as usize + col);
            (f64::from(image.pixels[at + 1]) / 255.0 - bg.g) / (full[1] - bg.g)
        })
        .sum()
}

#[test]
fn a_line_draws_between_two_pads() {
    let _turn = turn();
    let (board, ratsnest) = board_and_ratsnest();
    assert_eq!(ratsnest.lines.len(), 2);
    let n1 = ratsnest.lines.iter().find(|l| l.net == "N1").unwrap();
    let ends = BTreeSet::from([(n1.a.x, n1.a.y), (n1.b.x, n1.b.y)]);
    assert_eq!(
        ends,
        BTreeSet::from([
            (mm_to_iu(90.0), mm_to_iu(100.0)),
            (mm_to_iu(110.0), mm_to_iu(100.0))
        ])
    );
    let theme = ColorTheme::kicad_default();
    let full = over(theme.ratsnest, theme.background);
    // No pad names, which would cover the pad copper the line crosses.
    let layers = LayerMask {
        pad_netnames: false,
        ..LayerMask::all()
    };
    for mm_per_px in [0.1, 0.05] {
        let Some(image) = picture(
            &board,
            &view(100.0, mm_per_px, 200),
            &layers,
            200,
            &options(&ratsnest, all()),
        ) else {
            return;
        };
        // On the line, between the pads, KiCad's colour over the background.
        let mid = rgb_at(&image, (100.0, 100.0), false);
        assert!(close(mid, full), "{mid:?}, want {full:?}");
        // Off it, the background.
        assert!(is_background(rgb_at(
            &image,
            (100.0, 100.0 + 4.0 * mm_per_px),
            false
        )));
        // A pixel wide (half a pixel, widened to the least line width), at either zoom.
        let width = width_px(&image, 100.0, 100.0, full);
        assert!((width - 1.0).abs() < 0.1, "{width} px at {mm_per_px} mm/px");
        // Over the F.Cu pad, in view at the wider zoom, KiCad's colour over the pad's: the
        // line draws above the board's layers.
        if mm_per_px == 0.1 {
            let pad = rgb_at(&image, (90.3, 100.3), false);
            assert!(!is_background(pad), "{pad:?}");
            let on_pad = rgb_at(&image, (90.3, 100.0), false);
            let under = Color {
                r: pad[0],
                g: pad[1],
                b: pad[2],
                a: 1.0,
            };
            let want = over(theme.ratsnest, under);
            assert!(
                close(on_pad, want),
                "{on_pad:?} over the pad, want {want:?}"
            );
        }
    }
}

#[test]
fn no_length_draws_a_cross() {
    let _turn = turn();
    let board = board();
    let at = Vector2I::new(mm_to_iu(100.0), mm_to_iu(100.0));
    let ratsnest = Ratsnest {
        lines: vec![line("N1", at, at)],
        ..Ratsnest::default()
    };
    let Some(image) = picture(
        &board,
        &view(100.0, 0.01, 200),
        &LayerMask::all(),
        200,
        &options(&ratsnest, all()),
    ) else {
        return;
    };
    // The cross reaches 0.2 mm along each diagonal.
    for (dx, dy) in [
        (0.1, 0.1),
        (-0.1, 0.1),
        (0.1, -0.1),
        (-0.1, -0.1),
        (0.19, 0.19),
    ] {
        let rgb = rgb_at(&image, (100.0 + dx, 100.0 + dy), false);
        assert!(!is_background(rgb), "nothing at ({dx}, {dy})");
    }
    for (dx, dy) in [(0.1, 0.0), (0.0, 0.1), (0.25, 0.25)] {
        let rgb = rgb_at(&image, (100.0 + dx, 100.0 + dy), false);
        assert!(is_background(rgb), "a line at ({dx}, {dy})");
    }
}

fn line(net: &str, a: Vector2I, b: Vector2I) -> RatsnestLine {
    RatsnestLine {
        net: net.to_string(),
        a,
        b,
        a_layers: LayerSet::from_layers(&[PcbLayerId::F_CU]),
        b_layers: LayerSet::from_layers(&[PcbLayerId::F_CU]),
        a_shown: true,
        b_shown: true,
    }
}

#[test]
fn curved_bows_to_the_side() {
    let _turn = turn();
    let (board, ratsnest) = board_and_ratsnest();
    // The control point is 2 mm below the chord's middle (Y points down), so the curve's middle
    // is three quarters of that below it.
    let shown = |curved: bool| {
        let opts = options(
            &ratsnest,
            ViewOptions {
                ratsnest_curved: curved,
                ..all()
            },
        );
        picture(
            &board,
            &view(100.0, 0.05, 200),
            &LayerMask::all(),
            200,
            &opts,
        )
        .map(|image| {
            (
                !is_background(rgb_at(&image, (100.0, 100.0), false)),
                !is_background(rgb_at(&image, (100.0, 101.5), false)),
            )
        })
    };
    let Some(straight) = shown(false) else {
        return;
    };
    assert_eq!(straight, (true, false));
    assert_eq!(shown(true), Some((false, true)));
}

#[test]
fn visible_mode_needs_a_visible_layer_at_each_end() {
    let _turn = turn();
    let (board, ratsnest) = board_and_ratsnest();
    let front_only = LayerMask {
        layers: LayerSet::from_layers(&[PcbLayerId::F_CU]),
        ..LayerMask::all()
    };
    let both = LayerMask {
        layers: LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]),
        ..LayerMask::all()
    };
    let visible = ViewOptions {
        ratsnest: RatsnestMode::Visible,
        ..ViewOptions::default()
    };
    // Whether N1's line (F.Cu to B.Cu) and N2's (F.Cu to F.Cu) draw.
    let drawn = |mask: &LayerMask, opts: ViewOptions| {
        picture(
            &board,
            &view(100.0, 0.1, 200),
            mask,
            200,
            &options(&ratsnest, opts),
        )
        .map(|image| {
            (
                !is_background(rgb_at(&image, (100.0, 100.0), false)),
                !is_background(rgb_at(&image, (100.0, 110.0), false)),
            )
        })
    };
    let Some(shown) = drawn(&both, visible) else {
        return;
    };
    assert_eq!(shown, (true, true));
    assert_eq!(drawn(&front_only, visible), Some((false, true)));
    // Every line in the all mode, whatever the layers.
    assert_eq!(drawn(&front_only, all()), Some((true, true)));
    // Hidden high contrast leaves the active layer the only visible one.
    let hidden = ViewOptions {
        high_contrast: HighContrast::Hidden,
        active_layer: Some(PcbLayerId::F_CU),
        ..visible
    };
    assert_eq!(drawn(&both, hidden), Some((false, true)));
    let back = ViewOptions {
        active_layer: Some(PcbLayerId::B_CU),
        ..hidden
    };
    assert_eq!(drawn(&both, back), Some((false, false)));
    // Dimmed high contrast hides no layer.
    let dimmed = ViewOptions {
        high_contrast: HighContrast::Dimmed,
        ..hidden
    };
    assert_eq!(drawn(&both, dimmed), Some((true, true)));
    // An end counts by its item's whole layer set, mask layers too: with F.Mask the only
    // layer, N2's pads (F.Cu and F.Mask) keep their line and N1's B.Cu pad loses its.
    let mask = ViewOptions {
        active_layer: Some(PcbLayerId::F_MASK),
        ..hidden
    };
    assert_eq!(drawn(&both, mask), Some((false, true)));
}

/// Two through vias of net N3, at (90, 100) and (110, 100), that remove their unused layers,
/// so neither has copper on In1.Cu.
const VIA_BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (general (thickness 1.6)) (paper "A4")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (via (at 90 100) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
    (remove_unused_layers yes) (keep_end_layers yes) (net "N3")
    (uuid "00000000-0000-4000-8000-000000000001"))
  (via (at 110 100) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
    (remove_unused_layers yes) (keep_end_layers yes) (net "N3")
    (uuid "00000000-0000-4000-8000-000000000002"))
)"#;

/// `GetLayerSet` of a through via is every copper layer, whatever it flashes on: its line
/// shows with only an inner layer visible, or that layer active in hidden high contrast.
#[test]
fn a_via_with_unused_layers_removed_counts_on_every_copper_layer() {
    let _turn = turn();
    let board = lf_pcb_io::read_board(VIA_BOARD).expect("the board reads");
    let connectivity = Connectivity::build(&board);
    let ratsnest = Ratsnest::from_connectivity(&board, &connectivity);
    assert_eq!(ratsnest.lines.len(), 1);
    let line = &ratsnest.lines[0];
    let via = connectivity.unconnected().next().unwrap().from.id;
    assert!(
        !connectivity
            .flashing()
            .copper_layers(&board, &via)
            .contains(PcbLayerId::IN1_CU),
        "the via has no copper on In1.Cu"
    );
    assert!(line.a_layers.contains(PcbLayerId::IN1_CU));
    assert!(line.b_layers.contains(PcbLayerId::IN1_CU));
    let inner = LayerMask {
        layers: LayerSet::from_layers(&[PcbLayerId::IN1_CU]),
        ..LayerMask::all()
    };
    let visible = ViewOptions {
        ratsnest: RatsnestMode::Visible,
        ..ViewOptions::default()
    };
    let hidden = ViewOptions {
        high_contrast: HighContrast::Hidden,
        active_layer: Some(PcbLayerId::IN1_CU),
        ..visible
    };
    for (mask, opts) in [(&inner, visible), (&LayerMask::all(), hidden)] {
        let Some(image) = picture(
            &board,
            &view(100.0, 0.1, 200),
            mask,
            200,
            &options(&ratsnest, opts),
        ) else {
            return;
        };
        assert!(
            !is_background(rgb_at(&image, (100.0, 100.0), false)),
            "{opts:?}"
        );
    }
}

/// The highlighted net's lines draw nearer than the plain ones, so a plain line that crosses
/// one leaves no gap in it.
#[test]
fn a_highlighted_line_stays_whole_where_a_plain_one_crosses_it() {
    let _turn = turn();
    let board = board();
    let mm = |x: f64, y: f64| Vector2I::new(mm_to_iu(x), mm_to_iu(y));
    // The plain line first, so it would win the depth test at the crossing on a shared depth.
    let ratsnest = Ratsnest {
        lines: vec![
            line("N1", mm(100.0, 95.0), mm(100.0, 105.0)),
            line("N2", mm(95.0, 100.0), mm(105.0, 100.0)),
        ],
        ..Ratsnest::default()
    };
    let opts = offscreen::Options {
        emphasis: Emphasis {
            highlight_net: Some("N2".to_string()),
            ..Emphasis::default()
        },
        ..options(&ratsnest, all())
    };
    let Some(image) = picture(
        &board,
        &view(100.0, 0.1, 200),
        &LayerMask::all(),
        200,
        &opts,
    ) else {
        return;
    };
    let along = rgb_at(&image, (102.0, 100.0), false);
    let crossing = rgb_at(&image, (100.0, 100.0), false);
    let plain = rgb_at(&image, (100.0, 102.0), false);
    // The highlighted colour over the dim one at the crossing: brighter than the plain line,
    // at least as bright as the highlighted line alone.
    assert!(
        crossing[0] >= along[0] - 2.0 / 255.0,
        "{crossing:?} vs {along:?}"
    );
    assert!(crossing[0] > plain[0] + 0.1, "{crossing:?} vs {plain:?}");
}

#[test]
fn a_highlighted_net_is_brighter_and_the_rest_dim() {
    let _turn = turn();
    let (board, ratsnest) = board_and_ratsnest();
    let theme = ColorTheme::kicad_default();
    let frame = |net: Option<&str>| {
        let opts = offscreen::Options {
            emphasis: Emphasis {
                highlight_net: net.map(str::to_string),
                ..Emphasis::default()
            },
            ..options(&ratsnest, all())
        };
        picture(
            &board,
            &view(100.0, 0.1, 200),
            &LayerMask::all(),
            200,
            &opts,
        )
        .map(|image| {
            (
                rgb_at(&image, (100.0, 100.0), false),
                rgb_at(&image, (100.0, 110.0), false),
            )
        })
    };
    let Some((n1, n2)) = frame(None) else {
        return;
    };
    let (dim_n1, bright_n2) = frame(Some("N2")).unwrap();
    // `dimStatic`: half the alpha.
    let half = theme.ratsnest.with_alpha(theme.ratsnest.a / 2.0);
    assert!(close(dim_n1, over(half, theme.background)), "{dim_n1:?}");
    assert!(dim_n1[1] < n1[1]);
    // On a dark background, 0.8 brighter, with 0.4 more alpha than the dimmed colour.
    let c = half;
    let lit = Color {
        r: c.r * 0.2 + 0.8,
        g: c.g * 0.2 + 0.8,
        b: c.b * 0.2 + 0.8,
        a: c.a + 0.4,
    };
    assert!(
        close(bright_n2, over(lit, theme.background)),
        "{bright_n2:?}"
    );
    assert!(bright_n2[0] > n2[0]);
}

#[test]
fn hidden_nets_do_not_draw() {
    let _turn = turn();
    let (board, mut ratsnest) = board_and_ratsnest();
    ratsnest.hidden_nets.insert("N1".to_string());
    let Some(image) = picture(
        &board,
        &view(100.0, 0.1, 200),
        &LayerMask::all(),
        200,
        &options(&ratsnest, all()),
    ) else {
        return;
    };
    assert!(is_background(rgb_at(&image, (100.0, 100.0), false)));
    assert!(!is_background(rgb_at(&image, (100.0, 110.0), false)));
}

/// The local ratsnest tool's switch: with the ratsnest on, an end switched off hides its
/// lines; with it off, an end switched on shows them, as KiCad's `ViewDraw` has it.
#[test]
fn a_switched_end_hides_its_line_or_with_the_ratsnest_off_shows_it() {
    let _turn = turn();
    let (board, mut ratsnest) = board_and_ratsnest();
    let n1 = ratsnest
        .lines
        .iter_mut()
        .find(|l| l.net == "N1")
        .expect("N1 has a line");
    n1.b_shown = false;
    let frame = |mode: RatsnestMode| {
        let view_opts = ViewOptions {
            ratsnest: mode,
            ..ViewOptions::default()
        };
        picture(
            &board,
            &view(100.0, 0.1, 200),
            &LayerMask::all(),
            200,
            &options(&ratsnest, view_opts),
        )
        .map(|image| {
            (
                rgb_at(&image, (100.0, 100.0), false),
                rgb_at(&image, (100.0, 110.0), false),
            )
        })
    };
    let Some((on_n1, on_n2)) = frame(RatsnestMode::All) else {
        return;
    };
    assert!(is_background(on_n1), "{on_n1:?}");
    assert!(!is_background(on_n2), "{on_n2:?}");
    let (off_n1, off_n2) = frame(RatsnestMode::None).unwrap();
    assert!(!is_background(off_n1), "{off_n1:?}");
    assert!(is_background(off_n2), "{off_n2:?}");
}

#[test]
fn an_unknown_hidden_net_is_ignored() {
    let _turn = turn();
    let (board, ratsnest) = board_and_ratsnest();
    let mut hiding = ratsnest.clone();
    hiding.hidden_nets.insert("NO_SUCH_NET".to_string());
    let draw = |r: &Ratsnest| {
        picture(
            &board,
            &view(100.0, 0.1, 200),
            &LayerMask::all(),
            200,
            &options(r, all()),
        )
    };
    let Some(plain) = draw(&ratsnest) else {
        return;
    };
    assert!(!is_background(rgb_at(&plain, (100.0, 100.0), false)));
    assert!(!is_background(rgb_at(&plain, (100.0, 110.0), false)));
    assert!(draw(&hiding).unwrap().pixels == plain.pixels);
}

#[test]
fn the_back_view_mirrors_the_lines() {
    let _turn = turn();
    let board = board();
    // A line on the left half of the view only.
    let ratsnest = Ratsnest {
        lines: vec![line(
            "N1",
            Vector2I::new(mm_to_iu(92.0), mm_to_iu(100.0)),
            Vector2I::new(mm_to_iu(99.0), mm_to_iu(100.0)),
        )],
        ..Ratsnest::default()
    };
    let draw = |from_back: bool| {
        let opts = options(&ratsnest, ViewOptions { from_back, ..all() });
        picture(
            &board,
            &view(100.0, 0.1, 200),
            &LayerMask::all(),
            200,
            &opts,
        )
    };
    let Some(front) = draw(false) else {
        return;
    };
    let back = draw(true).unwrap();
    // From the front the line is left of the middle, from the back right of it, where the
    // mirrored camera puts its board points.
    assert!(!is_background(rgb_at(&front, (95.0, 100.0), false)));
    assert!(is_background(rgb_at(&front, (105.0, 100.0), false)));
    assert!(!is_background(rgb_at(&back, (95.0, 100.0), true)));
    assert!(is_background(rgb_at(&back, (95.0, 100.0), false)));
}

/// A drag's lines show in every mode, the ratsnest off too, as KiCad draws them on a layer of
/// their own; while there are any, the static lines keep half their alpha.
#[test]
fn a_drag_s_lines_show_in_every_mode_and_dim_the_rest() {
    let _turn = turn();
    let (board, mut ratsnest) = board_and_ratsnest();
    ratsnest.dynamic = vec![line(
        "N1",
        Vector2I::new(mm_to_iu(92.0), mm_to_iu(105.0)),
        Vector2I::new(mm_to_iu(108.0), mm_to_iu(105.0)),
    )];
    let theme = ColorTheme::kicad_default();
    let frame = |mode: RatsnestMode| {
        let view_opts = ViewOptions {
            ratsnest: mode,
            ..ViewOptions::default()
        };
        picture(
            &board,
            &view(100.0, 0.1, 200),
            &LayerMask::all(),
            200,
            &options(&ratsnest, view_opts),
        )
        .map(|image| {
            (
                rgb_at(&image, (100.0, 100.0), false),
                rgb_at(&image, (100.0, 105.0), false),
            )
        })
    };
    let Some((off_static, off_dynamic)) = frame(RatsnestMode::None) else {
        return;
    };
    // On a dark background, 0.5 brighter, with 0.3 more alpha.
    let c = theme.ratsnest;
    let bright = Color {
        r: c.r * 0.5 + 0.5,
        g: c.g * 0.5 + 0.5,
        b: c.b * 0.5 + 0.5,
        a: c.a + 0.3,
    };
    let dynamic = over(bright, theme.background);
    assert!(is_background(off_static), "{off_static:?}");
    assert!(close(off_dynamic, dynamic), "{off_dynamic:?}");
    let (all_static, all_dynamic) = frame(RatsnestMode::All).unwrap();
    let half = c.with_alpha(c.a / 2.0);
    assert!(
        close(all_static, over(half, theme.background)),
        "{all_static:?}"
    );
    assert!(close(all_dynamic, dynamic), "{all_dynamic:?}");
}

/// Pans and zooms upload no lines; new dynamic lines upload those alone.
#[test]
fn only_changed_lines_are_uploaded() {
    let _turn = turn();
    let (board, mut ratsnest) = board_and_ratsnest();
    let mut renderer = match pollster::block_on(Renderer::new_offscreen((64, 64))) {
        Ok(r) => r,
        Err(why) => {
            assert!(!required(), "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping: {why}");
            return;
        }
    };
    let scene = Scene::build(&board);
    let mask = LayerMask::all();
    let opts = all();
    let mut camera = Camera {
        center_iu: (1e8, 1e8),
        iu_per_px: 1e5,
        mirrored: false,
    };
    let none = Emphasis::default();
    renderer.set_ratsnest(ratsnest.clone());
    renderer.draw(&scene, &camera, &mask, &opts, &none).unwrap();
    let first = renderer.ratsnest_uploads();
    for k in 1..5 {
        camera.center_iu.0 += 1e6;
        camera.iu_per_px *= 1.5;
        renderer.set_ratsnest(ratsnest.clone());
        renderer.draw(&scene, &camera, &mask, &opts, &none).unwrap();
        assert_eq!(renderer.ratsnest_uploads(), first, "frame {k}");
    }
    ratsnest.dynamic = vec![line(
        "N2",
        Vector2I::new(0, 0),
        Vector2I::new(mm_to_iu(5.0), 0),
    )];
    renderer.set_ratsnest(ratsnest.clone());
    renderer.draw(&scene, &camera, &mask, &opts, &none).unwrap();
    assert_eq!(renderer.ratsnest_uploads(), (first.0, first.1 + 1));
}

/// A board from KiCad's sources, with the copper layers the engine finds.
fn source_board(path: &str) -> Option<(Board, Connectivity)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(path);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return None;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let connectivity = Connectivity::build(&board);
    Some((board, connectivity))
}

/// A picture whose options don't ask for the ratsnest draws none, with the lines given or not,
/// and is the picture of a renderer that never had any lines.
///
/// With `LEADFRAME_RATSNEST_BASELINE` naming a folder of pictures drawn before the ratsnest
/// existed, they are compared too. To capture them, check out a commit from before it (such as
/// 2f6e970) and write `offscreen::render(&board, &offscreen::View::default(),
/// &LayerMask::enabled(&board), 400, &opts)`'s pixels to `<name>.rgba` for each board below,
/// `opts` default but for `flashing: Connectivity::build(&board).flashing().clone()`. The bytes
/// depend on the GPU and its driver, so capture them on the machine that compares.
#[test]
fn render_png_has_no_lines_unless_asked() {
    let _turn = turn();
    let baseline = std::env::var_os("LEADFRAME_RATSNEST_BASELINE");
    // A renderer that never sees `set_ratsnest`, and one that draws lines and then is asked
    // for none.
    let fresh = |what: &str| match pollster::block_on(Renderer::new_offscreen((400, 300))) {
        Ok(r) => Some(r),
        Err(why) => {
            assert!(!required(), "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping {what}: {why}");
            None
        }
    };
    let (Some(mut never), Some(mut had)) = (fresh("the plain renderer"), fresh("the other")) else {
        return;
    };
    for (name, path) in [
        (
            "mixer",
            "demos/multichannel/multichannel_mixer-unrouted.kicad_pcb",
        ),
        ("pic", "demos/pic_programmer/pic_programmer.kicad_pcb"),
        ("issue16182", "qa/data/pcbnew/issue16182.kicad_pcb"),
    ] {
        let Some((board, connectivity)) = source_board(path) else {
            continue;
        };
        let ratsnest = Ratsnest::from_connectivity(&board, &connectivity);
        let opts = |ratsnest: Ratsnest, view: ViewOptions| offscreen::Options {
            view,
            ratsnest,
            flashing: connectivity.flashing().clone(),
            ..offscreen::Options::default()
        };
        let layers = LayerMask::enabled(&board);
        let draw = |o: &offscreen::Options| {
            picture(&board, &offscreen::View::default(), &layers, 400, o).map(|i| i.pixels)
        };
        let Some(with_lines) = draw(&opts(ratsnest.clone(), ViewOptions::default())) else {
            return;
        };
        let without = draw(&opts(Ratsnest::default(), ViewOptions::default())).unwrap();
        assert!(with_lines == without, "{name}: lines drawn unasked");
        if let Some(dir) = &baseline {
            let before = std::fs::read(Path::new(dir).join(format!("{name}.rgba")))
                .unwrap_or_else(|e| panic!("{name}: the baseline: {e}"));
            assert!(with_lines == before, "{name}: the picture changed");
        }
        // Asked, a board with missing connections draws them.
        let asked = draw(&opts(ratsnest.clone(), all())).unwrap();
        assert_eq!(
            asked != without,
            !ratsnest.lines.is_empty(),
            "{name}: the lines asked for"
        );

        let base = opts(Ratsnest::default(), ViewOptions::default());
        let mut scene = offscreen::scene(&board, &base);
        let [x0, y0, x1, y1] = scene
            .mesh(lf_render::RenderLayer::Board(PcbLayerId::EDGE_CUTS))
            .and_then(|m| m.bounds())
            .unwrap_or([0.0, 0.0, 1e8, 1e8]);
        let camera = Camera::fit([x0, y0, x1, y1], (400.0, 300.0));
        scene.lay_out_now(&board, camera.viewport((400.0, 300.0)), camera.view_scale());
        let none = Emphasis::default();
        let plain = ViewOptions::default();
        never.draw(&scene, &camera, &layers, &plain, &none).unwrap();
        let never_pixels = never.read_pixels().unwrap();
        had.set_ratsnest(ratsnest.clone());
        had.draw(&scene, &camera, &layers, &all(), &none).unwrap();
        had.draw(&scene, &camera, &layers, &plain, &none).unwrap();
        assert!(
            had.read_pixels().unwrap() == never_pixels,
            "{name}: a renderer that had lines draws them unasked"
        );
    }
}
