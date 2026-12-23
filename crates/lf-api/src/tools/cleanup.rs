// Ported from KiCad: pcbnew/tracks_cleaner.cpp (TRACKS_CLEANER::CleanupBoard, filterItem, removeShortingTrackSegments, testTrackEndpointIsNode, deleteDanglingTracks, deleteTracksInPads, cleanup, testMergeCollinearSegments, mergeCollinearSegments, removeItems), pcbnew/dialogs/dialog_cleanup_tracks_and_vias.cpp (DIALOG_CLEANUP_TRACKS_AND_VIAS::doCleanup), pcbnew/dialogs/dialog_cleanup_tracks_and_vias_base.cpp (the options' defaults), pcbnew/cleanup_item.cpp (CLEANUP_ITEM::GetErrorText), pcbnew/connectivity/connectivity_data.cpp (GetConnectedPads, GetConnectedTracks), pcbnew/pcb_track.cpp (PCB_TRACK::IsPointOnEnds, IsNull, ApproxCollinear, TransformShapeToPolygon), pcbnew/pad.cpp (PAD::HitTest with an accuracy), pcbnew/zone.cpp (ZONE::HitTest, HitTestForCorner, HitTestForEdge) @ 717864d
// Deliberate differences: A merge takes its partners in the board's order, where KiCad compares the tracks' addresses (`candidate < segment`), so the track that stays is the one earlier in the file. The dialog's filters (net, net class, layer, selected items) aren't offered: every track and via is a candidate, as with none ticked. Zones aren't refilled before or after: the stored fills are used, and the commit marks the fills near the cleaned copper stale. Where KiCad refills an out-of-date zone first, the cleanup is refused while a top-level copper zone with a net has no fill or a stale one, unless the caller passes `ignore_zone_fills`. There is no polygon clipper, so a track is inside a pad when every corner of its polygon is inside the pad's polygon, where KiCad subtracts the one from the other; a custom pad is tested with its effective shape, so a track across the notch of a concave one can be deleted where KiCad keeps it; and an arc's polygon is the ovals along its cut centre line. When a merge looks for what touches a track's ends, a pad or shape is hit through its effective shape within the accuracy, where KiCad tests the pad's polygon cut inside and its hole. Stacked vias and duplicate tracks are found by their positions, which finds the pairs KiCad's R-tree does, as they coincide. A via's end isn't set to its start, as a via here has one position. Nets aren't spread between the passes; the commit spreads them once. In a cleanup that changes the board, the tracks a round of the dangling pass deletes leave the board together at the end of the round, and are passed over as deleted until then, which gives the same answers.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cleanup_tracks_and_vias`: KiCad's Cleanup Tracks & Vias dialog, which deletes shorting,
//! redundant, dangling and zero-length tracks and vias, and merges co-linear tracks.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use lf_board::hit_test::hit_test;
use lf_board::pad_shape::{PadPolygon, round_rect_radius, transform_shape_to_polygon};
use lf_board::{
    Board, BoardItem, Flash, Footprint, GeneratorKind, ItemId, LayerSet, Pad, PcbLayerId, Track,
    effective_shape,
};
use lf_commit::{Change, Commit};
use lf_connectivity::{ConnectedOptions, Connectivity};
use lf_geom::flatten::arc_points;
use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{Circle, Seg, Shape, Vector2I, ki_round, mm_to_iu};
use lf_inspect::ResolvedFrame;
use lf_props::kind_name;

use crate::command::Command;
use crate::edit::kicad_is_locked;
use crate::error::ApiError;
use crate::result::CleanupItem;

/// `CLEANUP_RC_CODE`: why an item is cleaned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Code {
    ShortingTrack,
    ShortingVia,
    RedundantVia,
    DuplicateTrack,
    MergeTracks,
    DanglingTrack,
    DanglingVia,
    ZeroLengthTrack,
    TrackInPad,
}

impl Code {
    /// `CLEANUP_ITEM::GetErrorText`.
    fn text(self) -> &'static str {
        match self {
            Code::ShortingTrack => "Remove track shorting two nets",
            Code::ShortingVia => "Remove via shorting two nets",
            Code::RedundantVia => "Remove redundant via",
            Code::DuplicateTrack => "Remove duplicate track",
            Code::MergeTracks => "Merge co-linear tracks",
            Code::DanglingTrack => "Remove track not connected at both ends",
            Code::DanglingVia => "Remove via connected on less than 2 layers",
            Code::ZeroLengthTrack => "Remove zero-length track",
            Code::TrackInPad => "Remove track inside pad",
        }
    }
}

