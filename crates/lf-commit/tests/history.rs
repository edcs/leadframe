// Ported from KiCad: none (tests of the commit and history API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::{
    Board, BoardChild, BoardItem, Constraint, ConstraintAnchor, ConstraintMember, Footprint, Group,
    Header, ItemId, Kiid, Track,
};
use lf_commit::{Change, Commit, CommitError, History, Origin, apply, revert};

fn id(n: u8) -> ItemId {
    let mut b = [0; 16];
    b[15] = n;
    Kiid::from_bytes(b)
}

fn board() -> Board {
    Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: Some("10.99".into()),
    })
}

fn fp(locked: bool, pads: &[ItemId]) -> BoardItem {
    BoardItem::Footprint(Box::new(Footprint {
        locked,
        pads: pads.to_vec(),
        ..Footprint::default()
    }))
}

fn pad() -> BoardItem {
    BoardItem::Pad(Box::default())
}

fn commit(changes: Vec<Change>) -> Commit {
    Commit::new("test", Origin::Server, changes)
}

fn add_fp(n: u8) -> Commit {
    commit(vec![Change {
        id: id(n),
        before: None,
        after: Some(fp(false, &[])),
    }])
}

#[test]
fn apply_is_atomic() {
    let mut b = board();
    apply(&mut b, &add_fp(1)).unwrap();
    let before = b.clone();
    let c = commit(vec![
        Change {
            id: id(2),
            before: None,
            after: Some(fp(false, &[])),
        },
        Change {
            id: id(1),
            before: Some(fp(true, &[])),
            after: Some(fp(false, &[])),
        },
    ]);
    let err = apply(&mut b, &c).unwrap_err();
    assert!(matches!(err, CommitError::StaleBefore { id: e } if e == id(1)));
    assert_eq!(b, before);
}

#[test]
fn undo_redo_revisions() {
    let mut b = board();
    let mut h = History::default();
    assert_eq!(h.revision(), 0);
    let c1 = add_fp(1);
    apply(&mut b, &c1).unwrap();
    h.push(c1);
    assert_eq!(h.revision(), 1);
    let after_first = b.clone();
    let c2 = add_fp(2);
    apply(&mut b, &c2).unwrap();
    h.push(c2);
    assert_eq!(h.revision(), 2);
    let inverse = h.undo(&mut b).expect("undo");
    assert_eq!(inverse.changes[0].after, None);
    assert_eq!(h.revision(), 3);
    assert_eq!(b, after_first);
    assert!(h.redo(&mut b));
    assert_eq!(h.revision(), 4);
    assert!(b.item(&id(2)).is_some());
}

#[test]
fn redo_is_cleared_by_a_push() {
    let mut b = board();
    let mut h = History::default();
    h.commit(&mut b, add_fp(1)).unwrap();
    h.undo(&mut b).unwrap();
    h.commit(&mut b, add_fp(2)).unwrap();
    let rev = h.revision();
    assert!(!h.redo(&mut b));
    assert_eq!(h.revision(), rev);
    assert!(b.item(&id(1)).is_none());
}

#[test]
fn failed_undo_leaves_history_and_board_alone() {
    let mut b = board();
    let mut h = History::default();
    h.commit(&mut b, add_fp(1)).unwrap();
    // Something outside the history changes the item, so the undo is stale.
    *b.item_mut(&id(1)).unwrap() = fp(true, &[]);
    let snapshot = b.clone();
    let rev = h.revision();
    assert!(h.undo(&mut b).is_none());
    assert_eq!(b, snapshot);
    assert_eq!(h.revision(), rev);
}

fn board_with_footprint() -> Board {
    let mut b = board();
    b.add_item(id(9), fp(false, &[])).unwrap();
    b.add_item(id(1), fp(false, &[id(2), id(3)])).unwrap();
    b.add_item(id(10), fp(false, &[])).unwrap();
    b.add_owned_item(id(2), pad()).unwrap();
    b.add_owned_item(id(3), pad()).unwrap();
    b
}

