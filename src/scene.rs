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
use crate::render::{Cam, Facet, Lamp, Renderer};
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
    /// Seconds since start (the lamp drifts with it).
    pub clock: f64,
    /// Set when creases were added and the paper texture needs re-inking.
    pub ink_dirty: bool,
    /// Set at the end of each cycle so the caller can save.
    pub cycle_done: bool,
    /// X: stay in the diagram view.
    pub diagram_lock: bool,
    pub paused: bool,
    /// Object-view framing (x, y, zoom) for each segment of the plan. The
    /// camera holds still while paper moves and reframes only in the pauses,
    /// so a fold redraws just the moving flap. The diagram view is always
    /// exactly centred; `camera` blends the two by the tilt.
    frames: Vec<[f64; 3]>,
    pub w: usize,
    pub h: usize,
    /// A person is choosing the next fold among a few options.
    choosing: Option<Choosing>,
    /// Until this clock time, offer a choice before each fold (a direction
    /// key or button sets it; with nobody there the sheet folds on its own).
    engaged_until: f64,
    /// The fold whose choice is already made, so it isn't offered twice.
    chosen: Option<usize>,
    /// Where the camera was when a choice changed the framing mid-pause.
    cam_from: Option<[f64; 3]>,
}

struct Choosing {
    k: usize,
    options: Vec<Step>,
    sel: usize,
    /// Seconds since the last key: after CHOICE_SECS the highlighted fold is
    /// taken anyway (and stays in graphite, since nobody chose it).
    idle: f64,
}

/// Steering input while choosing a fold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steer {
    Prev,
    Next,
    Confirm,
}

/// Longest a pause spends moving the camera; the rest of it is still.
const REFRAME_SECS: f64 = 1.4;
/// How long a choice waits for a key before taking the highlighted fold.
pub const CHOICE_SECS: f64 = 8.0;
/// How long after the last key the sheet keeps offering choices.
const ENGAGED_SECS: f64 = 30.0;
/// How many folds to offer.
const OPTIONS: usize = 3;

/// What one moment of the cycle shows.
struct Content {
    fixed: Vec<Facet>,
    moving: Vec<Facet>,
    under: bool,
    lift: f64,
}

/// Framing that fits everything in `cs`: centre, and zoom so the form fills
/// the screen without a standing flap leaving it.
fn fit(cs: &[Content]) -> [f64; 3] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut height: f64 = 0.0;
    for c in cs {
        for f in c.fixed.iter().chain(c.moving.iter()) {
            for &p in &f.poly {
                let w = f.at(p);
                for i in 0..2 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
                height = height.max(w[2].abs());
            }
        }
    }
    let extent = (hi[0] - lo[0]).max(hi[1] - lo[1] + height).max(0.05);
    [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (0.86 / extent).clamp(0.78, 2.1)]
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

