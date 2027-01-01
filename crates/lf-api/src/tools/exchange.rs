// Ported from KiCad: pcbnew/board_exchange_footprint.cpp (BOARD::ExchangeFootprint, processTextItem, matchItemsBySimilarity), pcbnew/dialogs/dialog_exchange_footprints.cpp (DIALOG_EXCHANGE_FOOTPRINTS constructor defaults, isMatch, processMatchingFootprints, processFootprint), pcbnew/footprint_utils.cpp (ComputeFootprintShift), common/item_realignment.cpp (Snap90Degrees, ORTHO_ITEM_REALIGNER::GetTransform), pcbnew/pad.cpp, pcbnew/padstack.cpp, pcbnew/pcb_shape.cpp, common/eda_shape.cpp, common/eda_text.cpp (Levenshtein), pcbnew/pcb_text.cpp, pcbnew/pcb_textbox.cpp, pcbnew/pcb_field.cpp, pcbnew/zone.cpp, pcbnew/pcb_group.cpp, pcbnew/pcb_point.cpp, pcbnew/pcb_dimension.cpp, pcbnew/pcb_barcode.cpp, pcbnew/pcb_table.cpp, pcbnew/pcb_reference_image.cpp, common/reference_image.cpp (the Similarity of each), libs/core/include/core/kicad_algo.h (longest_common_subset) @ 97647cd
// Deliberate differences: the dialog's choices are the command's arguments, with the dialog's defaults for the mode; "selected footprints" is a list of UUIDs or references. A footprint's library footprint that can't be read is listed `not_found`, as one that isn't there. A footprint scaled by its transform is refused (`unsupported`) unless `reset_transform`, as Leadframe can't rescale one yet. Pad numbers pair up for the pad-position match in the order the existing footprint lists its pads, where KiCad's go through a hash map, and ties between equally similar items go to the earlier item in each footprint's list, where KiCad's go by pointer order. Similarity compares pad, point, text and shape positions on the board, and a zone's corners, a text box's position and a barcode's or image's position as Leadframe keeps them, in the library frame; derived data it doesn't keep (a bezier's flattened points, a custom padstack name, a pad's local ratsnest setting, a text's hyperlink) isn't compared or copied. A group with no members is 0 similar, where KiCad divides by zero. A footprint has at most one extruded 3D body here, so the existing footprint's body replaces the library's when 3D models are kept, where KiCad appends it to the library's list. A footprint unchanged by the exchange makes no change to the board, where KiCad's commit replaces it with an equal copy; one that changed is one commit for the whole call, as KiCad's is. The reporter's text is `status`, `shifted` and, in update mode, `pads` (`ComparePads`), and no revision text is formed. Outline-font text the exchange leaves without glyphs is refused when no font is found for it, as `set_properties` refuses it (`text_layout::check_layout`), where KiCad would set it in its stroke font; the library footprint's own text isn't checked as it is read, since the board's text effects may replace its face.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `exchange_footprints`: Update Footprints from Library and Change Footprints.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use lf_board::footprint::LibId;
use lf_board::footprint_defaults::{FpDefaults, apply_default_settings};
use lf_board::footprint_parity::{
    CompareFlags, compare_pads, footprint_needs_update, needs_update,
};
use lf_board::item_box::placed_shape;
use lf_board::{
    Barcode, Board, BoardItem, Dimension, EdaText, EmbeddedFileType, Field, FieldId, Footprint,
    ItemId, Kiid, Pad, PcbLayerId, ReferenceImage, Shape, Table, Text, TextBox, Zone,
};
use lf_commit::Change;
use lf_geom::arc::angle_of_vector;
use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I};
use lf_inspect::ResolvedFrame;

use crate::clipboard::str_num_cmp_no_case;
use crate::command::{Command, FootprintMatch};
use crate::dispatch::{board_error, resolve_footprint};
use crate::document::Document;
use crate::edit::fresh_kiid;
use crate::error::ApiError;
use crate::result::{ExchangeStatus, ExchangedFootprint, PadChanges};
use crate::text_layout::check_layout;
use crate::tools::global_edit::{reference_of, wild_compare};

/// What `exchange_footprints` stages: its changes and its line for each footprint.
pub(crate) struct StagedExchange {
    pub changes: Vec<Change>,
    pub footprints: Vec<ExchangedFootprint>,
}

/// The dialog's check boxes.
#[derive(Debug, Clone, Copy)]
struct Options {
    match_pad_positions: bool,
    remove_extra_text: bool,
    reset_text_layers: bool,
    reset_text_effects: bool,
    reset_text_positions: bool,
    reset_text_content: bool,
    reset_fabrication_attributes: bool,
    reset_clearance_overrides: bool,
    reset_3d_models: bool,
    reset_transform: bool,
}

/// A request: the mode, the footprints, the footprint to change to and the options.
struct Request<'a> {
    update: bool,
    matching: &'a FootprintMatch,
    new_lib_id: Option<LibId>,
    options: Options,
}

impl<'a> Request<'a> {
    fn of(command: &'a Command) -> Result<Request<'a>, ApiError> {
        let Command::ExchangeFootprints {
            mode,
            match_,
            new_lib_id,
            match_pad_positions,
            remove_extra_text,
            reset_text_layers,
            reset_text_effects,
            reset_text_positions,
            reset_text_content,
            reset_fabrication_attributes,
            reset_clearance_overrides,
            reset_3d_models,
            reset_transform,
            dry_run: _,
        } = command
        else {
            return Err(ApiError::internal(format!(
                "{} is not exchange_footprints",
                command.name()
            )));
        };
        let update = match mode.as_str() {
            "update" => true,
            "change" => false,
            other => {
                return Err(ApiError::invalid(format!(
                    "mode {other:?}: an exchange is \"update\" or \"change\""
                )));
            }
        };
        let new_lib_id = match (update, new_lib_id) {
            (true, Some(_)) => {
                return Err(ApiError::invalid(
                    "new_lib_id is for \"change\" mode; \"update\" takes each footprint's own \
                     library footprint",
                ));
            }
            (true, None) => None,
            (false, None) => {
                return Err(ApiError::invalid(
                    "\"change\" mode needs new_lib_id, the library footprint to change to",
                ));
            }
            (false, Some(text)) => {
                let id = LibId::parse(text);
                // `LIB_ID::IsValid`: an item name, and a nickname when parsed from a full ID.
                if id.item_name.is_empty() || (text.contains(':') && id.nickname.is_empty()) {
                    return Err(ApiError::invalid(format!(
                        "new_lib_id {text:?} is not a library footprint; give Library:Name"
                    )));
                }
                Some(id)
            }
        };
        // `DIALOG_EXCHANGE_FOOTPRINTS`: Update keeps the board's text, fabrication attributes
        // and scale, and Change takes everything from the library.
        let options = Options {
            match_pad_positions: match_pad_positions.unwrap_or(true),
            remove_extra_text: remove_extra_text.unwrap_or(false),
            reset_text_layers: reset_text_layers.unwrap_or(!update),
            reset_text_effects: reset_text_effects.unwrap_or(!update),
            reset_text_positions: reset_text_positions.unwrap_or(!update),
            reset_text_content: reset_text_content.unwrap_or(!update),
            reset_fabrication_attributes: reset_fabrication_attributes.unwrap_or(!update),
            reset_clearance_overrides: reset_clearance_overrides.unwrap_or(true),
            reset_3d_models: reset_3d_models.unwrap_or(true),
            reset_transform: reset_transform.unwrap_or(!update),
        };
        Ok(Request {
            update,
            matching: match_,
            new_lib_id,
            options,
        })
    }
}

/// The footprint at `id`.
fn footprint<'b>(board: &'b Board, id: &ItemId) -> Result<&'b Footprint, ApiError> {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => Ok(fp),
        _ => Err(ApiError::internal(format!("{id} is not a footprint"))),
    }
}

