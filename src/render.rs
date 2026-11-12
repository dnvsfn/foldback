//! Software renderer: a desk at night, one warm lamp, and the sheet.
//!
//! Colours come from the subject, not a palette: paper is off-white, the lamp is
//! tungsten-warm, the shadow side takes the cool fill of the room, ink is
//! graphite. The paper's crease drawing lives in a texture in paper coordinates,
//! so it folds with the paper and is mapped onto every facet in perspective.

use crate::geom::V2;
use crate::paper::{Crease, Kind};

pub const W: usize = 1024;
pub const H: usize = 768;
pub const TEX: usize = 1024;

pub type Rgb = [f32; 3];

const PAPER: Rgb = [0.93, 0.915, 0.875];
const INK: Rgb = [0.17, 0.165, 0.19];
const DESK: Rgb = [0.105, 0.078, 0.062];
const LAMP: Rgb = [1.0, 0.80, 0.56];
/// The room's fill: cool, but paper in shadow under a lamp still catches warm
/// bounce off the desk, so it stays close to grey.
const FILL: Rgb = [0.34, 0.33, 0.35];
const EDGE: Rgb = [0.52, 0.49, 0.45];

#[inline]
fn pack(c: Rgb) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (q(c[0]) << 16) | (q(c[1]) << 8) | q(c[2])
}

#[inline]
fn unpack(p: u32) -> Rgb {
    [((p >> 16) & 255) as f32 / 255.0, ((p >> 8) & 255) as f32 / 255.0, (p & 255) as f32 / 255.0]
}

fn hash(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841);
    h ^= h >> 13;
    h = h.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65535.0
}

/// Smooth value noise for paper fibre and desk grain.
fn vnoise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (a, b) = (xi as i32 as u32, yi as i32 as u32);
    let v00 = hash(a, b);
    let v10 = hash(a.wrapping_add(1), b);
    let v01 = hash(a, b.wrapping_add(1));
    let v11 = hash(a.wrapping_add(1), b.wrapping_add(1));
    let top = v00 + (v10 - v00) * s(fx);
    let bot = v01 + (v11 - v01) * s(fx);
    top + (bot - top) * s(fy)
}

// ---------------------------------------------------------------- camera

#[derive(Clone, Copy, Debug)]
pub struct Cam {
    /// Radians: 0 looks straight down (the diagram), larger leans back.
    pub tilt: f64,
    /// Radians: turn of the sheet on the desk.
    pub yaw: f64,
    pub dist: f64,
    pub focal: f64,
    pub cx: f64,
    pub cy: f64,
    /// World point the camera looks at (on the desk plane).
    pub target: [f64; 2],
}

impl Cam {
    pub fn framed(tilt: f64, yaw: f64, target: [f64; 2], zoom: f64) -> Cam {
        let dist = 3.2;
        Cam { tilt, yaw, dist, focal: 590.0 * dist * zoom, cx: W as f64 * 0.5, cy: H as f64 * 0.5, target }
    }
    pub fn pos(&self) -> [f64; 3] {
        [0.0, -self.dist * self.tilt.sin(), self.dist * self.tilt.cos()]
    }
    /// World point (sheet centred on the origin, z up) to camera space:
    /// x right, y up on screen, z depth.
    pub fn to_cam(&self, p: [f64; 3]) -> [f64; 3] {
        let (s, c) = self.yaw.sin_cos();
        let (px, py) = (p[0] - self.target[0], p[1] - self.target[1]);
        let (x, y) = (px * c - py * s, px * s + py * c);
        let e = self.pos();
        let d = [x - e[0], y - e[1], p[2] - e[2]];
        let (st, ct) = self.tilt.sin_cos();
        let up = [0.0, ct, st];
        let fwd = [0.0, st, -ct];
        [d[0], d[1] * up[1] + d[2] * up[2], d[1] * fwd[1] + d[2] * fwd[2]]
    }
    pub fn project(&self, p: [f64; 3]) -> Option<(f64, f64)> {
        let c = self.to_cam(p);
        (c[2] > 0.1).then(|| (self.cx + self.focal * c[0] / c[2], self.cy - self.focal * c[1] / c[2]))
    }
    /// The camera position in world space (undoing the yaw).
    pub fn world_eye(&self) -> [f64; 3] {
        let e = self.pos();
        let (s, c) = self.yaw.sin_cos();
        [e[0] * c + e[1] * s + self.target[0], -e[0] * s + e[1] * c + self.target[1], e[2]]
    }
}

