//! Software renderer: a grey cutting mat under one lamp, and the sheet.
//!
//! Colours come from the subject, not a palette: white paper, a grey mat with
//! its printed grid, a lamp a little warmer than daylight, neutral fill in the
//! shadows, graphite ink. The paper's crease drawing lives in a texture in paper coordinates,
//! so it folds with the paper and is mapped onto every facet in perspective.

use crate::geom::V2;
use crate::paper::{Crease, Kind};

/// The Brick's screen; anything else is passed in (or read from SDL).
pub const DEFAULT_SIZE: (usize, usize) = (1024, 768);
pub const TEX: usize = 1024;

pub type Rgb = [f32; 3];

const PAPER: Rgb = [0.975, 0.972, 0.962];
const INK: Rgb = [0.17, 0.165, 0.19];
/// The second pen: folds a person chose are marked in red pencil, the way a
/// folder marks a diagram by hand.
const HAND: Rgb = [0.58, 0.13, 0.11];
/// A grey self-healing cutting mat and its printed grid.
const MAT: Rgb = [0.40, 0.41, 0.42];
const MAT_LINE: Rgb = [0.80, 0.81, 0.82];
/// Grid spacing in sheet widths: a 15 cm sheet on a 1 cm grid, heavier every 5.
const GRID_MINOR: f64 = 1.0 / 15.0;
const GRID_MAJOR: f64 = 5.0 / 15.0;
/// Where the mat's grid sits under the sheet: not on its edges, as it would be by chance.
const GRID_OFFSET: [f64; 2] = [0.031, 0.047];
const LAMP: Rgb = [1.0, 0.95, 0.88];
/// The room's fill: near neutral, so paper in shadow reads as grey paper.
const FILL: Rgb = [0.36, 0.36, 0.37];
const EDGE: Rgb = [0.56, 0.56, 0.56];

/// Soft shoulder above 0.8 so the lamp's hot spot on white paper rolls off
/// instead of clipping flat.
#[inline]
fn shoulder(c: Rgb) -> Rgb {
    std::array::from_fn(|i| {
        let v = c[i];
        if v <= 0.8 { v } else { 0.8 + (v - 0.8) / (1.0 + (v - 0.8) / 0.2) }
    })
}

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
    /// The screen it draws to.
    pub w: usize,
    pub h: usize,
}

