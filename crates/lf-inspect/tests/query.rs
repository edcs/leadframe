// Ported from KiCad: none (tests for Leadframe's find)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding items: by kind and layer, by area, by net name, by text, and the limit.

use lf_board::net_settings::NetSettings;
use lf_board::{Board, BoardItem, Header, ItemId, Kiid, PcbLayerId, Track};
use lf_geom::{Vector2I, mm_to_iu};
use lf_inspect::frame::{BoxMm, Frame, Origin, PointMm};
use lf_inspect::{Area, Inspector, Query, QueryError};

fn empty_board() -> Board {
    Board::new(Header {
        version: 20241229,
        generator: "pcbnew".into(),
        generator_version: None,
    })
}

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

fn id(n: u8) -> ItemId {
    Kiid::from_bytes([n; 16])
}

fn add_track(board: &mut Board, n: u8, from: Vector2I, to: Vector2I, net: Option<&str>) -> ItemId {
    let track = Track {
        start: from,
        end: to,
        width: mm_to_iu(0.2),
        net: net.map(str::to_string),
        ..Track::default()
    };
    board.add_item(id(n), BoardItem::Track(track)).unwrap();
    id(n)
}

fn pic_programmer() -> Board {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("pic_programmer is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("pic_programmer reads")
}

fn ids(found: &lf_inspect::Found) -> Vec<String> {
    found.items.iter().map(|i| i.id.clone()).collect()
}

#[test]
fn find_by_kind_and_layer() {
    let board = pic_programmer();
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let q = Query {
        kinds: Some(vec!["track".into()]),
        layers: Some(vec!["B.Cu".into()]),
        ..Query::default()
    };
    let found = inspector.find(&board, &q, &frame).unwrap();
    let expected = board
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::Track(t) if t.layer == PcbLayerId::B_CU))
        .count();
    assert!(expected > 0);
    assert_eq!(found.items.len(), expected);
    assert!(!found.truncated);
    for item in &found.items {
        assert_eq!(item.kind, "track");
        assert_eq!(item.layers, vec!["B.Cu".to_string()]);
        assert!(item.net.is_some());
        assert!(item.owner.is_none());
    }

    // Pads on F.Cu: through-hole pads are on it too, and each has its footprint as owner.
    let q = Query {
        kinds: Some(vec!["pad".into()]),
        layers: Some(vec!["F.Cu".into()]),
        ..Query::default()
    };
    let found = inspector.find(&board, &q, &frame).unwrap();
    assert!(!found.items.is_empty());
    for item in &found.items {
        assert_eq!(item.kind, "pad");
        assert!(item.layers.iter().any(|l| l == "F.Cu"));
        assert!(item.owner.is_some());
    }

    // A name that isn't a kind or a layer is an error, not an empty answer.
    let q = Query {
        kinds: Some(vec!["trak".into()]),
        ..Query::default()
    };
    assert!(matches!(
        inspector.find(&board, &q, &frame),
        Err(QueryError::UnknownKind(_))
    ));
    let q = Query {
        layers: Some(vec!["F.Copper".into()]),
        ..Query::default()
    };
    assert!(matches!(
        inspector.find(&board, &q, &frame),
        Err(QueryError::UnknownLayer(_))
    ));
}

