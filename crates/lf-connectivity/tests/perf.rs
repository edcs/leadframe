// Ported from KiCad: none (a timing test for Leadframe's connectivity)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, the contacts of VCU118 and of vme-wren must be found, and their nets
//! spread, well within the time a board takes to load, and be the same for any number of
//! threads. Large fills with many teeth must not take long either, moving a small part must be
//! followed quickly, and taking away or putting back the largest part must not look through the
//! whole board for each pad. The lines that follow a drag of the largest part must keep up with
//! the pointer. A press of Select Connection, and what is connected to an item, must be quick
//! enough for the browser. Adding or deleting one item, and undoing or redoing that, must be
//! as quick as a small part's move.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::time::{Duration, Instant};

use std::collections::HashMap;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_connectivity::{ConnectedOptions, Connectivity, NetChange, expand_connection};
use lf_geom::{Vector2I, maths};

const CEILING: Duration = Duration::from_millis(750);

/// The median time to follow the move of a small part and work out its missing connections.
const COMMIT_CEILING: Duration = Duration::from_millis(50);

/// The median time, on one thread, to follow the largest part of a board taken away or put
/// back. It guards against looking through the whole board for each pad again. Most of the time
/// goes on the missing connections of every net the part touches, which KiCad works out again
/// too.
const WHOLE_PART_CEILING: Duration = Duration::from_millis(250);

/// The 95th percentile, on one thread, of working out the lines of a drag of the largest part
/// for one step: the browser has 4 ms a frame for them, and runs several times slower.
const DRAG_LINES_CEILING: Duration = Duration::from_millis(1);

/// The slowest press of Select Connection on VCU118. The browser has 50 ms for one, and takes
/// about a third longer than a release build here.
const SELECT_CEILING: Duration = Duration::from_millis(30);

/// What is connected to one item, as `list_connected` asks, on VCU118.
const CONNECTED_CEILING: Duration = Duration::from_millis(10);

/// The median time, on one thread, to follow one item added, deleted, undone or redone and
/// work out its missing connections: the time a small part's move takes through the API. It
/// guards against ranking every node again for each new one.
const ONE_ITEM_CEILING: Duration = Duration::from_millis(5);

const BOARDS: [&str; 2] = [
    "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    "demos/vme-wren/vme-wren.kicad_pcb",
];

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn large_boards_build_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let time = |label: &str, build: &dyn Fn() -> Connectivity| {
            let mut runs: Vec<(Duration, Connectivity)> = (0..3)
                .map(|_| {
                    let start = Instant::now();
                    let c = build();
                    (start.elapsed(), c)
                })
                .collect();
            runs.sort_by_key(|r| r.0);
            let (best, c) = runs.swap_remove(0);
            println!("{path}, {label}: {:.0} ms", best.as_secs_f64() * 1000.0);
            (best, c)
        };
        let (_, one) = time("one thread", &|| Connectivity::build_on(&board, 1));
        let (elapsed, many) = time("default threads", &|| Connectivity::build(&board));
        let mut contacts = 0;
        for (id, _) in board.items() {
            let touching = one.touching(id);
            assert_eq!(touching, many.touching(id), "{id}");
            assert_eq!(
                one.flashing().copper_layers(&board, id),
                many.flashing().copper_layers(&board, id),
                "{id}"
            );
            contacts += touching.len();
        }
        println!("{path}: {contacts} contacts, counted from both sides");
        assert!(contacts > 10_000, "only {contacts} contacts");
        assert!(
            cfg!(debug_assertions) || elapsed < CEILING,
            "{path} took {elapsed:?}"
        );

        // Loading spreads nets, so each run needs a board of its own.
        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let elapsed = (0..3)
                .map(|_| {
                    let mut board = board.clone();
                    let start = Instant::now();
                    let loaded = load(&mut board);
                    let elapsed = start.elapsed();
                    drop(loaded);
                    elapsed
                })
                .min()
                .unwrap();
            println!(
                "{path}, load, {label}: {:.0} ms",
                elapsed.as_secs_f64() * 1000.0
            );
            assert!(
                cfg!(debug_assertions) || elapsed < CEILING,
                "{path} took {elapsed:?} to load"
            );
        }
    }
}