#[test]
fn removing_a_footprint_takes_its_pads_and_undo_restores_the_index() {
    let mut b = board_with_footprint();
    let original = b.clone();
    let c = Commit::remove(&b, &id(1)).unwrap();
    assert_eq!(c.changes.len(), 3);
    let mut h = History::default();
    h.commit(&mut b, c).unwrap();
    assert!(b.item(&id(1)).is_none());
    assert!(b.item(&id(2)).is_none());
    assert!(b.item(&id(3)).is_none());
    assert_eq!(b.children.len(), 2);
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
    assert_eq!(b.children[1], BoardChild::Item(id(1)));
    assert!(h.redo(&mut b));
    assert!(b.item(&id(3)).is_none());
}

#[test]
fn removing_only_the_footprint_is_refused() {
    let mut b = board_with_footprint();
    let original = b.clone();
    let c = commit(vec![Change {
        id: id(1),
        before: b.item(&id(1)).cloned(),
        after: None,
    }]);
    let err = apply(&mut b, &c).unwrap_err();
    assert!(matches!(err, CommitError::Orphaned { id: e, .. } if e == id(2)));
    assert_eq!(b, original);
}

#[test]
fn removing_only_a_pad_is_refused() {
    let mut b = board_with_footprint();
    let original = b.clone();
    let c = commit(vec![Change {
        id: id(2),
        before: b.item(&id(2)).cloned(),
        after: None,
    }]);
    let err = apply(&mut b, &c).unwrap_err();
    assert!(
        matches!(err, CommitError::MissingReference { owner, id: e } if owner == id(1) && e == id(2))
    );
    assert_eq!(b, original);
}

#[test]
fn a_pad_without_an_owner_is_refused() {
    let mut b = board();
    let c = commit(vec![Change {
        id: id(2),
        before: None,
        after: Some(pad()),
    }]);
    let err = apply(&mut b, &c).unwrap_err();
    assert!(matches!(err, CommitError::NoOwner { id: e } if e == id(2)));
    assert!(b.item(&id(2)).is_none());
    assert!(b.children.is_empty());
}

#[test]
fn a_footprint_may_be_added_with_its_pads() {
    let mut b = board();
    let c = commit(vec![
        Change {
            id: id(1),
            before: None,
            after: Some(fp(false, &[id(2)])),
        },
        Change {
            id: id(2),
            before: None,
            after: Some(pad()),
        },
    ]);
    apply(&mut b, &c).unwrap();
    assert_eq!(b.children, vec![BoardChild::Item(id(1))]);
    assert!(b.item(&id(2)).is_some());
    revert(&mut b, &c).unwrap();
    assert!(b.children.is_empty());
    assert_eq!(b.items().count(), 0);
}

#[test]
fn a_reference_to_a_missing_item_is_refused() {
    let mut b = board();
    let c = commit(vec![Change {
        id: id(1),
        before: None,
        after: Some(fp(false, &[id(5)])),
    }]);
    let err = apply(&mut b, &c).unwrap_err();
    assert!(matches!(err, CommitError::MissingReference { id: e, .. } if e == id(5)));
    assert!(b.item(&id(1)).is_none());
}

#[test]
fn modify_and_add_builders() {
    let mut b = board();
    let c = Commit::add(vec![(id(1), fp(false, &[]))]);
    apply(&mut b, &c).unwrap();
    let m = Commit::modify(&b, &id(1), fp(true, &[])).unwrap();
    apply(&mut b, &m).unwrap();
    assert_eq!(b.item(&id(1)), Some(&fp(true, &[])));
    revert(&mut b, &m).unwrap();
    assert_eq!(b.item(&id(1)), Some(&fp(false, &[])));
    assert!(matches!(
        Commit::modify(&b, &id(7), fp(true, &[])),
        Err(CommitError::NoSuchItem { id: e }) if e == id(7)
    ));
}