#[test]
fn find_area_circle_touching() {
    let mut board = empty_board();
    // A 0.2 mm track along the x axis, and a diagonal one.
    let flat = add_track(&mut board, 1, pt(0.0, 0.0), pt(10.0, 0.0), None);
    let diagonal = add_track(&mut board, 2, pt(0.0, 0.0), pt(10.0, 10.0), None);
    let inspector = Inspector::new(&board, NetSettings::default());
    let page = Frame::default().resolve(&board);
    let circle = |x: f64, y: f64, radius: f64| Query {
        area: Some(Area::Circle {
            center: PointMm { x, y },
            radius,
        }),
        ..Query::default()
    };

    // The flat track's copper reaches y = 0.1; a circle at (5, 1) of radius 0.95 reaches
    // down to y = 0.05.
    let found = inspector
        .find(&board, &circle(5.0, 1.0, 0.95), &page)
        .unwrap();
    assert_eq!(ids(&found), vec![flat.to_string()]);
    let found = inspector
        .find(&board, &circle(5.0, 1.0, 0.85), &page)
        .unwrap();
    assert!(found.items.is_empty());

    // (8, 2) is inside the diagonal track's bounding box, but its copper is 4.14 mm away.
    let found = inspector
        .find(&board, &circle(8.0, 2.0, 1.0), &page)
        .unwrap();
    assert!(found.items.is_empty(), "{:?}", ids(&found));
    let found = inspector
        .find(&board, &circle(8.0, 2.0, 4.1), &page)
        .unwrap();
    assert_eq!(ids(&found), vec![flat.to_string()]);
    let found = inspector
        .find(&board, &circle(8.0, 2.0, 4.2), &page)
        .unwrap();
    assert_eq!(ids(&found), vec![flat.to_string(), diagonal.to_string()]);

    // The area is in the caller's frame: (5, 1) with Y up from (0, 2) is the page's (5, 1).
    board.design_settings.aux_origin = (0, mm_to_iu(2.0));
    let aux = Frame {
        origin: Origin::Aux,
        y_up: true,
    }
    .resolve(&board);
    let found = inspector
        .find(&board, &circle(5.0, 1.0, 0.95), &aux)
        .unwrap();
    assert_eq!(ids(&found), vec![flat.to_string()]);
    // Results come back in that frame too.
    let item = &found.items[0];
    assert_eq!(item.position_mm, Some(PointMm { x: 0.0, y: 2.0 }));
    assert_eq!(
        item.bbox_mm,
        Some(BoxMm {
            x_min: -0.1,
            y_min: 1.9,
            x_max: 10.1,
            y_max: 2.1,
        })
    );

    // A rectangle that only touches the end cap of the flat track.
    let rect = Query {
        area: Some(Area::Rect(BoxMm {
            x_min: 10.05,
            y_min: -1.0,
            x_max: 11.0,
            y_max: -0.5,
        })),
        ..Query::default()
    };
    assert!(
        inspector
            .find(&board, &rect, &page)
            .unwrap()
            .items
            .is_empty()
    );
    let rect = Query {
        area: Some(Area::Rect(BoxMm {
            x_min: 10.05,
            y_min: -1.0,
            x_max: 11.0,
            y_max: 0.0,
        })),
        ..Query::default()
    };
    assert_eq!(
        ids(&inspector.find(&board, &rect, &page).unwrap()),
        vec![flat.to_string()]
    );
}

#[test]
fn find_by_odd_net_names() {
    let mut board = empty_board();
    let none = add_track(&mut board, 1, pt(0.0, 0.0), pt(1.0, 0.0), None);
    let empty = add_track(&mut board, 2, pt(0.0, 1.0), pt(1.0, 1.0), Some(""));
    let odd = add_track(
        &mut board,
        3,
        pt(0.0, 2.0),
        pt(1.0, 2.0),
        Some("/a b/\"q\""),
    );
    let umlaut = add_track(&mut board, 4, pt(0.0, 3.0), pt(1.0, 3.0), Some("Ä"));
    let lower = add_track(&mut board, 5, pt(0.0, 4.0), pt(1.0, 4.0), Some("ä"));
    // A silkscreen line carries no net at all.
    let mut text = lf_board::Shape {
        layer: PcbLayerId::F_SILKS,
        start: pt(0.0, 5.0),
        end: pt(1.0, 5.0),
        ..lf_board::Shape::default()
    };
    text.net = None;
    board
        .add_item(id(6), BoardItem::Shape(Box::new(text)))
        .unwrap();
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let by_net = |names: &[&str]| {
        let q = Query {
            nets: Some(names.iter().map(|s| s.to_string()).collect()),
            ..Query::default()
        };
        ids(&inspector.find(&board, &q, &frame).unwrap())
    };

    assert_eq!(by_net(&[""]), vec![empty.to_string()]);
    assert_eq!(by_net(&["/a b/\"q\""]), vec![odd.to_string()]);
    assert_eq!(by_net(&["Ä"]), vec![umlaut.to_string()]);
    assert_eq!(by_net(&["ä"]), vec![lower.to_string()]);
    assert_eq!(
        by_net(&["Ä", "/a b/\"q\""]),
        vec![odd.to_string(), umlaut.to_string()]
    );
    assert!(by_net(&["/a b/"]).is_empty());
    assert!(by_net(&[]).is_empty());
    // With no net filter, every item is found, with its net as it is: the board's drawings
    // come before its tracks, as `BOARD::Visit` reaches them.
    let all = inspector.find(&board, &Query::default(), &frame).unwrap();
    assert_eq!(all.items.len(), 6);
    assert_eq!(all.items[0].id, id(6).to_string());
    assert_eq!(all.items[0].net, None);
    assert_eq!(all.items[1].id, none.to_string());
    assert_eq!(all.items[1].net, None);
    assert_eq!(all.items[2].net, Some(String::new()));
}