/// Two combs of one net with their teeth between each other's, which don't touch, so every
/// point of each is looked for in the other.
///
/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "tests fills of a hundred thousand points; run it in release"]
fn interleaved_combs_build_in_time() {
    // Millimetres, round the origin: each comb has `TEETH` teeth of four points.
    const TEETH: usize = 25_000;
    const PITCH: f64 = 0.04;
    let half = TEETH as f64 * PITCH / 2.0;
    let comb = |shift: f64, up: f64| -> Vec<(f64, f64)> {
        let mut points = vec![
            (half + 1.0, -up * (half + 1.0)),
            (-half - 1.0, -up * (half + 1.0)),
        ];
        for tooth in 0..TEETH {
            let x = -half + tooth as f64 * PITCH + shift;
            let (root, tip) = (-up * half, up * (half - 1.0));
            points.extend([(x, root), (x, tip), (x + 0.01, tip), (x + 0.01, root)]);
        }
        points
    };
    let combs = [comb(0.0, 1.0), comb(0.02, -1.0)];
    for (label, degrees) in [
        ("vertical", 0.0_f64),
        ("horizontal", 90.0),
        ("45 degree", 45.0),
    ] {
        let (sin, cos) = maths::sin_cos(degrees.to_radians());
        let turned = |points: &[(f64, f64)]| -> Vec<(f64, f64)> {
            let to_nm = |v: f64| (v * 1e6).round() / 1e6;
            points
                .iter()
                .map(|(x, y)| (to_nm(x * cos - y * sin), to_nm(x * sin + y * cos)))
                .collect()
        };
        let (a, b) = (turned(&combs[0]), turned(&combs[1]));
        let board = support::board(&[
            support::zone(1, "F.Cu", "GND", &[&a], ""),
            support::zone(2, "F.Cu", "GND", &[&b], ""),
        ]);
        let start = Instant::now();
        let c = Connectivity::build_on(&board, 1);
        let elapsed = start.elapsed();
        println!(
            "{label} teeth, {} points each: {:.1} ms",
            a.len(),
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(c.touching(&support::id(1)).is_empty());
        // Bands run along X or Y, so neither helps with long diagonal teeth.
        assert!(
            cfg!(debug_assertions) || degrees == 45.0 || elapsed < CEILING,
            "{label} teeth took {elapsed:?}"
        );
    }
}

/// A part and the nets of its two pads.
type TwoPads = (ItemId, [String; 2]);

/// The parts with two pads that have copper, in the board's order, and how many pads each net
/// has.
fn two_pad_parts(board: &Board) -> (Vec<TwoPads>, HashMap<String, usize>) {
    let mut pads_on: HashMap<String, usize> = HashMap::new();
    let mut parts = Vec::new();
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(BoardItem::Footprint(fp)) = board.item(id) else {
            continue;
        };
        let nets: Vec<String> = fp
            .pads
            .iter()
            .filter_map(|p| board.item(p))
            .filter(|p| matches!(p, BoardItem::Pad(pad) if pad.layer_set().0 & lf_board::LayerSet::all_cu_mask().0 != 0))
            .map(|p| p.net().unwrap_or("").to_string())
            .collect();
        for net in &nets {
            *pads_on.entry(net.clone()).or_default() += 1;
        }
        if let [a, b] = &nets[..] {
            parts.push((*id, [a.clone(), b.clone()]));
        }
    }
    (parts, pads_on)
}

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn moving_a_small_part_is_followed_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let (parts, pads_on) = two_pad_parts(&board);
        // The ground net has the most pads.
        let ground = pads_on
            .iter()
            .filter(|(net, _)| !net.is_empty())
            .max_by_key(|(net, count)| (**count, std::cmp::Reverse((*net).clone())))
            .map(|(net, _)| net.clone())
            .expect("a net");
        let few = |net: &String| !net.is_empty() && pads_on[net] <= 10;
        let signal = parts
            .iter()
            .find(|(_, nets)| nets.iter().all(few))
            .expect("a part on signal nets");
        let grounded = parts
            .iter()
            .find(|(_, nets)| nets.contains(&ground) && nets.iter().any(few))
            .expect("a part on the ground net");
        println!(
            "{path}: signal part on {:?}, ground part on {:?}, ground net {ground} with {} pads",
            signal.1, grounded.1, pads_on[&ground]
        );

        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let mut b = board.clone();
            let start = Instant::now();
            let (mut c, _) = load(&mut b);
            println!(
                "{path}, load, {label}: {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            for (kind, part) in [("signal", signal.0), ("ground", grounded.0)] {
                let mut times: Vec<Duration> = (0..50)
                    .map(|i| {
                        // A tenth of a millimetre back and forth.
                        let step = if i % 2 == 0 { 100_000 } else { -100_000 };
                        b.move_items(&[part], Vector2I::new(step, 0)).unwrap();
                        let start = Instant::now();
                        c.commit(&mut b, &[part]);
                        c.refresh_unconnected(&b);
                        start.elapsed()
                    })
                    .collect();
                times.sort_unstable();
                let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
                println!(
                    "{path}, commit, {kind} part, {label}: median {:.2} ms, worst {:.2} ms",
                    median.as_secs_f64() * 1000.0,
                    worst.as_secs_f64() * 1000.0
                );
                assert!(
                    cfg!(debug_assertions) || median < COMMIT_CEILING,
                    "{path}: following a {kind} part took {median:?}"
                );
            }
        }
    }
}

