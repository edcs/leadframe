// Ported from KiCad: thirdparty/nlohmann_json/nlohmann/json.hpp (serializer::dump, dump_escaped, dump_float, dump_integer; detail::to_chars and dtoa_impl; basic_json::update, operator==), common/settings/json_settings.cpp (JSON_SETTINGS_INTERNALS::PointerFromString) @ 717864d
// Deliberate differences: a `serde_json::Value` stands in for `nlohmann::json`. Its objects are sorted maps keyed by `String`, so keys come out in the byte order of nlohmann's `std::map`. It keeps an integer and a float apart as read, as nlohmann does; it can't hold NaN or infinity, which nlohmann writes as `null`. A dotted path that runs into a value that isn't an object stops (reads give nothing, writes do nothing) where nlohmann throws. `update` with `merge_objects` replaces a value that isn't an object where nlohmann throws.
// SPDX-License-Identifier: GPL-3.0-or-later

//! nlohmann's JSON writer, as KiCad's settings files use it (`dump(2)` with a newline), and the
//! few operations on a JSON tree the settings code needs.

use serde_json::{Map, Number, Value};

/// The text KiCad's `JSON_SETTINGS::formatFileContents` writes for `value`: nlohmann's
/// `dump( 2 )` followed by a newline.
pub fn to_kicad_json(value: &Value) -> String {
    let mut out = String::new();
    dump(&mut out, value, 0);
    out.push('\n');
    out
}

/// `serializer::dump` with `pretty_print` and an indent step of 2.
fn dump(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let inner = indent + 2;
            for (n, (key, item)) in map.iter().enumerate() {
                if n > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, inner);
                out.push('"');
                dump_escaped(out, key);
                out.push_str("\": ");
                dump(out, item, inner);
            }
            out.push('\n');
            push_indent(out, indent);
            out.push('}');
        }
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let inner = indent + 2;
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, inner);
                dump(out, item, inner);
            }
            out.push('\n');
            push_indent(out, indent);
            out.push(']');
        }
        Value::String(s) => {
            out.push('"');
            dump_escaped(out, s);
            out.push('"');
        }
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Null => out.push_str("null"),
        Value::Number(n) => dump_number(out, n),
    }
}

fn push_indent(out: &mut String, n: usize) {
    out.extend(std::iter::repeat_n(' ', n));
}

fn dump_number(out: &mut String, n: &Number) {
    if let Some(u) = n.as_u64() {
        out.push_str(&u.to_string());
    } else if let Some(i) = n.as_i64() {
        out.push_str(&i.to_string());
    } else if let Some(f) = n.as_f64() {
        dump_float(out, f);
    }
}

/// `serializer::dump_escaped` with `ensure_ascii` off: quotes, backslashes and control
/// characters escaped, everything else (DEL and non-ASCII included) written as it is.
fn dump_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) <= 0x1f => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

/// `serializer::dump_float`: `null` for what isn't finite, else `to_chars`.
fn dump_float(out: &mut String, x: f64) {
    if !x.is_finite() {
        out.push_str("null");
        return;
    }
    out.push_str(&to_chars(x));
}

/// `detail::to_chars`: the shortest digits Grisu2 finds that read back as `value`, laid out like
/// `printf("%g")` with fixed notation from 1e-4 up to (not including) 1e15, and `.0` added to
/// an integral value.
pub fn to_chars(mut value: f64) -> String {
    let mut out = String::new();
    if value.is_sign_negative() {
        value = -value;
        out.push('-');
    }
    if value == 0.0 {
        out.push_str("0.0");
        return out;
    }
    let mut buf = Vec::with_capacity(17);
    let decimal_exponent = dtoa::grisu2(&mut buf, value);
    out.push_str(&dtoa::format_buffer(&buf, decimal_exponent, -4, 15));
    out
}

/// `dtoa_impl`: Grisu2 (Loitsch, "Printing Floating-Point Numbers Quickly and Accurately with
/// Integers") as nlohmann implements it.
mod dtoa {
    #[derive(Clone, Copy)]
    struct DiyFp {
        f: u64,
        e: i32,
    }

    impl DiyFp {
        fn sub(x: DiyFp, y: DiyFp) -> DiyFp {
            debug_assert!(x.e == y.e && x.f >= y.f);
            DiyFp {
                f: x.f - y.f,
                e: x.e,
            }
        }