#[test]
fn a_group_member_cannot_be_removed_alone_but_can_with_its_group() {
    let mut b = board();
    let track = BoardItem::Track(Track {
        uuid: Some(id(1)),
        ..Track::default()
    });
    let group = |members: Vec<Kiid>| {
        BoardItem::Group(Box::new(Group {
            members,
            ..Group::default()
        }))
    };
    b.add_item(id(1), track.clone()).unwrap();
    b.add_item(id(2), group(vec![id(1)])).unwrap();
    let original = b.clone();

    let alone = commit(vec![Change {
        id: id(1),
        before: b.item(&id(1)).cloned(),
        after: None,
    }]);
    let err = apply(&mut b, &alone).unwrap_err();
    assert!(matches!(err, CommitError::StillReferenced { id: t, by } if t == id(1) && by == id(2)));
    assert_eq!(b, original);

    let both = commit(vec![
        Change {
            id: id(1),
            before: Some(track),
            after: None,
        },
        Change {
            id: id(2),
            before: Some(group(vec![id(1)])),
            after: Some(group(vec![])),
        },
    ]);
    apply(&mut b, &both).unwrap();
    revert(&mut b, &both).unwrap();
    // A hand-built commit records no places, so the track comes back at the end.
    assert_eq!(b.item(&id(1)), original.item(&id(1)));
    assert_eq!(b.item(&id(2)), original.item(&id(2)));
    assert_eq!(b.children.len(), 2);
    let original = b.clone();

    let dangling = Commit::modify(&b, &id(2), group(vec![id(8)])).unwrap();
    assert!(matches!(
        apply(&mut b, &dangling),
        Err(CommitError::DanglingMember { item, .. }) if item == id(2)
    ));
    assert_eq!(b, original);
}

fn group(members: Vec<Kiid>) -> BoardItem {
    BoardItem::Group(Box::new(Group {
        members,
        ..Group::default()
    }))
}

fn track(n: u8) -> BoardItem {
    BoardItem::Track(Track {
        uuid: Some(id(n)),
        ..Track::default()
    })
}

#[test]
fn an_item_cannot_be_owned_and_top_level() {
    let mut b = board_with_footprint();
    b.add_item(id(5), pad()).unwrap();
    let original = b.clone();
    let m = Commit::modify(&b, &id(1), fp(false, &[id(2), id(3), id(5)])).unwrap();
    let err = apply(&mut b, &m).unwrap_err();
    assert!(matches!(err, CommitError::DoubleOwner { id: e } if e == id(5)));
    assert_eq!(b, original);
}

#[test]
fn removing_a_grouped_item_drops_it_from_the_group_and_undo_restores_it() {
    let mut b = board();
    b.add_item(id(1), track(1)).unwrap();
    b.add_item(id(3), track(3)).unwrap();
    b.add_item(id(2), group(vec![id(1), id(3)])).unwrap();
    let original = b.clone();
    let mut h = History::default();
    let c = Commit::remove(&b, &id(1)).unwrap();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.item(&id(2)), Some(&group(vec![id(3)])));
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);

    // A group left with no members stays, as in KiCad's commit.
    let mut h = History::default();
    let c = Commit::remove(&b, &id(1)).unwrap();
    h.commit(&mut b, c).unwrap();
    let c = Commit::remove(&b, &id(3)).unwrap();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.item(&id(2)), Some(&group(vec![])));
}

#[test]
fn removing_a_footprint_drops_group_members_that_name_its_raw_nodes() {
    use lf_sexpr::Node;
    let node = Node::List(vec![
        Node::Symbol("dimension".into()),
        Node::List(vec![
            Node::Symbol("uuid".into()),
            Node::Str(id(40).as_string()),
        ]),
    ]);
    let mut footprint = Footprint::default();
    footprint.raw.push((0, node));
    let mut b = board();
    b.add_item(id(1), BoardItem::Footprint(Box::new(footprint)))
        .unwrap();
    b.add_item(id(2), group(vec![id(40)])).unwrap();
    let original = b.clone();

    let by_hand = commit(vec![Change {
        id: id(1),
        before: b.item(&id(1)).cloned(),
        after: None,
    }]);
    assert!(matches!(
        apply(&mut b, &by_hand),
        Err(CommitError::StillReferenced { by, .. }) if by == id(2)
    ));
    assert_eq!(b, original);

    let mut h = History::default();
    let c = Commit::remove(&b, &id(1)).unwrap();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.item(&id(2)), Some(&group(vec![])));
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
}