/// The text of the footprint's field `which`.
fn field_text(board: &Board, fp: &Footprint, which: FieldId) -> String {
    field_key(board, fp, which)
        .and_then(|k| match board.item(&k) {
            Some(BoardItem::Field(f)) => Some(f.text.text.text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The key of the footprint's field `which`.
fn field_key(board: &Board, fp: &Footprint, which: FieldId) -> Option<ItemId> {
    fp.fields
        .iter()
        .find(|k| matches!(board.item(k), Some(BoardItem::Field(f)) if f.id == which))
        .copied()
}

/// `DIALOG_EXCHANGE_FOOTPRINTS::isMatch` over the board's footprints, last first, as
/// `processMatchingFootprints` goes through them.
fn matching_footprints(board: &Board, m: &FootprintMatch) -> Result<Vec<ItemId>, ApiError> {
    let given = [
        m.all.is_some(),
        m.ids.is_some(),
        m.reference.is_some(),
        m.value.is_some(),
        m.lib_id.is_some(),
    ]
    .into_iter()
    .filter(|g| *g)
    .count();
    if given != 1 {
        return Err(ApiError::invalid(
            "match takes exactly one of all, ids, reference, value or lib_id",
        ));
    }
    if m.all == Some(false) {
        return Err(ApiError::invalid(
            "match all is true or left out; give ids, reference, value or lib_id instead",
        ));
    }
    let named: Option<HashSet<ItemId>> = match &m.ids {
        Some(ids) if ids.is_empty() => {
            return Err(ApiError::invalid("match ids names no footprints"));
        }
        Some(ids) => Some(
            ids.iter()
                .map(|id| resolve_footprint(board, id))
                .collect::<Result<_, _>>()?,
        ),
        None => None,
    };
    let lib_id = m.lib_id.as_deref().map(LibId::parse);
    let mut found: Vec<ItemId> = board
        .footprints()
        .filter(|(id, fp)| {
            if m.all.is_some() {
                true
            } else if let Some(named) = &named {
                named.contains(id)
            } else if let Some(pattern) = &m.reference {
                wild_compare(pattern, &reference_of(board, fp))
            } else if let Some(pattern) = &m.value {
                wild_compare(pattern, &field_text(board, fp, FieldId::Value))
            } else {
                lib_id.as_ref() == Some(&fp.fpid)
            }
        })
        .map(|(id, _)| *id)
        .collect();
    found.reverse();
    Ok(found)
}

impl Document {
    /// `exchange_footprints`: each footprint the request matches, exchanged for its library
    /// footprint, staged off the board, which is left as it was.
    pub(crate) fn stage_exchange_footprints(
        &mut self,
        command: &Command,
        frame: &ResolvedFrame,
    ) -> Result<StagedExchange, ApiError> {
        let request = Request::of(command)?;
        let matched = matching_footprints(&self.board, request.matching)?;
        if !request.options.reset_transform {
            for id in &matched {
                let fp = footprint(&self.board, id)?;
                if !fp.transform.has_unit_scale() {
                    return Err(ApiError::unsupported(format!(
                        "footprint {} is scaled; give reset_transform: true to take the \
                         library's scale, as a scaled footprint can't be rebuilt yet",
                        reference_of(&self.board, fp)
                    )));
                }
            }
        }
        let defaults = FpDefaults::of(&self.board, self.project_view.as_ref());
        let mut staged = StagedExchange {
            changes: Vec::new(),
            footprints: Vec::new(),
        };
        for ex in matched {
            let fp = footprint(&self.board, &ex)?;
            let reference = reference_of(&self.board, fp);
            let old_id = fp.fpid.clone();
            let new_id = request.new_lib_id.clone().unwrap_or_else(|| old_id.clone());
            let mut line = ExchangedFootprint {
                id: ex.to_string(),
                reference,
                from: old_id.format(),
                to: new_id.format(),
                status: ExchangeStatus::NotFound,
                shifted: false,
                pads: None,
            };
            let Some((mut work, new, found)) = self.exchange_source(&new_id, &defaults, frame)?
            else {
                staged.footprints.push(line);
                continue;
            };
            line.to = found.format();
            // `processFootprint`: what the library footprint changes, before it is placed.
            let updated = !request.update || footprint_needs_update(&self.board, ex, &work);
            if request.update {
                let pads = compare_pads(&self.board, &ex, &work, &new);
                line.pads = Some(PadChanges {
                    moved: pads.moved,
                    added: pads.added,
                    removed: pads.removed,
                });
            }
            let done =
                exchange_footprint(&self.board, ex, &mut work, new, &request.options, updated)?;
            line.status = if done.updated {
                ExchangeStatus::Updated
            } else {
                ExchangeStatus::Unchanged
            };
            line.shifted = done.shifted;
            staged.changes.extend(done.changes);
            staged.footprints.push(line);
        }
        // What `set_properties` refuses: outline-font text the exchange gives no glyphs, new
        // or moved or restyled, that no font is found for.
        check_layout(
            &self.board,
            &staged.changes,
            self.fonts().map(|f| f.as_ref()),
        )?;
        Ok(staged)
    }

    /// `LoadFootprintFromProject`: the library footprint `lib_id` with no nets and the board's
    /// default settings, on a board of its own with this board's layers, with new UUIDs, and
    /// the library ID it now has: `lib_id` with the nickname of the library it came from, as
    /// `FOOTPRINT_LIBRARY_ADAPTER::LoadFootprint` sets it. `None` when it can't be found or
    /// read.
    fn exchange_source(
        &mut self,
        lib_id: &LibId,
        defaults: &FpDefaults,
        frame: &ResolvedFrame,
    ) -> Result<Option<(Board, ItemId, LibId)>, ApiError> {
        let Some((sexpr, found)) = self.optional_nickname_text(lib_id) else {
            return Ok(None);
        };
        let Ok(changes) = self.staged_library_footprint(&sexpr, &found, frame, false) else {
            return Ok(None);
        };
        let Some(fp) = changes.first().map(|c| c.id) else {
            return Ok(None);
        };
        let mut work = crate::library::work_board(&self.board, &changes)?;
        apply_default_settings(&mut work, fp, defaults);
        if let Some(BoardItem::Footprint(footprint)) = work.item_mut(&fp) {
            footprint.fpid = found.clone();
        }
        Ok(Some((work, fp, found)))
    }

    /// `LoadFootprintWithOptionalNickname`: the footprint's text from its library, with the ID
    /// of the library it came from. With no nickname, the first loaded library that has it,
    /// in the order of `LIBRARY_MANAGER_ADAPTER::GetLibraryNames`
    /// (common/libraries/library_manager.cpp): the loaded rows' nicknames under
    /// `StrNumSort( IGNORE_CASE )`.
    fn optional_nickname_text(&self, lib_id: &LibId) -> Option<(String, LibId)> {
        if !lib_id.nickname.is_empty() {
            let text = self
                .library_text(&lib_id.nickname, &lib_id.item_name)
                .ok()?;
            return Some((text, lib_id.clone()));
        }
        let libraries = self.libraries();
        let mut rows = self.library_rows(&libraries);
        rows.retain(|r| r.loads);
        rows.sort_by(|a, b| str_num_cmp_no_case(&a.name, &b.name));
        rows.iter().find_map(|row| {
            let text = libraries.footprint_text(row, &lib_id.item_name).ok()?;
            let found = LibId {
                nickname: row.name.clone(),
                item_name: lib_id.item_name.clone(),
            };
            Some((text, found))
        })
    }
}

/// What exchanging one footprint did.
struct Exchanged {
    changes: Vec<Change>,
    updated: bool,
    shifted: bool,
}

/// `BOARD::ExchangeFootprint`: the footprint `ex` on `board` replaced by `new`, the library
/// footprint on `work`, as changes to `board`. `updated` is what the library footprint was
/// already known to change.
fn exchange_footprint(
    board: &Board,
    ex: ItemId,
    work: &mut Board,
    new: ItemId,
    o: &Options,
    mut updated: bool,
) -> Result<Exchanged, ApiError> {
    let ex_fp = footprint(board, &ex)?.clone();
    let lib_fp = footprint(work, &new)?.clone();
    let mut shifted = false;

    // The position and angle shift for a library footprint whose anchor or rotation moved.
    let mut pos_shift = Vector2I::default();
    let mut angle_shift = EdaAngle::ANGLE_0;
    let mut position = ex_fp.position();
    let mut orientation = ex_fp.orientation();
    if o.match_pad_positions
        && let Some((shift, turn)) = footprint_shift(board, &ex_fp, work, &lib_fp)
    {
        pos_shift = shift;
        angle_shift = turn;
        position = position + shift;
        orientation = orientation + turn;
        if shift != Vector2I::default() || turn != EdaAngle::ANGLE_0 {
            shifted = true;
        }
    }
    work.set_footprint_position(&new, position)
        .map_err(|e| board_error(&e))?;
    if lib_fp.layer != ex_fp.layer {
        work.flip_footprint(&new, position, FlipDirection::LeftRight)
            .map_err(|e| board_error(&e))?;
    }
    if footprint(work, &new)?.orientation() != orientation.normalized() {
        work.set_footprint_orientation(&new, orientation)
            .map_err(|e| board_error(&e))?;
    }
    if let Some(BoardItem::Footprint(fp)) = work.item_mut(&new) {
        fp.locked = ex_fp.locked;
        fp.height = ex_fp.height;
    }

    // New keys that take an old item's place, as `SetUuid( old->m_Uuid )`.
    let mut remap: HashMap<ItemId, ItemId> = HashMap::new();
    remap.insert(new, ex);
    let new_fp = footprint(work, &new)?.clone();
    for which in [FieldId::Reference, FieldId::Value] {
        if let (Some(n), Some(old)) = (
            field_key(work, &new_fp, which),
            field_key(board, &ex_fp, which),
        ) {
            remap.insert(n, old);
        }
    }
    let ex_t = ex_fp.transform;
    let new_t = new_fp.transform;
    let sim = |a: &ItemId, b: &ItemId| -> f64 {
        match (board.item(a), work.item(b)) {
            (Some(a), Some(b)) => similarity(board, &ex_t, a, work, &new_t, b),
            _ => 0.0,
        }
    };

    // Pads: matched pads keep their UUID and overrides unless reset.
    let pad_matches = match_by_similarity(&ex_fp.pads, &new_fp.pads, |a, b| {
        let mut s = sim(a, b);
        if let (Some(BoardItem::Pad(pa)), Some(BoardItem::Pad(pb))) = (board.item(a), work.item(b))
            && pa.number == pb.number
        {
            s += 2.0;
        }
        s
    });

    let drawing_matches = match_by_similarity(&ex_fp.drawings, &new_fp.drawings, sim);
    for list in [
        (&ex_fp.zones, &new_fp.zones),
        (&ex_fp.points, &new_fp.points),
        (&ex_fp.groups, &new_fp.groups),
    ] {
        for (old, n) in match_by_similarity(list.0, list.1, sim) {
            remap.insert(n, old);
        }
    }
    for (old, n) in &drawing_matches {
        remap.insert(*n, *old);
    }
    let user_fields = |b: &Board, fp: &Footprint| -> Vec<ItemId> {
        fp.fields
            .iter()
            .filter(|k| {
                !matches!(b.item(k), Some(BoardItem::Field(f))
                    if matches!(f.id, FieldId::Reference | FieldId::Value))
            })
            .copied()
            .collect()
    };
    let old_fields = user_fields(board, &ex_fp);
    let new_fields = user_fields(work, &new_fp);
    let field_matches = match_by_similarity(&old_fields, &new_fields, sim);
    for (old, n) in &field_matches {
        remap.insert(*n, *old);
    }

    let mut matched_pads: HashMap<ItemId, ItemId> = HashMap::new();
    for (old, n) in &pad_matches {
        remap.insert(*n, *old);
        matched_pads.insert(*n, *old);
        let Some(BoardItem::Pad(old_pad)) = board.item(old) else {
            continue;
        };
        work.edit_item(n, |item| {
            if let BoardItem::Pad(pad) = item {
                take_from_matched_pad(pad, old_pad, o.reset_clearance_overrides);
            }
        });
    }
    // Pin data and net come from the matched pad, or, as the closest pad may be another pin,
    // from the old pad with the same number, which is always the same pin.
    let old_pad = |k: &ItemId| match board.item(k) {
        Some(BoardItem::Pad(p)) => Some(p),
        _ => None,
    };
    for n in &new_fp.pads {
        let Some(BoardItem::Pad(new_pad)) = work.item(n) else {
            continue;
        };
        let mut pin = matched_pads.get(n).and_then(old_pad);
        let number = &new_pad.number;
        if !number.is_empty()
            && pin.is_none_or(|p| p.number != *number)
            && let Some(same) = ex_fp
                .pads
                .iter()
                .filter_map(old_pad)
                .find(|p| p.number == *number)
        {
            pin = Some(same);
        }
        work.edit_item(n, |item| {
            if let BoardItem::Pad(pad) = item {
                take_pin(pad, pin.map(|p| &**p));
            }
        });
    }

    let text = TextOptions {
        pos_shift,
        angle_shift,
        reset_text: o.reset_text_content,
        reset_layers: o.reset_text_layers,
        reset_effects: o.reset_text_effects,
        reset_positions: o.reset_text_positions,
    };
    let mut added_drawings = Vec::new();
    let mut handled: HashSet<ItemId> = HashSet::new();
    for old in &ex_fp.drawings {
        let Some(BoardItem::Text(old_text)) = board.item(old) else {
            continue;
        };
        let matched = drawing_matches
            .iter()
            .find(|(o2, n)| o2 == old && matches!(work.item(n), Some(BoardItem::Text(_))))
            .map(|(_, n)| *n);
        if let Some(n) = matched {
            handled.insert(n);
            work.edit_item(&n, |item| {
                if let BoardItem::Text(dest) = item {
                    process_text(old_text, &ex_t, dest, &new_t, &text, &mut updated);
                }
            });
        } else if o.remove_extra_text {
            updated = true;
        } else {
            // `Clone()`: the old text, with its UUID, where it was on the board.
            let mut copy = old_text.clone();
            keep_on_board(&mut copy, &ex_t, &new_t);
            work.add_owned_item(*old, BoardItem::Text(copy))
                .map_err(|e| board_error(&e))?;
            added_drawings.push(*old);
            handled.insert(*old);
        }
    }
    if new_fp
        .drawings
        .iter()
        .any(|k| matches!(work.item(k), Some(BoardItem::Text(_))) && !handled.contains(k))
    {
        updated = true;
    }

    // The reference keeps its text; the value takes the library's only when it stood for the
    // footprint's name.
    let value_is_name = field_text(board, &ex_fp, FieldId::Value) == ex_fp.fpid.item_name;
    for (which, reset_text) in [(FieldId::Reference, false), (FieldId::Value, value_is_name)] {
        let (Some(old), Some(n)) = (
            field_key(board, &ex_fp, which),
            field_key(work, &new_fp, which),
        ) else {
            continue;
        };
        let Some(BoardItem::Field(src)) = board.item(&old) else {
            continue;
        };
        let options = TextOptions { reset_text, ..text };
        work.edit_item(&n, |item| {
            if let BoardItem::Field(dest) = item {
                process_text(
                    &src.text,
                    &ex_t,
                    &mut dest.text,
                    &new_t,
                    &options,
                    &mut updated,
                );
            }
        });
    }

    let mut added_fields = Vec::new();
    let mut handled_fields: HashSet<ItemId> = HashSet::new();
    for old in &old_fields {
        let Some(BoardItem::Field(src)) = board.item(old) else {
            continue;
        };
        let matched = field_matches
            .iter()
            .find(|(o2, _)| o2 == old)
            .map(|(_, n)| *n);
        if let Some(n) = matched {
            handled_fields.insert(n);
            work.edit_item(&n, |item| {
                if let BoardItem::Field(dest) = item {
                    process_text(
                        &src.text,
                        &ex_t,
                        &mut dest.text,
                        &new_t,
                        &text,
                        &mut updated,
                    );
                }
            });
        } else if o.remove_extra_text {
            updated = true;
        } else {
            // The old footprint is still on the board, so its field's UUID isn't reused.
            let key = fresh_kiid()?;
            let mut copy: Field = (**src).clone();
            copy.text.uuid = Some(key);
            keep_on_board(&mut copy.text, &ex_t, &new_t);
            work.add_owned_item(key, BoardItem::Field(Box::new(copy)))
                .map_err(|e| board_error(&e))?;
            added_fields.push(key);
            handled_fields.insert(key);
        }
    }
    if new_fields.iter().any(|k| !handled_fields.contains(k)) {
        updated = true;
    }

    let Some(BoardItem::Footprint(fp)) = work.item_mut(&new) else {
        return Err(ApiError::internal(format!("{new} is not a footprint")));
    };
    fp.drawings.extend(added_drawings);
    fp.fields.extend(added_fields);
    take_footprint_settings(fp, &ex_fp, o, &mut updated);

    if !updated
        && needs_update(
            work,
            &new,
            board,
            &ex,
            CompareFlags {
                drc: false,
                instance_to_instance: true,
            },
        )
    {
        updated = true;
    }

    Ok(Exchanged {
        changes: replacement_changes(board, ex, work, new, &remap),
        updated,
        shifted,
    })
}

/// A pad takes the pin data and net of the old pad that is its pin, and with none is unconnected.
fn take_pin(pad: &mut Pad, pin: Option<&Pad>) {
    if let Some(old) = pin {
        pad.pin_function = old.pin_function.clone();
        pad.pin_type = old.pin_type.clone();
    }
    pad.net = pin.and_then(|old| old.net.clone());
}

/// A matched pad takes the old pad's clearance overrides unless they are reset.
fn take_from_matched_pad(pad: &mut Pad, old: &Pad, reset_clearance_overrides: bool) {
    if !reset_clearance_overrides {
        let all = PcbLayerId::F_CU;
        *pad.padstack.clearance_mut(all) = old.padstack.clearance(all);
        pad.set_local_solder_mask_margin(old.padstack.front_outer.solder_mask_margin);
        pad.set_local_solder_paste_margin(old.padstack.front_outer.solder_paste_margin);
        pad.set_local_solder_paste_margin_ratio(old.padstack.front_outer.solder_paste_margin_ratio);
        for layer in pad.padstack.unique_layers() {
            let from = old.padstack.copper_layer(layer).clone();
            let to = pad.padstack.copper_layer_mut(layer);
            to.zone_connection = from.zone_connection;
            to.thermal_spoke_angle = from.thermal_spoke_angle;
            to.thermal_spoke_width = from.thermal_spoke_width;
            to.thermal_gap = from.thermal_gap;
        }
    }
}

/// The rest of `ExchangeFootprint`: fabrication attributes, clearance overrides and 3D models
/// by the options, and the schematic's links always, from the existing footprint.
fn take_footprint_settings(fp: &mut Footprint, ex: &Footprint, o: &Options, updated: &mut bool) {
    if o.reset_fabrication_attributes {
        if fp.attributes != ex.attributes
            || fp.allow_missing_courtyard != ex.allow_missing_courtyard
        {
            *updated = true;
        }
    } else {
        fp.attributes = ex.attributes;
        fp.allow_missing_courtyard = ex.allow_missing_courtyard;
    }

    if o.reset_clearance_overrides {
        if ex.allow_soldermask_bridges != fp.allow_soldermask_bridges
            || ex.local_clearance != fp.local_clearance
            || ex.local_solder_mask_margin != fp.local_solder_mask_margin
            || ex.local_solder_paste_margin != fp.local_solder_paste_margin
            || ex.local_solder_paste_margin_ratio != fp.local_solder_paste_margin_ratio
            || ex.zone_connection != fp.zone_connection
        {
            *updated = true;
        }
    } else {
        fp.local_clearance = ex.local_clearance;
        fp.local_solder_mask_margin = ex.local_solder_mask_margin;
        fp.local_solder_paste_margin = ex.local_solder_paste_margin;
        fp.local_solder_paste_margin_ratio = ex.local_solder_paste_margin_ratio;
        fp.zone_connection = ex.zone_connection;
        fp.allow_soldermask_bridges = ex.allow_soldermask_bridges;
    }

    if o.reset_3d_models {
        if fp.models != ex.models {
            *updated = true;
        }
    } else {
        fp.models = ex.models.clone();
        if ex.body.is_some() {
            fp.body = ex.body.clone();
        }
        for (name, file) in &ex.embedded_files {
            if file.file_type == EmbeddedFileType::Model {
                fp.embedded_files.insert(name.clone(), file.clone());
            }
        }
    }

    fp.path = ex.path.clone();
    fp.sheetfile = ex.sheetfile.clone();
    fp.sheetname = ex.sheetname.clone();
    fp.filters = ex.filters.clone();
    fp.component_classes = ex.component_classes.clone();
    fp.variants = ex.variants.clone();
    fp.unit_info = ex.unit_info.clone();
}

/// The changes that put `new`, on `work`, in the place of `ex` on `board`: each new item under
/// the key `remap` gives it, with the old item's file UUID, what it owns and names rewritten to
/// match, and each old item the new footprint doesn't hold removed. Items left as they were
/// make no change.
fn replacement_changes(
    board: &Board,
    ex: ItemId,
    work: &Board,
    new: ItemId,
    remap: &HashMap<ItemId, ItemId>,
) -> Vec<Change> {
    let key = |k: &ItemId| *remap.get(k).unwrap_or(k);
    let file_uuid = |k: &Kiid| -> Kiid {
        match remap.get(k) {
            Some(old) => board
                .item(old)
                .and_then(BoardItem::file_uuid)
                .unwrap_or(*old),
            None => *k,
        }
    };
    let mut changes = Vec::new();
    let mut kept: HashSet<ItemId> = HashSet::new();
    for k in tree(work, new) {
        let Some(mut item) = work.item(&k).cloned() else {
            continue;
        };
        let to = key(&k);
        if let Some(old) = remap.get(&k) {
            item.set_file_uuid(board.item(old).and_then(BoardItem::file_uuid));
        }
        match &mut item {
            BoardItem::Footprint(fp) => {
                for list in [
                    &mut fp.fields,
                    &mut fp.drawings,
                    &mut fp.pads,
                    &mut fp.zones,
                    &mut fp.points,
                    &mut fp.groups,
                    &mut fp.constraints,
                ] {
                    for child in list.iter_mut() {
                        *child = key(child);
                    }
                }
            }
            BoardItem::Group(group) => {
                for member in &mut group.members {
                    *member = key(member);
                }
            }
            BoardItem::Constraint(constraint) => {
                for member in &mut constraint.members {
                    member.item = file_uuid(&member.item);
                }
            }
            _ => {}
        }
        kept.insert(to);
        let before = board.item(&to).cloned();
        if before.as_ref() != Some(&item) {
            changes.push(Change {
                id: to,
                before,
                after: Some(item),
            });
        }
    }
    for k in tree(board, ex) {
        if !kept.contains(&k)
            && let Some(item) = board.item(&k)
        {
            changes.push(Change {
                id: k,
                before: Some(item.clone()),
                after: None,
            });
        }
    }
    changes
}

/// The footprint at `root` and every item it owns.
fn tree(board: &Board, root: ItemId) -> Vec<ItemId> {
    let mut out = vec![root];
    let mut at = 0;
    while at < out.len() {
        if let Some(item) = board.item(&out[at]) {
            out.extend(Board::referenced_ids(item));
        }
        at += 1;
    }
    out
}

/// A text copied into the new footprint stays where it was on the board.
fn keep_on_board(text: &mut Text, from: &TransformTrs, to: &TransformTrs) {
    let pos = text.fp_text_pos(from);
    let angle = text.fp_text_angle(from);
    text.fp_set_text_pos(to, pos);
    text.fp_set_text_angle(to, angle);
    text.text.render_cache = None;
}

/// The shift and the reset flags `processTextItem` takes.
#[derive(Debug, Clone, Copy)]
struct TextOptions {
    pos_shift: Vector2I,
    angle_shift: EdaAngle,
    reset_text: bool,
    reset_layers: bool,
    reset_effects: bool,
    reset_positions: bool,
}

/// `PCB_TEXT::SetFPRelativePosition` in a footprint placed by `t`.
fn set_fp_relative(text: &mut Text, t: &TransformTrs, pos: Vector2I) {
    text.fp_set_text_pos(t, t.apply(pos));
}

/// `processTextItem`: the new footprint's text `dest` takes from the old one, `src`, what
/// the reset flags don't take from the library.
fn process_text(
    src: &Text,
    src_t: &TransformTrs,
    dest: &mut Text,
    dest_t: &TransformTrs,
    o: &TextOptions,
    updated: &mut bool,
) {
    if o.reset_text {
        *updated |= src.text.text != dest.text.text;
    } else {
        dest.text.text = src.text.text.clone();
    }

    if o.reset_layers {
        *updated |= src.layer != dest.layer;
        *updated |= src.text.visible != dest.text.visible;
    } else {
        dest.layer = src.layer;
        dest.text.visible = src.text.visible;
    }

    let orig_pos = dest.fp_relative_pos(dest_t);

    if o.reset_effects {
        let (a, b) = (&src.text.attributes, &dest.text.attributes);
        *updated |= a.h_align != b.h_align;
        *updated |= a.v_align != b.v_align;
        *updated |= a.size != b.size;
        *updated |= a.stroke_width != b.stroke_width;
        *updated |= src.knockout != dest.knockout;
        dest.fp_keep_upright(dest_t);
    } else {
        let mut orig_angle = dest.fp_text_angle(dest_t).normalized();
        // `SetAttributes`: the old text's attributes and position.
        dest.text.attributes = src.text.attributes.clone();
        let src_pos = src.fp_text_pos(src_t);
        dest.fp_set_text_pos(dest_t, src_pos);
        if orig_angle >= EdaAngle::ANGLE_180 && dest.text.attributes.keep_upright {
            // Text is already rotated by 180 because of 'keep upright'.
            orig_angle = orig_angle - EdaAngle::ANGLE_180;
        }
        dest.fp_set_text_angle(dest_t, orig_angle);
        dest.knockout = src.knockout;
    }

    if o.reset_positions {
        *updated |= src.fp_relative_pos(src_t) != orig_pos;
        *updated |= src.fp_text_angle(src_t) != dest.fp_text_angle(dest_t);
        set_fp_relative(dest, dest_t, orig_pos);
    } else {
        let rotated = (src.fp_relative_pos(src_t) - o.pos_shift).rotate(-o.angle_shift);
        set_fp_relative(dest, dest_t, rotated);
        dest.fp_set_text_angle(dest_t, src.fp_text_angle(src_t));
    }

    dest.locked = src.locked;
    dest.text.render_cache = None;
}

/// `matchItemsBySimilarity`: the most similar pairs first, each item in at most one pair, and
/// only pairs with a similarity above zero. Ties go to the earlier existing item, then the
/// earlier new one.
fn match_by_similarity(
    existing: &[ItemId],
    new: &[ItemId],
    score: impl Fn(&ItemId, &ItemId) -> f64,
) -> Vec<(ItemId, ItemId)> {
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    for (i, a) in existing.iter().enumerate() {
        for (j, b) in new.iter().enumerate() {
            let s = score(a, b);
            if s <= 0.0 {
                continue;
            }
            candidates.push((s, i, j));
        }
    }
    candidates.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    let mut used_existing = vec![false; existing.len()];
    let mut used_new = vec![false; new.len()];
    let mut matches = Vec::new();
    for (_, i, j) in candidates {
        if used_existing[i] || used_new[j] {
            continue;
        }
        used_existing[i] = true;
        used_new[j] = true;
        matches.push((existing[i], new[j]));
    }
    matches
}

/// `ComputeFootprintShift`: the shift and turn that bring the new footprint's uniquely
/// numbered pads onto the existing footprint's, or `None` when there's no baseline.
fn footprint_shift(
    board: &Board,
    ex: &Footprint,
    work: &Board,
    new: &Footprint,
) -> Option<(Vector2I, EdaAngle)> {
    let unique = |b: &Board, fp: &Footprint| -> Vec<(String, Vector2I)> {
        let mut result: Vec<(String, Vector2I)> = Vec::new();
        let mut seen_duplicate: HashSet<String> = HashSet::new();
        for k in &fp.pads {
            let Some(BoardItem::Pad(pad)) = b.item(k) else {
                continue;
            };
            if seen_duplicate.contains(&pad.number) {
                continue;
            }
            if let Some(at) = result.iter().position(|(n, _)| *n == pad.number) {
                result.remove(at);
                seen_duplicate.insert(pad.number.clone());
                continue;
            }
            result.push((pad.number.clone(), pad.lib_pos));
        }
        result
    };
    let existing = unique(board, ex);
    let mut new_pads = unique(work, new);
    // Pads of footprints on opposite sides are mirror images in the library frame.
    if ex.is_flipped() != new.is_flipped() {
        for (_, pos) in &mut new_pads {
            pos.y = -pos.y;
        }
    }
    let mut a = Vec::new();
    let mut b = Vec::new();
    for (number, pos) in &existing {
        if let Some((_, other)) = new_pads.iter().find(|(n, _)| n == number) {
            a.push(*pos);
            b.push(*other);
        }
    }
    let (rotation, translation) = ortho_transform(&a, &b)?;
    Some((translation.rotate(ex.orientation()), rotation))
}

/// `Snap90Degrees`.
fn snap_90(angle: EdaAngle) -> EdaAngle {
    let a = angle.normalized().as_degrees();
    if a < 45.0 {
        EdaAngle::ANGLE_0
    } else if a < 135.0 {
        EdaAngle::ANGLE_90
    } else if a < 225.0 {
        EdaAngle::ANGLE_180
    } else if a < 315.0 {
        EdaAngle::ANGLE_270
    } else {
        EdaAngle::ANGLE_0
    }
}

/// `ORTHO_ITEM_REALIGNER::GetTransform`: the quarter turn and translation that take the
/// points `b` onto the matching points `a`.
fn ortho_transform(a: &[Vector2I], b: &[Vector2I]) -> Option<(EdaAngle, Vector2I)> {
    const EPSILON: i32 = 10;
    let angle = |v: Vector2I| angle_of_vector(f64::from(v.x), f64::from(v.y));
    let mut best_rotation = None;
    'baseline: for first in 0..a.len() {
        for second in first..a.len() {
            let base_a = a[second] - a[first];
            let base_b = b[second] - b[first];
            if base_a.euclidean_norm() < EPSILON || base_b.euclidean_norm() < EPSILON {
                continue;
            }
            best_rotation = Some(angle(base_b) - angle(base_a));
            break 'baseline;
        }
    }
    let rotation = snap_90(best_rotation?);
    let rotated: Vec<Vector2I> = b.iter().map(|p| p.rotate(rotation)).collect();

    // The pad that, held still, puts the most points in place.
    let mut best: Option<usize> = None;
    let mut best_matches = 0;
    for pad in 0..a.len() {
        let translation = a[pad] - rotated[pad];
        let matches = (0..a.len())
            .filter(|&i| (a[i] - (rotated[i] + translation)).euclidean_norm() < EPSILON)
            .count();
        if matches > best_matches {
            best_matches = matches;
            best = Some(pad);
        }
    }
    if let Some(pad) = best
        && best_matches > a.len() / 2
    {
        return Some((rotation, a[pad] - rotated[pad]));
    }
    // The mean displacement: the translation of least squares.
    let (mut x, mut y) = (0i64, 0i64);
    for i in 0..a.len() {
        let d = a[i] - rotated[i];
        x += i64::from(d.x);
        y += i64::from(d.y);
    }
    let n = a.len() as i64;
    Some((rotation, Vector2I::new((x / n) as i32, (y / n) as i32)))
}

/// `BOARD_ITEM::Similarity` between `a`, an item of a footprint placed by `at` on `a_board`,
/// and `b`, one placed by `bt` on `b_board`: 1 for the same, 0 for different kinds.
fn similarity(
    a_board: &Board,
    at: &TransformTrs,
    a: &BoardItem,
    b_board: &Board,
    bt: &TransformTrs,
    b: &BoardItem,
) -> f64 {
    match (a, b) {
        (BoardItem::Pad(a), BoardItem::Pad(b)) => pad_similarity(a, at, b, bt),
        (BoardItem::Shape(a), BoardItem::Shape(b)) => shape_similarity(a, at, b, bt),
        (BoardItem::Text(a), BoardItem::Text(b)) => {
            eda_text_similarity(&a.text, a.fp_text_pos(at), &b.text, b.fp_text_pos(bt))
        }
        (BoardItem::TextBox(a), BoardItem::TextBox(b)) => textbox_similarity(a, b),
        (BoardItem::Field(a), BoardItem::Field(b)) => field_similarity(a, b),
        (BoardItem::Zone(a), BoardItem::Zone(b)) => zone_similarity(a, b),
        (BoardItem::Point(a), BoardItem::Point(b)) => {
            let mut s = 1.0;
            if a.position(Some(at)) != b.position(Some(bt)) {
                s *= 0.9;
            }
            if a.size != b.size {
                s *= 0.9;
            }
            if a.layer != b.layer {
                s *= 0.9;
            }
            s
        }
        (BoardItem::Group(a), BoardItem::Group(b)) => {
            if a.members.is_empty() {
                return 0.0;
            }
            let mut sum = 0.0;
            for ma in &a.members {
                for mb in &b.members {
                    if let (Some(ia), Some(ib)) = (a_board.item(ma), b_board.item(mb)) {
                        sum += similarity(a_board, at, ia, b_board, bt, ib);
                    }
                }
            }
            sum / a.members.len() as f64
        }
        (BoardItem::Dimension(a), BoardItem::Dimension(b)) => dimension_similarity(a, b),
        (BoardItem::Barcode(a), BoardItem::Barcode(b)) => barcode_similarity(a, at, b, bt),
        (BoardItem::Table(a), BoardItem::Table(b)) => table_similarity(a, b),
        (BoardItem::ReferenceImage(a), BoardItem::ReferenceImage(b)) => image_similarity(a, b),
        _ => 0.0,
    }
}

/// `PAD::Similarity` with `PADSTACK::Similarity`.
fn pad_similarity(a: &Pad, at: &TransformTrs, b: &Pad, bt: &TransformTrs) -> f64 {
    let mut s = 1.0;
    let mut differ = |d: bool, by: f64| {
        if d {
            s *= by;
        }
    };
    differ(a.position(Some(at)) != b.position(Some(bt)), 0.9);
    differ(a.attribute() != b.attribute(), 0.9);
    let (pa, pb) = (&a.padstack, &b.padstack);
    differ(pa.mode() != pb.mode(), 0.9);
    differ(pa.layer_set != pb.layer_set, 0.9);
    differ(a.orientation(Some(at)) != b.orientation(Some(bt)), 0.9);
    differ(pa.front_outer != pb.front_outer, 0.9);
    differ(pa.back_outer != pb.back_outer, 0.9);
    differ(pa.unconnected_layer_mode != pb.unconnected_layer_mode, 0.9);
    differ(
        pa.custom_shape_in_zone_mode != pb.custom_shape_in_zone_mode,
        0.9,
    );
    differ(pa.drill != pb.drill, 0.9);
    differ(pa.secondary_drill != pb.secondary_drill, 0.9);
    differ(pa.tertiary_drill != pb.tertiary_drill, 0.9);
    differ(pa.front_post_machining != pb.front_post_machining, 0.9);
    differ(pa.back_post_machining != pb.back_post_machining, 0.9);
    for layer in pa.unique_layers() {
        // `COPPER_LAYER_PROPS::Similarity`.
        let (ca, cb) = (pa.copper_layer(layer), pb.copper_layer(layer));
        differ(ca.shape != cb.shape, 0.5);
        differ(ca.zone_connection != cb.zone_connection, 0.9);
        differ(ca.thermal_spoke_width != cb.thermal_spoke_width, 0.9);
        differ(ca.thermal_spoke_angle != cb.thermal_spoke_angle, 0.9);
        differ(ca.thermal_gap != cb.thermal_gap, 0.9);
        differ(ca.clearance != cb.clearance, 0.9);
        differ(ca.custom_shapes != cb.custom_shapes, 0.5);
    }
    s
}

/// `longest_common_subset`: the length of the longest run the two lists share.
fn longest_common_run<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    let mut longest = 0;
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            if a[i - 1] == b[j - 1] {
                table[i][j] = table[i - 1][j - 1] + 1;
                longest = longest.max(table[i][j]);
            }
        }
    }
    longest
}

