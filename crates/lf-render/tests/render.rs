// Ported from KiCad: none (tests for Leadframe's renderer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing a frame offscreen, and building scenes of real boards.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use lf_board::{Board, BoardItem, Header, Kiid, PcbLayerId, Track};
use lf_geom::{Vector2I, mm_to_iu};
use lf_render::{Camera, ColorTheme, LayerMask, RenderLayer, Renderer, Scene};

/// The one 64-pixel renderer the frame tests share, each holding it while it draws, with the
/// theme it was made with. A device per test, made and dropped on parallel test threads,
/// crashed the Vulkan loader on CI now and then (SIGSEGV), so a test that draws with another
/// renderer holds this one's turn too. Without an adapter it says so and
/// returns `None`, unless `LEADFRAME_REQUIRE_RENDER` is set (as on CI).
fn renderer(what: &str) -> Option<MutexGuard<'static, Renderer>> {
    static SHARED: OnceLock<Result<(Mutex<Renderer>, ColorTheme), String>> = OnceLock::new();
    let shared = SHARED.get_or_init(|| {
        pollster::block_on(Renderer::new_offscreen((64, 64)))
            .map(|r| {
                let theme = r.theme.clone();
                (Mutex::new(r), theme)
            })
            .map_err(|why| why.to_string())
    });
    match shared {
        Ok((r, theme)) => {
            let mut r = r.lock().unwrap_or_else(PoisonError::into_inner);
            // A test may change the theme; the next one starts from the one it was made with.
            r.theme = theme.clone();
            Some(r)
        }
        Err(why) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping the {what}: {why}");
            None
        }
    }
}

/// Draws a wide F.Cu track across a small board and checks the frame's middle pixel is the
/// F.Cu colour and its corner the background. Without a GPU adapter it says so and passes,
/// unless `LEADFRAME_REQUIRE_RENDER` is set (as on CI), when it fails.
#[test]
fn offscreen_frame_draws_a_track() {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    let track = Track {
        start: Vector2I::new(mm_to_iu(-5.0), 0),
        end: Vector2I::new(mm_to_iu(5.0), 0),
        width: mm_to_iu(2.0),
        layer: PcbLayerId::F_CU,
        ..Track::default()
    };
    board
        .add_item(Kiid::from_bytes([1; 16]), BoardItem::Track(track))
        .unwrap();
    let scene = Scene::build(&board);

    let Some(mut renderer) = renderer("offscreen frame") else {
        return;
    };
    let camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: mm_to_iu(0.25).into(),
        mirrored: false,
    };
    renderer
        .draw(
            &scene,
            &camera,
            &LayerMask::all(),
            &Default::default(),
            &Default::default(),
        )
        .expect("a frame");
    let pixels = renderer.read_pixels().expect("the frame's pixels");
    let at = |x: usize, y: usize| &pixels[4 * (y * 64 + x)..4 * (y * 64 + x) + 3];
    let theme = &renderer.theme;
    let rgb = |c: lf_render::Color| [c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32);
    let close = |got: &[u8], want: [i32; 3]| {
        got.iter()
            .zip(want)
            .all(|(g, w)| (i32::from(*g) - w).abs() <= 2)
    };
    let fcu = rgb(theme.render_color(RenderLayer::Board(PcbLayerId::F_CU)));
    assert!(
        close(at(32, 32), fcu),
        "middle {:?} not F.Cu {fcu:?}",
        at(32, 32)
    );
    let bg = rgb(theme.background);
    assert!(
        close(at(1, 1), bg),
        "corner {:?} not background {bg:?}",
        at(1, 1)
    );
}

/// KiCad's GAL draws every stroke at least a pixel wide (`GAL::SetMinLineWidth( 1.0f )`), so a
/// line of zero width, which `getLineThickness` draws at `m_outlineWidth` (1 nm), and a point's
/// 1 nm cross both show at a zoom where a nanometre is far below a pixel.
#[test]
fn a_hairline_and_a_point_are_visible() {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    // Rows and columns are 0.25 mm; 0.125 mm off the origin is a pixel centre.
    let mut line = lf_board::Shape {
        start: Vector2I::new(mm_to_iu(-5.0), mm_to_iu(0.125)),
        end: Vector2I::new(mm_to_iu(5.0), mm_to_iu(0.125)),
        layer: PcbLayerId::F_SILKS,
        ..lf_board::Shape::default()
    };
    line.stroke.width = 0;
    board
        .add_item(Kiid::from_bytes([1; 16]), BoardItem::Shape(Box::new(line)))
        .unwrap();
    let point = lf_board::Point {
        lib_pos: Vector2I::new(mm_to_iu(0.125), mm_to_iu(4.125)),
        layer: PcbLayerId::F_CU,
        ..lf_board::Point::default()
    };
    board
        .add_item(Kiid::from_bytes([2; 16]), BoardItem::Point(Box::new(point)))
        .unwrap();
    let scene = Scene::build(&board);
    let Some(mut renderer) = renderer("hairline frame") else {
        return;
    };
    let camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: mm_to_iu(0.25).into(),
        mirrored: false,
    };
    renderer
        .draw(
            &scene,
            &camera,
            &LayerMask::all(),
            &Default::default(),
            &Default::default(),
        )
        .expect("a frame");
    let pixels = renderer.read_pixels().expect("the frame's pixels");
    let bg = renderer.theme.background;
    let bg = [bg.r, bg.g, bg.b].map(|v| (v * 255.0).round() as i32);
    let lit = |x: usize, y: usize| {
        let p = &pixels[4 * (y * 64 + x)..4 * (y * 64 + x) + 3];
        p.iter().zip(bg).any(|(g, b)| (i32::from(*g) - b).abs() > 8)
    };
    // The line runs from column 12 to 52 on row 32.
    let row = (14..50).filter(|x| lit(*x, 32)).count();
    assert_eq!(row, 36, "the hairline's pixels on its row");
    assert!(!lit(32, 28), "the line is a pixel thin");
    // The point at column 32, row 48.
    let around = (44..53)
        .flat_map(|y| (28..37).map(move |x| (x, y)))
        .filter(|(x, y)| lit(*x, *y))
        .count();
    assert!(around >= 5, "the point's pixels: {around}");
}

/// Times a scene build of the largest board in KiCad's test data, with its connectivity's
/// copper layers as the editor draws it: run it in release with `--ignored`. With
/// `LEADFRAME_PERF` set it also fails when a build takes 10 s or more, or when updating one
/// item takes 50 ms or more. Those are generous ceilings for a release build; debug builds
/// only print.
#[test]
#[ignore = "a timing run on a 46 MB board; run in release with --ignored"]
fn vcu118_scene_build_time() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let flashing = lf_connectivity::Connectivity::build(&board)
        .flashing()
        .clone();
    let start = Instant::now();
    let mut scene = Scene::build_with_options(
        &board,
        &Default::default(),
        lf_render::SceneOptions {
            flashing: flashing.clone(),
            ..Default::default()
        },
    );
    let elapsed = start.elapsed();
    let count = |scene: &Scene| {
        let (mut all, mut names) = ((0, 0), (0, 0));
        for layer in scene.draw_order() {
            if let Some(mesh) = scene.mesh(*layer) {
                let n = (mesh.vertices().len(), mesh.indices().len() / 3);
                all = (all.0 + n.0, all.1 + n.1);
                if layer.is_netname() {
                    names = (names.0 + n.0, names.1 + n.1);
                }
            }
        }
        (all, names)
    };
    let ((vertices, triangles), _) = count(&scene);
    println!(
        "Scene::build on VCU118: {:.3} s, {vertices} vertices, {triangles} triangles",
        elapsed.as_secs_f64()
    );
    // What the vertices take: positions, and the stroke offsets the layers of fills alone
    // don't keep.
    let (mut all, mut offsets, mut uploaded, mut zeros) = (0usize, 0usize, 0usize, 0usize);
    for layer in scene.mesh_layers() {
        if let Some(mesh) = scene.mesh(layer) {
            all += mesh.vertices().len();
            offsets += mesh.offsets().len();
            // The renderer uploads no offsets for a mesh of fills alone.
            // It binds one shared buffer of zeros, as long as the largest such mesh, instead.
            if mesh.offsets().iter().any(|o| *o != [0, 0]) {
                uploaded += mesh.offsets().len();
            } else {
                zeros = zeros.max(mesh.vertices().len());
            }
        }
    }
    println!(
        "vertex memory: {all} vertices, {} MB of positions, {} MB of offsets for {offsets} \
         of them on the CPU, {} MB on the GPU, and {:.1} MB of shared zero offsets",
        all * 8 / 1_000_000,
        offsets * 4 / 1_000_000,
        uploaded * 4 / 1_000_000,
        zeros as f64 * 4.0 / 1e6
    );
    let enforce = perf_enforced();
    assert!(
        !enforce || elapsed.as_secs_f64() < 10.0,
        "Scene::build took {:.3} s, over the 10 s ceiling",
        elapsed.as_secs_f64()
    );

    // The names for a 1600 by 1000 pixel view fitted to the board, then zoomed in 16 times on
    // its middle, then panned by a whole view.
    let size = (1600.0, 1000.0);
    let edges = scene
        .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
        .and_then(|m| m.bounds())
        .expect("the board has an outline");
    let fit = Camera::fit(edges, size);
    let zoomed = Camera {
        iu_per_px: fit.iu_per_px / 16.0,
        ..fit
    };
    let panned = Camera {
        center_iu: (
            zoomed.center_iu.0 + size.0 * zoomed.iu_per_px,
            zoomed.center_iu.1,
        ),
        ..zoomed
    };
    for (what, camera) in [("fitted", fit), ("zoomed 16x", zoomed), ("panned", panned)] {
        let start = Instant::now();
        scene.lay_out_now(&board, camera.viewport(size), camera.view_scale());
        let laid = start.elapsed();
        let (_, (names_v, names_t)) = count(&scene);
        println!(
            "net names {what} (scale {:.2}): laid out in {:.1} ms, {names_v} vertices, \
             {names_t} triangles",
            camera.view_scale(),
            laid.as_secs_f64() * 1e3
        );
    }

    let start = Instant::now();
    let ids: Vec<_> = board.items().take(1).map(|(id, _)| *id).collect();
    scene.update_items(&board, &flashing, &ids);
    let update = start.elapsed();
    println!(
        "update_items of one item: {:.3} ms",
        update.as_secs_f64() * 1e3
    );
    assert!(
        !enforce || update.as_secs_f64() < 0.05,
        "update_items took {:.3} ms, over the 50 ms ceiling",
        update.as_secs_f64() * 1e3
    );
}

