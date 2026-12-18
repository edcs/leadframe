// Ported from KiCad: none (tests for Leadframe's lines that follow a drag)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lines that follow a drag: from the moving items to the nearest point of the rest of each
//! of their nets, and between the moving items.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::collections::{HashMap, HashSet};

use lf_board::{BoardItem, ItemId};
use lf_connectivity::{Connectivity, LocalLine, NetCode};
use lf_geom::{Vector2I, pt_dist_sq};
use support::{board, footprint, id, smd, track, vendor};

fn mm(v: f64) -> i32 {
    lf_geom::units::mm_to_iu(v)
}

fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

fn net_of(c: &Connectivity, name: &str) -> NetCode {
    c.clusters()
        .into_iter()
        .map(|(net, _)| net)
        .find(|net| c.net_name(*net) == name)
        .expect("the net has items")
}

/// Two pads on A that stay, 20 mm apart, and a part with a pad on A that moves along the line
/// above them, starting over the first.
#[test]
fn the_line_goes_to_the_nearest_point_of_the_rest_of_the_net() {
    let b = board(&[
        footprint(10, (0.0, 0.0), &[smd(11, "1", (0.0, 0.0), "A")]),
        footprint(20, (20.0, 0.0), &[smd(21, "1", (0.0, 0.0), "A")]),
        footprint(30, (0.0, 5.0), &[smd(31, "1", (0.0, 0.0), "A")]),
    ]);
    let c = Connectivity::build(&b);
    let a = net_of(&c, "A");
    let mut local = c.local(&b, &[id(30)]);
    assert_eq!(local.blocked(), &HashSet::from([id(31)]));
    let line = |x: f64, to: Vector2I| LocalLine {
        net: a,
        a: at(x, 5.0),
        b: to,
    };
    // Short of halfway the line goes to the first pad, past it to the second.
    assert_eq!(local.lines(&c, at(0.0, 0.0)), [line(0.0, at(0.0, 0.0))]);
    assert_eq!(local.lines(&c, at(9.0, 0.0)), [line(9.0, at(0.0, 0.0))]);
    assert_eq!(local.lines(&c, at(11.0, 0.0)), [line(11.0, at(20.0, 0.0))]);
    assert_eq!(local.lines(&c, at(25.0, 0.0)), [line(25.0, at(20.0, 0.0))]);
    // Back again.
    assert_eq!(local.lines(&c, at(-3.0, 0.0)), [line(-3.0, at(0.0, 0.0))]);
}

/// The lines between the moving items are the engine's, at the items' positions moved by the
/// offset, on no net, as KiCad draws them. A group moves its members.
#[test]
fn nets_within_the_moving_items_draw_their_own_lines() {
    let group = "(group \"\" (uuid \"00000000-0000-4000-8000-000000000099\")
        (members \"00000000-0000-4000-8000-000000000010\" \"00000000-0000-4000-8000-000000000020\"))";
    let b = board(&[
        // A part with two pads on B, and another on B with a pad on C too.
        footprint(
            10,
            (50.0, 50.0),
            &[smd(11, "1", (0.0, 0.0), "B"), smd(12, "2", (3.0, 0.0), "B")],
        ),
        footprint(
            20,
            (60.0, 50.0),
            &[smd(21, "1", (0.0, 0.0), "B"), smd(22, "2", (0.0, 3.0), "C")],
        ),
        // C has a pad that stays.
        footprint(30, (60.0, 70.0), &[smd(31, "1", (0.0, 0.0), "C")]),
        group.to_string(),
    ]);
    let c = Connectivity::build(&b);
    let offset = at(1.0, 2.0);

    // The part alone: B has nothing else that stays but the other part's pad.
    let mut part = c.local(&b, &[id(10)]);
    let lines = part.lines(&c, offset).to_vec();
    let b_net = net_of(&c, "B");
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        LocalLine {
            net: b_net,
            a: at(54.0, 52.0),
            b: at(60.0, 50.0),
        }
    );
    let ends = [lines[1].a, lines[1].b];
    assert_eq!(lines[1].net, NetCode(0));
    assert!(ends.contains(&at(51.0, 52.0)) && ends.contains(&at(54.0, 52.0)));

    // The group: all of B moves, so B draws only the lines between its pads. C still reaches
    // the pad that stays.
    let mut both = c.local(&b, &[id(99)]);
    assert_eq!(
        both.blocked(),
        &HashSet::from([id(11), id(12), id(21), id(22)])
    );
    let lines = both.lines(&c, offset).to_vec();
    let within: Vec<&LocalLine> = lines.iter().filter(|l| l.net == NetCode(0)).collect();
    let engine: Vec<_> = c.unconnected_on("B").to_vec();
    assert_eq!(within.len(), engine.len());
    assert_eq!(within.len(), 2);
    for l in &within {
        // Each end is a pad of B moved by the offset.
        let pads = [at(51.0, 52.0), at(54.0, 52.0), at(61.0, 52.0)];
        assert!(pads.contains(&l.a) && pads.contains(&l.b), "{l:?}");
    }
    let c_net = net_of(&c, "C");
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.net != NetCode(0))
            .collect::<Vec<_>>(),
        [&LocalLine {
            net: c_net,
            a: at(61.0, 55.0),
            b: at(60.0, 70.0),
        }]
    );
}