/// Takes a part and everything it owns off the board.
fn take_away(board: &mut Board, part: ItemId) -> Vec<(ItemId, BoardItem)> {
    let item = board.item(&part).cloned().expect("the part is there");
    let mut gone: Vec<(ItemId, BoardItem)> = Board::referenced_ids(&item)
        .into_iter()
        .filter_map(|id| Some((id, board.remove_owned_item(&id)?)))
        .collect();
    gone.push((part, board.remove_item(&part).unwrap()));
    gone
}

/// Puts back what [`take_away`] took, the part last, at the end of the board's list.
fn put_back(board: &mut Board, items: &[(ItemId, BoardItem)]) {
    let (part, owned) = items.split_last().unwrap();
    for (id, item) in owned {
        board.add_owned_item(*id, item.clone()).unwrap();
    }
    board.add_item(part.0, part.1.clone()).unwrap();
}

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn taking_away_and_putting_back_the_largest_part_is_followed_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let largest = board
            .children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Item(id) => match board.item(id) {
                    Some(BoardItem::Footprint(fp)) => Some((fp.pads.len(), *id)),
                    _ => None,
                },
                BoardChild::Raw(_) => None,
            })
            .max_by_key(|(pads, _)| *pads)
            .expect("a part");
        println!("{path}: the largest part has {} pads", largest.0);
        let part = largest.1;
        let mut slow = Vec::new();

        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let mut b = board.clone();
            let start = Instant::now();
            let (mut c, _) = load(&mut b);
            println!(
                "{path}, load, {label}: {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            let (mut away, mut back) = (Vec::new(), Vec::new());
            for _ in 0..50 {
                let items = take_away(&mut b, part);
                let start = Instant::now();
                c.commit(&mut b, &[part]);
                c.refresh_unconnected(&b);
                away.push(start.elapsed());
                put_back(&mut b, &items);
                let start = Instant::now();
                c.commit(&mut b, &[part]);
                c.refresh_unconnected(&b);
                back.push(start.elapsed());
            }
            for (kind, mut times) in [("taking it away", away), ("putting it back", back)] {
                times.sort_unstable();
                let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
                println!(
                    "{path}, commit, {kind}, {label}: median {:.2} ms, worst {:.2} ms",
                    median.as_secs_f64() * 1000.0,
                    worst.as_secs_f64() * 1000.0
                );
                if !cfg!(debug_assertions) && label == "one thread" && median >= WHOLE_PART_CEILING
                {
                    slow.push(format!("{kind}, {label}: {median:?}"));
                }
            }
        }
        assert!(slow.is_empty(), "{path}: {slow:?}");
    }
}

