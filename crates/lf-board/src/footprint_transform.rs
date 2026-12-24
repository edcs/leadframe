// Ported from KiCad: pcbnew/footprint.cpp (FOOTPRINT::Move, Rotate, SetPosition, SetOrientation, Flip), pcbnew/pad.cpp (PAD::OnFootprintTransformed), pcbnew/zone.cpp (ZONE::OnFootprintTransformed, Flip, Mirror), pcbnew/pcb_point.cpp (PCB_POINT::Flip, OnFootprintTransformed), pcbnew/pcb_text.cpp (OnFootprintTransformed, KeepUpright), pcbnew/pcb_textbox.cpp (OnFootprintTransformed), pcbnew/pcb_dimension.cpp (OnFootprintTransformed, Mirror, Flip), pcbnew/pcb_table.cpp (OnFootprintTransformed, Flip), pcbnew/pcb_barcode.cpp, pcbnew/pcb_reference_image.cpp (Move, Rotate, Flip), pcbnew/pcb_3d_body.cpp (PCB_3D_BODY::Flip), pcbnew/board_item.cpp (GetFlippedLayer) @ 717864d
// Deliberate differences: the operations live on the board, because a footprint's children are arena items the footprint lists by key. Children keep their library-frame values, so moving or turning a footprint changes the footprint's transform and the board-frame values follow; only what KiCad stores again (a text's library angle, worked out from its board angle) is rewritten. A footprint holding a reference image whose data isn't a PNG refuses to flip, as the image's pixels can't be mirrored and written again as KiCad writes them (`BITMAP_BASE::Mirror`). A raw dimension (one in the file format before 6.0, which isn't read) holds board coordinates that only its family can recompute, so a footprint holding one refuses to move, turn or flip. A footprint's zones lose their fills when it moves, turns or flips, as `ZONE::OnFootprintTransformed` does. The caches KiCad refreshes (bounding boxes, courtyards, hulls, padstack orientation) aren't kept.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moving, turning and flipping a footprint, as `FOOTPRINT::SetPosition`, `SetOrientation`,
//! `Move`, `Rotate` and `Flip` do.

use std::sync::Arc;

use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I, mirror_val};

use crate::bitmap_mirror::Bitmap;
use crate::footprint::BodyLayer;
use crate::{Board, BoardError, BoardItem, ItemId, PcbLayerId};

/// The raw children whose board coordinates only their own family can recompute: a dimension
/// in the file format before 6.0.
const MOVE_REFUSES: &[&str] = &["dimension"];

/// The raw children a flip would have to flip as well.
const FLIP_REFUSES: &[&str] = &["dimension"];

impl Board {
    /// The footprint's transform and the keys of the children a transform touches.
    fn footprint_parts(
        &self,
        id: &ItemId,
    ) -> Result<(TransformTrs, Vec<ItemId>, Vec<ItemId>), BoardError> {
        self.footprint_parts_refusing(id, MOVE_REFUSES)
    }

