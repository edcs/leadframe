// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compares two sets of text glyphs by the shape they fill, not by their points.
//!
//! KiCad merges each glyph's outlines and fractures its holes before saving it, and Leadframe
//! doesn't, so the same text can be saved as different polygons. What must agree is the
//! region they fill. Each side is rasterised at [`PIXEL_NM`], each polygon filled as its
//! outline less its holes and the polygons joined; then a distance transform measures how far
//! each filled pixel of one side lies from the nearest filled pixel of the other. The result
//! is the larger of the two directions: a Hausdorff distance between the filled regions, to
//! within about one and a half pixels, since each edge lands on the pixel grid. Distances
//! beyond [`DISTANCE_CAP_NM`] are reported as the cap, which keeps the work bounded on long
//! texts.

use lf_geom::{ShapeLineChain, ShapePolySet, Vector2I};

/// How far two glyph sets' shapes may differ: one pixel of the render check
/// (`MM_PER_PX = 0.05` in `xtask/src/render_check.rs`).
pub const TEXT_SHAPE_TOLERANCE_NM: i64 = 50_000;

/// The raster's pixel pitch.
pub const PIXEL_NM: i64 = 5_000;

/// The largest distance measured; anything further is reported as this.
pub const DISTANCE_CAP_NM: i64 = 1_000_000;

/// Pixels per side of a tile's core; each tile is rasterised with a margin of the cap around
/// it.
const TILE_PX: i64 = 1024;

/// How two glyph sets' filled regions differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeDiff {
    /// The furthest any filled point of one side lies from the other side's filled region,
    /// to within about one and a half pixels and at most [`DISTANCE_CAP_NM`].
    pub max_distance_nm: i64,
    /// Whether `max_distance_nm` is within the tolerance asked for.
    pub within: bool,
}

/// Compares the regions `ours` and `kicads` fill (each polygon its outline less its holes, the
/// polygons joined) and says whether they lie within `tolerance_nm` of each other.
pub fn compare(ours: &[ShapePolySet], kicads: &[ShapePolySet], tolerance_nm: i64) -> ShapeDiff {
    let a = Region::new(ours);
    let b = Region::new(kicads);
    let max_distance_nm = match (a.bounds, b.bounds) {
        (None, None) => 0,
        (Some(_), None) | (None, Some(_)) => DISTANCE_CAP_NM,
        (Some(ba), Some(bb)) => {
            let bounds = [
                ba[0].min(bb[0]),
                ba[1].min(bb[1]),
                ba[2].max(bb[2]),
                ba[3].max(bb[3]),
            ];
            max_distance(&a, &b, bounds)
        }
    };
    ShapeDiff {
        max_distance_nm,
        within: max_distance_nm <= tolerance_nm,
    }
}

/// One polygon: its outline and holes as closed point loops, and its box.
struct Poly {
    loops: Vec<Vec<(f64, f64)>>,
    bounds: [i64; 4],
}

/// A side's polygons.
struct Region {
    polys: Vec<Poly>,
    bounds: Option<[i64; 4]>,
}

fn points(chain: &ShapeLineChain) -> Vec<(f64, f64)> {
    chain
        .points
        .iter()
        .map(|p: &Vector2I| (f64::from(p.x), f64::from(p.y)))
        .collect()
}

impl Region {
    fn new(sets: &[ShapePolySet]) -> Region {
        let mut polys = Vec::new();
        let mut bounds: Option<[i64; 4]> = None;
        for poly in sets.iter().flat_map(|s| s.polys.iter()) {
            let loops: Vec<Vec<(f64, f64)>> = poly.iter().map(points).collect();
            let Some(outline) = loops.first().filter(|o| o.len() >= 3) else {
                continue;
            };
            let mut b = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
            for &(x, y) in outline {
                b = [
                    b[0].min(x as i64),
                    b[1].min(y as i64),
                    b[2].max(x as i64),
                    b[3].max(y as i64),
                ];
            }
            bounds = Some(match bounds {
                None => b,
                Some(o) => [
                    o[0].min(b[0]),
                    o[1].min(b[1]),
                    o[2].max(b[2]),
                    o[3].max(b[3]),
                ],
            });
            polys.push(Poly { loops, bounds: b });
        }
        Region { polys, bounds }
    }

