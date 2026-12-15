// Ported from KiCad: common/string_utils.cpp (ValueStringCompare, SplitString, convertSeparators, ApplyModifier, UnescapeString), common/libeval/numeric_evaluator.cpp (IsOldSchoolDecimalSeparator) @ 2608f6001b
// Deliberate differences: wxString::CmpNoCase compares per character after lower-casing each one; this lower-cases each char with `char::to_lowercase` and compares the first resulting char. `wxString::ToCDouble` is a full-string parse that leaves the value at 0 on failure. The decimal point of a value with no separator hint comes from the C locale ('.'), where KiCad asks the process locale.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The natural ordering KiCad uses for names that hold numbers and units ("R10" after "R2",
//! "4K7" next to "4.7k").

use std::cmp::Ordering;

/// `UnescapeString`: resolves `{slash}`-style escapes.
fn unescape_string(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    if chars.len() <= 2 {
        return source.to_string();
    }
    let mut out = String::new();
    let mut prev;
    let mut ch = '\0';
    let mut i = 0;
    while i < chars.len() {
        prev = ch;
        ch = chars[i];
        if ch == '{' {
            let mut token = String::new();
            let mut depth = 1;
            let mut terminated = false;
            i += 1;
            while i < chars.len() {
                ch = chars[i];
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                }
                if depth <= 0 {
                    terminated = true;
                    break;
                }
                token.push(ch);
                i += 1;
            }
            if !terminated {
                out.push('{');
                out.push_str(&unescape_string(&token));
            } else if matches!(prev, '$' | '~' | '^' | '_') {
                out.push('{');
                out.push_str(&unescape_string(&token));
                out.push('}');
            } else {
                match token.as_str() {
                    "dblquote" => out.push('"'),
                    "quote" => out.push('\''),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "backslash" => out.push('\\'),
                    "slash" => out.push('/'),
                    "bar" => out.push('|'),
                    "comma" => out.push(','),
                    "colon" => out.push(':'),
                    "space" => out.push(' '),
                    "dollar" => out.push('$'),
                    "tab" => out.push('\t'),
                    "return" => out.push('\n'),
                    "brace" => out.push('{'),
                    _ => {
                        out.push('{');
                        out.push_str(&unescape_string(&token));
                        out.push('}');
                    }
                }
            }
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// `NUMERIC_EVALUATOR::IsOldSchoolDecimalSeparator`: an SI letter used as a decimal point
/// ("4K7"), with its scale.
fn old_school_decimal_separator(c: char) -> Option<f64> {
    Some(match c {
        'p' => 1.0e-12,
        'n' => 1.0e-9,
        'µ' | 'μ' | 'u' => 1.0e-6,
        'm' | 'L' => 1.0e-3,
        'R' | 'F' => 1.0,
        'k' | 'K' => 1.0e3,
        'M' => 1.0e6,
        'G' => 1.0e9,
        'T' => 1.0e12,
        _ => return None,
    })
}

/// `ApplyModifier`: scales `value` by the SI prefix at the start of `text`, when the rest is
/// a unit KiCad knows. False when `text` isn't a modifier and unit.
fn apply_modifier(value: &mut f64, text: &str) -> bool {
    const MODIFIERS: &str = "afpnuµμmLRFkKMGTPE";
    if text.is_empty() {
        return false;
    }
    let stripped = text.trim();
    if stripped == "m" {
        // A single m is meters, not milli-undefineds.
        return true;
    } else if stripped == "mils" {
        *value *= 0.0000254;
        return true;
    } else if stripped == "in" {
        *value *= 0.0254;
        return true;
    }
    let first = text.chars().next().unwrap_or(' ');
    let (modifier, units) = if MODIFIERS.contains(first) {
        (first, text[first.len_utf8()..].trim())
    } else {
        (' ', text.trim())
    };
    let known_unit = |u: &str| units.to_lowercase() == u.to_lowercase();
    if !units.is_empty()
        && !["F", "hz", "Ω", "W", "V", "A", "H", "s", "m"]
            .iter()
            .any(|u| known_unit(u))
    {
        return false;
    }
    let scale = match modifier {
        'a' => 1.0e-18,
        'f' => 1.0e-15,
        'p' => 1.0e-12,
        'n' => 1.0e-9,
        'u' | 'µ' | 'μ' => 1.0e-6,
        'm' | 'L' => 1.0e-3,
        'k' | 'K' => 1.0e3,
        'M' => 1.0e6,
        'G' => 1.0e9,
        'T' => 1.0e12,
        'P' => 1.0e15,
        'E' => 1.0e18,
        _ => 1.0,
    };
    *value *= scale;
    true
}

/// `SplitString`: text before the number, the number, and the text after it.
fn split_string(text: &str) -> (String, String, String) {
    let chars: Vec<char> = text.chars().collect();
    let sub = |from: usize, to: usize| -> String {
        chars[from.min(chars.len())..to.min(chars.len())]
            .iter()
            .collect()
    };
    let mut beginning = String::new();
    let mut digits = String::new();
    let mut ending = String::new();
    if chars.is_empty() {
        return (beginning, digits, ending);
    }
    // Starting at the end of the string, look for the first digit.
    let mut ii = chars.len() as isize - 1;
    while ii >= 0 && !chars[ii as usize].is_ascii_digit() {
        ii -= 1;
    }
    if ii < 0 {
        beginning = text.to_string();
        return (beginning, digits, ending);
    }
    // Since there is at least one digit this is the trailing string.
    ending = sub(ii as usize + 1, chars.len());
    let position = ii as usize + 1;
    let mut infix: Option<char> = None;
    while ii >= 0 {
        let c = chars[ii as usize];
        if c.is_ascii_digit() {
            ii -= 1;
            continue;
        }
        // Allow one infix character (4K7), not at the start unless nothing follows, and only
        // where the combination with the ending is a valid modifier.
        if infix.is_none()
            && (ii > 0 || ending.is_empty())
            && let Some(mut scale) = old_school_decimal_separator(c)
            && apply_modifier(&mut scale, &format!("{c}{ending}"))
        {
            infix = Some(c);
            ii -= 1;
            continue;
        }
        if ".,".contains(c) {
            ii -= 1;
            continue;
        }
        break;
    }
    if ii < 0 {
        digits = sub(0, position);
    } else {
        digits = sub(ii as usize + 1, position);
        beginning = sub(0, ii as usize + 1);
    }
    if let Some(infix) = infix {
        digits = digits.replace(infix, ".");
        ending = format!("{infix}{ending}");
    }
    (beginning, digits, ending)
}

/// `convertSeparators`: puts a number into C-locale form, working out which of `.` and `,` is
/// the decimal point.
fn convert_separators(value: &mut String) {
    *value = value.replace(' ', "");
    let chars: Vec<char> = value.chars().collect();
    let mut ambiguous = '?';
    let mut thousands = '?';
    let mut thousands_found = false;
    let mut decimal = '?';
    let mut decimal_found = false;
    let mut digits = 0;
    for ii in (0..chars.len()).rev() {
        let c = chars[ii];
        if c.is_ascii_digit() {
            digits += 1;
        } else if c == '.' || c == ',' {
            if decimal != '?' || thousands != '?' {
                // We've previously found a non-ambiguous separator.
                if c == decimal {
                    if thousands_found || decimal_found {
                        return; // decimal before thousands, or more than one decimal
                    }
                    decimal_found = true;
                } else if c == thousands {
                    if digits != 3 {
                        return; // thousands not followed by 3 digits
                    }
                    thousands_found = true;
                }
            } else if ambiguous != '?' {
                // We've previously found a separator, but we don't know for sure which.
                if c == ambiguous {
                    // They both must be thousands separators.
                    thousands = ambiguous;
                    thousands_found = true;
                    decimal = if c == '.' { ',' } else { '.' };
                } else {
                    // The first must have been a decimal, and this must be a thousands.
                    decimal = ambiguous;
                    decimal_found = true;
                    thousands = c;
                    thousands_found = true;
                }
            } else if (ii == 1 && chars[0] == '0') || digits != 3 {
                // The first separator is a decimal if preceded only by a '0' or followed by
                // a number of digits other than 3.
                decimal = c;
                decimal_found = true;
                thousands = if c == '.' { ',' } else { '.' };
            } else {
                ambiguous = c;
            }
            digits = 0;
        } else {
            digits = 0;
        }
    }
    // Nothing definitive: the locale decides ('.' in the C locale).
    if decimal == '?' && thousands == '?' {
        decimal = '.';
        thousands = ',';
    }
    let mut out = value.replace(thousands, "");
    out = out.replace(decimal, ".");
    *value = out;
}

/// `wxString::CmpNoCase`.
fn cmp_no_case(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| -> Vec<char> {
        s.chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect()
    };
    fold(a).cmp(&fold(b))
}

/// `wxString::ToCDouble`: the whole string is a number, else 0.
fn to_c_double(s: &str) -> f64 {
    s.trim().parse::<f64>().unwrap_or(0.0)
}

/// `ValueStringCompare`.
pub(crate) fn value_string_compare(first: &str, second: &str) -> Ordering {
    // Compare unescaped text.
    let f_word = unescape_string(first);
    let s_word = unescape_string(second);
    let (f_beg, mut f_mid, f_end) = split_string(&f_word);
    let (s_beg, mut s_mid, s_end) = split_string(&s_word);

    // Compare the beginning section of the strings.
    match cmp_no_case(&f_beg, &s_beg) {
        Ordering::Equal => {}
        other => return other,
    }

    // If the first sections are equal, compare their digits.
    convert_separators(&mut f_mid);
    convert_separators(&mut s_mid);
    let mut first_number = to_c_double(&f_mid);
    let mut second_number = to_c_double(&s_mid);
    let mut ending_is_modifier = false;
    ending_is_modifier |= apply_modifier(&mut first_number, &f_end);
    ending_is_modifier |= apply_modifier(&mut second_number, &s_end);

    if first_number > second_number {
        Ordering::Greater
    } else if first_number < second_number {
        Ordering::Less
    } else if !ending_is_modifier {
        // If the first two sections are equal and the endings aren't modifiers, compare them.
        cmp_no_case(&f_end, &s_end)
    } else {
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_sort_by_value() {
        assert_eq!(value_string_compare("CHAIN_2", "CHAIN_10"), Ordering::Less);
        // "R2" reads as 0.2 ohm (R is a decimal point), as KiCad does.
        assert_eq!(value_string_compare("R2", "R10"), Ordering::Greater);
        assert_eq!(value_string_compare("CHAIN_1", "CHAIN_2"), Ordering::Less);
        assert_eq!(
            value_string_compare("CHAIN_10", "CHAIN_9"),
            Ordering::Greater
        );
        assert_eq!(value_string_compare("abc", "ABC"), Ordering::Equal);
    }

    #[test]
    fn units_scale() {
        assert_eq!(value_string_compare("4K7", "4.7k"), Ordering::Equal);
        assert_eq!(value_string_compare("1k", "999"), Ordering::Greater);
    }

    /// `ValueCompare` in qa/tests/common/test_kicad_string.cpp.
    #[test]
    fn kicad_value_compare_cases() {
        let cases: [(&str, &str, i32); 16] = [
            ("100", "10", 1),
            ("10K", "1K", 1),
            ("10K", "1K5", 1),
            ("10K", "10,000", 0),
            ("1K5", "1.5K", 0),
            ("1K5", "1,5K", 0),
            ("K5", "1K", -1),
            ("1K5", "K55", 1),
            ("1R5", "1.5", 0),
            // Capacitor values using an SI prefix as the decimal separator.
            ("1u5", "1.5u", 0),
            ("1u5F", "1.5uF", 0),
            ("2u2F", "2.2uF", 0),
            ("1n5F", "1.5nF", 0),
            ("12n1F", "12.1nF", 0),
            ("5p6F", "5.6pF", 0),
            ("1µ5", "1u5", 0),
        ];
        for (a, b, want) in cases {
            assert_eq!(value_string_compare(a, b) as i32, want, "{a} AND {b}");
        }
    }

    /// `ValueCompareAlphanumericIdentifiers`: identifiers aren't numbers just because they
    /// hold SI letters.
    #[test]
    fn kicad_value_compare_alphanumeric_identifiers() {
        assert_eq!(value_string_compare("T9G", "1"), Ordering::Greater);
        assert_eq!(value_string_compare("1182T117P", "9999"), Ordering::Greater);
        assert_eq!(value_string_compare("G4W", "F1"), Ordering::Greater);
    }

    #[test]
    fn split_finds_the_number() {
        assert_eq!(
            split_string("R12k"),
            ("R".to_string(), "12".to_string(), "k".to_string())
        );
        assert_eq!(
            split_string("4K7"),
            (String::new(), "4.7".to_string(), "K".to_string())
        );
    }
}
