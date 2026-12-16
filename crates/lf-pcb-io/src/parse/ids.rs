// Ported from KiCad: common/kiid.cpp (KIID::Increment), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (CurStrToKIID, the teardrop UUID loop in parseZONE) @ 2608f6001b
// Deliberate differences: KiCad keeps duplicate UUIDs as read and gives items with none a random or name-based UUID in memory. The arena needs one item per key, so the first item with a UUID keys by it and later duplicates, and items with none, get a made-up key by KIID::Increment, as KiCad does when it needs a deterministic replacement. Made-up keys are never nil (KiCad's "no link" sentinel) and never a UUID the file uses. The item keeps its file UUID, so the file is written back as read.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Arena keys for the items of one file.

use std::collections::BTreeSet;

use lf_board::{ItemId, Kiid};
use lf_sexpr::Node;

/// Where made-up keys start when nothing has been allocated yet.
const SEED: Kiid = Kiid::from_bytes([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);

/// Hands out unique, non-nil arena keys while a file is read.
#[derive(Debug, Clone, Default)]
pub(crate) struct IdAllocator {
    /// Every UUID written anywhere in the file.
    in_file: BTreeSet<Kiid>,
    /// Keys handed out so far.
    taken: BTreeSet<Kiid>,
    /// The last key handed out.
    last: Option<Kiid>,
}

impl IdAllocator {
    /// An allocator that keeps clear of every `(uuid ...)` and `(tstamp ...)` value in `root`.
    pub fn reserving(root: &Node) -> IdAllocator {
        let mut ids = IdAllocator::default();
        collect(root, &mut ids.in_file);
        ids
    }

    /// The key for an item whose file UUID is `file_id`: the UUID itself the first time it is
    /// seen, otherwise the next free key after it, or after the last key for an item with none.
    pub fn alloc(&mut self, file_id: Option<Kiid>) -> ItemId {
        let id = match file_id {
            Some(id) if !id.is_nil() && self.taken.insert(id) => id,
            Some(id) if !id.is_nil() => self.made_up(id),
            _ => self.made_up(self.last.unwrap_or(SEED)),
        };
        self.last = Some(id);
        id
    }

    fn made_up(&mut self, mut id: Kiid) -> Kiid {
        while id.is_nil() || self.taken.contains(&id) || self.in_file.contains(&id) {
            id.increment();
        }
        self.taken.insert(id);
        id
    }
}

fn collect(node: &Node, out: &mut BTreeSet<Kiid>) {
    if let Node::List(items) = node {
        if matches!(node.head(), Some("uuid") | Some("tstamp"))
            && let [_, Node::Str(s) | Node::Symbol(s) | Node::Number(s)] = items.as_slice()
            && let Some(id) = Kiid::parse(s)
        {
            out.insert(id);
        }
        for item in items {
            collect(item, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kiid(s: &str) -> Kiid {
        Kiid::parse(s).unwrap()
    }

    #[test]
    fn first_use_keeps_the_uuid_and_duplicates_avoid_file_uuids() {
        let root = lf_sexpr::parse(
            "(r (a (uuid \"00000000-0000-0000-0000-000000000005\")) (b (uuid \"00000000-0000-0000-0000-000000000006\")))",
        )
        .unwrap();
        let mut ids = IdAllocator::reserving(&root);
        let five = kiid("00000000-0000-0000-0000-000000000005");
        assert_eq!(ids.alloc(Some(five)), five);
        // 6 belongs to a later item in the file, so the duplicate of 5 skips it.
        assert_eq!(
            ids.alloc(Some(five)),
            kiid("00000000-0000-0000-0000-000000000007")
        );
        let six = kiid("00000000-0000-0000-0000-000000000006");
        assert_eq!(ids.alloc(Some(six)), six);
    }

    #[test]
    fn missing_and_nil_uuids_get_non_nil_keys() {
        let mut ids = IdAllocator::default();
        let a = ids.alloc(None);
        let b = ids.alloc(Some(Kiid::nil()));
        assert!(!a.is_nil() && !b.is_nil());
        assert_ne!(a, b);
        // Deterministic: the same sequence gives the same keys.
        let mut again = IdAllocator::default();
        assert_eq!((again.alloc(None), again.alloc(None)), (a, b));
    }
}
