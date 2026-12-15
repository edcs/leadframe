// Ported from KiCad: pcbnew/netinfo.h, pcbnew/netinfo_item.cpp (NETINFO_ITEM net chain fields) @ 2608f6001b
// Deliberate differences: KiCad numbers nets (`GetNetCode`) and keeps a net 0 with an empty name for unconnected items; since file format 20251028 a board file refers to nets by name only, so this model has no codes and no net 0. The list is in the order nets were first met, which is the order KiCad would number them. A terminal pad is kept as the pad's file UUID, because pads aren't resolved while the board header is read.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::Kiid;

/// `NETINFO_ITEM`: a net's name and the net chain it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetInfo {
    /// `GetNetname`.
    pub name: String,
    /// `GetNetChain`: the chain this net is a member of, empty when none.
    pub net_chain: String,
    /// `GetTerminalPad( 0 )` and `GetTerminalPad( 1 )`, by pad UUID.
    pub terminal_pads: [Option<Kiid>; 2],
}

impl NetInfo {
    pub fn new(name: impl Into<String>) -> NetInfo {
        NetInfo {
            name: name.into(),
            ..NetInfo::default()
        }
    }
}