/// Times one footprint move on the largest board, as a drag preview, a commit, an undo or a
/// remote change set makes it: `Scene::update_items` with the scene's inspector built, so
/// its index is updated too. Run it in release with `--ignored`. With `LEADFRAME_PERF` set
/// it fails when the median move takes 1.5 ms or more: the full viewer's whole-board passes
/// had made it about 70 ms, against 0.76 ms before them.
#[test]
#[ignore = "a timing run on a 48 MB board; run in release with --ignored"]
fn vcu118_footprint_move_time() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let mut board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut scene = Scene::build(&board);
    scene.inspector(&board);
    // A footprint with pads, moved back and forth by a millimetre.
    let (id, at) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) if !fp.pads.is_empty() => Some((*id, fp.position())),
            _ => None,
        })
        .expect("the board has footprints");
    let mut times = Vec::new();
    for i in 0..41 {
        let dx = if i % 2 == 0 { mm_to_iu(1.0) } else { 0 };
        board
            .set_footprint_position(&id, Vector2I::new(at.x + dx, at.y))
            .expect("the move fits");
        let start = Instant::now();
        scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
    println!(
        "one footprint move, scene and inspector: {median:.3} ms median, {worst:.3} ms at most"
    );
    assert!(
        !perf_enforced() || median < 1.5,
        "a footprint move took {median:.3} ms, over the 1.5 ms ceiling"
    );
}

/// The median time, in milliseconds, of 41 one-footprint moves through `Scene::update_items`
/// on `board`, moving the first footprint that has pads back and forth by a millimetre.
fn median_footprint_move_ms(mut board: Board) -> f64 {
    let mut scene = Scene::build(&board);
    scene.inspector(&board);
    let (id, at) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) if !fp.pads.is_empty() => Some((*id, fp.position())),
            _ => None,
        })
        .expect("the board has footprints");
    let mut times = Vec::new();
    for i in 0..41 {
        let dx = if i % 2 == 0 { mm_to_iu(1.0) } else { 0 };
        board
            .set_footprint_position(&id, Vector2I::new(at.x + dx, at.y))
            .expect("the move fits");
        let start = Instant::now();
        scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// A footprint move on a board with drill maps costs no more than 2 ms over the same move
/// with the maps removed: only the moved footprint's holes resolve their marks again. Run it
/// in release with `--ignored`; with `LEADFRAME_PERF` set it fails over the ceiling.
#[test]
#[ignore = "a timing run; run in release with --ignored"]
fn drill_map_footprint_move_time() {
    let Some(board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let mut bare = board.clone();
    let maps: Vec<Kiid> = bare
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::DrillMap(_)))
        .map(|(id, _)| *id)
        .collect();
    assert!(!maps.is_empty(), "the board has drill maps");
    bare.remove_items(&maps);
    let with_maps = median_footprint_move_ms(board);
    let without = median_footprint_move_ms(bare);
    println!(
        "one footprint move: {with_maps:.3} ms median with drill maps, {without:.3} ms without"
    );
    assert!(
        !perf_enforced() || with_maps - without <= 2.0,
        "drill maps cost {:.3} ms a move, over the 2 ms ceiling",
        with_maps - without
    );
}

/// A footprint move on the largest board, once it has a drill map: the move costs no more than
/// 2 ms over the same move on the board without it. Only the moved footprint's holes resolve
/// their marks again, where resolving every via and pad on the board again took tens of
/// milliseconds. Run it in release with `--ignored`; with `LEADFRAME_PERF` set it fails over
/// the ceiling.
#[test]
#[ignore = "a timing run on a 48 MB board; run in release with --ignored"]
fn vcu118_drill_map_footprint_move_time() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let bare = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut mapped = bare.clone();
    mapped
        .add_item(
            Kiid::from_bytes([0xd7; 16]),
            BoardItem::DrillMap(Box::new(lf_board::DrillMap {
                layer: PcbLayerId::DWGS_USER,
                ..lf_board::DrillMap::default()
            })),
        )
        .expect("the map is new");
    let with_map = median_footprint_move_ms(mapped);
    let without = median_footprint_move_ms(bare);
    println!(
        "one footprint move on VCU118: {with_map:.3} ms median with a drill map, {without:.3} ms without"
    );
    assert!(
        !perf_enforced() || with_map - without <= 2.0,
        "a drill map costs {:.3} ms a move, over the 2 ms ceiling",
        with_map - without
    );
}

/// Times a wheel zoom on the largest board: 60 zoom steps on the board's middle, in from a
/// sixth of the track-name scale to past it and back, each recording the view
/// (`Scene::set_view`) and then working on the names for a frame (`Scene::step` with a 4 ms
/// budget), and then stepping until the names settle. Run it in release with `--ignored`.
/// With `LEADFRAME_PERF` set it fails when `set_view` takes 1 ms or more, or a `step` 5 ms or
/// more: laying a band's names out in one go took up to 22 ms.
#[test]
#[ignore = "a timing run on a 48 MB board; run in release with --ignored"]
fn vcu118_zoom_step_time() {
    use lf_render::StepResult;
    use std::time::Duration;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut scene = Scene::build(&board);
    let size = (1600.0, 1000.0);
    let [x0, y0, x1, y1] = scene
        .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
        .and_then(|m| m.bounds())
        .expect("the board has an outline");
    let camera = |scale: f64| Camera {
        center_iu: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
        iu_per_px: Camera::iu_per_px_at_scale(scale),
        mirrored: false,
    };
    let budget = Duration::from_millis(4);
    let (from, to) = (8.0_f64, 128.0_f64);
    let start = camera(from);
    scene.lay_out_now(&board, start.viewport(size), start.view_scale());
    let notch = (to / from).powf(1.0 / 30.0);
    let (mut set_view_max, mut step_max) = (0.0_f64, 0.0_f64);
    let (mut swaps, mut steps) = (0, 0);
    let mut step = |scene: &mut Scene| {
        let t = Instant::now();
        let result = scene.step(&board, budget);
        step_max = step_max.max(t.elapsed().as_secs_f64() * 1e3);
        steps += 1;
        if result == StepResult::Swapped {
            swaps += 1;
        }
        result
    };
    for i in 1..=60 {
        let k = if i <= 30 { i } else { 60 - i };
        let c = camera(from * notch.powi(k));
        let t = Instant::now();
        scene.set_view(&board, c.viewport(size), c.view_scale());
        set_view_max = set_view_max.max(t.elapsed().as_secs_f64() * 1e3);
        step(&mut scene);
    }
    while step(&mut scene) != StepResult::Idle {}
    println!(
        "wheel zoom over 60 steps: set_view {set_view_max:.3} ms at most, step {step_max:.3} ms \
         at most ({steps} steps, {swaps} swaps)"
    );
    let enforce = perf_enforced();
    assert!(
        !enforce || set_view_max < 1.0,
        "set_view took {set_view_max:.3} ms, over the 1 ms ceiling"
    );
    assert!(
        !enforce || step_max < 5.0,
        "a step took {step_max:.3} ms, over the 5 ms ceiling"
    );
}

/// A board from KiCad's test data, or `None` (the test then says so and passes) when the
/// submodule isn't checked out.
fn corpus_board(path: &str) -> Option<Board> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew")
        .join(path);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return None;
    };
    Some(lf_pcb_io::read_board(&text).expect("the board reads"))
}

/// Drops every top-level item but those `keep` accepts, so a layer's mesh is theirs alone.
fn keep_only(board: &mut Board, keep: impl Fn(&Kiid, &BoardItem) -> bool) {
    let gone: Vec<Kiid> = board
        .children
        .iter()
        .filter_map(|c| match c {
            lf_board::BoardChild::Item(id) => Some(*id),
            lf_board::BoardChild::Raw(_) => None,
        })
        .filter(|id| !board.item(id).is_some_and(|item| keep(id, item)))
        .collect();
    board.remove_items(&gone);
}

fn uuid(s: &str) -> Kiid {
    Kiid::parse(s).expect("a UUID")
}

/// A layer's bounds in millimetres.
fn layer_bounds_mm(scene: &Scene, layer: PcbLayerId) -> [f64; 4] {
    let b = scene
        .mesh(RenderLayer::Board(layer))
        .and_then(|m| m.bounds())
        .unwrap_or_else(|| panic!("nothing drawn on {layer:?}"));
    b.map(|v| v / 1e6)
}

