//! The choreography of one cycle, and turning the paper model into lit facets.
//!
//!   diagram   the flat sheet seen straight down: its crease pattern, newest darkest
//!   tilt in   the camera leans back and the drawing becomes an object on a desk
//!   fold xN   each fold turns over in 3D; its creases are inked the moment it lands
//!   hold      the folded form sits under the lamp
//!   unfold    the folds come undone in reverse
//!   tilt out  back to the diagram, now with this cycle's creases in it

use crate::geom::V2;
use crate::paper::{self, Layer, Rng, Sheet, Step};
use crate::render::{Cam, Facet, Lamp, Renderer, H, W};
use std::f64::consts::PI;

/// Layer thickness in world units (the sheet is 1 x 1).
const THICK: f64 = 0.0016;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    Diagram,
    TiltIn,
    Fold(usize),
    /// Resting after a fold (or unfold); holds `state` = number of folds applied.
    Rest(usize),
    Unfold(usize),
    TiltOut,
}

pub struct Scene {
    pub sheet: Sheet,
    rng: Rng,
    steps: Vec<Step>,
    plan: Vec<(Seg, f64)>,
    i: usize,
    t: f64,
    /// Seconds since start, for the slow sway of the object view.
    pub clock: f64,
    /// Set when creases were added and the paper texture needs re-inking.
    pub ink_dirty: bool,
    /// Set at the end of each cycle so the caller can save.
    pub cycle_done: bool,
    /// X: stay in the diagram view.
    pub diagram_lock: bool,
    pub paused: bool,
    /// Object-view framing (x, y, zoom), eased toward the paper. The diagram
    /// view is always exactly centred; `camera` blends the two by the tilt.
    frame: [f64; 3],
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

impl Scene {
    pub fn new(sheet: Sheet, seed: u64) -> Scene {
        let mut s = Scene {
            sheet,
            rng: Rng::new(seed),
            steps: Vec::new(),
            plan: Vec::new(),
            i: 0,
            t: 0.0,
            clock: 0.0,
            ink_dirty: true,
            cycle_done: false,
            diagram_lock: false,
            paused: false,
            frame: [0.0, 0.0, 1.0],
        };
        s.replan();
        s
    }

    fn replan(&mut self) {
        let first = self.sheet.folds;
        self.steps = paper::plan(&mut self.rng, first);
        let n = self.steps.len();
        let mut p = vec![(Seg::Diagram, 12.0), (Seg::TiltIn, 3.5), (Seg::Rest(0), 1.2)];
        for k in 0..n {
            p.push((Seg::Fold(k), 2.6));
            p.push((Seg::Rest(k + 1), if k + 1 == n { 8.0 } else { 0.9 }));
        }
        for k in (0..n).rev() {
            p.push((Seg::Unfold(k), 1.8));
            p.push((Seg::Rest(k), if k == 0 { 1.2 } else { 0.35 }));
        }
        p.push((Seg::TiltOut, 3.0));
        self.plan = p;
        self.i = 0;
        self.t = 0.0;
    }

    pub fn new_sheet(&mut self) {
        self.sheet = Sheet::new();
        self.ink_dirty = true;
        self.replan();
    }

    /// A: jump to the end of whatever is happening now.
    pub fn skip(&mut self) {
        self.t = self.plan[self.i].1;
        self.advance(0.0);
    }

    pub fn advance(&mut self, dt: f64) {
        self.step_time(dt);
        self.reframe(dt);
    }

    /// Ease the camera toward the paper as it is now: centred on it, and closer
    /// as the folded form gets smaller (the way you lean in over a small fold).
    /// The diagram view always shows the whole sheet, square on.
    fn reframe(&mut self, dt: f64) {
        let v = self.view();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut height: f64 = 0.0;
        for f in v.fixed.iter().chain(v.moving.iter()) {
            for &p in &f.poly {
                let w = f.at(p);
                for i in 0..2 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
                height = height.max(w[2].abs());
            }
        }
        // A flap standing up adds to what has to fit on screen.
        let extent = (hi[0] - lo[0]).max(hi[1] - lo[1] + height).max(0.05);
        // The object view's framing; `camera` blends it with the diagram's.
        let want = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (0.86 / extent).clamp(0.78, 2.1)];
        let k = if self.clock <= dt { 1.0 } else { 1.0 - (-dt * 1.4).exp() };
        for i in 0..3 {
            self.frame[i] += (want[i] - self.frame[i]) * k;
        }
    }

    fn step_time(&mut self, dt: f64) {
        self.clock += dt;
        if self.paused {
            return;
        }
        let lock = self.diagram_lock && matches!(self.plan[self.i].0, Seg::Diagram);
        if !lock {
            self.t += dt;
        }
        while self.t >= self.plan[self.i].1 {
            self.t -= self.plan[self.i].1;
            if let Seg::Fold(k) = self.plan[self.i].0 {
                // The fold has landed: its creases now exist on the paper.
                self.sheet.creases.extend(self.steps[k].creases.iter().cloned());
                self.sheet.folds += 1;
                self.ink_dirty = true;
            }
            self.i += 1;
            if self.i == self.plan.len() {
                self.sheet.cycles += 1;
                self.cycle_done = true;
                self.replan();
                return;
            }
        }
    }

