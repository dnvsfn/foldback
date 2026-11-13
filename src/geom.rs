//! Plane geometry for flat folding: points, lines, isometries, convex polygons.

use std::ops::{Add, Mul, Neg, Sub};

pub const EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct V2 {
    pub x: f64,
    pub y: f64,
}

pub const fn v2(x: f64, y: f64) -> V2 {
    V2 { x, y }
}

impl Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        v2(self.x + o.x, self.y + o.y)
    }
}
impl Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        v2(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for V2 {
    type Output = V2;
    fn mul(self, k: f64) -> V2 {
        v2(self.x * k, self.y * k)
    }
}
impl Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        v2(-self.x, -self.y)
    }
}

impl V2 {
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l < EPS { self } else { self * (1.0 / l) }
    }
    /// Rotated a quarter turn counter-clockwise.
    pub fn perp(self) -> V2 {
        v2(-self.y, self.x)
    }
    pub fn dist(self, o: V2) -> f64 {
        (self - o).len()
    }
}

/// An infinite line through `p` with unit direction `d`.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub p: V2,
    pub d: V2,
}

impl Line {
    pub fn through(a: V2, b: V2) -> Option<Line> {
        let d = b - a;
        (d.len() > 1e-6).then(|| Line { p: a, d: d.norm() })
    }
    /// The left-hand unit normal.
    pub fn n(&self) -> V2 {
        self.d.perp()
    }
    /// Signed distance, positive on the left.
    pub fn side(&self, q: V2) -> f64 {
        (q - self.p).dot(self.n())
    }
    /// Folding `a` onto `b`: the perpendicular bisector (Huzita-Hatori axiom 2).
    pub fn bisector(a: V2, b: V2) -> Option<Line> {
        let d = b - a;
        (d.len() > 1e-6).then(|| Line { p: (a + b) * 0.5, d: d.perp().norm() })
    }
    /// The two lines that fold line `l` onto line `m` (axiom 3).
    pub fn angle_bisectors(l: &Line, m: &Line) -> Vec<Line> {
        let det = l.d.cross(m.d);
        if det.abs() < 1e-9 {
            // Parallel: the midline between them, if they are distinct.
            let off = m.side(l.p);
            if off.abs() < 1e-6 {
                return vec![];
            }
            return vec![Line { p: l.p - m.n() * (off * 0.5), d: l.d }];
        }
        let t = (m.p - l.p).cross(m.d) / det;
        let x = l.p + l.d * t;
        let a = (l.d + m.d).norm();
        let b = (l.d - m.d).norm();
        [a, b]
            .into_iter()
            .filter(|d| d.len() > 0.5)
            .map(|d| Line { p: x, d })
            .collect()
    }
    /// Where the infinite line meets the segment a-b, if it does.
    pub fn hit_segment(&self, a: V2, b: V2) -> Option<V2> {
        let (sa, sb) = (self.side(a), self.side(b));
        if (sa > EPS && sb > EPS) || (sa < -EPS && sb < -EPS) || (sa - sb).abs() < EPS {
            return None;
        }
        let t = sa / (sa - sb);
        Some(a + (b - a) * t)
    }
}

/// A 2D affine map: (x, y) -> (a x + b y + c, d x + e y + f).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aff {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Aff {
    pub const ID: Aff = Aff { a: 1.0, b: 0.0, c: 0.0, d: 0.0, e: 1.0, f: 0.0 };

    pub fn apply(&self, p: V2) -> V2 {
        v2(self.a * p.x + self.b * p.y + self.c, self.d * p.x + self.e * p.y + self.f)
    }
    pub fn det(&self) -> f64 {
        self.a * self.e - self.b * self.d
    }
    /// self after other: x -> self(other(x)).
    pub fn after(&self, o: &Aff) -> Aff {
        Aff {
            a: self.a * o.a + self.b * o.d,
            b: self.a * o.b + self.b * o.e,
            c: self.a * o.c + self.b * o.f + self.c,
            d: self.d * o.a + self.e * o.d,
            e: self.d * o.b + self.e * o.e,
            f: self.d * o.c + self.e * o.f + self.f,
        }
    }
    pub fn inverse(&self) -> Aff {
        let k = 1.0 / self.det();
        let (a, b, d, e) = (self.e * k, -self.b * k, -self.d * k, self.a * k);
        Aff { a, b, c: -(a * self.c + b * self.f), d, e, f: -(d * self.c + e * self.f) }
    }
    pub fn reflect(l: &Line) -> Aff {
        // x' = x - 2 side(x) n
        let n = l.n();
        let k = 2.0 * l.p.dot(n);
        Aff {
            a: 1.0 - 2.0 * n.x * n.x,
            b: -2.0 * n.x * n.y,
            c: k * n.x,
            d: -2.0 * n.y * n.x,
            e: 1.0 - 2.0 * n.y * n.y,
            f: k * n.y,
        }
    }
    pub fn line(&self, l: &Line) -> Line {
        let p = self.apply(l.p);
        let q = self.apply(l.p + l.d);
        Line { p, d: (q - p).norm() }
    }
}

