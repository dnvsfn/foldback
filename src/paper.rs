//! The sheet: a unit square that folds flat, one fold at a time, and keeps a
//! crease for every fold it has ever made.
//!
//! The folded state is a stack of layers. Each layer is a convex piece of the
//! paper (in paper coordinates) plus the isometry that places it in the folded
//! plane, and a stacking order. A fold splits every layer by the fold line and
//! reflects the pieces on the moving side over it.
//!
//! The rule behind the creases: every fold line comes from an origami axiom
//! applied to the paper's current landmarks (its corners and the ends of the
//! creases on its edges): through two landmarks, one landmark onto another, or
//! one edge onto another. So the crease pattern grows the way a real one does.

use crate::geom::{area, chord, hull, split, v2, Aff, Line, V2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Valley,
    Mountain,
}

/// A crease in paper coordinates, as seen from the front of the sheet.
#[derive(Clone, Debug)]
pub struct Crease {
    pub a: V2,
    pub b: V2,
    pub kind: Kind,
    /// Which fold made it (counts up over the sheet's whole life).
    pub born: u32,
    /// A person chose this fold (it's inked in a second pen).
    pub by_hand: bool,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub poly: Vec<V2>,
    pub xf: Aff,
    pub z: i32,
}

impl Layer {
    pub fn face_up(&self) -> bool {
        self.xf.det() > 0.0
    }
    pub fn shape(&self) -> Vec<V2> {
        self.poly.iter().map(|&p| self.xf.apply(p)).collect()
    }
}

/// A fold: the part of the stack left of `line` turns over it. A valley fold
/// brings it up toward the viewer and lays it on top; a mountain fold swings
/// it underneath.
#[derive(Clone, Copy, Debug)]
pub struct Fold {
    pub line: Line,
    pub valley: bool,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub fold: Fold,
    /// Pieces that stay put during the fold.
    pub fixed: Vec<Layer>,
    /// Pieces that turn over, still in their pre-fold places.
    pub moving: Vec<Layer>,
    pub after: Vec<Layer>,
    pub creases: Vec<Crease>,
}

pub fn square() -> Vec<V2> {
    vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]
}

pub fn flat() -> Vec<Layer> {
    vec![Layer { poly: square(), xf: Aff::ID, z: 0 }]
}

pub fn apply(layers: &[Layer], fold: &Fold, born: u32) -> Step {
    let (mut fixed, mut moving, mut creases) = (Vec::new(), Vec::new(), Vec::new());
    for ly in layers {
        let lp = ly.xf.inverse().line(&fold.line);
        let (left, right) = split(&ly.poly, &lp);
        // A reflected layer sees the plane's left as its own right.
        let (mv, st) = if ly.face_up() { (left, right) } else { (right, left) };
        if !mv.is_empty() && !st.is_empty() {
            if let Some((a, b)) = chord(&ly.poly, &lp) {
                let kind = if fold.valley == ly.face_up() { Kind::Valley } else { Kind::Mountain };
                creases.push(Crease { a, b, kind, born, by_hand: false });
            }
        }
        if !st.is_empty() {
            fixed.push(Layer { poly: st, xf: ly.xf, z: ly.z });
        }
        if !mv.is_empty() {
            moving.push(Layer { poly: mv, xf: ly.xf, z: ly.z });
        }
    }
    moving.sort_by_key(|l| l.z);
    fixed.sort_by_key(|l| l.z);
    let r = Aff::reflect(&fold.line);
    let top = layers.iter().map(|l| l.z).max().unwrap_or(0);
    let bottom = layers.iter().map(|l| l.z).min().unwrap_or(0);
    let (mlo, mhi) = (
        moving.iter().map(|l| l.z).min().unwrap_or(0),
        moving.iter().map(|l| l.z).max().unwrap_or(0),
    );
    let mut after = fixed.clone();
    for m in &moving {
        // Turning over reverses the order of the moving layers.
        let z = if fold.valley { top + 1 + (mhi - m.z) } else { bottom - 1 - (m.z - mlo) };
        after.push(Layer { poly: m.poly.clone(), xf: r.after(&m.xf), z });
    }
    // Renumber to 0..n keeping order.
    let mut zs: Vec<i32> = after.iter().map(|l| l.z).collect();
    zs.sort();
    zs.dedup();
    for l in after.iter_mut() {
        l.z = zs.binary_search(&l.z).unwrap() as i32;
    }
    after.sort_by_key(|l| l.z);
    Step { fold: *fold, fixed, moving, after, creases }
}