/// The dialog's six actions.
#[derive(Debug, Clone, Copy)]
struct Options {
    shorts: bool,
    redundant_vias: bool,
    merge_segments: bool,
    dangling: bool,
    tracks_in_pads: bool,
    dangling_vias: bool,
}

/// What `cleanup_tracks_and_vias` changes, and what it lists.
#[derive(Debug, Default)]
pub struct StagedCleanup {
    /// The removed tracks and vias, the groups they leave and the tracks merges lengthened.
    /// Empty for a dry run.
    pub changes: Vec<Change>,
    /// What the cleanup does, in KiCad's order.
    pub items: Vec<CleanupItem>,
}

/// The cleanup `command` asks for, on `board` with its engine `connectivity`. With `dry_run`
/// the changes are left empty and only the items are listed. The board is left as it was.
/// `stale` are the zones whose stored fills edits have left out of date. Unless the command
/// sets `ignore_zone_fills`, it is refused while a copper zone with a net is unfilled or stale.
pub fn stage_cleanup_tracks_and_vias(
    board: &Board,
    connectivity: &Connectivity,
    command: &Command,
    frame: &ResolvedFrame,
    stale: &HashSet<ItemId>,
) -> Result<StagedCleanup, ApiError> {
    let Command::CleanupTracksAndVias {
        delete_shorts,
        delete_redundant_vias,
        delete_dangling_vias,
        merge_segments,
        delete_dangling,
        delete_tracks_in_pads,
        ignore_zone_fills,
        dry_run,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not cleanup_tracks_and_vias",
            command.name()
        )));
    };
    // The dialog's check boxes, as they open.
    let options = Options {
        shorts: delete_shorts.unwrap_or(true),
        redundant_vias: delete_redundant_vias.unwrap_or(true),
        merge_segments: merge_segments.unwrap_or(true),
        dangling: delete_dangling.unwrap_or(true),
        tracks_in_pads: delete_tracks_in_pads.unwrap_or(false),
        dangling_vias: delete_dangling_vias.unwrap_or(true),
    };
    let dry_run = dry_run.unwrap_or(false);
    if !ignore_zone_fills.unwrap_or(false) {
        refuse_out_of_date_fills(board, stale)?;
    }
    let copper = LayerSet::from_layers(
        &board
            .layers
            .iter()
            .map(|(id, _)| id)
            .filter(|id| id.is_copper())
            .collect::<Vec<_>>(),
    );
    let mut cleaner = Cleaner {
        board: Cow::Borrowed(board),
        connectivity: Cow::Borrowed(connectivity),
        frame,
        dry_run,
        copper,
        deleted: HashSet::new(),
        items: Vec::new(),
        removed: Vec::new(),
        modified: Vec::new(),
        connected_cache: HashMap::new(),
    };
    cleaner.cleanup_board(options);
    let changes = if dry_run {
        Vec::new()
    } else {
        cleaner.changes(board)?
    };
    Ok(StagedCleanup {
        changes,
        items: cleaner.items,
    })
}

/// How many zones a refusal names before it counts the rest.
const ZONES_NAMED: usize = 10;