/// Each vertex as the step from the one before it, so a moved vertex counts once.
fn steps(vertices: &[Vector2I]) -> Vec<Vector2I> {
    let mut last = Vector2I::default();
    vertices
        .iter()
        .map(|v| {
            let step = last - *v;
            last = *v;
            step
        })
        .collect()
}

/// How alike two lists of vertices are: 0.9 for each vertex outside their longest common run.
fn vertex_similarity(a: &[Vector2I], b: &[Vector2I]) -> f64 {
    let longest = longest_common_run(&steps(a), &steps(b));
    0.9f64.powi((a.len() + b.len() - 2 * longest) as i32)
}

fn poly_vertices(poly: &lf_geom::ShapePolySet) -> Vec<Vector2I> {
    poly.polys
        .iter()
        .flatten()
        .flat_map(|chain| chain.points.iter().copied())
        .collect()
}

/// `PCB_SHAPE::Similarity` with `EDA_SHAPE::Similarity`, on the shapes as the board holds them.
fn shape_similarity(a: &Shape, at: &TransformTrs, b: &Shape, bt: &TransformTrs) -> f64 {
    let a = placed_shape(a, at).unwrap_or_else(|| a.clone());
    let b = placed_shape(b, bt).unwrap_or_else(|| b.clone());
    if a.kind != b.kind {
        return 0.0;
    }
    let mut s = 1.0;
    let mut differ = |d: bool| {
        if d {
            s *= 0.9;
        }
    };
    differ(a.layer != b.layer);
    differ(a.locked != b.locked);
    differ(a.net != b.net);
    differ(a.has_solder_mask != b.has_solder_mask);
    differ(a.solder_mask_margin != b.solder_mask_margin);
    differ(a.fill != b.fill);
    differ(a.stroke.width != b.stroke.width);
    differ(a.stroke.style != b.stroke.style);
    differ(a.start != b.start);
    differ(a.end != b.end);
    differ(a.arc_mid != b.arc_mid);
    differ(a.bezier_c1 != b.bezier_c1);
    differ(a.bezier_c2 != b.bezier_c2);
    differ(a.start_ending != b.start_ending);
    differ(a.end_ending != b.end_ending);
    s * vertex_similarity(&poly_vertices(&a.poly), &poly_vertices(&b.poly))
}

