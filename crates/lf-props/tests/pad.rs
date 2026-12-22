// Ported from KiCad: none (tests for Leadframe's pad properties)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A pad's properties: reading them and sending them back, the setters' own rules, when each
//! shows, and `PAD_UTILS::CheckPad`'s errors.

use std::collections::BTreeMap;

use lf_board::padstack::{DrillShape, PadShape, PadstackMode, PostMachiningMode};
use lf_board::{Board, BoardItem, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId};
use lf_geom::Vector2I;
use lf_props::frame::{Frame, Origin, ResolvedFrame};
use lf_props::{PropError, PropertyDesc, check_pad, item_properties, parse_value, properties_of};
use serde_json::json;

fn board(path: &str) -> Board {
    let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// Plated, unplated, SMD and custom pads; rounded, chamfered, trapezoid and custom shapes;
/// normal, front/inner/back and custom padstacks.
const BOARDS: &[&str] = &[
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/padstacks.kicad_pcb",
    "qa/data/pcbnew/padstacks_complex.kicad_pcb",
    "qa/data/pcbnew/custom_pads.kicad_pcb",
];

const PIC: &str = BOARDS[0];

fn desc(name: &str) -> &'static PropertyDesc {
    properties_of("pad")
        .iter()
        .copied()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("pad has {name}"))
}

fn pad(item: &BoardItem) -> &Pad {
    match item {
        BoardItem::Pad(p) => p,
        _ => panic!("a pad"),
    }
}

fn first(board: &Board, pick: impl Fn(&Pad) -> bool) -> ItemId {
    board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Pad(p) if pick(p)))
        .map(|(id, _)| *id)
        .expect("the board has one")
}

fn frame(board: &Board) -> ResolvedFrame {
    Frame::default().resolve(board)
}

/// Sets one property on `item`, a copy, as a command would.
fn set_on(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    name: &str,
    raw: serde_json::Value,
) -> Result<(), PropError> {
    let desc = desc(name);
    let value = parse_value(desc, &raw)?;
    desc.apply(board, id, item, value, &frame(board))
}

/// Sets one property on a copy of the item.
fn set(
    board: &Board,
    id: &ItemId,
    name: &str,
    raw: serde_json::Value,
) -> Result<BoardItem, PropError> {
    let mut item = board.item(id).expect("the item").clone();
    set_on(board, id, &mut item, name, raw)?;
    Ok(item)
}

fn names(board: &Board, id: &ItemId) -> Vec<String> {
    item_properties(board, id, &frame(board))
        .into_iter()
        .map(|p| p.name)
        .collect()
}

fn value(board: &Board, id: &ItemId, name: &str) -> String {
    item_properties(board, id, &frame(board))
        .into_iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} is shown"))
        .value
}

/// The board with `id` replaced by `item`, to read what the change gives.
fn with(board: &Board, id: &ItemId, item: BoardItem) -> Board {
    let mut b = board.clone();
    b.replace_item(id, item);
    b
}

#[test]
fn pad_values_go_back_unchanged() {
    let mut checked = BTreeMap::<&str, usize>::new();
    let mut modes = BTreeMap::<String, usize>::new();
    for path in BOARDS {
        let board = board(path);
        let frames = [
            Frame::default(),
            Frame {
                origin: Origin::Point(12.345, -6.789),
                y_up: true,
            },
        ];
        for f in frames {
            let f = f.resolve(&board);
            for (id, item) in board.items() {
                let BoardItem::Pad(p) = item else {
                    continue;
                };
                *modes.entry(format!("{:?}", p.padstack.mode())).or_default() += 1;
                // Every shown property, read-only ones too: an unchanged value is no change.
                for prop in item_properties(&board, id, &f) {
                    let desc = desc(&prop.name);
                    let mut copy = item.clone();
                    let v = parse_value(desc, &json!(prop.value))
                        .unwrap_or_else(|e| panic!("{path} pad {}: {e}", prop.name));
                    desc.apply(&board, id, &mut copy, v, &f)
                        .unwrap_or_else(|e| panic!("{path} pad {}: {e}", prop.name));
                    assert_eq!(&copy, item, "{path} pad {} = {}", prop.name, prop.value);
                    *checked.entry(path).or_default() += 1;
                }
            }
        }
    }
    for path in BOARDS {
        assert!(checked.get(path).is_some_and(|n| *n > 0), "{checked:?}");
    }
    for mode in ["Normal", "FrontInnerBack", "Custom"] {
        assert!(modes.contains_key(mode), "{modes:?}");
    }
}