#[test]
fn a_member_that_was_already_dangling_does_not_block_other_edits() {
    let mut b = board();
    b.add_item(id(2), group(vec![id(8)])).unwrap();
    let rename = BoardItem::Group(Box::new(Group {
        members: vec![id(8)],
        name: "renamed".into(),
        ..Group::default()
    }));
    let m = Commit::modify(&b, &id(2), rename).unwrap();
    apply(&mut b, &m).unwrap();
    // A new dangling member is still refused.
    let worse = Commit::modify(
        &b,
        &id(2),
        BoardItem::Group(Box::new(Group {
            members: vec![id(8), id(9)],
            ..Group::default()
        })),
    )
    .unwrap();
    assert!(matches!(
        apply(&mut b, &worse),
        Err(CommitError::DanglingMember { uuid, .. }) if uuid == id(9)
    ));
}

#[test]
fn a_failed_redo_leaves_history_and_board_alone() {
    let mut b = board();
    let mut h = History::default();
    h.commit(&mut b, add_fp(1)).unwrap();
    h.undo(&mut b).unwrap();
    // Something outside the history takes the ID, so redoing the add is stale.
    b.add_item(id(1), fp(true, &[])).unwrap();
    let snapshot = b.clone();
    let rev = h.revision();
    assert!(!h.redo(&mut b));
    assert_eq!(b, snapshot);
    assert_eq!(h.revision(), rev);
    assert!(h.can_redo());
}

#[test]
fn undo_of_a_footprint_modify_that_changes_its_pad_list() {
    let mut b = board_with_footprint();
    let original = b.clone();
    let c = commit(vec![
        Change {
            id: id(1),
            before: b.item(&id(1)).cloned(),
            after: Some(fp(false, &[id(2), id(3), id(4)])),
        },
        Change {
            id: id(4),
            before: None,
            after: Some(pad()),
        },
    ]);
    let mut h = History::default();
    h.commit(&mut b, c).unwrap();
    assert!(b.item(&id(4)).is_some());
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
    assert!(h.redo(&mut b));
    assert!(b.item(&id(4)).is_some());
}

#[test]
fn dropping_a_pad_from_its_footprint_alone_is_refused() {
    let mut b = board_with_footprint();
    let original = b.clone();
    let m = Commit::modify(&b, &id(1), fp(false, &[id(2)])).unwrap();
    let err = apply(&mut b, &m).unwrap_err();
    assert!(
        matches!(err, CommitError::Orphaned { id: e, former_owner } if e == id(3) && former_owner == id(1))
    );
    assert_eq!(b, original);
}

#[test]
fn undo_puts_top_level_items_back_at_their_indices() {
    let mut b = board();
    for n in 1..=5 {
        b.add_item(id(n), fp(false, &[])).unwrap();
    }
    let original = b.clone();
    let mut h = History::default();
    let c = Commit::remove(&b, &id(2)).unwrap();
    h.commit(&mut b, c).unwrap();
    let c = Commit::remove(&b, &id(4)).unwrap();
    h.commit(&mut b, c).unwrap();
    let c = Commit::remove(&b, &id(1)).unwrap();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.children.len(), 2);
    h.undo(&mut b).unwrap();
    h.undo(&mut b).unwrap();
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
}

#[test]
fn removing_several_top_level_items_in_one_commit_and_undoing_restores_the_board() {
    let mut b = board();
    for n in 1..=3 {
        b.add_item(id(n), track(n)).unwrap();
    }
    // A footprint with pads, and a group that names two of the tracks to remove.
    b.add_item(id(10), fp(false, &[id(11), id(12)])).unwrap();
    b.add_owned_item(id(11), pad()).unwrap();
    b.add_owned_item(id(12), pad()).unwrap();
    b.add_item(id(4), track(4)).unwrap();
    b.add_item(id(20), group(vec![id(1), id(4), id(3)]))
        .unwrap();
    b.add_item(id(5), track(5)).unwrap();
    let original = b.clone();

    // Removed out of order, with one ID twice and a pad that the footprint already takes.
    let c = Commit::remove_many(&b, &[id(5), id(1), id(10), id(4), id(1), id(11)]).unwrap();
    let removed = c.changes.iter().filter(|c| c.after.is_none()).count();
    assert_eq!(removed, 6);
    let group_changes = c.changes.iter().filter(|c| c.id == id(20)).count();
    assert_eq!(group_changes, 1);

    let mut h = History::default();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.item(&id(20)), Some(&group(vec![id(3)])));
    assert_eq!(b.children.len(), original.children.len() - 4);
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);

    assert!(matches!(
        Commit::remove_many(&b, &[id(1), id(99)]),
        Err(CommitError::NoSuchItem { id: e }) if e == id(99)
    ));
}