fn layer_area_mm2(scene: &Scene, layer: PcbLayerId) -> f64 {
    scene
        .mesh(RenderLayer::Board(layer))
        .map_or(0.0, |m| m.area() / 1e12)
}

fn assert_bounds(got: [f64; 4], want: [f64; 4], tol: f64) {
    assert!(
        got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tol),
        "bounds {got:?}, want {want:?}"
    );
}

/// `draw( PCB_TEXTBOX* )` on the kitchen-sink board's knockout box: its border is dashed, 0.15
/// mm with round ends round the 140,58 to 160,68 box, and knockout fills the box with the text
/// cut out of it.
#[test]
fn textbox_border_and_fill() {
    let Some(mut board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let id = uuid("80002e37-e2ba-4173-86e4-0c0475983032");
    keep_only(&mut board, |i, _| *i == id);
    let scene = Scene::build(&board);
    assert_bounds(
        layer_bounds_mm(&scene, PcbLayerId::F_CU),
        [139.925, 57.925, 160.075, 68.075],
        1e-4,
    );
    // The box is 200 mm² and the text is cut out of it: with no text the fill is whole.
    let with_text = layer_area_mm2(&scene, PcbLayerId::F_CU);
    let Some(BoardItem::TextBox(tb)) = board.item_mut(&id) else {
        panic!("the text box");
    };
    tb.text.text.clear();
    let without = layer_area_mm2(&Scene::build(&board), PcbLayerId::F_CU);
    // The fill, plus the border's dashes, whose inner half overlaps the fill. Dashes of 1.65
    // mm every 2.25 mm, each side afresh: nine on a 20 mm side (14.85 mm), five on a 10 mm side
    // (7.6 mm, the last cut to 1 mm), each with round ends.
    let dashes = 2.0 * (14.85 + 7.6) * 0.15;
    let border = dashes + 28.0 * std::f64::consts::PI * 0.075 * 0.075;
    assert!((without - (200.0 + border)).abs() < 0.05, "{without}");
    assert!(with_text < without - 1.0, "{with_text} vs {without}");
}

/// `draw( PCB_TABLE* )` on the kitchen-sink table: 3 columns of 16 mm and 7 rows of 3.5 mm
/// from 25,24.5, drawn on Dwgs.User. The outside border is 0.15 mm, drawn as lines without
/// round ends (`DrawLine`); column separators of 0.24 mm stay inside it.
#[test]
fn table_grid_lines() {
    let Some(mut board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let id = uuid("92ad191f-2e6f-469e-907b-17d31887e14d");
    keep_only(&mut board, |i, _| *i == id);
    let scene = Scene::build(&board);
    assert_bounds(
        layer_bounds_mm(&scene, PcbLayerId::DWGS_USER),
        [24.925, 24.425, 73.075, 49.075],
        1e-4,
    );
    // The header separator of 0.15 mm runs the table's width and the two column separators its
    // height, 0.24 mm wide but for the header row, where they take the border's 0.15 mm. Rows
    // have no separators. Without the cells' text, the lines alone.
    let Some(BoardItem::Table(table)) = board.item_mut(&id) else {
        panic!("the table");
    };
    for cell in &mut table.cells {
        cell.text_box.text.text.clear();
    }
    // The board's table strokes are dashed and dash-dot-dot; this is the lines whole.
    table.border_stroke.style = lf_board::stroke_params::LineStyle::Solid;
    table.separators_stroke.style = lf_board::stroke_params::LineStyle::Solid;
    let area = layer_area_mm2(&Scene::build(&board), PcbLayerId::DWGS_USER);
    let outside = 2.0 * 48.0 * 0.15 + 2.0 * 24.5 * 0.15;
    let header = 48.0 * 0.15;
    let columns = 2.0 * (3.5 * 0.15 + 21.0 * 0.24);
    assert!(
        (area - (outside + header + columns)).abs() < 0.01,
        "{area} vs {}",
        outside + header + columns
    );
}

/// A table's borders and separators are cut into dashes in their `STROKE_PARAMS` style, each
/// piece a `DrawLine` with square ends (`draw( const PCB_TABLE* )`): the kitchen-sink table
/// with a dashed border draws the dashes' area where it drew the whole lines.
#[test]
fn dashed_table_border_draws_dashes() {
    use lf_board::stroke_params::LineStyle;

    let Some(mut board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let id = uuid("92ad191f-2e6f-469e-907b-17d31887e14d");
    keep_only(&mut board, |i, _| *i == id);
    let plot = &board.design_settings.plot_params;
    let (dash_ratio, gap_ratio) = (plot.dashed_line_dash_ratio, plot.dashed_line_gap_ratio);
    let Some(BoardItem::Table(table)) = board.item_mut(&id) else {
        panic!("the table");
    };
    for cell in &mut table.cells {
        cell.text_box.text.text.clear();
    }
    // The separators are solid (the board's are dash-dot-dot), the border first solid, then
    // dashed.
    table.border_stroke.style = LineStyle::Solid;
    table.separators_stroke.style = LineStyle::Solid;
    let solid = layer_area_mm2(&Scene::build(&board), PcbLayerId::DWGS_USER);
    let Some(BoardItem::Table(table)) = board.item_mut(&id) else {
        panic!("the table");
    };
    let w = f64::from(table.border_stroke.width) / 1e6;
    table.border_stroke.style = LineStyle::Dash;
    let dashed = layer_area_mm2(&Scene::build(&board), PcbLayerId::DWGS_USER);
    // The pattern of a dash of (ratio - 1) widths and a gap of (ratio + 1), each line afresh,
    // the last dash cut to the line.
    let (dash, gap) = ((dash_ratio - 1.0) * w, (gap_ratio + 1.0) * w);
    let drawn = |len: f64| {
        let mut sum = 0.0;
        let mut at = 0.0;
        while at < len {
            sum += dash.min(len - at);
            at += dash + gap;
        }
        sum
    };
    // The border's lines (two of 48 mm, two of 24.5), the header separator (48 mm) and the
    // header row's two column separators (3.5 mm) take the border's stroke; the rest stays solid.
    let lines = 3.0 * drawn(48.0) + 2.0 * drawn(24.5) + 2.0 * drawn(3.5);
    let whole = 3.0 * 48.0 + 2.0 * 24.5 + 2.0 * 3.5;
    let want = solid - (whole - lines) * w;
    assert!(dashed < solid - 5.0, "{dashed} vs {solid}");
    assert!((dashed - want).abs() < 0.02, "{dashed} vs {want}");
}

/// `draw( PCB_POINT* )` on the point in the kitchen-sink board's first footprint, size 1 mm at
/// the footprint's 125.2,90.9 on F.Cu. It draws on `POINT_LAYER_FOR( F_Cu )`, not on F.Cu: an
/// X reaching half the size each way in the `LAYER_POINTS` colour, then a ring of a quarter of
/// the size in F.Cu's colour, both `m_outlineWidth` wide, which `RENDER_SETTINGS` sets to 1.
#[test]
fn point_marker_on_layer() {
    let Some(mut board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let fp_id = uuid("0b9cc5a8-6a75-47df-9617-9721c2785946");
    keep_only(&mut board, |i, _| *i == fp_id);
    let Some(BoardItem::Footprint(fp)) = board.item_mut(&fp_id) else {
        panic!("the footprint");
    };
    // Its pads, drawings and fields draw elsewhere or on F.Cu too; the point alone stays.
    fp.pads.clear();
    fp.drawings.clear();
    fp.fields.clear();
    fp.zones.clear();
    assert_eq!(fp.points.len(), 1);
    let point = fp.points[0];
    let scene = Scene::build(&board);
    assert!(scene.mesh(RenderLayer::Board(PcbLayerId::F_CU)).is_none());
    let bounds = |scene: &Scene, layer: RenderLayer| -> [f64; 4] {
        let b = scene.mesh(layer).and_then(|m| m.bounds());
        b.unwrap_or_else(|| panic!("nothing drawn on {layer:?}"))
            .map(|v| v / 1e6)
    };
    let cross = RenderLayer::Point(PcbLayerId::F_CU);
    let ring = RenderLayer::PointRing(PcbLayerId::F_CU);
    // Vertices are `f32` in nanometres, about 8 nm apart this far from the origin, so the
    // nanometre of width is below what the bounds can show.
    assert_bounds(bounds(&scene, cross), [124.7, 90.4, 125.7, 91.4], 1e-4);
    assert_bounds(bounds(&scene, ring), [124.95, 90.65, 125.45, 91.15], 1e-4);
    let theme = lf_render::ColorTheme::kicad_default();
    assert_eq!(theme.render_color(cross), theme.points);
    assert_eq!(
        theme.render_color(ring),
        theme.render_color(RenderLayer::Board(PcbLayerId::F_CU))
    );
    assert!(!cross.plotted() && !ring.plotted());

    // Moved to the origin, where `f32` resolves a fraction of a nanometre, the width shows in
    // the area: two diagonals of 1.414 mm and a ring of 0.25 mm radius, 1 nm wide.
    let Some(BoardItem::Footprint(fp)) = board.item_mut(&fp_id) else {
        panic!("the footprint");
    };
    fp.transform.translate = Vector2I::default();
    let Some(BoardItem::Point(p)) = board.item_mut(&point) else {
        panic!("the point");
    };
    p.lib_pos = Vector2I::default();
    let scene = Scene::build(&board);
    let area = |layer| scene.mesh(layer).map_or(0.0, |m| m.area() / 1e12);
    let width = 1e-6;
    let want_cross = 2.0 * std::f64::consts::SQRT_2 * width;
    let want_ring = 2.0 * std::f64::consts::PI * 0.25 * width;
    assert!(
        (area(cross) / want_cross - 1.0).abs() < 0.1,
        "{} vs {want_cross}",
        area(cross)
    );
    assert!(
        (area(ring) / want_ring - 1.0).abs() < 0.1,
        "{} vs {want_ring}",
        area(ring)
    );
}

/// The kitchen-sink map at an offset of 50,0 covers the F.Cu to B.Cu span. Its via at 120,102
/// has a 0.3 mm drill, whose group key `v1|d300000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0` the
/// profile freezes at shape 0: curated mark 0, the X of `drill_markers`. The via draws it on
/// `DRILL_SYMBOL_LAYER_FOR( Dwgs_User )` at 170,102, with a radius of half the map's 1.5 mm
/// size, its arms `DrawLine`s of the profile's 0.15 mm width, ending flush at their points.
#[test]
fn drill_map_marks_at_holes() {
    let Some(mut board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let map = uuid("b8c07edd-23fd-4bb5-b51d-dcd8f5d85461");
    let via = uuid("1960d56a-6a04-4e66-966f-9a4deaf28ebf");
    keep_only(&mut board, |i, _| *i == map || *i == via);
    let scene = Scene::build(&board);
    let layer = RenderLayer::DrillSymbol(PcbLayerId::DWGS_USER);
    let got = scene
        .mesh(layer)
        .and_then(|m| m.bounds())
        .expect("the via draws its mark")
        .map(|v| v / 1e6);
    // A diagonal arm's flush end reaches past its corner by half the width across the arm:
    // w / 2 / sqrt(2) in x and in y.
    let reach = 0.75 + 0.075 * std::f64::consts::FRAC_1_SQRT_2;
    assert_bounds(
        got,
        [170.0 - reach, 102.0 - reach, 170.0 + reach, 102.0 + reach],
        1e-4,
    );
    // Two arms of 2 * 0.75 * sqrt(2) mm, 0.15 mm wide; the area counts the square where they
    // cross twice.
    let arm = 2.0 * 0.75 * std::f64::consts::SQRT_2;
    let want = 2.0 * arm * 0.15;
    let area = scene.mesh(layer).map_or(0.0, |m| m.area() / 1e12);
    assert!((area - want).abs() < 0.01, "{area} vs {want}");
    assert!(layer.plotted());

    // The other map, offset 0 and covering every span, marks the hole itself.
    let mut all = corpus_board("api_kitchen_sink.kicad_pcb").expect("the board");
    let other = uuid("c9fd8f20-252d-4dd2-8479-e6a39ed756f9");
    keep_only(&mut all, |i, _| *i == other || *i == via);
    let got = Scene::build(&all)
        .mesh(layer)
        .and_then(|m| m.bounds())
        .expect("the via draws its mark")
        .map(|v| v / 1e6);
    assert_bounds(
        got,
        [120.0 - reach, 102.0 - reach, 120.0 + reach, 102.0 + reach],
        1e-4,
    );
}

/// `draw( PCB_TARGET* )` on issue7567's plus target: 5 mm at 96.52,144.78 on Edge.Cuts with a
/// 0.15 mm line. A plus has arms of half the size, drawn as lines without round ends, and a
/// circle of a third of the size.
#[test]
fn target_cross_and_circle() {
    let Some(mut board) = corpus_board("issue7567.kicad_pcb") else {
        return;
    };
    keep_only(&mut board, |_, item| matches!(item, BoardItem::Target(_)));
    let scene = Scene::build(&board);
    assert_bounds(
        layer_bounds_mm(&scene, PcbLayerId::EDGE_CUTS),
        [94.02, 142.28, 99.02, 147.28],
        1e-4,
    );
    // Two arms of 5 by 0.15 mm, overlapping in the middle, and a ring 0.15 mm wide about a
    // radius of 5/3 mm.
    let arms = 2.0 * 5.0 * 0.15;
    let ring = 2.0 * std::f64::consts::PI * (5.0 / 3.0) * 0.15;
    let area = layer_area_mm2(&scene, PcbLayerId::EDGE_CUTS);
    assert!((area - (arms + ring)).abs() < 0.01, "{area}");
}

/// `draw( PCB_DRILL_MAP* )` and the drill chart's `drawChartSymbols` and table on the
/// kitchen-sink board. The map at an offset of 50,0 outlines the board's Edge.Cuts outline
/// (35.65..258.75 by 29.4..170.7) moved 50 mm right, with the profile's 0.15 mm symbol width.
/// The chart is a table of two 16 mm columns from 25,55 whose rows add to 11.69207 mm, with a
/// 0.15 mm border; its symbol column marks rows 1, 2 and 3 with an X, an O and a plus.
#[test]
fn drill_map_and_chart_draw() {
    let Some(board) = corpus_board("api_kitchen_sink.kicad_pcb") else {
        return;
    };
    let map = uuid("b8c07edd-23fd-4bb5-b51d-dcd8f5d85461");
    let mut maps = board.clone();
    keep_only(&mut maps, |i, item| {
        *i == map || matches!(item, BoardItem::Shape(s) if s.layer == PcbLayerId::EDGE_CUTS)
    });
    let scene = Scene::build(&maps);
    // The round ends at the corners are cut into straight pieces at the board's maximum error,
    // 0.005 mm, which a slanted corner's extreme point needn't fall on.
    assert_bounds(
        layer_bounds_mm(&scene, PcbLayerId::DWGS_USER),
        [85.575, 29.325, 308.825, 170.775],
        0.005,
    );

    let chart = uuid("5383ee38-a9d4-45be-94ed-27ce389fc0fc");
    let mut charts = board.clone();
    keep_only(&mut charts, |i, _| *i == chart);
    let scene = Scene::build(&charts);
    assert_bounds(
        layer_bounds_mm(&scene, PcbLayerId::DWGS_USER),
        [24.925, 54.925, 57.075, 66.76707],
        1e-4,
    );
    // The symbols: row 1 is 2.125 mm tall, so its X has a radius of a third of that; rows 2
    // and 3 are taller and take half the profile's 1.5 mm size. Each is drawn 0.15 mm wide.
    let with_symbols = layer_area_mm2(&scene, PcbLayerId::DWGS_USER);
    let Some(BoardItem::DrillChart(c)) = charts.item_mut(&chart) else {
        panic!("the chart");
    };
    c.row_shapes.clear();
    let without = layer_area_mm2(&Scene::build(&charts), PcbLayerId::DWGS_USER);
    let r1 = 2.125 / 3.0;
    let x = 2.0 * (2.0 * r1 * std::f64::consts::SQRT_2) * 0.15;
    let o = 2.0 * std::f64::consts::PI * 0.75 * 0.15;
    let plus = 2.0 * 1.5 * 0.15;
    let symbols = with_symbols - without;
    assert!(
        (symbols - (x + o + plus)).abs() < 0.02,
        "{symbols} vs {}",
        x + o + plus
    );
}

/// Whether `LEADFRAME_PERF` asks for the time ceilings to be enforced. Debug builds are far
/// slower than the ceilings assume, so they only print.
fn perf_enforced() -> bool {
    let set = std::env::var("LEADFRAME_PERF").is_ok_and(|v| !v.is_empty() && v != "0");
    if set && cfg!(debug_assertions) {
        println!("LEADFRAME_PERF is set, but this is a debug build: not enforcing the ceilings");
        return false;
    }
    set
}

/// A reference image's pixels reach the frame: a PNG, left half red and right half blue,
/// drawn on Dwgs.User across the middle of the frame.
#[test]
fn reference_image_pixels_reach_the_frame() {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    let img = image::RgbaImage::from_fn(8, 8, |x, _| {
        if x < 4 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    // 8 pixels at 300 PPI is 0.677 mm; scaled to about 10 mm across.
    let image = lf_board::ReferenceImage {
        layer: PcbLayerId::DWGS_USER,
        scale: 15.0,
        data: png.into_inner(),
        ..lf_board::ReferenceImage::default()
    };
    board
        .add_item(
            Kiid::from_bytes([1; 16]),
            BoardItem::ReferenceImage(Box::new(image)),
        )
        .unwrap();
    let scene = Scene::build(&board);
    assert_eq!(scene.images().len(), 1);

    let Some(mut renderer) = renderer("image frame") else {
        return;
    };
    // `BOARD_OPACITY_DEFAULTS` draws images at 60%; at full opacity the pixels are exact.
    renderer.theme.opacity.images = 1.0;
    let camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: mm_to_iu(0.25).into(),
        mirrored: false,
    };
    for _ in 0..2 {
        renderer
            .draw(
                &scene,
                &camera,
                &LayerMask::all(),
                &Default::default(),
                &Default::default(),
            )
            .expect("a frame");
        let pixels = renderer.read_pixels().expect("the frame's pixels");
        let at = |x: usize, y: usize| &pixels[4 * (y * 64 + x)..4 * (y * 64 + x) + 3];
        // The image spans about 40 pixels around the middle.
        assert_eq!(at(24, 32), &[255, 0, 0], "left half");
        assert_eq!(at(40, 32), &[0, 0, 255], "right half");
        let bg = renderer.theme.background;
        let bg = [bg.r, bg.g, bg.b].map(|v| (v * 255.0).round() as u8);
        assert_eq!(at(2, 2), &bg, "outside the image");
    }
    // Hiding Dwgs.User hides the image.
    let mut mask = LayerMask::all();
    mask.layers = lf_board::LayerSet::new();
    renderer
        .draw(
            &scene,
            &camera,
            &mask,
            &Default::default(),
            &Default::default(),
        )
        .expect("a frame");
    let pixels = renderer.read_pixels().expect("the frame's pixels");
    assert_ne!(
        &pixels[4 * (32 * 64 + 24)..4 * (32 * 64 + 24) + 3],
        &[255, 0, 0]
    );
}

/// The corpus boards, tier 1 from `corpus/manifest.toml` and tier 2 from what `cargo xtask
/// corpus` built on this machine, as paths from the workspace root.
fn corpus_paths(root: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    for manifest in ["corpus/manifest.toml", "target/corpus/tier2.toml"] {
        let Ok(text) = std::fs::read_to_string(root.join(manifest)) else {
            continue;
        };
        paths.extend(text.lines().filter_map(|line| {
            line.trim()
                .strip_prefix("path = ")
                .map(|p| p.trim_matches('"').to_string())
        }));
    }
    paths
}

/// For each corpus board, each item type it holds draws at least one mesh owned by an item of
/// that type (exit criterion 1). Barcodes draw their labelled stand-in, which the query core
/// marks approximate. Groups and generators, which KiCad draws only when selected, are checked
/// selected: their boxes change the picture. Constraints hold no geometry and KiCad's view never
/// holds one (`PCB_DRAW_PANEL_GAL::DisplayBoard` skips them), so there is nothing to draw.
/// Only where `LEADFRAME_REQUIRE_RENDER` is set (CI's `test` job, once); a plain `cargo test`
/// skips it. To run it: `LEADFRAME_REQUIRE_RENDER=1 cargo test -j 8 -p lf-render --test render
/// every_item_type_draws`.
#[test]
fn every_item_type_draws() {
    use std::collections::{BTreeMap, BTreeSet};

    // It builds every corpus board's scene, which takes minutes: like the corpus tests, it runs
    // where the render job asks for the renderer (`LEADFRAME_REQUIRE_RENDER`), once, and not
    // in a plain `cargo test`.
    if !std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0") {
        println!("skipping: LEADFRAME_REQUIRE_RENDER isn't set, as it is in the render job");
        return;
    }

    use lf_board::{ItemId, KicadT};
    use lf_render::offscreen::{self, Options, View};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut failures = Vec::new();
    let mut kinds_seen = BTreeSet::new();
    let mut boards = 0;
    // Whether a renderer could be made, for the selected checks: `None` until asked.
    let mut gpu: Option<bool> = None;
    for path in corpus_paths(&root) {
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
            continue;
        };
        boards += 1;
        let board = lf_pcb_io::read_board(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
        let scene = Scene::build(&board);
        let drawn = scene.drawn_items();
        // Each footprint child's footprint.
        let mut fps: BTreeMap<ItemId, ItemId> = BTreeMap::new();
        for (id, item) in board.items() {
            if let BoardItem::Footprint(fp) = item {
                for child in fp.fields.iter().chain(&fp.drawings) {
                    fps.insert(*child, *id);
                }
            }
        }
        let mut held: BTreeMap<KicadT, Vec<ItemId>> = BTreeMap::new();
        for (id, item) in board.items() {
            if shown(&board, &fps, id, item) {
                held.entry(item.type_()).or_default().push(*id);
            }
        }
        for (kind, ids) in &held {
            kinds_seen.insert(*kind);
            match kind {
                KicadT::PcbConstraintT => {}
                KicadT::PcbGroupT | KicadT::PcbGeneratorT => {
                    let selected: BTreeSet<ItemId> = ids.iter().copied().collect();
                    if selected_changes_picture(&board, &selected, &mut gpu) == Some(false) {
                        failures.push(format!(
                            "{path}: {kind:?} ({} held) draws nothing selected",
                            ids.len()
                        ));
                    }
                }
                _ => {
                    if !ids.iter().any(|id| drawn.contains(id)) {
                        failures.push(format!(
                            "{path}: {kind:?} ({} held) draws nothing",
                            ids.len()
                        ));
                    }
                    if *kind == KicadT::PcbBarcodeT
                        && !ids.iter().all(|id| lf_inspect::is_approximate(&board, id))
                    {
                        failures.push(format!("{path}: a barcode isn't drawn as a stand-in"));
                    }
                }
            }
        }
    }
    if boards == 0 {
        println!("skipping: no corpus board is checked out");
        return;
    }
    assert!(
        failures.is_empty(),
        "{} item type(s) draw nothing:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // The corpus holds every type but the dimension kinds the demos lack; make sure the walk saw
    // the ones the selected and stand-in checks are for.
    for kind in [
        KicadT::PcbGroupT,
        KicadT::PcbGeneratorT,
        KicadT::PcbBarcodeT,
        KicadT::PcbFootprintT,
        KicadT::PcbPadT,
    ] {
        assert!(kinds_seen.contains(&kind), "no corpus board holds {kind:?}");
    }

    /// Whether KiCad's view draws the item at all: a hidden field, or a text that shows as
    /// blank (white space, or a variable that resolves to nothing), draws nothing.
    fn shown(board: &Board, fps: &BTreeMap<ItemId, ItemId>, id: &ItemId, item: &BoardItem) -> bool {
        let text = match item {
            BoardItem::Text(t) => &t.text,
            BoardItem::Field(f) => &f.text.text,
            _ => return true,
        };
        let layer = match item {
            BoardItem::Text(t) => t.layer,
            BoardItem::Field(f) => f.text.layer,
            _ => unreachable!(),
        };
        let fp = fps.get(id).and_then(|fp| match board.item(fp) {
            Some(BoardItem::Footprint(fp)) => Some(&**fp),
            _ => None,
        });
        let env = lf_board::text_vars::TextEnv {
            board,
            variables: &BTreeMap::new(),
        };
        text.visible
            && !lf_board::text_vars::shown_text(&env, &text.text, layer, fp)
                .trim()
                .is_empty()
    }

    /// Whether drawing `selected` changes a small picture of the board, or `None` without a GPU
    /// adapter (when `LEADFRAME_REQUIRE_RENDER` isn't set).
    fn selected_changes_picture(
        board: &Board,
        selected: &BTreeSet<ItemId>,
        gpu: &mut Option<bool>,
    ) -> Option<bool> {
        if *gpu == Some(false) {
            return None;
        }
        // The offscreen module's renderer is a second device. Made or used while a frame test
        // draws on the shared one, it crashed the Vulkan loader on CI (SIGSEGV): a new
        // instance's `vkEnumeratePhysicalDevices` unloads drivers while the other thread's
        // `vkSetDebugUtilsObjectNameEXT` walks the loader's lists. Holding the shared one's
        // turn keeps every draw in this binary to one thread at a time.
        let _turn = renderer("selected checks");
        // Fitted to the selection: a group may lie off the board.
        let view = View {
            focus: selected.iter().copied().collect(),
            ..View::default()
        };
        let plain = Options::default();
        let picked = Options {
            emphasis: lf_render::Emphasis {
                selected: selected.clone(),
                ..Default::default()
            },
            ..Options::default()
        };
        let layers = LayerMask::enabled(board);
        let before = match offscreen::render(board, &view, &layers, 256, &plain) {
            Ok(image) => image,
            Err(offscreen::OffscreenError::NoAdapter(why)) => {
                let required = std::env::var("LEADFRAME_REQUIRE_RENDER")
                    .is_ok_and(|v| !v.is_empty() && v != "0");
                assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
                println!("skipping the selected checks: {why}");
                *gpu = Some(false);
                return None;
            }
            Err(e) => panic!("{e}"),
        };
        *gpu = Some(true);
        let after = offscreen::render(board, &view, &layers, 256, &picked).expect("a picture");
        Some(before.pixels != after.pixels)
    }
}

/// The shared renderer at `size`, put back to 64 pixels when dropped, so the frame tests that
/// follow find it as they expect.
struct Sized(MutexGuard<'static, Renderer>);

impl Sized {
    fn new(mut renderer: MutexGuard<'static, Renderer>, size: u32) -> Sized {
        renderer.resize((size, size));
        Sized(renderer)
    }

    /// Draws `scene` and reads the frame back.
    fn frame(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        opts: &lf_render::ViewOptions,
        emphasis: &lf_render::Emphasis,
    ) -> Vec<u8> {
        self.0
            .draw(scene, camera, &LayerMask::all(), opts, emphasis)
            .expect("a frame");
        self.0.read_pixels().expect("the frame's pixels")
    }
}

impl Drop for Sized {
    fn drop(&mut self) {
        self.0.resize((64, 64));
        self.0.set_buffer_limit(None);
    }
}

/// How many pixels two frames differ in.
fn pixels_differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count()
}

/// pic_programmer, its footprint with the most pads, and a camera on it and where a move by
/// (2 mm, 1 mm) takes it, with the scene's names laid out for that view.
fn previewed_board(size: u32) -> Option<(Board, Scene, lf_board::ItemId, Vector2I, Camera)> {
    previewed_board_with(size, false)
}

/// [`previewed_board`], with a drill map on Dwgs.User added when `drill_map` is set, so the
/// footprint's plated holes draw marks.
fn previewed_board_with(
    size: u32,
    drill_map: bool,
) -> Option<(Board, Scene, lf_board::ItemId, Vector2I, Camera)> {
    let mut board = corpus_board("pns_regressions/boards/pic_programmer.kicad_pcb")?;
    if drill_map {
        board
            .add_item(
                Kiid::from_bytes([0xd7; 16]),
                BoardItem::DrillMap(Box::new(lf_board::DrillMap {
                    layer: PcbLayerId::DWGS_USER,
                    ..lf_board::DrillMap::default()
                })),
            )
            .expect("the map is new");
    }
    let mut scene = Scene::build(&board);
    let id = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((fp.pads.len(), *id)),
            _ => None,
        })
        .max()
        .map(|(_, id)| id)
        .expect("the board has footprints");
    let offset = Vector2I::new(mm_to_iu(2.0), mm_to_iu(1.0));
    let [x0, y0, x1, y1] = scene.items_bounds(&[id]).expect("the footprint draws");
    let (dx, dy) = (f64::from(offset.x), f64::from(offset.y));
    let grow = f64::from(mm_to_iu(1.0));
    let bounds = [x0 - grow, y0 - grow, x1 + dx + grow, y1 + dy + grow];
    let view = (f64::from(size), f64::from(size));
    let camera = Camera::fit(bounds, view);
    scene.lay_out_now(&board, camera.viewport(view), camera.view_scale());
    Some((board, scene, id, offset, camera))
}

/// A preview of a footprint moved by (2 mm, 1 mm) draws the pixels the committed move does:
/// `Board::move_items` and `Scene::update_items` of the same move, with the footprint plain and
/// selected, its names and pad numbers in view.
fn preview_matches_commit_from(from_back: bool) {
    preview_matches_commit_with(from_back, false);
}

/// [`preview_matches_commit_from`], on the board with a drill map when `drill_map` is set.
fn preview_matches_commit_with(from_back: bool, drill_map: bool) {
    const SIZE: u32 = 192;
    let Some((mut board, mut scene, id, offset, camera)) = previewed_board_with(SIZE, drill_map)
    else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let opts = lf_render::ViewOptions {
        from_back,
        ..Default::default()
    };
    let plain = lf_render::Emphasis::default();
    let selected = lf_render::Emphasis {
        selected: [id].into(),
        ..Default::default()
    };
    // The names the view shows take in the footprint's pads.
    assert!(
        scene.mesh_layers().any(|l| l.is_netname()),
        "the view shows names"
    );
    scene.set_preview(&board, &[id], offset);
    let preview = scene.preview().expect("a preview");
    assert!(!preview.hidden().is_empty());
    assert!(preview.layers().keys().any(|l| l.is_netname()));
    assert_eq!(
        preview
            .layers()
            .keys()
            .any(|l| matches!(l, RenderLayer::DrillSymbol(_))),
        drill_map,
        "the holes draw marks"
    );
    let previewed: Vec<Vec<u8>> = [&plain, &selected]
        .map(|e| r.frame(&scene, &camera, &opts, e))
        .into();

    // A commit ends the preview first: a preview set over the board takes its copies from it.
    scene.clear_preview();
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    for (k, e) in [&plain, &selected].into_iter().enumerate() {
        let frame = r.frame(&scene, &camera, &opts, e);
        assert_eq!(
            pixels_differing(&previewed[k], &frame),
            0,
            "emphasis {k}, committed"
        );
    }
}

#[test]
fn preview_matches_commit() {
    preview_matches_commit_from(false);
}

#[test]
fn preview_on_back_view() {
    preview_matches_commit_from(true);
}

/// A footprint's holes draw their drill-map marks moved in the preview, as the committed move
/// draws them.
#[test]
fn preview_matches_commit_with_a_drill_map() {
    preview_matches_commit_with(false, true);
}

/// Clearing a preview puts the picture back as it was before it, plain and selected.
#[test]
fn clear_preview_restores_the_picture() {
    const SIZE: u32 = 192;
    let Some((board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let opts = lf_render::ViewOptions::default();
    for emphasis in [
        lf_render::Emphasis::default(),
        lf_render::Emphasis {
            selected: [id].into(),
            ..Default::default()
        },
    ] {
        let before = r.frame(&scene, &camera, &opts, &emphasis);
        scene.set_preview(&board, &[id], offset);
        let during = r.frame(&scene, &camera, &opts, &emphasis);
        assert_ne!(pixels_differing(&before, &during), 0, "the preview shows");
        scene.clear_preview();
        let after = r.frame(&scene, &camera, &opts, &emphasis);
        assert_eq!(pixels_differing(&before, &after), 0);
    }
}

/// A drag uploads no layer mesh whole: ten previews of a footprint on VCU118, each at a new
/// offset, upload only the copies' meshes and blank the footprint's triangles in place.
#[test]
fn preview_uploads_no_layer_mesh() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut scene = Scene::build(&board);
    let id = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((fp.pads.len(), *id)),
            _ => None,
        })
        .max()
        .map(|(_, id)| id)
        .expect("the board has footprints");
    let Some(mut r) = renderer("VCU118 preview frames") else {
        return;
    };
    let bounds = scene.items_bounds(&[id]).expect("the footprint draws");
    let camera = Camera::fit(bounds, (64.0, 64.0));
    scene.lay_out_now(&board, camera.viewport((64.0, 64.0)), camera.view_scale());
    let (opts, emphasis) = (Default::default(), Default::default());
    r.draw(&scene, &camera, &LayerMask::all(), &opts, &emphasis)
        .expect("a frame");
    let mark = r.uploads_since(0) as u64;
    assert!(mark > 0, "the first frame uploads the layers");
    for k in 1..=10 {
        let offset = Vector2I::new(mm_to_iu(0.5) * k, mm_to_iu(0.25) * k);
        scene.set_preview(&board, &[id], offset);
        assert!(!scene.preview().expect("a preview").hidden().is_empty());
        r.draw(&scene, &camera, &LayerMask::all(), &opts, &emphasis)
            .expect("a frame");
    }
    scene.clear_preview();
    r.draw(&scene, &camera, &LayerMask::all(), &opts, &emphasis)
        .expect("a frame");
    assert_eq!(r.uploads_since(mark), 0);
}

/// Names laid out again mid-drag, for a view zoomed in past their band, are hidden and drawn
/// for the preview as the committed move draws them.
#[test]
fn preview_follows_a_name_relayout() {
    const SIZE: u32 = 192;
    let Some((mut board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let (opts, emphasis) = (Default::default(), Default::default());
    scene.set_preview(&board, &[id], offset);
    r.frame(&scene, &camera, &opts, &emphasis);
    let hidden = scene.preview().expect("a preview").hidden().to_vec();
    let zoomed = Camera {
        iu_per_px: camera.iu_per_px / 2.0,
        ..camera
    };
    let view = (f64::from(SIZE), f64::from(SIZE));
    assert!(scene.lay_out_now(&board, zoomed.viewport(view), zoomed.view_scale()));
    assert_ne!(scene.preview().expect("a preview").hidden(), &hidden[..]);
    let previewed = r.frame(&scene, &zoomed, &opts, &emphasis);
    scene.clear_preview();
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let committed = r.frame(&scene, &zoomed, &opts, &emphasis);
    assert_eq!(pixels_differing(&previewed, &committed), 0);
}

/// Times drag frames on the largest board, for its footprint with the most pads and for one of
/// median pad count: `Board::moved_copies` alone, the first `Scene::set_preview` (which draws
/// the copies), later ones at new offsets (which only shift them), the frame drawn and read back
/// after each, the footprint selected, against a frame with nothing changed, and settling the
/// preview where it is. Run it in release with `--ignored`. With `LEADFRAME_PERF` set it fails
/// when a shifting `set_preview` of the largest footprint takes 1 ms or more at the median.
#[test]
#[ignore = "a timing run on a 48 MB board; run in release with --ignored"]
fn vcu118_preview_frame_time() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut scene = Scene::build(&board);
    let mut footprints: Vec<(usize, lf_board::ItemId)> = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((fp.pads.len(), *id)),
            _ => None,
        })
        .collect();
    footprints.sort();
    let picks = [
        footprints[footprints.len() - 1],
        footprints[footprints.len() / 2],
    ];
    let Some(mut r) = renderer("VCU118 preview frames") else {
        return;
    };
    let size = (64.0, 64.0);
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    let mut largest_shift = None;
    for (pads, id) in picks {
        let bounds = scene.items_bounds(&[id]).expect("the footprint draws");
        let camera = Camera::fit(bounds, size);
        scene.lay_out_now(&board, camera.viewport(size), camera.view_scale());
        let opts = Default::default();
        let emphasis = lf_render::Emphasis {
            selected: [id].into(),
            ..Default::default()
        };
        // Gives how long `Renderer::draw` took on the CPU, before the read back.
        let mut frame = |scene: &Scene| {
            let start = Instant::now();
            r.draw(scene, &camera, &LayerMask::all(), &opts, &emphasis)
                .expect("a frame");
            let drawn = ms(start);
            r.read_pixels().expect("the frame's pixels");
            drawn
        };
        frame(&scene);
        let offset = |k: i32| Vector2I::new(mm_to_iu(0.1) * k, mm_to_iu(0.05) * k);
        let start = Instant::now();
        let _ = board.moved_copies(&[id], offset(1)).expect("the move fits");
        let copies = ms(start);
        let start = Instant::now();
        scene.set_preview(&board, &[id], offset(1));
        let first = ms(start);
        frame(&scene);
        let first_frame = ms(start);
        let draws = scene.preview_draws();
        let (mut plain, mut shifts, mut frames) = (Vec::new(), Vec::new(), Vec::new());
        let (mut plain_draw, mut shift_draw) = (Vec::new(), Vec::new());
        for k in 2..=22 {
            let start = Instant::now();
            plain_draw.push(frame(&scene));
            plain.push(ms(start));
            let start = Instant::now();
            scene.set_preview(&board, &[id], offset(k));
            shifts.push(ms(start));
            shift_draw.push(frame(&scene));
            frames.push(ms(start));
        }
        assert_eq!(scene.preview_draws(), draws, "a shift draws nothing");
        let start = Instant::now();
        assert!(scene.settle_preview(&board));
        let settle = ms(start);
        scene.clear_preview();
        let shift = median(&mut shifts);
        println!(
            "drag of a {pads}-pad footprint on VCU118: moved_copies {copies:.3} ms, first \
             set_preview {first:.3} ms ({first_frame:.3} ms with its frame), then (medians) \
             set_preview {shift:.3} ms, with its frame {:.3} ms, a frame with nothing changed \
             {:.3} ms; Renderer::draw on the CPU {:.3} ms after a shift, {:.3} ms with nothing \
             changed; settling {settle:.3} ms",
            median(&mut frames),
            median(&mut plain),
            median(&mut shift_draw),
            median(&mut plain_draw)
        );
        largest_shift.get_or_insert(shift);
    }
    let shift = largest_shift.expect("the largest footprint was timed");
    assert!(
        !perf_enforced() || shift < 1.0,
        "a shifting set_preview took {shift:.3} ms, over the 1 ms ceiling"
    );
}

/// A second preview of the same items at a new offset draws nothing (the copies shift on the
/// GPU) and keeps a step pending; once the drag has rested, a step draws them where they are,
/// and the frame is the committed move's.
#[test]
fn a_shifted_preview_settles_to_the_commit() {
    const SIZE: u32 = 192;
    let Some((mut board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let (opts, emphasis) = (Default::default(), Default::default());
    let budget = std::time::Duration::from_millis(4);
    let before = r.frame(&scene, &camera, &opts, &emphasis);
    scene.set_preview(&board, &[id], Vector2I::new(mm_to_iu(0.5), 0));
    r.frame(&scene, &camera, &opts, &emphasis);
    let draws = scene.preview_draws();
    scene.set_preview(&board, &[id], offset);
    assert_eq!(scene.preview_draws(), draws, "a shift draws nothing");
    let preview = scene.preview().expect("a preview");
    assert_eq!(
        preview.shift(),
        Vector2I::new(offset.x - mm_to_iu(0.5), offset.y)
    );
    let shifted = r.frame(&scene, &camera, &opts, &emphasis);
    assert_ne!(pixels_differing(&before, &shifted), 0, "the preview shows");
    assert_eq!(scene.step(&board, budget), lf_render::StepResult::Working);
    std::thread::sleep(std::time::Duration::from_secs_f64(
        lf_render::PREVIEW_SETTLE_MS * 1.2 / 1e3,
    ));
    assert_eq!(scene.step(&board, budget), lf_render::StepResult::Swapped);
    assert_eq!(scene.preview_draws(), draws + 1);
    assert_eq!(
        scene.preview().expect("a preview").shift(),
        Vector2I::default()
    );
    assert_eq!(scene.step(&board, budget), lf_render::StepResult::Idle);
    let settled = r.frame(&scene, &camera, &opts, &emphasis);
    // The shifted copies were already where the settled ones are, but for rounding at edges.
    let off = differences_on_edges(&shifted, &settled, SIZE).expect("differences at edges");
    assert!(
        off * 1000 <= (SIZE * SIZE) as usize,
        "{off} pixels off once settled"
    );
    scene.clear_preview();
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let committed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(pixels_differing(&settled, &committed), 0);
}

/// A remote edit to a dragged footprint mid-drag shows in the preview: the frame is the
/// committed move of the edited footprint.
#[test]
fn preview_follows_an_edit_to_its_item() {
    const SIZE: u32 = 192;
    let Some((mut board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let (opts, emphasis) = (Default::default(), Default::default());
    scene.set_preview(&board, &[id], offset);
    r.frame(&scene, &camera, &opts, &emphasis);
    // Another client moves the footprint half a millimetre.
    let edit = Vector2I::new(mm_to_iu(0.5), 0);
    board.move_items(&[id], edit).expect("the edit fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let previewed = r.frame(&scene, &camera, &opts, &emphasis);
    scene.clear_preview();
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let committed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(pixels_differing(&previewed, &committed), 0);
}

/// A dragged footprint deleted mid-drag ends the preview, leaving no ghost of it.
#[test]
fn deleting_a_previewed_item_ends_the_preview() {
    const SIZE: u32 = 192;
    let Some((mut board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
        return;
    };
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let (opts, emphasis) = (Default::default(), Default::default());
    scene.set_preview(&board, &[id], offset);
    r.frame(&scene, &camera, &opts, &emphasis);
    board.remove_items(&[id]);
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    assert!(scene.preview().is_none(), "the preview ended");
    let after = r.frame(&scene, &camera, &opts, &emphasis);
    let fresh = Scene::build(&board);
    let mut fresh = fresh;
    let view = (f64::from(SIZE), f64::from(SIZE));
    fresh.lay_out_now(&board, camera.viewport(view), camera.view_scale());
    let rebuilt = r.frame(&fresh, &camera, &opts, &emphasis);
    assert_eq!(pixels_differing(&after, &rebuilt), 0);
}

/// A board-level zone with a fill: the one with the most corners.
fn filled_zone(board: &Board) -> Option<lf_board::ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            lf_board::BoardChild::Item(id) => Some(*id),
            lf_board::BoardChild::Raw(_) => None,
        })
        .filter_map(|id| match board.item(&id) {
            Some(BoardItem::Zone(z)) if !z.is_rule_area && !z.filled.is_empty() => {
                Some((z.num_corners(), id))
            }
            _ => None,
        })
        .max()
        .map(|(_, id)| id)
}

/// Previews a move of what `pick` picks on pic_programmer, with renderer buffers capped at
/// `limit` bytes, and checks that nothing is uploaded whole while the preview lasts or as it
/// ends, that clearing it restores the picture, and that the preview frame is the committed
/// move's.
fn previews_in_place(
    pick: fn(&Board) -> Option<lf_board::ItemId>,
    opts: lf_render::ViewOptions,
    limit: Option<u64>,
) {
    const SIZE: u32 = 192;
    let Some(mut board) = corpus_board("pns_regressions/boards/pic_programmer.kicad_pcb") else {
        return;
    };
    let id = pick(&board).expect("the board has one");
    let mut scene = Scene::build(&board);
    let offset = Vector2I::new(mm_to_iu(2.0), mm_to_iu(1.0));
    let [x0, y0, x1, y1] = scene.items_bounds(&[id]).expect("it draws");
    let grow = f64::from(mm_to_iu(1.0));
    let bounds = [
        x0 - grow,
        y0 - grow,
        x1 + f64::from(offset.x) + grow,
        y1 + f64::from(offset.y) + grow,
    ];
    let view = (f64::from(SIZE), f64::from(SIZE));
    let camera = Camera::fit(bounds, view);
    scene.lay_out_now(&board, camera.viewport(view), camera.view_scale());
    let Some(renderer) = renderer("preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    r.0.set_buffer_limit(limit);
    let emphasis = Default::default();
    let before = r.frame(&scene, &camera, &opts, &emphasis);
    let mark = r.0.uploads_since(0) as u64;
    scene.set_preview(&board, &[id], offset);
    assert!(!scene.preview().expect("a preview").hidden().is_empty());
    let previewed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(r.0.uploads_since(mark), 0, "uploads while previewed");
    assert_ne!(
        pixels_differing(&before, &previewed),
        0,
        "the preview shows"
    );
    scene.clear_preview();
    let after = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(r.0.uploads_since(mark), 0, "uploads as the preview ended");
    assert_eq!(pixels_differing(&before, &after), 0, "restored");
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let committed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(pixels_differing(&previewed, &committed), 0, "the commit");
}

/// The footprint with the most pads.
fn most_pads(board: &Board) -> Option<lf_board::ItemId> {
    board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((fp.pads.len(), *id)),
            _ => None,
        })
        .max()
        .map(|(_, id)| id)
}

/// Meshes cut into chunks (buffers capped at 4 KiB) have a preview's runs written into the
/// chunks they span, from the front and from the back.
#[test]
fn a_chunked_mesh_previews_in_place() {
    for from_back in [false, true] {
        let opts = lf_render::ViewOptions {
            from_back,
            ..Default::default()
        };
        previews_in_place(most_pads, opts, Some(4096));
    }
}

/// A dragged zone's fill, and in the outline display mode its fill outlines, are blanked in
/// place, in one buffer or cut into chunks.
#[test]
fn a_zone_outline_previews_in_place() {
    for (zones, limit) in [
        (lf_render::ZoneDisplay::Filled, None),
        (lf_render::ZoneDisplay::Outline, None),
        (lf_render::ZoneDisplay::Outline, Some(4096)),
    ] {
        let opts = lf_render::ViewOptions {
            zone_display: zones,
            ..Default::default()
        };
        previews_in_place(filled_zone, opts, limit);
    }
}

/// Whether each pixel where `a` and `b` differ is within a pixel of an edge of `b`: a pixel
/// with a neighbour of another colour.
fn differences_on_edges(a: &[u8], b: &[u8], size: u32) -> Result<usize, (u32, u32)> {
    let size = size as i64;
    let px = |f: &[u8], x: i64, y: i64| -> [u8; 4] {
        let k = 4 * (y * size + x) as usize;
        [f[k], f[k + 1], f[k + 2], f[k + 3]]
    };
    let edge = |x: i64, y: i64| {
        let c = px(b, x, y);
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (nx, ny) = (x + dx, y + dy);
                (0..size).contains(&nx) && (0..size).contains(&ny) && px(b, nx, ny) != c
            })
        })
    };
    let mut n = 0;
    for y in 0..size {
        for x in 0..size {
            if px(a, x, y) == px(b, x, y) {
                continue;
            }
            n += 1;
            let near = (-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let (nx, ny) = (x + dx, y + dy);
                    (0..size).contains(&nx) && (0..size).contains(&ny) && edge(nx, ny)
                })
            });
            if !near {
                return Err((x as u32, y as u32));
            }
        }
    }
    Ok(n)
}

