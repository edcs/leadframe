// Ported from KiCad: none (FreeType 2.14.3: src/base/ftoutln.c (FT_Outline_Decompose, FT_Vector_Transform, FT_Outline_Transform, FT_Outline_Get_CBox, FT_Outline_Get_Orientation), used under the GPL-2.0-or-later option of FreeType's dual licence)
// Deliberate differences: the outline is rebuilt from the path skrifa draws rather than read from a glyph slot (see `OutlineBuilder`), and `shift` and `delta` are always 0, as KiCad sets them, so they are left out.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `FT_Outline`: a scaled glyph outline in 26.6 units, as `FT_Load_Glyph` leaves it.

use crate::ftcalc::{msb, mul_fix};
use skrifa::outline::OutlinePen;

/// `FT_CURVE_TAG`: what a point of an outline is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointTag {
    /// `FT_CURVE_TAG_ON`: on the curve.
    On,
    /// `FT_CURVE_TAG_CONIC`: the control point of a quadratic Bezier.
    Conic,
    /// `FT_CURVE_TAG_CUBIC`: one of the two control points of a cubic Bezier.
    Cubic,
}

/// `FT_Orientation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// `FT_ORIENTATION_TRUETYPE`: filled contours run clockwise.
    TrueType,
    /// `FT_ORIENTATION_POSTSCRIPT`: filled contours run anticlockwise.
    PostScript,
    /// `FT_ORIENTATION_NONE`.
    None,
}

/// `FT_Outline`: points in 26.6 units at 1152 dpi, y up, with a tag for each and the index
/// of the last point of each contour.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    pub points: Vec<(i32, i32)>,
    pub tags: Vec<PointTag>,
    pub contour_ends: Vec<usize>,
}

/// The `FT_Outline_Funcs` callbacks, in 26.6 units.
pub(crate) trait DecomposeSink {
    fn move_to(&mut self, to: (i32, i32));
    fn line_to(&mut self, to: (i32, i32));
    fn conic_to(&mut self, control: (i32, i32), to: (i32, i32));
    fn cubic_to(&mut self, control1: (i32, i32), control2: (i32, i32), to: (i32, i32));
}

/// A quadratic Bezier's start, control and end points, in font units.
pub type Quadratic = ((f64, f64), (f64, f64), (f64, f64));

/// FreeType's midpoint of two 26.6 coordinates: `( a + b ) / 2`, truncated towards zero.
fn mid(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
}

impl Outline {
    /// `FT_Outline_Transform( outline, matrix )` with a 16.16 matrix `[xx xy; yx yy]`.
    pub(crate) fn transform(&mut self, xx: i64, xy: i64, yx: i64, yy: i64) {
        for p in &mut self.points {
            let (x, y) = (i64::from(p.0), i64::from(p.1));
            let xz = mul_fix(x, xx) + mul_fix(y, xy);
            let yz = mul_fix(x, yx) + mul_fix(y, yy);
            *p = (xz as i32, yz as i32);
        }
    }

    /// The first and last point index of each contour.
    pub(crate) fn contours(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut first = 0;
        self.contour_ends.iter().map(move |&last| {
            let range = (first, last);
            first = last + 1;
            range
        })
    }

    /// `FT_Outline_Get_Orientation`: the sign of the area that the control polygon spans,
    /// over every contour at once.
    pub fn orientation(&self) -> Orientation {
        if self.points.is_empty() {
            return Orientation::TrueType;
        }
        // FT_Outline_Get_CBox: the box of every point, control points included.
        let (mut x_min, mut y_min, mut x_max, mut y_max) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for &(x, y) in &self.points {
            let (x, y) = (i64::from(x), i64::from(y));
            x_min = x_min.min(x);
            y_min = y_min.min(y);
            x_max = x_max.max(x);
            y_max = y_max.max(y);
        }
        if x_min == x_max || y_min == y_max {
            return Orientation::None;
        }
        if x_min < -0x100_0000 || y_min < -0x100_0000 || x_max > 0x100_0000 || y_max > 0x100_0000 {
            return Orientation::None;
        }
        let xshift = (msb((x_max.abs() | x_min.abs()) as u32) - 14).max(0);
        let yshift = (msb((y_max - y_min) as u32) - 14).max(0);

        let mut area: i64 = 0;
        for (first, last) in self.contours() {
            let p = self.points[last];
            let mut prev = (p.0 >> xshift, p.1 >> yshift);
            for n in first..=last {
                let p = self.points[n];
                let cur = (p.0 >> xshift, p.1 >> yshift);
                area = area.wrapping_add(
                    i64::from(cur.1 - prev.1).wrapping_mul(i64::from(cur.0 + prev.0)),
                );
                prev = cur;
            }
        }
        match area.cmp(&0) {
            core::cmp::Ordering::Greater => Orientation::PostScript,
            core::cmp::Ordering::Less => Orientation::TrueType,
            core::cmp::Ordering::Equal => Orientation::None,
        }
    }

