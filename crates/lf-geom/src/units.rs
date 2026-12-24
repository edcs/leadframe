// Ported from KiCad: common/eda_units.cpp, libs/kimath/include/math/util.h, libs/kimath/src/math/util.cpp (rescale, RoundedHypotWide, isqrt), common/string_utils.cpp (FormatDouble2Str) @ 717864d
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
    // A whole number of no more than `p` digits is written as those digits, as the fixed
    // rendering below gives it once its zeros are trimmed.
    if a.fract() == 0.0 && a < 1e15 {
        let digits = (a as u64).to_string();
        if digits.len() <= p {
            return format!("{sign}{digits}");
        }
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
///
/// A length in whole nanometres has at most ten significant digits in millimetres, which
/// `{:.10g}` (or, at 100 nm or less, `{:.10f}`) writes exactly, so the digits are worked out
/// from the integer: the same text without formatting a float.
pub fn format_iu(iu: i32) -> String {
    let a = iu.unsigned_abs();
    let (whole, part) = (a / 1_000_000, a % 1_000_000);
    let mut text = String::with_capacity(16);
    if iu < 0 {
        text.push('-');
    }
    text.push_str(&whole.to_string());
    if part != 0 {
        let digits = format!("{part:06}");
        text.push('.');
        text.push_str(digits.trim_end_matches('0'));
    }
    text
}

/// [`format_g`] without its shortcut for whole numbers.
#[cfg(test)]
fn format_g_from_float(v: f64, precision: usize) -> String {
    if v.is_nan() || v.is_infinite() || v == 0.0 {
        return format_g(v, precision);
    }
    let p = precision.max(1);
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let a = v.abs();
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

/// [`format_iu`] as KiCad works it, from the float.
#[cfg(test)]
fn format_iu_from_float(iu: i32) -> String {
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
/// or less is written in fixed notation with 16 decimals and its trailing zeros stripped, and
/// one at the very top of the range in its shortest form (`{}`), since ten significant digits
/// would round it past `f64::MAX` and the reader rejects that.
pub fn format_double(v: f64) -> String {
    if v.abs() >= 1.7976931345e308 {
        return format_shortest_exp(v);
    }
    if v != 0.0 && v.abs() <= 0.0001 {
        let buf = format!("{v:.16}");
        let buf = buf.trim_end_matches('0');
        buf.strip_suffix('.').unwrap_or(buf).to_string()
    } else {
        format_g(v, 10)
    }
}

/// fmt's `{}` for a double this large: the shortest digits that read back, in scientific
/// notation with a signed exponent of at least two digits.
fn format_shortest_exp(v: f64) -> String {
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    let s = format!("{v:e}");
    match s.split_once('e') {
        Some((mantissa, exp)) => {
            let (sign, digits) = match exp.strip_prefix('-') {
                Some(d) => ('-', d),
                None => ('+', exp),
            };
            format!("{mantissa}e{sign}{digits:0>2}")
        }
        None => s,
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

#[cfg(test)]
mod format_iu_tests {
    use super::{format_g, format_g_from_float, format_iu, format_iu_from_float};

    /// Whole numbers, and others, of every size write as they do through the float, at
    /// every precision.
    #[test]
    fn whole_numbers_write_as_from_the_float() {
        let mut values = vec![
            1.0, 9.0, 10.0, 90.0, 180.0, 359.0, 1e9, 1e10, 1e14, 1e15, 1e16,
        ];
        for e in 0..17 {
            let p = 10_f64.powi(e);
            for d in [-1.0, 0.0, 1.0, 0.5, 2.0] {
                values.push(p + d);
            }
        }
        values.extend((0..2000).map(f64::from));
        values.extend([
            0.1,
            45.5,
            1e-5,
            123456789.25,
            4294967296.0,
            9007199254740993.0,
        ]);
        for v in values {
            for p in 1..=17 {
                for v in [v, -v] {
                    assert_eq!(format_g(v, p), format_g_from_float(v, p), "{v} at {p}");
                }
            }
        }
    }

    /// Every length near zero, near each power of ten and at the ends of the range, and a
    /// spread of others, writes as KiCad writes it from the float.
    #[test]
    fn lengths_write_as_from_the_float() {
        let mut values: Vec<i32> = (-200_000..=200_000).collect();
        for e in 0..10 {
            let p = 10_i64.pow(e);
            for d in -3..=3 {
                for v in [p + d, -p + d, 3 * p + d, 7 * p - d] {
                    if let Ok(v) = i32::try_from(v) {
                        values.push(v);
                    }
                }
            }
        }
        values.extend([i32::MIN, i32::MIN + 1, i32::MAX, i32::MAX - 1]);
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        for _ in 0..2_000_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            values.push(seed as i32);
        }
        for v in values {
            assert_eq!(format_iu(v), format_iu_from_float(v), "{v}");
        }
    }
}

#[cfg(test)]
mod format_double_tests {
    use super::format_double;

    /// Ten significant digits would round these past `f64::MAX`, so they keep every digit.
    #[test]
    fn the_top_of_the_range_writes_in_full() {
        assert_eq!(format_double(f64::MAX), "1.7976931348623157e+308");
        assert_eq!(format_double(-f64::MAX), "-1.7976931348623157e+308");
        assert_eq!(format_double(1.7976931345e308), "1.7976931345e+308");
        assert_eq!(format_double(1.7976931344e308), "1.797693134e+308");
        assert_eq!(format_double(0.5), "0.5");
    }
}