#[test]
fn smd_to_through_hole_resets_layers() {
    let board = board(BOARDS[1]);
    let id = first(&board, |p| p.attribute() == PadAttrib::Smd);
    let before = pad(board.item(&id).unwrap()).layer_set();
    let mut item = board.item(&id).unwrap().clone();

    set_on(&board, &id, &mut item, "Pad Type", json!("Through-hole")).expect("the type sets");
    // `SetAttribute( PTH )`: every copper layer is added, the rest stay.
    let p = pad(&item);
    assert_eq!(p.attribute(), PadAttrib::Pth);
    assert_eq!(p.layer_set(), before | LayerSet::all_cu_mask());
    // An SMD pad has no hole, so the through-hole pad has none yet: CheckPad refuses it.
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue("Through hole pad has no hole.".into()))
    );
    // The hole is writable now, and with one the pad passes. KiCad's table order puts the
    // shape before the size, as a command applies them.
    set_on(&board, &id, &mut item, "Hole Shape", json!("Round")).expect("the shape sets");
    set_on(&board, &id, &mut item, "Hole Size X", json!(0.8)).expect("the hole sets");
    assert_eq!(
        pad(&item).padstack.drill.size,
        Vector2I::new(800_000, 800_000)
    );
    assert_eq!(check_pad(&board, &id, &item), Ok(()));

    // And back: `SetAttribute( SMD )` keeps one copper layer and drops the drills.
    set_on(&board, &id, &mut item, "Pad Type", json!("SMD")).expect("the type sets back");
    let p = pad(&item);
    assert_eq!(
        LayerSet(p.layer_set().0 & LayerSet::all_cu_mask().0).seq(),
        vec![PcbLayerId::B_CU]
    );
    assert_eq!(p.padstack.drill.size, Vector2I::default());
    assert_eq!(check_pad(&board, &id, &item), Ok(()));
}

#[test]
fn roundrect_ratio_clamps_at_half() {
    let board = board(PIC);
    let id = first(&board, |p| p.shape(PcbLayerId::F_CU) == PadShape::Rectangle);
    let size = pad(board.item(&id).unwrap())
        .padstack
        .size(PcbLayerId::F_CU);

    let mut item = board.item(&id).unwrap().clone();
    set_on(
        &board,
        &id,
        &mut item,
        "Pad Shape",
        json!("Rounded rectangle"),
    )
    .expect("the shape");
    // `SetFrontShape` keeps the size and gives a pad that becomes rounded the IPC ratio.
    let p = pad(&item);
    assert_eq!(p.shape(PcbLayerId::F_CU), PadShape::RoundRect);
    assert_eq!(p.padstack.size(PcbLayerId::F_CU), size);
    let min = f64::from(size.x.min(size.y));
    let ipc = (250_000.0_f64).min(min * 0.25) / min;
    assert!((p.padstack.round_rect_radius_ratio(PcbLayerId::F_CU) - ipc).abs() < 1e-12);

    let ratio = |item: &BoardItem| pad(item).padstack.round_rect_radius_ratio(PcbLayerId::F_CU);
    set_on(&board, &id, &mut item, "Corner Radius Ratio", json!(0.8)).expect("a big ratio");
    assert_eq!(ratio(&item), 0.5);
    set_on(&board, &id, &mut item, "Corner Radius Ratio", json!(-0.2)).expect("a negative one");
    assert_eq!(ratio(&item), 0.0);
    set_on(&board, &id, &mut item, "Corner Radius Ratio", json!(0.1)).expect("a fair one");
    assert_eq!(ratio(&item), 0.1);
    // A radius is a ratio of the shorter side, clamped the same way.
    set_on(&board, &id, &mut item, "Corner Radius Size", json!(100)).expect("a big radius");
    assert_eq!(ratio(&item), 0.5);
    set_on(
        &board,
        &id,
        &mut item,
        "Corner Radius Size",
        json!(min / 1e6 / 4.0),
    )
    .expect("radius");
    assert!((ratio(&item) - 0.25).abs() < 1e-9);
    let shown = with(&board, &id, item);
    assert_eq!(
        value(&shown, &id, "Corner Radius Size"),
        lf_props::number(min / 1e6 / 4.0)
    );
}

