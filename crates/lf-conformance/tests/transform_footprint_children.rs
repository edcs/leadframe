// Ported from KiCad: none (checks the board model's move, turn and flip of a footprint's points, group and constraint by KiCad's re-save of the file)
// Deliberate differences: no demo board has a footprint with a point that KiCad saves back as it reads it, so the test puts a point, a group and a constraint into a footprint of a corpus board.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moves, turns and flips a footprint that holds points, a group and a constraint, saves the
//! board, and asks kicad-cli to save it again: KiCad must give back the same bytes, so the
//! children are written in the order and with the positions KiCad writes. Skips when kicad-cli
//! isn't installed, unless `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::Path;
use std::process::Command;

use lf_board::{
    Board, BoardChild, BoardItem, Constraint, ConstraintAnchor, ConstraintMember, ConstraintType,
    Group, ItemId, Kiid, PcbLayerId, Point,
};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env};
use lf_conformance::{Manifest, oracle};
use lf_geom::{EdaAngle, FlipDirection, Vector2I};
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

/// The first top-side footprint of a board that moves, turns and flips, and has a pad whose
/// file UUID the group can name.
fn first_footprint(board: &Board) -> Option<ItemId> {
    let mut probe = read_board(&write_board(board).ok()?).ok()?;
    board.children.iter().find_map(|child| {
        let BoardChild::Item(id) = child else {
            return None;
        };
        let Some(BoardItem::Footprint(fp)) = board.item(id) else {
            return None;
        };
        let has_pad_uuid = fp
            .pads
            .iter()
            .any(|p| matches!(board.item(p), Some(BoardItem::Pad(pad)) if pad.uuid.is_some()));
        let flippable = !fp.is_flipped()
            && has_pad_uuid
            && probe
                .flip_footprint(id, fp.position(), FlipDirection::TopBottom)
                .is_ok();
        flippable.then_some(*id)
    })
}

/// A board KiCad 11 saves as it is, from the corpus, and a footprint of it to move.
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
        if let Some(id) = first_footprint(&board) {
            println!("transform_footprint_children: {}", entry.path);
            return (text, id);
        }
    }
    panic!("no corpus board with a footprint to move");
}

type Step<'a> = (&'a str, Box<dyn Fn(&mut Board) + 'a>);

/// Puts two points, a group of a point and a pad, and a constraint into the footprint.
fn fill(board: &mut Board, id: &ItemId) {
    let mut fp = match board.item(id) {
        Some(BoardItem::Footprint(fp)) => (**fp).clone(),
        _ => panic!("not a footprint"),
    };
    let pad_uuid = fp
        .pads
        .iter()
        .find_map(|p| match board.item(p) {
            Some(BoardItem::Pad(pad)) => pad.uuid,
            _ => None,
        })
        .unwrap();

    let add = |board: &mut Board, seed: u8, item: BoardItem| -> Kiid {
        let key = board.free_id(Kiid::from_bytes([seed; 16]));
        board.add_owned_item(key, item).unwrap();
        key
    };
    let point = |x: i32, y: i32, layer: PcbLayerId, uuid: Kiid| {
        BoardItem::Point(Box::new(Point {
            uuid: Some(uuid),
            lib_pos: Vector2I::new(x, y),
            layer,
            ..Point::default()
        }))
    };
    let (u1, u2, u3, u4) = (
        Kiid::from_bytes([0x61; 16]),
        Kiid::from_bytes([0x62; 16]),
        Kiid::from_bytes([0x63; 16]),
        Kiid::from_bytes([0x64; 16]),
    );
    let k1 = add(
        board,
        0x61,
        point(1_000_000, 2_000_000, PcbLayerId::F_CU, u1),
    );
    let k2 = add(
        board,
        0x62,
        point(-3_000_000, 500_000, PcbLayerId::F_CU, u2),
    );
    fp.points.extend([k1, k2]);

    let group = Group {
        uuid: Some(u3),
        name: "pair".into(),
        members: vec![u1, pad_uuid],
        ..Group::default()
    };
    let k3 = add(board, 0x63, BoardItem::Group(Box::new(group)));
    fp.groups.push(k3);

    let constraint = Constraint {
        uuid: Some(u4),
        constraint_type: ConstraintType::Coincident,
        members: vec![
            ConstraintMember {
                item: u1,
                anchor: ConstraintAnchor::Center,
                index: -1,
            },
            ConstraintMember {
                item: u2,
                anchor: ConstraintAnchor::Center,
                index: -1,
            },
        ],
        ..Constraint::default()
    };
    let k4 = add(board, 0x64, BoardItem::Constraint(Box::new(constraint)));
    fp.constraints.push(k4);
    board.replace_item(id, BoardItem::Footprint(Box::new(fp)));
}

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAACXBIWXMAAA7EAAAOxAGVKw4bAAAADElEQVR42mP4z8AAAAMBAQD3A0FDAAAAAElFTkSuQmCC";

