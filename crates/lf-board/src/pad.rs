// Ported from KiCad: pcbnew/pad.h, pcbnew/pad.cpp (PAD::SetOrientation, GetOrientation) @ 2608f6001b
// Deliberate differences: a placeholder holding its file UUID and the library-frame placement a footprint transform reads (`m_libPos`, `m_libOrientation`). Until this family is typed, the reader keeps these items as raw nodes and never builds one; the angle a raw pad node writes is worked out on the node.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::{EdaAngle, TransformTrs, Vector2I, format_angle};
use lf_sexpr::Node;

use crate::Kiid;
use crate::eda_text::orientation;

/// `PAD`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pad {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// `m_libPos`: the position in the footprint's library frame.
    pub lib_pos: Vector2I,
    /// `m_libOrientation`: an `EDA_ORIENTATION`, in `[0, 360)`.
    pub lib_orientation: EdaAngle,
}

impl Pad {
    /// `PAD::GetPosition` in a footprint placed by `fp`.
    pub fn fp_position(&self, fp: &TransformTrs) -> Vector2I {
        fp.apply(self.lib_pos)
    }

    /// `PAD::GetOrientation` in a footprint: the library angle plus the footprint's rotation.
    pub fn fp_orientation(&self, fp: &TransformTrs) -> EdaAngle {
        (self.lib_orientation + fp.rotate).normalized()
    }

    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// Rewrites the angle of a raw `pad` node's `(at x y [angle])` as `PAD::GetOrientation` gives
/// it once its footprint turns from `old` to `new`: the library angle `SetOrientation` stores
/// from the file's board angle, plus the new rotation. A zero angle isn't written. With `old`
/// and `new` the same, this is what a pad writes back after it is read.
pub fn turn_raw_pad_angle(node: &mut Node, old: EdaAngle, new: EdaAngle) {
    let Node::List(items) = node else {
        return;
    };
    let Some(Node::List(at_items)) = items.iter_mut().find(|c| c.head() == Some("at")) else {
        return;
    };
    // `(at x y)` or `(at x y angle)`, after the head.
    let file_angle = match at_items.get(3) {
        Some(Node::Number(n)) => n.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    let lib = orientation(EdaAngle(file_angle) - old);
    let board = (lib + new).normalized();
    at_items.truncate(3);
    if board.0 != 0.0 {
        at_items.push(Node::Number(format_angle(board.0)));
    }
}