// ---------------------------------------------------------------- facets

/// A flat convex piece of paper placed in the world:
/// world(u, v) = origin + u * du + v * dv, for (u, v) in paper coordinates.
#[derive(Clone, Debug)]
pub struct Facet {
    pub poly: Vec<V2>,
    pub origin: [f64; 3],
    pub du: [f64; 3],
    pub dv: [f64; 3],
}

impl Facet {
    pub fn at(&self, p: V2) -> [f64; 3] {
        [
            self.origin[0] + p.x * self.du[0] + p.y * self.dv[0],
            self.origin[1] + p.x * self.du[1] + p.y * self.dv[1],
            self.origin[2] + p.x * self.du[2] + p.y * self.dv[2],
        ]
    }
    pub fn normal(&self) -> [f64; 3] {
        let (a, b) = (self.du, self.dv);
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(a: [f64; 3]) -> [f64; 3] {
    let l = dot3(a, a).sqrt().max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// Fill a convex screen polygon, calling `f(x, y)` for each covered pixel.
fn fill_convex(pts: &[(f64, f64)], mut f: impl FnMut(usize, usize)) {
    if pts.len() < 3 {
        return;
    }
    let ymin = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min).max(0.0);
    let ymax = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max).min(H as f64);
    let (y0, y1) = (ymin.floor() as i64, ymax.ceil() as i64);
    let n = pts.len();
    for y in y0..y1 {
        let yc = y as f64 + 0.5;
        let (mut xl, mut xr) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            if (a.1 <= yc && b.1 > yc) || (b.1 <= yc && a.1 > yc) {
                let x = a.0 + (yc - a.1) / (b.1 - a.1) * (b.0 - a.0);
                xl = xl.min(x);
                xr = xr.max(x);
            }
        }
        if xl > xr {
            continue;
        }
        let xa = (xl - 0.5).ceil().max(0.0) as i64;
        let xb = ((xr - 0.5).floor() as i64).min(W as i64 - 1);
        for x in xa..=xb {
            f(x as usize, y as usize);
        }
    }
}

/// Anti-aliased line of width `w`, calling `plot(x, y, coverage, s)` where `s`
/// is the distance along the line (for dashes). Works in any w x h buffer.
pub fn aa_line(a: (f64, f64), b: (f64, f64), w: f64, bw: usize, bh: usize, mut plot: impl FnMut(usize, usize, f32, f64)) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let r = w * 0.5 + 1.0;
    let steep = dy.abs() > dx.abs();
    // Walk the major axis; cover a short span across it.
    let (m0, m1) = if steep { (a.1.min(b.1), a.1.max(b.1)) } else { (a.0.min(b.0), a.0.max(b.0)) };
    // Reach across the major axis: half-width over the cosine to that axis.
    let span = (r / if steep { uy.abs() } else { ux.abs() }.max(0.5)).min(w + 4.0);
    let mut m = m0.floor();
    while m <= m1.ceil() {
        let mc = m + 0.5;
        let t = if steep { (mc - a.1) / dy } else { (mc - a.0) / dx };
        if (-0.05..=1.05).contains(&t) {
            let cross = if steep { a.0 + dx * t } else { a.1 + dy * t };
            let mut k = (cross - span).floor();
            while k <= cross + span {
                let (px, py) = if steep { (k + 0.5, mc) } else { (mc, k + 0.5) };
                let (rx, ry) = (px - a.0, py - a.1);
                let along = rx * ux + ry * uy;
                let perp = (rx * uy - ry * ux).abs();
                let cap = if along < 0.0 { -along } else if along > len { along - len } else { 0.0 };
                let d = perp.hypot(cap);
                let cov = (w * 0.5 + 0.5 - d).clamp(0.0, 1.0) as f32;
                let (ix, iy) = (px.floor(), py.floor());
                if cov > 0.0 && ix >= 0.0 && iy >= 0.0 && (ix as usize) < bw && (iy as usize) < bh {
                    plot(ix as usize, iy as usize, cov, along.clamp(0.0, len));
                }
                k += 1.0;
            }
        }
        m += 1.0;
    }
}