/// Refuses the cleanup while a top-level copper zone with a net has no fill on any copper
/// layer, or its fill is stale (`stale`, or [`Zone::fill_stale`](lf_board::Zone)). KiCad's
/// dialog refills such zones before it cleans (`ZONE_FILLER_TOOL::CheckAllZones`, with "Refill
/// zones before and after cleanup" ticked as it opens); the passes test contacts against the
/// fills, so cleaning against a missing or stale one deletes vias and tracks that connect
/// through the zone.
fn refuse_out_of_date_fills(board: &Board, stale: &HashSet<ItemId>) -> Result<(), ApiError> {
    let named: Vec<String> = crate::stale_zones::top_level_zones(board)
        .into_iter()
        .filter_map(|id| match board.item(&id) {
            Some(BoardItem::Zone(zone)) => Some((id, zone)),
            _ => None,
        })
        .filter(|(_, zone)| {
            !zone.is_rule_area
                && zone.net.is_some()
                && zone.layer_set().seq().iter().any(|l| l.is_copper())
        })
        .filter_map(|(id, zone)| {
            let filled = zone.is_filled
                && zone
                    .filled
                    .iter()
                    .any(|(layer, fill)| layer.is_copper() && !fill.is_empty());
            let state = if !filled {
                "unfilled"
            } else if zone.fill_stale || stale.contains(&id) {
                "stale"
            } else {
                return None;
            };
            let net = zone.net.as_deref().unwrap_or_default();
            Some(if zone.name.is_empty() {
                format!("{id} (net {net:?}, {state})")
            } else {
                format!("{id} {:?} (net {net:?}, {state})", zone.name)
            })
        })
        .collect();
    if named.is_empty() {
        return Ok(());
    }
    let mut list = named
        .iter()
        .take(ZONES_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if named.len() > ZONES_NAMED {
        list.push_str(&format!(" and {} more", named.len() - ZONES_NAMED));
    }
    Err(ApiError::invalid(format!(
        "the cleanup tests contacts against zone fills, and these zones' fills are missing or \
         out of date: {list}. KiCad refills zones before it cleans up and Leadframe can't fill \
         them, so refill and save them in KiCad first, or pass ignore_zone_fills: true to clean \
         up against the fills as they are, which can delete vias and tracks that connect \
         through those zones"
    )))
}

/// `TRACKS_CLEANER`, on a copy of the board that a cleanup which changes the board edits as
/// it goes. A dry run reads the board itself and only marks what it would delete.
struct Cleaner<'a> {
    board: Cow<'a, Board>,
    connectivity: Cow<'a, Connectivity>,
    frame: &'a ResolvedFrame,
    dry_run: bool,
    /// `LSET::AllCuMask( GetCopperLayerCount() )`.
    copper: LayerSet,
    /// The tracks and vias marked `IS_DELETED`.
    deleted: HashSet<ItemId>,
    items: Vec<CleanupItem>,
    /// The tracks and vias removed from the copy, in order.
    removed: Vec<ItemId>,
    /// The tracks merges lengthened on the copy.
    modified: Vec<ItemId>,
    /// `m_connectedItemsCache`.
    connected_cache: HashMap<ItemId, Vec<ItemId>>,
}