    /// 0 = diagram (straight down), 1 = object (leaning back on the desk).
    fn cam_mix(&self) -> f64 {
        let x = self.t / self.plan[self.i].1;
        match self.plan[self.i].0 {
            Seg::Diagram => 0.0,
            Seg::TiltIn => smooth(x),
            Seg::TiltOut => 1.0 - smooth(x),
            _ => 1.0,
        }
    }

    pub fn camera(&self) -> Cam {
        let m = self.cam_mix();
        let sway = (self.clock / 23.0).sin() * 0.05 * m;
        let f = self.frame;
        Cam::framed(0.66 * m, (-0.26 + sway) * m, [m * f[0], m * f[1]], 1.0 + m * (f[2] - 1.0))
    }

    /// True while nothing on screen changes (the diagram hold), so the caller
    /// can skip redraws and save battery.
    pub fn still(&self) -> bool {
        matches!(self.plan[self.i].0, Seg::Diagram) && !self.ink_dirty
    }

    fn state(&self, k: usize) -> Vec<Layer> {
        if k == 0 { paper::flat() } else { self.steps[k - 1].after.clone() }
    }

    pub fn view(&self) -> View {
        let x = self.t / self.plan[self.i].1;
        let (fixed, moving, theta, valley) = match self.plan[self.i].0 {
            Seg::Fold(k) => (self.steps[k].fixed.clone(), self.steps[k].moving.clone(), PI * smooth(x), self.steps[k].fold.valley),
            Seg::Unfold(k) => {
                (self.steps[k].fixed.clone(), self.steps[k].moving.clone(), PI * (1.0 - smooth(x)), self.steps[k].fold.valley)
            }
            Seg::Rest(k) => (self.state(k), Vec::new(), 0.0, true),
            Seg::Diagram | Seg::TiltIn => (paper::flat(), Vec::new(), 0.0, true),
            Seg::TiltOut => (paper::flat(), Vec::new(), 0.0, true),
        };
        let line = match self.plan[self.i].0 {
            Seg::Fold(k) | Seg::Unfold(k) => Some(self.steps[k].fold.line),
            _ => None,
        };
        let top = fixed.iter().map(|l| l.z).max().unwrap_or(0);
        let bottom = fixed.iter().map(|l| l.z).min().unwrap_or(0);
        let mut mv: Vec<(i32, Facet)> = moving
            .iter()
            .map(|l| {
                let base = if valley { top + 1 } else { bottom - 1 } as f64 * THICK + l.z as f64 * THICK * 0.2;
                (l.z, turning(l, line.as_ref().unwrap(), theta, valley, base))
            })
            .collect();
        // Painter's order: the top of the flap faces the camera until it passes vertical.
        mv.sort_by_key(|(z, _)| *z);
        if theta > PI / 2.0 {
            mv.reverse();
        }
        View {
            cam: self.camera(),
            fixed: fixed.iter().map(flat_facet).collect(),
            moving: mv.into_iter().map(|(_, f)| f).collect(),
            under: !valley,
            lift: theta.sin(),
        }
    }
}

fn flat_facet(l: &Layer) -> Facet {
    let x = &l.xf;
    Facet {
        poly: l.poly.clone(),
        origin: [x.c - 0.5, x.f - 0.5, l.z as f64 * THICK],
        du: [x.a, x.d, 0.0],
        dv: [x.b, x.e, 0.0],
    }
}

/// A moving piece turned `theta` about the fold line: up toward the viewer for
/// a valley fold, down under the stack for a mountain fold.
fn turning(l: &Layer, line: &crate::geom::Line, theta: f64, valley: bool, z: f64) -> Facet {
    let n = line.n();
    let s = if valley { 1.0 } else { -1.0 };
    let (c, sn) = (theta.cos(), theta.sin());
    let world = |p: V2| -> [f64; 3] {
        let q = l.xf.apply(p);
        let t = (q - line.p).dot(n);
        let r = q + n * (t * (c - 1.0));
        [r.x - 0.5, r.y - 0.5, z + s * t * sn]
    };
    let o = world(crate::geom::v2(0.0, 0.0));
    let a = world(crate::geom::v2(1.0, 0.0));
    let b = world(crate::geom::v2(0.0, 1.0));
    Facet {
        poly: l.poly.clone(),
        origin: o,
        du: [a[0] - o[0], a[1] - o[1], a[2] - o[2]],
        dv: [b[0] - o[0], b[1] - o[1], b[2] - o[2]],
    }
}

pub struct View {
    pub cam: Cam,
    pub fixed: Vec<Facet>,
    pub moving: Vec<Facet>,
    /// Mountain fold: the flap passes under the stack.
    pub under: bool,
    /// 0 flat, 1 standing upright: how far the flap is off the paper.
    pub lift: f64,
}