/// Dash patterns from origami notation: valley = dashes, mountain = dash-dot.
fn inked(kind: Kind, s: f64) -> bool {
    match kind {
        Kind::Valley => s.rem_euclid(22.0) < 13.0,
        Kind::Mountain => {
            let m = s.rem_euclid(28.0);
            m < 13.0 || (18.0..21.0).contains(&m)
        }
    }
}

// ---------------------------------------------------------------- renderer

pub struct Lamp {
    /// Unit vector from the paper toward the lamp.
    pub dir: [f64; 3],
    /// Screen position of the pool's centre.
    pub pool: (f64, f64),
}

pub struct Renderer {
    pub desk: Vec<u32>,
    pool: Vec<f32>,
    base: Vec<u32>,
    /// Base paper plus every crease old enough to have faded to the floor,
    /// drawn once. Only recent creases are redrawn when a fold lands.
    settled_front: Vec<u32>,
    settled_back: Vec<u32>,
    /// Creases born before this fold number are in the settled layer.
    settled_upto: u32,
    pub front: Vec<u32>,
    pub back: Vec<u32>,
}

/// Ink darkness by age in folds: newest darkest, then down to a faint floor.
/// Folds that recur (midlines, diagonals) stack up and read as worn creases.
pub const INK_NEW: f32 = 0.80;
pub const INK_FLOOR: f32 = 0.07;
const INK_TAU: f32 = 12.0;
/// Past this age a crease is at the floor (exp(-4) of the way) and gets settled.
const SETTLE_AGE: u32 = 48;

pub fn ink_alpha(age: u32) -> f32 {
    if age >= SETTLE_AGE { INK_FLOOR } else { INK_FLOOR + (INK_NEW - INK_FLOOR) * (-(age as f32) / INK_TAU).exp() }
}

impl Renderer {
    pub fn new() -> Renderer {
        let mut base = vec![0u32; TEX * TEX];
        for y in 0..TEX {
            for x in 0..TEX {
                // Fibre: soft low-frequency mottling plus fine grain.
                let n = 0.6 * vnoise(x as f32 / 90.0, y as f32 / 90.0) + 0.4 * vnoise(x as f32 / 7.0, y as f32 / 3.5);
                let k = 0.975 + 0.05 * n;
                base[y * TEX + x] = pack([PAPER[0] * k, PAPER[1] * k, PAPER[2] * k]);
            }
        }
        Renderer {
            desk: vec![0; W * H],
            pool: vec![0.0; W * H],
            settled_front: base.clone(),
            settled_back: base.clone(),
            settled_upto: 0,
            front: base.clone(),
            back: base.clone(),
            base,
        }
    }

    /// Desk and lamp pool; rebuilt only when the lamp moves.
    pub fn light(&mut self, lamp: &Lamp) {
        let (px, py) = lamp.pool;
        let r2 = 430.0f64 * 430.0;
        for y in 0..H {
            for x in 0..W {
                let d2 = (x as f64 - px).powi(2) + ((y as f64 - py) * 1.25).powi(2);
                let pool = (1.0 / (1.0 + d2 / r2)).powf(1.6) as f32;
                self.pool[y * W + x] = pool;
                let grain = 0.94 + 0.08 * vnoise(x as f32 / 160.0, y as f32 / 14.0) + 0.04 * (hash(x as u32, y as u32) - 0.5);
                let c: Rgb = std::array::from_fn(|i| DESK[i] * grain * (FILL[i] * 0.5 + LAMP[i] * pool * 1.15));
                self.desk[y * W + x] = pack(c);
            }
        }
    }