pub fn landmarks(layers: &[Layer]) -> Vec<V2> {
    let mut pts: Vec<V2> = Vec::new();
    for l in layers {
        for p in l.shape() {
            if pts.iter().all(|q| q.dist(p) > 1e-6) {
                pts.push(p);
            }
        }
    }
    pts
}

pub fn silhouette(layers: &[Layer]) -> Vec<V2> {
    hull(&landmarks(layers))
}

/// Tiny xorshift so a seed reproduces a sheet exactly.
#[derive(Clone)]
pub struct Rng(pub u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axiom {
    Through,
    PointToPoint,
    EdgeToEdge,
}

/// Candidate fold lines of one axiom from the current landmarks.
pub fn candidates(layers: &[Layer], axiom: Axiom, rng: &mut Rng) -> Vec<Line> {
    let h = silhouette(layers);
    let mut pts = h.clone();
    // Midpoints of the outline are landmarks too (folding a corner to a corner
    // finds them on real paper).
    for i in 0..h.len() {
        pts.push((h[i] + h[(i + 1) % h.len()]) * 0.5);
    }
    // A few interior landmarks: where earlier folds left layer corners.
    let mut inner: Vec<V2> = landmarks(layers).into_iter().filter(|p| pts.iter().all(|q| q.dist(*p) > 1e-6)).collect();
    while inner.len() > 10 {
        inner.swap_remove(rng.below(inner.len()));
    }
    pts.extend(inner);
    let mut out = Vec::new();
    match axiom {
        Axiom::Through => {
            for i in 0..pts.len() {
                for j in i + 1..pts.len() {
                    out.extend(Line::through(pts[i], pts[j]));
                }
            }
        }
        Axiom::PointToPoint => {
            for i in 0..pts.len() {
                for j in i + 1..pts.len() {
                    out.extend(Line::bisector(pts[i], pts[j]));
                }
            }
        }
        Axiom::EdgeToEdge => {
            let edges: Vec<Line> =
                (0..h.len()).filter_map(|i| Line::through(h[i], h[(i + 1) % h.len()])).collect();
            for i in 0..edges.len() {
                for j in i + 1..edges.len() {
                    out.extend(Line::angle_bisectors(&edges[i], &edges[j]));
                }
            }
        }
    }
    out
}

/// Smallest piece (as a share of the paper) a fold may create; below this the
/// sheet fills with slivers that read as noise.
const MIN_PIECE: f64 = 0.004;

/// Picks the next fold: a line from an axiom that turns over between 15% and
/// half of the current outline, oriented so the smaller side moves.
pub fn choose(layers: &[Layer], rng: &mut Rng, born: u32) -> Option<Step> {
    let h = silhouette(layers);
    let total = area(&h);
    for _ in 0..12 {
        let axiom = match rng.next() {
            x if x < 0.4 => Axiom::Through,
            x if x < 0.7 => Axiom::PointToPoint,
            _ => Axiom::EdgeToEdge,
        };
        let mut cands: Vec<Line> = candidates(layers, axiom, rng)
            .into_iter()
            .filter_map(|l| {
                let (a, b) = split(&h, &l);
                let (la, lb) = (area(&a), area(&b));
                let small = la.min(lb) / total;
                if !(0.15..=0.5).contains(&small) {
                    return None;
                }
                Some(if la <= lb { l } else { Line { p: l.p, d: -l.d } })
            })
            .collect();
        for _ in 0..8 {
            if cands.is_empty() {
                break;
            }
            let line = cands.swap_remove(rng.below(cands.len()));
            let fold = Fold { line, valley: rng.next() < 0.72 };
            let step = apply(layers, &fold, born);
            let sliver = step.after.iter().any(|l| area(&l.poly) < MIN_PIECE);
            if !sliver && !step.creases.is_empty() {
                return Some(step);
            }
        }
    }
    None
}

/// Up to `n` different next folds to offer a person, each a whole step.
/// Lines that coincide count once.
pub fn options(layers: &[Layer], rng: &mut Rng, born: u32, n: usize) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for _ in 0..n * 8 {
        if out.len() == n {
            break;
        }
        let Some(s) = choose(layers, rng, born) else { break };
        let same = |o: &Step| {
            let (a, b) = (o.fold.line, s.fold.line);
            a.d.cross(b.d).abs() < 1e-6 && a.side(b.p).abs() < 1e-6
        };
        if !out.iter().any(same) {
            out.push(s);
        }
    }
    out
}