impl Cleaner<'_> {
    /// `CleanupBoard`.
    fn cleanup_board(&mut self, o: Options) {
        let remove_null_segments = o.merge_segments || o.shorts;
        self.cleanup(
            o.redundant_vias,
            remove_null_segments,
            o.merge_segments,
            o.merge_segments,
        );
        // If duplicates weren't removed above, they are now.
        if !o.merge_segments {
            self.cleanup(false, false, true, false);
        }
        if o.shorts {
            self.remove_shorting_track_segments();
        }
        if o.tracks_in_pads {
            self.delete_tracks_in_pads();
        }
        let mut has_deleted = false;
        if o.dangling || o.dangling_vias {
            has_deleted = self.delete_dangling_tracks(o.dangling, o.dangling_vias);
        }
        if has_deleted && o.merge_segments {
            self.cleanup(false, false, false, true);
        }
    }

    /// `m_brd->Tracks()`: the tracks, arcs and vias in the board's order.
    fn tracks(&self) -> Vec<ItemId> {
        self.board
            .children
            .iter()
            .filter_map(|c| match c {
                lf_board::BoardChild::Item(id) => Some(*id),
                _ => None,
            })
            .filter(|id| {
                matches!(
                    self.board.item(id),
                    Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_))
                )
            })
            .collect()
    }

    /// `IsLocked()`.
    fn locked(&self, id: &ItemId) -> bool {
        self.board
            .item(id)
            .is_some_and(|item| kicad_is_locked(&self.board, id, item, self.frame))
    }

    /// `filterItem`: a via stack's own vias and tracks are left to it.
    fn filtered(&self, id: &ItemId) -> bool {
        self.board.index().named_by_key(id).iter().any(|parent| {
            matches!(self.board.item(parent),
                Some(BoardItem::Generator(g)) if g.kind == GeneratorKind::ViaStack)
        })
    }

    fn push(&mut self, code: Code, id: &ItemId) {
        let kind = self.board.item(id).map_or("track", kind_name);
        self.items.push(CleanupItem {
            kind: kind.to_string(),
            id: id.to_string(),
            reason: code.text().to_string(),
        });
    }

    /// `removeItems`: off the copy, and out of the engine.
    fn remove(&mut self, ids: &[ItemId]) {
        if ids.is_empty() {
            return;
        }
        self.board.to_mut().remove_items(ids);
        let board = &*self.board;
        self.connectivity.to_mut().update(board, ids);
        self.removed.extend_from_slice(ids);
    }

    /// What touches the item, in the engine's order (`ConnectedItems` of its items).
    fn touching(&self, id: &ItemId) -> Vec<ItemId> {
        self.connectivity.connected(
            id,
            ConnectedOptions {
                direct: true,
                exclude_zones: false,
            },
        )
    }

    fn net(&self, id: &ItemId) -> Option<&str> {
        self.board.item(id).and_then(BoardItem::net)
    }

    /// `removeShortingTrackSegments`.
    fn remove_shorting_track_segments(&mut self) {
        let mut to_remove = Vec::new();
        for id in self.tracks() {
            if self.locked(&id) || self.filtered(&id) {
                continue;
            }
            let code = match self.board.item(&id) {
                Some(BoardItem::Via(_)) => Code::ShortingVia,
                _ => Code::ShortingTrack,
            };
            let touching = self.touching(&id);
            let is_pad = |i: &ItemId| matches!(self.board.item(i), Some(BoardItem::Pad(_)));
            let is_track = |i: &ItemId| {
                matches!(
                    self.board.item(i),
                    Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_))
                )
            };
            // `GetConnectedPads`, then `GetConnectedTracks`.
            let others: Vec<ItemId> = touching
                .iter()
                .filter(|i| is_pad(i))
                .chain(touching.iter().filter(|i| is_track(i)))
                .copied()
                .collect();
            for other in others {
                if self.net(&id) != self.net(&other) {
                    self.push(code, &id);
                    if !to_remove.contains(&id) {
                        to_remove.push(id);
                    }
                }
            }
        }
        if !self.dry_run {
            self.remove(&to_remove);
        }
    }

    /// `deleteDanglingTracks`. Gives whether it removed anything, which a dry run never does.
    fn delete_dangling_tracks(&mut self, tracks: bool, vias: bool) -> bool {
        let mut modified = false;
        loop {
            let mut erased = Vec::new();
            for id in self.tracks() {
                if self.deleted.contains(&id) || self.locked(&id) || self.filtered(&id) {
                    continue;
                }
                let is_via = matches!(self.board.item(&id), Some(BoardItem::Via(_)));
                if (is_via && !vias) || (!is_via && !tracks) {
                    continue;
                }
                let deleted = &self.deleted;
                let dangles = self
                    .connectivity
                    .dangling_with(&self.board, &id, false, &|i| deleted.contains(i))
                    .is_some();
                if dangles {
                    let code = if is_via {
                        Code::DanglingVia
                    } else {
                        Code::DanglingTrack
                    };
                    self.push(code, &id);
                    self.deleted.insert(id);
                    erased.push(id);
                }
            }
            if erased.is_empty() {
                return modified;
            }
            // A track joined to one just deleted may dangle now: test again.
            if !self.dry_run {
                self.remove(&erased);
                modified = true;
            }
        }
    }

    /// `deleteTracksInPads`: tracks that start and end in one pad and lie inside it.
    fn delete_tracks_in_pads(&mut self) {
        let mut to_remove = Vec::new();
        for id in self.tracks() {
            if self.locked(&id) || self.filtered(&id) {
                continue;
            }
            let Some(item) = self.board.item(&id) else {
                continue;
            };
            let track = match item {
                BoardItem::Track(t) => t,
                BoardItem::Arc(a) => &a.track,
                _ => continue,
            };
            let mut hits = 0;
            for pad_id in self.touching(&id) {
                let Some(pad_item @ BoardItem::Pad(pad)) = self.board.item(&pad_id) else {
                    continue;
                };
                let fp = footprint_of(&self.board, &pad_id);
                if hit_test(&self.board, pad_item, fp, track.start)
                    && hit_test(&self.board, pad_item, fp, track.end)
                    && inside_pad(&self.board, item, track, pad_item, pad, fp)
                {
                    hits += 1;
                }
            }
            for _ in 0..hits {
                self.push(Code::TrackInPad, &id);
            }
            if hits > 0 {
                to_remove.push(id);
                self.deleted.insert(id);
            }
        }
        if !self.dry_run {
            self.remove(&to_remove);
        }
    }

    /// `cleanup`: stacked vias, zero-length and duplicate tracks, then the merging of
    /// co-linear tracks.
    fn cleanup(
        &mut self,
        duplicate_vias: bool,
        null_segments: bool,
        duplicates: bool,
        merge: bool,
    ) {
        self.deleted.clear();
        let tracks = self.tracks();
        // Where the R-tree would find a via's or a track's twin: at the same place.
        let mut vias_at: HashMap<Vector2I, Vec<ItemId>> = HashMap::new();
        let mut segments_at: HashMap<EndsKey, Vec<ItemId>> = HashMap::new();
        for id in &tracks {
            match self.board.item(id) {
                Some(BoardItem::Via(v)) => vias_at.entry(v.position).or_default().push(*id),
                Some(BoardItem::Track(t)) => {
                    segments_at.entry(ends_key(t)).or_default().push(*id);
                }
                _ => {}
            }
        }
        // `SKIP_STRUCT`: visited already, so not a twin.
        let mut skip: HashSet<ItemId> = HashSet::new();
        let mut to_remove: Vec<ItemId> = Vec::new();
        let mark = |to_remove: &mut Vec<ItemId>, id: ItemId| {
            if !to_remove.contains(&id) {
                to_remove.push(id);
            }
        };
        for id in &tracks {
            if self.deleted.contains(id) || self.locked(id) || self.filtered(id) {
                continue;
            }
            let Some(item) = self.board.item(id).cloned() else {
                continue;
            };
            if duplicate_vias && let BoardItem::Via(via) = &item {
                let layers = via.layer_set(&self.board);
                let twins: Vec<ItemId> = vias_at
                    .get(&via.position)
                    .into_iter()
                    .flatten()
                    .filter(|o| *o != id && !skip.contains(*o) && !self.deleted.contains(*o))
                    .filter(|o| match self.board.item(o) {
                        Some(BoardItem::Via(other)) => {
                            other.via_type == via.via_type && other.layer_set(&self.board) == layers
                        }
                        _ => false,
                    })
                    .copied()
                    .collect();
                for _ in twins {
                    self.push(Code::RedundantVia, id);
                    self.deleted.insert(*id);
                    mark(&mut to_remove, *id);
                }
                // A through via on a through-hole pad is redundant.
                let on_through_pad = self.touching(id).iter().any(|p| {
                    matches!(self.board.item(p),
                        Some(BoardItem::Pad(pad)) if pad.layer_set().0 & self.copper.0 == self.copper.0)
                });
                if on_through_pad {
                    self.push(Code::RedundantVia, id);
                    self.deleted.insert(*id);
                    mark(&mut to_remove, *id);
                }
                skip.insert(*id);
            }
            let null = is_null(&item);
            if null_segments && !matches!(item, BoardItem::Via(_)) && null {
                self.push(Code::ZeroLengthTrack, id);
                self.deleted.insert(*id);
                mark(&mut to_remove, *id);
            }
            if duplicates
                && let BoardItem::Track(track) = &item
                && !null
            {
                let twins = segments_at
                    .get(&ends_key(track))
                    .into_iter()
                    .flatten()
                    .filter(|o| *o != id && !skip.contains(*o) && !self.deleted.contains(*o))
                    .filter(|o| match self.board.item(o) {
                        Some(BoardItem::Track(other)) => {
                            other.start != other.end
                                && on_ends(track, other.start)
                                && on_ends(track, other.end)
                                && other.width == track.width
                                && other.layer == track.layer
                        }
                        _ => false,
                    })
                    .count();
                for _ in 0..twins {
                    self.push(Code::DuplicateTrack, id);
                    self.deleted.insert(*id);
                    mark(&mut to_remove, *id);
                }
                skip.insert(*id);
            }
        }
        if !self.dry_run {
            self.remove(&to_remove);
        }
        if merge {
            loop {
                self.connected_cache.clear();
                let pairs = self.merge_pairs();
                if pairs.is_empty() {
                    break;
                }
                let mut merged = false;
                for (seg1, seg2) in pairs {
                    if self.deleted.contains(&seg1) || self.deleted.contains(&seg2) {
                        continue;
                    }
                    merged |= self.merge_collinear_segments(&seg1, &seg2);
                }
                // Only a safety stop: the first pair of a round always merges, as nothing has
                // changed since it was found, so KiCad's loop and this one end alike.
                if !merged {
                    break;
                }
            }
        }
        self.deleted.clear();
    }

    /// The pairs of tracks that might merge, each track with the first partner that passes,
    /// on the board as it is before any of them merges.
    fn merge_pairs(&mut self) -> Vec<(ItemId, ItemId)> {
        let tracks = self.tracks();
        let order: HashMap<ItemId, usize> =
            tracks.iter().enumerate().map(|(n, id)| (*id, n)).collect();
        let mut pairs = Vec::new();
        for id in &tracks {
            let Some(BoardItem::Track(segment)) = self.board.item(id) else {
                continue;
            };
            if self.deleted.contains(id) || self.filtered(id) {
                continue;
            }
            let width = segment.width;
            let seg = Seg::new(segment.start, segment.end);
            // An end that tracks of another width meet isn't merged: it is a common way to
            // neck a track down between pads.
            let mut same_width = Vec::new();
            let mut other_width = false;
            for candidate in self.touching(id) {
                let Some(BoardItem::Track(other)) = self.board.item(&candidate) else {
                    continue;
                };
                if self.deleted.contains(&candidate) || self.filtered(&candidate) {
                    continue;
                }
                if other.width == width {
                    same_width.push(candidate);
                } else {
                    other_width = true;
                    break;
                }
            }
            if other_width {
                continue;
            }
            for candidate in same_width {
                if order.get(&candidate) < order.get(id) {
                    continue;
                }
                let Some(BoardItem::Track(other)) = self.board.item(&candidate) else {
                    continue;
                };
                if seg.approx_collinear(&Seg::new(other.start, other.end), 1)
                    && self.test_merge(id, &candidate).is_some()
                {
                    pairs.push((*id, candidate));
                    break;
                }
            }
        }
        pairs
    }

    /// `getConnectedItems`: what joins the track through copper of its net, zones too.
    fn connected_items(&mut self, id: &ItemId) -> Vec<ItemId> {
        if let Some(items) = self.connected_cache.get(id) {
            return items.clone();
        }
        let items = self.connectivity.connected_on_net_with_zones(id);
        self.connected_cache.insert(*id, items.clone());
        items
    }

    /// `testMergeCollinearSegments`: the merged track's ends, when the two tracks can merge.
    fn test_merge(&mut self, seg1: &ItemId, seg2: &ItemId) -> Option<(Vector2I, Vector2I)> {
        if self.locked(seg1) || self.locked(seg2) {
            return None;
        }
        let (Some(BoardItem::Track(a)), Some(BoardItem::Track(b))) = (
            self.board.item(seg1).cloned(),
            self.board.item(seg2).cloned(),
        ) else {
            return None;
        };
        // The places where the two tracks meet other items, as bits: a's start and end, then
        // b's.
        let pts = [a.start, a.end, b.start, b.end];
        let mut flags: u32 = 0;
        for (track, own, shift) in [(&a, seg1, 0), (&b, seg2, 2)] {
            for item in self.connected_items(own) {
                if self.deleted.contains(&item) || item == *seg1 || item == *seg2 {
                    continue;
                }
                if flags.count_ones() > 2 {
                    break;
                }
                let (start, end) = (1 << shift, 2 << shift);
                match self.board.item(&item) {
                    Some(BoardItem::Track(t)) => {
                        flags |= ends_flags(t.start, t.end, track, start, end);
                    }
                    Some(BoardItem::Arc(arc)) => {
                        flags |= ends_flags(arc.track.start, arc.track.end, track, start, end);
                    }
                    Some(BoardItem::Via(v)) => {
                        flags |= ends_flags(v.position, v.position, track, start, end);
                    }
                    Some(other) => {
                        let reach = (track.width + 1) / 2;
                        if flags & start == 0 && self.hits(&item, other, track.start, reach) {
                            flags |= start;
                        }
                        if flags & end == 0 && self.hits(&item, other, track.end, reach) {
                            flags |= end;
                        }
                    }
                    None => {}
                }
            }
        }
        // A node in the middle.
        if flags.count_ones() > 2 {
            return None;
        }
        let xs = pts.map(|p| p.x);
        let ys = pts.map(|p| p.y);
        let (min_x, max_x) = (*xs.iter().min()?, *xs.iter().max()?);
        let (min_y, max_y) = (*ys.iter().min()?, *ys.iter().max()?);
        let (start, end) = if (a.start.x > a.end.x) == (a.start.y > a.end.y) {
            (Vector2I::new(min_x, min_y), Vector2I::new(max_x, max_y))
        } else {
            (Vector2I::new(min_x, max_y), Vector2I::new(max_x, min_y))
        };
        // The merged track's ends must meet everything the two tracks' ends met.
        for (i, p) in pts.iter().enumerate() {
            if flags & (1 << i) != 0 && *p != start && *p != end {
                return None;
            }
        }
        // `testTrackEndpointIsNode` would come next, but as KiCad writes it, it walks the
        // connectivity items of the track itself, all of which it passes over, so it always
        // answers that the removed end isn't a node.
        Some((start, end))
    }

    /// `HitTest( aPosition, aAccuracy )` of what isn't a track, arc or via.
    fn hits(&self, id: &ItemId, item: &BoardItem, p: Vector2I, accuracy: i32) -> bool {
        match item {
            BoardItem::Zone(zone) => {
                // `ZONE::HitTest`: near a corner or an edge of the outline, at least 0.1 mm.
                let accuracy = accuracy.max(mm_to_iu(0.1));
                let corner = Shape::Circle(Circle::new(p, accuracy.saturating_mul(2)));
                let near = Shape::Circle(Circle::new(p, accuracy));
                zone.outline.polys.iter().flatten().any(|ring| {
                    let pts = &ring.points;
                    pts.iter().any(|c| corner.collides_point(*c))
                        || (0..pts.len()).any(|i| {
                            Shape::Segment {
                                seg: Seg::new(pts[i], pts[(i + 1) % pts.len()]),
                                width: 0,
                            }
                            .collides(&near)
                        })
                })
            }
            _ => {
                let fp = footprint_of(&self.board, id);
                let near = Shape::Circle(Circle::new(p, accuracy));
                let layers: Vec<PcbLayerId> = match item {
                    BoardItem::Pad(pad) => LayerSet(pad.layer_set().0 & self.copper.0).seq(),
                    BoardItem::Shape(s) => vec![s.layer],
                    _ => Vec::new(),
                };
                layers.into_iter().any(|layer| {
                    effective_shape(&self.board, item, fp, layer, Flash::Always)
                        .is_some_and(|shape| shape.collides(&near))
                })
            }
        }
    }

    /// `mergeCollinearSegments`: `seg2` goes, and `seg1` takes both lengths.
    fn merge_collinear_segments(&mut self, seg1: &ItemId, seg2: &ItemId) -> bool {
        let Some((start, end)) = self.test_merge(seg1, seg2) else {
            return false;
        };
        self.push(Code::MergeTracks, seg1);
        self.deleted.insert(*seg2);
        if !self.dry_run {
            let Some(BoardItem::Track(mut merged)) = self.board.item(seg1).cloned() else {
                return true;
            };
            merged.start = start;
            merged.end = end;
            let board = self.board.to_mut();
            board.replace_item(seg1, BoardItem::Track(merged));
            board.remove_item(seg2);
            let board = &*self.board;
            self.connectivity.to_mut().update(board, &[*seg1, *seg2]);
            if !self.modified.contains(seg1) {
                self.modified.push(*seg1);
            }
            self.removed.push(*seg2);
        }
        true
    }

    /// The changes from `board` to the copy: the removals, with the groups the removed items
    /// leave (`BOARD_COMMIT::Push`), then the tracks merges lengthened.
    fn changes(&self, board: &Board) -> Result<Vec<Change>, ApiError> {
        let mut changes = if self.removed.is_empty() {
            Vec::new()
        } else {
            Commit::removal_changes(board, &self.removed)
                .map_err(|e| ApiError::internal(format!("the items can't be removed: {e}")))?
        };
        for id in &self.modified {
            let (Some(before), Some(after)) = (board.item(id), self.board.item(id)) else {
                continue;
            };
            if before != after {
                changes.push(Change {
                    id: *id,
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                });
            }
        }
        Ok(changes)
    }
}

