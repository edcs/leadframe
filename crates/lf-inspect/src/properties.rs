// Ported from KiCad: none (a re-export of `lf-props`, which ports the property descriptions)
// Deliberate differences: none here; `lf-props` lists each class file's.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item properties, as KiCad's Properties panel lists them. `lf_props::item_properties` reads
//! them, from each kind's table in KiCad's panel order: the class's own groups first, in the
//! order it first uses them (Basic always first), then its bases' groups; within a group a
//! base's properties come before a derived class's, and a replaced property takes the
//! replacing class's place.

pub use lf_props::{Property, item_properties};
