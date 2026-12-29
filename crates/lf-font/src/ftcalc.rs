// Ported from KiCad: none (FreeType 2.14.3: src/base/ftcalc.c (FT_MulDiv, FT_MulFix, FT_DivFix, FT_Vector_NormLen) and include/freetype/internal/ftcalc.h (FT_MSB), used under the GPL-2.0-or-later option of FreeType's dual licence)
// Deliberate differences: only the 64-bit branch of each function, as FreeType builds it on every target Leadframe supports.
// SPDX-License-Identifier: GPL-3.0-or-later

//! FreeType's fixed-point helpers, with its rounding.

/// `FT_MulDiv`: `a * b / c`, rounded half away from zero.
pub(crate) fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    // FT_MOVE_SIGN flips the sign once for each negative operand; zero counts as positive.
    let negative = (a < 0) ^ (b < 0) ^ (c < 0);
    let (a, b, c) = (a.unsigned_abs(), b.unsigned_abs(), c.unsigned_abs());
    let d = (a * b + (c >> 1)).checked_div(c).unwrap_or(0x7FFF_FFFF);
    if negative { -(d as i64) } else { d as i64 }
}

/// `FT_MulFix`: `a * b / 0x10000`, rounded.
pub(crate) fn mul_fix(a: i64, b: i64) -> i64 {
    let ab = a * b;
    (ab + 0x8000 + (ab >> 63)) >> 16
}

/// `FT_DivFix`: `a * 0x10000 / b`, rounded half away from zero.
pub(crate) fn div_fix(a: i64, b: i64) -> i64 {
    let negative = (a < 0) != (b < 0);
    let (a, b) = (a.unsigned_abs(), b.unsigned_abs());
    let q = ((a << 16) + (b >> 1)).checked_div(b).unwrap_or(0x7FFF_FFFF);
    if negative { -(q as i64) } else { q as i64 }
}

/// `FT_MSB`: the index of the highest set bit. Zero has none, and gives 0.
pub(crate) fn msb(x: u32) -> i32 {
    if x == 0 {
        0
    } else {
        31 - x.leading_zeros() as i32
    }
}

/// `FT_Vector_NormLen`: scales `(x, y)` to a 16.16 unit vector in place and returns the
/// original length.
pub(crate) fn vector_norm_len(v: &mut (i64, i64)) -> u32 {
    let x_ = v.0 as i32;
    let y_ = v.1 as i32;
    let (mut x, sx) = if x_ < 0 {
        (0u32.wrapping_sub(x_ as u32), -1)
    } else {
        (x_ as u32, 1)
    };
    let (mut y, sy) = if y_ < 0 {
        (0u32.wrapping_sub(y_ as u32), -1)
    } else {
        (y_ as u32, 1)
    };

    if x == 0 {
        if y > 0 {
            v.1 = i64::from(sy) * 0x10000;
        }
        return y;
    } else if y == 0 {
        if x > 0 {
            v.0 = i64::from(sx) * 0x10000;
        }
        return x;
    }

    let mut l = if x > y { x + (y >> 1) } else { y + (x >> 1) };

    let mut shift = 31 - msb(l);
    shift -= 15 + i32::from(l >= (0xAAAA_AAAAu32 >> shift));

    if shift > 0 {
        x <<= shift;
        y <<= shift;
        l = if x > y { x + (y >> 1) } else { y + (x >> 1) };
    } else {
        x >>= -shift;
        y >>= -shift;
        l >>= -shift;
    }

    let mut b: i32 = 0x10000 - l as i32;
    let x_ = x as i32;
    let y_ = y as i32;
    let (mut u, mut v_);
    loop {
        u = (x_.wrapping_add(x_.wrapping_mul(b) >> 16)) as u32;
        v_ = (y_.wrapping_add(y_.wrapping_mul(b) >> 16)) as u32;
        let mut z: i32 =
            (u.wrapping_mul(u).wrapping_add(v_.wrapping_mul(v_)) as i32).wrapping_neg() / 0x200;
        z = z.wrapping_mul((0x10000 + b) >> 8) / 0x10000;
        b += z;
        if z <= 0 {
            break;
        }
    }

    v.0 = if sx < 0 { -i64::from(u) } else { i64::from(u) };
    v.1 = if sy < 0 {
        -i64::from(v_)
    } else {
        i64::from(v_)
    };

    let mut l = (0x10000i32
        .wrapping_add(u.wrapping_mul(x).wrapping_add(v_.wrapping_mul(y)) as i32 / 0x10000))
        as u32;
    if shift > 0 {
        l = (l + (1 << (shift - 1))) >> shift;
    } else {
        l <<= -shift;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_matches_freetype() {
        assert_eq!(mul_fix(3, 0x8000), 2);
        assert_eq!(mul_fix(-3, 0x8000), -2);
        assert_eq!(mul_div(5, 1, 2), 3);
        assert_eq!(mul_div(-5, 1, 2), -3);
        assert_eq!(div_fix(22928, 2048), 733_696);
        assert_eq!(msb(1), 0);
        assert_eq!(msb(0x8000_0000), 31);
    }

    #[test]
    fn norm_len_gives_a_unit_vector_and_the_length() {
        let mut v = (300, 400);
        assert_eq!(vector_norm_len(&mut v), 500);
        assert!(
            (v.0 - 39322).abs() <= 1 && (v.1 - 52429).abs() <= 1,
            "{v:?}"
        );
        let mut h = (-7, 0);
        assert_eq!(vector_norm_len(&mut h), 7);
        assert_eq!(h, (-0x10000, 0));
    }
}