#[test]
fn corner_radius_shown_for_rounded_and_chamfered_rect() {
    // `PadHasMeaningfulRoundingRadius`: rounded and chamfered rectangles. KiCad's panel has no
    // chamfer property; the chamfer is the pad dialog's.
    assert!(
        properties_of("pad")
            .iter()
            .all(|d| !d.name.to_lowercase().contains("chamfer")),
        "no chamfer property"
    );
    let board = board(PIC);
    let id = first(&board, |p| p.shape(PcbLayerId::F_CU) == PadShape::Rectangle);
    for (shape, shown) in [
        ("Circle", false),
        ("Rectangle", false),
        ("Oval", false),
        ("Trapezoid", false),
        ("Rounded rectangle", true),
        ("Chamfered rectangle", true),
        ("Custom", false),
    ] {
        let item = set(&board, &id, "Pad Shape", json!(shape)).expect("the shape sets");
        let b = with(&board, &id, item);
        let names = names(&b, &id);
        for name in ["Corner Radius Ratio", "Corner Radius Size"] {
            assert_eq!(names.iter().any(|n| n == name), shown, "{shape}: {names:?}");
        }
        // A circle has one size.
        assert_eq!(
            names.iter().any(|n| n == "Size Y"),
            shape != "Circle",
            "{shape}: {names:?}"
        );
    }
}

#[test]
fn a_through_hole_pad_without_a_hole_is_refused() {
    let board = board(PIC);
    let id = first(&board, |p| p.attribute() == PadAttrib::Pth);
    assert_eq!(check_pad(&board, &id, board.item(&id).unwrap()), Ok(()));
    // `PositiveIntValidator` takes zero; CheckPad doesn't.
    let item = set(&board, &id, "Hole Size X", json!(0)).expect("the validator takes zero");
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue("Through hole pad has no hole.".into()))
    );
    assert!(matches!(
        set(&board, &id, "Hole Size X", json!(-0.1)),
        Err(PropError::BadValue(_))
    ));
}

#[test]
fn a_pad_error_shared_by_its_layers_is_given_once() {
    // The front, inner and back layers all have the too-small hole: KiCad's dialog repeats
    // the message for each layer, the API says it once.
    let board = board(BOARDS[2]);
    let id = first(&board, |p| {
        p.attribute() == PadAttrib::Pth && p.padstack.mode() == PadstackMode::FrontInnerBack
    });
    let mut item = board.item(&id).unwrap().clone();
    if let BoardItem::Pad(p) = &mut item {
        p.padstack.drill.size = Vector2I::new(3, 3);
    }
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue(
            "PTH pad hole size must be larger than 0.000004 mm".into()
        ))
    );
}

#[test]
fn an_invalid_pad_is_refused_only_when_its_own_properties_change() {
    // An invalid pad in the file, or one a change left invalid, is refused only when a
    // command sets one of its own properties and then checks it.
    let board = board(PIC);
    let id = first(&board, |p| p.attribute() == PadAttrib::Pth);
    let mut item = board.item(&id).unwrap().clone();
    if let BoardItem::Pad(p) = &mut item {
        p.padstack.drill.size = Vector2I::new(0, 0);
    }
    let board = with(&board, &id, item);
    let mut item = board.item(&id).unwrap().clone();
    set_on(&board, &id, &mut item, "Pin Name", json!("X")).expect("the name sets");
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue("Through hole pad has no hole.".into()))
    );
}

#[test]
fn a_hole_larger_than_the_pad_is_only_a_warning() {
    // "PTH pad hole leaves no copper" is a warning (`DRCE_PADSTACK`), which doesn't refuse.
    let board = board(PIC);
    let id = first(&board, |p| {
        p.attribute() == PadAttrib::Pth && p.padstack.drill.shape == DrillShape::Circle
    });
    let size = pad(board.item(&id).unwrap())
        .padstack
        .size(PcbLayerId::F_CU);
    let hole = f64::from(size.x.max(size.y)) / 1e6 * 2.0;
    let item = set(&board, &id, "Hole Size X", json!(hole)).expect("the hole sets");
    assert!(pad(&item).padstack.drill.size.x > size.x.max(size.y));
    assert_eq!(check_pad(&board, &id, &item), Ok(()));
}

