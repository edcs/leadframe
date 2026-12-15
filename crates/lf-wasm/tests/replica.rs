// Ported from KiCad: none (Leadframe's check of the browser replica on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::PcbLayerId;
use lf_render::RenderLayer;
use lf_wasm::replica::Replica;

fn loaded() -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}")
        .unwrap();
    replica
}

/// The triangles a layer draws, as rounded corners and sorted. The scene blanks the triangles
/// of an item it redraws and keeps them until a layer compacts, so the blanks are left out.
fn live_triangles(replica: &Replica, layer: RenderLayer) -> Vec<[i64; 6]> {
    let mesh = replica.scene().mesh(layer).unwrap();
    let v = mesh.vertices();
    let q = |i: u32| {
        let p = v[i as usize];
        [
            (f64::from(p[0]) / 1e4).round() as i64,
            (f64::from(p[1]) / 1e4).round() as i64,
        ]
    };
    let mut out: Vec<[i64; 6]> = mesh
        .indices()
        .chunks(3)
        .filter(|t| t[0] != t[1] || t[1] != t[2])
        .map(|t| {
            let (a, b, c) = (q(t[0]), q(t[1]), q(t[2]));
            [a[0], a[1], b[0], b[1], c[0], c[1]]
        })
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn ending_a_preview_restores_the_drawing() {
    let mut replica = loaded();
    let layer = RenderLayer::PadCopper(PcbLayerId::F_CU);
    let before = live_triangles(&replica, layer);
    let fp = replica.footprints().remove(0);
    replica
        .preview_move(&fp.id, fp.x + 7.0, fp.y - 3.0)
        .unwrap();
    assert_ne!(live_triangles(&replica, layer), before);
    assert_eq!(replica.revision(), 3);
    replica.end_preview();
    assert_eq!(live_triangles(&replica, layer), before);
    assert_eq!(replica.footprints()[0], fp);
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let mut replica = loaded();
    assert!(replica.apply_change_set("{").is_err());
    assert!(
        replica
            .apply_change_set(r#"{"revision":9,"items":[{"id":"zz"}]}"#)
            .is_err()
    );
    assert!(replica.preview_move("zz", 0.0, 0.0).is_err());
    let id = replica.footprints()[0].id.clone();
    assert!(replica.preview_move(&id, f64::NAN, 0.0).is_err());
    assert!(replica.preview_move(&id, 1e30, 0.0).is_err());
    assert!(replica.zoom_at(0.0, 0.0, 0.0).is_err());
    assert!(replica.load_snapshot("", 0, "{}").is_err());
    assert!(replica.load_snapshot("(kicad_pcb)", 0, "[1]").is_err());
    assert_eq!(replica.revision(), 3, "a refused snapshot changes nothing");
}