/// The footprint a pad (or another child) belongs to.
fn footprint_of<'b>(board: &'b Board, id: &ItemId) -> Option<&'b Footprint> {
    match board.item(board.index().listed_by(id).first()?) {
        Some(BoardItem::Footprint(fp)) => Some(fp),
        _ => None,
    }
}

/// `IsNull()`: a track or arc whose ends meet.
fn is_null(item: &BoardItem) -> bool {
    match item {
        BoardItem::Track(t) => t.start == t.end,
        BoardItem::Arc(a) => a.track.start == a.track.end,
        _ => true,
    }
}

/// `IsPointOnEnds( point )` with no distance: the point is one of the track's ends.
fn on_ends(track: &Track, p: Vector2I) -> bool {
    track.start == p || track.end == p
}

/// The bits `start` and `end` for each of `track`'s ends that is `a` or `b`.
fn ends_flags(a: Vector2I, b: Vector2I, track: &Track, start: u32, end: u32) -> u32 {
    let mut flags = 0;
    if a == track.start || b == track.start {
        flags |= start;
    }
    if a == track.end || b == track.end {
        flags |= end;
    }
    flags
}

/// A track's layer and its ends in order, so a track and its twin share a key.
type EndsKey = (PcbLayerId, (i32, i32), (i32, i32));