/// The lines that follow a drag of each board's largest part, which has hundreds of ground pads.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn drag_lines_of_the_largest_part() {
    for path in BOARDS {
        let board = support::vendor(path);
        let c = Connectivity::build_on(&board, 1);
        let (id, pads) = board
            .items()
            .filter_map(|(id, item)| match item {
                BoardItem::Footprint(fp) => Some((*id, fp.pads.len())),
                _ => None,
            })
            .max_by_key(|(_, pads)| *pads)
            .unwrap();
        let start = Instant::now();
        let mut local = c.local(&board, &[id]);
        let made = start.elapsed();
        let mut times = Vec::new();
        let mut count = 0;
        for i in 0..48 {
            let start = Instant::now();
            count = local
                .lines(&c, Vector2I::new(i * 100_000, i * 50_000))
                .len();
            times.push(start.elapsed());
        }
        times.sort();
        let p95 = times[45];
        println!(
            "{path}: {pads} pads, {count} lines, made in {:.2} ms, lines median {:.3} ms, p95 {:.3} ms",
            made.as_secs_f64() * 1e3,
            times[24].as_secs_f64() * 1e3,
            p95.as_secs_f64() * 1e3
        );
        assert!(p95 <= DRAG_LINES_CEILING, "{path}: {p95:?}");
    }
}

/// The best of three runs of `f`.
fn best<T>(f: impl Fn() -> T) -> (Duration, T) {
    let mut runs: Vec<(Duration, T)> = (0..3)
        .map(|_| {
            let start = Instant::now();
            let out = f();
            (start.elapsed(), out)
        })
        .collect();
    runs.sort_by_key(|r| r.0);
    runs.swap_remove(0)
}

/// Select Connection on VCU118: three presses from a track of GND and from a track of the signal
/// net with the most tracks, and one press from two hundred GND tracks. Then what is joined to a
/// GND pad, through the planes and without them, as `list_connected` asks.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn select_connection_on_vcu118() {
    let board = support::vendor(BOARDS[0]);
    let c = Connectivity::build(&board);
    let tracks_of = |net: &str| -> Vec<ItemId> {
        let mut ids: Vec<ItemId> = board
            .items()
            .filter(
                |(_, item)| matches!(item, BoardItem::Track(t) if t.net.as_deref() == Some(net)),
            )
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        ids
    };
    let mut per_net: HashMap<&str, usize> = HashMap::new();
    for (_, item) in board.items() {
        if let BoardItem::Track(t) = item
            && let Some(net) = t.net.as_deref()
        {
            *per_net.entry(net).or_default() += 1;
        }
    }
    let signal = per_net
        .iter()
        .filter(|(net, _)| !net.contains("GND") && !net.starts_with("VCC") && !net.contains('V'))
        .max_by_key(|(net, n)| (**n, std::cmp::Reverse(**net)))
        .map(|(net, _)| net.to_string())
        .unwrap();
    let mut slowest = Duration::ZERO;
    for net in ["GND", signal.as_str()] {
        let mut ids = vec![tracks_of(net)[0]];
        for press in 1..=3 {
            let (elapsed, got) = best(|| expand_connection(&board, &c, &ids, &|_| true));
            println!(
                "{net}, press {press}: {} items, {:.2} ms",
                got.len(),
                elapsed.as_secs_f64() * 1e3
            );
            slowest = slowest.max(elapsed);
            ids = got;
        }
    }
    let gnd: Vec<ItemId> = tracks_of("GND").into_iter().take(200).collect();
    let (elapsed, got) = best(|| expand_connection(&board, &c, &gnd, &|_| true));
    println!(
        "200 GND tracks, one press: {} items, {:.2} ms",
        got.len(),
        elapsed.as_secs_f64() * 1e3
    );
    slowest = slowest.max(elapsed);
    let slowest_press = slowest;

    let pad = board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Pad(p) if p.net.as_deref() == Some("GND")))
        .map(|(id, _)| *id)
        .unwrap();
    let mut slowest = Duration::ZERO;
    // Nearly everything on VCU118 is one cluster through copper of any net; a track alone is
    // one of the few that aren't.
    let alone = board
        .items()
        .find(|(id, item)| {
            matches!(item, BoardItem::Track(_))
                && c.connected(id, ConnectedOptions::default()).len() < 10
        })
        .map(|(id, _)| *id)
        .unwrap();
    for (label, id) in [
        ("a GND pad", pad),
        ("a signal track", tracks_of(&signal)[0]),
        ("a track in a small cluster", alone),
    ] {
        for exclude_zones in [false, true] {
            let opts = ConnectedOptions {
                direct: false,
                exclude_zones,
            };
            let (elapsed, got) = best(|| c.connected(&id, opts));
            println!(
                "connected to {label}, zones left out {exclude_zones}: {} items, {:.2} ms",
                got.len(),
                elapsed.as_secs_f64() * 1e3
            );
            slowest = slowest.max(elapsed);
        }
    }
    assert!(
        cfg!(debug_assertions) || slowest_press < SELECT_CEILING,
        "a press took {slowest_press:?}"
    );
    assert!(
        cfg!(debug_assertions) || slowest < CONNECTED_CEILING,
        "connected took {slowest:?}"
    );
}

