// Ported from KiCad: pcbnew/teardrop/teardrop_parameters.h (TEARDROP_PARAMETERS) @ 2608f6001b
// Deliberate differences: plain data with the constructor's defaults; the teardrop zone generator is not part of the board model.
// SPDX-License-Identifier: GPL-3.0-or-later

/// `TEARDROP_PARAMETERS`: how a via or pad gets teardrops. A pad holds the same values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TeardropParameters {
    /// `m_TdMaxLen`: the longest a teardrop may be, in internal units; zero or less turns the
    /// limit off.
    pub td_max_len: i32,
    /// `m_TdMaxWidth`: the tallest a teardrop may be; zero or less turns the limit off.
    pub td_max_width: i32,
    /// `m_BestLengthRatio`: length as a ratio of the via or pad size.
    pub best_length_ratio: f64,
    /// `m_BestWidthRatio`: height as a ratio of the via or pad size.
    pub best_width_ratio: f64,
    /// `m_WidthtoSizeFilterRatio`.
    pub width_to_size_filter_ratio: f64,
    /// `m_CurvedEdges`.
    pub curved_edges: bool,
    /// `m_Enabled`.
    pub enabled: bool,
    /// `m_AllowUseTwoTracks`.
    pub allow_use_two_tracks: bool,
    /// `m_TdOnPadsInZones`.
    pub td_on_pads_in_zones: bool,
}

impl Default for TeardropParameters {
    /// `TEARDROP_PARAMETERS::TEARDROP_PARAMETERS`.
    fn default() -> Self {
        TeardropParameters {
            td_max_len: lf_geom::mm_to_iu(1.0),
            td_max_width: lf_geom::mm_to_iu(2.0),
            best_length_ratio: 0.5,
            best_width_ratio: 1.0,
            width_to_size_filter_ratio: 0.9,
            curved_edges: false,
            enabled: false,
            allow_use_two_tracks: true,
            td_on_pads_in_zones: false,
        }
    }
}