#[test]
fn find_by_text_and_footprint() {
    let board = pic_programmer();
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    // The reference matches the footprint and its reference field, whatever the case.
    let q = Query {
        text: Some("u1".into()),
        kinds: Some(vec!["footprint".into()]),
        ..Query::default()
    };
    let found = inspector.find(&board, &q, &frame).unwrap();
    assert!(!found.items.is_empty());
    let q = Query {
        footprint: Some("U1".into()),
        kinds: Some(vec!["pad".into()]),
        ..Query::default()
    };
    let pads = inspector.find(&board, &q, &frame).unwrap();
    assert!(!pads.items.is_empty());
    let owner = pads.items[0].owner.clone().expect("a pad has an owner");
    assert!(pads.items.iter().all(|p| p.owner.as_ref() == Some(&owner)));
    // The footprint's UUID finds the same children.
    let q = Query {
        footprint: Some(owner),
        kinds: Some(vec!["pad".into()]),
        ..Query::default()
    };
    assert_eq!(inspector.find(&board, &q, &frame).unwrap(), pads);
}

fn vcu118() -> Option<Board> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).ok()?;
    Some(lf_pcb_io::read_board(&text).expect("VCU118 reads"))
}

#[test]
fn find_limit_truncates() {
    let board = vcu118().expect("VCU118 is in vendor/kicad");
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let found = inspector.find(&board, &Query::default(), &frame).unwrap();
    assert_eq!(found.items.len(), 500);
    assert!(found.truncated);

    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    let found = inspector.find(&board, &q, &frame).unwrap();
    assert_eq!(found.items.len(), 10_000);
    assert!(found.truncated);

    let q = Query {
        limit: Some(10_001),
        ..Query::default()
    };
    assert_eq!(
        inspector.find(&board, &q, &frame),
        Err(QueryError::LimitTooLarge(10_001))
    );
}

/// An old-format board writes unconnected tracks as `(net 0)`, the unnamed net. They carry no
/// net, so `""` doesn't find them.
#[test]
fn find_old_format_net_zero_is_no_net() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/issue16566.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("issue16566 is in vendor/kicad");
    assert!(text.contains("(version 20231231)") && text.contains("(net 0)"));
    let board = lf_pcb_io::read_board(&text).expect("issue16566 reads");
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let tracks = Query {
        kinds: Some(vec!["track".into()]),
        ..Query::default()
    };
    let tracks = inspector.find(&board, &tracks, &frame).unwrap();
    assert!(tracks.items.iter().any(|t| t.net.is_none()));
    let empty = Query {
        nets: Some(vec![String::new()]),
        ..Query::default()
    };
    assert!(
        inspector
            .find(&board, &empty, &frame)
            .unwrap()
            .items
            .is_empty()
    );
}

/// A footprint moved and updated keeps the visit order a fresh index gives, and the index
/// finds the same items with the same boxes.
#[test]
fn a_moved_footprint_keeps_the_visit_order() {
    let mut board = pic_programmer();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let fp = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .expect("the board has footprints");
    board
        .set_footprint_position(&fp, Vector2I::new(mm_to_iu(120.0), mm_to_iu(80.0)))
        .expect("the move fits");
    inspector.update(&board, &lf_board::Flashing::default(), &[fp]);
    let fresh = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    assert_eq!(
        inspector.find(&board, &q, &frame).unwrap(),
        fresh.find(&board, &q, &frame).unwrap()
    );
}

