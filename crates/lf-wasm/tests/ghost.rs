// Ported from KiCad: none (Leadframe's check of the browser's paste ghost on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{BoardItem, ItemId};
use lf_geom::Vector2I;
use lf_pcb_io::clipboard::save_selection;
use lf_wasm::replica::Replica;

fn loaded() -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let text = std::fs::read_to_string(path).unwrap();
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 3, "{}", "{}", "").unwrap();
    replica
}

/// A footprint and a track of the board, as Copy would give them, about the footprint.
fn copied(replica: &Replica) -> (ItemId, String) {
    let board = replica.board();
    let mut footprints: Vec<(i32, i32, ItemId)> = board
        .footprints()
        .map(|(id, fp)| (fp.position().x, fp.position().y, *id))
        .collect();
    footprints.sort_by_key(|(x, y, _)| (*x, *y));
    let (x, y, footprint) = footprints[0];
    let track = *board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Track(_)))
        .unwrap()
        .0;
    let text = save_selection(board, &[footprint, track], Vector2I::new(x, y)).unwrap();
    (footprint, text)
}

fn state(replica: &Replica) -> (String, u64) {
    let text = lf_pcb_io::save_board(replica.board()).unwrap();
    (text, replica.revision())
}

fn ghost_triangles(replica: &Replica) -> usize {
    replica.scene().preview().map_or(0, |p| {
        assert!(p.is_ghost());
        assert!(p.hidden().is_empty(), "a ghost hides nothing");
        p.layers().values().map(|m| m.indices().len()).sum()
    })
}

#[test]
fn a_ghost_of_copied_text_draws_and_leaves_the_replica_alone() {
    let mut replica = loaded();
    let (footprint, text) = copied(&replica);
    let before = state(&replica);

    let [x0, y0, x1, y1] = replica.show_ghost(&text).unwrap();
    assert!(x0 < 0.0 && x1 > 0.0 && y0 < y1, "about the copy's origin");
    let drawn = ghost_triangles(&replica);
    assert!(drawn > 0);
    // The ghost's footprint has the original's ID, and moves nothing of the board's.
    assert!(!replica.scene().preview().unwrap().moves(&footprint));

    replica.move_ghost(100.0, 50.0, 90.0, true).unwrap();
    assert!(ghost_triangles(&replica) > 0);
    // Ending a move's preview, as a drop's answer does, leaves the ghost.
    replica.end_preview();
    assert!(ghost_triangles(&replica) > 0);
    // Several items flip about their middle.
    let [px, py] = replica.ghost_flip_pivot().unwrap().unwrap();
    assert!((px - 100.0).abs() < 60.0 && (py - 50.0).abs() < 60.0);
    assert_eq!(state(&replica), before);

    replica.end_ghost();
    assert!(replica.scene().preview().is_none());
    assert!(replica.move_ghost(0.0, 0.0, 0.0, false).is_err());
}

#[test]
fn a_bare_footprint_reads_as_a_ghost() {
    let mut replica = loaded();
    let (footprint, _) = copied(&replica);
    let text = lf_pcb_io::item_to_sexpr_in(replica.board(), &footprint).unwrap();
    let before = state(&replica);
    replica.show_ghost(&text).unwrap();
    assert!(ghost_triangles(&replica) > 0);
    // A lone footprint flips about the point it is held by.
    assert_eq!(replica.ghost_flip_pivot().unwrap(), None);
    assert_eq!(state(&replica), before);
}

#[test]
fn text_that_isnt_clipboard_text_is_an_error() {
    let mut replica = loaded();
    let before = state(&replica);
    for text in ["", "hello", "(kicad_sch)", "(kicad_pcb"] {
        assert!(replica.show_ghost(text).is_err(), "{text:?}");
        assert!(replica.scene().preview().is_none(), "{text:?}");
    }
    assert_eq!(state(&replica), before);
}