/// Puts a table, a dimension, a barcode and a reference image into the footprint, as items read from a
/// small board of their own.
/// Takes the footprint's reference images off it.
fn drop_images(board: &mut Board, id: &ItemId) {
    let mut fp = match board.item(id) {
        Some(BoardItem::Footprint(fp)) => (**fp).clone(),
        _ => panic!("not a footprint"),
    };
    fp.drawings
        .retain(|d| !matches!(board.item(d), Some(BoardItem::ReferenceImage(_))));
    board.replace_item(id, BoardItem::Footprint(Box::new(fp)));
}

fn fill_drawings(board: &mut Board, id: &ItemId) {
    let cell = |text: &str, x0: i32, y0: i32, x1: i32, y1: i32, seed: u8| {
        format!(
            "(table_cell \"{text}\" (span 1 1) (start {x0} {y0}) (end {x1} {y1}) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000{seed:02x}\") (effects (font (size 1 1) (thickness 0.15)) (justify left)))"
        )
    };
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\"))\n(table (uuid \"00000000-0000-0000-0000-0000000000a1\") (layer \"F.SilkS\") (column_count 2) (border (external yes) (header yes) (stroke (width 0.1) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0.1) (type solid))) (column_widths 6 3) (row_heights 2 2) (cells {} {} {} {}))\n(dimension (type aligned) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000a4\") (pts (xy 0 -3) (xy 5 -3)) (height 2) (format (prefix \"\") (suffix \"\") (units 2) (units_format 1) (precision 3)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0) (keep_text_aligned yes)) (gr_text \"x\" (at 2.5 -6 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000a4\") (effects (font (size 1 1) (thickness 0.15)))))\n(barcode (at 1 3 0) (layer \"F.SilkS\") (size 4 4) (text \"12345\") (text_height 1.5) (type qr) (ecc_level M) (hide no) (knockout no) (uuid \"00000000-0000-0000-0000-0000000000a2\"))\n(image (at 2 -4) (layer \"F.SilkS\") (scale 1) (data \"{PNG}\") (uuid \"00000000-0000-0000-0000-0000000000a3\")))",
        cell("a", 0, 0, 6, 2, 0xb1),
        cell("b", 6, 0, 9, 2, 0xb2),
        cell("c", 0, 2, 6, 4, 0xb3),
        cell("d", 6, 2, 9, 4, 0xb4),
    );
    let source = read_board(&text).unwrap();
    let mut fp = match board.item(id) {
        Some(BoardItem::Footprint(fp)) => (**fp).clone(),
        _ => panic!("not a footprint"),
    };
    for (n, (_, item)) in source.items().enumerate() {
        let seed = 0x70 + u8::try_from(n).unwrap();
        let key = board.free_id(Kiid::from_bytes([seed; 16]));
        let mut item = item.clone();
        // The source board has no footprint: a dimension works out its text again in this one.
        if let BoardItem::Dimension(dim) = &mut item {
            dim.update(Some(&fp.transform));
        }
        board.add_owned_item(key, item).unwrap();
        fp.drawings.push(key);
    }
    board.replace_item(id, BoardItem::Footprint(Box::new(fp)));
}