/// Items added and removed, a footprint with its children among them, and a track put back in
/// the middle of the board's list, as an undo of a removal puts it, keep the visit order a
/// fresh index gives.
#[test]
fn added_and_removed_items_keep_the_visit_order() {
    let mut board = pic_programmer();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let mut changed = Vec::new();
    let mut next = 0u8;
    let mut fresh_id = || {
        next += 1;
        Kiid::from_bytes([0xE5, next, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])
    };

    // A track and a text at the end of the list.
    let track = fresh_id();
    board
        .add_item(
            track,
            BoardItem::Track(Track {
                start: pt(10.0, 10.0),
                end: pt(20.0, 10.0),
                width: mm_to_iu(0.2),
                ..Track::default()
            }),
        )
        .unwrap();
    changed.push(track);
    let text = fresh_id();
    let mut item = lf_board::Text::default();
    item.text.text = "NEW".into();
    item.text.pos = pt(15.0, 15.0);
    board
        .add_item(text, BoardItem::Text(Box::new(item)))
        .unwrap();
    changed.push(text);

    // A copy of a footprint, its children under new keys.
    let (source, fp) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) if fp.groups.is_empty() => Some((*id, (**fp).clone())),
            _ => None,
        })
        .unwrap();
    let mut copy = fp.clone();
    for list in [
        &mut copy.drawings,
        &mut copy.pads,
        &mut copy.fields,
        &mut copy.zones,
        &mut copy.points,
        &mut copy.constraints,
    ] {
        for child in list.iter_mut() {
            let item = board.item(child).unwrap().clone();
            let key = fresh_id();
            board.add_owned_item(key, item).unwrap();
            changed.push(key);
            *child = key;
        }
    }
    let footprint = fresh_id();
    board
        .add_item(footprint, BoardItem::Footprint(Box::new(copy)))
        .unwrap();
    changed.push(footprint);

    // The source footprint and an existing track leave.
    for child in Board::referenced_ids(board.item(&source).unwrap()) {
        board.remove_owned_item(&child);
        changed.push(child);
    }
    board.remove_item(&source);
    changed.push(source);
    let old_track = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Track(_)).then_some(*id))
        .filter(|id| *id != track)
        .unwrap();
    board.remove_item(&old_track);
    changed.push(old_track);

    // A group of the new track and text, and a group put early in the list, where groups
    // come after the tracks in the visit order.
    let group = fresh_id();
    board
        .add_item(
            group,
            BoardItem::Group(Box::new(lf_board::Group {
                name: "new".into(),
                members: vec![track, text],
                ..lf_board::Group::default()
            })),
        )
        .unwrap();
    changed.push(group);
    let early_group = fresh_id();
    board
        .add_owned_item(
            early_group,
            BoardItem::Group(Box::new(lf_board::Group {
                name: "early".into(),
                ..lf_board::Group::default()
            })),
        )
        .unwrap();
    board
        .children
        .insert(1, lf_board::BoardChild::Item(early_group));
    changed.push(early_group);

    // A track put back early in the list.
    let early = fresh_id();
    board
        .add_owned_item(
            early,
            BoardItem::Track(Track {
                start: pt(12.0, 12.0),
                end: pt(22.0, 12.0),
                width: mm_to_iu(0.2),
                ..Track::default()
            }),
        )
        .unwrap();
    board.children.insert(3, lf_board::BoardChild::Item(early));
    changed.push(early);

    inspector.update(&board, &lf_board::Flashing::default(), &changed);
    let fresh = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    let ours = inspector.find(&board, &q, &frame).unwrap();
    assert!(ours.items.iter().any(|i| i.id == footprint.to_string()));
    assert_eq!(ours, fresh.find(&board, &q, &frame).unwrap());
}