    /// `FT_Outline_Decompose` with `shift` and `delta` of 0. Returns `false` for an invalid
    /// outline, as FreeType returns `Invalid_Outline`.
    pub(crate) fn decompose(&self, sink: &mut impl DecomposeSink) -> bool {
        for (first, last) in self.contours() {
            if last < first || last >= self.points.len() {
                return false;
            }
            let pts = &self.points;
            let tags = &self.tags;
            let mut v_start = pts[first];
            let v_last = pts[last];
            let mut limit = last;
            // `point` is one before the next point to read, as FreeType's pointer is.
            let mut point = first as isize;

            match tags[first] {
                PointTag::Cubic => return false,
                PointTag::Conic => {
                    if tags[last] == PointTag::On {
                        v_start = v_last;
                        limit -= 1;
                    } else {
                        v_start = mid(v_start, v_last);
                    }
                    point -= 1;
                }
                PointTag::On => {}
            }

            sink.move_to(v_start);

            let mut closed = false;
            while point < limit as isize {
                point += 1;
                let i = point as usize;
                match tags[i] {
                    PointTag::On => sink.line_to(pts[i]),
                    PointTag::Conic => {
                        let mut v_control = pts[i];
                        loop {
                            if point < limit as isize {
                                point += 1;
                                let j = point as usize;
                                let vec = pts[j];
                                match tags[j] {
                                    PointTag::On => {
                                        sink.conic_to(v_control, vec);
                                        break;
                                    }
                                    PointTag::Cubic => return false,
                                    PointTag::Conic => {
                                        sink.conic_to(v_control, mid(v_control, vec));
                                        v_control = vec;
                                    }
                                }
                            } else {
                                sink.conic_to(v_control, v_start);
                                closed = true;
                                break;
                            }
                        }
                        if closed {
                            break;
                        }
                    }
                    PointTag::Cubic => {
                        if point + 1 > limit as isize || tags[i + 1] != PointTag::Cubic {
                            return false;
                        }
                        point += 2;
                        let (vec1, vec2) = (pts[i], pts[i + 1]);
                        if point <= limit as isize {
                            sink.cubic_to(vec1, vec2, pts[point as usize]);
                        } else {
                            sink.cubic_to(vec1, vec2, v_start);
                            closed = true;
                            break;
                        }
                    }
                }
            }
            if !closed {
                // Close the contour with a line segment.
                sink.line_to(v_start);
            }
        }
        true
    }

    /// The quadratic Beziers that `FT_Outline_Decompose` hands out, as start, control and
    /// end points in font units (26.6 values times 1/16).
    pub fn quadratics(&self) -> Vec<Quadratic> {
        struct Quads {
            last: (i32, i32),
            out: Vec<Quadratic>,
        }
        fn fu(p: (i32, i32)) -> (f64, f64) {
            (f64::from(p.0) / 16.0, f64::from(p.1) / 16.0)
        }
        impl DecomposeSink for Quads {
            fn move_to(&mut self, to: (i32, i32)) {
                self.last = to;
            }
            fn line_to(&mut self, to: (i32, i32)) {
                self.last = to;
            }
            fn conic_to(&mut self, control: (i32, i32), to: (i32, i32)) {
                self.out.push((fu(self.last), fu(control), fu(to)));
                self.last = to;
            }
            fn cubic_to(&mut self, _: (i32, i32), _: (i32, i32), to: (i32, i32)) {
                self.last = to;
            }
        }
        let mut quads = Quads {
            last: (0, 0),
            out: Vec::new(),
        };
        self.decompose(&mut quads);
        quads.out
    }
}

