// Ported from KiCad: none (Leadframe's checks that the engine keeps its nodes in KiCad's order)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A node's rank stands for KiCad's item order: it decides the order of the search and how
//! nets are numbered. After any run of adds, deletes, replaces, undos and redos made through
//! the history, the engine's nodes are in the order a fresh build gives them, and the engine
//! says the same as that build.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_commit::{Change, Commit, History};
use lf_connectivity::Connectivity;
use lf_geom::Vector2I;
use support::{board, id, track, vendor};

/// A repeatable run of numbers (PCG's multiplier, top bits).
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }
}

/// Fails unless the engine's nodes are in the order of a fresh build's, and the engine, its
/// missing connections worked out, equals that build.
#[track_caller]
fn assert_fresh(board: &Board, c: &Connectivity, context: &str) {
    let mut c = c.clone();
    c.refresh_unconnected(board);
    let fresh = Connectivity::build(board);
    assert_eq!(
        c.node_order(),
        fresh.node_order(),
        "{context}: the nodes are not in a fresh build's order"
    );
    if c != fresh {
        let difference = c.difference(&fresh, board);
        panic!("{context}: the engine differs from a fresh build: {difference:?}");
    }
}

/// Commits as `Document` does: the engine follows the edit and spreads nets, and the items
/// whose net changed join the commit.
fn commit(board: &mut Board, history: &mut History, c: &mut Connectivity, commit: Commit) {
    history
        .commit_with(board, commit, |board, ids| {
            let (spread, old) = c.commit_with_old_nets(board, ids);
            spread
                .into_iter()
                .zip(old)
                .filter_map(|(change, old)| {
                    let after = board.item(&change.id)?.clone();
                    let mut before = after.clone();
                    before.set_net(old);
                    Some(Change {
                        id: change.id,
                        before: Some(before),
                        after: Some(after),
                    })
                })
                .collect()
        })
        .expect("the commit applies");
}

/// The top-level items of one kind, in the board's order.
fn top_level(board: &Board, kind: fn(&BoardItem) -> bool) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .filter(|id| board.item(id).is_some_and(kind))
        .collect()
}

fn is_track_or_via(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_)
    )
}

fn is_copper_part(item: &BoardItem) -> bool {
    matches!(item, BoardItem::Footprint(fp) if !fp.pads.is_empty())
}

fn is_zone(item: &BoardItem) -> bool {
    matches!(item, BoardItem::Zone(_))
}

/// A board, its engine and history, and a run of edits.
struct Run {
    name: &'static str,
    step: usize,
    board: Board,
    engine: Connectivity,
    history: History,
    numbers: Numbers,
    next_id: u32,
    tally: std::collections::BTreeMap<&'static str, usize>,
}

impl Run {
    fn context(&self, what: &str) -> String {
        format!("{}, step {}: {what}", self.name, self.step)
    }

    fn new_id(&mut self) -> ItemId {
        loop {
            self.next_id += 1;
            let id = id(self.next_id);
            if self.board.item(&id).is_none() {
                return id;
            }
        }
    }

    /// An item of one kind on the board now.
    fn pick(&mut self, kind: fn(&BoardItem) -> bool) -> Option<ItemId> {
        let here = top_level(&self.board, kind);
        let at = self.numbers.below(here.len());
        here.get(at).copied()
    }

    /// A little offset, up to a millimetre each way.
    fn offset(&mut self) -> Vector2I {
        let mut d = || (self.numbers.below(2_000_001) as i32) - 1_000_000;
        Vector2I::new(d(), d())
    }

    /// A copy of a top-level item under new IDs, with all it owns that has copper or a field,
    /// moved a little now and then.
    fn copy(&mut self, from: ItemId) -> Vec<(ItemId, BoardItem)> {
        let by = if self.numbers.below(2) == 0 {
            self.offset()
        } else {
            Vector2I::default()
        };
        let moved = self.board.moved_copies(&[from], by).unwrap_or_default();
        let fresh = |id: &ItemId| moved.iter().find(|(m, _)| m == id).map(|(_, i)| i.clone());
        let mut item = fresh(&from).unwrap_or_else(|| self.board.item(&from).cloned().unwrap());
        let mut owned = Vec::new();
        if let BoardItem::Footprint(fp) = &mut item {
            for list in [&mut fp.fields, &mut fp.drawings, &mut fp.pads] {
                for child in list.iter_mut() {
                    let copy =
                        fresh(child).unwrap_or_else(|| self.board.item(child).cloned().unwrap());
                    *child = self.new_id();
                    owned.push((*child, copy));
                }
            }
            fp.zones.clear();
            fp.points.clear();
            fp.groups.clear();
            fp.constraints.clear();
        }
        let id = self.new_id();
        item.set_file_uuid(Some(id));
        owned.push((id, item));
        owned
    }