impl Cam {
    /// At zoom 1 the sheet seen straight down fills 77% of the screen height.
    pub fn framed(tilt: f64, yaw: f64, target: [f64; 2], zoom: f64, w: usize, h: usize) -> Cam {
        let dist = 3.2;
        Cam { tilt, yaw, dist, focal: 0.768 * h as f64 * dist * zoom, cx: w as f64 * 0.5, cy: h as f64 * 0.5, target, w, h }
    }
    /// Same view, as bits, for telling whether anything moved. Adding 0.0
    /// turns -0.0 into 0.0, so equal views always give equal keys.
    pub fn key(&self) -> [u64; 7] {
        let b = |v: f64| (v + 0.0).to_bits();
        [
            b(self.tilt),
            b(self.yaw),
            b(self.focal),
            b(self.target[0]),
            b(self.target[1]),
            self.w as u64,
            self.h as u64,
        ]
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

/// Fill a convex polygon calling `f(y, first_x, last_x, row)` with that
/// screen row, spread across threads by rows when the polygon is big enough
/// for that to pay (starting threads costs more than a small piece does).
fn par_spans(fb: &mut [u32], w: usize, h: usize, pts: &[(f64, f64)], f: impl Fn(usize, usize, usize, &mut [u32]) + Sync) {
    let mut spans: Vec<(usize, usize, usize)> = Vec::new();
    fill_spans(pts, w, h, |y, xa, xb| spans.push((y, xa, xb)));
    let Some(&(y0, _, _)) = spans.first() else { return };
    let y1 = spans.last().unwrap().0 + 1;
    let area: usize = spans.iter().map(|s| s.2 - s.1 + 1).sum();
    let threads = if area < 40_000 { 1 } else { threads() };
    if threads == 1 {
        for &(y, xa, xb) in &spans {
            f(y, xa, xb, &mut fb[y * w..(y + 1) * w]);
        }
        return;
    }
    let rows = (y1 - y0).div_ceil(threads);
    let (spans, f) = (&spans, &f);
    std::thread::scope(|sc| {
        for (bi, chunk) in fb[y0 * w..y1 * w].chunks_mut(rows * w).enumerate() {
            sc.spawn(move || {
                let ys = y0 + bi * rows;
                let ye = ys + chunk.len() / w;
                for &(y, xa, xb) in spans.iter().filter(|s| s.0 >= ys && s.0 < ye) {
                    f(y, xa, xb, &mut chunk[(y - ys) * w..(y - ys + 1) * w]);
                }
            });
        }
    });
}

/// Fill a convex screen polygon one row at a time: `f(y, first_x, last_x)`.
fn fill_spans(pts: &[(f64, f64)], w: usize, h: usize, mut f: impl FnMut(usize, usize, usize)) {
    if pts.len() < 3 {
        return;
    }
    let ymin = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min).max(0.0);
    let ymax = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max).min(h as f64);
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
        let xb = ((xr - 0.5).floor() as i64).min(w as i64 - 1);
        if xa <= xb {
            f(y as usize, xa as usize, xb as usize);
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
    pub w: usize,
    pub h: usize,
    pool: Vec<f32>,
    /// The mat's colour at each pixel, plain and under a grid line, lit by the
    /// lamp. Lighting doesn't depend on the camera, so these change only when
    /// the lamp does, and drawing the mat is mostly copying.
    mat_plain: Vec<u32>,
    mat_line: Vec<u32>,
    inker: Inker,
    /// The paper's two sides as drawn on screen.
    pub front: Vec<u32>,
    pub back: Vec<u32>,
}

/// Ink darkness by age in folds: newest darkest, then gone. What stays is the
/// crease itself, pressed into the paper as relief (see `relief`): sharp when
/// new, easing with the ink to a faint level. Folds that recur (midlines,
/// diagonals) build that up to a ceiling and read as worn creases.
pub const INK_NEW: f32 = 0.80;
const INK_TAU: f32 = 12.0;
/// Past this age a crease carries no ink (exp(-4) of it is left), and its
/// relief has settled.
const INK_AGE: u32 = 48;
/// How much of its relief a settled crease keeps.
const RELIEF_FLOOR: f32 = 0.5;
/// The most settled relief may darken the paper, however many creases cross.
const RELIEF_MAX: f32 = 0.16;
/// How far the paper's fibre mottles it.
const FIBRE: f32 = 0.012;

fn ink_alpha(age: u32) -> f32 {
    if age >= INK_AGE { 0.0 } else { INK_NEW * (-(age as f32) / INK_TAU).exp() }
}

/// How much relief a crease has left: all of it new, then down to the floor.
fn relief_amount(age: u32) -> f32 {
    RELIEF_FLOOR + (1.0 - RELIEF_FLOOR) * ink_alpha(age) / INK_NEW
}

impl Renderer {
    pub fn new(w: usize, h: usize) -> Renderer {
        let mut base = vec![0u32; TEX * TEX];
        for y in 0..TEX {
            for x in 0..TEX {
                // Fibre: soft low-frequency mottling plus fine grain.
                let n = 0.6 * vnoise(x as f32 / 90.0, y as f32 / 90.0) + 0.4 * vnoise(x as f32 / 7.0, y as f32 / 3.5);
                let k = 1.0 - FIBRE / 2.0 + FIBRE * n;
                base[y * TEX + x] = pack([PAPER[0] * k, PAPER[1] * k, PAPER[2] * k]);
            }
        }
        Renderer {
            w,
            h,
            pool: vec![0.0; w * h],
            mat_plain: vec![0; w * h],
            mat_line: vec![0; w * h],
            inker: Inker::new(base.clone()),
            front: base.clone(),
            back: base,
        }
    }

    /// The plain paper, for starting a background inker.
    pub fn paper(&self) -> Vec<u32> {
        self.inker.base.clone()
    }

    /// Take finished textures from a background inker.
    pub fn set_ink(&mut self, front: Vec<u32>, back: Vec<u32>) {
        self.front = front;
        self.back = back;
    }

    /// The lamp pool on screen; rebuilt only when the lamp moves.
    pub fn light(&mut self, lamp: &Lamp) {
        let (px, py) = lamp.pool;
        let (w, h) = (self.w, self.h);
        let r2 = (0.56 * h as f64).powi(2);
        for y in 0..h {
            for x in 0..w {
                let d2 = (x as f64 - px).powi(2) + ((y as f64 - py) * 1.25).powi(2);
                self.pool[y * w + x] = (1.0 / (1.0 + d2 / r2)).powf(1.6) as f32;
            }
        }
        let up = ((lamp.dir[2] + 0.45) / 1.45) as f32;
        let amb: Rgb = std::array::from_fn(|k| FILL[k] * 0.95);
        let lit: Rgb = std::array::from_fn(|k| LAMP[k] * up * 1.05);
        for (i, &pool) in self.pool.iter().enumerate() {
            let p = 0.35 + 0.65 * pool;
            let light: Rgb = std::array::from_fn(|k| amb[k] + lit[k] * p);
            self.mat_plain[i] = pack(shoulder(std::array::from_fn(|k| MAT[k] * light[k])));
            self.mat_line[i] = pack(shoulder(std::array::from_fn(|k| MAT_LINE[k] * light[k])));
        }
    }

