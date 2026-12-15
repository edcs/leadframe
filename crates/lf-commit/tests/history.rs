// Ported from KiCad: none (tests of the commit and history API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::{Board, BoardChild, BoardItem, Footprint, Group, Header, ItemId, Kiid, Track};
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
    assert!(h.redo(&mut b).is_some());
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
    assert!(h.redo(&mut b).is_none());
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
    h.redo(&mut b).unwrap();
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

    let alone = Commit::remove(&b, &id(1)).unwrap();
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
