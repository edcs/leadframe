// Ported from KiCad: none (tests for Leadframe's stroke font and text drawing)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The stroke font: the glyph table, the layout and what the scene draws for text.

use std::collections::BTreeMap;

use lf_board::eda_text::{HorizAlign, VertAlign};
use lf_board::{
    Board, BoardItem, Dimension, DimensionKind, EdaText, Field, FieldId, Footprint, Header, ItemId,
    Kiid, PcbLayerId, RenderCache, Table, TableCell, Text, TextAttributes, TextBox,
};
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I};
use lf_render::font::{glyph, stroke_text};
use lf_render::{LayerMask, RenderLayer, Scene};

const MM: i32 = 1_000_000;

/// The raw table entry for `A` (U+41), copied from `common/newstroke_font.cpp`.
const RAW_A: &str = "I[MUWU RK[RFY[";

/// Decodes a raw entry as `STROKE_FONT::loadNewStrokeFont` does, in 1/21ths of the size:
/// `(strokes, width)`.
fn decode(raw: &str) -> (Vec<Vec<(f64, f64)>>, f64) {
    let b = raw.as_bytes();
    let start = f64::from(i32::from(b[0]) - i32::from(b'R'));
    let end = f64::from(i32::from(b[1]) - i32::from(b'R'));
    let mut strokes: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut down = false;
    for pair in b[2..].chunks(2) {
        if pair == b" R" {
            down = false;
            continue;
        }
        if !down {
            strokes.push(Vec::new());
            down = true;
        }
        let x = f64::from(i32::from(pair[0]) - i32::from(b'R')) - start;
        let y = f64::from(i32::from(pair[1]) - i32::from(b'R') - 8);
        strokes.last_mut().expect("a stroke").push((x, y));
    }
    (strokes, end - start)
}

#[test]
fn glyph_a_matches_kicad() {
    let (strokes, width) = decode(RAW_A);

    // The decoded table agrees with the raw entry, point for point (scaled by 1/21).
    let g = glyph('A').expect("A is in the table");
    assert_eq!(g.strokes.len(), strokes.len());
    for (got, want) in g.strokes.iter().zip(&strokes) {
        assert_eq!(got.len(), want.len());
        for (a, b) in got.iter().zip(want) {
            assert!((a.0 - b.0 / 21.0).abs() < 1e-12 && (a.1 - b.1 / 21.0).abs() < 1e-12);
        }
    }
    assert!((g.width - width / 21.0).abs() < 1e-12);

    // The glyph's box starts at the origin and spans its width, and the strokes' height
    // (`buildGlyphBoundingBox`: the y range always takes in 0).
    let ys: Vec<f64> = strokes.iter().flatten().map(|p| p.1).collect();
    let min_y = ys.iter().cloned().fold(0.0, f64::min) / 21.0;
    let max_y = ys.iter().cloned().fold(0.0, f64::max) / 21.0;
    assert_eq!(g.bbox, [0.0, min_y, width / 21.0, max_y]);

    // Drawn at 1 mm, anchored top left: three segments, and every point is the decoded one
    // scaled to the size and moved down by a line height (the glyph sits on the baseline).
    let attrs = TextAttributes {
        size: Vector2I::new(MM, MM),
        h_align: HorizAlign::Left,
        v_align: VertAlign::Top,
        ..TextAttributes::default()
    };
    let segs = stroke_text("A", &attrs, Vector2I::new(0, 0), EdaAngle::ANGLE_0);
    assert_eq!(segs.len(), 3);

    let mut want = Vec::new();
    for s in &strokes {
        for w in s.windows(2) {
            want.push([w[0], w[1]]);
        }
    }
    let at = |p: (f64, f64)| {
        Vector2I::new(
            (p.0 / 21.0 * f64::from(MM)).round() as i32,
            ((p.1 / 21.0 + 1.0) * f64::from(MM)).round() as i32,
        )
    };
    for (got, want) in segs.iter().zip(&want) {
        let (a, b) = (at(want[0]), at(want[1]));
        for (g, w) in got.iter().zip([a, b]) {
            assert!(
                (g.x - w.x).abs() <= 1 && (g.y - w.y).abs() <= 1,
                "{g:?} vs {w:?}"
            );
        }
    }

    // The bounding box of what was drawn.
    let xs: Vec<i32> = segs.iter().flatten().map(|p| p.x).collect();
    let yy: Vec<i32> = segs.iter().flatten().map(|p| p.y).collect();
    let all: Vec<(f64, f64)> = strokes.iter().flatten().copied().collect();
    let min_x = all.iter().map(|p| p.0).fold(f64::MAX, f64::min) / 21.0 * f64::from(MM);
    let max_x = all.iter().map(|p| p.0).fold(f64::MIN, f64::max) / 21.0 * f64::from(MM);
    assert!((f64::from(*xs.iter().min().unwrap()) - min_x).abs() <= 1.0);
    assert!((f64::from(*xs.iter().max().unwrap()) - max_x).abs() <= 1.0);
    let top = (min_y_of(&all) + 1.0) * f64::from(MM);
    assert!((f64::from(*yy.iter().min().unwrap()) - top).abs() <= 1.0);
}

