// Ported from KiCad: pcbnew/footprint.cpp (FOOTPRINT::Move, Rotate, SetPosition, SetOrientation), pcbnew/pad.cpp (PAD::SetOrientation, GetOrientation, OnFootprintTransformed), pcbnew/pcb_text.cpp (OnFootprintTransformed, KeepUpright), pcbnew/pcb_textbox.cpp (OnFootprintTransformed) @ 2608f6001b
// Deliberate differences: the operations live on the board, because a footprint's children are arena items the footprint lists by key. Children keep their library-frame values, so moving or turning a footprint changes the footprint's transform and the board-frame values follow; only what KiCad stores again (a text's library angle, worked out from its board angle) is rewritten. A pad not typed yet is a raw node holding its board angle, so turning its footprint rewrites that angle as `PAD::GetOrientation` would give it. A raw dimension or reference image holds board coordinates that only its family can recompute, so a footprint holding one refuses to move until that family is typed. The caches KiCad refreshes (bounding boxes, courtyards, hulls, padstack orientation) aren't kept. Flipping a footprint isn't here: it has to flip its pads' layers, which needs pads typed.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moving and turning a footprint, as `FOOTPRINT::SetPosition`, `SetOrientation`, `Move` and
//! `Rotate` do.

use lf_geom::{EdaAngle, TransformTrs, Vector2I};

use crate::pad::turn_raw_pad_angle;
use crate::{Board, BoardError, BoardItem, ItemId};

impl Board {
    /// The footprint's transform and the keys of the children a transform touches.
    fn footprint_parts(
        &self,
        id: &ItemId,
    ) -> Result<(TransformTrs, Vec<ItemId>, Vec<ItemId>), BoardError> {
        match self.item(id) {
            Some(BoardItem::Footprint(fp)) => {
                // Dimensions and reference images write board coordinates, which only their
                // own families can work out again from the footprint's transform.
                if let Some(kind) = fp
                    .raw
                    .iter()
                    .filter_map(|(_, node)| node.head())
                    .find(|head| matches!(*head, "dimension" | "image"))
                {
                    return Err(BoardError::UntypedFootprintChild {
                        footprint: *id,
                        kind: kind.to_string(),
                    });
                }
                Ok((fp.transform, fp.fields.clone(), fp.drawings.clone()))
            }
            Some(_) => Err(BoardError::NotAFootprint(*id)),
            None => Err(BoardError::NoSuchItem(*id)),
        }
    }

    /// Sets the footprint's transform, then lets each child refresh what it stores from it:
    /// the `OnFootprintTransformed` loop of `SetPosition` and `SetOrientation`.
    fn apply_footprint_transform(
        &mut self,
        id: &ItemId,
        transform: TransformTrs,
    ) -> Result<(), BoardError> {
        let (old, fields, drawings) = self.footprint_parts(id)?;
        let arena = self.arena_mut();
        if let Some(BoardItem::Footprint(fp)) = arena.get_mut(id) {
            fp.transform = transform;
            // Pads that aren't typed yet hold their board angle.
            for (_, node) in &mut fp.raw {
                if node.head() == Some("pad") {
                    turn_raw_pad_angle(node, old.rotate, transform.rotate);
                }
            }
        }
        for child in fields.iter().chain(&drawings) {
            match arena.get_mut(child) {
                Some(BoardItem::Field(field)) => {
                    field.text.fp_on_footprint_transformed(&transform);
                }
                Some(BoardItem::Text(text)) => text.fp_on_footprint_transformed(&transform),
                // A text box keeps its library values; its glyphs are drawn again.
                Some(BoardItem::TextBox(text_box)) => text_box.text.render_cache = None,
                // Shapes keep their library values and bake the board values from the
                // transform; typed pads do the same.
                _ => {}
            }
        }
        Ok(())
    }

    /// `FOOTPRINT::SetPosition`: moves the footprint's anchor, and every child with it.
    pub fn set_footprint_position(&mut self, id: &ItemId, pos: Vector2I) -> Result<(), BoardError> {
        let (mut transform, _, _) = self.footprint_parts(id)?;
        transform.translate = pos;
        self.apply_footprint_transform(id, transform)
    }

    /// `FOOTPRINT::SetOrientation`: turns the footprint about its anchor. The angle is stored
    /// in `(-180, 180]`.
    pub fn set_footprint_orientation(
        &mut self,
        id: &ItemId,
        angle: EdaAngle,
    ) -> Result<(), BoardError> {
        let (mut transform, _, _) = self.footprint_parts(id)?;
        let mut new_angle = angle;
        new_angle.normalize180();
        transform.rotate = new_angle;
        self.apply_footprint_transform(id, transform)
    }