/// A pad from the middle of a footprint and one of its fields leave it and come back, each
/// change its own update; the index splices them out of and into the footprint's block of the
/// visit order, and matches a fresh one each time.
#[test]
fn removed_and_restored_pads_and_fields_keep_the_visit_order() {
    let mut board = pic_programmer();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    let check = |inspector: &Inspector, board: &Board, what: &str| {
        let frame = Frame::default().resolve(board);
        let fresh = Inspector::new(board, NetSettings::default());
        assert_eq!(
            inspector.find(board, &q, &frame).unwrap(),
            fresh.find(board, &q, &frame).unwrap(),
            "{what}"
        );
    };
    let (fp_id, pads, fields) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) if fp.pads.len() >= 3 && fp.fields.len() >= 3 => {
                Some((*id, fp.pads.clone(), fp.fields.clone()))
            }
            _ => None,
        })
        .unwrap();
    fn footprint<'a>(board: &'a mut Board, id: &ItemId) -> &'a mut lf_board::Footprint {
        match board.item_mut(id) {
            Some(BoardItem::Footprint(fp)) => fp,
            _ => panic!("the footprint"),
        }
    }

    let pad = pads[pads.len() / 2];
    let at = pads.len() / 2;
    footprint(&mut board, &fp_id).pads.remove(at);
    let pad_item = board.remove_owned_item(&pad).unwrap();
    inspector.update(&board, &lf_board::Flashing::default(), &[pad, fp_id]);
    check(&inspector, &board, "a pad removed");

    let field = fields[fields.len() - 1];
    footprint(&mut board, &fp_id).fields.pop();
    let field_item = board.remove_owned_item(&field).unwrap();
    inspector.update(&board, &lf_board::Flashing::default(), &[field]);
    check(&inspector, &board, "a field removed");

    board.add_owned_item(pad, pad_item).unwrap();
    footprint(&mut board, &fp_id).pads.insert(at, pad);
    inspector.update(&board, &lf_board::Flashing::default(), &[pad, fp_id]);
    check(&inspector, &board, "the pad restored");

    board.add_owned_item(field, field_item).unwrap();
    footprint(&mut board, &fp_id).fields.push(field);
    inspector.update(&board, &lf_board::Flashing::default(), &[field]);
    check(&inspector, &board, "the field restored");
    assert!(
        inspector
            .find(&board, &q, &Frame::default().resolve(&board))
            .unwrap()
            .items
            .iter()
            .any(|i| i.id == pad.to_string())
    );
}