impl Scene {
    pub fn new(sheet: Sheet, seed: u64, w: usize, h: usize) -> Scene {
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
            frames: Vec::new(),
            w,
            h,
            choosing: None,
            engaged_until: f64::NEG_INFINITY,
            chosen: None,
            cam_from: None,
        };
        s.replan();
        s
    }

    fn replan(&mut self) {
        let first = self.sheet.folds;
        self.steps = paper::plan(&mut self.rng, first);
        self.i = 0;
        self.t = 0.0;
        self.chosen = None;
        self.cam_from = None;
        self.build_plan();
    }

    /// The segment list and framings for the current steps. The part of the
    /// plan up to any fold already planned is the same whatever comes after,
    /// so this can be redone mid-cycle when a person picks a different fold.
    fn build_plan(&mut self) {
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
        // Each segment's own framing; a fold's covers the whole turn.
        let own: Vec<[f64; 3]> = self
            .plan
            .iter()
            .map(|&(seg, _)| match seg {
                Seg::Fold(_) | Seg::Unfold(_) => {
                    fit(&[0.0, 0.25, 0.5, 0.75, 1.0].map(|k| self.content(seg, PI * k)))
                }
                _ => fit(&[self.content(seg, 0.0)]),
            })
            .collect();
        // A pause before a fold already frames that fold, so the camera
        // never moves while paper is turning.
        let mut frames: Vec<[f64; 3]> = (0..own.len())
            .map(|i| match (self.plan[i].0, self.plan.get(i + 1).map(|x| x.0)) {
                (Seg::Rest(_), Some(Seg::Fold(_) | Seg::Unfold(_))) => own[i + 1],
                _ => own[i],
            })
            .collect();
        // Don't move the camera for a change you'd hardly see: keep the last
        // framing when the new one is close, zoomed out to the wider of the
        // two so nothing leaves the screen. Fewer moves, fewer full redraws.
        for i in 1..frames.len() {
            let (a, b) = (frames[i - 1], frames[i]);
            let close = (a[0] - b[0]).abs() < 0.04 && (a[1] - b[1]).abs() < 0.04 && (a[2] / b[2] - 1.0).abs() < 0.08;
            if close {
                frames[i] = [a[0], a[1], a[2].min(b[2])];
                if b[2] < a[2] {
                    // Zooming out a little: let the earlier segments use it too,
                    // back to the last real move, so this isn't a move either.
                    let mut j = i;
                    while j > 0 && frames[j - 1][..2] == a[..2] && (frames[j - 1][2] / b[2] - 1.0).abs() < 0.08 {
                        frames[j - 1][2] = b[2];
                        j -= 1;
                    }
                }
            }
        }
        self.frames = frames;
    }

    pub fn new_sheet(&mut self) {
        self.sheet = Sheet::new();
        self.ink_dirty = true;
        self.replan();
    }

    /// True in the flat diagram hold, where nothing on screen moves.
    pub fn in_diagram_hold(&self) -> bool {
        self.plan[self.i].0 == Seg::Diagram
    }

    /// The current segment, for logs: "Fold(2) 3/14".
    pub fn segment(&self) -> String {
        let choosing = if self.is_choosing() { " choosing" } else { "" };
        format!("{:?} {}/{}{choosing}", self.plan[self.i].0, self.i, self.plan.len())
    }

    /// A direction or confirm from a person. Returns false if there was
    /// nothing to confirm (the caller treats A as "skip" then).
    pub fn steer(&mut self, s: Steer) -> bool {
        self.engaged_until = self.clock + ENGAGED_SECS;
        if let Some(c) = self.choosing.as_mut() {
            let n = c.options.len();
            c.idle = 0.0;
            match s {
                Steer::Prev => c.sel = (c.sel + n - 1) % n,
                Steer::Next => c.sel = (c.sel + 1) % n,
                Steer::Confirm => self.confirm(true),
            }
            return true;
        }
        if s == Steer::Confirm {
            return false;
        }
        // In the diagram hold, a direction means "let's fold": go now.
        if self.plan[self.i].0 == Seg::Diagram {
            self.t = self.plan[self.i].1;
            self.step_time(0.0);
        }
        true
    }

    pub fn is_choosing(&self) -> bool {
        self.choosing.is_some()
    }

    fn engaged(&self) -> bool {
        self.clock < self.engaged_until
    }

    /// Take the highlighted fold. If it isn't the one already planned, the
    /// rest of the cycle is planned again from the new shape.
    fn confirm(&mut self, by_hand: bool) {
        let Some(c) = self.choosing.take() else { return };
        let k = c.k;
        let mut step = c.options[c.sel].clone();
        if by_hand {
            for cr in step.creases.iter_mut() {
                cr.by_hand = true;
            }
        }
        let changed = c.sel != 0;
        let before = self.object_frame();
        self.steps[k] = step;
        if changed {
            let first = self.steps[0].creases.first().map(|c| c.born).unwrap_or(self.sheet.folds);
            let want = self.steps.len();
            self.steps.truncate(k + 1);
            let mut layers = self.steps[k].after.clone();
            for j in k + 1..want {
                match paper::choose(&layers, &mut self.rng, first + j as u32) {
                    Some(s) => {
                        layers = s.after.clone();
                        self.steps.push(s);
                    }
                    None => break,
                }
            }
            self.build_plan();
            // Ease from where the camera is to the new framing, then fold.
            self.cam_from = Some(before);
            self.t = 0.0;
        }
        self.chosen = Some(k);
    }

    /// The object-view framing the camera is at right now.
    fn object_frame(&self) -> [f64; 3] {
        let ease = self.reframe_secs();
        if ease > 0.0 {
            let a = self.cam_from.unwrap_or(self.frames[self.i - 1]);
            let b = self.frames[self.i];
            let k = smooth(self.t / ease);
            std::array::from_fn(|j| a[j] + (b[j] - a[j]) * k)
        } else {
            self.frames[self.i]
        }
    }

    /// A: jump to the end of whatever is happening now.
    pub fn skip(&mut self) {
        self.t = self.plan[self.i].1;
        self.advance(0.0);
    }

    pub fn advance(&mut self, dt: f64) {
        self.step_time(dt);
    }

    fn step_time(&mut self, dt: f64) {
        self.clock += dt;
        if self.paused {
            return;
        }
        // While a person chooses, the timeline waits (the preview still moves).
        if let Some(c) = self.choosing.as_mut() {
            c.idle += dt;
            if c.idle >= CHOICE_SECS {
                self.confirm(false);
            }
            return;
        }
        let lock = self.diagram_lock && matches!(self.plan[self.i].0, Seg::Diagram);
        if !lock {
            self.t += dt;
        }
        while self.t >= self.plan[self.i].1 {
            // At the end of the pause before a fold, offer a choice if someone
            // is there (and it hasn't been made already).
            if let (Seg::Rest(k), Some(&(Seg::Fold(next), _))) = (self.plan[self.i].0, self.plan.get(self.i + 1)) {
                if next == k && self.engaged() && self.chosen != Some(k) {
                    self.t = self.plan[self.i].1;
                    let born = self.steps[k].creases.first().map(|c| c.born).unwrap_or(self.sheet.folds);
                    let mut options = vec![self.steps[k].clone()];
                    let planned = self.steps[k].fold.line;
                    for o in paper::options(&self.state(k), &mut self.rng, born, OPTIONS + 1) {
                        let same = o.fold.line.d.cross(planned.d).abs() < 1e-6 && o.fold.line.side(planned.p).abs() < 1e-6;
                        if !same && options.len() < OPTIONS {
                            options.push(o);
                        }
                    }
                    self.choosing = Some(Choosing { k, options, sel: 0, idle: 0.0 });
                    return;
                }
            }
            self.t -= self.plan[self.i].1;
            if let Seg::Fold(k) = self.plan[self.i].0 {
                // The fold has landed: its creases now exist on the paper.
                self.sheet.creases.extend(self.steps[k].creases.iter().cloned());
                self.sheet.folds += 1;
                self.ink_dirty = true;
            }
            self.i += 1;
            self.cam_from = None;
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

    /// Seconds the current pause spends reframing (0 if it needn't move).
    fn reframe_secs(&self) -> f64 {
        match self.plan[self.i].0 {
            Seg::Rest(_) if self.i > 0 && self.cam_from.unwrap_or(self.frames[self.i - 1]) != self.frames[self.i] => {
                self.plan[self.i].1.min(REFRAME_SECS)
            }
            _ => 0.0,
        }
    }

    pub fn camera(&self) -> Cam {
        let m = self.cam_mix();
        let f = self.object_frame();
        Cam::framed(0.66 * m, -0.26 * m, [m * f[0], m * f[1]], 1.0 + m * (f[2] - 1.0), self.w, self.h)
    }

    /// Changes whenever the picture would: paper turning, the camera moving,
    /// or the next segment starting. Equal keys mean an identical frame, so the
    /// caller can skip the redraw (and the battery stays cool through holds).
    pub fn redraw_key(&self) -> (usize, u64) {
        let seg = self.plan[self.i].0;
        if self.choosing.is_some() {
            // The preview breathes: every frame differs.
            return (self.i, (self.clock * 1e4) as u64 + 1);
        }
        let moving = matches!(seg, Seg::Fold(_) | Seg::Unfold(_) | Seg::TiltIn | Seg::TiltOut)
            || self.t < self.reframe_secs();
        (self.i, if moving { (self.t * 1e4) as u64 + 1 } else { 0 })
    }

    fn state(&self, k: usize) -> Vec<Layer> {
        if k == 0 { paper::flat() } else { self.steps[k - 1].after.clone() }
    }

    pub fn view(&self) -> View {
        let x = self.t / self.plan[self.i].1;
        let seg = self.plan[self.i].0;
        let theta = match seg {
            Seg::Fold(_) => PI * smooth(x),
            Seg::Unfold(_) => PI * (1.0 - smooth(x)),
            _ => 0.0,
        };
        let cam = self.camera();
        if let Some(ch) = &self.choosing {
            // Preview: the highlighted fold's flap lifts a little and settles,
            // and every option's line is drawn across the paper.
            let breathe = 0.5 - 0.5 * (self.clock * 2.4).cos();
            let c = step_content(&ch.options[ch.sel], PI * 0.16 * breathe);
            let top = c.fixed.iter().map(|f| f.origin[2]).fold(0.0, f64::max) + THICK;
            let guides = self
                .guide_spans()
                .into_iter()
                .filter_map(|(a, b, sel)| {
                    let a = cam.project([a.x - 0.5, a.y - 0.5, top])?;
                    let b = cam.project([b.x - 0.5, b.y - 0.5, top])?;
                    Some((a, b, sel))
                })
                .collect();
            return View { cam, fixed: c.fixed, moving: c.moving, under: c.under, lift: c.lift, seg: self.i, variant: ch.sel + 1, guides };
        }
        let c = self.content(seg, theta);
        View { cam, fixed: c.fixed, moving: c.moving, under: c.under, lift: c.lift, seg: self.i, variant: 0, guides: Vec::new() }
    }

    /// While choosing: each option's fold line where it crosses the paper, in
    /// sheet coordinates, flagged when it is the highlighted option.
    fn guide_spans(&self) -> Vec<(V2, V2, bool)> {
        let Some(ch) = &self.choosing else { return Vec::new() };
        let shapes: Vec<Vec<V2>> = self.state(ch.k).iter().map(|l| l.shape()).collect();
        let mut out = Vec::new();
        for (i, o) in ch.options.iter().enumerate() {
            for (a, b) in crate::geom::spans(&shapes, &o.fold.line) {
                out.push((a, b, i == ch.sel));
            }
        }
        out
    }

    /// The paper during a segment, with any moving flap turned `theta`.
    fn content(&self, seg: Seg, theta: f64) -> Content {
        match seg {
            Seg::Fold(k) | Seg::Unfold(k) => step_content(&self.steps[k], theta),
            Seg::Rest(k) => layers_content(self.state(k), Vec::new(), true, None, 0.0),
            Seg::Diagram | Seg::TiltIn | Seg::TiltOut => layers_content(paper::flat(), Vec::new(), true, None, 0.0),
        }
    }
}

/// A step's paper with its flap turned `theta`.
fn step_content(st: &Step, theta: f64) -> Content {
    layers_content(st.fixed.clone(), st.moving.clone(), st.fold.valley, Some(st.fold.line), theta)
}

fn layers_content(fixed: Vec<Layer>, moving: Vec<Layer>, valley: bool, line: Option<crate::geom::Line>, theta: f64) -> Content {
    {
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
        Content {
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
    /// Which segment of the plan: the paper that isn't moving is the same
    /// throughout one, so it can be drawn once and reused.
    pub seg: usize,
    /// Which option is previewed while choosing (0 otherwise): the paper
    /// that isn't moving differs between options.
    pub variant: usize,
    /// Candidate fold lines on screen while choosing: (from, to, selected).
    pub guides: Vec<((f64, f64), (f64, f64), bool)>,
}

/// The lamp for a given time: it drifts slowly over minutes, so the light on
/// the mat changes across an evening.
pub fn lamp(clock: f64, w: usize, h: usize) -> Lamp {
    let a = 2.25 + 0.35 * (clock / 600.0).sin();
    let el: f64 = 0.95;
    let (w, h) = (w as f64, h as f64);
    Lamp {
        dir: [a.cos() * el.cos(), a.sin() * el.cos(), el.sin()],
        pool: (w * 0.5 + 0.39 * h * a.cos(), h * 0.48 - 0.21 * h * a.sin()),
    }
}

/// Drawing reuses what didn't change: the mat (until the camera moves) and
/// everything under the moving flap (until the segment, ink or lamp changes).
pub struct Layers {
    mat: Vec<u32>,
    mat_key: Option<([u64; 7], u64)>,
    base: Vec<u32>,
    base_key: Option<([u64; 7], u64, usize, usize, u64)>,
}

impl Layers {
    pub fn new(w: usize, h: usize) -> Layers {
        Layers { mat: vec![0; w * h], mat_key: None, base: vec![0; w * h], base_key: None }
    }
}

/// `lamp_gen` and `ink_gen` count changes to the lamp and the paper's ink.
pub fn draw(r: &Renderer, layers: &mut Layers, fb: &mut [u32], v: &View, lamp: &Lamp, lamp_gen: u64, ink_gen: u64) {
    let ck = v.cam.key();
    if layers.mat_key != Some((ck, lamp_gen)) {
        r.mat(&mut layers.mat, &v.cam, lamp);
        layers.mat_key = Some((ck, lamp_gen));
        layers.base_key = None;
    }
    let paint = |fb: &mut [u32], fs: &[Facet], dim: f32| {
        for f in fs {
            r.facet(fb, f, &v.cam, lamp, dim);
            r.outline(fb, f, &v.cam, 0.55);
        }
    };
    let bk = (ck, lamp_gen, v.seg, v.variant, ink_gen);
    if layers.base_key != Some(bk) {
        layers.base.copy_from_slice(&layers.mat);
        // The sheet's own soft shadow on the mat.
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for f in v.fixed.iter() {
            pts.extend(f.poly.iter().map(|&p| {
                let w = f.at(p);
                [w[0], w[1], 0.03]
            }));
        }
        r.shadow(&mut layers.base, &pts, 0.0, &v.cam, lamp, 0.5);
        // A mountain flap passes under the stack, so the stack goes on top later.
        if !v.under {
            paint(&mut layers.base, &v.fixed, 1.0);
        }
        layers.base_key = Some(bk);
    }
    fb.copy_from_slice(&layers.base);
    if v.under {
        paint(fb, &v.moving, 0.82);
        paint(fb, &v.fixed, 1.0);
    } else if !v.moving.is_empty() {
        let z0 = v.fixed.iter().map(|f| f.origin[2]).fold(0.0, f64::max);
        for f in &v.moving {
            let pts: Vec<[f64; 3]> = f.poly.iter().map(|&p| f.at(p)).collect();
            r.shadow(fb, &pts, z0, &v.cam, lamp, (0.45 * v.lift.max(0.15)) as f32);
        }
        paint(fb, &v.moving, 1.0);
    }
    // While choosing: the other options faint, the highlighted one on top.
    for &(a, b, sel) in v.guides.iter().filter(|g| !g.2).chain(v.guides.iter().filter(|g| g.2)) {
        r.guide(fb, a, b, sel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::DEFAULT_SIZE;

    fn scene(seed: u64) -> Scene {
        Scene::new(Sheet::new(), seed, DEFAULT_SIZE.0, DEFAULT_SIZE.1)
    }

    #[test]
    fn a_full_cycle_adds_creases_and_comes_back_flat() {
        let mut s = scene(7);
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
    fn the_paper_stays_on_screen_at_every_size() {
        // The Brick, the uConsole, the GameShell.
        for (w, h) in [(1024usize, 768usize), (1280, 720), (320, 240)] {
            for seed in [1u64, 7, 19, 42, 77] {
                let mut s = Scene::new(Sheet::new(), seed, w, h);
                let mut worst: f64 = 0.0;
                while !s.cycle_done {
                    s.advance(0.1);
                    let v = s.view();
                    for f in v.fixed.iter().chain(v.moving.iter()) {
                        for &p in &f.poly {
                            let (x, y) = v.cam.project(f.at(p)).expect("in front of the camera");
                            let out = (-x).max(x - w as f64).max(-y).max(y - h as f64);
                            worst = worst.max(out);
                        }
                    }
                }
                assert!(worst <= 0.0, "{w}x{h} seed {seed}: paper left the screen by {worst:.1} px");
            }
        }
    }

    #[test]
    fn the_camera_holds_still_while_paper_turns() {
        for seed in [2u64, 9, 31] {
            let mut s = scene(seed);
            let mut last: Option<(usize, [u64; 7])> = None;
            while !s.cycle_done {
                s.advance(0.05);
                if matches!(s.plan[s.i].0, Seg::Fold(_) | Seg::Unfold(_)) {
                    let k = s.camera().key();
                    if let Some((i, prev)) = last {
                        if i == s.i {
                            assert_eq!(prev, k, "seed {seed}: camera moved during {:?}", s.plan[s.i].0);
                        }
                    }
                    last = Some((s.i, k));
                }
            }
        }
    }

    #[test]
    fn small_reframes_are_skipped() {
        let mut moves = 0;
        let mut pauses = 0;
        for seed in 1u64..40 {
            let s = scene(seed);
            for i in 1..s.plan.len() {
                if matches!(s.plan[i].0, Seg::Rest(_)) {
                    pauses += 1;
                    if s.frames[i] != s.frames[i - 1] {
                        moves += 1;
                    }
                }
            }
        }
        // Count, for the record; the screen-bounds test checks nothing is cut off.
        eprintln!("camera moves in {moves} of {pauses} pauses");
        assert!(moves < pauses, "every pause still moves the camera");
    }

    #[test]
    fn holds_need_no_redraw_and_motion_does() {
        let mut s = scene(3);
        // The diagram hold: nothing changes for its whole length.
        let k0 = s.redraw_key();
        s.advance(5.0);
        assert_eq!(s.redraw_key(), k0, "the diagram hold redrew");
        // Run to the first fold: every step of it is a new picture.
        while !matches!(s.plan[s.i].0, Seg::Fold(_)) {
            s.advance(0.05);
        }
        let a = s.redraw_key();
        s.advance(0.05);
        assert_ne!(s.redraw_key(), a, "a fold in motion must redraw");
        // The long hold after the last fold settles and then stops redrawing.
        let n = s.steps.len();
        while s.plan[s.i].0 != Seg::Rest(n) {
            s.advance(0.05);
        }
        s.advance(REFRAME_SECS + 0.1);
        let b = s.redraw_key();
        s.advance(3.0);
        assert_eq!(s.redraw_key(), b, "the folded hold kept redrawing");
    }

    #[test]
    fn diagram_view_is_exactly_centred() {
        let mut s = scene(3);
        while !s.cycle_done {
            s.advance(0.1);
        }
        s.advance(0.5);
        let c = s.camera();
        assert_eq!(c.target, [0.0, 0.0]);
        let flat = Cam::framed(0.0, 0.0, [0.0, 0.0], 1.0, DEFAULT_SIZE.0, DEFAULT_SIZE.1);
        assert_eq!(c.key(), flat.key());
    }

    #[test]
    fn cached_layers_draw_the_same_frame_as_a_fresh_draw() {
        let (w, h) = (320, 240);
        let mut s = Scene::new(Sheet::new(), 5, w, h);
        let mut r = Renderer::new(w, h);
        let lp = lamp(0.0, w, h);
        r.light(&lp);
        let mut cached = Layers::new(w, h);
        let (mut a, mut b) = (vec![0u32; w * h], vec![0u32; w * h]);
        let mut compared = 0;
        while !s.cycle_done {
            s.advance(0.2);
            let v = s.view();
            draw(&r, &mut cached, &mut a, &v, &lp, 0, 0);
            draw(&r, &mut Layers::new(w, h), &mut b, &v, &lp, 0, 0);
            assert!(a == b, "cached frame differs at segment {}", v.seg);
            compared += 1;
        }
        assert!(compared > 100);
    }

    /// Run until a choice is offered (or give up).
    fn until_choosing(s: &mut Scene) -> bool {
        for _ in 0..2000 {
            if s.is_choosing() {
                return true;
            }
            s.advance(0.05);
        }
        false
    }

    #[test]
    fn nobody_there_means_no_choices() {
        let mut s = scene(4);
        while !s.cycle_done {
            s.advance(0.05);
            assert!(!s.is_choosing());
        }
        assert!(s.sheet.creases.iter().all(|c| !c.by_hand));
    }

    #[test]
    fn a_direction_offers_choices_and_a_confirmed_fold_is_by_hand() {
        for seed in [3u64, 8, 21, 50] {
            let mut s = scene(seed);
            assert!(s.steer(Steer::Next), "a direction is always taken");
            assert_ne!(s.plan[s.i].0, Seg::Diagram, "a direction leaves the diagram hold");
            assert!(until_choosing(&mut s), "seed {seed}: no choice offered");
            let n = s.choosing.as_ref().unwrap().options.len();
            assert!(n >= 2, "seed {seed}: only {n} option(s)");
            s.steer(Steer::Next);
            assert_eq!(s.choosing.as_ref().unwrap().sel, 1);
            let line = s.choosing.as_ref().unwrap().options[1].fold.line;
            assert!(s.steer(Steer::Confirm));
            assert!(!s.is_choosing());
            let k = s.chosen.unwrap();
            assert!((s.steps[k].fold.line.p.x - line.p.x).abs() < 1e-12, "the chosen fold is the one planned now");
            // Let the fold land: its creases are by hand. Stop engaging so the
            // rest of the cycle runs on its own.
            s.engaged_until = f64::NEG_INFINITY;
            let before = s.sheet.creases.len();
            while s.sheet.creases.len() == before {
                s.advance(0.05);
            }
            assert!(s.sheet.creases[before..].iter().all(|c| c.by_hand), "seed {seed}");
            let mut worst: f64 = 0.0;
            while !s.cycle_done {
                s.advance(0.05);
                let v = s.view();
                for f in v.fixed.iter().chain(v.moving.iter()) {
                    for &p in &f.poly {
                        let (x, y) = v.cam.project(f.at(p)).unwrap();
                        worst = worst.max((-x).max(x - s.w as f64).max(-y).max(y - s.h as f64));
                    }
                }
            }
            assert!(worst <= 0.0, "seed {seed}: after a choice the paper left the screen by {worst:.1} px");
            let by_hand = s.sheet.creases.iter().filter(|c| c.by_hand).count();
            assert!(by_hand > 0 && by_hand < s.sheet.creases.len(), "only the chosen fold is by hand");
        }
    }

    #[test]
    fn an_unanswered_choice_folds_anyway_in_graphite() {
        let mut s = scene(6);
        s.steer(Steer::Prev);
        assert!(until_choosing(&mut s));
        s.engaged_until = f64::NEG_INFINITY;
        let mut waited = 0.0;
        while s.is_choosing() {
            s.advance(0.1);
            waited += 0.1;
            assert!(waited < CHOICE_SECS + 1.0, "the choice never timed out");
        }
        assert!(waited >= CHOICE_SECS - 0.2, "timed out too early ({waited:.1} s)");
        let before = s.sheet.creases.len();
        while s.sheet.creases.len() == before {
            s.advance(0.05);
        }
        assert!(s.sheet.creases[before..].iter().all(|c| !c.by_hand));
    }

    #[test]
    fn choosing_preview_draws_guides_and_breathes() {
        let mut s = scene(9);
        s.steer(Steer::Next);
        assert!(until_choosing(&mut s));
        let v = s.view();
        assert_eq!(v.guides.iter().filter(|g| g.2).count(), 1, "exactly one highlighted line");
        assert!(v.guides.len() >= 2);
        let k1 = s.redraw_key();
        s.advance(0.05);
        assert_ne!(s.redraw_key(), k1, "the preview keeps moving");
    }

    /// A guide line only crosses paper: every point along it lies on some layer
    /// (a cut-off corner leaves a notch the line must not bridge).
    #[test]
    fn guide_lines_stay_on_the_paper() {
        let mut checked = 0;
        let mut seen_off = Vec::new();
        for seed in 1..=12 {
            let mut s = scene(seed);
            for _ in 0..6 {
                s.steer(Steer::Next);
                if !until_choosing(&mut s) {
                    break;
                }
                let shapes: Vec<Vec<V2>> = s.state(s.choosing.as_ref().unwrap().k).iter().map(|l| l.shape()).collect();
                for (a, b, _) in s.guide_spans() {
                    for j in 1..40 {
                        let p = a + (b - a) * (j as f64 / 40.0);
                        checked += 1;
                        if !shapes.iter().any(|sh| crate::geom::inside(sh, p, 1e-6)) {
                            seen_off.push((seed, p));
                            break;
                        }
                    }
                }
                s.steer(Steer::Confirm);
            }
        }
        assert!(checked > 500, "too few guide points checked ({checked})");
        assert!(seen_off.is_empty(), "guide crosses empty mat: {:?}", &seen_off[..seen_off.len().min(5)]);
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