/// `EDA_TEXT::Levenshtein`: 1 less the edit distance over the longer length; 0 when either is
/// empty.
fn levenshtein(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (m, n) = (a.len(), b.len());
    if m == 0 || n == 0 {
        return 0.0;
    }
    let mut d = vec![vec![0usize; n + 1]; m + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            d[i][j] = if a[i - 1] == b[j - 1] {
                d[i - 1][j - 1]
            } else {
                d[i - 1][j].min(d[i][j - 1]).min(d[i - 1][j - 1]) + 1
            };
        }
    }
    1.0 - d[m][n] as f64 / m.max(n) as f64
}

/// `EDA_TEXT::Similarity`, with each text's position.
fn eda_text_similarity(a: &EdaText, a_pos: Vector2I, b: &EdaText, b_pos: Vector2I) -> f64 {
    let mut s = 1.0;
    if a.attributes != b.attributes {
        s *= 0.9;
    }
    if a_pos != b_pos {
        s *= 0.9;
    }
    s * levenshtein(&a.text, &b.text)
}

/// `PCB_TEXTBOX::Similarity`.
fn textbox_similarity(a: &TextBox, b: &TextBox) -> f64 {
    let mut s = 1.0;
    if a.border != b.border {
        s *= 0.9;
    }
    for (ma, mb) in a.margins.iter().zip(&b.margins) {
        if ma != mb {
            s *= 0.9;
        }
    }
    s * eda_text_similarity(&a.text, a.text.pos, &b.text, b.text.pos)
}

