// Ported from KiCad: pcbnew/tools/pcb_control.cpp (PCB_CONTROL::Paste and placeBoardItems: what is pasted follows the pointer from the copy's origin before it is on the board), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Flip: what several items flip about) @ 97647cd
// Deliberate differences: the items are drawn from a scratch board read from the text, not added to the board, so they have no ratsnest lines while they follow the pointer. A net name shows on them once the pointer rests. Text that isn't KiCad's clipboard or a footprint is refused, where KiCad pastes it as a text item.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A ghost: the items of clipboard or footprint text, drawn over the board where a paste would
//! put them. The replica's board is never changed.

use std::sync::Arc;

use lf_board::{Board, BoardChild, BoardItem, ItemId, ItemTransform, PcbLayerId};
use lf_geom::{Box2I, EdaAngle, FlipDirection, Vector2I};
use lf_pcb_io::clipboard::parse_clipboard;
use lf_pcb_io::read_footprint;

use crate::replica::{IU_PER_MM, Replica, to_iu};

/// Puts the one footprint of a library file's board on the front at angle 0, at `(0, 0)`, as
/// `PlaceFootprint` does: the flip, then the angle, then the position.
fn as_placed(board: &mut Board) -> Result<(), String> {
    let Some((id, at, back)) = board
        .footprints()
        .next()
        .map(|(id, fp)| (*id, fp.position(), fp.layer == PcbLayerId::B_CU))
    else {
        return Err("the file holds no footprint".into());
    };
    let apply = |board: &mut Board, turns: &[ItemTransform], offset: Vector2I| {
        let copies = board
            .previewed_copies(&[id], turns, offset)
            .map_err(|e| format!("the footprint can't be placed: {e}"))?;
        board.apply_copies(copies);
        Ok::<(), String>(())
    };
    if back {
        let flip = ItemTransform::Flip {
            centre: at,
            direction: FlipDirection::LeftRight,
        };
        apply(board, &[flip], Vector2I::default())?;
    }
    let angle = board
        .footprints()
        .next()
        .map_or(0.0, |(_, fp)| fp.orientation().as_degrees());
    if angle != 0.0 {
        let turn = ItemTransform::Rotate {
            centre: at,
            angle: EdaAngle::from_degrees(-angle),
        };
        apply(board, &[turn], Vector2I::default())?;
    }
    if at != Vector2I::default() {
        apply(board, &[], Vector2I::new(-at.x, -at.y))?;
    }
    Ok(())
}

/// The items drawn and where they are.
pub(crate) struct Ghost {
    board: Arc<Board>,
    /// The items held: a group's members go with their group.
    ids: Vec<ItemId>,
    turns: Vec<ItemTransform>,
    offset: Vector2I,
}

impl Replica {
    /// Draws the items of `text`, KiCad's clipboard text or a bare footprint, with their
    /// origin at `(0, 0)`, and gives their box as `[x_min, y_min, x_max, y_max]` in mm. Text
    /// that can't be read draws nothing and leaves no ghost.
    pub fn show_ghost(&mut self, text: &str) -> Result<[f64; 4], String> {
        self.end_ghost();
        let board = parse_clipboard(text).map_err(|e| {
            format!(
                "the text isn't KiCad's clipboard text, `(kicad_pcb ...)` or \
                 `(footprint ...)`: {e}"
            )
        })?;
        self.hold_ghost(board)
    }

    /// Draws the footprint of a `.kicad_mod` file's text as [`Replica::show_ghost`] draws
    /// clipboard text, but as `PlaceFootprint` holds a footprint it has just loaded: on the
    /// front, at angle 0, its anchor at `(0, 0)`.
    pub fn show_footprint_ghost(&mut self, sexpr: &str) -> Result<[f64; 4], String> {
        self.end_ghost();
        let mut board =
            read_footprint(sexpr).map_err(|e| format!("the footprint can't be read: {e}"))?;
        as_placed(&mut board)?;
        self.hold_ghost(board)
    }

