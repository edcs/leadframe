// Ported from KiCad: pcbnew/connectivity (see each module) @ 2608f6001b
// Deliberate differences: see each module.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which copper items of a board touch, as KiCad's connectivity engine finds it. It tests every
//! layer two items share, so solder mask openings that meet join their items too. Items that
//! touch form clusters, and a loaded board's nets spread through them. The clusters that one net
//! still leaves apart are joined by its missing connections, and lines follow the items of a
//! drag. A selection widens along the copper as KiCad's Select Connection widens it. The
//! engine follows edits without being built again. The answer depends on the board alone, so the server and the browser
//! always give the same one.

mod algo;
mod data;
mod delaunator;
mod filter_kruskal;
mod items;
mod local;
mod ratsnest;
mod rtree;
mod select;
mod union_find;
mod zone_fill;

pub use data::{ConnectedOptions, Connectivity, NetChange, default_threads, spread_nets};
pub use items::NetCode;
pub use local::{LocalLine, LocalRatsnest};
pub use ratsnest::{End, Unconnected};
pub use select::{expand_connection, select_connection};