    /// The region's pixels in a `w` by `h` window whose first pixel centre is at `origin`: each
    /// polygon filled on its own row buffer, outline less holes, then joined into the result.
    fn raster(&self, origin: (f64, f64), w: usize, h: usize) -> Vec<bool> {
        let px = PIXEL_NM as f64;
        let mut out = vec![false; w * h];
        let x_end = origin.0 + px * w as f64;
        let y_end = origin.1 + px * h as f64;
        let mut crossings: Vec<(f64, i32)> = Vec::new();
        let mut spans: Vec<(f64, f64)> = Vec::new();
        let mut holes: Vec<(f64, f64)> = Vec::new();
        let mut own = vec![false; w];
        for poly in &self.polys {
            let b = poly.bounds;
            if (b[2] as f64) < origin.0 - px
                || (b[0] as f64) > x_end
                || (b[3] as f64) < origin.1 - px
                || (b[1] as f64) > y_end
            {
                continue;
            }
            let first_row = (((b[1] as f64 - origin.1) / px).floor().max(0.0)) as usize;
            let last_row =
                ((((b[3] as f64 - origin.1) / px).ceil() + 1.0).max(0.0) as usize).min(h);
            for row in first_row..last_row {
                let y = origin.1 + px * row as f64;
                spans.clear();
                holes.clear();
                for (i, lp) in poly.loops.iter().enumerate() {
                    filled_spans(
                        lp,
                        y,
                        &mut crossings,
                        if i == 0 { &mut spans } else { &mut holes },
                    );
                }
                if spans.is_empty() {
                    continue;
                }
                own.iter_mut().for_each(|p| *p = false);
                for &(x0, x1) in &spans {
                    fill(&mut own, origin.0, x0, x1, true);
                }
                for &(x0, x1) in &holes {
                    fill(&mut own, origin.0, x0, x1, false);
                }
                for (dst, &src) in out[row * w..(row + 1) * w].iter_mut().zip(&own) {
                    *dst |= src;
                }
            }
        }
        out
    }
}