    /// As `footprint_parts`, refusing a footprint that holds a raw child with one of these
    /// heads.
    fn footprint_parts_refusing(
        &self,
        id: &ItemId,
        refuses: &[&str],
    ) -> Result<(TransformTrs, Vec<ItemId>, Vec<ItemId>), BoardError> {
        match self.item(id) {
            Some(BoardItem::Footprint(fp)) => {
                if let Some(kind) = fp
                    .raw
                    .iter()
                    .filter_map(|(_, node)| node.head())
                    .find(|head| refuses.contains(head))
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

    /// Refuses a transform that would put the footprint's anchor or any board value of its
    /// children outside the `i32` range, before anything changes. Children keep library
    /// values, so each of their points is placed by `transform`; a reference image keeps a
    /// board position, which follows the footprint from `old` to `transform`; a dimension also
    /// works out a crossbar, a text position and a knee from its points, all checked in `f64`.
    pub(crate) fn check_in_range(
        &self,
        id: &ItemId,
        old: &TransformTrs,
        transform: &TransformTrs,
    ) -> Result<(), BoardError> {
        let Some(BoardItem::Footprint(fp)) = self.item(id) else {
            return Err(BoardError::NotAFootprint(*id));
        };
        let fits = |(x, y): (f64, f64)| {
            let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
            range.contains(&x.round()) && range.contains(&y.round())
        };
        let placed = |p: &Vector2I| fits(transform.apply_f64(f64::from(p.x), f64::from(p.y)));
        let followed = |p: &Vector2I| {
            let (x, y) = old.inverse_apply_f64(f64::from(p.x), f64::from(p.y));
            fits(transform.apply_f64(x, y))
        };
        let mut points: Vec<Vector2I> = vec![Vector2I::default()];
        let children = fp
            .fields
            .iter()
            .chain(&fp.drawings)
            .chain(&fp.pads)
            .chain(&fp.zones)
            .chain(&fp.points);
        for child in children {
            match self.item(child) {
                Some(BoardItem::ReferenceImage(image)) => {
                    if !followed(&image.pos) {
                        return Err(BoardError::OutOfRange { footprint: *id });
                    }
                }
                Some(BoardItem::Dimension(dim)) => {
                    points.extend([dim.start, dim.end, dim.text.text.pos]);
                    if !dim.derived_board_values(transform).into_iter().all(fits) {
                        return Err(BoardError::OutOfRange { footprint: *id });
                    }
                }
                Some(item) => library_points(item, &mut points),
                None => {}
            }
        }
        if points.iter().all(placed) {
            Ok(())
        } else {
            Err(BoardError::OutOfRange { footprint: *id })
        }
    }

    /// Refuses a flip about `centre` that would put the footprint's anchor or a board point
    /// of one of its children outside the `i32` range, before anything changes. A flip
    /// mirrors the board, so each board point mirrors about `centre`: top to bottom, and for
    /// a left-right flip (a top to bottom one, then half a turn) side to side as well. The
    /// children's library points mirror about the library origin on the way.
    fn check_flip_in_range(
        &self,
        id: &ItemId,
        transform: &TransformTrs,
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<(), BoardError> {
        let Some(BoardItem::Footprint(fp)) = self.item(id) else {
            return Err(BoardError::NotAFootprint(*id));
        };
        let in_range = |v: f64| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v.round());
        let (cx, cy) = (f64::from(centre.x), f64::from(centre.y));
        let mirrored = |(x, y): (f64, f64)| {
            // `MIRROR` works out the distance from the centre first.
            in_range(x - cx)
                && in_range(y - cy)
                && in_range(2.0 * cy - y)
                && (direction == FlipDirection::TopBottom || in_range(2.0 * cx - x))
        };
        let anchor = transform.translate;
        let mut ok = mirrored((f64::from(anchor.x), f64::from(anchor.y)));
        let mut points = Vec::new();
        let children = fp
            .fields
            .iter()
            .chain(&fp.drawings)
            .chain(&fp.pads)
            .chain(&fp.zones)
            .chain(&fp.points);
        for child in children {
            match self.item(child) {
                Some(BoardItem::Dimension(dim)) => {
                    points.extend([dim.start, dim.end, dim.text.text.pos]);
                }
                Some(item) => library_points(item, &mut points),
                None => {}
            }
        }
        for p in &points {
            ok &= p.y != i32::MIN && p.x != i32::MIN;
            ok &= mirrored(transform.apply_f64(f64::from(p.x), f64::from(p.y)));
        }
        if ok {
            Ok(())
        } else {
            Err(BoardError::OutOfRange { footprint: *id })
        }
    }

    /// Sets the footprint's transform, then lets each child refresh what it stores from it:
    /// the `OnFootprintTransformed` loop of `SetPosition` and `SetOrientation`.
    ///
    /// A reference image holds board coordinates, so the position change moves it and the
    /// orientation change (`rotation`) turns it about the footprint's anchor.
    fn apply_footprint_transform(
        &mut self,
        id: &ItemId,
        transform: TransformTrs,
        rotation: Option<EdaAngle>,
    ) -> Result<(), BoardError> {
        let (old, fields, drawings) = self.footprint_parts(id)?;
        self.check_in_range(id, &old, &transform)?;
        let delta = transform.translate - old.translate;
        let arena = self.arena_mut();
        let mut zones = Vec::new();
        if let Some(BoardItem::Footprint(fp)) = arena.get_mut(id) {
            fp.transform = transform;
            zones = fp.zones.clone();
        }
        // `ZONE::OnFootprintTransformed`: the zone's fill no longer fits.
        for zone in &zones {
            if let Some(BoardItem::Zone(zone)) = arena.get_mut(zone) {
                zone.on_footprint_transformed();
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
                Some(BoardItem::Table(table)) => table.on_footprint_transformed(),
                Some(BoardItem::Dimension(dim)) => dim.fp_on_footprint_transformed(&transform),
                // `Move( delta )` and `Rotate( rotationCenter, angleChange )`.
                Some(BoardItem::ReferenceImage(image)) => match rotation {
                    Some(change) => image.rotate(transform.translate, change),
                    None => image.move_by(delta),
                },
                // Shapes and pads keep their library values and bake the board values from
                // the transform.
                _ => {}
            }
        }
        Ok(())
    }

    /// `FOOTPRINT::SetPosition`: moves the footprint's anchor, and every child with it.
    pub fn set_footprint_position(&mut self, id: &ItemId, pos: Vector2I) -> Result<(), BoardError> {
        let (mut transform, _, _) = self.footprint_parts(id)?;
        transform.translate = pos;
        self.apply_footprint_transform(id, transform, None)
    }

    /// `FOOTPRINT::SetOrientation`: turns the footprint about its anchor. The angle is stored
    /// in `(-180, 180]`.
    pub fn set_footprint_orientation(
        &mut self,
        id: &ItemId,
        angle: EdaAngle,
    ) -> Result<(), BoardError> {
        let (mut transform, _, _) = self.footprint_parts(id)?;
        let change = angle - transform.rotate;
        let mut new_angle = angle;
        new_angle.normalize180();
        transform.rotate = new_angle;
        self.apply_footprint_transform(id, transform, Some(change))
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
        let (x, y) = lf_geom::rotate_point_f64(
            f64::from(transform.translate.x) - f64::from(centre.x),
            f64::from(transform.translate.y) - f64::from(centre.y),
            angle,
        );
        let (x, y) = (x + f64::from(centre.x), y + f64::from(centre.y));
        let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
        if !range.contains(&x.round()) || !range.contains(&y.round()) {
            return Err(BoardError::OutOfRange { footprint: *id });
        }
        let new_pos = transform.translate.rotate_about(centre, angle);
        let mut turned = transform;
        turned.translate = new_pos;
        turned.rotate = new_orientation;
        turned.rotate.normalize180();
        self.check_in_range(id, &transform, &turned)?;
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

    /// `FOOTPRINT::Flip`: moves the footprint to the other side of the board. The anchor
    /// mirrors about `centre` on the Y axis; every child mirrors its library-frame state top
    /// to bottom and flips its layer by the board's pairing; the rotation is negated. A
    /// left-right flip is that, then half a turn about `centre`.
    pub fn flip_footprint(
        &mut self,
        id: &ItemId,
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<(), BoardError> {
        let (transform, fields, drawings) = self.footprint_parts_refusing(id, FLIP_REFUSES)?;
        self.check_flip_in_range(id, &transform, centre, direction)?;
        // `BITMAP_BASE::Mirror` mirrors an image's pixels, which are read from its data first,
        // so data that isn't a PNG is refused before anything changes.
        let mut read_images = std::collections::HashMap::new();
        for d in &drawings {
            if let Some(BoardItem::ReferenceImage(image)) = self.item(d)
                && image.pixels.is_none()
            {
                let pixels =
                    Bitmap::read(&image.data).map_err(|_| BoardError::ImageUnreadable(*d))?;
                read_images.insert(*d, Arc::new(pixels));
            }
        }
        let (pads, zones, points) = match self.item(id) {
            Some(BoardItem::Footprint(fp)) => {
                (fp.pads.clone(), fp.zones.clone(), fp.points.clone())
            }
            _ => (Vec::new(), Vec::new(), Vec::new()),
        };

        // Move the footprint to its final position.
        let mut final_pos = transform.translate;
        final_pos.y = mirror_val(final_pos.y, centre.y);
        self.set_footprint_position(id, final_pos)?;

        let opposites = self.layers.opposites();
        let flip_layer = |layer: PcbLayerId| {
            usize::try_from(layer.0)
                .ok()
                .and_then(|n| opposites.get(n).copied())
                .unwrap_or(layer)
        };
        let layers = self.layers.clone();
        let layer_type = |layer: PcbLayerId| layers.layer_type(layer);

        let arena = self.arena_mut();
        let Some(BoardItem::Footprint(fp)) = arena.get_mut(id) else {
            return Err(BoardError::NotAFootprint(*id));
        };
        fp.layer = flip_layer(fp.layer);
        let t = fp.transform;
        let pos = t.translate;

        // Children mirror their library-frame state, so the result doesn't depend on the
        // footprint's rotation; the rotation is negated once at the end.
        const TB: FlipDirection = FlipDirection::TopBottom;
        for child in &fields {
            if let Some(BoardItem::Field(field)) = arena.get_mut(child) {
                field.text.fp_flip(&t, pos, TB, &flip_layer, &layer_type);
            }
        }
        for child in &pads {
            if let Some(BoardItem::Pad(pad)) = arena.get_mut(child) {
                pad.flip(pos, TB, Some(&t), &flip_layer);
            }
        }
        for child in &zones {
            if let Some(BoardItem::Zone(zone)) = arena.get_mut(child) {
                zone.flip_in_footprint(t.inverse_apply(pos), TB, &flip_layer);
            }
        }
        for child in &drawings {
            match arena.get_mut(child) {
                Some(BoardItem::Text(text)) => {
                    text.fp_flip(&t, pos, TB, &flip_layer, &layer_type);
                }
                Some(BoardItem::TextBox(text_box)) => {
                    text_box.fp_flip(&t, pos, TB, &flip_layer, &layer_type);
                }
                Some(BoardItem::Shape(shape)) => {
                    shape.flip_lib(t.inverse_apply(pos), TB, &flip_layer);
                }
                Some(BoardItem::Barcode(barcode)) => barcode.flip(Some(&t), pos, TB, &flip_layer),
                Some(BoardItem::Table(table)) => {
                    table.fp_flip(&t, pos, TB, &flip_layer, &layer_type);
                }
                Some(BoardItem::Dimension(dim)) => {
                    dim.fp_flip(&t, pos, TB, &flip_layer, &layer_type);
                }
                Some(BoardItem::ReferenceImage(image)) => {
                    if let Some(pixels) = read_images.remove(child) {
                        image.pixels = Some(pixels);
                    }
                    // The pixels were read above, so this can't be refused.
                    image
                        .flip(pos, TB, &flip_layer)
                        .map_err(|_| BoardError::ImageUnreadable(*child))?;
                }
                _ => {}
            }
        }

        // Points move but don't flip layer: they mirror their library position.
        for child in &points {
            if let Some(BoardItem::Point(point)) = arena.get_mut(child) {
                point.flip_in_footprint(t.inverse_apply(pos), TB);
            }
        }

        let mut new_orientation = -t.rotate;
        new_orientation.normalize180();
        let Some(BoardItem::Footprint(fp)) = arena.get_mut(id) else {
            return Err(BoardError::NotAFootprint(*id));
        };
        fp.transform.rotate = new_orientation;
        // `PCB_3D_BODY::Flip`: an extruded body on a set layer moves to its opposite.
        if let Some(body) = &mut fp.body
            && let BodyLayer::Layer(layer) = body.layer
        {
            body.layer = BodyLayer::Layer(flip_layer(layer));
        }
        let t = fp.transform;

        // Refresh what the children store from the final rotation.
        for child in &zones {
            if let Some(BoardItem::Zone(zone)) = arena.get_mut(child) {
                zone.on_footprint_transformed();
            }
        }
        for child in fields.iter().chain(&drawings) {
            match arena.get_mut(child) {
                Some(BoardItem::Field(field)) => field.text.fp_on_footprint_transformed(&t),
                Some(BoardItem::Text(text)) => text.fp_on_footprint_transformed(&t),
                Some(BoardItem::TextBox(text_box)) => text_box.text.render_cache = None,
                Some(BoardItem::Table(table)) => table.on_footprint_transformed(),
                Some(BoardItem::Dimension(dim)) => dim.fp_on_footprint_transformed(&t),
                _ => {}
            }
        }

        if direction == FlipDirection::LeftRight {
            self.rotate_footprint(id, centre, EdaAngle::ANGLE_180)?;
        }
        Ok(())
    }
}

/// The library-frame points of a footprint's child that the footprint's transform places on
/// the board: positions, ends, corners, control points and outline vertices.
fn library_points(item: &BoardItem, out: &mut Vec<Vector2I>) {
    fn shape(s: &crate::Shape, out: &mut Vec<Vector2I>) {
        out.extend([
            s.start,
            s.end,
            s.arc_mid,
            s.bezier_c1,
            s.bezier_c2,
            s.ellipse.center,
        ]);
        poly(&s.poly, out);
    }
    fn poly(p: &lf_geom::ShapePolySet, out: &mut Vec<Vector2I>) {
        out.extend(
            p.polys
                .iter()
                .flatten()
                .flat_map(|c| c.points.iter().copied()),
        );
    }
    match item {
        BoardItem::Field(f) => out.push(f.text.text.pos),
        BoardItem::Text(t) => out.push(t.text.pos),
        BoardItem::TextBox(t) => {
            out.push(t.text.pos);
            shape(&t.shape, out);
        }
        BoardItem::Shape(s) => shape(s, out),
        BoardItem::Pad(p) => out.push(p.lib_pos),
        BoardItem::Zone(z) => poly(&z.outline, out),
        BoardItem::Point(p) => out.push(p.lib_pos),
        BoardItem::Barcode(b) => out.push(b.lib_pos),
        BoardItem::Table(t) => {
            for cell in &t.cells {
                out.push(cell.text_box.text.pos);
                shape(&cell.text_box.shape, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, FieldId, Footprint, Header, Text};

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

    /// A footprint's zone fill is dropped when the footprint moves, turns or flips
    /// (`ZONE::OnFootprintTransformed`): the zone reads as unfilled with empty fills.
    #[test]
    fn a_filled_footprint_zone_is_unfilled_after_every_transform() {
        use crate::{LayerSet, PcbLayerId, Zone};
        use lf_geom::{ShapeLineChain, ShapePolySet};

        fn v(x: i32, y: i32) -> Vector2I {
            Vector2I::new(x, y)
        }
        type Transform = fn(&mut Board);
        let transforms: [(&str, Transform); 3] = [
            ("move", |b| {
                b.move_footprint(&key(1), v(1_000, 2_000)).unwrap();
            }),
            ("rotate", |b| {
                b.rotate_footprint(&key(1), v(0, 0), EdaAngle(90.0))
                    .unwrap();
            }),
            ("flip", |b| {
                b.flip_footprint(&key(1), v(0, 0), FlipDirection::TopBottom)
                    .unwrap();
            }),
        ];
        for (name, transform) in transforms {
            let mut b = board();
            let mut zone = Zone::default();
            zone.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_CU]));
            let mut outline = ShapePolySet::new();
            outline.add_outline(ShapeLineChain::from_points(
                vec![v(0, 0), v(10_000, 0), v(10_000, 10_000), v(0, 10_000)],
                true,
            ));
            zone.outline = outline.clone();
            zone.is_filled = true;
            zone.set_filled_polys_list(PcbLayerId::F_CU, outline);
            b.add_owned_item(key(2), BoardItem::Zone(Box::new(zone)))
                .unwrap();
            let fp = Footprint {
                zones: vec![key(2)],
                ..Footprint::default()
            };
            b.add_item(key(1), BoardItem::Footprint(Box::new(fp)))
                .unwrap();
            transform(&mut b);
            let Some(BoardItem::Zone(zone)) = b.item(&key(2)) else {
                panic!("{name}: no zone")
            };
            assert!(!zone.is_filled, "{name}: still marked filled");
            assert!(
                zone.filled.values().all(|f| f.is_empty()),
                "{name}: fills left"
            );
        }
    }
}
