// Ported from KiCad: qa/tests/pcbnew/test_generator_load_save.cpp (GeneratorLoading), qa/tests/pcbnew/test_group_load_save.cpp (GroupsLoadSave), qa/tests/pcbnew/group_saveload.cpp (HealthyGroups, SingleMemberGroupsSaved, InvalidGroups as a read of a cycle), qa/tests/pcbnew/test_tuning_pattern_layer.cpp (SetLayerPropagatesToMemberTracks), qa/tests/pcbnew/constraints/test_constraint_serialization.cpp (RoundTrip, VertexIndexRoundTrip, VertexIndexValidation, MissingShapeMemberPreservedAsError) @ 717864d
// Deliberate differences: the KiCad tests build items in memory, save them and load them back; these build the file text, read it, write it and read it again. Not ported: DeepCloneGroupMembership, DeepCloneNestedGeneratorMembership and DeepDuplicateGeneratorMembersAreDeepCopied (the model has no clone or duplicate of items), RecoverBaselineFollowsMovedLayer (needs the PNS router), AppendRemapsConstraintMembers (the reader has no append mode), and the GroupsSanityCheck call of InvalidGroups, which builds the cycle in memory: a read refuses the link that would close one, as KiCad's does, so the reads below check which links remain, and the sanity check's own unit tests sit beside it.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{BoardChild, BoardItem};
use lf_pcb_io::{read_board, write_board};

fn boards_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

fn demo_boards() -> Vec<PathBuf> {
    let mut boards = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos"),
        &mut boards,
    );
    boards.sort();
    boards
}

const HEADER: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n";

fn roundtrip(body: &str) -> String {
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    write_board(&board).unwrap()
}

/// Groups, generators, constraints, points and targets are typed on every demo board: none of
/// them is a raw node, at the top level or inside a footprint.
#[test]
fn groups_generators_constraints_points_targets_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut groups, mut points, mut targets) = (0, 0, 0);
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                let head = node.head().unwrap_or("");
                assert!(
                    !matches!(
                        head,
                        "group" | "generated" | "constraint" | "point" | "target"
                    ),
                    "{}: `{head}` is still a raw node",
                    path.display()
                );
            }
        }
        for (_, item) in board.items() {
            match item {
                BoardItem::Group(_) => groups += 1,
                BoardItem::Point(_) => points += 1,
                BoardItem::Target(_) => targets += 1,
                BoardItem::Footprint(fp) => {
                    for (_, node) in &fp.raw {
                        let head = node.head().unwrap_or("");
                        assert!(
                            !matches!(head, "group" | "constraint" | "point"),
                            "{}: footprint keeps `{head}` raw",
                            path.display()
                        );
                    }
                }
                _ => {}
            }
        }
    }
    assert!(
        groups + points + targets > 0,
        "{groups} groups, {points} points, {targets} targets"
    );
}

/// `resolveGroups` drops a member no item answers to, and a group left with none isn't written.
#[test]
fn group_members_are_resolved_and_empty_groups_are_not_written() {
    let out = roundtrip(
        "(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"g\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-0000000000ff\"))\n\
         (group \"empty\" (uuid \"00000000-0000-0000-0000-0000000000a2\") (members \"00000000-0000-0000-0000-0000000000fe\"))\n",
    );
    assert!(out.contains("(group \"g\""));
    assert!(out.contains("\"00000000-0000-0000-0000-000000000001\""));
    assert!(!out.contains("0000000000ff"));
    assert!(!out.contains("empty"));
}