#[test]
fn check_pad_quotes_kicads_errors() {
    let board = board(BOARDS[1]);
    let id = first(&board, |p| p.attribute() == PadAttrib::Smd);
    let mut item = board.item(&id).unwrap().clone();
    if let BoardItem::Pad(p) = &mut item {
        p.padstack.drill.size = Vector2I::new(300_000, 300_000);
    }
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue("SMD pad has a hole".into()))
    );

    let mut item = board.item(&id).unwrap().clone();
    if let BoardItem::Pad(p) = &mut item {
        p.padstack.set_size(Vector2I::new(0, 0), PcbLayerId::F_CU);
    }
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue("Pad must have a positive size".into()))
    );

    let mut item = board.item(&id).unwrap().clone();
    set_on(&board, &id, &mut item, "Pad Type", json!("Non-component")).unwrap();
    if let BoardItem::Pad(p) = &mut item {
        p.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_MASK]));
    }
    assert_eq!(
        check_pad(&board, &id, &item),
        Err(PropError::BadValue(
            "Non-component pad has no copper layers".into()
        ))
    );
}

#[test]
fn pad_number_and_net_set_in_place() {
    let board = board(PIC);
    let id = first(&board, |p| {
        p.net.is_some() && p.attribute() == PadAttrib::Pth
    });
    let before = pad(board.item(&id).unwrap()).clone();
    let other = board
        .nets
        .iter()
        .map(|n| n.name.clone())
        .find(|n| !n.is_empty() && Some(n) != before.net.as_ref())
        .expect("another net");
    let fps = board
        .items()
        .filter(|(_, i)| matches!(i, BoardItem::Footprint(_)))
        .count();

    let mut item = board.item(&id).unwrap().clone();
    set_on(&board, &id, &mut item, "Pad Number", json!("42")).expect("the number sets");
    set_on(&board, &id, &mut item, "Net", json!(other)).expect("the net sets");
    let mut expected = before.clone();
    expected.number = "42".into();
    expected.net = Some(other.clone());
    assert_eq!(pad(&item), &expected);
    // The change is the pad's: the board around it, its footprint included, is as it was.
    let changed = with(&board, &id, item);
    assert_eq!(
        changed
            .items()
            .filter(|(_, i)| matches!(i, BoardItem::Footprint(_)))
            .count(),
        fps
    );
    assert_eq!(value(&changed, &id, "Pad Number"), "42");
    assert_eq!(value(&changed, &id, "Net"), other);

    // No net clears it; a net the board doesn't have is refused for the command to handle.
    let item = set(&board, &id, "Net", json!("")).expect("no net");
    assert_eq!(pad(&item).net, None);
    assert_eq!(
        set(&board, &id, "Net", json!("NO_SUCH_NET")),
        Err(PropError::UnknownNet("NO_SUCH_NET".into()))
    );

    // An unplated pad has no number and no net.
    let item = set(&board, &id, "Pad Type", json!("NPTH, mechanical")).expect("the type sets");
    let npth = with(&board, &id, item.clone());
    let shown = names(&npth, &id);
    assert!(
        !shown.iter().any(|n| n == "Net" || n == "Pad Number"),
        "{shown:?}"
    );
    let mut item = item;
    assert_eq!(
        set_on(&npth, &id, &mut item, "Net", json!(other)),
        Err(PropError::NotShown)
    );
}

#[test]
fn a_custom_padstack_hides_shape_and_size() {
    // `hasNormalPadstack`: the panel edits only a pad that is the same on every layer.
    let board = board(BOARDS[2]);
    let mut seen = 0;
    for (id, item) in board.items() {
        let BoardItem::Pad(p) = item else { continue };
        let names = names(&board, id);
        let normal = p.padstack.mode() == PadstackMode::Normal;
        for name in ["Pad Shape", "Size X", "Size Y"] {
            assert_eq!(names.iter().any(|n| n == name), normal, "{names:?}");
        }
        if !normal {
            seen += 1;
            assert!(names.iter().any(|n| n == "Zone Connection Style"));
            assert_eq!(
                set(&board, id, "Size X", json!(3)),
                Err(PropError::NotShown)
            );
        }
    }
    assert!(seen > 0);
}