/// A shifted preview draws where the settled one does, but for rounding at edges: every part
/// of it shifts, names and drill marks included, plain, from the back and selected.
#[test]
fn a_shifted_preview_differs_from_the_settled_one_only_at_edges() {
    const SIZE: u32 = 192;
    for (from_back, selected) in [(false, false), (true, false), (false, true)] {
        let Some((board, mut scene, id, offset, camera)) = previewed_board(SIZE) else {
            return;
        };
        let Some(renderer) = renderer("preview frames") else {
            return;
        };
        let mut r = Sized::new(renderer, SIZE);
        let opts = lf_render::ViewOptions {
            from_back,
            ..Default::default()
        };
        let emphasis = lf_render::Emphasis {
            selected: if selected {
                [id].into()
            } else {
                Default::default()
            },
            ..Default::default()
        };
        scene.set_preview(&board, &[id], Vector2I::new(mm_to_iu(0.5), mm_to_iu(-0.25)));
        r.frame(&scene, &camera, &opts, &emphasis);
        scene.set_preview(&board, &[id], offset);
        let shifted = r.frame(&scene, &camera, &opts, &emphasis);
        assert!(scene.settle_preview(&board));
        let settled = r.frame(&scene, &camera, &opts, &emphasis);
        // Measured: no pixel differs here. Rounding may move an edge pixel now and then, but
        // a part left unshifted (names, say) moves hundreds.
        match differences_on_edges(&shifted, &settled, SIZE) {
            Ok(n) => assert!(
                n * 1000 <= (SIZE * SIZE) as usize,
                "back {from_back}, selected {selected}: {n} pixels differ"
            ),
            Err(at) => panic!("back {from_back}, selected {selected}: off at {at:?}"),
        }
    }
}