        /// The upper 64 bits of the product, rounded (ties up).
        fn mul(x: DiyFp, y: DiyFp) -> DiyFp {
            let u_lo = x.f & 0xFFFF_FFFF;
            let u_hi = x.f >> 32;
            let v_lo = y.f & 0xFFFF_FFFF;
            let v_hi = y.f >> 32;

            let p0 = u_lo * v_lo;
            let p1 = u_lo * v_hi;
            let p2 = u_hi * v_lo;
            let p3 = u_hi * v_hi;

            let p0_hi = p0 >> 32;
            let p1_lo = p1 & 0xFFFF_FFFF;
            let p1_hi = p1 >> 32;
            let p2_lo = p2 & 0xFFFF_FFFF;
            let p2_hi = p2 >> 32;

            let mut q = p0_hi + p1_lo + p2_lo;
            q += 1u64 << (64 - 32 - 1);

            let h = p3 + p2_hi + p1_hi + (q >> 32);
            DiyFp {
                f: h,
                e: x.e + y.e + 64,
            }
        }

        fn normalize(mut x: DiyFp) -> DiyFp {
            debug_assert!(x.f != 0);
            while (x.f >> 63) == 0 {
                x.f <<= 1;
                x.e -= 1;
            }
            x
        }

        fn normalize_to(x: DiyFp, target_exponent: i32) -> DiyFp {
            let delta = x.e - target_exponent;
            debug_assert!(delta >= 0);
            DiyFp {
                f: x.f << delta,
                e: target_exponent,
            }
        }
    }

    struct Boundaries {
        w: DiyFp,
        minus: DiyFp,
        plus: DiyFp,
    }

    /// `compute_boundaries` for a finite, positive double.
    fn compute_boundaries(value: f64) -> Boundaries {
        const PRECISION: i32 = 53;
        const BIAS: i32 = 1024 - 1 + (PRECISION - 1);
        const MIN_EXP: i32 = 1 - BIAS;
        const HIDDEN_BIT: u64 = 1u64 << (PRECISION - 1);

        let bits = value.to_bits();
        let e = bits >> (PRECISION - 1);
        let f = bits & (HIDDEN_BIT - 1);

        let is_denormal = e == 0;
        let v = if is_denormal {
            DiyFp { f, e: MIN_EXP }
        } else {
            DiyFp {
                f: f + HIDDEN_BIT,
                e: e as i32 - BIAS,
            }
        };

        let lower_boundary_is_closer = f == 0 && e > 1;
        let m_plus = DiyFp {
            f: 2 * v.f + 1,
            e: v.e - 1,
        };
        let m_minus = if lower_boundary_is_closer {
            DiyFp {
                f: 4 * v.f - 1,
                e: v.e - 2,
            }
        } else {
            DiyFp {
                f: 2 * v.f - 1,
                e: v.e - 1,
            }
        };

        let w_plus = DiyFp::normalize(m_plus);
        let w_minus = DiyFp::normalize_to(m_minus, w_plus.e);

        Boundaries {
            w: DiyFp::normalize(v),
            minus: w_minus,
            plus: w_plus,
        }
    }

    const ALPHA: i32 = -60;
    const GAMMA: i32 = -32;

    struct CachedPower {
        f: u64,
        e: i32,
        k: i32,
    }

    const fn cp(f: u64, e: i32, k: i32) -> CachedPower {
        CachedPower { f, e, k }
    }