    /// The cutting mat: the desk plane z = 0 in perspective, with its grid
    /// drawn per pixel so lines stay one pixel sharp at any distance. Fine lines
    /// fade out where they would crowd closer than a few pixels. Rows are split
    /// across the cores (the Brick has four).
    pub fn mat(&self, fb: &mut [u32], cam: &Cam, lamp: &Lamp) {
        let c0 = cam.to_cam([0.0, 0.0, 0.0]);
        let cx1 = cam.to_cam([1.0, 0.0, 0.0]);
        let cy1 = cam.to_cam([0.0, 1.0, 0.0]);
        let cu = [cx1[0] - c0[0], cx1[1] - c0[1], cx1[2] - c0[2]];
        let cv = [cy1[0] - c0[0], cy1[1] - c0[1], cy1[2] - c0[2]];
        let (fo, ccx, ccy) = (cam.focal, cam.cx, cam.cy);
        let m = [
            [fo * cu[0] + ccx * cu[2], fo * cv[0] + ccx * cv[2], fo * c0[0] + ccx * c0[2]],
            [-fo * cu[1] + ccy * cu[2], -fo * cv[1] + ccy * cv[2], -fo * c0[1] + ccy * c0[2]],
            [cu[2], cv[2], c0[2]],
        ];
        let Some(i) = inv3(m) else { return };
        let _ = lamp; // lighting is baked into mat_plain/mat_line by `light`
        let threads = threads();
        let (sw, sh) = (self.w, self.h);
        let rows = sh.div_ceil(threads);
        let (plain, line) = (&self.mat_plain, &self.mat_line);
        // Exact mat coordinates every BLOCK pixels, linear in between: over 16
        // pixels the perspective error is a small fraction of a pixel.
        const BLOCK: usize = 16;
        let (inv_minor, inv_major) = (1.0 / GRID_MINOR, 1.0 / GRID_MAJOR);
        // Mat coordinates (and the homogeneous w) at the centre of pixel (x, y).
        let at = move |x: f64, y: f64| -> Option<(f64, f64, f64)> {
            let w = i[2][0] * x + i[2][1] * y + i[2][2];
            (w > 1e-9).then(|| ((i[0][0] * x + i[0][1] * y + i[0][2]) / w, (i[1][0] * x + i[1][1] * y + i[1][2]) / w, w))
        };
        std::thread::scope(|sc| {
            for (chunk_i, chunk) in fb.chunks_mut(rows * sw).enumerate() {
                sc.spawn(move || {
                    for (r, row) in chunk.chunks_mut(sw).enumerate() {
                        let y = chunk_i * rows + r;
                        let yf = y as f64 + 0.5;
                        let (prow, lrow) = (&plain[y * sw..(y + 1) * sw], &line[y * sw..(y + 1) * sw]);
                        row.copy_from_slice(prow);
                        let mut x0 = 0;
                        while x0 < sw {
                            let x1 = (x0 + BLOCK).min(sw);
                            let (Some((gx0, gy0, w0)), Some((gx1, gy1, _))) =
                                (at(x0 as f64 + 0.5, yf), at(x1 as f64 + 0.5, yf))
                            else {
                                x0 = x1;
                                continue;
                            };
                            // World units per pixel across each family of lines.
                            let iw = 1.0 / w0;
                            let fx = ((i[0][0] - gx0 * i[2][0]) * iw).hypot((i[0][1] - gx0 * i[2][1]) * iw).max(1e-9);
                            let fy = ((i[1][0] - gy0 * i[2][0]) * iw).hypot((i[1][1] - gy0 * i[2][1]) * iw).max(1e-9);
                            let worst = fx.max(fy);
                            let fade_minor = ((GRID_MINOR / worst - 5.0) / 7.0).clamp(0.0, 1.0) as f32 * 0.30;
                            let fade_major = ((GRID_MAJOR / worst - 4.0) / 6.0).clamp(0.0, 1.0) as f32 * 0.55;
                            if fade_minor > 0.0 || fade_major > 0.0 {
                                let (kxn, kyn, kxj, kyj) =
                                    (GRID_MINOR / fx, GRID_MINOR / fy, GRID_MAJOR / fx, GRID_MAJOR / fy);
                                let step = 1.0 / (x1 - x0) as f64;
                                let (dx, dy) = ((gx1 - gx0) * step, (gy1 - gy0) * step);
                                let (mut ux, mut uy) = (gx0 + GRID_OFFSET[0], gy0 + GRID_OFFSET[1]);
                                for x in x0..x1 {
                                    let mut t = 0.0f32;
                                    if fade_minor > 0.0 {
                                        t = cov(ux * inv_minor, kxn, 0.5).max(cov(uy * inv_minor, kyn, 0.5)) * fade_minor;
                                    }
                                    if fade_major > 0.0 {
                                        t = t.max(cov(ux * inv_major, kxj, 0.65).max(cov(uy * inv_major, kyj, 0.65)) * fade_major);
                                    }
                                    if t > 0.004 {
                                        row[x] = mix(prow[x], lrow[x], t);
                                    }
                                    ux += dx;
                                    uy += dy;
                                }
                            }
                            x0 = x1;
                        }
                    }
                });
            }
        });
    }