/// The lamp for a given time: it drifts slowly over minutes, so the light on
/// the desk changes across an evening.
pub fn lamp(clock: f64) -> Lamp {
    let a = 2.25 + 0.35 * (clock / 600.0).sin();
    let el: f64 = 0.95;
    Lamp {
        dir: [a.cos() * el.cos(), a.sin() * el.cos(), el.sin()],
        pool: (W as f64 * 0.5 + 300.0 * a.cos(), H as f64 * 0.48 - 160.0 * a.sin()),
    }
}

pub fn draw(r: &Renderer, fb: &mut [u32], v: &View, lamp: &Lamp) {
    r.mat(fb, &v.cam, lamp);
    // The sheet's own soft shadow on the mat.
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for f in v.fixed.iter() {
        pts.extend(f.poly.iter().map(|&p| {
            let w = f.at(p);
            [w[0], w[1], 0.03]
        }));
    }
    r.shadow(fb, &pts, 0.0, &v.cam, lamp, 0.5);
    let paint = |fb: &mut [u32], fs: &[Facet], dim: f32| {
        for f in fs {
            r.facet(fb, f, &v.cam, lamp, dim);
            r.outline(fb, f, &v.cam, 0.55);
        }
    };
    if v.under {
        paint(fb, &v.moving, 0.82);
        paint(fb, &v.fixed, 1.0);
    } else {
        paint(fb, &v.fixed, 1.0);
        if !v.moving.is_empty() {
            let z0 = v.fixed.iter().map(|f| f.origin[2]).fold(0.0, f64::max);
            for f in &v.moving {
                let pts: Vec<[f64; 3]> = f.poly.iter().map(|&p| f.at(p)).collect();
                r.shadow(fb, &pts, z0, &v.cam, lamp, (0.45 * v.lift.max(0.15)) as f32);
            }
        }
        paint(fb, &v.moving, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_cycle_adds_creases_and_comes_back_flat() {
        let mut s = Scene::new(Sheet::new(), 7);
        let folds = s.steps.len();
        let creases: usize = s.steps.iter().map(|x| x.creases.len()).sum();
        let mut t = 0.0;
        while !s.cycle_done {
            s.advance(0.05);
            let v = s.view();
            assert!(!v.fixed.is_empty());
            t += 0.05;
            assert!(t < 200.0, "cycle never ended");
        }
        assert_eq!(s.sheet.folds as usize, folds);
        assert_eq!(s.sheet.creases.len(), creases);
        assert_eq!(s.sheet.cycles, 1);
        assert!(s.view().moving.is_empty());
    }

    #[test]
    fn the_paper_stays_on_screen_through_whole_cycles() {
        for seed in [1u64, 7, 19, 42, 77] {
            let mut s = Scene::new(Sheet::new(), seed);
            let mut worst: f64 = 0.0;
            while !s.cycle_done {
                s.advance(0.1);
                let v = s.view();
                for f in v.fixed.iter().chain(v.moving.iter()) {
                    for &p in &f.poly {
                        let (x, y) = v.cam.project(f.at(p)).expect("in front of the camera");
                        let out = (-x).max(x - W as f64).max(-y).max(y - H as f64);
                        worst = worst.max(out);
                    }
                }
            }
            assert!(worst <= 0.0, "seed {seed}: paper left the screen by {worst:.0} px");
        }
    }

    #[test]
    fn diagram_view_is_exactly_centred_and_still() {
        let mut s = Scene::new(Sheet::new(), 3);
        // Run into the second cycle's diagram hold.
        while !s.cycle_done {
            s.advance(0.1);
        }
        s.advance(0.5);
        let a = s.camera();
        s.advance(2.0);
        let b = s.camera();
        s.ink_dirty = false; // the render loop does this after re-inking
        assert!(s.still());
        for c in [a, b] {
            assert_eq!(c.target, [0.0, 0.0]);
            assert!((c.focal - Cam::framed(0.0, 0.0, [0.0, 0.0], 1.0).focal).abs() < 1e-9);
        }
    }

    #[test]
    fn turned_flap_lands_on_its_reflection() {
        let l = paper::flat().remove(0);
        let line = crate::geom::Line::through(crate::geom::v2(0.5, 1.0), crate::geom::v2(0.5, 0.0)).unwrap();
        let f = turning(&l, &line, PI, true, 0.0);
        let p = f.at(crate::geom::v2(1.0, 0.0)); // right corner folds onto the left
        assert!((p[0] + 0.5).abs() < 1e-9 && p[2].abs() < 1e-9, "{p:?}");
        let up = turning(&l, &line, PI / 2.0, true, 0.0).at(crate::geom::v2(1.0, 0.0));
        assert!((up[2] - 0.5).abs() < 1e-9, "valley flap stands up toward the viewer");
        let down = turning(&l, &line, PI / 2.0, false, 0.0).at(crate::geom::v2(1.0, 0.0));
        assert!((down[2] + 0.5).abs() < 1e-9, "mountain flap swings under");
    }
}