#[test]
fn overrides_apply_to_every_layer_of_the_padstack() {
    let board = board(BOARDS[2]);
    let id = first(&board, |p| {
        p.padstack.mode() == PadstackMode::FrontInnerBack
    });
    let mut item = board.item(&id).unwrap().clone();
    set_on(
        &board,
        &id,
        &mut item,
        "Zone Connection Style",
        json!("Solid"),
    )
    .unwrap();
    set_on(&board, &id, &mut item, "Thermal Relief Gap", json!(0.3)).unwrap();
    set_on(
        &board,
        &id,
        &mut item,
        "Thermal Relief Spoke Angle",
        json!(30),
    )
    .unwrap();
    let p = pad(&item);
    for layer in p.padstack.unique_layers() {
        assert_eq!(p.padstack.zone_connection(layer), Some(2), "{layer:?}");
        assert_eq!(p.padstack.thermal_gap(layer), Some(300_000), "{layer:?}");
        assert_eq!(
            p.padstack.thermal_spoke_angle(layer),
            lf_geom::EdaAngle(30.0),
            "{layer:?}"
        );
    }
    // `RangeIntValidator< 0.025 mm, INT_MAX >`.
    assert!(matches!(
        set(&board, &id, "Thermal Relief Spoke Width", json!(0.01)),
        Err(PropError::BadValue(_))
    ));
    let item = set(&board, &id, "Thermal Relief Spoke Width", json!(0.5)).unwrap();
    let p = pad(&item);
    for layer in p.padstack.unique_layers() {
        assert_eq!(p.padstack.thermal_spoke_width(layer), Some(500_000));
    }
    // A margin goes on both sides; `null` clears it.
    let item = set(&board, &id, "Soldermask Margin Override", json!(-0.05)).unwrap();
    let p = pad(&item);
    assert_eq!(p.padstack.front_outer.solder_mask_margin, Some(-50_000));
    assert_eq!(p.padstack.back_outer.solder_mask_margin, Some(-50_000));
    let b = with(&board, &id, item.clone());
    let mut item = item;
    set_on(
        &b,
        &id,
        &mut item,
        "Soldermask Margin Override",
        json!(null),
    )
    .unwrap();
    assert_eq!(pad(&item).padstack.front_outer.solder_mask_margin, None);
}

#[test]
fn position_orientation_and_size_go_through_the_footprint() {
    let board = board(PIC);
    let id = first(&board, |p| {
        p.shape(PcbLayerId::F_CU) == PadShape::Oval && p.lib_orientation.0 == 0.0
    });
    let owner = board
        .index()
        .listed_by(&id)
        .iter()
        .find_map(|o| match board.item(o) {
            Some(BoardItem::Footprint(fp)) => Some(fp.transform),
            _ => None,
        })
        .expect("a footprint's pad");
    let mut item = board.item(&id).unwrap().clone();
    set_on(&board, &id, &mut item, "Position X", json!(100)).unwrap();
    set_on(&board, &id, &mut item, "Position Y", json!(-50)).unwrap();
    set_on(&board, &id, &mut item, "Orientation", json!(45)).unwrap();
    set_on(&board, &id, &mut item, "Size X", json!(3)).unwrap();
    let p = pad(&item);
    assert_eq!(
        p.position(Some(&owner)),
        Vector2I::new(100_000_000, -50_000_000)
    );
    assert_eq!(p.orientation(Some(&owner)), lf_geom::EdaAngle(45.0));
    assert_eq!(p.size(PcbLayerId::F_CU, Some(&owner)).x, 3_000_000);
    let b = with(&board, &id, item);
    assert_eq!(value(&b, &id, "Position X"), "100");
    assert_eq!(value(&b, &id, "Position Y"), "-50");
    assert_eq!(value(&b, &id, "Orientation"), "45");
    assert_eq!(value(&b, &id, "Size X"), "3");
    // A circle keeps one size.
    let circle = first(&board, |p| p.shape(PcbLayerId::F_CU) == PadShape::Circle);
    let item = set(&board, &circle, "Size X", json!(2.5)).unwrap();
    assert_eq!(
        pad(&item).padstack.size(PcbLayerId::F_CU),
        Vector2I::new(2_500_000, 2_500_000)
    );
    // `SetSizeXProp` ignores a size of zero or less; here it is refused.
    assert!(matches!(
        set(&board, &circle, "Size X", json!(0)),
        Err(PropError::BadValue(_))
    ));
}

