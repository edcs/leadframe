// Ported from KiCad: none (Leadframe's check of the board's owner and member indices)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The owner and member indices a `Board` keeps stay equal to a fresh build through adds,
//! removes, replaces, undos, redos and refused commits.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{
    Board, BoardChild, BoardItem, Constraint, ConstraintAnchor, ConstraintMember, Footprint, Group,
    Header, ItemId, Kiid, Track,
};
use lf_commit::{Change, Commit, History, Origin};
use lf_pcb_io::read_board;

/// Boards with footprints and raw nodes, with groups, and with constraints.
const BOARDS: [&str; 3] = [
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/issue22983/issue22983.kicad_pcb",
    "qa/data/pcbnew/orientation_drc.kicad_pcb",
];

const STEPS: usize = 500;

/// xorshift64, so every run makes the same edits.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// IDs no corpus board uses.
struct Fresh(u32);

impl Fresh {
    fn next(&mut self) -> ItemId {
        let mut b = [0xE7; 16];
        b[12..].copy_from_slice(&self.0.to_be_bytes());
        self.0 += 1;
        Kiid::from_bytes(b)
    }
}

fn top_level(board: &Board) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect()
}

fn any_item(board: &Board, rng: &mut Rng) -> ItemId {
    let count = board.items().count();
    *board.items().nth(rng.below(count)).unwrap().0
}

/// A change to `id` that changes a link the indices follow: what a footprint owns, the members
/// a group, generator or constraint names, or the file UUID. A footprint drops its last pad,
/// which goes too.
fn relink(board: &Board, id: ItemId, fresh: &mut Fresh) -> Vec<Change> {
    let before = board.item(&id).unwrap().clone();
    let mut after = before.clone();
    let mut extra = Vec::new();
    match &mut after {
        BoardItem::Footprint(fp) if !fp.pads.is_empty() => {
            let pad = fp.pads.pop().unwrap();
            extra.push(Change {
                id: pad,
                before: board.item(&pad).cloned(),
                after: None,
            });
        }
        BoardItem::Group(g) if !g.members.is_empty() => {
            g.members.remove(0);
        }
        BoardItem::Generator(g) if !g.members.is_empty() => {
            g.members.remove(0);
        }
        BoardItem::Constraint(c) if !c.members.is_empty() => {
            c.members.remove(0);
        }
        item => item.set_file_uuid(Some(fresh.next())),
    }
    let mut changes = vec![Change {
        id,
        before: Some(before),
        after: Some(after),
    }];
    changes.extend(extra);
    changes
}

#[test]
fn indices_follow_every_edit() {
    for (n, name) in BOARDS.iter().enumerate() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad")
            .join(name);
        let mut board = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // The first check builds the indices; every later one compares them with a new build.
        assert!(board.check_indices());
        let mut history = History::default();
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ n as u64);
        let mut fresh = Fresh(0);
        let mut done = [0usize; 6];
        for step in 0..STEPS {
            let op = rng.below(6);
            let ok = match op {
                // Add a copy of a top-level item. A copied footprint lists its pads a second
                // time, which is refused.
                0 => {
                    let top = top_level(&board);
                    let from = top[rng.below(top.len())];
                    let mut item = board.item(&from).unwrap().clone();
                    let id = fresh.next();
                    item.set_file_uuid(Some(id));
                    history
                        .commit(&mut board, Commit::add(vec![(id, item)]))
                        .is_ok()
                }
                // Add a group, or a constraint, naming top-level items.
                1 => {
                    let top = top_level(&board);
                    let members: Vec<Kiid> = (0..1 + rng.below(3))
                        .map(|_| top[rng.below(top.len())])
                        .collect();
                    let id = fresh.next();
                    let item = if rng.below(2) == 0 {
                        BoardItem::Group(Box::new(Group {
                            uuid: Some(id),
                            members,
                            ..Group::default()
                        }))
                    } else {
                        let members = members
                            .iter()
                            .filter_map(|m| board.item(m).and_then(BoardItem::file_uuid))
                            .map(member)
                            .collect();
                        BoardItem::Constraint(Box::new(Constraint {
                            uuid: Some(id),
                            members,
                            ..Constraint::default()
                        }))
                    };
                    history
                        .commit(&mut board, Commit::add(vec![(id, item)]))
                        .is_ok()
                }
                2 => {
                    let id = any_item(&board, &mut rng);
                    Commit::remove(&board, &id)
                        .and_then(|c| history.commit(&mut board, c))
                        .is_ok()
                }
                3 => {
                    let id = any_item(&board, &mut rng);
                    let changes = relink(&board, id, &mut fresh);
                    let commit = Commit::new("relink", Origin::Server, changes);
                    history.commit(&mut board, commit).is_ok()
                }
                4 => history.undo(&mut board).is_some(),
                _ => history.redo(&mut board),
            };
            if ok {
                done[op] += 1;
            }
            assert!(
                board.check_indices(),
                "{name}: the indices drifted at step {step} (op {op}, applied: {ok})"
            );
        }
        assert!(
            done.iter().all(|&d| d > 0),
            "{name}: every kind of edit should apply at least once: {done:?}"
        );
    }
}

fn member(item: Kiid) -> ConstraintMember {
    ConstraintMember {
        item,
        anchor: ConstraintAnchor::default(),
        index: 0,
    }
}

fn id(n: u8) -> ItemId {
    let mut b = [0; 16];
    b[15] = n;
    Kiid::from_bytes(b)
}

#[test]
fn owners_members_and_positions_are_answered() {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    let track = |n: u8| {
        BoardItem::Track(Track {
            uuid: Some(id(n)),
            ..Track::default()
        })
    };
    board
        .add_item(
            id(1),
            BoardItem::Footprint(Box::new(Footprint {
                pads: vec![id(2)],
                ..Footprint::default()
            })),
        )
        .unwrap();
    board
        .add_owned_item(id(2), BoardItem::Pad(Box::default()))
        .unwrap();
    board.add_item(id(3), track(3)).unwrap();
    // Keyed 4, with the file UUID 14.
    board.add_item(id(4), track(14)).unwrap();
    board
        .add_item(
            id(5),
            BoardItem::Group(Box::new(Group {
                members: vec![id(3), id(4)],
                ..Group::default()
            })),
        )
        .unwrap();
    board
        .add_item(
            id(6),
            BoardItem::Constraint(Box::new(Constraint {
                members: vec![member(id(14))],
                ..Constraint::default()
            })),
        )
        .unwrap();

    assert_eq!(board.owner_of(&id(2)), Some(id(1)));
    assert_eq!(board.owner_of(&id(3)), Some(id(5)));
    assert_eq!(board.owner_of(&id(1)), None);
    assert_eq!(board.naming(&id(3)).collect::<Vec<_>>(), vec![id(5)]);
    assert_eq!(board.naming(&id(4)).collect::<Vec<_>>(), vec![id(5), id(6)]);
    assert_eq!(board.naming(&id(1)).count(), 0);
    assert_eq!(board.child_position(&id(4)), Some(2));
    assert_eq!(board.child_position(&id(2)), None);

    board.remove_item(&id(3));
    assert_eq!(board.child_position(&id(4)), Some(1));
    let mut group = board.item(&id(5)).unwrap().clone();
    if let BoardItem::Group(g) = &mut group {
        g.members = vec![id(4)];
    }
    board.replace_item(&id(5), group);
    assert_eq!(board.owner_of(&id(3)), None);
    assert!(board.check_indices());
}