#[test]
fn a_history_can_start_at_a_revision() {
    let mut b = board();
    let mut history = History::starting_at(7);
    assert_eq!(history.revision(), 7);
    assert!(!history.can_undo() && !history.can_redo());
    history.commit(&mut b, add_fp(1)).unwrap();
    assert_eq!(history.revision(), 8);
}

#[test]
fn a_modify_that_changes_what_an_item_owns_is_still_checked() {
    let mut b = board_with_footprint();
    let original = b.clone();
    // Moving it keeps its pads: applied.
    let moved = fp(true, &[id(2), id(3)]);
    let c = Commit::modify(&b, &id(1), moved).unwrap();
    apply(&mut b, &c).unwrap();
    assert!(matches!(b.item(&id(1)), Some(BoardItem::Footprint(f)) if f.locked));
    // Dropping a pad from its list would orphan the pad: refused, board unchanged.
    let mut b = original.clone();
    let dropped = fp(false, &[id(2)]);
    let c = Commit::modify(&b, &id(1), dropped).unwrap();
    let err = apply(&mut b, &c).unwrap_err();
    assert!(matches!(err, CommitError::Orphaned { id: e, .. } if e == id(3)));
    assert_eq!(b, original);
}

#[test]
fn an_empty_commit_leaves_the_revision() {
    let mut b = board();
    let mut h = History::default();
    h.commit(&mut b, Commit::new("nothing", Origin::Server, Vec::new()))
        .unwrap();
    assert_eq!(h.revision(), 0);
    assert!(!h.can_undo());
}

/// A group names its members by arena key. With a second track under another key but with the
/// same file UUID, removing the keyed track still drops it from the group, and a hand-built
/// removal that leaves the group naming it is refused.
#[test]
fn a_group_member_is_its_key_even_when_another_item_has_its_uuid() {
    let mut b = board();
    let track = BoardItem::Track(Track {
        uuid: Some(id(1)),
        ..Track::default()
    });
    b.add_item(id(1), track.clone()).unwrap();
    b.add_item(id(3), track).unwrap();
    b.add_item(id(2), group(vec![id(1)])).unwrap();
    let original = b.clone();

    let alone = commit(vec![Change {
        id: id(1),
        before: b.item(&id(1)).cloned(),
        after: None,
    }]);
    assert!(matches!(
        apply(&mut b, &alone),
        Err(CommitError::StillReferenced { by, .. }) if by == id(2)
    ));
    assert_eq!(b, original);

    let removal = Commit::remove(&b, &id(1)).unwrap();
    apply(&mut b, &removal).unwrap();
    let Some(BoardItem::Group(g)) = b.item(&id(2)) else {
        panic!()
    };
    assert!(g.members.is_empty());
    revert(&mut b, &removal).unwrap();
    assert_eq!(b.item(&id(2)), original.item(&id(2)));
}