/// The net with the fewest tracks on VCU118, and one of its tracks.
fn track_of_a_small_net(board: &Board) -> BoardItem {
    let mut per_net: HashMap<&str, Vec<&BoardItem>> = HashMap::new();
    for (_, item) in board.items() {
        if let BoardItem::Track(t) = item
            && let Some(net) = t.net.as_deref()
            && !net.is_empty()
        {
            per_net.entry(net).or_default().push(item);
        }
    }
    let (_, tracks) = per_net
        .into_iter()
        .min_by_key(|(net, tracks)| (tracks.len(), *net))
        .expect("a track with a net");
    tracks[0].clone()
}

/// Commits as `Document` does, with nets spread, and gives the time the engine took.
fn timed_commit(
    board: &mut Board,
    history: &mut lf_commit::History,
    c: &mut Connectivity,
    commit: lf_commit::Commit,
) -> Duration {
    let mut elapsed = Duration::ZERO;
    history
        .commit_with(board, commit, |board, ids| {
            let start = Instant::now();
            c.commit(board, ids);
            c.refresh_unconnected(board);
            elapsed = start.elapsed();
            Vec::new()
        })
        .unwrap();
    elapsed
}

/// The engine following an undo or a redo of `ids`.
fn timed_update(board: &Board, c: &mut Connectivity, ids: &[ItemId]) -> Duration {
    let start = Instant::now();
    c.update(board, ids);
    c.refresh_unconnected(board);
    start.elapsed()
}

/// One track added at the end of VCU118's list, undone, redone and deleted, 50 times: each step
/// must be followed as quickly as a small part's move, without ranking every node again.
///
/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn vcu118_add_undo_redo_no_full_rerank() {
    let mut board = support::vendor(BOARDS[0]);
    let (mut c, _) = Connectivity::load_on(&mut board, 1);
    let mut history = lf_commit::History::default();
    let track = track_of_a_small_net(&board);
    let mut times: [Vec<Duration>; 4] = Default::default();
    for n in 0..50u8 {
        let id = lf_board::Kiid::from_bytes([0xE7, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
        let mut item = track.clone();
        item.set_file_uuid(Some(id));
        let add = lf_commit::Commit::add(vec![(id, item)]);
        times[0].push(timed_commit(&mut board, &mut history, &mut c, add));

        let undone = history.undo(&mut board).unwrap();
        let ids: Vec<ItemId> = undone.changes.iter().map(|c| c.id).collect();
        times[1].push(timed_update(&board, &mut c, &ids));
        assert!(board.item(&id).is_none());

        assert!(history.redo(&mut board));
        let ids: Vec<ItemId> = history
            .latest()
            .unwrap()
            .changes
            .iter()
            .map(|c| c.id)
            .collect();
        times[2].push(timed_update(&board, &mut c, &ids));

        let delete = lf_commit::Commit::remove(&board, &id).unwrap();
        times[3].push(timed_commit(&mut board, &mut history, &mut c, delete));
        assert!(board.item(&id).is_none());
    }
    let mut slow = Vec::new();
    for (step, mut times) in ["add", "undo", "redo", "delete"].into_iter().zip(times) {
        times.sort_unstable();
        let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
        println!(
            "VCU118, one track, {step}: median {:.3} ms, worst {:.3} ms",
            median.as_secs_f64() * 1000.0,
            worst.as_secs_f64() * 1000.0
        );
        if !cfg!(debug_assertions) && median >= ONE_ITEM_CEILING {
            slow.push(format!("{step}: {median:?}"));
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
