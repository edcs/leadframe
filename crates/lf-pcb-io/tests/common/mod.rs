// Ported from KiCad: none (shared helpers of the board tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

/// The text with the position of each dimension's text masked: KiCad moves that on every save
/// and load of a dimension it doesn't work out again, so that is the one place a second save
/// may differ.
pub fn without_dimension_text_at(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // The tab depth of the open dimension, and whether its text has started.
    let mut dimension: Option<usize> = None;
    let mut in_text = false;
    for line in text.lines() {
        let depth = line.len() - line.trim_start_matches('\t').len();
        let trimmed = line.trim_start_matches('\t');
        match dimension {
            None if trimmed == "(dimension" => dimension = Some(depth),
            Some(d) if depth == d && trimmed == ")" => {
                dimension = None;
                in_text = false;
            }
            Some(_) if trimmed.starts_with("(gr_text") => in_text = true,
            _ => {}
        }
        if in_text && trimmed.starts_with("(at ") {
            out.push_str(&line[..depth]);
            out.push_str("(at masked)\n");
            in_text = false;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