/// One drawing command of the path skrifa draws, in 26.6.
#[derive(Debug, Clone, Copy)]
enum PathEvent {
    Move((i32, i32)),
    Line((i32, i32)),
    Quad((i32, i32), (i32, i32)),
    Cubic((i32, i32), (i32, i32), (i32, i32)),
}

/// Records the path skrifa draws for a hinted glyph, to turn it back into an `FT_Outline`.
///
/// skrifa hands out a path, not its points. Where the font's own point structure is known
/// (the tags and contour ends of a `glyf` glyph, which hinting leaves alone),
/// [`OutlineBuilder::finish_with_structure`] walks it as read-fonts walks it to draw the path
/// and gives every point its hinted position, so the outline is FreeType's. Otherwise
/// [`OutlineBuilder::finish`] guesses the points from the path: a quadratic's end that is
/// FreeType's truncated midpoint of its control and the next quadratic's control is taken as
/// implied. Only `FT_Outline_Embolden` and `FT_Outline_Get_Orientation` read the points
/// themselves; the decomposed path is the same either way.
#[derive(Default)]
pub(crate) struct OutlineBuilder {
    contours: Vec<Vec<PathEvent>>,
}

fn to_26_6(v: f32) -> i32 {
    (f64::from(v) * 64.0).round() as i32
}

/// What a step of read-fonts' walk of a contour emits, with the point index behind each
/// coordinate, or `None` for a midpoint or the contour's start drawn again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Move(Option<usize>),
    Line(usize),
    Quad(usize, Option<usize>),
    Cubic(usize, usize, Option<usize>),
}

/// read-fonts' `PendingState`: controls seen but not yet drawn.
#[derive(Clone, Copy)]
enum Pending {
    Empty,
    Quad(usize),
    Cubic(usize),
    TwoCubics(usize, usize),
}

/// `PendingState::emit`, for point `i` (`None` for the start drawn again) tagged `t`.
fn pending_emit(state: &mut Pending, i: Option<usize>, t: PointTag, steps: &mut Vec<Step>) -> bool {
    let point = || i.expect("only the closing point is the start drawn again");
    *state = match (*state, t) {
        (Pending::Empty, PointTag::Conic) => Pending::Quad(point()),
        (Pending::Empty, PointTag::Cubic) => Pending::Cubic(point()),
        (Pending::Empty, PointTag::On) => {
            steps.push(Step::Line(point()));
            Pending::Empty
        }
        (Pending::Quad(q), PointTag::Conic) => {
            steps.push(Step::Quad(q, None));
            Pending::Quad(point())
        }
        (Pending::Quad(q), PointTag::On) => {
            steps.push(Step::Quad(q, i));
            Pending::Empty
        }
        (Pending::Cubic(c), PointTag::Cubic) => Pending::TwoCubics(c, point()),
        (Pending::TwoCubics(c0, c1), PointTag::Cubic) => {
            steps.push(Step::Cubic(c0, c1, None));
            Pending::Cubic(point())
        }
        (Pending::TwoCubics(c0, c1), PointTag::On) => {
            steps.push(Step::Cubic(c0, c1, i));
            Pending::Empty
        }
        _ => return false,
    };
    true
}

/// read-fonts' `walk_contour` with `PathContourStart::ScanBackward` (FreeType's), as the
/// indices of points `first..=last` rather than their positions.
fn walk_contour(tags: &[PointTag], first: usize, last: usize) -> Option<Vec<Step>> {
    let n = last + 1 - first;
    let tag = |i: usize| tags[first + i];
    let (start, base, count) = match tag(0) {
        PointTag::On => (Some(0), 1, n - 1),
        PointTag::Cubic => match tag(n - 1) {
            PointTag::On => (Some(n - 1), 0, n - 1),
            PointTag::Cubic => (None, 0, n),
            PointTag::Conic => return None,
        },
        PointTag::Conic => match tag(n - 1) {
            PointTag::On => (Some(n - 1), 0, n - 1),
            PointTag::Conic => (None, 0, n),
            PointTag::Cubic => return None,
        },
    };
    let mut steps = vec![Step::Move(start.map(|i| first + i))];
    let mut state = Pending::Empty;
    for k in 0..count {
        let i = (base + k) % n;
        if !pending_emit(&mut state, Some(first + i), tag(i), &mut steps) {
            return None;
        }
    }
    // A contour always ends on an explicit on-curve point: its start, drawn again.
    if !matches!(state, Pending::Empty) && !pending_emit(&mut state, None, PointTag::On, &mut steps)
    {
        return None;
    }
    Some(steps)
}

