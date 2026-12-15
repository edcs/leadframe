// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask census`: which raw nodes the board model still keeps, board by board and by tier.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use lf_conformance::Manifest;

/// What one tier holds: boards, the ones that still have raw nodes, and the heads in total.
#[derive(Default)]
struct Tier {
    boards: usize,
    unreadable: usize,
    with_raw: usize,
    heads: BTreeMap<String, usize>,
}

/// The heads of a board's raw nodes with their counts.
fn count_heads(heads: &[String]) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for head in heads {
        *counts.entry(head.as_str()).or_default() += 1;
    }
    counts
}

fn describe(counts: &BTreeMap<&str, usize>) -> String {
    let mut pairs: Vec<_> = counts.iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    pairs
        .iter()
        .map(|(h, n)| format!("{h} \u{2192} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn run(root: &Path) -> Result<(), String> {
    let mut manifest = Manifest::load(root)?;
    manifest.boards.extend(Manifest::load_tier2(root)?.boards);
    if !Manifest::tier2_path(root).exists() {
        println!("tier 2: not built here (run `cargo xtask corpus` with kicad-yaml available)\n");
    }
    let mut tiers: BTreeMap<u8, Tier> = BTreeMap::new();
    for tier in [1, 2, 3] {
        tiers.entry(tier).or_default();
    }
    for tier in tiers.keys().copied().collect::<Vec<_>>() {
        println!("== tier {tier}");
        for entry in manifest.boards.iter().filter(|e| e.tier == tier) {
            let stats = tiers.get_mut(&tier).expect("tier inserted");
            stats.boards += 1;
            let text = fs::read_to_string(root.join(&entry.path))
                .map_err(|e| format!("reading {}: {e}", entry.path))?;
            let board = match lf_pcb_io::read_board(&text) {
                Ok(b) => b,
                Err(e) => {
                    stats.unreadable += 1;
                    println!("{}: cannot read: {e}", entry.path);
                    continue;
                }
            };
            let heads = board.raw_node_heads();
            if heads.is_empty() {
                continue;
            }
            stats.with_raw += 1;
            let counts = count_heads(&heads);
            for (head, n) in &counts {
                *stats.heads.entry(head.to_string()).or_default() += n;
            }
            println!("{}: {}", entry.path, describe(&counts));
        }
        let stats = &tiers[&tier];
        println!(
            "{} board(s), {} with raw nodes, {} unreadable\n",
            stats.boards, stats.with_raw, stats.unreadable
        );
    }
    print_totals(&tiers);
    Ok(())
}

fn print_totals(tiers: &BTreeMap<u8, Tier>) {
    let mut all: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for (tier, stats) in tiers {
        for (head, n) in &stats.heads {
            all.entry(head).or_default()[usize::from(*tier) - 1] = *n;
        }
    }
    let mut rows: Vec<_> = all.into_iter().collect();
    rows.sort_by(|a, b| {
        b.1[0]
            .cmp(&a.1[0])
            .then(b.1.iter().sum::<usize>().cmp(&a.1.iter().sum::<usize>()))
            .then(a.0.cmp(b.0))
    });
    println!("== totals by head (raw nodes)");
    println!(
        "{:<20} {:>8} {:>8} {:>8}",
        "head", "tier 1", "tier 2", "tier 3"
    );
    let mut sums = [0usize; 3];
    for (head, n) in &rows {
        println!("{head:<20} {:>8} {:>8} {:>8}", n[0], n[1], n[2]);
        for i in 0..3 {
            sums[i] += n[i];
        }
    }
    println!(
        "{:<20} {:>8} {:>8} {:>8}",
        "total", sums[0], sums[1], sums[2]
    );
}
