// Ported from KiCad: pcbnew/pcb_point.h (PCB_POINT::Move), pcbnew/pcb_point.cpp (PCB_POINT, cmp_points, Rotate, Mirror, Flip) @ 717864d
// Deliberate differences: a point keeps only its library-frame position, which the file gives; the board-frame position `m_pos` KiCad caches is worked out from the footprint's transform when asked for.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I, mirror_point};

use crate::{Kiid, PcbLayerId};

/// `DEFAULT_PT_SIZE_MM`: a point is 1 mm across.
const DEFAULT_SIZE: i32 = 1_000_000;

/// `PCB_POINT`: a reference point, written as `(point ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// `m_libPos`: the position the file gives. In a footprint it is in the footprint's library
    /// frame; on the board it is the position.
    pub lib_pos: Vector2I,
    pub size: i32,
    pub layer: PcbLayerId,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Point {
    /// `PCB_POINT( nullptr )`.
    fn default() -> Self {
        Point {
            uuid: None,
            lib_pos: Vector2I::default(),
            size: DEFAULT_SIZE,
            layer: PcbLayerId::F_CU,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Point {
    /// `GetPosition`: the library position placed by the footprint that holds the point, if any
    /// (`recomputePosition`).
    pub fn position(&self, footprint: Option<&TransformTrs>) -> Vector2I {
        match footprint {
            Some(t) => t.apply(self.lib_pos),
            None => self.lib_pos,
        }
    }

    /// `PCB_POINT::Move` for a point that isn't in a footprint: `SetPosition( GetPosition() +
    /// offset )`, where the position is the library position.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.lib_pos = self.lib_pos + offset;
    }

    /// `PCB_POINT::Rotate` for a point that isn't in a footprint: the position turns about
    /// `centre`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.lib_pos = self.lib_pos.rotate_about(centre, angle);
    }

    /// `PCB_POINT::Mirror` for a point that isn't in a footprint: the position mirrors about
    /// `centre`; the layer stays.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.lib_pos = mirror_point(self.lib_pos, centre, direction);
    }

    /// `PCB_POINT::Flip` for a point that isn't in a footprint: the position mirrors and the
    /// point goes to the other side's layer.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.mirror(centre, direction);
        self.layer = flip_layer(self.layer);
    }

    /// `PCB_POINT::Flip` inside a footprint: the library position mirrors about the axis
    /// (`lib_axis`, the flip centre in the library frame), and the layer stays.
    pub fn flip_in_footprint(&mut self, lib_axis: Vector2I, direction: FlipDirection) {
        self.lib_pos = mirror_point(self.lib_pos, lib_axis, direction);
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `PCB_POINT::cmp_points`, ending on the UUID. `a` and `b` are the points' footprint
/// transforms, when they are in footprints; a missing UUID compares by the arena key.
pub fn cmp_points(
    (a, a_key, a_fp): (&Point, Kiid, Option<&TransformTrs>),
    (b, b_key, b_fp): (&Point, Kiid, Option<&TransformTrs>),
) -> Ordering {
    let (pa, pb) = (a.position(a_fp), b.position(b_fp));
    a.layer
        .cmp(&b.layer)
        .then(pa.x.cmp(&pb.x))
        .then(pa.y.cmp(&pb.y))
        .then(a.size.cmp(&b.size))
        .then_with(|| a.uuid.unwrap_or(a_key).cmp(&b.uuid.unwrap_or(b_key)))
}