#[test]
fn a_net_with_nothing_else_on_it_draws_nothing() {
    let b = board(&[
        footprint(
            10,
            (0.0, 0.0),
            &[
                smd(11, "1", (0.0, 0.0), "LONE"),
                smd(12, "2", (2.0, 0.0), ""),
            ],
        ),
        // Another net.
        footprint(20, (9.0, 9.0), &[smd(21, "1", (0.0, 0.0), "OTHER")]),
        footprint(30, (19.0, 9.0), &[smd(31, "1", (0.0, 0.0), "OTHER")]),
    ]);
    let c = Connectivity::build(&b);
    let mut local = c.local(&b, &[id(10)]);
    assert_eq!(local.lines(&c, at(5.0, 5.0)), []);
    // An item that isn't on the board moves nothing.
    let mut none = c.local(&b, &[id(77)]);
    assert_eq!(none.lines(&c, at(5.0, 5.0)), []);
    assert!(none.blocked().is_empty());

    // A track on LONE that stays gives the net something to reach.
    let b = board(&[
        footprint(10, (0.0, 0.0), &[smd(11, "1", (0.0, 0.0), "LONE")]),
        track(40, (0.0, 10.0), (4.0, 10.0), "F.Cu", "LONE"),
    ]);
    let c = Connectivity::build(&b);
    let mut local = c.local(&b, &[id(10)]);
    let lines = local.lines(&c, at(5.0, 5.0)).to_vec();
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0].a, lines[0].b), (at(5.0, 5.0), at(4.0, 10.0)));
}

/// A small, repeatable source of numbers.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    /// Between `-span` and `span` millimetres, in steps of a hundredth.
    fn offset(&mut self, span: i32) -> i32 {
        let steps = span * 100;
        (self.next() % (2 * steps as u64 + 1)) as i32 * 10_000 - span * 1_000_000
    }
}

/// One reused across offsets gives the lines a new one does at each, and each line to the rest
/// of a net is as short as any between the two sets of anchors.
#[test]
fn lines_match_a_fresh_one_at_every_offset() {
    let b = vendor("qa/data/pcbnew/issue22267.kicad_pcb");
    let c = Connectivity::build(&b);
    // The anchors of each net.
    let mut anchors: HashMap<NetCode, Vec<(ItemId, Vector2I)>> = HashMap::new();
    for (net, items) in c.clusters() {
        for item in items {
            let on = anchors.entry(net).or_default();
            on.extend(c.anchors(&item).iter().map(|p| (item, *p)));
        }
    }
    let footprints: Vec<(ItemId, Vec<ItemId>)> = b
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((*id, fp.pads.clone())),
            _ => None,
        })
        .collect();
    assert!(footprints.len() > 10);
    let mut numbers = Numbers(22267);
    let mut checked_lines = 0;
    for (fp, pads) in footprints.iter().take(12) {
        let mut reused = c.local(&b, &[*fp]);
        let pads: HashSet<ItemId> = pads.iter().copied().collect();
        for _ in 0..100 {
            let offset = Vector2I::new(numbers.offset(40), numbers.offset(40));
            let lines = reused.lines(&c, offset).to_vec();
            let fresh = c.local(&b, &[*fp]).lines(&c, offset).to_vec();
            assert_eq!(lines, fresh, "{fp} at {offset:?}");
            for line in lines.iter().filter(|l| l.net != NetCode(0)) {
                let on = &anchors[&line.net];
                let moving = on
                    .iter()
                    .filter(|(i, _)| pads.contains(i))
                    .map(|(_, p)| Vector2I::new(p.x + offset.x, p.y + offset.y));
                let rest: Vec<Vector2I> = on
                    .iter()
                    .filter(|(i, _)| !pads.contains(i))
                    .map(|(_, p)| *p)
                    .collect();
                let shortest = moving
                    .flat_map(|m| rest.iter().map(move |r| pt_dist_sq(m, *r)))
                    .min()
                    .expect("the net has anchors on both sides");
                assert_eq!(pt_dist_sq(line.a, line.b), shortest, "{fp} {line:?}");
                checked_lines += 1;
            }
        }
    }
    assert!(checked_lines > 500, "{checked_lines} lines");
}