pub fn area(poly: &[V2]) -> f64 {
    let n = poly.len();
    (0..n).map(|i| poly[i].cross(poly[(i + 1) % n])).sum::<f64>() * 0.5
}

/// Splits a convex polygon by a line: (left part, right part). Either may be empty.
pub fn split(poly: &[V2], l: &Line) -> (Vec<V2>, Vec<V2>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let sa = l.side(a);
        if sa >= -EPS {
            left.push(a);
        }
        if sa <= EPS {
            right.push(a);
        }
        let sb = l.side(b);
        if (sa > EPS && sb < -EPS) || (sa < -EPS && sb > EPS) {
            let x = a + (b - a) * (sa / (sa - sb));
            left.push(x);
            right.push(x);
        }
    }
    (clean(left), clean(right))
}

/// Drops repeated points and anything with no area.
fn clean(p: Vec<V2>) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::with_capacity(p.len());
    for q in p {
        if out.last().is_none_or(|l| l.dist(q) > 1e-9) {
            out.push(q);
        }
    }
    while out.len() > 1 && out[0].dist(*out.last().unwrap()) <= 1e-9 {
        out.pop();
    }
    if out.len() < 3 || area(&out).abs() < 1e-10 { Vec::new() } else { out }
}

/// The segment where a line crosses a convex polygon.
pub fn chord(poly: &[V2], l: &Line) -> Option<(V2, V2)> {
    let n = poly.len();
    let mut hits: Vec<V2> = Vec::new();
    for i in 0..n {
        if let Some(x) = l.hit_segment(poly[i], poly[(i + 1) % n]) {
            if hits.iter().all(|h| h.dist(x) > 1e-7) {
                hits.push(x);
            }
        }
    }
    if hits.len() < 2 {
        return None;
    }
    // Furthest pair along the line.
    hits.sort_by(|a, b| (*a - l.p).dot(l.d).total_cmp(&(*b - l.p).dot(l.d)));
    let (a, b) = (hits[0], *hits.last().unwrap());
    (a.dist(b) > 1e-6).then_some((a, b))
}

/// The stretches of `l` that lie on any of `polys`, which may overlap or
/// leave notches between them: the line is cut wherever it meets an edge and
/// each piece is kept if its middle is covered, neighbours merged.
pub fn spans(polys: &[Vec<V2>], l: &Line) -> Vec<(V2, V2)> {
    let mut ts: Vec<f64> = Vec::new();
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            if let Some(x) = l.hit_segment(poly[i], poly[(i + 1) % n]) {
                ts.push((x - l.p).dot(l.d));
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    let at = |t: f64| l.p + l.d * t;
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in ts.windows(2) {
        let mid = at(0.5 * (w[0] + w[1]));
        if !polys.iter().any(|p| inside(p, mid, 1e-9)) {
            continue;
        }
        match out.last_mut() {
            Some(last) if (last.1 - w[0]).abs() < 1e-7 => last.1 = w[1],
            _ => out.push((w[0], w[1])),
        }
    }
    out.into_iter().filter(|(a, b)| b - a > 1e-6).map(|(a, b)| (at(a), at(b))).collect()
}

/// Whether `p` lies in the polygon or within `eps` of its edge (even-odd rule,
/// so it holds for any simple polygon, convex or not).
pub fn inside(poly: &[V2], p: V2, eps: f64) -> bool {
    let n = poly.len();
    let mut odd = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.dot(ab).max(1e-18)).clamp(0.0, 1.0);
        if (a + ab * t).dist(p) <= eps {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * ab.x {
            odd = !odd;
        }
    }
    odd
}

