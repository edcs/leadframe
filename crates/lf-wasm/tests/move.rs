// Ported from KiCad: none (Leadframe's check of the browser's move on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::path::Path;

use lf_board::{Board, BoardItem, ItemId, ItemTransform};
use lf_geom::{EdaAngle, FlipDirection, Vector2I};
use lf_wasm::drag_origin::{drag_origin, holds_locked};
use lf_wasm::replica::Replica;

fn text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    std::fs::read_to_string(path).unwrap()
}

fn loaded(text: &str) -> Replica {
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 3, "{}", "{}", "").unwrap();
    replica
}

/// The first item of a kind, by its place on the board.
fn first(board: &Board, wanted: fn(&BoardItem) -> bool) -> ItemId {
    let mut ids: Vec<(i32, i32, ItemId)> = board
        .items()
        .filter(|(_, item)| wanted(item))
        .map(|(id, item)| match item {
            BoardItem::Footprint(fp) => (fp.position().x, fp.position().y, *id),
            BoardItem::Track(t) => (t.start.x, t.start.y, *id),
            _ => (0, 0, *id),
        })
        .collect();
    ids.sort_by_key(|(x, y, _)| (*x, *y));
    ids[0].2
}

fn mm(v: i32) -> f64 {
    f64::from(v) / 1e6
}

fn json(ids: &[ItemId]) -> String {
    serde_json::to_string(&ids.iter().map(ToString::to_string).collect::<Vec<_>>()).unwrap()
}

/// The pixel of a board point.
fn pixel(replica: &Replica, at: Vector2I) -> (f64, f64) {
    let p = replica.to_screen(mm(at.x), mm(at.y)).unwrap();
    (p[0], p[1])
}

#[test]
fn a_turned_preview_is_what_the_commands_of_its_drop_leave() {
    let replica = loaded(&text());
    let board = replica.board();
    let ids = [
        first(board, |i| matches!(i, BoardItem::Footprint(_))),
        first(board, |i| matches!(i, BoardItem::Track(_))),
    ];
    let centre = Vector2I::new(120_000_000, 90_000_000);
    let turns = [
        ItemTransform::Rotate {
            centre,
            angle: EdaAngle::from_degrees(90.0),
        },
        ItemTransform::Flip {
            centre,
            direction: FlipDirection::LeftRight,
        },
    ];
    let offset = Vector2I::new(1_500_000, -2_000_000);
    let preview: HashMap<ItemId, BoardItem> = board
        .previewed_copies(&ids, &turns, offset)
        .unwrap()
        .into_iter()
        .collect();

    let after = committed_board(&ids, centre, offset);
    assert!(preview.len() > ids.len(), "the footprint's children come");
    for (id, item) in &preview {
        assert_eq!(after.item(id), Some(item), "{id}");
    }
}

/// The board after the drop's commands, as the server runs them.
fn committed_board(ids: &[ItemId], centre: Vector2I, offset: Vector2I) -> Board {
    let mut board = lf_pcb_io::read_board(&text()).unwrap();
    board
        .rotate_items(ids, centre, EdaAngle::from_degrees(90.0))
        .unwrap();
    board
        .flip_items(ids, centre, FlipDirection::LeftRight)
        .unwrap();
    board.move_items(ids, offset).unwrap();
    board
}

#[test]
fn a_turned_preview_draws_with_no_offset_and_follows_the_turns() {
    let mut replica = loaded(&text());
    let id = first(replica.board(), |i| matches!(i, BoardItem::Footprint(_)));
    let ids = json(&[id]);
    replica
        .preview_turned(&ids, r#"[{"rotate": 90}]"#, (100.0, 100.0), 0.0, 0.0)
        .unwrap();
    let turns = |r: &Replica| r.scene().preview().unwrap().turns().len();
    assert_eq!(turns(&replica), 1);
    replica
        .preview_turned(
            &ids,
            r#"[{"rotate": 90}, "flip"]"#,
            (100.0, 100.0),
            1.0,
            0.0,
        )
        .unwrap();
    assert_eq!(turns(&replica), 2);
    assert!(
        replica
            .preview_turned(&ids, r#"[{"spin": 1}]"#, (0.0, 0.0), 0.0, 0.0)
            .is_err()
    );
    replica.end_preview();
    assert!(replica.scene().preview().is_none());
}

#[test]
fn a_move_picks_up_the_anchor_nearest_the_pointer() {
    let replica = loaded(&text());
    let board = replica.board();
    let id = first(board, |i| matches!(i, BoardItem::Track(_)));
    let Some(BoardItem::Track(track)) = board.item(&id) else {
        panic!("a track");
    };
    let (start, end) = (track.start, track.end);
    for at in [start, end] {
        let (px, py) = pixel(&replica, at);
        let got = drag_origin(&replica, &json(&[id]), px, py).unwrap();
        assert_eq!(got, [mm(at.x), mm(at.y)]);
    }
    let fp = first(board, |i| matches!(i, BoardItem::Footprint(_)));
    let Some(BoardItem::Footprint(f)) = board.item(&fp) else {
        panic!("a footprint");
    };
    let at = f.position();
    let (px, py) = pixel(&replica, at);
    let got = drag_origin(&replica, &json(&[fp, id]), px, py).unwrap();
    assert_eq!(got, [mm(at.x), mm(at.y)]);
}

#[test]
fn a_move_leaves_a_locked_footprint_its_pads_and_nothing_else() {
    let plain = loaded(&text());
    let fp = first(plain.board(), |i| matches!(i, BoardItem::Footprint(_)));
    let uuid = format!("(uuid \"{fp}\")");
    let locked = loaded(&text().replacen(&uuid, &format!("(locked yes)\n\t\t{uuid}"), 1));
    let Some(BoardItem::Footprint(f)) = locked.board().item(&fp) else {
        panic!("a footprint");
    };
    let pad = f.pads[0];
    let track = first(locked.board(), |i| matches!(i, BoardItem::Track(_)));
    assert!(holds_locked(&locked, &json(&[fp])).unwrap());
    assert!(holds_locked(&locked, &json(&[track, pad])).unwrap());
    assert!(!holds_locked(&locked, &json(&[track])).unwrap());
    assert!(!holds_locked(&plain, &json(&[fp, pad])).unwrap());
}