/// Tracks put one after another at one place in the board's list, each update its own, run
/// out of room between two ranks; the index then works the order out again and still matches
/// a fresh one.
#[test]
fn items_put_at_one_place_many_times_keep_the_visit_order() {
    let mut board = pic_programmer();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    // Each new track goes in just before the same old item, halving the room left there,
    // so the ranks' gap of 2^24 runs out well within 40 tracks.
    for n in 0..40u8 {
        let id = Kiid::from_bytes([0xE6, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        board
            .add_owned_item(
                id,
                BoardItem::Track(Track {
                    start: pt(10.0, 10.0 + f64::from(n)),
                    end: pt(20.0, 10.0 + f64::from(n)),
                    width: mm_to_iu(0.2),
                    ..Track::default()
                }),
            )
            .unwrap();
        let before = board
            .children
            .iter()
            .position(|c| {
                matches!(c, lf_board::BoardChild::Item(k)
                    if matches!(board.item(k), Some(BoardItem::Track(_))) && k.as_bytes()[0] != 0xE6)
            })
            .unwrap();
        board
            .children
            .insert(before, lf_board::BoardChild::Item(id));
        inspector.update(&board, &lf_board::Flashing::default(), &[id]);
    }
    let fresh = Inspector::new(&board, NetSettings::default());
    assert_eq!(
        inspector.find(&board, &q, &frame).unwrap(),
        fresh.find(&board, &q, &frame).unwrap()
    );
}

/// U1, VCU118's largest footprint, keeps its children's shapes, so a change to a few pads
/// computes only those again. Each change below, given to the index alone, leaves it as a
/// fresh build is: a pad moved inside the footprint and far outside it, put back, removed and
/// restored; a drawing removed, which builds the footprint again; the footprint moved.
#[test]
fn a_large_footprints_pads_changed_alone_keep_the_index_a_fresh_builds() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("VCU118 is in vendor/kicad");
    let mut board = lf_pcb_io::read_board(&text).expect("VCU118 reads");
    let flashing = lf_board::Flashing::default();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let check = |inspector: &Inspector, board: &Board, what: &str| {
        let fresh = Inspector::new(board, NetSettings::default());
        let differences = inspector.differences(&fresh);
        assert!(differences.is_empty(), "{what}: {differences:?}");
    };
    let (fp_id, pads, drawings) = board
        .footprints()
        .max_by_key(|(_, fp)| fp.pads.len())
        .map(|(id, fp)| (*id, fp.pads.clone(), fp.drawings.clone()))
        .unwrap();
    assert!(pads.len() > 2000, "U1 is the largest footprint");
    fn footprint<'a>(board: &'a mut Board, id: &ItemId) -> &'a mut lf_board::Footprint {
        match board.item_mut(id) {
            Some(BoardItem::Footprint(fp)) => fp,
            _ => panic!("the footprint"),
        }
    }
    fn shift(board: &mut Board, pad: &ItemId, by: Vector2I) {
        match board.item_mut(pad) {
            Some(BoardItem::Pad(p)) => p.lib_pos = p.lib_pos + by,
            _ => panic!("a pad"),
        }
    }

    let pad = pads[pads.len() / 3];
    shift(&mut board, &pad, pt(0.3, 0.0));
    inspector.update(&board, &flashing, &[pad]);
    check(&inspector, &board, "a pad moved a little");

    shift(&mut board, &pad, pt(80.0, 80.0));
    inspector.update(&board, &flashing, &[pad, fp_id]);
    check(&inspector, &board, "a pad moved far out");

    shift(&mut board, &pad, pt(-80.3, -80.0));
    inspector.update(&board, &flashing, &[pad]);
    check(&inspector, &board, "the pad put back");

    let corner = pads[0];
    let at = 0;
    footprint(&mut board, &fp_id).pads.remove(at);
    let item = board.remove_owned_item(&corner).unwrap();
    inspector.update(&board, &flashing, &[corner, fp_id]);
    check(&inspector, &board, "a pad removed");
    board.add_owned_item(corner, item).unwrap();
    footprint(&mut board, &fp_id).pads.insert(at, corner);
    inspector.update(&board, &flashing, &[corner, fp_id]);
    check(&inspector, &board, "the pad restored");

    if let Some(drawing) = drawings.first() {
        footprint(&mut board, &fp_id)
            .drawings
            .retain(|d| d != drawing);
        board.remove_owned_item(drawing).unwrap();
        inspector.update(&board, &flashing, &[*drawing, fp_id]);
        check(&inspector, &board, "a drawing removed");
    }

    match board.item_mut(&fp_id) {
        Some(BoardItem::Footprint(fp)) => {
            fp.transform.translate = fp.transform.translate + pt(1.0, 2.0);
        }
        _ => panic!("the footprint"),
    }
    inspector.update(&board, &flashing, &[fp_id]);
    check(&inspector, &board, "the footprint moved");
    shift(&mut board, &pad, pt(0.1, 0.1));
    inspector.update(&board, &flashing, &[pad]);
    check(&inspector, &board, "a pad moved after the footprint");
}