    /// Ink here and now (headless checks and tests; the live app inks on a
    /// thread with `spawn_inker`).
    pub fn ink(&mut self, creases: &[Crease], latest: u32) {
        self.inker.ink(creases, latest);
        std::mem::swap(&mut self.front, &mut self.inker.front);
        std::mem::swap(&mut self.back, &mut self.inker.back);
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
        let (sw, sh) = (self.w, self.h);
        let pool = &self.pool;
        // Paper (u, v) at the centre of pixel (x, y), in texels.
        let at = |x: f64, y: f64| -> (f64, f64) {
            let w = inv[2][0] * x + inv[2][1] * y + inv[2][2];
            ((inv[0][0] * x + inv[0][1] * y + inv[0][2]) / w * ts, (1.0 - (inv[1][0] * x + inv[1][1] * y + inv[1][2]) / w) * ts)
        };
        let max = (TEX - 1) as f64;
        // Exact texel positions every 16 pixels, linear in between (as in `mat`).
        const BLOCK: usize = 16;
        par_spans(fb, sw, sh, &scr, |y, xa, xb, row| {
            let yf = y as f64 + 0.5;
            let prow = &pool[y * sw..(y + 1) * sw];
            let mut x0 = xa;
            while x0 <= xb {
                let x1 = (x0 + BLOCK).min(xb + 1);
                let (u0, v0) = at(x0 as f64 + 0.5, yf);
                let (u1, v1) = at(x1 as f64 + 0.5, yf);
                let k = 1.0 / (x1 - x0) as f64;
                let (du, dv) = ((u1 - u0) * k, (v1 - v0) * k);
                let (mut u, mut v) = (u0, v0);
                for x in x0..x1 {
                    let tx = u.clamp(0.0, max) as usize;
                    let ty = v.clamp(0.0, max) as usize;
                    let t = unpack(tex[ty * TEX + tx]);
                    let p = 0.35 + 0.65 * prow[x];
                    row[x] = pack(shoulder([
                        t[0] * (amb[0] + lit[0] * p),
                        t[1] * (amb[1] + lit[1] * p),
                        t[2] * (amb[2] + lit[2] * p),
                    ]));
                    u += du;
                    v += dv;
                }
                x0 = x1;
            }
        });
    }

    /// Darken whatever is under a world-space polygon cast along the lamp ray
    /// onto the plane z = `z0`. The shadow is cast twice, from a smaller and a
    /// larger lamp spread; between the two outlines it fades out smoothly, so
    /// the edge is crisp where the paper touches down and soft where it is
    /// held high.
    pub fn shadow(&self, fb: &mut [u32], pts: &[[f64; 3]], z0: f64, cam: &Cam, lamp: &Lamp, strength: f32) {
        let l = lamp.dir;
        let cast = |spread: f64, lift: f64| -> Option<Vec<(f64, f64)>> {
            pts.iter()
                .map(|p| {
                    let h = (p[2] - z0).max(0.0) * spread + lift;
                    cam.project([p[0] - l[0] / l[2] * h, p[1] - l[1] / l[2] * h, z0])
                })
                .collect()
        };
        let (Some(inner), Some(mut outer)) = (cast(0.78, 0.002), cast(1.3, 0.011)) else { return };
        let inner = hull2(&inner);
        outer.extend_from_slice(&inner);
        let outer = hull2(&outer);
        let (Some(ei), Some(eo)) = (edges(&inner), edges(&outer)) else { return };
        // The core matches three stacked passes of strength / 3.
        let core = 1.0 - (1.0 - strength as f64 / 3.0).powi(3);
        let dark = (256.0 * (1.0 - core)) as u32;
        // Inside the inner outline the shadow is flat: those pixels skip the
        // distance work (most of a large shadow on the uConsole).
        let mut solid = vec![(1usize, 0usize); self.h];
        fill_spans(&inner, self.w, self.h, |y, xa, xb| solid[y] = (xa, xb));
        let mul = |c: u32, k: u32| ((((c >> 16) & 255) * k >> 8) << 16) | ((((c >> 8) & 255) * k >> 8) << 8) | ((c & 255) * k >> 8);
        par_spans(fb, self.w, self.h, &outer, |y, xa, xb, row| {
            let yc = y as f64 + 0.5;
            let (sa, sb) = solid[y];
            for (x, p) in row.iter_mut().enumerate().take(xb + 1).skip(xa) {
                if x >= sa && x <= sb {
                    *p = mul(*p, dark);
                    continue;
                }
                let q = (x as f64 + 0.5, yc);
                let d_out = depth(&eo, q).max(0.0);
                let d_in = (-depth(&ei, q)).max(0.0);
                let s = d_out / (d_out + d_in + 1e-9);
                let s = s * s * (3.0 - 2.0 * s);
                *p = mul(*p, (256.0 * (1.0 - core * s)) as u32);
            }
        });
    }

