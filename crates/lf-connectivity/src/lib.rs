// Ported from KiCad: pcbnew/connectivity (see each module) @ 2608f6001b
// Deliberate differences: see each module.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which copper items of a board touch, as KiCad's connectivity engine finds it. It tests every
//! layer two items share, so solder mask openings that meet join their items too. The answer
//! depends on the board alone, so the server and the browser always give the same one.

mod algo;
mod data;
mod items;
mod rtree;
mod zone_fill;

pub use data::Connectivity;
pub use items::NetCode;
