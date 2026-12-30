// Ported from KiCad: none (Leadframe's check of the chooser's preview on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use lf_render::{ColorTheme, Renderer};
use lf_wasm::preview::Picture;
use lf_wasm::replica::Replica;

/// A two-pad footprint off the origin, on the back, turned: nothing KiCad's libraries hold.
const FOOTPRINT: &str = r#"(footprint "R_TEST" (version 20260206) (generator "pcbnew")
  (layer "B.Cu") (at 40 -30 90)
  (property "Reference" "REF**" (at 0 -20 90) (layer "B.SilkS") (effects (font (size 1 1) (thickness 0.15)) (justify mirror)))
  (property "Value" "R_TEST" (at 0 20 90) (layer "B.Fab") (effects (font (size 1 1) (thickness 0.15)) (justify mirror)))
  (attr smd)
  (pad "1" smd rect (at -3 0 90) (size 2 2) (layers "B.Cu" "B.Mask" "B.Paste"))
  (pad "2" smd rect (at 3 0 90) (size 2 2) (layers "B.Cu" "B.Mask" "B.Paste")))"#;

#[test]
fn a_library_footprint_draws_fitted_in_its_canvas() {
    let (width, height) = (200u32, 100u32);
    let renderer = pollster::block_on(Renderer::new_offscreen((width, height)));
    let mut renderer = match renderer {
        Ok(renderer) => renderer,
        Err(why) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping the preview: {why}");
            return;
        }
    };
    let picture = Picture::of(FOOTPRINT, (width, height)).unwrap();
    picture.draw(&mut renderer).unwrap();
    let pixels = renderer.read_pixels().unwrap();

    // The box round the pixels that aren't the background.
    let background = &pixels[0..4];
    assert_eq!(ColorTheme::kicad_default(), renderer.theme);
    let drawn: Vec<(u32, u32)> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * width + x) * 4) as usize;
            &pixels[i..i + 4] != background
        })
        .collect();
    let x0 = drawn.iter().map(|p| p.0).min().unwrap();
    let x1 = drawn.iter().map(|p| p.0).max().unwrap();
    let y0 = drawn.iter().map(|p| p.1).min().unwrap();
    let y1 = drawn.iter().map(|p| p.1).max().unwrap();
    // The footprint is turned a quarter, so it stands: its pads and the box between them are
    // 2 mm by 8 mm, and take 0.7 of the canvas's height, in the middle.
    assert!((60..=80).contains(&(y1 - y0)), "{y0}..{y1}");
    assert!(x0.abs_diff(width - 1 - x1) <= 3, "{x0}..{x1}");
    assert!(y0.abs_diff(height - 1 - y1) <= 3, "{y0}..{y1}");

    // Cleared, it is the background alone.
    Picture::empty((width, height)).draw(&mut renderer).unwrap();
    let pixels = renderer.read_pixels().unwrap();
    assert!(pixels.chunks(4).all(|p| p == background));
}

#[test]
fn a_footprint_ghost_is_drawn_as_it_would_be_placed() {
    let mut replica = Replica::new((800.0, 600.0));
    // Stored on the back, turned and off the origin: held on the front at angle 0, at (0, 0).
    let [x0, y0, x1, y1] = replica.show_footprint_ghost(FOOTPRINT).unwrap();
    assert!((x0 + x1).abs() < 0.01 && x1 > 3.9, "{x0} {x1}");
    assert!(
        y0 < -19.0 && y1 > 19.0,
        "{y0} {y1}: the texts are above and below"
    );
    assert!(replica.show_footprint_ghost("(kicad_pcb)").is_err());
    assert!(replica.move_ghost(0.0, 0.0, 0.0, false).is_err());
}