/// `PCB_FIELD::Similarity`: mandatory fields pair by kind and the others by name.
fn field_similarity(a: &Field, b: &Field) -> f64 {
    if a.text.uuid.is_some() && a.text.uuid == b.text.uuid {
        return 1.0;
    }
    if a.is_mandatory() || b.is_mandatory() {
        return if a.id == b.id { 1.0 } else { 0.0 };
    }
    if a.name != b.name {
        return 0.0;
    }
    1.0
}

/// `ZONE::Similarity`.
fn zone_similarity(a: &Zone, b: &Zone) -> f64 {
    if a.is_rule_area != b.is_rule_area {
        return 0.0;
    }
    let mut s = 1.0;
    let mut differ = |d: bool| {
        if d {
            s *= 0.9;
        }
    };
    differ(a.layer_set() != b.layer_set());
    differ(a.net != b.net);
    if !a.is_rule_area {
        differ(a.priority != b.priority);
        differ(a.min_thickness != b.min_thickness);
        differ(a.corner_smoothing != b.corner_smoothing);
        differ(a.corner_radius != b.corner_radius);
        differ(a.teardrop_type != b.teardrop_type);
    } else {
        differ(a.do_not_allow_zone_fills != b.do_not_allow_zone_fills);
        differ(a.do_not_allow_tracks != b.do_not_allow_tracks);
        differ(a.do_not_allow_vias != b.do_not_allow_vias);
        differ(a.do_not_allow_footprints != b.do_not_allow_footprints);
        differ(a.do_not_allow_pads != b.do_not_allow_pads);
    }
    s * vertex_similarity(&poly_vertices(&a.outline), &poly_vertices(&b.outline))
}