/// U1's pads are counted in and out of its coverage samples while its hull stays, so the
/// samples a pad covers follow it: pads in the middle of U1 made large, removed and put back,
/// moved and made small again leave the index as a fresh build is, as do pads swapped in its
/// list.
#[test]
fn a_large_footprints_coverage_follows_its_middle_pads() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("VCU118 is in vendor/kicad");
    let mut board = lf_pcb_io::read_board(&text).expect("VCU118 reads");
    let flashing = lf_board::Flashing::default();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let check = |inspector: &Inspector, board: &Board, what: &str| {
        let fresh = Inspector::new(board, NetSettings::default());
        let differences = inspector.differences(&fresh);
        assert!(differences.is_empty(), "{what}: {differences:?}");
    };
    let (fp_id, pads) = board
        .footprints()
        .max_by_key(|(_, fp)| fp.pads.len())
        .map(|(id, fp)| (*id, fp.pads.clone()))
        .unwrap();
    // The pads in the middle half of U1 each way, which its hull doesn't reach.
    let at = |pad: &ItemId| match board.item(pad) {
        Some(BoardItem::Pad(p)) => p.lib_pos,
        _ => panic!("a pad"),
    };
    let (xs, ys): (Vec<i32>, Vec<i32>) = pads.iter().map(|p| (at(p).x, at(p).y)).unzip();
    let span = |v: &[i32]| {
        let (lo, hi) = (*v.iter().min().unwrap(), *v.iter().max().unwrap());
        (lo + (hi - lo) / 4, hi - (hi - lo) / 4)
    };
    let ((x0, x1), (y0, y1)) = (span(&xs), span(&ys));
    let middle: Vec<(usize, ItemId)> = pads
        .iter()
        .enumerate()
        .filter(|(_, p)| (x0..=x1).contains(&at(p).x) && (y0..=y1).contains(&at(p).y))
        .map(|(n, p)| (n, *p))
        .collect();
    assert!(middle.len() > 200, "U1 has many pads in its middle");
    fn footprint<'a>(board: &'a mut Board, id: &ItemId) -> &'a mut lf_board::Footprint {
        match board.item_mut(id) {
            Some(BoardItem::Footprint(fp)) => fp,
            _ => panic!("the footprint"),
        }
    }

    // U1's pads are too small to cover a sample: a third of the middle pads made large
    // enough to cover some, in one change.
    let size = |board: &Board, pad: &ItemId| match board.item(pad) {
        Some(BoardItem::Pad(p)) => p.padstack.size(PcbLayerId::F_CU),
        _ => panic!("a pad"),
    };
    let resize = |board: &mut Board, pad: &ItemId, to: Vector2I| match board.item_mut(pad) {
        Some(BoardItem::Pad(p)) => p.padstack.set_size(to, PcbLayerId::F_CU),
        _ => panic!("a pad"),
    };
    let large: Vec<ItemId> = middle.iter().step_by(3).map(|(_, p)| *p).collect();
    let small = size(&board, &large[0]);
    for pad in &large {
        resize(&mut board, pad, pt(1.5, 1.5));
    }
    inspector.update(&board, &flashing, &large);
    check(&inspector, &board, "middle pads made large");

    // Half of the large ones out in one change, then put back.
    let leaving: Vec<ItemId> = large.iter().step_by(2).copied().collect();
    let mut out = Vec::new();
    for pad in &leaving {
        footprint(&mut board, &fp_id).pads.retain(|p| p != pad);
        out.push((*pad, board.remove_owned_item(pad).unwrap()));
    }
    inspector.update(&board, &flashing, &[leaving.clone(), vec![fp_id]].concat());
    check(&inspector, &board, "large pads taken out");
    for (pad, item) in out {
        board.add_owned_item(pad, item).unwrap();
    }
    footprint(&mut board, &fp_id).pads = pads.clone();
    inspector.update(&board, &flashing, &[leaving, vec![fp_id]].concat());
    check(&inspector, &board, "large pads put back");

    // A large one moved onto its neighbour and back.
    let pad = large[large.len() / 2];
    for by in [pt(0.5, 0.5), pt(-0.5, -0.5)] {
        match board.item_mut(&pad) {
            Some(BoardItem::Pad(p)) => p.lib_pos = p.lib_pos + by,
            _ => panic!("a pad"),
        }
        inspector.update(&board, &flashing, &[pad]);
        check(&inspector, &board, "a middle pad moved");
    }

    // And all made small again.
    for pad in &large {
        resize(&mut board, pad, small);
    }
    inspector.update(&board, &flashing, &large);
    check(&inspector, &board, "middle pads made small again");

    // Two pads swapped in U1's list, near each other and far apart: the visit order follows.
    let half = pads.len() / 2;
    for (a, b) in [(half, half + 1), (1, pads.len() - 2)] {
        footprint(&mut board, &fp_id).pads.swap(a, b);
        inspector.update(&board, &flashing, &[fp_id]);
        check(&inspector, &board, "two pads swapped in the list");
    }
}

