// Ported from KiCad: none (Leadframe's net list for the public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board's nets: each net's classes and how many pads, tracks and vias carry it.

use std::collections::BTreeMap;

use lf_board::net_settings::{CompiledNetSettings, NetSettings};
use lf_board::{Board, BoardItem, FieldId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One net.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetInfo {
    pub name: String,
    /// The net's classes, as the project assigns or matches them, lowest priority first;
    /// `["Default"]` when none applies.
    pub classes: Vec<String>,
    /// How many pads carry the net.
    pub pads: usize,
    /// How many tracks carry it, arc tracks included.
    pub tracks: usize,
    /// How many vias carry it.
    pub vias: usize,
    /// Each pad on the net as `REF.PAD`, such as `U3.2`, sorted. Only when one net was asked
    /// for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_refs: Option<Vec<String>>,
}

/// The result of `list_nets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetList {
    /// The nets, sorted by name. The unnamed net (no connection) isn't listed.
    pub nets: Vec<NetInfo>,
}

#[derive(Default)]
struct Counts {
    pads: usize,
    tracks: usize,
    vias: usize,
    pad_refs: Vec<String>,
}

/// The board's nets with the classes `nets` gives them, or only the net named `net`, with its
/// pads listed. A `net` the board doesn't have gives an empty list.
pub fn net_list(board: &Board, nets: &NetSettings, net: Option<&str>) -> NetList {
    let compiled = CompiledNetSettings::new(nets.clone());
    net_list_with(board, |n| compiled.effective_classes(n), net, None)
}

/// [`net_list`], with each net's classes from `classes`, and optionally only the nets whose
/// names contain `contains`, ignoring case (a net search). `net` and `contains` both given
/// must both hold.
pub fn net_list_with(
    board: &Board,
    classes: impl Fn(&str) -> Vec<String>,
    net: Option<&str>,
    contains: Option<&str>,
) -> NetList {
    let needle = contains.map(str::to_lowercase);
    let wanted = |name: &str| {
        !name.is_empty()
            && net.is_none_or(|n| n == name)
            && needle
                .as_deref()
                .is_none_or(|n| name.to_lowercase().contains(n))
    };
    let mut counts: BTreeMap<&str, Counts> = BTreeMap::new();
    for info in &board.nets {
        if wanted(&info.name) {
            counts.entry(&info.name).or_default();
        }
    }
    for (_, item) in board.items() {
        let (name, slot): (Option<&str>, fn(&mut Counts)) = match item {
            BoardItem::Track(track) => (track.net.as_deref(), |c| c.tracks += 1),
            BoardItem::Arc(arc) => (arc.track.net.as_deref(), |c| c.tracks += 1),
            BoardItem::Via(via) => (via.net.as_deref(), |c| c.vias += 1),
            _ => continue,
        };
        if let Some(name) = name.filter(|n| wanted(n)) {
            slot(counts.entry(name).or_default());
        }
    }
    // Pads through their footprints, for the reference.
    for (_, item) in board.items() {
        let BoardItem::Footprint(fp) = item else {
            continue;
        };
        let reference = fp.fields.iter().find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.id == FieldId::Reference => {
                Some(field.text.text.text.as_str())
            }
            _ => None,
        });
        for pad_id in &fp.pads {
            let Some(BoardItem::Pad(pad)) = board.item(pad_id) else {
                continue;
            };
            if let Some(name) = pad.net.as_deref().filter(|n| wanted(n)) {
                let c = counts.entry(name).or_default();
                c.pads += 1;
                if net.is_some() {
                    c.pad_refs
                        .push(format!("{}.{}", reference.unwrap_or(""), pad.number));
                }
            }
        }
    }
    let nets = counts
        .into_iter()
        .map(|(name, mut c)| NetInfo {
            name: name.to_string(),
            classes: classes(name),
            pads: c.pads,
            tracks: c.tracks,
            vias: c.vias,
            pad_refs: net.is_some().then(|| {
                c.pad_refs.sort();
                c.pad_refs
            }),
        })
        .collect();
    NetList { nets }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> (Board, NetSettings) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer");
        let text = std::fs::read_to_string(dir.join("pic_programmer.kicad_pcb")).unwrap();
        let board = lf_pcb_io::read_board(&text).unwrap();
        let project = std::fs::read_to_string(dir.join("pic_programmer.kicad_pro")).unwrap();
        let project = lf_pcb_io::parse_project(&project).unwrap();
        (board, project.net_settings)
    }

    #[test]
    fn nets_can_be_searched_by_part_of_their_name_ignoring_case() {
        let (board, settings) = demo();
        let compiled = CompiledNetSettings::new(settings);
        let all = net_list_with(&board, |n| compiled.effective_classes(n), None, None);
        let some = all
            .nets
            .iter()
            .find(|n| n.name.len() > 2)
            .unwrap()
            .name
            .clone();
        let part = some[1..some.len() - 1].to_uppercase();
        let found = net_list_with(&board, |n| compiled.effective_classes(n), None, Some(&part));
        assert!(found.nets.iter().any(|n| n.name == some));
        assert!(
            found
                .nets
                .iter()
                .all(|n| n.name.to_lowercase().contains(&part.to_lowercase()))
        );
        // Counts are the same as in the full list, and the order is the name order.
        for n in &found.nets {
            assert_eq!(Some(n), all.nets.iter().find(|a| a.name == n.name));
        }
        let none = net_list_with(&board, |_| vec![], None, Some("no such net anywhere"));
        assert!(none.nets.is_empty());
    }

    #[test]
    fn nets_are_sorted_with_their_classes_and_counts() {
        let (board, settings) = demo();
        let list = net_list(&board, &settings, None);
        let names: Vec<&str> = list.nets.iter().map(|n| n.name.as_str()).collect();
        assert!(names.is_sorted());
        assert!(!names.contains(&""));
        let vcc = list.nets.iter().find(|n| n.name == "VCC").unwrap();
        assert_eq!(vcc.classes, ["POWER"]);
        assert!(vcc.pads > 0 && vcc.tracks > 0);
        assert_eq!(vcc.pad_refs, None);
    }

    #[test]
    fn one_net_lists_its_pads() {
        let (board, settings) = demo();
        let list = net_list(&board, &settings, Some("VCC"));
        assert_eq!(list.nets.len(), 1);
        let refs = list.nets[0].pad_refs.as_ref().unwrap();
        assert_eq!(refs.len(), list.nets[0].pads);
        assert!(refs.is_sorted());
        assert!(refs.iter().all(|r| r.contains('.')));
        assert!(net_list(&board, &settings, Some("NOPE")).nets.is_empty());
    }
}