    /// A candidate fold line drawn over the paper while a person chooses: the
    /// selected one in red pencil, solid; the others in faint graphite dashes.
    pub fn guide(&self, fb: &mut [u32], a: (f64, f64), b: (f64, f64), selected: bool) {
        let (ink, alpha, width) = if selected { (HAND, 0.9f32, 2.0) } else { (INK, 0.45f32, 1.3) };
        let sw = self.w;
        aa_line(a, b, width, sw, self.h, |x, y, cov, along| {
            if selected || along.rem_euclid(14.0) < 8.0 {
                let p = unpack(fb[y * sw + x]);
                let t = cov * alpha;
                fb[y * sw + x] = pack(std::array::from_fn(|j| p[j] * (1.0 - t) + ink[j] * t));
            }
        });
    }

    /// The paper's cut edge, a thin line a little darker than the paper.
    pub fn outline(&self, fb: &mut [u32], f: &Facet, cam: &Cam, alpha: f32) {
        let scr: Option<Vec<(f64, f64)>> = f.poly.iter().map(|&p| cam.project(f.at(p))).collect();
        let Some(scr) = scr else { return };
        for i in 0..scr.len() {
            let sw = self.w;
            aa_line(scr[i], scr[(i + 1) % scr.len()], 1.1, sw, self.h, |x, y, cov, _| {
                let p = unpack(fb[y * sw + x]);
                let t = cov * alpha;
                fb[y * sw + x] = pack(std::array::from_fn(|j| p[j] * (1.0 - t) + EDGE[j] * p[j].max(0.2) * t));
            });
        }
    }
}

/// Draws the crease ink into the paper textures. Kept apart from the renderer
/// so the live app can run it on its own thread: inking a fold takes long
/// enough on the Brick to show as a stutter.
pub struct Inker {
    base: Vec<u32>,
    /// Base paper plus the settled relief of every old crease, drawn once.
    /// Only recent creases are redrawn when a fold lands.
    settled_front: Vec<u32>,
    settled_back: Vec<u32>,
    /// How many creases are settled; how many there were last time, and the
    /// latest fold then: a sheet with less history is a different sheet.
    settled: usize,
    seen: usize,
    latest: u32,
    pub front: Vec<u32>,
    pub back: Vec<u32>,
}

impl Inker {
    pub fn new(base: Vec<u32>) -> Inker {
        Inker {
            settled_front: base.clone(),
            settled_back: base.clone(),
            settled: 0,
            seen: 0,
            latest: 0,
            front: base.clone(),
            back: base.clone(),
            base,
        }
    }

    /// Redraw the crease drawing on both sides of the paper. Every crease stays
    /// as relief; how sharp that is, and how dark the ink, says how recent it is
    /// (see `ink_alpha`). The back shows the ink through the paper, faintly.
    pub fn ink(&mut self, creases: &[Crease], latest: u32) {
        if creases.len() < self.seen || latest < self.latest {
            // A new sheet (or an older one loaded): start over on plain paper.
            self.settled_front.copy_from_slice(&self.base);
            self.settled_back.copy_from_slice(&self.base);
            self.settled = 0;
        }
        self.seen = creases.len();
        self.latest = latest;
        let age = |c: &Crease| latest.saturating_sub(c.born);
        while let Some(c) = creases.get(self.settled).filter(|c| age(c) >= INK_AGE) {
            relief(&mut self.settled_front, &mut self.settled_back, c, RELIEF_FLOOR, Some(&self.base));
            self.settled += 1;
        }
        self.front.copy_from_slice(&self.settled_front);
        self.back.copy_from_slice(&self.settled_back);
        let mut recent: Vec<&Crease> = creases[self.settled..].iter().collect();
        recent.sort_by_key(|c| c.born);
        for c in &recent {
            relief(&mut self.front, &mut self.back, c, relief_amount(age(c)), None);
        }
        for c in recent {
            stroke(&mut self.front, &mut self.back, c, ink_alpha(age(c)));
        }
    }
}

/// A thread that inks in the background: send it (creases, latest fold),
/// receive the two finished sides. Jobs queue; each answer is complete.
pub fn spawn_inker(base: Vec<u32>) -> (std::sync::mpsc::Sender<(Vec<Crease>, u32)>, std::sync::mpsc::Receiver<(Vec<u32>, Vec<u32>)>) {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<(Vec<Crease>, u32)>();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut inker = Inker::new(base);
        for (creases, latest) in job_rx {
            inker.ink(&creases, latest);
            if done_tx.send((inker.front.clone(), inker.back.clone())).is_err() {
                break;
            }
        }
    });
    (job_tx, done_rx)
}