    /// One step: an add at the end of the list, a delete, a replace, an undo or a redo.
    fn step(&mut self) {
        self.step += 1;
        let what = match self.numbers.below(12) {
            0..=2 => {
                let (what, from) = match self.numbers.below(4) {
                    0 => ("add a copy of a part", self.pick(is_copper_part)),
                    1 => ("add a copy of a zone", self.pick(is_zone)),
                    _ => ("add a copy of a track or via", self.pick(is_track_or_via)),
                };
                let Some(from) = from else { return };
                let items = self.copy(from);
                self.commit(Commit::add(items));
                what
            }
            3..=4 => {
                let (what, id) = match self.numbers.below(4) {
                    0 => ("delete a part", self.pick(is_copper_part)),
                    1 => ("delete a zone", self.pick(is_zone)),
                    _ => ("delete a track or via", self.pick(is_track_or_via)),
                };
                let Some(id) = id else { return };
                let commit = Commit::remove(&self.board, &id).unwrap();
                self.commit(commit);
                what
            }
            5..=6 => {
                let id = match self.numbers.below(3) {
                    0 => self.pick(is_copper_part),
                    _ => self.pick(is_track_or_via),
                };
                let Some(id) = id else { return };
                if self.numbers.below(2) == 0 {
                    // Taken away and a copy added in one commit, which ends the list.
                    let mut commit = Commit::remove(&self.board, &id).unwrap();
                    let added = Commit::add(self.copy(id));
                    commit.changes.extend(added.changes);
                    self.commit(commit);
                    "replace an item with a copy"
                } else {
                    let by = self.offset();
                    let Ok(moved) = self.board.moved_copies(&[id], by) else {
                        return;
                    };
                    let changes = moved
                        .into_iter()
                        .map(|(id, after)| Change {
                            id,
                            before: self.board.item(&id).cloned(),
                            after: Some(after),
                        })
                        .collect();
                    self.commit(Commit::new("move", Default::default(), changes));
                    "replace an item with itself moved"
                }
            }
            7..=8 => {
                let Some(inverse) = self.history.undo(&mut self.board) else {
                    return;
                };
                let ids: Vec<ItemId> = inverse.changes.iter().map(|c| c.id).collect();
                self.engine.update(&self.board, &ids);
                "undo"
            }
            _ => {
                if !self.history.redo(&mut self.board) {
                    return;
                }
                let latest = self.history.latest().unwrap();
                let ids: Vec<ItemId> = latest.changes.iter().map(|c| c.id).collect();
                self.engine.update(&self.board, &ids);
                "redo"
            }
        };
        *self.tally.entry(what).or_default() += 1;
        let context = self.context(what);
        assert_fresh(&self.board, &self.engine, &context);
    }

    fn commit(&mut self, commit: Commit) {
        let Run {
            board,
            history,
            engine,
            ..
        } = self;
        self::commit(board, history, engine, commit);
    }
}

fn run_board(name: &'static str, path: &str, seed: u64) {
    const STEPS: usize = 300;
    let mut board = vendor(path);
    let (engine, _) = Connectivity::load_on(&mut board, 2);
    let mut run = Run {
        name,
        step: 0,
        board,
        engine,
        history: History::default(),
        numbers: Numbers(seed),
        next_id: 3_000_000_000,
        tally: Default::default(),
    };
    assert_fresh(&run.board, &run.engine, &run.context("after the load"));
    while run.tally.values().sum::<usize>() < STEPS {
        run.step();
    }
    for what in ["add", "delete", "replace", "undo", "redo"] {
        let done: usize = run
            .tally
            .iter()
            .filter(|(kind, _)| kind.starts_with(what))
            .map(|(_, n)| n)
            .sum();
        assert!(done >= 10, "{name}: only {done} steps that {what}");
    }
}

#[test]
fn ranks_match_a_fresh_rerank_after_every_edit_on_pic_programmer() {
    run_board(
        "pic_programmer",
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        0x5EED,
    );
}

#[test]
fn ranks_match_a_fresh_rerank_after_every_edit_on_issue24312() {
    run_board(
        "issue24312",
        "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
        0x5EED + 1,
    );
}

#[test]
fn ranks_match_a_fresh_rerank_after_every_edit_on_issue22267() {
    run_board(
        "issue22267",
        "qa/data/pcbnew/issue22267.kicad_pcb",
        0x5EED + 2,
    );
}

/// Item after item put between the same two, each just after the first, until no rank is left
/// between them and every node is ranked again.
#[test]
fn ranks_are_worked_out_again_when_none_is_left_between_two_items() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "B"),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    for n in 0..80 {
        let item = support::board(&[track(100 + n, (5.0, -1.0), (5.0, 6.0), "F.Cu", "")])
            .items()
            .next()
            .map(|(_, item)| item.clone())
            .unwrap();
        b.add_item(id(100 + n), item).unwrap();
        let child = b.children.pop().unwrap();
        b.children.insert(1, child);
        c.commit(&mut b, &[id(100 + n)]);
        assert_fresh(&b, &c, &format!("after insert {n}"));
    }
    assert!(c.full_reranks() >= 1, "every node was never ranked again");
}

/// A long run of tracks taken away in one commit and put back by its undo shares the gap
/// between its neighbours, so no node is ranked again.
#[test]
fn putting_back_a_long_run_ranks_only_the_run() {
    const RUN: u32 = 200;
    let tracks: Vec<String> = (0..RUN + 2)
        .map(|n| {
            let y = f64::from(n) * 0.5;
            track(1 + n, (0.0, y), (10.0, y), "F.Cu", "A")
        })
        .collect();
    let mut b = board(&tracks);
    let (mut c, _) = Connectivity::load(&mut b);
    let mut history = History::default();
    let run: Vec<ItemId> = (2..RUN + 2).map(id).collect();
    let remove = Commit::remove_many(&b, &run).unwrap();
    commit(&mut b, &mut history, &mut c, remove);
    assert_fresh(&b, &c, "after the run was taken away");
    let inverse = history.undo(&mut b).unwrap();
    let ids: Vec<ItemId> = inverse.changes.iter().map(|c| c.id).collect();
    c.update(&b, &ids);
    assert_fresh(&b, &c, "after the run was put back");
    assert_eq!(c.full_reranks(), 0, "every node was ranked again");
}