    const CACHED_POWERS: [CachedPower; 79] = [
        cp(0xAB70FE17C79AC6CA, -1060, -300),
        cp(0xFF77B1FCBEBCDC4F, -1034, -292),
        cp(0xBE5691EF416BD60C, -1007, -284),
        cp(0x8DD01FAD907FFC3C, -980, -276),
        cp(0xD3515C2831559A83, -954, -268),
        cp(0x9D71AC8FADA6C9B5, -927, -260),
        cp(0xEA9C227723EE8BCB, -901, -252),
        cp(0xAECC49914078536D, -874, -244),
        cp(0x823C12795DB6CE57, -847, -236),
        cp(0xC21094364DFB5637, -821, -228),
        cp(0x9096EA6F3848984F, -794, -220),
        cp(0xD77485CB25823AC7, -768, -212),
        cp(0xA086CFCD97BF97F4, -741, -204),
        cp(0xEF340A98172AACE5, -715, -196),
        cp(0xB23867FB2A35B28E, -688, -188),
        cp(0x84C8D4DFD2C63F3B, -661, -180),
        cp(0xC5DD44271AD3CDBA, -635, -172),
        cp(0x936B9FCEBB25C996, -608, -164),
        cp(0xDBAC6C247D62A584, -582, -156),
        cp(0xA3AB66580D5FDAF6, -555, -148),
        cp(0xF3E2F893DEC3F126, -529, -140),
        cp(0xB5B5ADA8AAFF80B8, -502, -132),
        cp(0x87625F056C7C4A8B, -475, -124),
        cp(0xC9BCFF6034C13053, -449, -116),
        cp(0x964E858C91BA2655, -422, -108),
        cp(0xDFF9772470297EBD, -396, -100),
        cp(0xA6DFBD9FB8E5B88F, -369, -92),
        cp(0xF8A95FCF88747D94, -343, -84),
        cp(0xB94470938FA89BCF, -316, -76),
        cp(0x8A08F0F8BF0F156B, -289, -68),
        cp(0xCDB02555653131B6, -263, -60),
        cp(0x993FE2C6D07B7FAC, -236, -52),
        cp(0xE45C10C42A2B3B06, -210, -44),
        cp(0xAA242499697392D3, -183, -36),
        cp(0xFD87B5F28300CA0E, -157, -28),
        cp(0xBCE5086492111AEB, -130, -20),
        cp(0x8CBCCC096F5088CC, -103, -12),
        cp(0xD1B71758E219652C, -77, -4),
        cp(0x9C40000000000000, -50, 4),
        cp(0xE8D4A51000000000, -24, 12),
        cp(0xAD78EBC5AC620000, 3, 20),
        cp(0x813F3978F8940984, 30, 28),
        cp(0xC097CE7BC90715B3, 56, 36),
        cp(0x8F7E32CE7BEA5C70, 83, 44),
        cp(0xD5D238A4ABE98068, 109, 52),
        cp(0x9F4F2726179A2245, 136, 60),
        cp(0xED63A231D4C4FB27, 162, 68),
        cp(0xB0DE65388CC8ADA8, 189, 76),
        cp(0x83C7088E1AAB65DB, 216, 84),
        cp(0xC45D1DF942711D9A, 242, 92),
        cp(0x924D692CA61BE758, 269, 100),
        cp(0xDA01EE641A708DEA, 295, 108),
        cp(0xA26DA3999AEF774A, 322, 116),
        cp(0xF209787BB47D6B85, 348, 124),
        cp(0xB454E4A179DD1877, 375, 132),
        cp(0x865B86925B9BC5C2, 402, 140),
        cp(0xC83553C5C8965D3D, 428, 148),
        cp(0x952AB45CFA97A0B3, 455, 156),
        cp(0xDE469FBD99A05FE3, 481, 164),
        cp(0xA59BC234DB398C25, 508, 172),
        cp(0xF6C69A72A3989F5C, 534, 180),
        cp(0xB7DCBF5354E9BECE, 561, 188),
        cp(0x88FCF317F22241E2, 588, 196),
        cp(0xCC20CE9BD35C78A5, 614, 204),
        cp(0x98165AF37B2153DF, 641, 212),
        cp(0xE2A0B5DC971F303A, 667, 220),
        cp(0xA8D9D1535CE3B396, 694, 228),
        cp(0xFB9B7CD9A4A7443C, 720, 236),
        cp(0xBB764C4CA7A44410, 747, 244),
        cp(0x8BAB8EEFB6409C1A, 774, 252),
        cp(0xD01FEF10A657842C, 800, 260),
        cp(0x9B10A4E5E9913129, 827, 268),
        cp(0xE7109BFBA19C0C9D, 853, 276),
        cp(0xAC2820D9623BF429, 880, 284),
        cp(0x80444B5E7AA7CF85, 907, 292),
        cp(0xBF21E44003ACDD2D, 933, 300),
        cp(0x8E679C2F5E44FF8F, 960, 308),
        cp(0xD433179D9C8CB841, 986, 316),
        cp(0x9E19DB92B4E31BA9, 1013, 324),
    ];