    /// `FOOTPRINT::Move`.
    pub fn move_footprint(&mut self, id: &ItemId, offset: Vector2I) -> Result<(), BoardError> {
        let (transform, _, _) = self.footprint_parts(id)?;
        if offset == Vector2I::default() {
            return Ok(());
        }
        self.set_footprint_position(id, transform.translate + offset)
    }

    /// `FOOTPRINT::Rotate`: turns the footprint about `centre`, then turns back half a turn
    /// any field or text that keeps upright and ended up upside down.
    pub fn rotate_footprint(
        &mut self,
        id: &ItemId,
        centre: Vector2I,
        angle: EdaAngle,
    ) -> Result<(), BoardError> {
        let (transform, fields, drawings) = self.footprint_parts(id)?;
        if angle.0 == 0.0 {
            return Ok(());
        }
        let new_orientation = transform.rotate + angle;
        let new_pos = transform.translate.rotate_about(centre, angle);
        self.set_footprint_position(id, new_pos)?;
        self.set_footprint_orientation(id, new_orientation)?;

        let (transform, _, _) = self.footprint_parts(id)?;
        let arena = self.arena_mut();
        for child in &fields {
            if let Some(BoardItem::Field(field)) = arena.get_mut(child) {
                field.text.fp_keep_upright(&transform);
            }
        }
        for child in &drawings {
            if let Some(BoardItem::Text(text)) = arena.get_mut(child) {
                text.fp_keep_upright(&transform);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, FieldId, Footprint, Header, Text};
    use lf_sexpr::Node;

    fn board() -> Board {
        Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        })
    }

    fn key(n: u8) -> ItemId {
        let mut b = [0; 16];
        b[15] = n;
        crate::Kiid::from_bytes(b)
    }

    fn pad_node(at: &str) -> Node {
        lf_sexpr::parse(&format!("(pad \"1\" smd rect (at {at}) (size 1 1))")).unwrap()
    }

    #[test]
    fn turning_a_raw_pad_rewrites_its_board_angle() {
        let mut node = pad_node("1 2 90");
        turn_raw_pad_angle(&mut node, EdaAngle(90.0), EdaAngle(180.0));
        assert!(lf_sexpr::to_kicad_text(&node).contains("(at 1 2 180)"));
        // Back to zero: the angle isn't written.
        turn_raw_pad_angle(&mut node, EdaAngle(180.0), EdaAngle(0.0));
        assert!(lf_sexpr::to_kicad_text(&node).contains("(at 1 2)"));
        // A pad with no angle has a library angle of minus the footprint's rotation.
        let mut node = pad_node("1 2");
        turn_raw_pad_angle(&mut node, EdaAngle(-90.0), EdaAngle(0.0));
        assert!(lf_sexpr::to_kicad_text(&node).contains("(at 1 2 90)"));
    }

    #[test]
    fn rotate_keeps_upright_text_readable() {
        // `FOOTPRINT::Rotate` turns a keep-upright field that ends up at 180 degrees or more
        // back by half a turn and swaps its justification.
        let mut b = board();
        let mut text = Text::new_in_footprint(false);
        text.text.attributes.h_align = crate::HorizAlign::Left;
        let field = Field {
            text,
            id: FieldId::Reference,
            name: String::new(),
            ordinal: 0,
        };
        b.add_owned_item(key(2), BoardItem::Field(Box::new(field)))
            .unwrap();
        let fp = Footprint {
            fields: vec![key(2)],
            ..Footprint::default()
        };
        b.add_item(key(1), BoardItem::Footprint(Box::new(fp)))
            .unwrap();
        b.rotate_footprint(&key(1), Vector2I::new(0, 0), EdaAngle(180.0))
            .unwrap();
        let Some(BoardItem::Footprint(fp)) = b.item(&key(1)) else {
            panic!()
        };
        assert_eq!(fp.orientation(), EdaAngle(180.0));
        let Some(BoardItem::Field(field)) = b.item(&key(2)) else {
            panic!()
        };
        assert_eq!(field.text.fp_text_angle(&fp.transform), EdaAngle(0.0));
        assert_eq!(field.text.text.attributes.angle, EdaAngle(180.0));
        assert_eq!(field.text.text.attributes.h_align, crate::HorizAlign::Right);
    }

    #[test]
    fn only_footprints_move() {
        let mut b = board();
        assert_eq!(
            b.set_footprint_position(&key(9), Vector2I::new(1, 1)),
            Err(BoardError::NoSuchItem(key(9)))
        );
        b.add_item(key(3), BoardItem::Text(Box::default())).unwrap();
        assert_eq!(
            b.set_footprint_orientation(&key(3), EdaAngle(90.0)),
            Err(BoardError::NotAFootprint(key(3)))
        );
    }
}
