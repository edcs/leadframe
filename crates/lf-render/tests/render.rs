// Ported from KiCad: none (tests for Leadframe's renderer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing a frame offscreen, and building scenes of real boards.

use std::path::Path;
use std::time::Instant;

use lf_board::{Board, BoardItem, Header, Kiid, PcbLayerId, Track};
use lf_geom::{Vector2I, mm_to_iu};
use lf_render::{Camera, LayerMask, RenderLayer, Renderer, Scene};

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

    let mut renderer = match pollster::block_on(Renderer::new_offscreen((64, 64))) {
        Ok(r) => r,
        Err(why) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping the offscreen frame: {why}");
            return;
        }
    };
    let camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: mm_to_iu(0.25).into(),
    };
    renderer
        .draw(&scene, &camera, &LayerMask::all())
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

/// Times a scene build of the largest board in KiCad's test data: run it in release with
/// `--ignored`. With `LEADFRAME_PERF` set it also fails when a build takes 10 s or more, or
/// when updating one item takes 50 ms or more. Those are generous ceilings for a release
/// build; debug builds only print.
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
    let start = Instant::now();
    let scene = Scene::build(&board);
    let elapsed = start.elapsed();
    let (mut vertices, mut triangles) = (0, 0);
    for layer in scene.draw_order() {
        if let Some(mesh) = scene.mesh(*layer) {
            vertices += mesh.vertices().len();
            triangles += mesh.indices().len() / 3;
        }
    }
    println!(
        "Scene::build on VCU118: {:.3} s, {vertices} vertices, {triangles} triangles",
        elapsed.as_secs_f64()
    );
    let enforce = perf_enforced();
    assert!(
        !enforce || elapsed.as_secs_f64() < 10.0,
        "Scene::build took {:.3} s, over the 10 s ceiling",
        elapsed.as_secs_f64()
    );
    let start = Instant::now();
    let ids: Vec<_> = board.items().take(1).map(|(id, _)| *id).collect();
    let mut scene = scene;
    scene.update_items(&board, &ids);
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