/// The [`EndsKey`] of a track.
fn ends_key(t: &Track) -> EndsKey {
    let (a, b) = ((t.start.x, t.start.y), (t.end.x, t.end.y));
    (t.layer, a.min(b), a.max(b))
}

/// Whether the track's polygon (`TransformShapeToPolygon`, cut inside) lies inside the pad's
/// polygon on the track's layer (`GetEffectivePolygon`, cut inside).
fn inside_pad(
    board: &Board,
    item: &BoardItem,
    track: &Track,
    pad_item: &BoardItem,
    pad: &Pad,
    fp: Option<&Footprint>,
) -> bool {
    let max_error = board.design_settings.legacy.max_error;
    let corners: Vec<Vector2I> = match item {
        BoardItem::Arc(arc) => {
            let f = |p: Vector2I| (f64::from(p.x), f64::from(p.y));
            let line = arc_points(f(track.start), f(arc.mid), f(track.end), max_error);
            let round = |p: (f64, f64)| Vector2I::new(ki_round(p.0), ki_round(p.1));
            line.windows(2)
                .flat_map(|w| {
                    transform_oval_to_polygon(round(w[0]), round(w[1]), track.width, max_error, 0)
                })
                .collect()
        }
        _ => transform_oval_to_polygon(track.start, track.end, track.width, max_error, 0),
    };
    let layer = track.layer;
    let t = fp.map(|fp| &fp.transform);
    let polygon = transform_shape_to_polygon(
        pad,
        layer,
        t,
        pad.size(layer, t),
        round_rect_radius(pad, layer, pad.padstack.size(layer)),
        0,
        max_error,
    );
    match polygon {
        PadPolygon::Convex(outline) => corners.iter().all(|p| inside_convex(&outline, *p)),
        // Corners inside a concave shape don't put the edges inside: a track across a custom
        // pad's notch can pass here where KiCad's subtraction keeps it.
        PadPolygon::Custom { .. } => {
            let Some(shape) = effective_shape(board, pad_item, fp, layer, Flash::Always) else {
                return false;
            };
            corners.iter().all(|p| shape.collides_point(*p))
        }
    }
}

/// Whether `p` is inside a convex outline, or on its edge.
fn inside_convex(outline: &[Vector2I], p: Vector2I) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let (mut left, mut right) = (false, false);
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let cross = (i64::from(b.x) - i64::from(a.x)) * (i64::from(p.y) - i64::from(a.y))
            - (i64::from(b.y) - i64::from(a.y)) * (i64::from(p.x) - i64::from(a.x));
        left |= cross > 0;
        right |= cross < 0;
        if left && right {
            return false;
        }
    }
    true
}