/// One evening's worth of folding: fold 3 to 6 times, then unfold.
pub fn plan(rng: &mut Rng, first_born: u32) -> Vec<Step> {
    let want = 3 + rng.below(4);
    let mut layers = flat();
    let mut steps = Vec::new();
    for i in 0..want {
        if area(&silhouette(&layers)) < 0.07 {
            break;
        }
        match choose(&layers, rng, first_born + i as u32) {
            Some(s) => {
                layers = s.after.clone();
                steps.push(s);
            }
            None => break,
        }
    }
    steps
}

// ---------------------------------------------------------------- persistence

pub struct Sheet {
    pub creases: Vec<Crease>,
    pub folds: u32,
    pub cycles: u32,
}

impl Sheet {
    pub fn new() -> Sheet {
        Sheet { creases: Vec::new(), folds: 0, cycles: 0 }
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("foldback 1\nfolds {}\ncycles {}\n", self.folds, self.cycles);
        for c in &self.creases {
            let k = if c.kind == Kind::Valley { 'v' } else { 'm' };
            let hand = if c.by_hand { " h" } else { "" };
            s.push_str(&format!("{k} {} {:.7} {:.7} {:.7} {:.7}{hand}\n", c.born, c.a.x, c.a.y, c.b.x, c.b.y));
        }
        s
    }

