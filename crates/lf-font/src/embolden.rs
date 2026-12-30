// Ported from KiCad: none (FreeType 2.14.3: src/base/ftoutln.c (FT_Outline_Embolden, FT_Outline_EmboldenXY), used under the GPL-2.0-or-later option of FreeType's dual licence)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `FT_Outline_Embolden`, which KiCad calls with a strength of `1 << 6` for fake bold.

use crate::ftcalc::{mul_div, mul_fix, vector_norm_len};
use crate::outline::{Orientation, Outline};

/// `FT_Outline_Embolden( outline, strength )`. Returns `false` where FreeType returns
/// `Invalid_Argument`: an outline with contours but no orientation.
pub(crate) fn outline_embolden(outline: &mut Outline, strength: i64) -> bool {
    outline_embolden_xy(outline, strength, strength)
}

/// `FT_Outline_EmboldenXY`.
pub(crate) fn outline_embolden_xy(outline: &mut Outline, xstrength: i64, ystrength: i64) -> bool {
    let xstrength = xstrength / 2;
    let ystrength = ystrength / 2;
    if xstrength == 0 && ystrength == 0 {
        return true;
    }

    let orientation = outline.orientation();
    if orientation == Orientation::None {
        return outline.contour_ends.is_empty();
    }

    let ends = outline.contour_ends.clone();
    let points = &mut outline.points;
    let mut first;
    let mut last: isize = -1;
    for &end in &ends {
        first = last + 1;
        last = end as isize;

        let mut in_ = (0i64, 0i64);
        let mut out;
        let mut anchor = (0i64, 0i64);
        let mut l_in: i64 = 0;
        let mut l_out: i64;
        let mut l_anchor: i64 = 0;

        let next = |j: isize| if j < last { j + 1 } else { first };

        // Counter j cycles though the points; counter i advances only when points are
        // moved; anchor k marks the first moved point.
        let mut i = last;
        let mut j = first;
        let mut k: isize = -1;
        while j != i && i != k {
            if j != k {
                let (pj, pi) = (points[j as usize], points[i as usize]);
                out = (i64::from(pj.0 - pi.0), i64::from(pj.1 - pi.1));
                l_out = i64::from(vector_norm_len(&mut out));
                if l_out == 0 {
                    j = next(j);
                    continue;
                }
            } else {
                out = anchor;
                l_out = l_anchor;
            }

            if l_in != 0 {
                if k < 0 {
                    k = i;
                    anchor = in_;
                    l_anchor = l_in;
                }

                let mut d = mul_fix(in_.0, out.0) + mul_fix(in_.1, out.1);
                let mut shift;

                // Shift only if turn is less than ~160 degrees.
                if d > -0xF000 {
                    d += 0x10000;

                    // Shift components along lateral bisector in proper orientation.
                    shift = (in_.1 + out.1, in_.0 + out.0);
                    if orientation == Orientation::TrueType {
                        shift.0 = -shift.0;
                    } else {
                        shift.1 = -shift.1;
                    }

                    // Restrict shift magnitude to better handle collapsing segments.
                    let mut q = mul_fix(out.0, in_.1) - mul_fix(out.1, in_.0);
                    if orientation == Orientation::TrueType {
                        q = -q;
                    }

                    let l = l_in.min(l_out);

                    // Non-strict inequalities avoid divide-by-zero when q == l == 0.
                    if mul_fix(xstrength, q) <= mul_fix(l, d) {
                        shift.0 = mul_div(shift.0, xstrength, d);
                    } else {
                        shift.0 = mul_div(shift.0, l, q);
                    }

                    if mul_fix(ystrength, q) <= mul_fix(l, d) {
                        shift.1 = mul_div(shift.1, ystrength, d);
                    } else {
                        shift.1 = mul_div(shift.1, l, q);
                    }
                } else {
                    shift = (0, 0);
                }

                while i != j {
                    let p = &mut points[i as usize];
                    p.0 = (i64::from(p.0) + xstrength + shift.0) as i32;
                    p.1 = (i64::from(p.1) + ystrength + shift.1) as i32;
                    i = next(i);
                }
            } else {
                i = j;
            }

            in_ = out;
            l_in = l_out;
            j = next(j);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::PointTag;

    #[test]
    fn a_clockwise_square_grows_up_and_to_the_right() {
        // A TrueType (clockwise) square, 10 pixels across in 26.6.
        let mut o = Outline {
            points: vec![(0, 0), (0, 640), (640, 640), (640, 0)],
            tags: vec![PointTag::On; 4],
            contour_ends: vec![3],
        };
        assert!(outline_embolden(&mut o, 64));
        assert_eq!(o.points, vec![(0, 0), (0, 704), (704, 704), (704, 0)]);
    }
}