    fn hold_ghost(&mut self, mut board: Board) -> Result<[f64; 4], String> {
        // The paste lands on this board, so it flips through this board's layers.
        board.layers = self.board.layers.clone();
        let tops: Vec<ItemId> = board
            .children
            .iter()
            .filter_map(|child| match child {
                BoardChild::Item(id) => Some(*id),
                BoardChild::Raw(_) => None,
            })
            .filter(|id| !matches!(board.item(id), Some(BoardItem::Constraint(_)) | None))
            .collect();
        let ids = lf_board::selection::selection(&board, &tops);
        if ids.is_empty() {
            return Err("the clipboard text holds no items".into());
        }
        self.ghost = Some(Ghost {
            board: Arc::new(board),
            ids,
            turns: Vec::new(),
            offset: Vector2I::default(),
        });
        self.place_ghost();
        let boxes = self.ghost_boxes();
        let bounds = boxes.iter().map(|(_, b)| *b).reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
        match bounds {
            Some(bounds) if self.scene.preview().is_some_and(|p| p.is_ghost()) => {
                Ok(bounds.map(|v| v / IU_PER_MM))
            }
            _ => {
                self.end_ghost();
                Err("the clipboard's items can't be drawn".into())
            }
        }
    }

    /// Puts the ghost's origin at `(x_mm, y_mm)`, its items turned by `angle` degrees
    /// counter-clockwise about it and then flipped left to right when `flip` is true, as the
    /// `paste` command's `angle` and `flip` do.
    pub fn move_ghost(
        &mut self,
        x_mm: f64,
        y_mm: f64,
        angle: f64,
        flip: bool,
    ) -> Result<(), String> {
        let offset = Vector2I::new(to_iu(x_mm)?, to_iu(y_mm)?);
        if !angle.is_finite() {
            return Err("a number was not finite".into());
        }
        let Some(ghost) = &mut self.ghost else {
            return Err("there is no ghost".into());
        };
        let centre = Vector2I::default();
        let mut turns = Vec::new();
        if angle != 0.0 {
            turns.push(ItemTransform::Rotate {
                centre,
                angle: EdaAngle::from_degrees(angle),
            });
        }
        if flip {
            turns.push(ItemTransform::Flip {
                centre,
                direction: FlipDirection::LeftRight,
            });
        }
        ghost.turns = turns;
        ghost.offset = offset;
        self.place_ghost();
        Ok(())
    }

    /// `[x, y]` in mm: the point `EDIT_TOOL::Flip` flips the ghost's items about as they are
    /// placed, or `None` for the point they are held by: a lone item flips about that one,
    /// unless it is a rectangle, a rectangular text box or a table.
    pub fn ghost_flip_pivot(&self) -> Result<Option<[f64; 2]>, String> {
        let Some(ghost) = &self.ghost else {
            return Err("there is no ghost".into());
        };
        if let [one] = ghost.ids[..]
            && !lf_board::selection::flips_about_centre(&ghost.board, &one)
        {
            return Ok(None);
        }
        let boxes = self.ghost_boxes();
        let box_of = |id: &ItemId| {
            boxes
                .iter()
                .find(|(k, _)| k == id)
                .map(|(_, [x0, y0, x1, y1])| {
                    Box2I::new(
                        Vector2I::new(*x0 as i32, *y0 as i32),
                        Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
                    )
                })
        };
        let c = lf_board::selection::selection_center(&ghost.ids, &box_of);
        Ok(Some([
            f64::from(c.x) / IU_PER_MM,
            f64::from(c.y) / IU_PER_MM,
        ]))
    }

    /// Removes the ghost.
    pub fn end_ghost(&mut self) {
        self.ghost = None;
        if self.scene.preview().is_some_and(|p| p.is_ghost()) {
            self.scene.clear_preview();
        }
    }

    /// Gives the scene the ghost, if there is one: again after the scene is built anew.
    pub(crate) fn place_ghost(&mut self) {
        if let Some(g) = &self.ghost {
            self.scene
                .set_ghost(&self.board, &g.board, &g.ids, &g.turns, g.offset);
            self.follow_preview();
        }
    }

    /// The box of each of the ghost's items as it is placed, `[x_min, y_min, x_max, y_max]`
    /// in board units.
    fn ghost_boxes(&self) -> Vec<(ItemId, [f64; 4])> {
        let Some(ghost) = self.ghost.as_ref() else {
            return Vec::new();
        };
        let mut placed = Board::clone(&ghost.board);
        if !ghost.turns.is_empty() || ghost.offset != Vector2I::default() {
            let Ok(copies) = ghost
                .board
                .previewed_copies(&ghost.ids, &ghost.turns, ghost.offset)
            else {
                return Vec::new();
            };
            placed.apply_copies(copies);
        }
        let inspector = self.scene.inspector(&self.board);
        ghost
            .ids
            .iter()
            .filter_map(|id| Some((*id, inspector.fresh_bounding_box(&placed, id)?)))
            .collect()
    }
}