    /// Redraw the crease drawing on both sides of the paper. Ink darkness says
    /// how recent a crease is (see `ink_alpha`). The back shows the ink through
    /// the paper, faintly.
    pub fn ink(&mut self, creases: &[Crease], latest: u32) {
        let settle_before = latest.saturating_sub(SETTLE_AGE);
        if creases.is_empty() || settle_before < self.settled_upto {
            // A new sheet (or an older one loaded): start the settled layer over.
            self.settled_front.copy_from_slice(&self.base);
            self.settled_back.copy_from_slice(&self.base);
            self.settled_upto = 0;
        }
        for c in creases.iter().filter(|c| c.born >= self.settled_upto && c.born < settle_before) {
            stroke(&mut self.settled_front, &mut self.settled_back, c, INK_FLOOR);
        }
        self.settled_upto = self.settled_upto.max(settle_before);
        self.front.copy_from_slice(&self.settled_front);
        self.back.copy_from_slice(&self.settled_back);
        let mut recent: Vec<&Crease> = creases.iter().filter(|c| c.born >= settle_before).collect();
        recent.sort_by_key(|c| c.born);
        for c in recent {
            stroke(&mut self.front, &mut self.back, c, ink_alpha(latest.saturating_sub(c.born)));
        }
    }

    /// Paint one facet with its texture, lit by the lamp.
    pub fn facet(&self, fb: &mut [u32], f: &Facet, cam: &Cam, lamp: &Lamp, dim: f32) {
        let scr: Option<Vec<(f64, f64)>> = f.poly.iter().map(|&p| cam.project(f.at(p))).collect();
        let Some(scr) = scr else { return };
        let eye = cam.world_eye();
        let mut n = norm3(f.normal());
        let o = f.at(f.poly[0]);
        let to_eye = [eye[0] - o[0], eye[1] - o[1], eye[2] - o[2]];
        let front = dot3(n, to_eye) > 0.0;
        if !front {
            n = [-n[0], -n[1], -n[2]];
        }
        let tex = if front { &self.front } else { &self.back };
        // Wrapped diffuse: paper is thin and catches bounce, so a face turned
        // away from the lamp still gets some of it instead of going black.
        let diffuse = ((dot3(n, lamp.dir) + 0.45) / 1.45).max(0.0) as f32;
        let amb: Rgb = std::array::from_fn(|i| FILL[i] * 0.95 * dim);
        let lit: Rgb = std::array::from_fn(|i| LAMP[i] * diffuse * 1.05 * dim);

        // Screen -> paper (u, v): invert the homography paper -> screen.
        let c0 = cam.to_cam(f.origin);
        let cu = cam.to_cam([f.origin[0] + f.du[0], f.origin[1] + f.du[1], f.origin[2] + f.du[2]]);
        let cv = cam.to_cam([f.origin[0] + f.dv[0], f.origin[1] + f.dv[1], f.origin[2] + f.dv[2]]);
        let (cu, cv) = ([cu[0] - c0[0], cu[1] - c0[1], cu[2] - c0[2]], [cv[0] - c0[0], cv[1] - c0[1], cv[2] - c0[2]]);
        let (fo, cx, cy) = (cam.focal, cam.cx, cam.cy);
        let m = [
            [fo * cu[0] + cx * cu[2], fo * cv[0] + cx * cv[2], fo * c0[0] + cx * c0[2]],
            [-fo * cu[1] + cy * cu[2], -fo * cv[1] + cy * cv[2], -fo * c0[1] + cy * c0[2]],
            [cu[2], cv[2], c0[2]],
        ];
        let Some(inv) = inv3(m) else { return };
        let ts = TEX as f64;
        let pool = &self.pool;
        fill_convex(&scr, |x, y| {
            let (xf, yf) = (x as f64 + 0.5, y as f64 + 0.5);
            let w = inv[2][0] * xf + inv[2][1] * yf + inv[2][2];
            let u = (inv[0][0] * xf + inv[0][1] * yf + inv[0][2]) / w;
            let v = (inv[1][0] * xf + inv[1][1] * yf + inv[1][2]) / w;
            let tx = ((u * ts) as isize).clamp(0, TEX as isize - 1) as usize;
            let ty = (((1.0 - v) * ts) as isize).clamp(0, TEX as isize - 1) as usize;
            let t = unpack(tex[ty * TEX + tx]);
            let p = 0.35 + 0.65 * pool[y * W + x];
            fb[y * W + x] = pack(std::array::from_fn(|i| t[i] * (amb[i] + lit[i] * p)));
        });
    }