    fn get_cached_power_for_binary_exponent(e: i32) -> &'static CachedPower {
        const MIN_DEC_EXP: i32 = -300;
        const DEC_STEP: i32 = 8;
        let f = ALPHA - e - 1;
        let k = (f * 78913) / (1 << 18) + i32::from(f > 0);
        let index = (-MIN_DEC_EXP + k + (DEC_STEP - 1)) / DEC_STEP;
        let cached = &CACHED_POWERS[index as usize];
        debug_assert!(ALPHA <= cached.e + e + 64 && GAMMA >= cached.e + e + 64);
        cached
    }

    fn find_largest_pow10(n: u32) -> (i32, u32) {
        const POWERS: [u32; 10] = [
            1_000_000_000,
            100_000_000,
            10_000_000,
            1_000_000,
            100_000,
            10_000,
            1_000,
            100,
            10,
            1,
        ];
        for (i, &p) in POWERS.iter().enumerate() {
            if n >= p {
                return (10 - i as i32, p);
            }
        }
        (1, 1)
    }

    fn grisu2_round(buf: &mut [u8], dist: u64, delta: u64, mut rest: u64, ten_k: u64) {
        let last = buf.len() - 1;
        while rest < dist
            && delta - rest >= ten_k
            && (rest + ten_k < dist || dist - rest > rest + ten_k - dist)
        {
            debug_assert!(buf[last] != b'0');
            buf[last] -= 1;
            rest += ten_k;
        }
    }

    /// `grisu2_digit_gen`: the digits of V = buffer * 10^decimal_exponent with M- <= V <= M+.
    fn grisu2_digit_gen(
        buffer: &mut Vec<u8>,
        decimal_exponent: &mut i32,
        m_minus: DiyFp,
        w: DiyFp,
        m_plus: DiyFp,
    ) {
        let mut delta = DiyFp::sub(m_plus, m_minus).f;
        let mut dist = DiyFp::sub(m_plus, w).f;

        let one = DiyFp {
            f: 1u64 << -m_plus.e,
            e: m_plus.e,
        };

        let mut p1 = (m_plus.f >> -one.e) as u32;
        let mut p2 = m_plus.f & (one.f - 1);

        let (k, mut pow10) = find_largest_pow10(p1);
        let mut n = k;
        while n > 0 {
            let d = p1 / pow10;
            let r = p1 % pow10;
            buffer.push(b'0' + d as u8);
            p1 = r;
            n -= 1;
            let rest = (u64::from(p1) << -one.e) + p2;
            if rest <= delta {
                *decimal_exponent += n;
                let ten_n = u64::from(pow10) << -one.e;
                grisu2_round(buffer, dist, delta, rest, ten_n);
                return;
            }
            pow10 /= 10;
        }

        let mut m = 0;
        loop {
            p2 *= 10;
            let d = p2 >> -one.e;
            let r = p2 & (one.f - 1);
            buffer.push(b'0' + d as u8);
            p2 = r;
            m += 1;
            delta *= 10;
            dist *= 10;
            if p2 <= delta {
                break;
            }
        }
        *decimal_exponent -= m;
        let ten_m = one.f;
        grisu2_round(buffer, dist, delta, p2, ten_m);
    }

    /// `grisu2`: fills `buf` with the digits of `value` and returns the decimal exponent.
    pub(super) fn grisu2(buf: &mut Vec<u8>, value: f64) -> i32 {
        let w = compute_boundaries(value);
        let cached = get_cached_power_for_binary_exponent(w.plus.e);
        let c_minus_k = DiyFp {
            f: cached.f,
            e: cached.e,
        };
        let w_mid = DiyFp::mul(w.w, c_minus_k);
        let w_minus = DiyFp::mul(w.minus, c_minus_k);
        let w_plus = DiyFp::mul(w.plus, c_minus_k);
        let m_minus = DiyFp {
            f: w_minus.f + 1,
            e: w_minus.e,
        };
        let m_plus = DiyFp {
            f: w_plus.f - 1,
            e: w_plus.e,
        };
        let mut decimal_exponent = -cached.k;
        grisu2_digit_gen(buf, &mut decimal_exponent, m_minus, w_mid, m_plus);
        decimal_exponent
    }

    /// `append_exponent`: a sign and at least two digits.
    fn append_exponent(out: &mut String, e: i32) {
        if e < 0 {
            out.push('-');
        } else {
            out.push('+');
        }
        let k = e.unsigned_abs();
        if k < 10 {
            out.push('0');
        }
        out.push_str(&k.to_string());
    }

    /// `format_buffer`: v = digits * 10^decimal_exponent, in fixed notation when
    /// 10^min_exp <= v < 10^max_exp and in exponent notation otherwise.
    pub(super) fn format_buffer(
        digits: &[u8],
        decimal_exponent: i32,
        min_exp: i32,
        max_exp: i32,
    ) -> String {
        let k = digits.len() as i32;
        let n = k + decimal_exponent;
        let digits = std::str::from_utf8(digits).expect("digits are ASCII");
        let mut out = String::new();

        if k <= n && n <= max_exp {
            // digits[000].0
            out.push_str(digits);
            out.extend(std::iter::repeat_n('0', (n - k) as usize));
            out.push_str(".0");
            return out;
        }
        if 0 < n && n <= max_exp {
            // dig.its
            out.push_str(&digits[..n as usize]);
            out.push('.');
            out.push_str(&digits[n as usize..]);
            return out;
        }
        if min_exp < n && n <= 0 {
            // 0.[000]digits
            out.push_str("0.");
            out.extend(std::iter::repeat_n('0', (-n) as usize));
            out.push_str(digits);
            return out;
        }
        if k == 1 {
            // dE+123
            out.push_str(digits);
        } else {
            // d.igitsE+123
            out.push_str(&digits[..1]);
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        append_exponent(&mut out, n - 1);
        out
    }
}