#[test]
fn hole_properties_follow_the_pad_type_and_hole_shape() {
    let board = board(PIC);
    let id = first(&board, |p| {
        p.attribute() == PadAttrib::Pth && p.padstack.drill.shape == DrillShape::Circle
    });
    let shown = names(&board, &id);
    // A round hole has one size and can be post-machined.
    assert!(!shown.iter().any(|n| n == "Hole Size Y"), "{shown:?}");
    assert!(shown.iter().any(|n| n == "Top Post-machining"), "{shown:?}");
    assert!(
        !shown.iter().any(|n| n == "Top Counterbore Depth"),
        "{shown:?}"
    );

    let mut item = board.item(&id).unwrap().clone();
    set_on(
        &board,
        &id,
        &mut item,
        "Top Post-machining",
        json!("Counterbore"),
    )
    .unwrap();
    assert_eq!(
        pad(&item).padstack.front_post_machining.mode,
        Some(PostMachiningMode::Counterbore)
    );
    let b = with(&board, &id, item.clone());
    let shown = names(&b, &id);
    for name in ["Top Post-machining Size", "Top Counterbore Depth"] {
        assert!(shown.iter().any(|n| n == name), "{shown:?}");
    }
    assert!(
        !shown.iter().any(|n| n == "Top Countersink Angle"),
        "{shown:?}"
    );
    set_on(&b, &id, &mut item, "Top Counterbore Depth", json!(0.4)).unwrap();
    assert_eq!(pad(&item).padstack.front_post_machining.depth, 400_000);

    // An oblong hole shows both sizes, and no post-machining.
    let item = set(&board, &id, "Hole Shape", json!("Oblong")).unwrap();
    let b = with(&board, &id, item);
    let shown = names(&b, &id);
    assert!(shown.iter().any(|n| n == "Hole Size Y"), "{shown:?}");
    assert!(
        !shown.iter().any(|n| n == "Top Post-machining"),
        "{shown:?}"
    );

    // An SMD pad can't have a hole: the hole properties are read-only.
    let smd = with(
        &board,
        &id,
        set(&board, &id, "Pad Type", json!("SMD")).unwrap(),
    );
    let mut item = smd.item(&id).unwrap().clone();
    assert_eq!(
        set_on(&smd, &id, &mut item, "Hole Size X", json!(1)),
        Err(PropError::ReadOnly)
    );
}

#[test]
fn backdrill_size_shown_only_with_a_backdrill_mode() {
    let board = board(PIC);
    let id = first(&board, |p| {
        p.attribute() == PadAttrib::Pth && p.padstack.drill.shape == DrillShape::Circle
    });
    let sizes = [
        "Bottom Backdrill Size",
        "Bottom Backdrill Must-Cut",
        "Top Backdrill Size",
        "Top Backdrill Must-Cut",
    ];
    // The mode always shows for a pad with a round hole; the sizes follow it.
    let shown = names(&board, &id);
    assert!(shown.iter().any(|n| n == "Backdrill Mode"), "{shown:?}");
    assert_eq!(value(&board, &id, "Backdrill Mode"), "No backdrill");
    for n in sizes {
        assert!(!shown.iter().any(|x| x == n), "{n} {shown:?}");
    }
    assert_eq!(
        set(&board, &id, "Top Backdrill Size", json!(0.4)),
        Err(PropError::NotShown)
    );

    let hole = pad(board.item(&id).unwrap()).padstack.drill.size.x;
    let item = set(&board, &id, "Backdrill Mode", json!("Backdrill top")).unwrap();
    // KiCad sizes a new backdrill at 1.1 times the hole, truncated.
    let size = &pad(&item).padstack.secondary_drill.size;
    assert_eq!(size.x, (f64::from(hole) * 1.1) as i32);
    assert_eq!(pad(&item).padstack.secondary_drill.start, PcbLayerId::F_CU);
    let top = with(&board, &id, item);
    let shown = names(&top, &id);
    assert!(shown.iter().any(|n| n == "Top Backdrill Size"), "{shown:?}");
    assert!(
        shown.iter().any(|n| n == "Top Backdrill Must-Cut"),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|n| n.starts_with("Bottom Backdrill")),
        "{shown:?}"
    );
    assert_eq!(value(&top, &id, "Top Backdrill Must-Cut"), "F.Cu");

    // Both sides.
    let item = set(&top, &id, "Backdrill Mode", json!("Backdrill both")).unwrap();
    let both = with(&top, &id, item);
    let shown = names(&both, &id);
    for n in sizes {
        assert!(shown.iter().any(|x| x == n), "{n} {shown:?}");
    }
    let mut item = both.item(&id).unwrap().clone();
    set_on(
        &both,
        &id,
        &mut item,
        "Bottom Backdrill Must-Cut",
        json!("F.Cu"),
    )
    .unwrap();
    set_on(&both, &id, &mut item, "Bottom Backdrill Size", json!(1.2)).unwrap();
    assert_eq!(pad(&item).padstack.tertiary_drill.end, PcbLayerId::F_CU);
    assert_eq!(pad(&item).padstack.tertiary_drill.size.x, 1_200_000);

    // An oblong hole shows no backdrill sizes, whatever the mode.
    let item = set(&both, &id, "Hole Shape", json!("Oblong")).unwrap();
    let oblong = with(&both, &id, item);
    let shown = names(&oblong, &id);
    assert!(shown.iter().any(|n| n == "Backdrill Mode"), "{shown:?}");
    for n in sizes {
        assert!(!shown.iter().any(|x| x == n), "{n} {shown:?}");
    }
}

