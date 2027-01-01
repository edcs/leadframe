// Ported from KiCad: none (Leadframe's check of the browser's move on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::path::Path;

use lf_board::{Board, BoardItem, ItemId, ItemTransform};
use lf_geom::{EdaAngle, FlipDirection, Vector2I};
use lf_wasm::drag_origin::{drag_origin, holds_locked};
use lf_wasm::inspect::{group_members, move_candidates};
use lf_wasm::replica::Replica;

const TURN: &str = r#"[{"rotate": {"degrees": 90, "about": [100, 100]}}]"#;
const TURN_AND_FLIP: &str =
    r#"[{"rotate": {"degrees": 90, "about": [100, 100]}}, {"flip": {"about": [100, 100]}}]"#;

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
    replica.preview_turned(&ids, TURN, 0.0, 0.0).unwrap();
    let turns = |r: &Replica| r.scene().preview().unwrap().turns().len();
    assert_eq!(turns(&replica), 1);
    replica
        .preview_turned(&ids, TURN_AND_FLIP, 1.0, 0.0)
        .unwrap();
    assert_eq!(turns(&replica), 2);
    assert!(
        replica
            .preview_turned(&ids, r#"[{"spin": 1}]"#, 0.0, 0.0)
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

/// `EDIT_TOOL::Flip` during a move: a lone item flips about the point it was picked up by,
/// several about the middle of their box as it is after the turns so far.
#[test]
fn a_flip_during_a_move_goes_about_kicads_pivot() {
    let replica = loaded(&text());
    let board = replica.board();
    let fp = first(board, |i| matches!(i, BoardItem::Footprint(_)));
    let track = first(board, |i| matches!(i, BoardItem::Track(_)));
    let grab = (12.5, 34.0);
    assert_eq!(
        replica.flip_pivot(&json(&[fp]), "[]", grab).unwrap(),
        [grab.0, grab.1]
    );

    let inspector = replica.scene().inspector(board);
    let boxes = [fp, track].map(|id| inspector.fresh_bounding_box(board, &id).unwrap());
    let middle = |axis: usize| {
        let low = boxes[0][axis].min(boxes[1][axis]);
        let high = boxes[0][axis + 2].max(boxes[1][axis + 2]);
        (low + high) / 2.0 / 1e6
    };
    let both = json(&[fp, track]);
    let got = replica.flip_pivot(&both, "[]", grab).unwrap();
    assert!((got[0] - middle(0)).abs() < 2e-6, "{got:?}");
    assert!((got[1] - middle(1)).abs() < 2e-6, "{got:?}");

    // A half turn about (100, 100) puts the middle opposite it.
    let half = r#"[{"rotate": {"degrees": 180, "about": [100, 100]}}]"#;
    let turned = replica.flip_pivot(&both, half, grab).unwrap();
    assert!((turned[0] - (200.0 - got[0])).abs() < 0.01, "{turned:?}");
    assert!((turned[1] - (200.0 - got[1])).abs() < 0.01, "{turned:?}");
}

/// With nothing selected, M takes a pad's footprint, and nothing where only a locked item is.
#[test]
fn m_with_nothing_selected_takes_a_pads_footprint_unless_it_is_locked() {
    let plain = loaded(&text());
    let fp = first(plain.board(), |i| matches!(i, BoardItem::Footprint(_)));
    let uuid = format!("(uuid \"{fp}\")");
    let locked = loaded(&text().replacen(&uuid, &format!("(locked yes)\n\t\t{uuid}"), 1));
    let Some(BoardItem::Footprint(f)) = plain.board().item(&fp) else {
        panic!("a footprint");
    };
    let Some(BoardItem::Pad(pad)) = plain.board().item(&f.pads[0]) else {
        panic!("a pad");
    };
    let at = pad.position(Some(&f.transform));
    let taken = |replica: &Replica| {
        let (px, py) = pixel(replica, at);
        let found = move_candidates(replica, px, py).unwrap();
        found["items"]
            .as_array()
            .unwrap()
            .iter()
            .chain(found["more"].as_array().unwrap())
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let got = taken(&plain);
    assert!(got.contains(&fp.to_string()), "{got:?}");
    assert!(!got.contains(&f.pads[0].to_string()), "{got:?}");
    let got = taken(&locked);
    assert!(!got.contains(&fp.to_string()), "{got:?}");
    assert!(!got.contains(&f.pads[0].to_string()), "{got:?}");
}

#[test]
fn a_group_gives_the_members_the_board_has_and_anything_else_none() {
    let plain = loaded(&text());
    let fp = first(plain.board(), |i| matches!(i, BoardItem::Footprint(_)));
    let group = "6b0e2f4a-1c3d-4e5f-8a9b-0c1d2e3f4a5b";
    let missing = "6b0e2f4a-1c3d-4e5f-8a9b-0c1d2e3f4a5c";
    let board = text();
    let end = board.rfind(')').unwrap();
    let with = format!(
        "{}(group \"\" (uuid \"{group}\") (members \"{fp}\" \"{missing}\"))\n)\n",
        &board[..end]
    );
    let replica = loaded(&with);
    assert_eq!(group_members(&replica, group).unwrap(), [fp.to_string()]);
    assert!(group_members(&replica, &fp.to_string()).unwrap().is_empty());
}

#[test]
fn a_preview_of_a_footprint_and_its_own_field_is_what_the_drop_commits() {
    let mut replica = loaded(&text());
    let footprint = first(replica.board(), |i| matches!(i, BoardItem::Footprint(_)));
    let Some(BoardItem::Footprint(fp)) = replica.board().item(&footprint) else {
        unreachable!()
    };
    let field = fp.fields[0];
    let offset = Vector2I::new(1_500_000, -2_000_000);
    replica
        .preview_items(&json(&[footprint, field]), 1.5, -2.0)
        .unwrap();
    let previewed = replica.scene().preview().unwrap().ids().to_vec();
    let copies = replica
        .board()
        .previewed_copies(&previewed, &[], offset)
        .unwrap();

    // As the server moves them: the field goes with its footprint, not a second time.
    let mut after = lf_pcb_io::read_board(&text()).unwrap();
    let moved = lf_board::selection::selection(&after, &[footprint, field]);
    after.move_items(&moved, offset).unwrap();
    assert_eq!(previewed, moved);
    assert!(copies.iter().any(|(id, _)| *id == field));
    for (id, item) in &copies {
        assert_eq!(after.item(id), Some(item), "{id}");
    }
}