/// The spans of the scanline at `y` that a closed loop fills by the nonzero rule, appended to
/// `spans`.
fn filled_spans(
    lp: &[(f64, f64)],
    y: f64,
    crossings: &mut Vec<(f64, i32)>,
    spans: &mut Vec<(f64, f64)>,
) {
    crossings.clear();
    let n = lp.len();
    if n < 3 {
        return;
    }
    for i in 0..n {
        let a = lp[i];
        let b = lp[(i + 1) % n];
        if a.1 == b.1 {
            continue;
        }
        let (lo, hi, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
        // Half-open in y, so a vertex on the scanline counts once.
        if y < lo.1 || y >= hi.1 {
            continue;
        }
        let x = lo.0 + (y - lo.1) * (hi.0 - lo.0) / (hi.1 - lo.1);
        crossings.push((x, dir));
    }
    crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut winding = 0;
    for pair in crossings.windows(2) {
        winding += pair[0].1;
        if winding != 0 && pair[1].0 > pair[0].0 {
            spans.push((pair[0].0, pair[1].0));
        }
    }
}

/// Sets the pixels of a row whose centres lie in `[x0, x1)`.
fn fill(line: &mut [bool], origin_x: f64, x0: f64, x1: f64, value: bool) {
    let px = PIXEL_NM as f64;
    let first = ((x0 - origin_x) / px).ceil().max(0.0) as usize;
    let last = (((x1 - origin_x) / px).ceil().max(0.0) as usize).min(line.len());
    for p in line.iter_mut().take(last).skip(first) {
        *p = value;
    }
}

/// The largest distance, in nanometres and capped, between the two regions over `bounds`,
/// tile by tile.
fn max_distance(a: &Region, b: &Region, bounds: [i64; 4]) -> i64 {
    let margin = DISTANCE_CAP_NM / PIXEL_NM + 2;
    let cols = (bounds[2] - bounds[0]) / PIXEL_NM + 2;
    let rows = (bounds[3] - bounds[1]) / PIXEL_NM + 2;
    let mut worst_sq: f64 = 0.0;
    let mut ty = 0;
    while ty < rows {
        let mut tx = 0;
        while tx < cols {
            let core_w = TILE_PX.min(cols - tx);
            let core_h = TILE_PX.min(rows - ty);
            let w = (core_w + 2 * margin) as usize;
            let h = (core_h + 2 * margin) as usize;
            let origin = (
                (bounds[0] + (tx - margin) * PIXEL_NM) as f64,
                (bounds[1] + (ty - margin) * PIXEL_NM) as f64,
            );
            let ra = a.raster(origin, w, h);
            let rb = b.raster(origin, w, h);
            let core = (
                margin as usize,
                margin as usize,
                core_w as usize,
                core_h as usize,
            );
            worst_sq = worst_sq.max(directed(&ra, &rb, w, h, core));
            worst_sq = worst_sq.max(directed(&rb, &ra, w, h, core));
            tx += TILE_PX;
        }
        ty += TILE_PX;
    }
    let cap_px = (DISTANCE_CAP_NM / PIXEL_NM) as f64;
    let worst_px = worst_sq.sqrt().min(cap_px);
    ((worst_px * PIXEL_NM as f64).round() as i64).min(DISTANCE_CAP_NM)
}

/// The largest squared distance, in pixels, from a pixel of `from` in the core that `to`
/// doesn't hold to the nearest pixel `to` holds.
fn directed(
    from: &[bool],
    to: &[bool],
    w: usize,
    h: usize,
    core: (usize, usize, usize, usize),
) -> f64 {
    let (cx, cy, cw, ch) = core;
    let mut any = false;
    for row in cy..cy + ch {
        let r = row * w;
        if from[r + cx..r + cx + cw]
            .iter()
            .zip(&to[r + cx..r + cx + cw])
            .any(|(&f, &t)| f && !t)
        {
            any = true;
            break;
        }
    }
    if !any {
        return 0.0;
    }
    let dist = distance_transform(to, w, h);
    let mut worst: f64 = 0.0;
    for row in cy..cy + ch {
        for col in cx..cx + cw {
            let i = row * w + col;
            if from[i] && !to[i] {
                worst = worst.max(dist[i]);
            }
        }
    }
    worst
}

const FAR: f64 = 1e20;

/// The squared Euclidean distance from every pixel to the nearest set pixel (Felzenszwalb and
/// Huttenlocher), [`FAR`] or more where none is set.
fn distance_transform(set: &[bool], w: usize, h: usize) -> Vec<f64> {
    let mut grid: Vec<f64> = set.iter().map(|&s| if s { 0.0 } else { FAR }).collect();
    let n = w.max(h);
    let mut f = vec![0.0; n];
    let mut d = vec![0.0; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0.0; n + 1];
    for col in 0..w {
        for row in 0..h {
            f[row] = grid[row * w + col];
        }
        transform_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for row in 0..h {
            grid[row * w + col] = d[row];
        }
    }
    for row in 0..h {
        f[..w].copy_from_slice(&grid[row * w..(row + 1) * w]);
        transform_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        grid[row * w..(row + 1) * w].copy_from_slice(&d[..w]);
    }
    grid
}

/// The 1-D squared distance transform of sampled function `f` into `d`.
fn transform_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -f64::INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let qf = q as f64;
        loop {
            let p = v[k];
            let pf = p as f64;
            let s = ((f[q] + qf * qf) - (f[p] + pf * pf)) / (2.0 * qf - 2.0 * pf);
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                // k == 0 and the new parabola is lower everywhere left of z[0]: replace it.
                v[0] = q;
                z[0] = -f64::INFINITY;
                z[1] = f64::INFINITY;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
            break;
        }
    }
    let mut k = 0usize;
    for (q, out) in d.iter_mut().enumerate() {
        let qf = q as f64;
        while z[k + 1] < qf {
            k += 1;
        }
        let p = v[k] as f64;
        *out = (qf - p) * (qf - p) + f[v[k]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: i32, y: i32, side: i32) -> ShapeLineChain {
        ShapeLineChain::from_points(
            vec![
                Vector2I::new(x, y),
                Vector2I::new(x + side, y),
                Vector2I::new(x + side, y + side),
                Vector2I::new(x, y + side),
            ],
            true,
        )
    }

    fn set(chains: Vec<ShapeLineChain>) -> ShapePolySet {
        let mut s = ShapePolySet::new();
        for c in chains {
            s.add_outline(c);
        }
        s
    }

    #[test]
    fn identical_polygons_give_zero() {
        let a = vec![set(vec![square(0, 0, 1_000_000)])];
        let diff = compare(&a, &a, TEXT_SHAPE_TOLERANCE_NM);
        assert_eq!(
            diff,
            ShapeDiff {
                max_distance_nm: 0,
                within: true
            }
        );
    }

    #[test]
    fn a_square_moved_60_um_is_not_within() {
        let a = vec![set(vec![square(0, 0, 1_000_000)])];
        let b = vec![set(vec![square(60_000, 0, 1_000_000)])];
        let diff = compare(&a, &b, TEXT_SHAPE_TOLERANCE_NM);
        assert!(!diff.within, "{diff:?}");
        assert!(
            (diff.max_distance_nm - 60_000).abs() <= PIXEL_NM,
            "{diff:?}"
        );
    }

    #[test]
    fn a_square_moved_30_um_is_within() {
        let a = vec![set(vec![square(0, 0, 1_000_000)])];
        let b = vec![set(vec![square(30_000, 0, 1_000_000)])];
        let diff = compare(&a, &b, TEXT_SHAPE_TOLERANCE_NM);
        assert!(diff.within, "{diff:?}");
        assert!(
            (diff.max_distance_nm - 30_000).abs() <= PIXEL_NM,
            "{diff:?}"
        );
        // Off the pixel grid on both axes the result is still within one and a half pixels:
        // moved 21 µm on each axis, the corner is 29.7 µm off.
        let b = vec![set(vec![square(21_000, 21_000, 1_000_000)])];
        let diff = compare(&a, &b, TEXT_SHAPE_TOLERANCE_NM);
        assert!(
            (diff.max_distance_nm - 29_698).abs() <= 3 * PIXEL_NM / 2,
            "{diff:?}"
        );
    }

    #[test]
    fn two_overlapping_contours_compare_equal_to_their_union() {
        let parts = vec![set(vec![
            square(0, 0, 1_000_000),
            square(500_000, 0, 1_000_000),
        ])];
        let union = vec![set(vec![ShapeLineChain::from_points(
            vec![
                Vector2I::new(0, 0),
                Vector2I::new(1_500_000, 0),
                Vector2I::new(1_500_000, 1_000_000),
                Vector2I::new(0, 1_000_000),
            ],
            true,
        )])];
        assert_eq!(
            compare(&parts, &union, TEXT_SHAPE_TOLERANCE_NM).max_distance_nm,
            0
        );
    }

    #[test]
    fn a_hole_is_cut_whichever_way_it_winds() {
        let mut ring = ShapePolySet::new();
        let o = ring.add_outline(square(0, 0, 1_000_000));
        // Same winding as the outline: still a hole, as KiCad's parser reads it.
        ring.add_hole(square(250_000, 250_000, 500_000), o);
        let solid = vec![set(vec![square(0, 0, 1_000_000)])];
        let diff = compare(&[ring], &solid, TEXT_SHAPE_TOLERANCE_NM);
        // The middle of the hole is 250 µm from the ring.
        assert!(
            (diff.max_distance_nm - 250_000).abs() <= PIXEL_NM,
            "{diff:?}"
        );
    }

    #[test]
    fn a_missing_side_is_as_far_as_the_cap() {
        let a = vec![set(vec![square(0, 0, 1_000_000)])];
        assert_eq!(compare(&a, &[], 0).max_distance_nm, DISTANCE_CAP_NM);
        assert_eq!(compare(&[], &[], 0).max_distance_nm, 0);
    }
}