#[test]
fn pad_backdrill_setters_give_back_what_the_getters_read() {
    // The setter, given the value its getter reads, leaves the pad as it was, but for the
    // shape of a backdrill, which `SetBackdrillMode` and `SetBackdrillSize` make round.
    let mut checked = 0;
    for path in [
        "qa/data/pcbnew/odbpp/pad_backdrill.kicad_pcb",
        "qa/data/pcbnew/odbpp/slot_machining.kicad_pcb",
        "qa/data/pcbnew/padstacks.kicad_pcb",
    ] {
        let board = board(path);
        let f = frame(&board);
        for (id, item) in board.items() {
            let BoardItem::Pad(before) = item else {
                continue;
            };
            for name in [
                "Backdrill Mode",
                "Bottom Backdrill Size",
                "Bottom Backdrill Must-Cut",
                "Top Backdrill Size",
                "Top Backdrill Must-Cut",
            ] {
                let desc = desc(name);
                if !(desc.available)(&board, id, item) {
                    continue;
                }
                let Some(shown) = (desc.get)(&board, id, item, &f).display() else {
                    continue;
                };
                let mut copy = item.clone();
                let v = parse_value(desc, &json!(shown)).unwrap();
                (desc.set.expect("a setter"))(&board, id, &mut copy, v, &f)
                    .unwrap_or_else(|e| panic!("{path} {name} = {shown}: {e}"));
                // Only the shape of a backdrill the file gave none may differ: round, on the
                // sides the setter touches (the mode both, a size one, a layer none).
                let sides = match name {
                    "Backdrill Mode" => [true, true],
                    "Top Backdrill Size" => [true, false],
                    "Bottom Backdrill Size" => [false, true],
                    _ => [false, false],
                };
                let mut expected = before.clone();
                for drill in [
                    &mut expected.padstack.secondary_drill,
                    &mut expected.padstack.tertiary_drill,
                ] {
                    let touched = (sides[0] && drill.start == PcbLayerId::F_CU)
                        || (sides[1] && drill.start == PcbLayerId::B_CU);
                    if touched && drill.size.x > 0 && drill.shape == DrillShape::Undefined {
                        drill.shape = DrillShape::Circle;
                    }
                }
                assert_eq!(copy, BoardItem::Pad(expected), "{path} {name} = {shown}");
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn an_smd_pad_takes_a_backdrill_mode_too() {
    // `Backdrill Mode` has no writeability rule, unlike the hole's properties.
    let board = board(PIC);
    let id = first(&board, |p| p.attribute() == PadAttrib::Smd);
    let item = set(&board, &id, "Backdrill Mode", json!("Backdrill top")).unwrap();
    // With no hole to size it from, the backdrill has size 0 and so doesn't exist (KiCad keys
    // its presence on the size); the setter still ran.
    assert_eq!(pad(&item).padstack.secondary_drill.start, PcbLayerId::F_CU);
    assert_eq!(
        pad(&item).padstack.backdrill_mode(),
        lf_board::BackdrillMode::NoBackdrill
    );
}