    pub fn from_text(t: &str) -> Option<Sheet> {
        let mut lines = t.lines();
        if lines.next()? != "foldback 1" {
            return None;
        }
        let mut sh = Sheet::new();
        for l in lines {
            let f: Vec<&str> = l.split_whitespace().collect();
            match f.as_slice() {
                ["folds", n] => sh.folds = n.parse().ok()?,
                ["cycles", n] => sh.cycles = n.parse().ok()?,
                [k @ ("v" | "m"), g, ax, ay, bx, by, rest @ ..] if rest.is_empty() || rest == ["h"] => {
                    sh.creases.push(Crease {
                        kind: if *k == "v" { Kind::Valley } else { Kind::Mountain },
                        born: g.parse().ok()?,
                        a: v2(ax.parse().ok()?, ay.parse().ok()?),
                        b: v2(bx.parse().ok()?, by.parse().ok()?),
                        by_hand: rest == ["h"],
                    })
                }
                [] => {}
                _ => return None,
            }
        }
        Some(sh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper_area(ls: &[Layer]) -> f64 {
        ls.iter().map(|l| area(&l.poly)).sum()
    }

    #[test]
    fn book_fold_doubles_layers_and_halves_outline() {
        let line = Line::through(v2(0.5, 1.0), v2(0.5, 0.0)).unwrap(); // left side = x > 0.5
        let s = apply(&flat(), &Fold { line, valley: true }, 0);
        assert_eq!(s.after.len(), 2);
        assert!((area(&silhouette(&s.after)) - 0.5).abs() < 1e-9);
        assert_eq!(s.creases.len(), 1);
        assert_eq!(s.creases[0].kind, Kind::Valley);
        let top = s.after.iter().max_by_key(|l| l.z).unwrap();
        assert!(!top.face_up(), "the flap lands on top, back side up");
    }

    #[test]
    fn mountain_fold_goes_underneath() {
        let line = Line::through(v2(0.5, 1.0), v2(0.5, 0.0)).unwrap();
        let s = apply(&flat(), &Fold { line, valley: false }, 0);
        let bottom = s.after.iter().min_by_key(|l| l.z).unwrap();
        assert!(!bottom.face_up());
        assert_eq!(s.creases[0].kind, Kind::Mountain);
    }

    #[test]
    fn second_fold_through_two_layers_makes_a_valley_and_a_mountain() {
        let l1 = Line::through(v2(0.5, 1.0), v2(0.5, 0.0)).unwrap();
        let s1 = apply(&flat(), &Fold { line: l1, valley: true }, 0);
        let l2 = Line::through(v2(0.0, 0.5), v2(0.5, 0.5)).unwrap(); // left = y > 0.5
        let s2 = apply(&s1.after, &Fold { line: l2, valley: true }, 1);
        assert_eq!(s2.creases.len(), 2);
        let kinds: Vec<Kind> = s2.creases.iter().map(|c| c.kind).collect();
        assert!(kinds.contains(&Kind::Valley) && kinds.contains(&Kind::Mountain), "{kinds:?}");
        assert_eq!(s2.after.len(), 4);
    }

    #[test]
    fn random_cycles_conserve_paper_and_keep_creases_on_the_sheet() {
        let mut checked = 0;
        for seed in 1..60u64 {
            let mut rng = Rng::new(seed);
            let steps = plan(&mut rng, 0);
            assert!(!steps.is_empty(), "seed {seed} found no fold at all");
            for s in &steps {
                assert!((paper_area(&s.after) - 1.0).abs() < 1e-9, "seed {seed}: paper lost");
                assert!(s.after.iter().all(|l| area(&l.poly) > 0.0), "seed {seed}: a piece turned inside out");
                for c in &s.creases {
                    for p in [c.a, c.b] {
                        assert!((-1e-7..=1.0 + 1e-7).contains(&p.x) && (-1e-7..=1.0 + 1e-7).contains(&p.y), "seed {seed}: {p:?}");
                    }
                }
                checked += s.creases.len();
            }
        }
        assert!(checked > 100, "only {checked} creases across 59 seeds");
    }

    #[test]
    fn folds_land_on_axiom_lines() {
        // Every crease of the first fold of a fresh sheet must pass through
        // two landmarks, be a bisector of two, or bisect two edges: on a
        // square that means its ends sit at multiples of 1/2 or at angles of
        // 22.5 degrees. Check the weaker property: ends lie on the boundary.
        for seed in 1..30u64 {
            let mut rng = Rng::new(seed);
            let s = choose(&flat(), &mut rng, 0).unwrap();
            for c in &s.creases {
                for p in [c.a, c.b] {
                    let on_edge = p.x.abs() < 1e-7 || (p.x - 1.0).abs() < 1e-7 || p.y.abs() < 1e-7 || (p.y - 1.0).abs() < 1e-7;
                    assert!(on_edge, "seed {seed}: first crease ends inside the paper at {p:?}");
                }
            }
        }
    }

    #[test]
    fn options_are_distinct_folds() {
        let mut total = 0;
        for seed in 1..30u64 {
            let mut rng = Rng::new(seed);
            let os = options(&flat(), &mut rng, 0, 3);
            assert!(!os.is_empty());
            for i in 0..os.len() {
                for j in i + 1..os.len() {
                    let (a, b) = (os[i].fold.line, os[j].fold.line);
                    assert!(!(a.d.cross(b.d).abs() < 1e-6 && a.side(b.p).abs() < 1e-6), "seed {seed}: duplicate option");
                }
            }
            total += os.len();
        }
        assert!(total >= 29 * 3 - 5, "a fresh sheet should nearly always offer three folds ({total})");
    }

    #[test]
    fn text_roundtrip() {
        let mut sh = Sheet::new();
        sh.folds = 7;
        sh.cycles = 2;
        sh.creases.push(Crease { a: v2(0.0, 0.25), b: v2(1.0, 0.75), kind: Kind::Mountain, born: 6, by_hand: false });
        sh.creases.push(Crease { a: v2(0.5, 0.0), b: v2(0.5, 1.0), kind: Kind::Valley, born: 7, by_hand: true });
        let back = Sheet::from_text(&sh.to_text()).unwrap();
        assert_eq!((back.folds, back.cycles, back.creases.len()), (7, 2, 2));
        assert!(!back.creases[0].by_hand && back.creases[1].by_hand);
        // Sheets saved before by-hand folds existed still load.
        let old = "foldback 1\nfolds 1\ncycles 0\nv 0 0.0 0.5 1.0 0.5\n";
        assert_eq!(Sheet::from_text(old).unwrap().creases.len(), 1);
        assert!(Sheet::from_text("foldback 1\nv 0 0 0 1 1 x\n").is_none(), "unknown flag");
        assert_eq!(back.creases[0].kind, Kind::Mountain);
        assert!(back.creases[0].b.dist(v2(1.0, 0.75)) < 1e-6);
        assert!(Sheet::from_text("garbage").is_none());
    }
}