/// `PCB_DIMENSION_BASE::Similarity`.
fn dimension_similarity(a: &Dimension, b: &Dimension) -> f64 {
    if a.text.uuid.is_some() && a.text.uuid == b.text.uuid {
        return 1.0;
    }
    if std::mem::discriminant(&a.kind) != std::mem::discriminant(&b.kind) {
        return 0.0;
    }
    let mut s = 1.0;
    let mut differ = |d: bool| {
        if d {
            s *= 0.9;
        }
    };
    differ(a.text_position != b.text_position);
    differ(a.keep_text_aligned != b.keep_text_aligned);
    differ(a.units != b.units);
    differ(a.auto_units != b.auto_units);
    differ(a.units_format != b.units_format);
    differ(a.precision != b.precision);
    differ(a.suppress_zeroes != b.suppress_zeroes);
    differ(a.line_thickness != b.line_thickness);
    differ(a.arrow_length != b.arrow_length);
    differ(a.extension_offset != b.extension_offset);
    differ(a.measured_value != b.measured_value);
    s * eda_text_similarity(&a.text.text, a.text.text.pos, &b.text.text, b.text.text.pos)
}

/// `PCB_BARCODE::Similarity`: a sixth for each of text, width, height, text height, position
/// and kind that match.
fn barcode_similarity(a: &Barcode, at: &TransformTrs, b: &Barcode, bt: &TransformTrs) -> f64 {
    let weight = 1.0 / 6.0;
    [
        a.text == b.text,
        a.width == b.width,
        a.height == b.height,
        a.text_height == b.text_height,
        at.apply(a.lib_pos) == bt.apply(b.lib_pos),
        a.kind == b.kind,
    ]
    .into_iter()
    .filter(|m| *m)
    .count() as f64
        * weight
}