/// nlohmann's `operator==`: numbers compare by value whatever their kind (an integer equals the
/// float of the same value), everything else as `serde_json` compares it.
pub fn kicad_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => number_eq(x, y),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| kicad_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((k1, v1), (k2, v2))| k1 == k2 && kicad_eq(v1, v2))
        }
        _ => a == b,
    }
}

fn number_eq(x: &Number, y: &Number) -> bool {
    match (x.as_i64(), y.as_i64(), x.as_u64(), y.as_u64()) {
        (Some(a), Some(b), _, _) => a == b,
        (_, _, Some(a), Some(b)) => a == b,
        _ => {
            let (a, b) = (x.as_f64(), y.as_f64());
            // An integer beyond i64 against a negative one, or two floats.
            match (x.is_f64(), y.is_f64()) {
                (false, false) => false,
                _ => a == b,
            }
        }
    }
}

/// `basic_json::update`: each key of `src` is set in `target`, an object (a `null` target
/// becomes one). With `merge_objects`, a key whose value is an object in both is merged the
/// same way rather than replaced.
pub fn update(target: &mut Value, src: &Map<String, Value>, merge_objects: bool) {
    if target.is_null() {
        *target = Value::Object(Map::new());
    }
    let Value::Object(map) = target else {
        return;
    };
    for (key, value) in src {
        if merge_objects
            && let Value::Object(inner) = value
            && let Some(existing) = map.get_mut(key)
            && (existing.is_object() || existing.is_null())
        {
            update(existing, inner, true);
            continue;
        }
        map.insert(key.clone(), value.clone());
    }
}

/// The keys of a dotted settings path (`JSON_SETTINGS_INTERNALS::PointerFromString`).
fn keys(path: &str) -> impl Iterator<Item = &str> {
    path.split('.')
}

/// The value at a dotted path, as `json::at( json_pointer )` finds it.
pub fn get<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut v = root;
    for key in keys(path) {
        v = v.as_object()?.get(key)?;
    }
    Some(v)
}

/// The value at a dotted path, for changing it.
pub fn get_mut<'a>(root: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut v = root;
    for key in keys(path) {
        v = v.as_object_mut()?.get_mut(key)?;
    }
    Some(v)
}

/// `json::contains( json_pointer )`.
pub fn contains(root: &Value, path: &str) -> bool {
    get(root, path).is_some()
}

/// `json::operator[]( json_pointer )`: the value at a dotted path, made (with any missing
/// parents, and turning a `null` on the way into an object) when it isn't there. `None` when a
/// value on the way isn't an object.
pub fn entry<'a>(root: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut v = root;
    for key in keys(path) {
        if v.is_null() {
            *v = Value::Object(Map::new());
        }
        v = v.as_object_mut()?.entry(key).or_insert(Value::Null);
    }
    Some(v)
}

/// Sets the value at a dotted path, making parents as needed.
pub fn set(root: &mut Value, path: &str, value: Value) {
    if let Some(slot) = entry(root, path) {
        *slot = value;
    }
}

/// Erases the value at a dotted path, if it's there.
pub fn erase(root: &mut Value, path: &str) {
    let (parent, last) = match path.rsplit_once('.') {
        Some((parent, last)) => (get_mut(root, parent), last),
        None => (Some(root), path),
    };
    if let Some(Value::Object(map)) = parent {
        map.remove(last);
    }
}

/// `nlohmann::json::get<int>()`: a number or a boolean as an `int` (a float truncated toward
/// zero, saturating as Rust's cast does where C++ leaves it undefined).
pub fn get_int(v: &Value) -> Option<i32> {
    match v {
        Value::Number(n) => Some(if let Some(i) = n.as_i64() {
            i as i32
        } else if let Some(u) = n.as_u64() {
            u as i32
        } else {
            n.as_f64()? as i32
        }),
        Value::Bool(b) => Some(i32::from(*b)),
        _ => None,
    }
}

/// `nlohmann::json::get<double>()`: a number or a boolean as a double.
pub fn get_double(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// `nlohmann::json::get<bool>()`: only a boolean.
pub fn get_bool(v: &Value) -> Option<bool> {
    v.as_bool()
}

/// `nlohmann::json::get<std::string>()`: only a string.
pub fn get_str(v: &Value) -> Option<&str> {
    v.as_str()
}

/// A double as nlohmann stores one (a float, even when integral).
pub fn float(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}
