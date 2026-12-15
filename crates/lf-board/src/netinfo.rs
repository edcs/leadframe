// Ported from KiCad: pcbnew/netinfo.h, pcbnew/netinfo_item.cpp (NETINFO_ITEM net chain fields) @ 2608f6001b
// Deliberate differences: KiCad numbers nets (`GetNetCode`) and keeps a net 0 with an empty name for unconnected items; since file format 20251028 a board file refers to nets by name only, so this model has no codes and no net 0. The list is in the order nets were first met, which is the order KiCad would number them. A terminal pad is kept as the UUID the file named (`m_terminalPadUuids`). KiCad also holds the resolved pad (`m_terminalPads`) and writes only that: `BuildListOfNets` runs after every load (`board_loader.cpp`, `PCB_EDIT_FRAME::OpenProjectFiles` in `files.cpp`), `NETINFO_ITEM::Clear` nulls the pad pointers, and only the parser calls `ResolveTerminalPads`, so a loaded board saves with no `terminal_pad`. `terminal_pads_set` stands for a resolved pointer: it is false after a read, and a caller that sets the pads in this session sets it so they are written.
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
    /// Whether the terminal pads were set in this session, so `GetTerminalPad( i )` is not null
    /// and the pads are written. A read leaves it false.
    pub terminal_pads_set: bool,
}

impl NetInfo {
    /// The terminal pad UUIDs as text, empty for none.
    pub fn terminal_pad_uuids_text(&self) -> [String; 2] {
        self.terminal_pads
            .map(|p| p.map(|k| k.as_string()).unwrap_or_default())
    }

    pub fn new(name: impl Into<String>) -> NetInfo {
        NetInfo {
            name: name.into(),
            ..NetInfo::default()
        }
    }
}