/// A crease pressed into the paper: a fine lit edge and a shadowed edge either
/// side of the line. Mountains are ridges, valleys grooves; from the back each
/// is the other. Light comes from the upper left of the sheet. `amount` scales
/// it; given the plain paper, it darkens that by at most RELIEF_MAX in all.
fn relief(front: &mut [u32], back: &mut [u32], c: &Crease, amount: f32, plain: Option<&[u32]>) {
    let s = TEX as f64;
    let (a, b) = ((c.a.x * s, (1.0 - c.a.y) * s), (c.b.x * s, (1.0 - c.b.y) * s));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-9);
    let (nx, ny) = (-dy / len, dx / len);
    // Which side of the line faces the light (texture y runs down the sheet).
    let lit_side = if nx * -0.6 + ny * -0.8 > 0.0 { 1.0 } else { -1.0 };
    let ridge_front = c.kind == Kind::Mountain;
    for (tex, ridge) in [(front, ridge_front), (back, !ridge_front)] {
        for (side, bright) in [(lit_side, ridge), (-lit_side, !ridge)] {
            let o = (nx * 0.9 * side, ny * 0.9 * side);
            let (pa, pb) = ((a.0 + o.0, a.1 + o.1), (b.0 + o.0, b.1 + o.1));
            aa_line(pa, pb, 1.2, TEX, TEX, |x, y, cov, _| {
                let i = y * TEX + x;
                let p = unpack(tex[i]);
                tex[i] = if bright {
                    let t = 0.14 * amount * cov;
                    pack(std::array::from_fn(|j| p[j] + (1.0 - p[j]) * t))
                } else {
                    let room = plain.map_or(1.0, |base| {
                        let dark = 1.0 - p[1] / unpack(base[i])[1];
                        (1.0 - dark / RELIEF_MAX).clamp(0.0, 1.0)
                    });
                    let t = 0.08 * amount * cov * room;
                    pack(std::array::from_fn(|j| p[j] * (1.0 - t)))
                };
            });
        }
    }
}

fn stroke(front: &mut [u32], back: &mut [u32], c: &Crease, alpha: f32) {
    let s = TEX as f64;
    let (a, b) = ((c.a.x * s, (1.0 - c.a.y) * s), (c.b.x * s, (1.0 - c.b.y) * s));
    let kind = c.kind;
    let ink = if c.by_hand { HAND } else { INK };
    for (tex, k) in [(front, 1.0f32), (back, 0.22)] {
        aa_line(a, b, 2.2, TEX, TEX, |x, y, cov, along| {
            if inked(kind, along) {
                let i = y * TEX + x;
                let p = unpack(tex[i]);
                let t = alpha * k * cov;
                tex[i] = pack(std::array::from_fn(|j| p[j] * (1.0 - t) + ink[j] * t));
            }
        });
    }
}

/// Blend two packed colours: a + (b - a) * t, in integers.
#[inline]
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let k = (t.clamp(0.0, 1.0) * 256.0) as u32;
    let ch = |s: u32| (((a >> s) & 255) * (256 - k) + ((b >> s) & 255) * k) >> 8;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Threads for the mat: one per core up to four, or FOLDBACK_THREADS (to
/// leave cores free on a machine doing other work).
fn threads() -> usize {
    std::env::var("FOLDBACK_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1))
        .clamp(1, 4)
}

/// Coverage of the nearest grid line, given the coordinate in grid cells `t`,
/// pixels per cell `k`, and the line's half-width in pixels.
#[inline]
fn cov(t: f64, k: f64, half: f64) -> f32 {
    let d_px = (t - t.round()).abs() * k;
    (half + 0.5 - d_px).clamp(0.0, 1.0) as f32
}

/// The same in world units: lines every `spacing`, `per_px` world units per pixel.
#[cfg(test)]
fn grid_cov(g: f64, spacing: f64, per_px: f64, half: f64) -> f32 {
    cov(g / spacing, spacing / per_px, half)
}

/// A convex screen polygon as inward edge lines (nx, ny, c): n . p - c is the
/// distance inside past that edge.
fn edges(poly: &[(f64, f64)]) -> Option<Vec<(f64, f64, f64)>> {
    let n = poly.len();
    if n < 3 {
        return None;
    }
    let cen = poly.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 / n as f64, a.1 + p.1 / n as f64));
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-9 {
            continue;
        }
        let (mut nx, mut ny) = (-dy / len, dx / len);
        if nx * (cen.0 - a.0) + ny * (cen.1 - a.1) < 0.0 {
            (nx, ny) = (-nx, -ny);
        }
        out.push((nx, ny, nx * a.0 + ny * a.1));
    }
    (out.len() >= 3).then_some(out)
}

