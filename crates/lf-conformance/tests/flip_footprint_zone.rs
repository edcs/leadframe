// Ported from KiCad: none (checks the board model's flip of a footprint's zones by KiCad's re-save of the file)
// Deliberate differences: no demo board has a footprint with a keepout zone that KiCad saves back as it reads it, so the test puts a keepout zone, with a hole, into a footprint of a corpus board.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Flips a footprint that holds a keepout zone, saves the board, and asks kicad-cli to save it
//! again: KiCad must give back the same bytes, so the flipped zone outline, layer and place in
//! the footprint are the ones KiCad writes. Skips when kicad-cli isn't installed, unless
//! `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::Path;
use std::process::Command;

use lf_board::{Board, BoardChild, BoardItem, ItemId, Kiid, PcbLayerId, Zone};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env};
use lf_conformance::{Manifest, oracle};
use lf_geom::{FlipDirection, ShapeLineChain, Vector2I, mm_to_iu};
use lf_pcb_io::{read_board, write_board};

/// Has kicad-cli save the file again in place.
fn upgrade(cli: &Path, file: &Path) {
    let out = Command::new(cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "kicad-cli failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The first top-side footprint of a board that has none of the families a flip refuses.
fn first_flippable_footprint(board: &Board) -> Option<ItemId> {
    let mut probe = lf_pcb_io::read_board(&write_board(board).ok()?).ok()?;
    board.children.iter().find_map(|child| {
        let BoardChild::Item(id) = child else {
            return None;
        };
        let Some(BoardItem::Footprint(fp)) = board.item(id) else {
            return None;
        };
        let flippable = !fp.is_flipped()
            && probe
                .flip_footprint(id, fp.position(), FlipDirection::TopBottom)
                .is_ok();
        flippable.then_some(*id)
    })
}

/// A board KiCad 11 saves as it is, from the corpus, and a footprint of it to flip.
fn clean_board() -> (String, ItemId) {
    let root = workspace_root();
    let manifest = Manifest::load(&root).unwrap();
    for entry in manifest.current_format() {
        let input = std::fs::read(root.join(&entry.path)).unwrap();
        let Some(text) = oracle::expected_text(&root, &input).unwrap() else {
            continue;
        };
        let Ok(board) = read_board(&text) else {
            continue;
        };
        if write_board(&board).ok().as_deref() != Some(text.as_str()) {
            continue;
        }
        if let Some(id) = first_flippable_footprint(&board) {
            println!("flip_footprint_zone: {}", entry.path);
            return (text, id);
        }
    }
    panic!("no corpus board with a flippable footprint");
}

fn keepout(layer: PcbLayerId) -> Zone {
    let square = |x: i32, y: i32, side: i32| {
        ShapeLineChain::from_points(
            vec![
                Vector2I::new(mm_to_iu(f64::from(x)), mm_to_iu(f64::from(y))),
                Vector2I::new(mm_to_iu(f64::from(x + side)), mm_to_iu(f64::from(y))),
                Vector2I::new(
                    mm_to_iu(f64::from(x + side)),
                    mm_to_iu(f64::from(y + side * 2)),
                ),
                Vector2I::new(mm_to_iu(f64::from(x)), mm_to_iu(f64::from(y + side * 2))),
            ],
            true,
        )
    };
    let mut zone = Zone::default();
    zone.is_rule_area = true;
    zone.do_not_allow_zone_fills = true;
    zone.set_layer(layer);
    zone.add_polygon(square(1, 2, 5));
    zone.add_polygon(square(2, 4, 1));
    zone
}

fn footprint_zone_ids(board: &Board, id: &ItemId) -> Vec<ItemId> {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.zones.clone(),
        _ => panic!("not a footprint"),
    }
}

fn zone<'a>(board: &'a Board, id: &ItemId) -> &'a Zone {
    match board.item(id) {
        Some(BoardItem::Zone(z)) => z,
        _ => panic!("not a zone"),
    }
}

#[test]
fn flip_footprint_zone() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "kicad-cli not found and LEADFRAME_REQUIRE_ORACLE is set"
        );
        println!("skipped flip_footprint_zone: kicad-cli not found");
        return;
    };
    let (text, id) = clean_board();
    let front = PcbLayerId::from_name("F.Cu").unwrap();
    let back = PcbLayerId::from_name("B.Cu").unwrap();
    for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
        let mut board = read_board(&text).unwrap();
        let zone_id = board.free_id(Kiid::from_bytes([0x5a; 16]));
        let mut keep = keepout(front);
        keep.uuid = Some(zone_id);
        board
            .add_owned_item(zone_id, BoardItem::Zone(Box::new(keep)))
            .unwrap();
        let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
            unreachable!()
        };
        let mut fp = fp.clone();
        fp.zones.push(zone_id);
        board.replace_item(&id, BoardItem::Footprint(fp));

        // Saved, KiCad takes the zone as it is.
        let dir = workspace_root()
            .join("target/tmp")
            .join(format!("flip_footprint_zone_{direction:?}"));
        std::fs::create_dir_all(&dir).unwrap();
        let resaved = dir.join("resaved.kicad_pcb");
        let before_ours = write_board(&board).unwrap();
        std::fs::write(&resaved, &before_ours).unwrap();
        upgrade(&cli, &resaved);
        assert_eq!(
            std::fs::read_to_string(&resaved).unwrap(),
            before_ours,
            "{direction:?}: the unflipped board"
        );

        let before: Vec<Vector2I> = zone(&board, &zone_id).vertices().collect();
        let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
            unreachable!()
        };
        let centre = fp.position() + Vector2I::new(2_540_000, -1_270_000);
        board.flip_footprint(&id, centre, direction).unwrap();

        // The zone is on the back now, a rule area still, with as many corners as before.
        assert_eq!(footprint_zone_ids(&board, &id).last(), Some(&zone_id));
        let flipped = zone(&board, &zone_id);
        assert!(flipped.is_rule_area);
        assert_eq!(flipped.layer(), back);
        assert_eq!(flipped.num_corners(), before.len());
        assert_ne!(flipped.vertices().collect::<Vec<_>>(), before);

        let ours = write_board(&board).unwrap();
        std::fs::write(&resaved, &ours).unwrap();
        upgrade(&cli, &resaved);
        let theirs = std::fs::read_to_string(&resaved).unwrap();
        let line = ours.lines().zip(theirs.lines()).position(|(a, b)| a != b);
        assert!(
            ours == theirs,
            "{direction:?}: first difference at line {:?}: ours {:?}, KiCad's {:?}",
            line.map(|l| l + 1),
            line.and_then(|l| ours.lines().nth(l)),
            line.and_then(|l| theirs.lines().nth(l)),
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