/// `PCB_TABLE::Similarity`, its cells compared as text boxes.
fn table_similarity(a: &Table, b: &Table) -> f64 {
    if a.cells.len() != b.cells.len() {
        return 0.1;
    }
    let mut s = 1.0;
    let mut differ = |d: bool| {
        if d {
            s *= 0.9;
        }
    };
    differ(a.stroke_external != b.stroke_external);
    differ(a.stroke_header_separator != b.stroke_header_separator);
    differ(a.border_stroke != b.border_stroke);
    differ(a.stroke_rows != b.stroke_rows);
    differ(a.stroke_columns != b.stroke_columns);
    differ(a.separators_stroke != b.separators_stroke);
    differ(a.col_widths != b.col_widths);
    differ(a.row_heights != b.row_heights);
    for (ca, cb) in a.cells.iter().zip(&b.cells) {
        s *= textbox_similarity(&ca.text_box, &cb.text_box);
    }
    s
}

/// `PCB_REFERENCE_IMAGE::Similarity` with `REFERENCE_IMAGE::Similarity`; the image's size and
/// resolution come with its data.
fn image_similarity(a: &ReferenceImage, b: &ReferenceImage) -> f64 {
    let mut s = 1.0;
    let mut differ = |d: bool| {
        if d {
            s *= 0.9;
        }
    };
    differ(a.layer != b.layer);
    differ(a.pos != b.pos);
    differ(a.orientation != b.orientation);
    differ(a.opacity != b.opacity);
    differ(a.scale != b.scale);
    differ(a.data != b.data);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_is_one_less_the_share_of_edits() {
        assert_eq!(levenshtein("REF**", "REF**"), 1.0);
        assert_eq!(levenshtein("", "R1"), 0.0);
        assert!((levenshtein("R10", "R1") - (1.0 - 1.0 / 3.0)).abs() < 1e-12);
    }

    #[test]
    fn a_moved_vertex_counts_once() {
        let a = [
            Vector2I::new(0, 0),
            Vector2I::new(10, 0),
            Vector2I::new(10, 10),
        ];
        let mut b = a;
        b[0] = Vector2I::new(1, 0);
        // The first step and the second differ; the third matches.
        assert_eq!(longest_common_run(&steps(&a), &steps(&b)), 1);
        assert_eq!(vertex_similarity(&a, &a), 1.0);
    }

    #[test]
    fn a_widened_footprint_aligns_on_the_mean() {
        let a = [Vector2I::new(-1000, 0), Vector2I::new(1000, 0)];
        let b = [Vector2I::new(0, 0), Vector2I::new(2000, 0)];
        assert_eq!(
            ortho_transform(&a, &b),
            Some((EdaAngle::ANGLE_0, Vector2I::new(-1000, 0)))
        );
        let wide = [Vector2I::new(-1500, 0), Vector2I::new(1500, 0)];
        // Neither pad held still puts more than half in place: the mean.
        assert_eq!(
            ortho_transform(&a, &wide),
            Some((EdaAngle::ANGLE_0, Vector2I::new(0, 0)))
        );
        let turned = [Vector2I::new(0, -1000), Vector2I::new(0, 1000)];
        assert_eq!(
            ortho_transform(&a, &turned).map(|t| t.0),
            Some(EdaAngle::ANGLE_90)
        );
        assert_eq!(ortho_transform(&a[..1], &b[..1]), None);
    }

    #[test]
    fn ties_go_to_the_earlier_items() {
        let ids: Vec<ItemId> = (1..=2u128)
            .map(|n| Kiid::from_bytes(n.to_be_bytes()))
            .collect();
        let pairs = match_by_similarity(&ids, &ids, |_, _| 1.0);
        assert_eq!(pairs, vec![(ids[0], ids[0]), (ids[1], ids[1])]);
        assert!(match_by_similarity(&ids, &ids, |_, _| 0.0).is_empty());
    }
}
