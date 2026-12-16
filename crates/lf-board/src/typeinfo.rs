// Ported from KiCad: include/core/typeinfo.h @ 2608f6001b
// Deliberate differences: only the board item types are listed. Their declaration order is KiCad's, so the derived ordering matches comparing KICAD_T values, which the file writer's sort comparators do.
// SPDX-License-Identifier: GPL-3.0-or-later

/// `KICAD_T` for the items a board file holds, in KiCad's enum order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KicadT {
    PcbFootprintT,
    PcbPadT,
    PcbShapeT,
    PcbReferenceImageT,
    PcbFieldT,
    PcbGeneratorT,
    PcbTextT,
    PcbTextboxT,
    PcbTableT,
    PcbTablecellT,
    PcbTraceT,
    PcbViaT,
    PcbArcT,
    PcbMarkerT,
    PcbDimensionT,
    PcbBarcodeT,
    PcbDimAlignedT,
    PcbDimLeaderT,
    PcbDimCenterT,
    PcbDimRadialT,
    PcbDimOrthogonalT,
    PcbTargetT,
    PcbZoneT,
    PcbItemListT,
    PcbNetinfoT,
    PcbGroupT,
    PcbBoardOutlineT,
    PcbPointT,
    // KiCad declares these after the schematic, GerbView and project types, so they sort after
    // every type above.
    PcbConstraintT,
    PcbGridItemT,
    PcbDrillChartT,
    PcbDrillMapT,
    Pcb3dBodyT,
    PcbStackupTableT,
}