fn check(cli: &Path, dir: &Path, board: &Board, label: &str) {
    let resaved = dir.join("resaved.kicad_pcb");
    let written = write_board(board).unwrap();
    std::fs::write(&resaved, &written).unwrap();
    upgrade(cli, &resaved);
    // A dimension works its text out again from the points it reads, which the file holds in
    // the board frame: they round to the nearest unit. KiCad loads that file, so ours is the
    // board as read from it.
    let ours = write_board(&read_board(&written).unwrap()).unwrap();
    let theirs = std::fs::read_to_string(&resaved).unwrap();
    let line = ours.lines().zip(theirs.lines()).position(|(a, b)| a != b);
    assert!(
        ours == theirs,
        "{label}: first difference at line {:?}: ours {:?}, KiCad's {:?}",
        line.map(|l| l + 1),
        line.and_then(|l| ours.lines().nth(l)),
        line.and_then(|l| theirs.lines().nth(l)),
    );
}

#[test]
fn transform_footprint_children() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "kicad-cli not found and LEADFRAME_REQUIRE_ORACLE is set"
        );
        println!("skipped transform_footprint_children: kicad-cli not found");
        return;
    };
    let (text, id) = clean_board();
    let dir = workspace_root().join("target/tmp/transform_footprint_children");
    std::fs::create_dir_all(&dir).unwrap();

    let mut base = read_board(&text).unwrap();
    fill(&mut base, &id);
    fill_drawings(&mut base, &id);
    let filled = write_board(&base).unwrap();
    for token in [
        "\t\t(point",
        "\t\t(group",
        "\t\t(constraint",
        "\t\t(table",
        "\t\t(dimension",
        "\t\t(barcode",
        "\t\t(image",
    ] {
        assert!(filled.contains(token), "no {token} in the footprint");
    }
    check(&cli, &dir, &base, "as filled");

    let centre = match base.item(&id) {
        Some(BoardItem::Footprint(fp)) => fp.position() + Vector2I::new(2_540_000, -1_270_000),
        _ => unreachable!(),
    };
    let steps: [Step; 5] = [
        (
            "move",
            Box::new(|b| {
                b.move_footprint(&id, Vector2I::new(1_270_000, 635_000))
                    .unwrap()
            }),
        ),
        (
            "rotate",
            Box::new(|b| b.rotate_footprint(&id, centre, EdaAngle(90.0)).unwrap()),
        ),
        (
            "set orientation",
            Box::new(|b| b.set_footprint_orientation(&id, EdaAngle(30.0)).unwrap()),
        ),
        (
            "flip top to bottom",
            Box::new(|b| {
                // A flip mirrors an image's pixels, which a footprint with one refuses.
                assert!(
                    b.flip_footprint(&id, centre, FlipDirection::TopBottom)
                        .is_err()
                );
                drop_images(b, &id);
                b.flip_footprint(&id, centre, FlipDirection::TopBottom)
                    .unwrap()
            }),
        ),
        (
            "flip left to right",
            Box::new(|b| {
                // A flip mirrors an image's pixels, which a footprint with one refuses.
                assert!(
                    b.flip_footprint(&id, centre, FlipDirection::LeftRight)
                        .is_err()
                );
                drop_images(b, &id);
                b.flip_footprint(&id, centre, FlipDirection::LeftRight)
                    .unwrap()
            }),
        ),
    ];
    for (label, step) in steps {
        let mut board = base.clone();
        let before = write_board(&board).unwrap();
        step(&mut board);
        assert_ne!(
            write_board(&board).unwrap(),
            before,
            "{label} changed nothing"
        );
        check(&cli, &dir, &board, label);
    }
    std::fs::remove_dir_all(&dir).ok();
}
