// Ported from KiCad: thirdparty/nlohmann_json/nlohmann/json.hpp (serializer::dump, dump_escaped, dump_float; detail::to_chars) @ 717864d
// Deliberate differences: the expected strings were printed by the vendored nlohmann with `dump(2)` from a short C++ program built outside the repository; NaN isn't covered, as `serde_json::Value` can't hold it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The writer prints what nlohmann's `dump(2)` prints, followed by a newline.

use lf_project::to_kicad_json;
use serde_json::Value;

/// `text` parsed and written again.
fn rewrite(text: &str) -> String {
    let value: Value = serde_json::from_str(text).unwrap();
    to_kicad_json(&value)
}

fn float(x: f64) -> String {
    to_kicad_json(&Value::from(x))
}

#[test]
fn floats_print_as_nlohmann_prints_them() {
    assert_eq!(float(0.0), "0.0\n");
    assert_eq!(float(1.0), "1.0\n");
    assert_eq!(float(0.005), "0.005\n");
    assert_eq!(float(0.1), "0.1\n");
    assert_eq!(float(1e-07), "1e-07\n");
    assert_eq!(float(1.5e-05), "1.5e-05\n");
    assert_eq!(float(0.0001), "0.0001\n");
    assert_eq!(float(0.00012345), "0.00012345\n");
    assert_eq!(float(1e20), "1e+20\n");
    assert_eq!(float(1e15), "1e+15\n");
    assert_eq!(float(1e16), "1e+16\n");
    assert_eq!(float(123456789012345678.0), "1.2345678901234568e+17\n");
    assert_eq!(float(1.7976931348623157e308), "1.7976931348623157e+308\n");
    assert_eq!(float(5e-324), "5e-324\n");
    assert_eq!(float(-0.0), "-0.0\n");
    assert_eq!(float(-2.5), "-2.5\n");
    assert_eq!(float(1.0 / 3.0), "0.3333333333333333\n");
    assert_eq!(float(1e9), "1000000000.0\n");
    // A length in millimetres as KiCad stores it: nanometres over the inverse of a nanometre.
    assert_eq!(float(200000.0 / (1.0 / (1.0 / 1e6))), "0.2\n");
}

#[test]
fn integers_keep_their_digits() {
    assert_eq!(
        to_kicad_json(&Value::from(i64::MIN)),
        "-9223372036854775808\n"
    );
    assert_eq!(
        to_kicad_json(&Value::from(i64::MAX)),
        "9223372036854775807\n"
    );
    assert_eq!(
        to_kicad_json(&Value::from(u64::MAX)),
        "18446744073709551615\n"
    );
    assert_eq!(to_kicad_json(&Value::from(-42)), "-42\n");
}

#[test]
fn integers_and_floats_stay_as_read() {
    assert_eq!(
        rewrite(
            "[1, 1.0, 1e2, 1E-2, -0.0, 18446744073709551615, 18446744073709551616, \
             -9223372036854775808, 0.30000000000000004, 2.2250738585072014e-308]"
        ),
        "[\n  1,\n  1.0,\n  100.0,\n  0.01,\n  -0.0,\n  18446744073709551615,\n  \
         1.8446744073709552e+19,\n  -9223372036854775808,\n  0.30000000000000004,\n  \
         2.2250738585072014e-308\n]\n"
    );
}

#[test]
fn strings_escape_as_nlohmann_escapes_them() {
    let s = "q\"b\\s/ \u{8}\u{c}\n\r\t \u{1}\u{1f}\u{7f} end";
    assert_eq!(
        to_kicad_json(&Value::from(s)),
        "\"q\\\"b\\\\s/ \\b\\f\\n\\r\\t \\u0001\\u001f\u{7f} end\"\n"
    );
}

#[test]
fn non_ascii_stays_utf8() {
    assert_eq!(to_kicad_json(&Value::from("é€😀")), "\"é€😀\"\n");
}

/// nlohmann's `std::map` orders keys by their bytes, so a key starting with a non-ASCII
/// character (UTF-8 lead byte 0xC3 for `é`) comes after every ASCII key.
#[test]
fn non_ascii_keys_sort_by_their_bytes() {
    assert_eq!(
        rewrite(r#"{"é":1,"z":2}"#),
        "{\n  \"z\": 2,\n  \"é\": 1\n}\n"
    );
}

#[test]
fn empty_containers_stay_on_one_line() {
    assert_eq!(rewrite("{}"), "{}\n");
    assert_eq!(rewrite("[]"), "[]\n");
}

#[test]
fn objects_are_sorted_and_indented_by_two() {
    assert_eq!(
        rewrite(r#"{"b":[1,2.0,{"x":null,"a":true}],"a":{"z":[],"y":{}},"A":"s","_":false}"#),
        r#"{
  "A": "s",
  "_": false,
  "a": {
    "y": {},
    "z": []
  },
  "b": [
    1,
    2.0,
    {
      "a": true,
      "x": null
    }
  ]
}
"#
    );
}