    /// Darken whatever is under a world-space polygon cast along the lamp ray
    /// onto the plane z = `z0`. Three offsets make a soft edge.
    pub fn shadow(&self, fb: &mut [u32], pts: &[[f64; 3]], z0: f64, cam: &Cam, lamp: &Lamp, strength: f32) {
        let l = lamp.dir;
        for (i, spread) in [0.85, 1.0, 1.18].into_iter().enumerate() {
            let scr: Option<Vec<(f64, f64)>> = pts
                .iter()
                .map(|p| {
                    let h = (p[2] - z0).max(0.0) * spread + 0.004 * (i as f64 + 1.0);
                    cam.project([p[0] - l[0] / l[2] * h, p[1] - l[1] / l[2] * h, z0])
                })
                .collect();
            let Some(scr) = scr else { continue };
            let hull = hull2(&scr);
            let k = 1.0 - strength / 3.0;
            fill_convex(&hull, |x, y| {
                let p = unpack(fb[y * W + x]);
                fb[y * W + x] = pack([p[0] * k, p[1] * k, p[2] * k]);
            });
        }
    }

    /// The paper's cut edge, a thin line a little darker than the paper.
    pub fn outline(&self, fb: &mut [u32], f: &Facet, cam: &Cam, alpha: f32) {
        let scr: Option<Vec<(f64, f64)>> = f.poly.iter().map(|&p| cam.project(f.at(p))).collect();
        let Some(scr) = scr else { return };
        for i in 0..scr.len() {
            aa_line(scr[i], scr[(i + 1) % scr.len()], 1.1, W, H, |x, y, cov, _| {
                let p = unpack(fb[y * W + x]);
                let t = cov * alpha;
                fb[y * W + x] = pack(std::array::from_fn(|j| p[j] * (1.0 - t) + EDGE[j] * p[j].max(0.2) * t));
            });
        }
    }
}

fn stroke(front: &mut [u32], back: &mut [u32], c: &Crease, alpha: f32) {
    let s = TEX as f64;
    let (a, b) = ((c.a.x * s, (1.0 - c.a.y) * s), (c.b.x * s, (1.0 - c.b.y) * s));
    let kind = c.kind;
    for (tex, k) in [(front, 1.0f32), (back, 0.22)] {
        aa_line(a, b, 2.2, TEX, TEX, |x, y, cov, along| {
            if inked(kind, along) {
                let i = y * TEX + x;
                let p = unpack(tex[i]);
                let t = alpha * k * cov;
                tex[i] = pack(std::array::from_fn(|j| p[j] * (1.0 - t) + INK[j] * t));
            }
        });
    }
}

fn hull2(p: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let v: Vec<V2> = p.iter().map(|&(x, y)| crate::geom::v2(x, y)).collect();
    crate::geom::hull(&v).into_iter().map(|q| (q.x, q.y)).collect()
}

