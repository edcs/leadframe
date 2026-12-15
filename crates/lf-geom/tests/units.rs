// Ported from KiCad: none @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::{
    EdaAngle, ShapeLineChain, ShapePolySet, Vector2I, format_angle, format_iu, iu_to_mm, ki_round,
    mm_to_iu,
};
use std::path::PathBuf;

#[test]
fn format_iu_matches_kicad() {
    assert_eq!(format_iu(0), "0");
    assert_eq!(format_iu(1_500_000), "1.5");
    assert_eq!(format_iu(-250), "-0.00025");
    assert_eq!(format_iu(123_456_789), "123.456789");
}

#[test]
fn format_iu_small_values_use_fixed_notation() {
    // |mm| <= 0.0001 takes the "{:.10f}" branch, trailing zeros trimmed.
    assert_eq!(format_iu(1), "0.000001");
    assert_eq!(format_iu(-1), "-0.000001");
    assert_eq!(format_iu(100), "0.0001");
    assert_eq!(format_iu(-50), "-0.00005");
    assert_eq!(format_iu(101), "0.000101");
}

#[test]
fn format_iu_extremes() {
    assert_eq!(format_iu(i32::MAX), "2147.483647");
    assert_eq!(format_iu(i32::MIN), "-2147.483648");
    assert_eq!(format_iu(1_000_000), "1");
    assert_eq!(format_iu(10_000_000), "10");
}

#[test]
fn format_angle_matches_g10() {
    assert_eq!(format_angle(0.0), "0");
    assert_eq!(format_angle(-0.0), "-0");
    assert_eq!(format_angle(90.0), "90");
    assert_eq!(format_angle(71.8), "71.8");
    assert_eq!(format_angle(-45.5), "-45.5");
    assert_eq!(format_angle(1.0 / 3.0), "0.3333333333");
    assert_eq!(format_angle(0.00001), "1e-05");
    assert_eq!(format_angle(123_456_789_012.0), "1.23456789e+11");
    assert_eq!(format_angle(1234567890.0), "1234567890");
}

#[test]
fn ki_round_half_away_from_zero() {
    assert_eq!(ki_round(2.5), 3);
    assert_eq!(ki_round(-2.5), -3);
    assert_eq!(ki_round(2.4), 2);
    assert_eq!(ki_round(-2.4), -2);
    assert_eq!(ki_round(1e12), i32::MAX);
    assert_eq!(ki_round(-1e12), i32::MIN);
    assert_eq!(ki_round(f64::NAN), 0);
}

#[test]
fn mm_iu_conversion() {
    assert_eq!(mm_to_iu(1.5), 1_500_000);
    assert_eq!(mm_to_iu(-0.000001), -1);
    assert_eq!(iu_to_mm(2_500_000), 2.5);
}

#[test]
fn rotate_point_90() {
    let p = Vector2I::new(1_000_000, 0);
    assert_eq!(p.rotate(EdaAngle(90.0)), Vector2I::new(0, -1_000_000));
    assert_eq!(p.rotate(EdaAngle(180.0)), Vector2I::new(-1_000_000, 0));
    assert_eq!(p.rotate(EdaAngle(270.0)), Vector2I::new(0, 1_000_000));
    assert_eq!(p.rotate(EdaAngle(-90.0)), Vector2I::new(0, 1_000_000));
    assert_eq!(p.rotate(EdaAngle(45.0)), Vector2I::new(707_107, -707_107));
}

#[test]
fn angle_normalisation() {
    assert_eq!(EdaAngle(-90.0).normalize().0, 270.0);
    assert_eq!(EdaAngle(360.0).normalize().0, 0.0);
    assert_eq!(EdaAngle(450.0).normalize().0, 90.0);
    assert_eq!(EdaAngle(270.0).normalize180().0, -90.0);
    assert_eq!(EdaAngle(-180.0).normalize180().0, 180.0);
    assert_eq!(EdaAngle(180.0).normalize180().0, 180.0);
    assert_eq!(EdaAngle(1e9 + 30.0).normalize().0, 30.0 + (1e9 % 360.0));
    assert_eq!(EdaAngle(f64::NAN).normalize().0, 0.0);
}

#[test]
fn poly_set_holds_outlines_and_holes() {
    let sq = |s| {
        ShapeLineChain::from_points(
            vec![
                Vector2I::new(0, 0),
                Vector2I::new(s, 0),
                Vector2I::new(s, s),
                Vector2I::new(0, s),
            ],
            true,
        )
    };
    let mut set = ShapePolySet::new();
    let o = set.add_outline(sq(10));
    set.add_hole(sq(2), o);
    assert_eq!(set.outline_count(), 1);
    assert_eq!(set.hole_count(0), 1);
    assert_eq!(set.outline(0).point_count(), 4);
    assert!(set.hole(0, 0).is_closed());
}

fn tokens(text: &str, key: &str) -> Vec<Vec<String>> {
    let pat = format!("({key} ");
    text.match_indices(&pat)
        .filter_map(|(i, _)| {
            let rest = &text[i + pat.len()..];
            let body = &rest[..rest.find(')')?];
            Some(body.split_whitespace().map(str::to_string).collect())
        })
        .collect()
}

fn is_number(t: &str) -> bool {
    t.parse::<f64>().is_ok()
}

/// Lengths and angles that KiCad itself saved must survive text -> IU -> text.
#[test]
fn round_trips_numbers_from_kicad_saved_boards() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let mut lengths = 0;
    let mut angles = 0;
    for name in ["teardrop_close_via.kicad_pcb"] {
        let text = std::fs::read_to_string(dir.join(name)).expect("board present");
        for key in [
            "at", "start", "end", "size", "width", "drill", "xy", "mid", "center",
        ] {
            for args in tokens(&text, key) {
                for (i, t) in args.iter().enumerate() {
                    if !is_number(t) {
                        continue;
                    }
                    let is_angle = key == "at" && i == 2;
                    if is_angle {
                        assert_eq!(format_angle(t.parse().unwrap()), *t, "angle in ({key})");
                        angles += 1;
                    } else {
                        let iu = mm_to_iu(t.parse().unwrap());
                        assert_eq!(format_iu(iu), *t, "length in ({key})");
                        lengths += 1;
                    }
                }
            }
        }
    }
    assert!(lengths > 20, "only {lengths} lengths checked");
    assert!(angles >= 1, "only {angles} angles checked");
}

#[test]
fn round_trips_many_boards() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let mut checked = 0;
    let mut angles = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("kicad_pcb") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        // Current format only; older files carry hand-written or differently rounded numbers.
        let version = text
            .split("(version ")
            .nth(1)
            .and_then(|r| r.split(')').next())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if version < 20260206 {
            continue;
        }
        for args in tokens(&text, "at") {
            if let [_, _, a] = args.as_slice() {
                if is_number(a) {
                    assert_eq!(format_angle(a.parse().unwrap()), *a, "{}", path.display());
                    angles += 1;
                }
            }
        }
        for args in tokens(&text, "width") {
            for t in args.iter().filter(|t| is_number(t)) {
                assert_eq!(
                    format_iu(mm_to_iu(t.parse().unwrap())),
                    *t,
                    "{}",
                    path.display()
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 50, "only {checked} widths checked");
    assert!(angles > 50, "only {angles} angles checked");
}
