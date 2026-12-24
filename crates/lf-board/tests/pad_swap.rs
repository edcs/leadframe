// Ported from KiCad: qa/tests/pcbnew/test_pad_swap_positions.cpp @ 717864d
// Deliberate differences: the pads sit in a footprint placed at the origin, unturned, as the footprint editor's board holds them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PAD::SwapShapePositions`: two pads swap their copper shape centres, and each keeps its
//! own shape offset and orientation.

use lf_board::pad_shape::{shape_pos, swap_shape_positions};
use lf_board::{Pad, PadAttrib, PadShape, Padstack, PadstackMode, PcbLayerId};
use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I};

fn mm(v: f64) -> i32 {
    (v * 1_000_000.0).round() as i32
}

fn fp() -> TransformTrs {
    TransformTrs::default()
}

fn round_pad(pos: Vector2I, offset: Vector2I, orient: f64) -> Pad {
    let fp = fp();
    let mut pad = Pad::default();
    pad.padstack.set_mode(PadstackMode::Normal);
    pad.set_attribute(PadAttrib::Pth);
    pad.padstack
        .set_shape(PadShape::Circle, Padstack::ALL_LAYERS);
    pad.set_size(
        Padstack::ALL_LAYERS,
        Vector2I::new(mm(2.0), mm(2.0)),
        Some(&fp),
    );
    pad.set_drill_size(Vector2I::new(mm(0.8), mm(0.8)), Some(&fp));
    pad.set_orientation(EdaAngle::from_degrees(orient), Some(&fp));
    pad.set_position(pos, Some(&fp));
    *pad.padstack.offset_mut(Padstack::ALL_LAYERS) = offset;
    pad
}

fn shape(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    shape_pos(pad, layer, Some(&fp()))
}

#[test]
fn swap_pads_without_offset() {
    let mut a = round_pad(Vector2I::new(mm(-1.5), 0), Vector2I::default(), 0.0);
    let mut b = round_pad(Vector2I::new(0, 0), Vector2I::default(), 0.0);
    let (shape_a, shape_b) = (shape(&a, PcbLayerId::F_CU), shape(&b, PcbLayerId::F_CU));

    swap_shape_positions(&mut a, &mut b, PcbLayerId::F_CU, Some(&fp()));

    assert_eq!(shape(&a, PcbLayerId::F_CU), shape_b);
    assert_eq!(shape(&b, PcbLayerId::F_CU), shape_a);
}

#[test]
fn swap_pads_when_one_has_shape_offset() {
    // Pad A holds a shape offset from its drill and anchor; pad B does not.
    let offset_a = Vector2I::new(mm(0.6), 0);
    let mut a = round_pad(Vector2I::new(mm(-1.5), mm(0.6)), offset_a, 90.0);
    let mut b = round_pad(Vector2I::new(0, 0), Vector2I::default(), 0.0);
    let (shape_a, shape_b) = (shape(&a, PcbLayerId::F_CU), shape(&b, PcbLayerId::F_CU));

    swap_shape_positions(&mut a, &mut b, PcbLayerId::F_CU, Some(&fp()));

    // The visible shape centres are exchanged; each pad keeps its own offset and orientation.
    assert_eq!(shape(&a, PcbLayerId::F_CU), shape_b);
    assert_eq!(shape(&b, PcbLayerId::F_CU), shape_a);
    assert_eq!(a.offset(PcbLayerId::F_CU, Some(&fp())), offset_a);
    assert_eq!(b.offset(PcbLayerId::F_CU, Some(&fp())), Vector2I::default());
}

#[test]
fn swap_pads_with_different_offsets() {
    let offset_a = Vector2I::new(mm(0.3), mm(0.1));
    let offset_b = Vector2I::new(mm(-0.2), mm(0.4));
    let mut a = round_pad(Vector2I::new(mm(-2.0), mm(0.5)), offset_a, 45.0);
    let mut b = round_pad(Vector2I::new(mm(2.0), mm(-0.5)), offset_b, -30.0);
    let (shape_a, shape_b) = (shape(&a, PcbLayerId::F_CU), shape(&b, PcbLayerId::F_CU));

    swap_shape_positions(&mut a, &mut b, PcbLayerId::F_CU, Some(&fp()));

    assert_eq!(shape(&a, PcbLayerId::F_CU), shape_b);
    assert_eq!(shape(&b, PcbLayerId::F_CU), shape_a);
    // Offsets and orientations stay with each pad.
    assert_eq!(a.offset(PcbLayerId::F_CU, Some(&fp())), offset_a);
    assert_eq!(b.offset(PcbLayerId::F_CU, Some(&fp())), offset_b);
}

#[test]
fn swap_is_involutive_for_two_pads() {
    let offset_a = Vector2I::new(mm(0.6), 0);
    let mut a = round_pad(Vector2I::new(mm(-1.5), mm(0.6)), offset_a, 90.0);
    let mut b = round_pad(Vector2I::new(0, 0), Vector2I::default(), 0.0);
    let (pos_a, pos_b) = (a.position(Some(&fp())), b.position(Some(&fp())));

    swap_shape_positions(&mut a, &mut b, PcbLayerId::F_CU, Some(&fp()));
    swap_shape_positions(&mut a, &mut b, PcbLayerId::F_CU, Some(&fp()));

    assert_eq!(a.position(Some(&fp())), pos_a);
    assert_eq!(b.position(Some(&fp())), pos_b);
}

#[test]
fn swap_is_involutive_for_two_pads_swapped_on_back_layer() {
    let offset_a = Vector2I::new(mm(0.6), 0);
    let mut a = round_pad(Vector2I::new(mm(-1.5), mm(0.6)), offset_a, 90.0);
    let mut b = round_pad(Vector2I::new(0, 0), Vector2I::default(), 0.0);
    let flip_layer = |l: PcbLayerId| match l {
        PcbLayerId::F_CU => PcbLayerId::B_CU,
        PcbLayerId::B_CU => PcbLayerId::F_CU,
        other => other,
    };
    for pad in [&mut a, &mut b] {
        let centre = pad.position(Some(&fp()));
        pad.flip(centre, FlipDirection::LeftRight, Some(&fp()), &flip_layer);
    }
    let (pos_a, pos_b) = (a.position(Some(&fp())), b.position(Some(&fp())));

    swap_shape_positions(&mut a, &mut b, PcbLayerId::B_CU, Some(&fp()));
    swap_shape_positions(&mut a, &mut b, PcbLayerId::B_CU, Some(&fp()));

    assert_eq!(a.position(Some(&fp())), pos_a);
    assert_eq!(b.position(Some(&fp())), pos_b);
}