fn min_y_of(all: &[(f64, f64)]) -> f64 {
    all.iter().map(|p| p.1).fold(f64::MAX, f64::min) / 21.0
}

// ---------------------------------------------------------------------------------------
// Layout

fn attrs(h: HorizAlign, v: VertAlign) -> TextAttributes {
    TextAttributes {
        size: Vector2I::new(MM, MM),
        h_align: h,
        v_align: v,
        ..TextAttributes::default()
    }
}

fn bounds(polys: &[Vec<(f64, f64)>]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for &(x, y) in polys.iter().flatten() {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.5
}

#[test]
fn multi_line_justification_bounds() {
    let a = glyph('A').expect("A");
    let mm = f64::from(MM);
    let pitch = f64::from(lf_render::font::interline(mm) as i32);
    let top = a.bbox[1] * mm;

    // Left and top: the first baseline is a line height below the anchor, the second a pitch
    // below that.
    let both = lf_render::font::stroke_polylines(
        "A\nA",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::new(0, 0),
        EdaAngle::ANGLE_0,
    );
    assert_eq!(both.len(), 4);
    let first = bounds(&both[..2]);
    let second = bounds(&both[2..]);
    assert!(near(first[1], mm + top), "{first:?}");
    assert!(near(second[1] - first[1], pitch));
    assert!(near(second[0], first[0]));

    // Centred vertically: the block is `1.17 * size + pitch` tall and sits half above the anchor.
    let height = (mm * 1.17) as i32 + pitch as i32;
    let both = lf_render::font::stroke_polylines(
        "A\nA",
        &attrs(HorizAlign::Left, VertAlign::Center),
        Vector2I::new(0, 0),
        EdaAngle::ANGLE_0,
    );
    assert!(near(
        bounds(&both[..2])[1],
        mm - f64::from(height / 2) + top
    ));

    // Bottom: the whole block is above the anchor.
    let both = lf_render::font::stroke_polylines(
        "A\nA",
        &attrs(HorizAlign::Left, VertAlign::Bottom),
        Vector2I::new(0, 0),
        EdaAngle::ANGLE_0,
    );
    assert!(near(bounds(&both[..2])[1], mm - f64::from(height) + top));
    assert!(bounds(&both)[3] <= 0.0 + mm / 21.0 + 1.0);

    // Centred across: each line is half its advance to the left of the anchor (truncated).
    let advance = (a.width * mm).round() as i32;
    let centred = lf_render::font::stroke_polylines(
        "A\nA",
        &attrs(HorizAlign::Center, VertAlign::Top),
        Vector2I::new(0, 0),
        EdaAngle::ANGLE_0,
    );
    let left = f64::from(-advance / 2);
    let a_min_x = a
        .strokes
        .iter()
        .flatten()
        .map(|p| p.0)
        .fold(f64::MAX, f64::min)
        * mm;
    assert!(near(bounds(&centred[..2])[0], left + a_min_x));
    assert!(near(bounds(&centred[2..])[0], left + a_min_x));

    // Right: the line ends at the anchor, and a longer line starts further left.
    let right = lf_render::font::stroke_polylines(
        "A\nAAA",
        &attrs(HorizAlign::Right, VertAlign::Top),
        Vector2I::new(0, 0),
        EdaAngle::ANGLE_0,
    );
    let short = bounds(&right[..2]);
    let long = bounds(&right[2..]);
    assert!(near(short[0], f64::from(-advance) + a_min_x));
    assert!(near(long[0], f64::from(-3 * advance) + a_min_x));
}

#[test]
fn overbar_markup_produces_an_extra_segment() {
    let plain = stroke_text(
        "AB",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    let over = stroke_text(
        "~{AB}",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    assert_eq!(over.len(), plain.len() + 1);

    // The bar runs above the text, 1.23 heights over the baseline and trimmed a tenth of the
    // width at each end.
    let bar = over.last().expect("the bar comes last");
    let mm = f64::from(MM);
    assert!(near(f64::from(bar[0].y), mm - 1.23 * mm));
    assert!(near(f64::from(bar[0].y), f64::from(bar[1].y)));
    assert!(near(f64::from(bar[0].x), 0.1 * mm));

    // An unbalanced `~{` is text, not markup: its characters draw.
    let open = stroke_text(
        "~{A",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    assert!(
        open.len()
            > stroke_text(
                "A",
                &attrs(HorizAlign::Left, VertAlign::Top),
                Vector2I::default(),
                EdaAngle::ANGLE_0
            )
            .len()
    );
    // An empty markup draws nothing, not even a bar.
    let empty = stroke_text(
        "~{}",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    assert!(empty.is_empty());

    // Subscripts and superscripts are 0.8 of the size, and sit lower and higher.
    let base = lf_render::font::stroke_polylines(
        "A",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    let sub = lf_render::font::stroke_polylines(
        "_{A}",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    let sup = lf_render::font::stroke_polylines(
        "^{A}",
        &attrs(HorizAlign::Left, VertAlign::Top),
        Vector2I::default(),
        EdaAngle::ANGLE_0,
    );
    let (b, s, p) = (bounds(&base), bounds(&sub), bounds(&sup));
    assert!(near(s[3] - s[1], 0.8 * (b[3] - b[1])));
    let a_top = glyph('A').expect("A").bbox[1] * mm;
    // Down by 0.15 of the smaller size, up by 0.35 of it.
    assert!(near(s[1], mm + 0.8 * mm * 0.15 + 0.8 * a_top), "{s:?}");
    assert!(near(p[1], mm - 0.8 * mm * 0.35 + 0.8 * a_top), "{p:?}");
}

#[test]
fn mirrored_text_is_mirrored() {
    let pos = Vector2I::new(5 * MM, 2 * MM);
    let mut a = attrs(HorizAlign::Left, VertAlign::Top);
    let plain = lf_render::font::stroke_polylines("AB1", &a, pos, EdaAngle::ANGLE_0);
    a.mirrored = true;
    let mirrored = lf_render::font::stroke_polylines("AB1", &a, pos, EdaAngle::ANGLE_0);
    assert_eq!(plain.len(), mirrored.len());
    for (p, m) in plain.iter().zip(&mirrored) {
        for (p, m) in p.iter().zip(m) {
            assert!(near(m.0, f64::from(2 * pos.x) - p.0), "{p:?} {m:?}");
            assert!(near(m.1, p.1));
        }
    }
}

#[test]
fn italic_tilts_and_rotation_turns() {
    let mut a = attrs(HorizAlign::Left, VertAlign::Top);
    let up = lf_render::font::stroke_polylines("|", &a, Vector2I::default(), EdaAngle::ANGLE_0);
    a.italic = true;
    let tilted = lf_render::font::stroke_polylines("|", &a, Vector2I::default(), EdaAngle::ANGLE_0);
    // The upright stroke is vertical; the tilt moves the top to the right of the foot.
    let x_span = |p: &[Vec<(f64, f64)>]| {
        let b = bounds(p);
        b[2] - b[0]
    };
    assert!(x_span(&up) < 1.0, "{:?}", bounds(&up));
    // The tilt is 1/8: the top leans right by an eighth of its height.
    let height = bounds(&up)[3] - bounds(&up)[1];
    assert!(near(x_span(&tilted), height / 8.0));

    // A quarter turn counter-clockwise swaps the extents.
    a.italic = false;
    let turned =
        lf_render::font::stroke_polylines("AAA", &a, Vector2I::default(), EdaAngle::ANGLE_90);
    let flat = lf_render::font::stroke_polylines("AAA", &a, Vector2I::default(), EdaAngle::ANGLE_0);
    let (f, t) = (bounds(&flat), bounds(&turned));
    assert!(near(t[3] - t[1], f[2] - f[0]));
    assert!(near(t[2] - t[0], f[3] - f[1]));
}

#[test]
fn odd_text_draws_without_panicking() {
    let a = attrs(HorizAlign::Center, VertAlign::Center);
    let at = Vector2I::default();
    for text in [
        "",
        "\n",
        "\n\n\n",
        "\t",
        "a\tb\tc",
        "~{",
        "~{}",
        "~{~{~{",
        "^{_{~{x}}}",
        "${",
        "\u{0}\u{1}\u{7f}",
        "\u{10ffff}",
        "http://",
        "https://x y",
        "{unknown}",
    ] {
        for angle in [0.0, 33.0, 90.0, -45.0, 720.0] {
            let _ = stroke_text(text, &a, at, EdaAngle(angle));
        }
    }
    let deep = "~{".repeat(500);
    let _ = stroke_text(&deep, &a, at, EdaAngle::ANGLE_0);

    // Degenerate sizes and widths.
    let mut zero = a.clone();
    zero.size = Vector2I::new(0, 0);
    let _ = stroke_text("Hello\tWorld", &zero, at, EdaAngle::ANGLE_0);
    let mut huge = a.clone();
    huge.size = Vector2I::new(i32::MAX, i32::MAX);
    huge.stroke_width = i32::MAX;
    let _ = stroke_text(
        "Hello\tWorld\nx",
        &huge,
        Vector2I::new(i32::MAX, i32::MIN),
        EdaAngle(10.0),
    );
    let mut neg = a.clone();
    neg.size = Vector2I::new(-MM, -MM);
    let _ = stroke_text("Hello\tx", &neg, at, EdaAngle::ANGLE_0);

    // A character the font doesn't have draws as `?`.
    let unknown = stroke_text("\u{1F600}", &a, at, EdaAngle::ANGLE_0);
    assert_eq!(unknown, stroke_text("?", &a, at, EdaAngle::ANGLE_0));
    assert!(glyph('\u{1F600}').is_none());
    assert!(glyph('\u{1f}').is_none());
}

#[test]
fn the_table_covers_the_ascii_and_the_space_has_no_strokes() {
    assert!(lf_render::font::glyph_count() > 0x100);
    let space = glyph(' ').expect("space");
    assert!(space.strokes.is_empty());
    assert!(space.width > 0.0);
    // KiCad's interline factor: 1.68 * 0.9583 of the height.
    assert!((lf_render::font::interline(1000.0) - 1609.944).abs() < 1e-9);
    // A CJK glyph from the table's far end decodes too.
    assert!(glyph('\u{4e00}').is_some_and(|g| !g.strokes.is_empty()));
}

#[test]
fn text_breaks_to_the_column() {
    use lf_render::font::linebreak_text;
    let size = Vector2I::new(MM, MM);
    // Wide: nothing moves. Narrow: every word is its own line.
    assert_eq!(
        linebreak_text("aaa bbb ccc", 100 * MM, size, 0, false),
        "aaa bbb ccc"
    );
    assert_eq!(
        linebreak_text("aaa bbb ccc", MM, size, 0, false),
        "aaa\nbbb\nccc"
    );
    // Room for two words but not three.
    let adv = |c: char| (glyph(c).expect("glyph").width * f64::from(MM)).round() as i32;
    let space = adv(' ');
    let two = 3 * adv('a') + space + 3 * adv('b');
    assert_eq!(
        linebreak_text("aaa bbb ccc", two + 10, size, 0, false),
        "aaa bbb\nccc"
    );
    // Newlines in the text stay.
    assert_eq!(linebreak_text("a\nb", 100 * MM, size, 0, false), "a\nb");
}

// ---------------------------------------------------------------------------------------
// The scene

fn header() -> Header {
    Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: Some("10.99".into()),
    }
}

fn id(n: u16) -> ItemId {
    let mut b = [0; 16];
    b[14] = (n >> 8) as u8;
    b[15] = n as u8;
    Kiid::from_bytes(b)
}

const SILK: RenderLayer = RenderLayer::Board(PcbLayerId::F_SILKS);

fn text_item(text: &str, at: Vector2I) -> BoardItem {
    let mut t = Text {
        layer: PcbLayerId::F_SILKS,
        ..Text::default()
    };
    t.text.text = text.into();
    t.text.pos = at;
    t.text.attributes.size = Vector2I::new(MM, MM);
    BoardItem::Text(Box::new(t))
}

fn field_item(text: &str, id_: FieldId, name: &str, visible: bool) -> BoardItem {
    let mut t = Text {
        layer: PcbLayerId::F_SILKS,
        ..Text::default()
    };
    t.text.text = text.into();
    t.text.visible = visible;
    t.text.attributes.size = Vector2I::new(MM, MM);
    BoardItem::Field(Box::new(Field {
        text: t,
        id: id_,
        name: name.into(),
        ordinal: 0,
    }))
}

/// A footprint at (20, 10) mm with these fields: `(text, id, name, visible)`.
fn board_with_fields(fields: &[(&str, FieldId, &str, bool)]) -> Board {
    let mut board = Board::new(header());
    let ids: Vec<ItemId> = (0..fields.len()).map(|i| id(10 + i as u16)).collect();
    let mut fp = Footprint {
        fields: ids.clone(),
        ..Footprint::default()
    };
    fp.transform.translate = Vector2I::new(20 * MM, 10 * MM);
    board
        .add_item(id(1), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    for (fid, (text, kind, name, visible)) in ids.iter().zip(fields) {
        board
            .add_owned_item(*fid, field_item(text, *kind, name, *visible))
            .unwrap();
    }
    board
}

fn silk_vertices(scene: &Scene) -> Vec<[f32; 2]> {
    scene
        .mesh(SILK)
        .map(|m| m.vertices().to_vec())
        .unwrap_or_default()
}

fn bounds_mm(scene: &Scene) -> [f64; 4] {
    scene
        .mesh(SILK)
        .and_then(|m| m.bounds())
        .expect("silk has triangles")
        .map(|v| v / 1e6)
}

#[test]
fn a_footprint_field_resolves_its_reference() {
    let with_var = board_with_fields(&[
        ("R17", FieldId::Reference, "", true),
        ("${REFERENCE}-x", FieldId::Value, "", true),
    ]);
    let literal = board_with_fields(&[
        ("R17", FieldId::Reference, "", true),
        ("R17-x", FieldId::Value, "", true),
    ]);
    let (a, b) = (Scene::build(&with_var), Scene::build(&literal));
    assert!(!silk_vertices(&a).is_empty());
    assert_eq!(silk_vertices(&a), silk_vertices(&b));

    // The text sits at the footprint, not at the board's origin.
    let [x0, y0, x1, y1] = bounds_mm(&a);
    assert!(
        x0 > 15.0 && x1 < 25.0 && y0 > 5.0 && y1 < 15.0,
        "{x0} {y0} {x1} {y1}"
    );

    // Another field of the footprint resolves by name, and `${LAYER}` is the text's layer.
    let named = board_with_fields(&[
        ("R17", FieldId::Reference, "", true),
        ("5k", FieldId::User, "Tol", true),
        ("${Tol}/${LAYER}", FieldId::Value, "", true),
    ]);
    let literal = board_with_fields(&[
        ("R17", FieldId::Reference, "", true),
        ("5k", FieldId::User, "Tol", true),
        ("5k/F.Silkscreen", FieldId::Value, "", true),
    ]);
    assert_eq!(
        silk_vertices(&Scene::build(&named)),
        silk_vertices(&Scene::build(&literal))
    );
}

#[test]
fn project_and_title_block_variables_resolve() {
    let mut board = Board::new(header());
    board
        .add_item(id(1), text_item("rev ${ASSEMBLY}", Vector2I::default()))
        .unwrap();
    let mut literal = Board::new(header());
    literal
        .add_item(id(1), text_item("rev B", Vector2I::default()))
        .unwrap();
    let vars: BTreeMap<String, String> = [("ASSEMBLY".to_string(), "B".to_string())].into();

    let resolved = Scene::build_with_variables(&board, &vars);
    assert_eq!(
        silk_vertices(&resolved),
        silk_vertices(&Scene::build(&literal))
    );
    assert_eq!(resolved.text_variables(), &vars);

    // Without the variable the reference stays as written.
    let mut shown_raw = Board::new(header());
    shown_raw
        .add_item(id(1), text_item("rev ${ASSEMBLY}", Vector2I::default()))
        .unwrap();
    assert_eq!(
        silk_vertices(&Scene::build(&board)),
        silk_vertices(&Scene::build(&shown_raw))
    );
    assert_ne!(
        silk_vertices(&Scene::build(&board)),
        silk_vertices(&Scene::build(&literal))
    );

    // Setting the variables on a built scene redraws the text.
    let mut scene = Scene::build(&board);
    scene.set_text_variables(&board, &vars);
    assert_eq!(
        silk_vertices(&scene),
        silk_vertices(&Scene::build(&literal))
    );

    // The title block resolves too, and the project's variable wins over nothing.
    let mut titled = Board::new(header());
    titled.title_block.title = "Hello".into();
    titled.title_block.comments[2] = "c3".into();
    titled
        .add_item(
            id(1),
            text_item("${TITLE} ${COMMENT3} ${NOPE}", Vector2I::default()),
        )
        .unwrap();
    let mut want = Board::new(header());
    want.add_item(id(1), text_item("Hello c3 ${NOPE}", Vector2I::default()))
        .unwrap();
    assert_eq!(
        silk_vertices(&Scene::build(&titled)),
        silk_vertices(&Scene::build(&want))
    );
}

#[test]
fn escaped_references_show_as_written() {
    let mut board = Board::new(header());
    board
        .add_item(id(1), text_item("\\${ASSEMBLY}", Vector2I::default()))
        .unwrap();
    let mut literal = Board::new(header());
    literal
        .add_item(id(1), text_item("${ASSEMBLY}", Vector2I::default()))
        .unwrap();
    let vars: BTreeMap<String, String> = [("ASSEMBLY".to_string(), "B".to_string())].into();
    assert_eq!(
        silk_vertices(&Scene::build_with_variables(&board, &vars)),
        silk_vertices(&Scene::build(&literal))
    );
}

fn square_glyph(x: i32, y: i32, side: i32) -> ShapePolySet {
    let mut set = ShapePolySet::new();
    set.add_outline(ShapeLineChain::from_points(
        vec![
            Vector2I::new(x, y),
            Vector2I::new(x + side, y),
            Vector2I::new(x + side, y + side),
            Vector2I::new(x, y + side),
        ],
        true,
    ));
    set
}

#[test]
fn a_render_cache_text_draws_its_polygons() {
    let mut item = text_item("Hi", Vector2I::new(5 * MM, 5 * MM));
    if let BoardItem::Text(t) = &mut item {
        t.text.attributes.font_name = "Arial".into();
        t.text.render_cache = Some(RenderCache {
            text: "Hi".into(),
            angle: EdaAngle::ANGLE_0,
            glyphs: vec![square_glyph(10 * MM, 10 * MM, MM)],
        });
    }
    let mut board = Board::new(header());
    board.add_item(id(1), item.clone()).unwrap();
    let scene = Scene::build(&board);
    let mesh = scene.mesh(SILK).expect("the cached glyph draws");
    assert!((mesh.area() - 1e12).abs() < 1e6, "area {}", mesh.area());
    assert_eq!(bounds_mm(&scene), [10.0, 10.0, 11.0, 11.0]);

    // A cache for other text no longer fits, and the stroke font draws instead.
    if let BoardItem::Text(t) = &mut item {
        t.text.text = "Ho".into();
    }
    let mut stale = Board::new(header());
    stale.add_item(id(1), item.clone()).unwrap();
    let b = bounds_mm(&Scene::build(&stale));
    assert!(b[0] < 6.0, "{b:?}");

    // A cache on a text in the stroke font is not used.
    if let BoardItem::Text(t) = &mut item {
        t.text.text = "Hi".into();
        t.text.attributes.font_name = String::new();
    }
    let mut stroke = Board::new(header());
    stroke.add_item(id(1), item).unwrap();
    assert!(bounds_mm(&Scene::build(&stroke))[0] < 6.0);
}

#[test]
fn a_hidden_field_draws_nothing() {
    let board = board_with_fields(&[
        ("R1", FieldId::Reference, "", true),
        ("10k", FieldId::Value, "", false),
    ]);
    let shown = board_with_fields(&[("R1", FieldId::Reference, "", true)]);
    let (a, b) = (Scene::build(&board), Scene::build(&shown));
    assert!(!silk_vertices(&a).is_empty());
    assert_eq!(silk_vertices(&a), silk_vertices(&b));

    // Nothing else on the layer: a board with only a hidden field has no mesh at all.
    let hidden = board_with_fields(&[("R1", FieldId::Reference, "", false)]);
    assert!(Scene::build(&hidden).mesh(SILK).is_none());

    // And the layer's visibility is the mask's: a text on a hidden layer isn't shown.
    let mut mask = LayerMask::all();
    assert!(mask.shows(SILK));
    mask.layers = lf_board::LayerSet::from_layers(&[PcbLayerId::F_CU]);
    assert!(!mask.shows(SILK));
}

#[test]
fn a_field_keeps_upright_with_its_footprint() {
    let build = |rotate: f64, upright: bool| {
        let mut board = board_with_fields(&[("AB", FieldId::Reference, "", true)]);
        if let Some(BoardItem::Footprint(fp)) = board.item_mut(&id(1)) {
            fp.transform.rotate = EdaAngle(rotate);
        }
        if let Some(BoardItem::Field(f)) = board.item_mut(&id(10)) {
            f.text.text.attributes.keep_upright = upright;
            f.text.text.attributes.h_align = HorizAlign::Left;
            f.text.text.attributes.v_align = VertAlign::Top;
        }
        Scene::build(&board)
    };
    let flat = build(0.0, true);
    // A half turn would stand the text on its head; keeping upright draws it as flat.
    assert_eq!(silk_vertices(&build(180.0, true)), silk_vertices(&flat));
    assert_ne!(silk_vertices(&build(180.0, false)), silk_vertices(&flat));
}

#[test]
fn text_boxes_draw_their_border_and_their_text() {
    let make = |border: bool, text: &str| {
        let mut tb = TextBox::default();
        tb.shape.start = Vector2I::new(0, 0);
        tb.shape.end = Vector2I::new(20 * MM, 6 * MM);
        tb.shape.layer = PcbLayerId::F_SILKS;
        tb.shape.stroke.width = 200_000;
        tb.border = border;
        tb.text.text = text.into();
        tb.text.attributes.size = Vector2I::new(MM, MM);
        let mut board = Board::new(header());
        board
            .add_item(id(1), BoardItem::TextBox(Box::new(tb)))
            .unwrap();
        Scene::build(&board)
    };
    // The border reaches half its width beyond the box.
    let b = bounds_mm(&make(true, "Box"));
    assert!(
        (b[0] + 0.1).abs() < 0.01 && (b[2] - 20.1).abs() < 0.01,
        "{b:?}"
    );
    assert!(
        (b[1] + 0.1).abs() < 0.01 && (b[3] - 6.1).abs() < 0.01,
        "{b:?}"
    );
    // Without it only the text draws, inside the box and anchored to the left margin.
    let t = bounds_mm(&make(false, "Box"));
    assert!(
        t[0] > 0.0 && t[2] < 20.0 && t[1] > 0.0 && t[3] < 6.0,
        "{t:?}"
    );

    // Long text breaks to the box: it takes more lines, so it is taller.
    let long = "word ".repeat(20);
    let wrapped = bounds_mm(&make(false, &long));
    assert!(wrapped[2] < 20.0);
    assert!(wrapped[3] - wrapped[1] > t[3] - t[1]);
}

/// A dashed border is cut into dashes along each side (`STROKE_PARAMS::Stroke` over the box's
/// sides), so it covers less than a solid one.
#[test]
fn a_text_box_border_may_be_dashed() {
    let area = |style: lf_board::stroke_params::LineStyle| {
        let mut tb = TextBox::default();
        tb.shape.start = Vector2I::new(0, 0);
        tb.shape.end = Vector2I::new(20 * MM, 6 * MM);
        tb.shape.layer = PcbLayerId::F_SILKS;
        tb.shape.stroke.width = 200_000;
        tb.shape.stroke.style = style;
        tb.border = true;
        let mut board = Board::new(header());
        board
            .add_item(id(1), BoardItem::TextBox(Box::new(tb)))
            .unwrap();
        let scene = Scene::build(&board);
        scene
            .mesh(lf_render::RenderLayer::Board(PcbLayerId::F_SILKS))
            .unwrap()
            .area()
            / 1e12
    };
    use lf_board::stroke_params::LineStyle;
    let (solid, dashed) = (area(LineStyle::Solid), area(LineStyle::Dash));
    // Dashes of 2.2 mm every 3 mm, each side afresh: 15.2 mm of a 20 mm side in seven, 4.4
    // mm of a 6 mm side in two; each with round ends.
    let want = 2.0 * (15.2 + 4.4) * 0.2 + 18.0 * std::f64::consts::PI * 0.01;
    assert!(
        (dashed - want).abs() < 0.05,
        "dashed {dashed} mm², want {want}"
    );
    assert!(solid > dashed + 1.5, "solid {solid} mm²");
}

#[test]
fn table_cells_draw_their_text_and_the_table_its_borders() {
    let mut table = Table {
        layer: PcbLayerId::F_SILKS,
        col_count: 2,
        ..Table::default()
    };
    table.border_stroke.width = 150_000;
    table.separators_stroke.width = 100_000;
    for (i, text) in ["A${ROW}", "${ADDR}", "c", "d"].iter().enumerate() {
        let mut cell = TableCell::new(false);
        let (col, row) = ((i % 2) as i32, (i / 2) as i32);
        cell.text_box.shape.start = Vector2I::new(col * 10 * MM, row * 4 * MM);
        cell.text_box.shape.end = Vector2I::new((col + 1) * 10 * MM, (row + 1) * 4 * MM);
        cell.text_box.text.text = (*text).into();
        cell.text_box.text.attributes.size = Vector2I::new(MM, MM);
        table.add_cell(cell);
    }
    let mut board = Board::new(header());
    board
        .add_item(id(1), BoardItem::Table(Box::new(table.clone())))
        .unwrap();
    let scene = Scene::build(&board);
    let b = bounds_mm(&scene);
    // The outside border is drawn, half its width beyond the cells.
    assert!(
        (b[0] + 0.075).abs() < 0.01 && (b[2] - 20.075).abs() < 0.01,
        "{b:?}"
    );

    // A cell's row and address resolve.
    let mut literal = table.clone();
    literal.cells[0].text_box.text.text = "A1".into();
    literal.cells[1].text_box.text.text = "B1".into();
    let mut lb = Board::new(header());
    lb.add_item(id(1), BoardItem::Table(Box::new(literal)))
        .unwrap();
    assert_eq!(silk_vertices(&scene), silk_vertices(&Scene::build(&lb)));

    // A cell that is spanned over draws nothing.
    let mut spanned = table;
    for c in &mut spanned.cells {
        c.col_span = 0;
    }
    spanned.stroke_external = false;
    spanned.stroke_header_separator = false;
    spanned.stroke_rows = false;
    spanned.stroke_columns = false;
    let mut sb = Board::new(header());
    sb.add_item(id(1), BoardItem::Table(Box::new(spanned)))
        .unwrap();
    assert!(Scene::build(&sb).mesh(SILK).is_none());
}

#[test]
fn dimension_text_draws_on_its_layer() {
    let mut dim = Dimension::new(DimensionKind::Aligned);
    dim.text.text = EdaText {
        text: "12.5 mm".into(),
        pos: Vector2I::new(3 * MM, 3 * MM),
        ..EdaText::default()
    };
    dim.text.text.attributes.size = Vector2I::new(MM, MM);
    let mut board = Board::new(header());
    board
        .add_item(id(1), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    let scene = Scene::build(&board);
    let b = scene
        .mesh(RenderLayer::SidelessText(PcbLayerId::DWGS_USER))
        .and_then(|m| m.bounds())
        .expect("the text draws on Dwgs.User, a layer of neither side");
    assert!(b[0] < 3e6 && b[2] > 3e6);
}

#[test]
fn text_survives_an_update() {
    let mut board = board_with_fields(&[("R1", FieldId::Reference, "", true)]);
    let mut scene = Scene::build(&board);
    let before = silk_vertices(&scene);
    if let Some(BoardItem::Field(f)) = board.item_mut(&id(10)) {
        f.text.text.text = "R22".into();
    }
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(10)]);
    assert_ne!(silk_vertices(&scene), before);
    assert_eq!(silk_vertices(&scene), silk_vertices(&Scene::build(&board)));
}