impl OutlineBuilder {
    fn push(&mut self, e: PathEvent) {
        if let Some(contour) = self.contours.last_mut() {
            contour.push(e);
        }
    }

    /// The outline with the font's point tags and contour ends, each point at the position
    /// the hinted path gives it. `None` when the path does not fit the structure.
    pub(crate) fn finish_with_structure(
        &self,
        tags: &[PointTag],
        contour_ends: &[usize],
    ) -> Option<Outline> {
        let mut points: Vec<Option<(i32, i32)>> = vec![None; tags.len()];
        let mut paths = self.contours.iter();
        let mut first = 0;
        for &last in contour_ends {
            if last < first || last >= tags.len() {
                return None;
            }
            let steps = walk_contour(tags, first, last)?;
            let path = paths.next()?;
            if steps.len() != path.len() {
                return None;
            }
            for (step, event) in steps.iter().zip(path) {
                let mut set = |i: Option<usize>, p: (i32, i32)| {
                    if let Some(i) = i {
                        points[i] = Some(p);
                    }
                };
                match (*step, *event) {
                    (Step::Move(i), PathEvent::Move(p)) => set(i, p),
                    (Step::Line(i), PathEvent::Line(p)) => set(Some(i), p),
                    (Step::Quad(c, i), PathEvent::Quad(cp, p)) => {
                        set(Some(c), cp);
                        set(i, p);
                    }
                    (Step::Cubic(c0, c1, i), PathEvent::Cubic(p0, p1, p)) => {
                        set(Some(c0), p0);
                        set(Some(c1), p1);
                        set(i, p);
                    }
                    _ => return None,
                }
            }
            first = last + 1;
        }
        if paths.next().is_some() || first != tags.len() {
            return None;
        }
        Some(Outline {
            points: points.into_iter().collect::<Option<Vec<_>>>()?,
            tags: tags.to_vec(),
            contour_ends: contour_ends.to_vec(),
        })
    }

    /// The outline guessed from the path alone.
    pub(crate) fn finish(&self) -> Outline {
        let mut outline = Outline::default();
        for path in &self.contours {
            let mut points = Vec::new();
            let mut tags = Vec::new();
            // For each point, whether it ends a quadratic.
            let mut quad_end = Vec::new();
            for e in path {
                match *e {
                    PathEvent::Move(p) | PathEvent::Line(p) => {
                        points.push(p);
                        tags.push(PointTag::On);
                        quad_end.push(false);
                    }
                    PathEvent::Quad(c, p) => {
                        points.extend([c, p]);
                        tags.extend([PointTag::Conic, PointTag::On]);
                        quad_end.extend([false, true]);
                    }
                    PathEvent::Cubic(c0, c1, p) => {
                        points.extend([c0, c1, p]);
                        tags.extend([PointTag::Cubic, PointTag::Cubic, PointTag::On]);
                        quad_end.extend([false, false, false]);
                    }
                }
            }
            let mut n = points.len();
            if n == 0 {
                continue;
            }
            // The path returns to its start; the outline does not repeat it.
            if n > 1 && points[n - 1] == points[0] {
                quad_end[0] = quad_end[n - 1];
                n -= 1;
            }
            // An on-curve point between two conic controls, at their truncated midpoint, is
            // taken as implied. A contour whose start was implied then begins at its first
            // control point, so that FT_Outline_Decompose starts it at the same midpoint.
            let implied = |i: usize| {
                tags[i] == PointTag::On
                    && quad_end[i]
                    && n > 2
                    && tags[(i + n - 1) % n] == PointTag::Conic
                    && tags[(i + 1) % n] == PointTag::Conic
                    && points[i] == mid(points[(i + n - 1) % n], points[(i + 1) % n])
            };
            let before = outline.points.len();
            for i in (0..n).filter(|&i| !implied(i)) {
                outline.points.push(points[i]);
                outline.tags.push(tags[i]);
            }
            if outline.points.len() > before {
                outline.contour_ends.push(outline.points.len() - 1);
            }
        }
        outline
    }
}