fn inv3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c = |r1: usize, c1: usize, r2: usize, c2: usize| m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1];
    let det = m[0][0] * c(1, 1, 2, 2) - m[0][1] * c(1, 0, 2, 2) + m[0][2] * c(1, 0, 2, 1);
    if det.abs() < 1e-12 {
        return None;
    }
    let k = 1.0 / det;
    Some([
        [c(1, 1, 2, 2) * k, -c(0, 1, 2, 2) * k, c(0, 1, 1, 2) * k],
        [-c(1, 0, 2, 2) * k, c(0, 0, 2, 2) * k, -c(0, 0, 1, 2) * k],
        [c(1, 0, 2, 1) * k, -c(0, 0, 2, 1) * k, c(0, 0, 1, 1) * k],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_down_camera_centres_the_sheet() {
        let cam = Cam::framed(0.0, 0.0, [0.0, 0.0], 1.0);
        let (x, y) = cam.project([0.0, 0.0, 0.0]).unwrap();
        assert!((x - W as f64 / 2.0).abs() < 1e-9 && (y - H as f64 / 2.0).abs() < 1e-9);
        let (_, top) = cam.project([0.0, 0.5, 0.0]).unwrap();
        let (_, bot) = cam.project([0.0, -0.5, 0.0]).unwrap();
        assert!(top < bot, "paper +y is up the screen");
        assert!((bot - top - 590.0).abs() < 1.0, "the sheet is 590 px tall in the diagram view");
    }

    #[test]
    fn framed_camera_eye_and_target() {
        let cam = Cam::framed(0.5, -0.3, [0.2, -0.1], 1.4);
        let e = cam.to_cam(cam.world_eye());
        assert!(e.iter().all(|v| v.abs() < 1e-9), "eye maps to the camera origin: {e:?}");
        let (x, y) = cam.project([0.2, -0.1, 0.0]).unwrap();
        assert!((x - W as f64 / 2.0).abs() < 1e-6 && (y - H as f64 / 2.0).abs() < 1e-6, "target is centred");
    }

    #[test]
    fn tilt_makes_the_far_edge_smaller() {
        let cam = Cam::framed(0.6, 0.0, [0.0, 0.0], 1.0);
        let w = |y: f64| cam.project([0.5, y, 0.0]).unwrap().0 - cam.project([-0.5, y, 0.0]).unwrap().0;
        assert!(w(0.5) < w(-0.5));
    }

    #[test]
    fn settled_layer_matches_a_full_redraw() {
        use crate::geom::v2;
        let mk = |born: u32, y: f64| Crease { a: v2(0.0, y), b: v2(1.0, y + 0.1), kind: Kind::Valley, born };
        let creases: Vec<Crease> = (0..120).map(|i| mk(i, (i as f64 * 0.37) % 0.85)).collect();
        // Ink fold by fold (as the app does), then once from scratch: same result.
        let mut a = Renderer::new();
        for n in 1..=creases.len() {
            a.ink(&creases[..n], n as u32 - 1);
        }
        let mut b = Renderer::new();
        b.ink(&creases, creases.len() as u32 - 1);
        let diff = a.front.iter().zip(&b.front).filter(|(x, y)| x != y).count();
        assert!(diff == 0, "{diff} texels differ between incremental and full inking");
        assert!(ink_alpha(0) > ink_alpha(10) && ink_alpha(10) > ink_alpha(47));
        assert_eq!(ink_alpha(48), INK_FLOOR);
        assert!((ink_alpha(47) - INK_FLOOR) < 0.02, "no visible step at the settle age");
    }

    #[test]
    fn homography_inverse() {
        let m = [[2.0, 0.5, 1.0], [0.1, 3.0, -2.0], [0.01, 0.02, 1.0]];
        let i = inv3(m).unwrap();
        for r in 0..3 {
            for c in 0..3 {
                let s: f64 = (0..3).map(|k| m[r][k] * i[k][c]).sum();
                assert!((s - if r == c { 1.0 } else { 0.0 }).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn line_covers_its_length_and_dashes_skip() {
        let mut hits = 0;
        aa_line((10.0, 10.0), (110.0, 10.0), 2.0, 200, 50, |_, _, cov, _| {
            if cov > 0.5 {
                hits += 1;
            }
        });
        assert!((180..=230).contains(&hits), "{hits}");
        let on = (0..220).filter(|&s| inked(Kind::Valley, s as f64)).count();
        assert!(on > 100 && on < 160, "valley dashes cover about 60%: {on}");
        let on_m = (0..280).filter(|&s| inked(Kind::Mountain, s as f64)).count();
        assert!(on_m != on, "mountain and valley differ");
    }
}