/// A board with a 0.3 mm via and a drill chart built for it.
fn board_with_chart() -> (Board, ItemId, ItemId) {
    let mut board = lf_pcb_io::read_board(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")
  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (39 \"User.1\" user))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (uuid \"00000000-0000-0000-0000-0000000000d1\")))",
    )
    .unwrap();
    let via = Kiid::parse("00000000-0000-0000-0000-0000000000d1").unwrap();
    let chart_id = Kiid::parse("00000000-0000-0000-0000-00000000c4a7").unwrap();
    let mut chart = lf_board::DrillChart::default();
    chart.table.set_layer(lf_board::PcbLayerId::USER_1);
    chart.table.uuid = Some(chart_id);
    chart.rebuild_cells(&board);
    board
        .add_item(chart_id, BoardItem::DrillChart(Box::new(chart)))
        .unwrap();
    (board, via, chart_id)
}

fn chart_cell(board: &Board, id: &ItemId, row: i32, col: i32) -> String {
    match board.item(id) {
        Some(BoardItem::DrillChart(c)) => {
            c.table.cell(row, col).unwrap().text_box.text.text.clone()
        }
        _ => panic!("no chart"),
    }
}

/// `OnModify` and `BOARD_COMMIT::Revert`: a commit that changes a hole rebuilds the chart, the
/// rebuilt chart joins the commit, and undo and redo take it back and forth.
#[test]
fn a_commit_rebuilds_generated_tables_and_undo_restores_them() {
    let (mut board, via, chart) = board_with_chart();
    let diameter = |board: &Board| chart_cell(board, &chart, 1, 1);
    assert_eq!(diameter(&board), "0.300 mm");

    let Some(BoardItem::Via(v)) = board.item(&via) else {
        panic!("no via");
    };
    let mut wider = (**v).clone();
    wider.set_drill(400_000);
    let mut history = History::default();
    let edit = Commit::modify(&board, &via, BoardItem::Via(Box::new(wider))).unwrap();
    history.commit(&mut board, edit).unwrap();
    assert_eq!(diameter(&board), "0.400 mm");
    let recorded: Vec<ItemId> = history
        .latest()
        .unwrap()
        .changes
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(recorded, [via, chart]);

    let undone = history.undo(&mut board).unwrap();
    assert_eq!(diameter(&board), "0.300 mm");
    assert!(undone.changes.iter().any(|c| c.id == chart));
    assert!(history.redo(&mut board));
    assert_eq!(diameter(&board), "0.400 mm");
}

/// A track moved by `dx` nanometres.
fn moved(item: &BoardItem, dx: i32) -> BoardItem {
    let mut item = item.clone();
    if let BoardItem::Track(t) = &mut item {
        t.start.x += dx;
        t.end.x += dx;
    }
    item
}

/// What `after` gives joins the commit: an item the commit changed keeps one change, from its
/// first state to its last, and another item is a change of its own. One undo takes back both.
#[test]
fn commit_with_folds_the_extra_changes() {
    let mut b = board();
    b.add_item(id(1), track(1)).unwrap();
    b.add_item(id(2), track(2)).unwrap();
    let original = b.clone();
    let mut history = History::default();
    let edit = Commit::modify(&b, &id(1), moved(&track(1), 1000)).unwrap();
    let mut seen = Vec::new();
    history
        .commit_with(&mut b, edit, |board, ids| {
            seen = ids.to_vec();
            [id(1), id(2)]
                .into_iter()
                .map(|n| {
                    let before = board.item(&n).cloned();
                    let mut after = before.clone().unwrap();
                    after.set_net(Some("A".into()));
                    board.replace_item(&n, after.clone());
                    Change {
                        id: n,
                        before,
                        after: Some(after),
                    }
                })
                .collect()
        })
        .unwrap();
    assert_eq!(seen, [id(1)]);
    let changes = &history.latest().unwrap().changes;
    let ids: Vec<ItemId> = changes.iter().map(|c| c.id).collect();
    assert_eq!(ids, [id(1), id(2)]);
    assert_eq!(changes[0].before.as_ref(), original.item(&id(1)));
    assert_eq!(changes[0].after.as_ref(), b.item(&id(1)));
    assert_eq!(b.item(&id(1)).unwrap().net(), Some("A"));
    assert_eq!(history.revision(), 1);

    let after_edit = b.clone();
    history.undo(&mut b).unwrap();
    assert_eq!(b, original);
    assert!(history.redo(&mut b));
    assert_eq!(b, after_edit);
}

#[test]
fn a_refused_commit_never_calls_after() {
    let mut b = board();
    b.add_item(id(1), track(1)).unwrap();
    let original = b.clone();
    let mut history = History::default();
    // The before is stale: the board's track hasn't moved.
    let stale = commit(vec![Change {
        id: id(1),
        before: Some(moved(&track(1), 5)),
        after: Some(moved(&track(1), 10)),
    }]);
    let mut called = false;
    let err = history
        .commit_with(&mut b, stale, |_, _| {
            called = true;
            Vec::new()
        })
        .unwrap_err();
    assert!(matches!(err, CommitError::StaleBefore { .. }));
    assert!(!called);
    assert_eq!(b, original);
    assert_eq!(history.revision(), 0);
    assert!(!history.can_undo());
}

/// A commit's new nets go on before its items, undo takes them off, and redo puts them back. A
/// refused commit leaves the net list as it was.
#[test]
fn a_commits_new_nets_come_and_go_with_it() {
    let mut b = board();
    b.find_or_add_net("GND");
    let mut history = History::default();
    let track = |net: Option<&str>| {
        BoardItem::Track(Track {
            net: net.map(str::to_string),
            ..Track::default()
        })
    };
    let names = |b: &Board| -> Vec<String> { b.nets.iter().map(|n| n.name.clone()).collect() };
    history
        .commit(
            &mut b,
            commit(vec![Change {
                id: id(1),
                before: None,
                after: Some(track(None)),
            }]),
        )
        .unwrap();
    let set = commit(vec![Change {
        id: id(1),
        before: Some(track(None)),
        after: Some(track(Some("NEW"))),
    }])
    .with_nets_added(vec!["NEW".into()]);
    history.commit(&mut b, set).unwrap();
    assert_eq!(names(&b), ["GND", "NEW"]);
    let inverse = history.undo(&mut b).unwrap();
    assert_eq!(inverse.nets_removed, ["NEW"]);
    assert_eq!(names(&b), ["GND"]);
    assert!(history.redo(&mut b));
    assert_eq!(names(&b), ["GND", "NEW"]);

    // A pad that no footprint lists is refused after the nets went on, and its net doesn't
    // stay.
    let refused = commit(vec![Change {
        id: id(9),
        before: None,
        after: Some(pad()),
    }])
    .with_nets_added(vec!["OTHER".into()]);
    assert!(apply(&mut b, &refused).is_err());
    assert_eq!(names(&b), ["GND", "NEW"]);
}

/// A rename keeps the net's place, a removed net comes back on undo with its chain, and a
/// commit that changes only nets is still a step. A rename onto a taken name is refused.
#[test]
fn renamed_and_removed_nets_come_and_go_with_their_commit() {
    let mut b = board();
    b.find_or_add_net("A");
    b.find_or_add_net("B");
    b.find_or_add_net("C");
    b.nets[2].net_chain = "CH".into();
    let names = |b: &Board| -> Vec<String> { b.nets.iter().map(|n| n.name.clone()).collect() };
    let mut history = History::default();
    let set = commit(Vec::new())
        .with_nets_renamed(vec![("A".into(), "X".into()), ("X".into(), "Y".into())])
        .with_nets_removed(&b, vec!["C".into()]);
    assert!(!set.is_empty());
    history.commit(&mut b, set).unwrap();
    assert_eq!(history.revision(), 1);
    assert_eq!(names(&b), ["Y", "B"]);
    let inverse = history.undo(&mut b).unwrap();
    assert_eq!(inverse.nets_added, ["C"]);
    assert_eq!(
        inverse.nets_renamed,
        [("Y".to_string(), "X".to_string()), ("X".into(), "A".into())]
    );
    assert_eq!(names(&b), ["A", "B", "C"]);
    assert_eq!(b.nets[2].net_chain, "CH");
    assert!(history.redo(&mut b));
    assert_eq!(names(&b), ["Y", "B"]);

    let taken = commit(Vec::new()).with_nets_renamed(vec![("Y".into(), "B".into())]);
    assert_eq!(
        apply(&mut b, &taken),
        Err(CommitError::NetRename {
            from: "Y".into(),
            to: "B".into()
        })
    );
    assert_eq!(names(&b), ["Y", "B"]);
}

/// KiCad's commit leaves a constraint naming an item that goes: a constraint isn't a parent
/// group, so `BOARD_COMMIT::Push` doesn't touch it.
#[test]
fn a_removed_item_stays_named_by_its_constraint() {
    let mut b = board();
    let constraint = BoardItem::Constraint(Box::new(Constraint {
        uuid: Some(id(3)),
        members: vec![ConstraintMember {
            item: id(1),
            anchor: ConstraintAnchor::Whole,
            index: 0,
        }],
        ..Constraint::default()
    }));
    b.add_item(id(1), track(1)).unwrap();
    b.add_item(id(2), track(2)).unwrap();
    b.add_item(id(3), constraint.clone()).unwrap();
    let original = b.clone();
    let c = Commit::remove(&b, &id(1)).unwrap();
    assert!(c.changes.iter().all(|c| c.id != id(3)));
    let mut h = History::default();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.item(&id(3)), Some(&constraint));
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
    // A hand-built removal is accepted too, but a constraint can't take a new member that
    // names nothing.
    h.redo(&mut b);
    let mut dangling = constraint.clone();
    if let BoardItem::Constraint(c) = &mut dangling {
        c.members.push(ConstraintMember {
            item: id(9),
            anchor: ConstraintAnchor::Whole,
            index: 0,
        });
    }
    let m = Commit::modify(&b, &id(3), dangling).unwrap();
    assert!(matches!(
        apply(&mut b, &m),
        Err(CommitError::DanglingMember { uuid, .. }) if uuid == id(9)
    ));
}