/// A dragged reference image draws moved, as the committed move draws it.
#[test]
fn a_previewed_image_matches_the_commit() {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    let img = image::RgbaImage::from_fn(8, 8, |x, _| {
        if x < 4 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let image = lf_board::ReferenceImage {
        layer: PcbLayerId::DWGS_USER,
        scale: 15.0,
        data: png.into_inner(),
        ..lf_board::ReferenceImage::default()
    };
    let id = Kiid::from_bytes([1; 16]);
    board
        .add_item(id, BoardItem::ReferenceImage(Box::new(image)))
        .unwrap();
    let mut scene = Scene::build(&board);
    let Some(renderer) = renderer("image preview frames") else {
        return;
    };
    let mut r = Sized::new(renderer, 64);
    r.0.theme.opacity.images = 1.0;
    let camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: mm_to_iu(0.5).into(),
        mirrored: false,
    };
    let (opts, emphasis) = (Default::default(), Default::default());
    let before = r.frame(&scene, &camera, &opts, &emphasis);
    let offset = Vector2I::new(mm_to_iu(4.0), mm_to_iu(2.0));
    scene.set_preview(&board, &[id], offset);
    let previewed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_ne!(pixels_differing(&before, &previewed), 0, "the image moved");
    scene.clear_preview();
    assert_eq!(
        pixels_differing(&before, &r.frame(&scene, &camera, &opts, &emphasis)),
        0
    );
    board.move_items(&[id], offset).expect("the move fits");
    scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
    let committed = r.frame(&scene, &camera, &opts, &emphasis);
    assert_eq!(pixels_differing(&previewed, &committed), 0);
}

/// Seen from the back, text on a layer of neither side draws as `draw( const PCB_TEXT* )` does
/// on a flipped view. An outline-font text's cached glyphs land where KiCad's restroke puts
/// them: for a left-aligned text 2 mm wide at x = 10 mm with a 0.2 mm pen, x goes to
/// 22.032 − x. That is the pixels of the glyphs reflected by hand, on F.SilkS, which draws as
/// it is; a wrong anchor or fudge moves them. A knockout text is its polygon as it is: the
/// pixels of the same knockout on F.SilkS.
#[test]
fn back_view_text_draws_as_kicad_does() {
    use lf_board::{HorizAlign, RenderCache, Text};
    use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet};
    const SIZE: u32 = 128;
    let at = Vector2I::new(mm_to_iu(10.0), mm_to_iu(5.0));
    let size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
    let text = |layer: PcbLayerId| {
        let mut t = Text {
            layer,
            ..Text::default()
        };
        t.text.text = "Lead".into();
        t.text.pos = at;
        t.text.attributes.size = size;
        t.text.attributes.stroke_width = mm_to_iu(0.2);
        t.text.attributes.h_align = HorizAlign::Left;
        t
    };
    // A square and a triangle, 2 mm in all along the text, with x mapped by `x`.
    let outline = |layer: PcbLayerId, x: &dyn Fn(f64) -> f64| {
        let mut t = text(layer);
        let glyph = |pts: &[(f64, f64)]| {
            let mut chain = ShapeLineChain::new();
            for (px, py) in pts {
                chain.append(Vector2I::new(mm_to_iu(x(*px)), mm_to_iu(*py)));
            }
            chain.set_closed(true);
            let mut set = ShapePolySet::default();
            set.add_outline(chain);
            set
        };
        t.text.attributes.font_name = "Arial".into();
        t.text.render_cache = Some(RenderCache {
            text: "Lead".into(),
            angle: EdaAngle(0.0),
            glyphs: vec![
                glyph(&[(10.0, 5.0), (10.5, 5.0), (10.5, 4.0), (10.0, 4.0)]),
                glyph(&[(11.0, 5.0), (12.0, 5.0), (11.0, 4.2)]),
            ],
        });
        t
    };
    let scene_of = |t: Option<Text>| {
        let mut board = Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        board.design_settings.legacy.max_error = mm_to_iu(0.005);
        if let Some(t) = t {
            board
                .add_item(uuid_n(1), BoardItem::Text(Box::new(t)))
                .unwrap();
        }
        Scene::build(&board)
    };
    let Some(renderer) = renderer("back-view text frames") else {
        return;
    };
    let mut r = Sized::new(renderer, SIZE);
    let camera = Camera::fit(
        [
            f64::from(mm_to_iu(2.0)),
            f64::from(mm_to_iu(0.0)),
            f64::from(mm_to_iu(18.0)),
            f64::from(mm_to_iu(8.0)),
        ],
        (f64::from(SIZE), f64::from(SIZE)),
    );
    let back = lf_render::ViewOptions {
        from_back: true,
        ..Default::default()
    };
    let front = lf_render::ViewOptions::default();
    let plain = lf_render::Emphasis::default();
    let empty = r.frame(&scene_of(None), &camera, &front, &plain);
    let mut lit = |scene: &Scene, opts: &lf_render::ViewOptions| -> Vec<bool> {
        r.frame(scene, &camera, opts, &plain)
            .chunks(4)
            .zip(empty.chunks(4))
            .map(|(p, e)| p != e)
            .collect()
    };
    let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(x, y)| x != y).count();

    let user = scene_of(Some(outline(PcbLayerId::DWGS_USER, &|x| x)));
    let glyphs = lit(&user, &front);
    let from_back = lit(&user, &back);
    let want = scene_of(Some(outline(PcbLayerId::F_SILKS, &|x| 22.032 - x)));
    let want = lit(&want, &back);
    assert!(
        want.iter().filter(|p| **p).count() > 50,
        "the reflected glyphs draw"
    );
    assert_eq!(
        differ(&from_back, &want),
        0,
        "the glyphs land where the restroke puts them"
    );
    // Not the glyphs as they are, seen through the back view's mirror.
    let silk = lit(&scene_of(Some(outline(PcbLayerId::F_SILKS, &|x| x))), &back);
    assert!(differ(&from_back, &silk) > 50, "the glyphs are reflected");
    assert!(differ(&glyphs, &from_back) > 50);

    let knockout = |layer: PcbLayerId| {
        let mut t = text(layer);
        t.knockout = true;
        scene_of(Some(t))
    };
    let user = lit(&knockout(PcbLayerId::DWGS_USER), &back);
    assert!(
        user.iter().filter(|p| **p).count() > 50,
        "the knockout draws"
    );
    let silk = lit(&knockout(PcbLayerId::F_SILKS), &back);
    assert_eq!(differ(&user, &silk), 0, "the knockout reads mirrored");
}

fn uuid_n(n: u8) -> Kiid {
    Kiid::from_bytes([n; 16])
}
