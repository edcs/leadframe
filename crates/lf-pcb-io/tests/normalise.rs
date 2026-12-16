// Ported from KiCad: none (Leadframe's check of what a save changes on purpose)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::path::Path;

use lf_board::{Board, BoardItem, ItemId};
use lf_pcb_io::{normalise_as_saved, read_board, write_board};

fn demo(name: &str) -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(name);
    read_board(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The items of a board by key, with the lists the writer sorts put in one order.
fn items(board: &Board) -> BTreeMap<ItemId, BoardItem> {
    board
        .items()
        .map(|(id, item)| {
            let mut item = item.clone();
            if let BoardItem::Footprint(fp) = &mut item {
                for list in [
                    &mut fp.fields,
                    &mut fp.drawings,
                    &mut fp.pads,
                    &mut fp.zones,
                    &mut fp.points,
                    &mut fp.groups,
                    &mut fp.constraints,
                ] {
                    list.sort();
                }
            }
            if let BoardItem::Group(group) = &mut item {
                group.members.sort();
            }
            (*id, item)
        })
        .collect()
}

/// Teardrop zones written with a UUID in an older file come back under KiCad's name-based
/// one, without their names; negative stroke widths come back as 0; the layer table gets its
/// standard names. Normalising gives the same items and layers as a save and a load.
#[test]
fn a_normalised_board_has_the_items_a_save_and_load_give() {
    for name in [
        "royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb",
        "cm5_minima/CM5_MINIMA_3.kicad_pcb",
        "multichannel/multichannel_mixer-unrouted.kicad_pcb",
    ] {
        let board = demo(name);
        let again = read_board(&write_board(&board).unwrap()).unwrap();
        let normalised = normalise_as_saved(&board);
        let (a, b) = (items(&normalised), items(&again));
        assert_eq!(
            a.keys().collect::<Vec<_>>(),
            b.keys().collect::<Vec<_>>(),
            "{name}"
        );
        for (id, item) in &a {
            assert_eq!(Some(item), b.get(id), "{name}: {id}");
        }
        assert_eq!(normalised.layers, again.layers, "{name}");
        // Saving the saved board changes nothing more.
        assert_eq!(items(&normalise_as_saved(&again)), b, "{name}");
    }
}