/// An undo puts back what the board had: a constraint whose member went before the constraint
/// itself was removed comes back still naming nothing, and so does a revert.
#[test]
fn an_undo_puts_back_a_constraint_naming_an_item_that_went() {
    let mut b = board();
    let constraint = BoardItem::Constraint(Box::new(Constraint {
        uuid: Some(id(3)),
        members: vec![ConstraintMember {
            item: id(1),
            anchor: ConstraintAnchor::Whole,
            index: 0,
        }],
        ..Constraint::default()
    }));
    b.add_item(id(1), track(1)).unwrap();
    b.add_item(id(3), constraint.clone()).unwrap();
    let original = b.clone();
    let mut h = History::default();
    let track_gone = Commit::remove(&b, &id(1)).unwrap();
    h.commit(&mut b, track_gone).unwrap();
    let after_track = b.clone();
    let gone = Commit::remove(&b, &id(3)).unwrap();
    h.commit(&mut b, gone.clone()).unwrap();
    assert!(
        h.undo(&mut b).is_some(),
        "the constraint's removal is undone"
    );
    assert_eq!(b, after_track);
    assert!(h.undo(&mut b).is_some());
    assert_eq!(b, original);

    // The same removal taken back by `revert`, as a refused batch takes back its steps.
    let mut b = after_track.clone();
    apply(&mut b, &gone).unwrap();
    revert(&mut b, &gone).unwrap();
    assert_eq!(b, after_track);
    // A commit that isn't a restore still can't add the constraint naming nothing.
    let mut b = after_track.clone();
    apply(&mut b, &gone).unwrap();
    let back = Commit::add(vec![(id(3), constraint)]);
    assert!(matches!(
        apply(&mut b, &back),
        Err(CommitError::DanglingMember { uuid, .. }) if uuid == id(1)
    ));
}

