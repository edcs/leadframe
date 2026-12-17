// Ported from KiCad: common/eda_units.cpp, libs/kimath/include/math/util.h, libs/kimath/src/math/util.cpp (rescale, RoundedHypotWide, isqrt), common/string_utils.cpp (FormatDouble2Str) @ 2608f6001b
// Deliberate differences: KiROUND is fixed to f64 -> i32 and saturates without logging; the C++ overflow log is dropped. `rescale` works in 128-bit integers on every platform, as the C++ does where the compiler has them, and a zero denominator gives 0 rather than a division fault. `RoundedHypot` always takes the exact wide path; both of KiCad's paths give the same nearest integer. fmt's {:.10g} is reimplemented because Rust has no %g. Only the DISTANCE data type is ported (1 mm = 1e6 IU).
// SPDX-License-Identifier: GPL-3.0-or-later

//! Internal units, `KiROUND` and KiCad's number formatting for board files.

/// Internal units per millimetre (`PCB_IU_PER_MM` in KiCad's default build).
pub const IU_PER_MM: f64 = 1e6;

/// Port of `KiROUND<double, int>`: round half away from zero, saturating at the `i32` range,
/// with NaN mapping to 0.
pub fn ki_round(v: f64) -> i32 {
    if v.is_nan() {
        return 0;
    }
    if v >= f64::from(i32::MAX) + 0.5 {
        return i32::MAX;
    }
    if v - f64::from(i32::MIN) <= -0.5 {
        return i32::MIN;
    }
    // f64::round is half away from zero, like llround.
    v.round() as i32
}

/// Millimetres to internal units, rounded as `KiROUND( mm * 1e6 )`.
pub fn mm_to_iu(mm: f64) -> i32 {
    ki_round(mm * IU_PER_MM)
}

/// Internal units to millimetres.
pub fn iu_to_mm(iu: i32) -> f64 {
    f64::from(iu) / IU_PER_MM
}

/// Equivalent of `fmt::format( "{:.{p}g}", v )` for `p` significant digits.
pub fn format_g(v: f64, precision: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() { "-nan" } else { "nan" }.to_string();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    let p = precision.max(1);
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let a = v.abs();
    if a == 0.0 {
        return format!("{sign}0");
    }
    // Scientific rendering at p significant digits gives the exponent after rounding.
    let sci = format!("{:.*e}", p - 1, a);
    let (mantissa, exp) = sci.split_once('e').expect("exponent present");
    let exp: i32 = exp.parse().expect("integer exponent");
    if exp < -4 || exp >= p as i32 {
        let m = trim_zeros(mantissa);
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{m}e{esign}{:02}", exp.abs())
    } else {
        let decimals = (p as i32 - 1 - exp).max(0) as usize;
        let fixed = format!("{a:.decimals$}");
        format!("{sign}{}", trim_zeros(&fixed))
    }
}

/// Strip trailing zeros after a decimal point, and the point itself if nothing is left.
fn trim_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

/// Port of `EDA_UNIT_UTILS::FormatInternalUnits( pcbIUScale, aValue )`, which is what the
/// board writer's `formatInternalUnits` calls for every length.
pub fn format_iu(iu: i32) -> String {
    let eng_units = f64::from(iu) / IU_PER_MM;

    if eng_units != 0.0 && eng_units.abs() <= 0.0001 {
        let buf = format!("{eng_units:.10}");
        let buf = buf.trim_end_matches('0');
        // If the value was really small we may have stripped every zero after the point.
        buf.strip_suffix('.').unwrap_or(buf).to_string()
    } else {
        format_g(eng_units, 10)
    }
}

/// Port of `FormatDouble2Str` (common/string_utils.cpp), which the board writer uses for plain
/// doubles such as ratios and paper sizes: `{:.10g}`, except that a value of magnitude 0.0001
/// or less is written in fixed notation with 16 decimals and its trailing zeros stripped.
pub fn format_double(v: f64) -> String {
    if v != 0.0 && v.abs() <= 0.0001 {
        let buf = format!("{v:.16}");
        let buf = buf.trim_end_matches('0');
        buf.strip_suffix('.').unwrap_or(buf).to_string()
    } else {
        format_g(v, 10)
    }
}

/// `rescale( int64_t, int64_t, int64_t )`: `numerator * value / denominator`, rounded half
/// away from zero, worked in 128 bits.
pub fn rescale(numerator: i64, value: i64, denominator: i64) -> i64 {
    if denominator == 0 {
        return 0;
    }
    let n = i128::from(numerator) * i128::from(value);
    let d = i128::from(denominator);
    let r = if (n < 0) ^ (d < 0) {
        (n - d / 2) / d
    } else {
        (n + d / 2) / d
    };
    r as i64
}

/// `rescale( int, int, int )`: as [`rescale`], narrowed back to `int`.
pub fn rescale_int(numerator: i32, value: i32, denominator: i32) -> i32 {
    rescale(
        i64::from(numerator),
        i64::from(value),
        i64::from(denominator),
    ) as i32
}

/// `RoundedHypot`: the nearest integer to `sqrt( x^2 + y^2 )`, computed exactly.
pub fn rounded_hypot(x: i64, y: i64) -> u64 {
    let (ax, ay) = (u128::from(x.unsigned_abs()), u128::from(y.unsigned_abs()));
    let n = ax * ax + ay * ay;
    let mut f: u64 = 0;
    for bit in (0..64).rev() {
        let candidate = f | (1u64 << bit);
        if u128::from(candidate) * u128::from(candidate) <= n {
            f = candidate;
        }
    }
    // n - f^2 > f is the same as n >= (f + 1/2)^2 for an integer n.
    f + u64::from(n - u128::from(f) * u128::from(f) > u128::from(f))
}

/// Port of `EDA_UNIT_UTILS::FormatAngle`, which formats degrees with `{:.10g}`.
pub fn format_angle(deg: f64) -> String {
    format_g(deg, 10)
}

/// `isqrt`: the exact floor of the square root of a non-negative value, with the answer held
/// at the root of `i64::MAX`, as KiCad's is.
pub(crate) fn isqrt(v: i64) -> i64 {
    const SQRT_MAX: i64 = 3_037_000_499;
    if v < 0 {
        return SQRT_MAX;
    }
    let mut r = ((v as f64).sqrt() as i64).min(SQRT_MAX);
    while r < SQRT_MAX && r * r < v {
        r += 1;
    }
    while r > SQRT_MAX || r * r > v {
        r -= 1;
    }
    r
}

#[cfg(test)]
mod isqrt_tests {
    use super::isqrt;

    #[test]
    fn the_root_of_the_largest_value_is_bounded() {
        assert_eq!(isqrt(i64::MAX), 3_037_000_499);
        assert_eq!(isqrt(i64::MAX - 1), 3_037_000_499);
        assert_eq!(isqrt(3_037_000_499 * 3_037_000_499), 3_037_000_499);
        assert_eq!(isqrt(3_037_000_499 * 3_037_000_499 - 1), 3_037_000_498);
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(1), 1);
        assert_eq!(isqrt(15), 3);
        assert_eq!(isqrt(16), 4);
        assert_eq!(isqrt(-1), 3_037_000_499);
    }
}