/// `format` writes `IsLocked()`, which asks the parent group: the members of a locked group, at
/// any depth, are written locked, as `kicad-cli pcb upgrade` writes this board. A replica keeps
/// each item's own lock.
#[test]
fn a_locked_groups_members_are_written_locked() {
    let text = format!(
        "{HEADER}(gr_line (start 0 0) (end 1 1) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (gr_line (start 0 0) (end 2 2) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
         (gr_line (start 0 0) (end 3 3) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000003\"))\n\
         (group \"inner\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"outer\" (uuid \"00000000-0000-0000-0000-0000000000a2\") (locked yes) (members \"00000000-0000-0000-0000-0000000000a1\" \"00000000-0000-0000-0000-000000000002\")))"
    );
    let board = read_board(&text).unwrap();
    let locked_items = |out: &str| -> Vec<String> {
        let mut found = Vec::new();
        for item in out.split("\n\t(").skip(1) {
            if item.contains("(locked yes)") {
                found.push(item.lines().next().unwrap().to_string());
            }
        }
        found
    };
    let saved = write_board(&board).unwrap();
    assert_eq!(
        locked_items(&saved),
        ["gr_line", "gr_line", "group \"inner\"", "group \"outer\""],
        "{saved}"
    );
    let replica = lf_pcb_io::write_board_transport(&board).unwrap();
    assert_eq!(locked_items(&replica), ["group \"outer\""], "{replica}");
}

/// An item belongs to one group: a later group takes it from an earlier one.
#[test]
fn an_item_is_in_one_group() {
    let out = roundtrip(
        "(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"first\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"second\" (uuid \"00000000-0000-0000-0000-0000000000a2\") (members \"00000000-0000-0000-0000-000000000001\"))\n",
    );
    assert!(out.contains("(group \"second\""));
    assert!(!out.contains("(group \"first\""));
}

/// A point is written with the default size and layer left explicit, and a target with its
/// shape, as KiCad writes them.
#[test]
fn point_and_target_roundtrip() {
    let out = roundtrip(
        "(point (at 1 2) (size 0.5) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (target x (at 3 4) (size 5) (width 0.1) (layer \"Edge.Cuts\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n",
    );
    assert!(out.contains("(point"));
    assert!(out.contains("(target x"));
    assert!(out.contains("(width 0.1)"));
}

/// A constraint whose member no item answers to keeps it, and one with no members isn't
/// written.
#[test]
fn constraints_keep_dangling_members() {
    let out = roundtrip(
        "(constraint (type fixed_length) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"00000000-0000-0000-0000-0000000000ff\" start)) (value 2.5))\n\
         (constraint (type coincident) (uuid \"00000000-0000-0000-0000-0000000000c2\") (members))\n",
    );
    assert!(out.contains("(type fixed_length)"));
    assert!(out.contains("(value 2.5)"));
    assert!(!out.contains("coincident"));
}

/// A tuning pattern with no members is a ghost old versions could save, and is dropped; a
/// generator of an unknown type is an error.
#[test]
fn ghost_generators_are_dropped_and_unknown_types_refused() {
    let out = roundtrip(
        "(generated (uuid \"00000000-0000-0000-0000-0000000000d1\") (type tuning_pattern) (name \"x\") (layer \"F.Cu\") (members))\n",
    );
    assert!(!out.contains("generated"));
    let bad = read_board(&format!(
        "{HEADER}(generated (uuid \"00000000-0000-0000-0000-0000000000d1\") (type nonsense) (layer \"F.Cu\") (members \"00000000-0000-0000-0000-000000000001\"))\n)"
    ));
    assert!(bad.is_err());
}

/// An item the model still keeps as a raw node (a dimension in the format before 6.0 here) can
/// be a group member, as in KiCad, where it is an item like any other.
#[test]
fn a_group_keeps_a_member_that_is_a_raw_node() {
    let board = read_board(&format!(
        "{HEADER}(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (dimension 5 (width 0.15) (layer \"Dwgs.User\") (tstamp \"00000000-0000-0000-0000-000000000002\") (gr_text \"5.0 mm\" (at 1 2) (layer \"Dwgs.User\") (effects (font (size 1 1) (thickness 0.15)))) (feature1 (pts (xy 0 0) (xy 0 1))) (feature2 (pts (xy 5 0) (xy 5 1))))\n\
         (group \"g\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-000000000002\" \"00000000-0000-0000-0000-0000000000ff\"))\n)"
    ))
    .unwrap();
    assert_eq!(board.raw_node_count(), 1, "the legacy dimension stays raw");
    let out = write_board(&board).unwrap();
    assert!(out.contains("(members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-000000000002\")"));
    let group = board
        .items()
        .find_map(|(_, i)| match i {
            BoardItem::Group(g) => Some(g.members.clone()),
            _ => None,
        })
        .unwrap();
    let ids: Vec<String> = group.iter().map(|m| m.as_string()).collect();
    assert_eq!(
        ids,
        [
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000002"
        ]
    );
}

const CHAIN_BOARD: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n\
    (footprint \"R\" (layer \"F.Cu\") (at 0 0)\n\
      (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"a\") (uuid \"00000000-0000-0000-0000-0000000000b1\")))\n\
    (net_chains (net_chain (name \"C\") (members (net \"a\")) (terminal_pad \"00000000-0000-0000-0000-0000000000b1\")))\n\
    )";

/// KiCad rebuilds the net list after every load, which clears the resolved terminal pads, so a
/// loaded board saves without `terminal_pad`; the UUIDs stay in the model, and pads set in this
/// session are written.
#[test]
fn terminal_pads_are_dropped_after_a_read_and_written_once_set() {
    let mut board = read_board(CHAIN_BOARD).unwrap();
    assert_eq!(
        board.nets[0].terminal_pad_uuids_text(),
        ["00000000-0000-0000-0000-0000000000b1", ""]
    );
    let out = write_board(&board).unwrap();
    assert!(out.contains("(net_chain"));
    assert!(!out.contains("terminal_pad"));
    board.nets[0].terminal_pads_set = true;
    assert!(
        write_board(&board)
            .unwrap()
            .contains("(terminal_pad \"00000000-0000-0000-0000-0000000000b1\")")
    );
}

fn vendor_board(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Reads, checks, writes, reads the written text and checks again, as `LoadAndTestBoardFile`.
fn load_save_check(name: &str, version: u32, check: impl Fn(&lf_board::Board)) {
    let board = read_board(&vendor_board(name)).unwrap();
    assert_eq!(board.header.version, version);
    check(&board);
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    check(&again);
}

#[test]
fn generator_loading() {
    for (name, version) in [
        ("tuning_generators_load_save.kicad_pcb", 20231231),
        ("tuning_generators_load_save_v20231212.kicad_pcb", 20231212),
    ] {
        load_save_check(name, version, |board| {
            let wanted = lf_board::Kiid::parse("4f22a815-3048-42b3-86fa-eb71720d35ae").unwrap();
            let generator = board
                .items()
                .find_map(|(_, i)| match i {
                    BoardItem::Generator(g) if g.uuid == Some(wanted) => Some(g),
                    _ => None,
                })
                .expect("the generator is on the board");
            assert!(!generator.locked);
            assert_eq!(generator.name(), "Tuning Pattern");
            assert_eq!(generator.members.len(), 47);
        });
    }
}

#[test]
fn groups_load_save() {
    for (name, version) in [
        ("groups_load_save.kicad_pcb", 20231231),
        ("groups_load_save_v20231212.kicad_pcb", 20231212),
    ] {
        load_save_check(name, version, |board| {
            let wanted = lf_board::Kiid::parse("a78cc65c-451e-451e-9147-4460cc669685").unwrap();
            let group = board
                .items()
                .find_map(|(_, i)| match i {
                    BoardItem::Group(g) if g.uuid == Some(wanted) => Some(g),
                    _ => None,
                })
                .expect("the group is on the board");
            assert!(group.locked);
            assert_eq!(group.name, "GroupName");
            assert_eq!(group.members.len(), 2);
        });
    }
}

/// `SetLayerPropagatesToMemberTracks`: moving the pattern moves its member tracks.
#[test]
fn tuning_pattern_layer_follows_to_member_tracks() {
    let mut board = read_board(&vendor_board("issue17971/issue17971.kicad_pcb")).unwrap();
    let wanted = lf_board::Kiid::parse("24d674f0-f4fd-411b-8bf7-cc6e9297d826").unwrap();
    let key = board
        .items()
        .find_map(|(k, i)| match i {
            BoardItem::Generator(g) if g.uuid == Some(wanted) => Some(*k),
            _ => None,
        })
        .unwrap();
    let layer = |board: &lf_board::Board| match board.item(&key) {
        Some(BoardItem::Generator(g)) => g.layer,
        _ => unreachable!(),
    };
    assert_eq!(layer(&board), lf_board::PcbLayerId::B_CU);
    let in2 = lf_board::PcbLayerId(6);
    assert!(board.set_generator_layer(&key, in2));
    assert_eq!(layer(&board), in2);
    let Some(BoardItem::Generator(g)) = board.item(&key) else {
        unreachable!()
    };
    let mut tracks = 0;
    for member in &g.members {
        let id = board.resolve_uuid(member).unwrap();
        match board.item(&id) {
            Some(BoardItem::Track(t)) => {
                tracks += 1;
                assert_eq!(t.layer, in2);
            }
            Some(BoardItem::Arc(a)) => {
                tracks += 1;
                assert_eq!(a.track.layer, in2);
            }
            _ => {}
        }
    }
    assert!(tracks > 0);
}

// `group_saveload.cpp`'s candidates: nine texts, then the groups in spec order.
fn text_uuid(n: usize) -> String {
    format!("00000000-0000-0000-0000-0000000001{n:02}")
}
fn group_uuid(n: usize) -> String {
    format!("00000000-0000-0000-0000-0000000002{n:02}")
}

/// A board with the nine texts and the groups of `spec`: each entry is a member list, where
/// `T(n)` is text n and `G(n)` is group n. The fourth and later groups are named `group-n`.
#[derive(Clone, Copy, Debug)]
enum M {
    T(usize),
    G(usize),
}

fn spec_board(spec: &[&[M]]) -> String {
    let mut body = String::new();
    for n in 0..9 {
        body.push_str(&format!(
            "(gr_text \"some text-{n}\" (at 0 0) (layer \"F.SilkS\") (uuid \"{}\") (effects (font (size 1 1) (thickness 0.15))))\n",
            text_uuid(n)
        ));
    }
    for (n, members) in spec.iter().enumerate() {
        let ids: Vec<String> = members
            .iter()
            .map(|m| match m {
                M::T(t) => format!("\"{}\"", text_uuid(*t)),
                M::G(g) => format!("\"{}\"", group_uuid(*g)),
            })
            .collect();
        let name = if n >= 3 {
            format!("group-{n}")
        } else {
            String::new()
        };
        body.push_str(&format!(
            "(group \"{name}\" (uuid \"{}\") (members {}))\n",
            group_uuid(n),
            ids.join(" ")
        ));
    }
    format!("{HEADER}{body})")
}

fn groups_of(board: &lf_board::Board) -> Vec<(String, String, Vec<String>)> {
    let mut out: Vec<_> = board
        .items()
        .filter_map(|(_, i)| match i {
            BoardItem::Group(g) => {
                let mut m: Vec<String> = g.members.iter().map(|k| k.as_string()).collect();
                m.sort();
                Some((g.uuid.unwrap().as_string(), g.name.clone(), m))
            }
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// `HealthyGroups`: the groups read from a file come back unchanged after a write and a read.
#[test]
fn healthy_groups() {
    use M::{G, T};
    let cases: Vec<Vec<&[M]>> = vec![
        vec![],
        vec![&[T(0), T(1)]],
        vec![&[T(0), T(1)], &[T(2), T(3)]],
        vec![&[T(0), T(1)], &[T(2), G(0)]],
        vec![&[T(0), T(1), G(1)], &[T(2), T(3)], &[T(4), G(0)]],
        vec![&[T(0), T(1)], &[T(2), T(3)], &[G(1), G(0)]],
        vec![&[T(0), T(1)], &[T(2), T(3)], &[T(4), G(3)], &[T(5), T(6)]],
    ];
    for spec in cases {
        let board = read_board(&spec_board(&spec)).unwrap();
        let groups = groups_of(&board);
        assert_eq!(groups.len(), spec.len());
        for (g, members) in groups.iter().zip(&spec) {
            assert_eq!(g.2.len(), members.len(), "{spec:?}");
        }
        let again = read_board(&write_board(&board).unwrap()).unwrap();
        assert_eq!(groups_of(&again), groups);
    }
}

/// `SingleMemberGroupsSaved`.
#[test]
fn single_member_groups_are_saved() {
    use M::T;
    let board = read_board(&spec_board(&[&[T(0)]])).unwrap();
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    assert_eq!(groups_of(&again).len(), 1);
}

/// `InvalidGroups`: two groups holding each other make a cycle, which the reader refuses to
/// build, so no group ends up inside itself.
#[test]
fn group_cycles_are_not_built() {
    use M::{G, T};
    let board = read_board(&spec_board(&[&[T(0), G(1)], &[T(2), G(0)]])).unwrap();
    let groups = groups_of(&board);
    let g0: Vec<_> = groups.iter().filter(|g| g.0 == group_uuid(0)).collect();
    let g1: Vec<_> = groups.iter().filter(|g| g.0 == group_uuid(1)).collect();
    let holds = |g: &[&(String, String, Vec<String>)], other: usize| {
        g.iter().any(|g| g.2.contains(&group_uuid(other)))
    };
    assert!(!(holds(&g0, 1) && holds(&g1, 0)));
}

/// A loop of three groups and a group that lists itself: as in kicad-cli's output for the same
/// file, the link that would close each loop is left out and every group stays.
#[test]
fn longer_group_cycles_and_self_cycles_lose_the_closing_link() {
    use M::{G, T};
    let board = read_board(&spec_board(&[
        &[T(0), G(1)],
        &[T(1), G(2)],
        &[T(2), G(0)],
        &[T(3), G(3)],
    ]))
    .unwrap();
    let mut want = vec![
        (
            group_uuid(0),
            String::new(),
            vec![text_uuid(0), group_uuid(1)],
        ),
        (
            group_uuid(1),
            String::new(),
            vec![text_uuid(1), group_uuid(2)],
        ),
        (group_uuid(2), String::new(), vec![text_uuid(2)]),
        (group_uuid(3), "group-3".to_string(), vec![text_uuid(3)]),
    ];
    for g in &mut want {
        g.2.sort();
    }
    assert_eq!(groups_of(&board), want);
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    assert_eq!(groups_of(&again), want);
}

/// A tuning pattern's numeric `side` never overrides `initial_side`: KiCad's `get_to` can't
/// turn the number into its side enum, and kicad-cli writes `initial_side` as if `side` were
/// absent.
#[test]
fn a_numeric_side_leaves_the_initial_side() {
    let pattern = |n: usize, props: &str| {
        format!(
            "(segment (start 0 {n}) (end 10 {n}) (width 0.2) (layer \"F.Cu\") (net 0) (uuid \"00000000-0000-0000-0000-00000000000{n}\"))\n\
             (generated (uuid \"00000000-0000-0000-0000-0000000000d{n}\") (type tuning_pattern) (name \"Tuning Pattern\") (layer \"F.Cu\") {props} (members \"00000000-0000-0000-0000-00000000000{n}\"))\n"
        )
    };
    let out = roundtrip(&format!(
        "{}{}{}{}",
        pattern(1, "(side 1) (initial_side \"left\")"),
        pattern(2, "(side -1)"),
        pattern(3, "(initial_side \"right\") (side 0)"),
        pattern(4, "(side 1)"),
    ));
    let sides: Vec<&str> = out
        .lines()
        .filter_map(|l| l.trim().strip_prefix("(initial_side "))
        .collect();
    assert_eq!(
        sides,
        ["\"left\")", "\"default\")", "\"right\")", "\"default\")"]
    );
    assert!(!out.contains("(side "));
}

fn constraint_board(constraints: &str) -> String {
    format!(
        "{HEADER}(gr_line (start 0 0) (end 10 0) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000000a\"))\n\
         (gr_line (start 0 5) (end 8 6) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000000b\"))\n{constraints})"
    )
}

const A: &str = "00000000-0000-0000-0000-00000000000a";
const B: &str = "00000000-0000-0000-0000-00000000000b";

fn constraints_of(board: &lf_board::Board) -> Vec<lf_board::Constraint> {
    let mut v: Vec<_> = board
        .items()
        .filter_map(|(_, i)| match i {
            BoardItem::Constraint(c) => Some((**c).clone()),
            _ => None,
        })
        .collect();
    v.sort_by_key(|c| c.uuid);
    v
}

fn find(cs: &[lf_board::Constraint], t: lf_board::ConstraintType) -> &lf_board::Constraint {
    cs.iter().find(|c| c.constraint_type == t).unwrap()
}

/// `RoundTrip`.
#[test]
fn constraints_round_trip() {
    use lf_board::{ConstraintAnchor as An, ConstraintType as Ty};
    let text = constraint_board(&format!(
        "(constraint (type parallel) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"{A}\" whole) (member \"{B}\" whole)))\n\
         (constraint (type fixed_length) (uuid \"00000000-0000-0000-0000-0000000000c2\") (members (member \"{A}\" start) (member \"{A}\" end)) (value 10) (driving no))\n"
    ));
    let board = read_board(&text).unwrap();
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    let cs = constraints_of(&again);
    assert_eq!(cs.len(), 2);
    let par = find(&cs, Ty::Parallel);
    assert_eq!(par.members.len(), 2);
    assert_eq!(par.members[0].anchor, An::Whole);
    assert_eq!(par.members[0].item.as_string(), A);
    assert_eq!(par.members[1].item.as_string(), B);
    assert!(par.driving);
    assert!(par.value.is_none());
    let dim = find(&cs, Ty::FixedLength);
    assert_eq!(dim.members[0].anchor, An::Start);
    assert_eq!(dim.members[1].anchor, An::End);
    assert!(!dim.driving);
    // The value is in internal units, written in mm.
    assert!((dim.value.unwrap() - 10_000_000.0).abs() < 1e-6);
}

/// `VertexIndexRoundTrip`.
#[test]
fn vertex_index_round_trips() {
    use lf_board::{ConstraintAnchor as An, ConstraintType as Ty};
    let text = constraint_board(&format!(
        "(constraint (type coincident) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"{A}\" vertex 1) (member \"{B}\" vertex 7)))\n\
         (constraint (type horizontal) (uuid \"00000000-0000-0000-0000-0000000000c2\") (members (member \"{A}\" start)))\n"
    ));
    let out = write_board(&read_board(&text).unwrap()).unwrap();
    assert!(out.contains(&format!("(member \"{A}\" vertex 1)")));
    assert!(!out.contains("start 1") && !out.contains("start -1"));
    let cs = constraints_of(&read_board(&out).unwrap());
    let c = find(&cs, Ty::Coincident);
    assert_eq!(c.members[0].anchor, An::Vertex);
    assert_eq!(c.members[0].index, 1);
    assert_eq!(c.members[1].index, 7);
    let d = find(&cs, Ty::Horizontal);
    assert_eq!(d.members[0].anchor, An::Start);
    assert_eq!(d.members[0].index, -1);
}

/// `VertexIndexValidation`.
#[test]
fn vertex_index_is_validated() {
    use lf_board::ConstraintAnchor as An;
    let variant = |member: &str| {
        read_board(&constraint_board(&format!(
            "(constraint (type horizontal) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"{A}\" {member})))\n"
        )))
    };
    let board = variant("vertex").unwrap();
    let cs = constraints_of(&board);
    assert_eq!(cs[0].members[0].anchor, An::Vertex);
    assert_eq!(cs[0].members[0].index, -1);
    assert!(variant("start 4").is_err());
    assert!(variant("vertex garbage").is_err());
}

/// `MissingShapeMemberPreservedAsError`.
#[test]
fn a_member_naming_no_item_is_kept() {
    let dangling = "00000000-0000-0000-0000-0000000000ff";
    let text = constraint_board(&format!(
        "(constraint (type coincident) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"{A}\" end) (member \"{dangling}\" start)))\n"
    ));
    let again = read_board(&write_board(&read_board(&text).unwrap()).unwrap()).unwrap();
    let cs = constraints_of(&again);
    assert_eq!(cs.len(), 1);
    let items: Vec<String> = cs[0].members.iter().map(|m| m.item.as_string()).collect();
    assert!(items.contains(&A.to_string()));
    assert!(items.contains(&dangling.to_string()));
}

/// Two lines share a UUID, so the reader keys the second elsewhere. A group naming that UUID
/// holds the first line by its key alone: once that line is gone, the group neither takes the
/// second line's layer nor writes it as a member, as a replica keyed the same way sees it.
#[test]
fn a_member_resolves_by_its_exact_key_after_a_load() {
    let uuid = "00000000-0000-0000-0000-0000000000c1";
    let body = format!(
        "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\"))\n\
         (gr_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"{uuid}\"))\n\
         (gr_line (start 0 1) (end 1 1) (stroke (width 0.1) (type solid)) (layer \"B.SilkS\") (uuid \"{uuid}\"))\n\
         (group \"\" (uuid \"00000000-0000-0000-0000-0000000000c2\") (members \"{uuid}\"))\n"
    );
    let mut board = read_board(&format!("{HEADER}{body})")).unwrap();
    let key = lf_board::Kiid::parse(uuid).unwrap();
    let group = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000c2").unwrap();
    let lines: Vec<_> = board
        .items()
        .filter(|(_, i)| matches!(i, BoardItem::Shape(_)))
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(lines.len(), 2);
    assert!(lines.contains(&key));
    let set = board.item_layer_set(&group);
    assert!(set.contains(lf_board::PcbLayerId::F_SILKS));
    assert!(!set.contains(lf_board::PcbLayerId::B_SILKS));

    board.remove_item(&key);
    assert!(
        !board
            .item_layer_set(&group)
            .contains(lf_board::PcbLayerId::B_SILKS)
    );
    // A group with no member left isn't written.
    assert!(!write_board(&board).unwrap().contains("(group"));
}

/// A generator's members are arena keys, as a group's are: a save writes the member's file
/// UUID, and a transport write keeps the key.
#[test]
fn a_generator_writes_its_members_file_uuids() {
    let uuid = "00000000-0000-0000-0000-0000000000e1";
    let body = format!(
        "(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (uuid \"{uuid}\"))\n\
         (generated (uuid \"00000000-0000-0000-0000-0000000000e2\") (type tuning_pattern) (name \"x\") (layer \"F.Cu\") (members \"{uuid}\"))\n"
    );
    let mut board = read_board(&format!("{HEADER}{body})")).unwrap();
    let file_uuid = lf_board::Kiid::parse(uuid).unwrap();
    let generator = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000e2").unwrap();
    // Move the track to a key of its own, keeping its file UUID.
    let key = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000e3").unwrap();
    let track = board.remove_item(&file_uuid).unwrap();
    board.add_item(key, track).unwrap();
    let Some(BoardItem::Generator(g)) = board.item_mut(&generator) else {
        panic!()
    };
    g.members = vec![key];

    let saved = write_board(&board).unwrap();
    let members = |text: &str| {
        let at = text.find("(members").unwrap();
        text[at..at + text[at..].find(')').unwrap()].to_string()
    };
    assert!(members(&saved).contains(uuid), "{saved}");
    let sent = lf_pcb_io::write_board_transport(&board).unwrap();
    assert!(members(&sent).contains(&key.as_string()), "{sent}");
}
