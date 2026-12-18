// Ported from KiCad: none (tests of Leadframe's picture of a board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A failed render drops the shared renderer, and the next one builds a new one. This has its
//! own test binary because the fault hook acts on the process's one renderer, which tests
//! sharing the process would trip over.

use std::path::Path;

use lf_api::{Command, Envelope, ErrorCode};
use lf_commit::Origin;
use lf_server::project::Project;
use lf_server::render::{fail_next_render, panic_next_render, renderer_builds};

/// The hooks act on the process's one renderer, so these tests take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const BOARD: &str = "pic_programmer.kicad_pcb";

fn render() -> Envelope {
    Envelope::new(Command::RenderPng {
        center: None,
        width_mm: None,
        layers: None,
        px: Some(128),
        focus: None,
        highlight: None,
        active_layer: None,
        high_contrast: None,
        from_back: None,
        zone_display: None,
        net_names: None,
        overlay: None,
        ratsnest: None,
    })
}

#[tokio::test]
async fn a_failed_render_rebuilds_the_renderer() {
    let _turn = TURN.lock().await;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-render/fault");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let demo =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("pic_programmer.{ext}");
        std::fs::copy(demo.join(&file), dir.join(&file)).unwrap();
    }
    let project = Project::new(&dir).unwrap();
    project.open(BOARD).await.unwrap();

    match project.execute(render(), Origin::Server).await {
        Ok(_) => {}
        Err(e) if e.code == ErrorCode::Unsupported => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {e}");
            println!("skipping the fault test: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    }
    let before = renderer_builds();
    project.execute(render(), Origin::Server).await.unwrap();
    assert_eq!(renderer_builds(), before, "a good renderer is reused");

    fail_next_render();
    let error = project
        .execute(render(), Origin::Server)
        .await
        .expect_err("the injected fault");
    assert_eq!(error.code, ErrorCode::Internal, "{error}");

    let after = project.execute(render(), Origin::Server).await.unwrap();
    assert_eq!(
        renderer_builds(),
        before + 1,
        "the failure dropped the renderer"
    );
    assert_eq!(after["width"], 128);
}

/// A panic during a draw poisons the renderer's lock. The next render doesn't reuse a renderer
/// that may be mid-draw: it clears the poison and builds a new one.
#[tokio::test]
async fn a_panicking_render_rebuilds_the_renderer() {
    let _turn = TURN.lock().await;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-render/panic");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let demo =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("pic_programmer.{ext}");
        std::fs::copy(demo.join(&file), dir.join(&file)).unwrap();
    }
    let project = Project::new(&dir).unwrap();
    project.open(BOARD).await.unwrap();

    if let Err(e) = project.execute(render(), Origin::Server).await {
        let required =
            std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
        assert!(e.code == ErrorCode::Unsupported && !required, "{e}");
        println!("skipping the panic test: {e}");
        return;
    }
    let before = renderer_builds();

    panic_next_render();
    let error = project
        .execute(render(), Origin::Server)
        .await
        .expect_err("the injected panic");
    assert_eq!(error.code, ErrorCode::Internal, "{error}");

    let after = project.execute(render(), Origin::Server).await.unwrap();
    assert_eq!(
        renderer_builds(),
        before + 1,
        "the panic dropped the renderer"
    );
    assert_eq!(after["width"], 128);
    project.execute(render(), Origin::Server).await.unwrap();
    assert_eq!(renderer_builds(), before + 1, "the new renderer is reused");
}

/// A readback that times out (`read_pixels` gives `None`) fails that render with an internal
/// error, and the next render builds a new renderer and succeeds.
#[tokio::test]
async fn a_readback_timeout_rebuilds_the_renderer() {
    let _turn = TURN.lock().await;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-render/readback");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let demo =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("pic_programmer.{ext}");
        std::fs::copy(demo.join(&file), dir.join(&file)).unwrap();
    }
    let project = Project::new(&dir).unwrap();
    project.open(BOARD).await.unwrap();

    if let Err(e) = project.execute(render(), Origin::Server).await {
        let required =
            std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
        assert!(e.code == ErrorCode::Unsupported && !required, "{e}");
        println!("skipping the readback test: {e}");
        return;
    }
    let before = renderer_builds();

    lf_render::time_out_next_readback();
    let error = project
        .execute(render(), Origin::Server)
        .await
        .expect_err("the readback timed out");
    assert_eq!(error.code, ErrorCode::Internal, "{error}");
    assert!(error.message.contains("read back"), "{error}");

    let after = project.execute(render(), Origin::Server).await.unwrap();
    assert_eq!(
        renderer_builds(),
        before + 1,
        "the timeout dropped the renderer"
    );
    assert_eq!(after["width"], 128);
}
