// Ported from KiCad: qa/tests/pcbnew/test_cam_backdrill.cpp (PadBackdrillCamOutputs, OffStackPadBackdrillIsSkipped) @ 717864d
// Deliberate differences: there are no drill file writers, so the cases check the spans and operations the writers are fed: a pad backdrill shares its span with a via's, and a backdrill to a layer the board lacks makes no span. `backdrill_stub_is_the_stackup_depth` is Leadframe's own; KiCad's tests pin no stub length, so its value is worked out by hand from `GetDrillDepth`.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::drill_enumerator::{enumerate_drill_operations, enumerate_drill_spans};
use lf_board::drill_operation::{DrillOpKind, DrillOperation, DrillQuery};
use lf_board::padstack::{DrillProps, DrillShape};
use lf_board::{Board, BoardItem, DrillSpan, ItemId, Kiid, PcbLayerId};
use lf_geom::{Vector2I, mm_to_iu};
use lf_pcb_io::read_board;

const IN2: PcbLayerId = PcbLayerId(6);

fn uuid(n: u32) -> ItemId {
    Kiid::parse(&format!("00000000-0000-0000-0000-{n:012x}")).unwrap()
}

/// A board of `layers` copper layers with a through via at the origin (0.6 mm drill) and a
/// footprint whose plated pads (1.475 mm drill) sit at `pads` mm along X.
fn board(layers: usize, pads: &[f64], setup: &str) -> Board {
    let copper = match layers {
        2 => r#"(0 "F.Cu" signal) (2 "B.Cu" signal)"#,
        _ => r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"#,
    };
    let pads: String = pads
        .iter()
        .enumerate()
        .map(|(i, x)| {
            format!(
                r#"(pad "{}" thru_hole circle (at {x} 0) (size 2 2) (drill 1.475) (layers "*.Cu" "*.Mask") (uuid "{}"))"#,
                i + 1,
                uuid(10 + i as u32)
            )
        })
        .collect();
    let text = format!(
        r#"(kicad_pcb (version 20261217) (generator "pcbnew") (generator_version "11.0")
(layers {copper} (25 "Edge.Cuts" user))
(setup {setup})
(via (at 0 0) (size 1.1) (drill 0.6) (layers "F.Cu" "B.Cu") (uuid "{}"))
(footprint "Test" (layer "F.Cu") (uuid "{}") (at 0 0) {pads}))"#,
        uuid(1),
        uuid(2),
    );
    read_board(&text).unwrap()
}

fn backdrill(size: f64, start: PcbLayerId, end: PcbLayerId) -> DrillProps {
    DrillProps {
        size: Vector2I::new(mm_to_iu(size), mm_to_iu(size)),
        shape: DrillShape::Circle,
        start,
        end,
        is_filled: None,
        is_capped: None,
    }
}

fn set_tertiary(board: &mut Board, id: ItemId, drill: DrillProps) {
    match board.item_mut(&id) {
        Some(BoardItem::Via(v)) => v.padstack.tertiary_drill = drill,
        Some(BoardItem::Pad(p)) => p.padstack.tertiary_drill = drill,
        _ => panic!("no hole {id:?}"),
    }
}

fn operations(board: &Board, span: DrillSpan) -> Vec<DrillOperation> {
    enumerate_drill_operations(
        board,
        &DrillQuery {
            span,
            merge_pth_npth: true,
            ..DrillQuery::default()
        },
    )
}

/// `PadBackdrillCamOutputs`: a pad backdrilled from B.Cu over the same span as a via goes to
/// that span's drill, with the via's.
#[test]
fn a_pad_backdrill_shares_the_via_backdrill_span() {
    let mut board = board(4, &[5.0], "");
    set_tertiary(
        &mut board,
        uuid(10),
        backdrill(2.0, PcbLayerId::B_CU, PcbLayerId::B_CU),
    );
    set_tertiary(
        &mut board,
        uuid(1),
        backdrill(1.2, PcbLayerId::B_CU, PcbLayerId::B_CU),
    );
    let span = DrillSpan::new(PcbLayerId::B_CU, PcbLayerId::B_CU, true, false);
    assert_eq!(
        enumerate_drill_spans(&board),
        vec![DrillSpan::default(), span]
    );
    let ops = operations(&board, span);
    let found: Vec<_> = ops
        .iter()
        .map(|op| (op.kind, op.diameter, op.position))
        .collect();
    assert_eq!(
        found,
        vec![
            (
                DrillOpKind::TertiaryDrill,
                mm_to_iu(1.2),
                Vector2I::new(0, 0)
            ),
            (
                DrillOpKind::TertiaryDrill,
                mm_to_iu(2.0),
                Vector2I::new(mm_to_iu(5.0), 0)
            ),
        ]
    );
}

/// `OffStackPadBackdrillIsSkipped`: on a two-layer board, a pad backdrill that ends on In2.Cu
/// makes no span, while the one that stays on the board's layers is still drilled.
#[test]
fn a_backdrill_to_a_layer_the_board_lacks_is_skipped() {
    let mut board = board(2, &[0.0, 5.0], "");
    set_tertiary(&mut board, uuid(10), backdrill(2.0, PcbLayerId::B_CU, IN2));
    set_tertiary(
        &mut board,
        uuid(11),
        backdrill(2.0, PcbLayerId::B_CU, PcbLayerId::B_CU),
    );
    let on_stack = DrillSpan::new(PcbLayerId::B_CU, PcbLayerId::B_CU, true, false);
    assert_eq!(
        enumerate_drill_spans(&board),
        vec![DrillSpan::default(), on_stack]
    );
    let ops = operations(&board, on_stack);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].position, Vector2I::new(mm_to_iu(5.0), 0));
    // The off-stack pad is still drilled through.
    assert!(
        operations(&board, DrillSpan::default())
            .iter()
            .any(|op| op.source == uuid(10))
    );
}

const STACKUP: &str = r#"(stackup
  (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
  (layer "F.Cu" (type "copper") (thickness 0.035))
  (layer "dielectric 1" (type "prepreg") (thickness 0.2))
  (layer "In1.Cu" (type "copper") (thickness 0.035))
  (layer "dielectric 2" (type "core") (thickness 1.0))
  (layer "In2.Cu" (type "copper") (thickness 0.035))
  (layer "dielectric 3" (type "prepreg") (thickness 0.2))
  (layer "B.Cu" (type "copper") (thickness 0.035))
  (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01)))"#;

/// A backdrill's stub length is `GetDrillDepth` from its start to its must-cut layer: from
/// B.Cu to In2.Cu that is B.Cu, the prepreg and In2.Cu in full (0.035 + 0.2 + 0.035 mm), and
/// half the core past In2.Cu (0.5 mm), with the masks left out.
#[test]
fn backdrill_stub_is_the_stackup_depth() {
    let mut board = board(4, &[], STACKUP);
    let stackup = board.design_settings.stackup.clone();
    let want = mm_to_iu(0.035 + 0.2 + 0.035 + 0.5);
    assert_eq!(stackup.drill_depth(PcbLayerId::B_CU, IN2), want);
    // From the front, F.Cu, the prepreg and In1.Cu, then half the core.
    assert_eq!(
        stackup.drill_depth(PcbLayerId::F_CU, PcbLayerId::IN1_CU),
        want
    );

    set_tertiary(&mut board, uuid(1), backdrill(0.8, PcbLayerId::B_CU, IN2));
    let span = DrillSpan::new(PcbLayerId::B_CU, IN2, true, false);
    let ops = operations(&board, span);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].stub_length, Some(want));
}