impl OutlinePen for OutlineBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        self.push(PathEvent::Move((to_26_6(x), to_26_6(y))));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(PathEvent::Line((to_26_6(x), to_26_6(y))));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.push(PathEvent::Quad(
            (to_26_6(cx0), to_26_6(cy0)),
            (to_26_6(x), to_26_6(y)),
        ));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(PathEvent::Cubic(
            (to_26_6(cx0), to_26_6(cy0)),
            (to_26_6(cx1), to_26_6(cy1)),
            (to_26_6(x), to_26_6(y)),
        ));
    }

    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log(Vec<String>);

    impl DecomposeSink for Log {
        fn move_to(&mut self, to: (i32, i32)) {
            self.0.push(format!("M{},{}", to.0, to.1));
        }
        fn line_to(&mut self, to: (i32, i32)) {
            self.0.push(format!("L{},{}", to.0, to.1));
        }
        fn conic_to(&mut self, c: (i32, i32), to: (i32, i32)) {
            self.0.push(format!("Q{},{} {},{}", c.0, c.1, to.0, to.1));
        }
        fn cubic_to(&mut self, a: (i32, i32), b: (i32, i32), to: (i32, i32)) {
            self.0.push(format!(
                "C{},{} {},{} {},{}",
                a.0, a.1, b.0, b.1, to.0, to.1
            ));
        }
    }

    fn decomposed(o: &Outline) -> String {
        let mut log = Log::default();
        assert!(o.decompose(&mut log));
        log.0.join(" ")
    }

    #[test]
    fn decompose_closes_with_a_line_and_splits_conics_at_truncated_midpoints() {
        let o = Outline {
            points: vec![(0, 0), (10, 0), (11, 11), (0, 10)],
            tags: vec![PointTag::On, PointTag::Conic, PointTag::Conic, PointTag::On],
            contour_ends: vec![3],
        };
        assert_eq!(decomposed(&o), "M0,0 Q10,0 10,5 Q11,11 0,10 L0,0");
    }

    #[test]
    fn a_contour_of_controls_starts_at_the_midpoint_of_its_last_and_first() {
        let o = Outline {
            points: vec![(0, 0), (9, 0), (9, 9), (0, 9)],
            tags: vec![PointTag::Conic; 4],
            contour_ends: vec![3],
        };
        assert_eq!(decomposed(&o), "M0,4 Q0,0 4,0 Q9,0 9,4 Q9,9 4,9 Q0,9 0,4");
    }

    #[test]
    fn the_builder_gives_back_the_points_the_path_came_from() {
        let o = Outline {
            points: vec![(0, 0), (9, 0), (9, 9), (0, 9)],
            tags: vec![PointTag::Conic; 4],
            contour_ends: vec![3],
        };
        let mut b = OutlineBuilder::default();
        struct Pen<'a>(&'a mut OutlineBuilder);
        impl DecomposeSink for Pen<'_> {
            fn move_to(&mut self, p: (i32, i32)) {
                OutlinePen::move_to(self.0, p.0 as f32 / 64.0, p.1 as f32 / 64.0);
            }
            fn line_to(&mut self, p: (i32, i32)) {
                OutlinePen::line_to(self.0, p.0 as f32 / 64.0, p.1 as f32 / 64.0);
            }
            fn conic_to(&mut self, c: (i32, i32), p: (i32, i32)) {
                OutlinePen::quad_to(
                    self.0,
                    c.0 as f32 / 64.0,
                    c.1 as f32 / 64.0,
                    p.0 as f32 / 64.0,
                    p.1 as f32 / 64.0,
                );
            }
            fn cubic_to(&mut self, _: (i32, i32), _: (i32, i32), _: (i32, i32)) {}
        }
        o.decompose(&mut Pen(&mut b));
        let rebuilt = b.finish();
        assert_eq!(decomposed(&rebuilt), decomposed(&o));
        assert_eq!(rebuilt.points.len(), 4);
        assert!(rebuilt.tags.iter().all(|&t| t == PointTag::Conic));
    }

    #[test]
    fn orientation_follows_the_area_sign() {
        let cw = Outline {
            points: vec![(0, 0), (0, 64), (64, 64), (64, 0)],
            tags: vec![PointTag::On; 4],
            contour_ends: vec![3],
        };
        assert_eq!(cw.orientation(), Orientation::TrueType);
        let mut ccw = cw.clone();
        ccw.points.reverse();
        assert_eq!(ccw.orientation(), Orientation::PostScript);
    }
}