/// Convex hull, counter-clockwise (monotone chain).
pub fn hull(pts: &[V2]) -> Vec<V2> {
    let mut p: Vec<V2> = pts.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.dist(*b) < 1e-9);
    if p.len() < 3 {
        return p;
    }
    let mut h: Vec<V2> = Vec::new();
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &V2>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while h.len() >= start + 2 && (h[h.len() - 1] - h[h.len() - 2]).cross(q - h[h.len() - 2]) <= 1e-12 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Vec<V2> {
        vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]
    }

    #[test]
    fn split_conserves_area() {
        let l = Line::through(v2(0.2, 0.0), v2(0.7, 1.0)).unwrap();
        let (a, b) = split(&square(), &l);
        assert!((area(&a) + area(&b) - 1.0).abs() < 1e-12);
        assert!(area(&a) > 0.0 && area(&b) > 0.0, "both parts stay counter-clockwise");
    }

    #[test]
    fn split_on_an_edge_leaves_one_side_empty() {
        let l = Line::through(v2(0.0, 0.0), v2(1.0, 0.0)).unwrap();
        let (a, b) = split(&square(), &l);
        assert!((area(&a) - 1.0).abs() < 1e-12);
        assert!(b.is_empty());
    }

    #[test]
    fn reflection_is_an_involution_and_flips() {
        let l = Line::through(v2(0.3, 0.1), v2(0.9, 0.8)).unwrap();
        let r = Aff::reflect(&l);
        let p = v2(0.13, 0.77);
        assert!(r.apply(r.apply(p)).dist(p) < 1e-12);
        assert!((r.det() + 1.0).abs() < 1e-12);
        assert!((l.side(p) + l.side(r.apply(p))).abs() < 1e-12);
    }

    #[test]
    fn inverse_and_compose() {
        let l = Line::through(v2(0.0, 0.5), v2(1.0, 0.7)).unwrap();
        let m = Aff::reflect(&l).after(&Aff { a: 0.0, b: -1.0, c: 1.0, d: 1.0, e: 0.0, f: 0.0 });
        let p = v2(0.4, 0.2);
        assert!(m.inverse().apply(m.apply(p)).dist(p) < 1e-12);
    }

    #[test]
    fn chord_of_square() {
        let l = Line::through(v2(0.0, 0.5), v2(1.0, 0.5)).unwrap();
        let (a, b) = chord(&square(), &l).unwrap();
        assert!((a.dist(b) - 1.0).abs() < 1e-12);
        let corner = Line::through(v2(1.0, 0.0), v2(2.0, 1.0)).unwrap();
        assert!(chord(&square(), &corner).is_none(), "touching a corner is not a chord");
    }

    #[test]
    fn angle_bisectors_of_square_edges() {
        let bottom = Line::through(v2(0.0, 0.0), v2(1.0, 0.0)).unwrap();
        let left = Line::through(v2(0.0, 0.0), v2(0.0, 1.0)).unwrap();
        let bs = Line::angle_bisectors(&bottom, &left);
        assert_eq!(bs.len(), 2);
        assert!(bs.iter().any(|b| b.side(v2(0.5, 0.5)).abs() < 1e-12), "the diagonal");
        let top = Line::through(v2(0.0, 1.0), v2(1.0, 1.0)).unwrap();
        let mid = Line::angle_bisectors(&bottom, &top);
        assert_eq!(mid.len(), 1);
        assert!(mid[0].side(v2(0.3, 0.5)).abs() < 1e-12, "parallel edges give the midline");
    }

    #[test]
    fn hull_is_ccw() {
        let h = hull(&[v2(0.0, 0.0), v2(1.0, 0.0), v2(0.5, 0.5), v2(1.0, 1.0), v2(0.0, 1.0)]);
        assert_eq!(h.len(), 4);
        assert!(area(&h) > 0.0);
    }
}