/// A field of U1 that reads a pad (`${NET_NAME(n)}`, `${SHORT_NET_NAME(n)}`, `${PIN_NAME(n)}`)
/// is laid out again when only that pad changes: deleted, restored, or given another net or
/// pin function. The index stays a fresh build's after each.
#[test]
fn a_large_footprints_field_that_reads_a_pad_follows_the_pad() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("VCU118 is in vendor/kicad");
    let mut board = lf_pcb_io::read_board(&text).expect("VCU118 reads");
    let flashing = lf_board::Flashing::default();
    let (fp_id, pads, fields) = board
        .footprints()
        .max_by_key(|(_, fp)| fp.pads.len())
        .map(|(id, fp)| (*id, fp.pads.clone(), fp.fields.clone()))
        .unwrap();
    let pad = pads[pads.len() / 2];
    let number = match board.item(&pad) {
        Some(BoardItem::Pad(p)) => p.number.clone(),
        _ => panic!("a pad"),
    };
    // The Value field, visible, reads the pad three ways.
    let field = fields[1];
    match board.item_mut(&field) {
        Some(BoardItem::Field(f)) => {
            f.text.text.text = format!(
                "${{NET_NAME({number})}} ${{SHORT_NET_NAME({number})}} ${{PIN_NAME({number})}}"
            );
            f.text.text.visible = true;
        }
        _ => panic!("a field"),
    }
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let check = |inspector: &Inspector, board: &Board, what: &str| {
        let fresh = Inspector::new(board, NetSettings::default());
        let differences = inspector.differences(&fresh);
        assert!(differences.is_empty(), "{what}: {differences:?}");
    };
    fn footprint<'a>(board: &'a mut Board, id: &ItemId) -> &'a mut lf_board::Footprint {
        match board.item_mut(id) {
            Some(BoardItem::Footprint(fp)) => fp,
            _ => panic!("the footprint"),
        }
    }
    fn set_pad(board: &mut Board, pad: &ItemId, f: impl FnOnce(&mut lf_board::Pad)) {
        match board.item_mut(pad) {
            Some(BoardItem::Pad(p)) => f(p),
            _ => panic!("a pad"),
        }
    }

    let at = pads.len() / 2;
    footprint(&mut board, &fp_id).pads.remove(at);
    let item = board.remove_owned_item(&pad).unwrap();
    inspector.update(&board, &flashing, &[pad, fp_id]);
    check(&inspector, &board, "the pad deleted");
    board.add_owned_item(pad, item).unwrap();
    footprint(&mut board, &fp_id).pads.insert(at, pad);
    inspector.update(&board, &flashing, &[pad, fp_id]);
    check(&inspector, &board, "the pad restored");

    set_pad(&mut board, &pad, |p| {
        p.net = Some("/A/MUCH/LONGER/NET/NAME/THAN/BEFORE".into())
    });
    inspector.update(&board, &flashing, &[pad]);
    check(&inspector, &board, "the pad's net changed");
    set_pad(&mut board, &pad, |p| {
        p.pin_function = "A_PIN_FUNCTION_OF_SOME_LENGTH".into()
    });
    inspector.update(&board, &flashing, &[pad]);
    check(&inspector, &board, "the pad's pin function changed");
}

/// An update can name an item more than once: the IDs that changed while the index was still
/// building pile up, so a track edited, put back and edited again is named three times. A
/// removed item named twice leaves the visit order once, and takes no neighbour with it:
/// neither the item after it, nor, when it was the last, an index past the end.
#[test]
fn an_item_removed_and_named_twice_leaves_the_order_once() {
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    let frame = |board: &Board| Frame::default().resolve(board);
    // The last track, then one in the middle.
    for gone in [3, 2] {
        let mut board = empty_board();
        for n in 1..=3 {
            let y = f64::from(n) * 5.0;
            add_track(&mut board, n, pt(0.0, y), pt(10.0, y), None);
        }
        let mut inspector = Inspector::new(&board, NetSettings::default());
        board.remove_item(&id(gone));
        inspector.update(
            &board,
            &lf_board::Flashing::default(),
            &[id(gone), id(gone)],
        );
        let fresh = Inspector::new(&board, NetSettings::default());
        assert_eq!(
            inspector.find(&board, &q, &frame(&board)).unwrap(),
            fresh.find(&board, &q, &frame(&board)).unwrap(),
            "track {gone} named twice"
        );
    }
}
