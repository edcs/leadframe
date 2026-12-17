// Ported from KiCad: none (a helper for Leadframe's own conformance gates)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Spreading nets as KiCad does on load, without letting it hide a net that was lost before.

use lf_board::Board;
use lf_connectivity::Connectivity;

/// Spreads `board`'s nets, which must change the net of `expected` items. Any other number is an
/// error that names some of them: the reader or the writer lost a net and spreading put it back,
/// or spreading itself is wrong.
pub fn spread_expecting(board: &mut Board, expected: usize) -> Result<(), String> {
    const SHOWN: usize = 5;
    let (_, changes) = Connectivity::load(board);
    if changes.len() == expected {
        return Ok(());
    }
    let mut items: Vec<String> = changes
        .iter()
        .take(SHOWN)
        .map(|c| format!("{} now on {:?}", c.id, c.net.as_deref().unwrap_or("")))
        .collect();
    if changes.len() > SHOWN {
        items.push("...".to_string());
    }
    Err(format!(
        "spreading nets changed {} item(s), not {expected}: {}",
        changes.len(),
        items.join(", ")
    ))
}