/// How far inside a convex polygon a point is (negative outside; outside a
/// corner this underestimates, which only narrows the fade a little there).
fn depth(edges: &[(f64, f64, f64)], q: (f64, f64)) -> f64 {
    edges.iter().map(|e| e.0 * q.0 + e.1 * q.1 - e.2).fold(f64::INFINITY, f64::min)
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
    const W: usize = DEFAULT_SIZE.0;
    const H: usize = DEFAULT_SIZE.1;

    #[test]
    fn top_down_camera_centres_the_sheet() {
        let cam = Cam::framed(0.0, 0.0, [0.0, 0.0], 1.0, W, H);
        let (x, y) = cam.project([0.0, 0.0, 0.0]).unwrap();
        assert!((x - W as f64 / 2.0).abs() < 1e-9 && (y - H as f64 / 2.0).abs() < 1e-9);
        let (_, top) = cam.project([0.0, 0.5, 0.0]).unwrap();
        let (_, bot) = cam.project([0.0, -0.5, 0.0]).unwrap();
        assert!(top < bot, "paper +y is up the screen");
        assert!((bot - top - 0.768 * H as f64).abs() < 1.0, "the sheet is 77% of the height in the diagram view");
    }

    #[test]
    fn framed_camera_eye_and_target() {
        let cam = Cam::framed(0.5, -0.3, [0.2, -0.1], 1.4, W, H);
        let e = cam.to_cam(cam.world_eye());
        assert!(e.iter().all(|v| v.abs() < 1e-9), "eye maps to the camera origin: {e:?}");
        let (x, y) = cam.project([0.2, -0.1, 0.0]).unwrap();
        assert!((x - W as f64 / 2.0).abs() < 1e-6 && (y - H as f64 / 2.0).abs() < 1e-6, "target is centred");
    }

    #[test]
    fn tilt_makes_the_far_edge_smaller() {
        let cam = Cam::framed(0.6, 0.0, [0.0, 0.0], 1.0, W, H);
        let w = |y: f64| cam.project([0.5, y, 0.0]).unwrap().0 - cam.project([-0.5, y, 0.0]).unwrap().0;
        assert!(w(0.5) < w(-0.5));
    }

    #[test]
    fn settled_layer_matches_a_full_redraw() {
        use crate::geom::v2;
        let mk = |born: u32, y: f64| Crease { a: v2(0.0, y), b: v2(1.0, y + 0.1), kind: Kind::Valley, born, by_hand: false };
        let creases: Vec<Crease> = (0..120).map(|i| mk(i, (i as f64 * 0.37) % 0.85)).collect();
        // Ink fold by fold (as the app does), then once from scratch: same result.
        let mut a = Renderer::new(W, H);
        for n in 1..=creases.len() {
            a.ink(&creases[..n], n as u32 - 1);
        }
        let mut b = Renderer::new(W, H);
        b.ink(&creases, creases.len() as u32 - 1);
        let diff = a.front.iter().zip(&b.front).filter(|(x, y)| x != y).count();
        assert!(diff == 0, "{diff} texels differ between incremental and full inking");
        assert!(ink_alpha(0) > ink_alpha(10) && ink_alpha(10) > ink_alpha(47));
        assert_eq!(ink_alpha(48), 0.0);
        assert!(ink_alpha(47) < 0.02, "no visible step where the ink runs out");
    }

    #[test]
    fn an_old_crease_keeps_its_relief_after_its_ink_is_gone() {
        use crate::geom::v2;
        let c = Crease { a: v2(0.0, 0.3), b: v2(1.0, 0.6), kind: Kind::Valley, born: 0, by_hand: false };
        let mut r = Renderer::new(W, H);
        let (front, back) = (r.front.clone(), r.back.clone());
        r.ink(std::slice::from_ref(&c), INK_AGE);
        let changed = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(x, y)| x != y).count();
        assert!(changed(&r.front, &front) > TEX && changed(&r.back, &back) > TEX, "the crease shows on both sides");
        let mut later = Renderer::new(W, H);
        later.ink(std::slice::from_ref(&c), 5000);
        assert!(later.front == r.front && later.back == r.back, "and stays as it is");
    }

    #[test]
    fn relief_eases_to_a_floor_and_never_piles_up() {
        use crate::geom::v2;
        assert!(relief_amount(0) == 1.0 && relief_amount(10) > relief_amount(40));
        assert_eq!(relief_amount(INK_AGE), RELIEF_FLOOR);
        assert!(relief_amount(INK_AGE - 1) - RELIEF_FLOOR < 0.02, "no visible step where it settles");
        // One fold made 300 times over, and 300 more across it, all long ago.
        let mk = |a, b| Crease { a, b, kind: Kind::Valley, born: 0, by_hand: false };
        let mut creases = vec![mk(v2(0.0, 0.3), v2(1.0, 0.6)); 300];
        creases.extend((0..300).map(|i| mk(v2(i as f64 / 300.0, 0.0), v2(0.5, 1.0))));
        let mut r = Renderer::new(W, H);
        let plain = r.front.clone();
        let darkest = |r: &Renderer| {
            let d = |(&p, &b): (&u32, &u32)| 1.0 - unpack(p)[1] / unpack(b)[1];
            r.front.iter().zip(&plain).map(d).fold(0.0f32, f32::max)
        };
        r.ink(&creases[..1], INK_AGE);
        let one = darkest(&r);
        r.ink(&creases, INK_AGE);
        let many = darkest(&r);
        assert!(one > 0.02, "one old crease still shows: {one}");
        assert!(many > one * 1.5, "a fold that recurs wears in: {one} then {many}");
        assert!(many <= RELIEF_MAX + 0.01, "relief piled up past the ceiling: {many}");
    }

    #[test]
    fn a_new_sheet_starts_without_the_old_relief() {
        use crate::geom::v2;
        let mk = |born: u32, y: f64| Crease { a: v2(0.0, y), b: v2(1.0, 0.5), kind: Kind::Mountain, born, by_hand: false };
        let old: Vec<Crease> = (0..10).map(|i| mk(i, i as f64 / 10.0)).collect();
        // Straight to a one-crease sheet, with no empty sheet inked between.
        let new = [mk(0, 0.95)];
        let mut reused = Renderer::new(W, H);
        reused.ink(&old, 9);
        reused.ink(&new, 0);
        let mut fresh = Renderer::new(W, H);
        fresh.ink(&new, 0);
        assert!(reused.front == fresh.front && reused.back == fresh.back, "old creases left on a new sheet");
        // As many creases as before, but an earlier fold: also a new sheet.
        let mut reused = Renderer::new(W, H);
        reused.ink(&old[9..], 9);
        reused.ink(&new, 0);
        assert!(reused.front == fresh.front && reused.back == fresh.back, "old crease left on a same-sized sheet");
    }

    #[test]
    fn grid_lines_are_sharp_and_sparse() {
        // 0.01 world units per pixel: a line every 1/15 is about 6.7 px apart.
        assert_eq!(grid_cov(0.0, GRID_MINOR, 0.01, 0.5), 1.0, "on the line");
        assert_eq!(grid_cov(GRID_MINOR * 0.5, GRID_MINOR, 0.01, 0.5), 0.0, "between lines");
        assert!(grid_cov(0.01, GRID_MINOR, 0.01, 0.5) < 0.5, "one pixel off is mostly mat");
    }

    #[test]
    fn mat_is_grey_with_a_lighter_grid() {
        let mut r = Renderer::new(W, H);
        let lamp = Lamp { dir: [0.0, 0.0, 1.0], pool: (W as f64 / 2.0, H as f64 / 2.0) };
        r.light(&lamp);
        let mut fb = vec![0u32; W * H];
        r.mat(&mut fb, &Cam::framed(0.0, 0.0, [0.0, 0.0], 1.0, W, H), &lamp);
        let px: Vec<Rgb> = fb.iter().map(|&p| unpack(p)).collect();
        // Grey, lit by a slightly warm lamp: blue stays within 15% of red
        // everywhere (the old brown desk was at 59%).
        let worst = px.iter().map(|c| c[2] / c[0].max(1e-3)).fold(f32::INFINITY, f32::min);
        assert!(worst > 0.85, "the mat is tinted: blue/red down to {worst:.2}");
        // A lighter grid: some pixels clearly above the median brightness.
        let mut lum: Vec<f32> = px.iter().map(|c| c[1]).collect();
        lum.sort_by(f32::total_cmp);
        let median = lum[lum.len() / 2];
        let lines = lum.iter().filter(|&&v| v > median + 0.08).count();
        assert!(lines > W * H / 40 && lines < W * H / 4, "grid share {lines} of {}", W * H);
    }

    #[test]
    fn background_inker_matches_inking_in_place() {
        use crate::geom::v2;
        let creases: Vec<Crease> =
            (0..80).map(|i| Crease { a: v2(0.0, i as f64 / 90.0), b: v2(1.0, 0.5), kind: Kind::Mountain, born: i, by_hand: false }).collect();
        let mut here = Renderer::new(W, H);
        let (tx, rx) = spawn_inker(here.paper());
        for n in [10usize, 40, 80] {
            here.ink(&creases[..n], n as u32 - 1);
            tx.send((creases[..n].to_vec(), n as u32 - 1)).unwrap();
            let (front, back) = rx.recv().unwrap();
            assert!(front == here.front && back == here.back, "background ink differs after {n} creases");
        }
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