/// `with_places` records where the removed top-level items sat, so a commit built by hand
/// reverts with them in their places, and not the pads its footprint change owns.
#[test]
fn with_places_puts_removed_items_back() {
    let mut b = board();
    b.add_item(id(1), track(1)).unwrap();
    b.add_item(id(2), track(2)).unwrap();
    b.add_item(id(10), fp(false, &[id(11), id(12)])).unwrap();
    b.add_owned_item(id(11), pad()).unwrap();
    b.add_owned_item(id(12), pad()).unwrap();
    b.add_item(id(3), track(3)).unwrap();
    let original = b.clone();
    let c = commit(vec![
        Change {
            id: id(2),
            before: b.item(&id(2)).cloned(),
            after: None,
        },
        Change {
            id: id(10),
            before: b.item(&id(10)).cloned(),
            after: Some(fp(false, &[id(12)])),
        },
        Change {
            id: id(11),
            before: b.item(&id(11)).cloned(),
            after: None,
        },
        Change {
            id: id(1),
            before: b.item(&id(1)).cloned(),
            after: None,
        },
    ])
    .with_places(&b);
    let mut h = History::default();
    h.commit(&mut b, c).unwrap();
    assert_eq!(b.children.len(), 2);
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
    h.redo(&mut b);
    h.undo(&mut b).unwrap();
    assert_eq!(b, original);
}
