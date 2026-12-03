//! foldback: a sheet of paper that remembers every fold.
//!
//! It folds itself under a desk lamp, holds the form, unfolds, and each fold
//! stays on the flat sheet as a crease drawn in origami notation (valley
//! dashed, mountain dash-dot, newest darkest). Over an evening the sheet
//! becomes a crease pattern written by its own history. The sheet persists
//! between runs; starting a new one archives the old drawing as a PNG.

mod controls;
mod geom;
mod paper;
mod render;
mod scene;
mod sdl;

use controls::{Controls, Input};
use paper::Sheet;
use render::{Renderer, DEFAULT_SIZE, TEX};
use scene::Scene;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HELP: &str = "\
foldback: a sheet of paper that remembers every fold

usage: foldback [options]

  --data DIR         where the sheet lives      [$FOLDBACK_DATA; on Linux else
                     ~/.local/share/foldback; elsewhere ./foldback-data]
  --seed N           fold choices (default: from the clock)
  --speed K          run time K times faster
  --window           windowed even on Linux (default: fullscreen on Linux)
  --size WxH         draw at this size (default: the screen's own when
                     fullscreen, else 1024x768)
  --fresh            start a new sheet without archiving the current one
  --idle MINUTES     save and quit after this long with no button pressed
                     (so a handheld can sleep)

checks (no window):
  --frames DIR --at T1,T2,...   write PNG frames at those seconds
  --press T:KEY,...             with --frames: press left/right/a at those seconds
  --cycles N --diagram FILE     run N cycles headless, write the crease drawing
  --bench N                     time N frames of a fold, and a full redraw

keys:  arrows/D-pad/left stick: choose the next fold yourself (A confirms; left alone
       for 8 s it picks the highlighted one); your folds are inked in red
       A/space advance · X/d hold the diagram · Start/p pause
       L1/back/s save the crease drawing · R1/f save the frame
       hold Y/n 2 s: new sheet (the old drawing is kept as a PNG)
       B/guide/Esc/q quit · power button: save and quit
       <data>/controls.txt can map other pads and keys (see the README)
";

struct Args {
    data: PathBuf,
    seed: Option<u64>,
    speed: f64,
    window: bool,
    fresh: bool,
    frames: Option<PathBuf>,
    at: Vec<f64>,
    cycles: Option<u32>,
    diagram: Option<PathBuf>,
    bench: Option<usize>,
    size: Option<(usize, usize)>,
    idle: Option<f64>,
    press: Vec<(f64, String)>,
}

fn args() -> Result<Args, String> {
    let mut a = Args {
        data: default_data(),
        seed: None,
        speed: 1.0,
        window: !cfg!(target_os = "linux"),
        fresh: false,
        frames: None,
        at: Vec::new(),
        cycles: None,
        diagram: None,
        bench: None,
        size: None,
        idle: None,
        press: Vec::new(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or(format!("{k} needs a value"));
        match k.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--data" => a.data = val()?.into(),
            "--seed" => a.seed = Some(val()?.parse().map_err(|_| "bad seed")?),
            "--speed" => a.speed = val()?.parse().map_err(|_| "bad speed")?,
            "--window" => a.window = true,
            "--fresh" => a.fresh = true,
            "--frames" => a.frames = Some(val()?.into()),
            "--at" => {
                a.at = val()?.split(',').map(|s| s.trim().parse::<f64>().map_err(|_| format!("bad time {s}"))).collect::<Result<_, _>>()?
            }
            "--cycles" => a.cycles = Some(val()?.parse().map_err(|_| "bad cycle count")?),
            "--diagram" => a.diagram = Some(val()?.into()),
            "--bench" => a.bench = Some(val()?.parse().map_err(|_| "bad frame count")?),
            "--press" => {
                for item in val()?.split(',') {
                    let (t, k) = item.split_once(':').ok_or("--press wants TIME:KEY,...")?;
                    let k = k.trim().to_lowercase();
                    if !["left", "right", "a"].contains(&k.as_str()) {
                        return Err(format!("--press: unknown key {k} (left, right, a)"));
                    }
                    a.press.push((t.trim().parse().map_err(|_| "bad --press time")?, k));
                }
            }
            "--idle" => {
                let m: f64 = val()?.parse().map_err(|_| "--idle wants minutes")?;
                a.idle = (m > 0.0).then_some(m);
            }
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size wants WxH, like 1280x720")?;
                let (w, h): (usize, usize) = (w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?);
                if w < 64 || h < 48 {
                    return Err("--size is too small".into());
                }
                a.size = Some((w, h));
            }
            other => return Err(format!("unknown option {other} (see --help)")),
        }
    }
    Ok(a)
}

/// Where the sheet lives: $FOLDBACK_DATA, else
/// on Linux the usual per-user data folder, else ./foldback-data.
fn default_data() -> PathBuf {
    if let Some(d) = std::env::var_os("FOLDBACK_DATA") {
        return d.into();
    }
    if cfg!(target_os = "linux") {
        if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
            return PathBuf::from(x).join("foldback");
        }
        if let Some(h) = std::env::var_os("HOME") {
            return PathBuf::from(h).join(".local/share/foldback");
        }
    }
    "foldback-data".into()
}

fn clock_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

fn load(data: &Path) -> Sheet {
    std::fs::read_to_string(data.join("sheet.txt")).ok().and_then(|t| Sheet::from_text(&t)).unwrap_or_else(Sheet::new)
}

fn load_controls(data: &Path) -> Controls {
    let Ok(text) = std::fs::read_to_string(data.join("controls.txt")) else { return Controls::default() };
    let (c, bad) = Controls::parse(&text);
    for b in bad {
        eprintln!("foldback: controls.txt, {b}");
    }
    c
}

fn save(data: &Path, sheet: &Sheet) {
    let _ = std::fs::create_dir_all(data);
    let tmp = data.join("sheet.txt.tmp");
    // Write then rename: a handheld's SD card may be FAT32 and lose power.
    if std::fs::write(&tmp, sheet.to_text()).is_ok() {
        let _ = std::fs::rename(&tmp, data.join("sheet.txt"));
    }
}

fn write_png(path: &Path, px: &[u32], w: usize, h: usize) -> std::io::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(std::io::Error::other)?;
    let bytes: Vec<u8> = px.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
    wr.write_image_data(&bytes).map_err(std::io::Error::other)
}

/// Write an image as `<data>/<folder>/<name>-001.png`, the next free number.
fn keep(data: &Path, folder: &str, name: &str, px: &[u32], w: usize, h: usize) -> Option<PathBuf> {
    let dir = data.join(folder);
    std::fs::create_dir_all(&dir).ok()?;
    let n = (1..100_000).find(|i| !dir.join(format!("{name}-{i:03}.png")).exists())?;
    let p = dir.join(format!("{name}-{n:03}.png"));
    write_png(&p, px, w, h).ok()?;
    Some(p)
}

/// Keep the finished drawing when a new sheet starts: sheets/sheet-001.png, ...
fn archive(data: &Path, r: &Renderer) -> Option<PathBuf> {
    keep(data, "sheets", "sheet", &r.front, TEX, TEX)
}

struct Engine {
    r: Renderer,
    layers: scene::Layers,
    fb: Vec<u32>,
    lamp_at: f64,
    lamp_gen: u64,
    ink_gen: u64,
    /// What the last drawn frame showed; an equal key means skip the redraw.
    last: Option<((usize, u64), u64, u64)>,
    /// Live runs ink on another thread so a landing fold doesn't stutter.
    inker: Option<Background>,
    /// Milliseconds the last frame spent on ink, and on drawing (for slow-frame logs).
    split: (f64, f64),
}

struct Background {
    jobs: std::sync::mpsc::Sender<(Vec<paper::Crease>, u32)>,
    done: std::sync::mpsc::Receiver<(Vec<u32>, Vec<u32>)>,
    /// A job is out; another change waits for it (only the newest is worth inking).
    busy: bool,
    again: bool,
}

impl Engine {
    fn new(scene: &Scene) -> Engine {
        let (w, h) = (scene.w, scene.h);
        let mut r = Renderer::new(w, h);
        r.light(&scene::lamp(scene.clock, w, h));
        Engine {
            r,
            layers: scene::Layers::new(w, h),
            fb: vec![0; w * h],
            lamp_at: scene.clock,
            lamp_gen: 0,
            ink_gen: 0,
            last: None,
            inker: None,
            split: (0.0, 0.0),
        }
    }

    /// Ink on a background thread from now on.
    fn ink_in_background(&mut self) {
        let (jobs, done) = render::spawn_inker(self.r.paper());
        self.inker = Some(Background { jobs, done, busy: false, again: false });
    }

    /// Draws the frame if anything changed since the last one; says whether it did.
    fn frame(&mut self, s: &mut Scene) -> bool {
        let t_ink = Instant::now();
        let latest = s.sheet.folds.saturating_sub(1);
        match &mut self.inker {
            None => {
                if s.ink_dirty {
                    self.r.ink(&s.sheet.creases, latest);
                    s.ink_dirty = false;
                    self.ink_gen += 1;
                }
            }
            Some(bg) => {
                if let Ok((front, back)) = bg.done.try_recv() {
                    self.r.set_ink(front, back);
                    self.ink_gen += 1;
                    bg.busy = false;
                }
                if s.ink_dirty {
                    s.ink_dirty = false;
                    bg.again = true;
                }
                if bg.again && !bg.busy {
                    bg.again = false;
                    bg.busy = bg.jobs.send((s.sheet.creases.clone(), latest)).is_ok();
                }
            }
        }
        // The lamp drifts over the hour. Relighting costs ~120 ms on a
        // small ARM board, so it happens only in the diagram hold, where the picture
        // is still and one slow frame can't be seen: about once a cycle.
        if s.in_diagram_hold() && s.clock - self.lamp_at > 20.0 {
            self.lamp_at = s.clock;
            self.r.light(&scene::lamp(self.lamp_at, s.w, s.h));
            self.lamp_gen += 1;
        }
        let ink_ms = t_ink.elapsed().as_secs_f64() * 1000.0;
        let key = (s.redraw_key(), self.ink_gen, self.lamp_gen);
        if self.last == Some(key) {
            return false;
        }
        let lamp = scene::lamp(self.lamp_at, s.w, s.h);
        let t_draw = Instant::now();
        scene::draw(&self.r, &mut self.layers, &mut self.fb, &s.view(), &lamp, self.lamp_gen, self.ink_gen);
        self.split = (ink_ms, t_draw.elapsed().as_secs_f64() * 1000.0);
        self.last = Some(key);
        true
    }
}

fn main() {
    let a = match args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("foldback: {e}");
            std::process::exit(2);
        }
    };
    let sheet = if a.fresh { Sheet::new() } else { load(&a.data) };
    let seed = a.seed.unwrap_or_else(clock_seed);
    let headless = a.frames.is_some() || a.cycles.is_some() || a.bench.is_some();
    // Live runs ask SDL for the screen's size first; checks use --size or DEFAULT_SIZE.
    let mut sdl = None;
    let (w, h) = if headless {
        a.size.unwrap_or(DEFAULT_SIZE)
    } else {
        match sdl::Sdl::open(a.size, !a.window, load_controls(&a.data)) {
            Ok(x) => {
                let wh = (x.w, x.h);
                sdl = Some(x);
                wh
            }
            Err(e) => {
                eprintln!("foldback: {e}");
                std::process::exit(1);
            }
        }
    };
    let mut s = Scene::new(sheet, seed, w, h);

    if let Some(dir) = &a.frames {
        std::fs::create_dir_all(dir).expect("frames dir");
        let mut e = Engine::new(&s);
        let mut times = a.at.clone();
        times.sort_by(f64::total_cmp);
        let mut presses = a.press.clone();
        presses.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut presses = presses.into_iter().peekable();
        let mut t = 0.0;
        for target in times {
            while t + 1e-9 < target {
                let dt = (target - t).min(1.0 / 30.0);
                s.advance(dt);
                t += dt;
                while presses.peek().is_some_and(|p| p.0 <= t) {
                    let (_, k) = presses.next().unwrap();
                    match k.as_str() {
                        "left" => {
                            s.steer(scene::Steer::Prev);
                        }
                        "right" => {
                            s.steer(scene::Steer::Next);
                        }
                        _ => {
                            if !s.steer(scene::Steer::Confirm) {
                                s.skip();
                            }
                        }
                    }
                }
            }
            e.frame(&mut s);
            let p = dir.join(format!("frame-{:07.2}.png", target));
            write_png(&p, &e.fb, w, h).expect("png");
            println!("{}", p.display());
        }
        return;
    }

    if let Some(n) = a.cycles {
        let target = s.sheet.cycles + n;
        while s.sheet.cycles < target {
            s.advance(0.25);
        }
        let mut r = Renderer::new(w, h);
        r.ink(&s.sheet.creases, s.sheet.folds.saturating_sub(1));
        println!("{} cycles, {} folds, {} creases", s.sheet.cycles, s.sheet.folds, s.sheet.creases.len());
        save(&a.data, &s.sheet);
        if let Some(p) = &a.diagram {
            write_png(p, &r.front, TEX, TEX).expect("png");
            println!("{}", p.display());
        }
        return;
    }

    if let Some(n) = a.bench {
        let mut e = Engine::new(&s);
        // Get to the middle of the first fold, where there is most to draw.
        while s.view().moving.is_empty() {
            s.advance(0.1);
        }
        s.advance(1.2);
        let mid = s.view();
        let t0 = Instant::now();
        for _ in 0..n {
            s.advance(1.0 / 30.0);
            e.frame(&mut s);
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("{w}x{h}: {ms:.2} ms per frame while a flap turns ({:.0} fps possible)", 1000.0 / ms);
        // A frame where the camera moved: everything is redrawn.
        let (v, lamp) = (mid, scene::lamp(e.lamp_at, w, h));
        let t1 = Instant::now();
        for _ in 0..n.min(30) {
            let mut fresh = scene::Layers::new(w, h);
            scene::draw(&e.r, &mut fresh, &mut e.fb, &v, &lamp, 0, 0);
        }
        println!("  full redraw: {:.2} ms", t1.elapsed().as_secs_f64() * 1000.0 / n.min(30) as f64);
        let t2 = Instant::now();
        for _ in 0..n.min(30) {
            e.r.mat(&mut e.fb, &v.cam, &lamp);
        }
        println!("  of which the mat: {:.2} ms", t2.elapsed().as_secs_f64() * 1000.0 / n.min(30) as f64);
        // Where a turning-flap frame goes: copying the cached layer, the flap's
        // shadow, painting the flap.
        let m = n.min(30) as f64;
        let src = e.fb.clone();
        let t3 = Instant::now();
        for _ in 0..n.min(30) {
            e.fb.copy_from_slice(&src);
        }
        println!("  copy cached layer: {:.2} ms", t3.elapsed().as_secs_f64() * 1000.0 / m);
        let t4 = Instant::now();
        for _ in 0..n.min(30) {
            for f in &v.moving {
                let pts: Vec<[f64; 3]> = f.poly.iter().map(|&p| f.at(p)).collect();
                e.r.shadow(&mut e.fb, &pts, 0.0, &v.cam, &lamp, 0.3);
            }
        }
        println!("  flap shadow: {:.2} ms", t4.elapsed().as_secs_f64() * 1000.0 / m);
        let t5 = Instant::now();
        for _ in 0..n.min(30) {
            for f in &v.moving {
                e.r.facet(&mut e.fb, f, &v.cam, &lamp, 1.0);
            }
        }
        println!("  flap paper ({} facets): {:.2} ms", v.moving.len(), t5.elapsed().as_secs_f64() * 1000.0 / m);
        let t6 = Instant::now();
        for _ in 0..n.min(30) {
            for f in &v.moving {
                e.r.outline(&mut e.fb, f, &v.cam, 0.55);
            }
        }
        println!("  flap edges: {:.2} ms", t6.elapsed().as_secs_f64() * 1000.0 / m);
        // Inking: once from scratch (startup with a long-used sheet), then the
        // per-fold update that only redraws recent creases.
        let latest = s.sheet.folds.saturating_sub(1);
        let mut fresh = Renderer::new(w, h);
        let t7 = Instant::now();
        fresh.ink(&s.sheet.creases, latest);
        println!("  ink a {}-crease sheet from scratch: {:.0} ms", s.sheet.creases.len(), t7.elapsed().as_secs_f64() * 1000.0);
        let t8 = Instant::now();
        fresh.ink(&s.sheet.creases, latest);
        println!("  ink update when a fold lands: {:.0} ms", t8.elapsed().as_secs_f64() * 1000.0);
        return;
    }

    let mut sdl = sdl.expect("opened above");
    eprintln!("foldback: drawing at {w}x{h}");
    let mut e = Engine::new(&s);
    e.ink_in_background();
    let mut last = Instant::now();
    let mut y_down: Option<Instant> = None;
    let mut last_input = Instant::now();
    // FOLDBACK_DEBUG=1 logs inputs and segment changes.
    let debug = std::env::var_os("FOLDBACK_DEBUG").is_some();
    let started = Instant::now();
    let mut last_seg = String::new();
    // Once a minute, how long frames took.
    let (mut drawn, mut draw_ms, mut worst_ms, mut since) = (0u32, 0.0f64, 0.0f64, Instant::now());
    'run: loop {
        let events = sdl.events();
        if !events.is_empty() {
            last_input = Instant::now();
        }
        for i in events {
            if debug {
                eprintln!("foldback: {:7.2}s input {i:?} during {}", started.elapsed().as_secs_f64(), s.segment());
            }
            match i {
                Input::Quit => break 'run,
                Input::Advance => {
                    // A confirms a fold being chosen; otherwise it skips ahead.
                    if !s.steer(scene::Steer::Confirm) {
                        s.skip();
                    }
                }
                Input::Left | Input::Up => {
                    s.steer(scene::Steer::Prev);
                }
                Input::Right | Input::Down => {
                    s.steer(scene::Steer::Next);
                }
                Input::Diagram => s.diagram_lock = !s.diagram_lock,
                Input::Pause => s.paused = !s.paused,
                Input::NewDown => y_down = Some(Instant::now()),
                Input::NewUp => y_down = None,
                Input::Power => {
                    eprintln!("foldback: power button, saving and quitting");
                    break 'run;
                }
                Input::SaveDrawing => match keep(&a.data, "drawings", "drawing", &e.r.front, TEX, TEX) {
                    Some(p) => eprintln!("foldback: saved {}", p.display()),
                    None => eprintln!("foldback: could not save the drawing in {}", a.data.display()),
                },
                Input::SaveFrame => match keep(&a.data, "frames", "frame", &e.fb, w, h) {
                    Some(p) => eprintln!("foldback: saved {}", p.display()),
                    None => eprintln!("foldback: could not save the frame in {}", a.data.display()),
                },
                Input::Other => {}
            }
        }
        if let Some(m) = a.idle {
            if last_input.elapsed() >= Duration::from_secs_f64(m * 60.0) {
                eprintln!("foldback: no buttons for {m} minutes, saving and quitting");
                break 'run;
            }
        }
        if y_down.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) {
            y_down = None;
            if !s.sheet.creases.is_empty() {
                if let Some(p) = archive(&a.data, &e.r) {
                    eprintln!("foldback: kept {}", p.display());
                }
            }
            s.new_sheet();
            save(&a.data, &s.sheet);
        }
        let now = Instant::now();
        let dt = (now - last).as_secs_f64().min(0.1) * a.speed;
        last = now;
        s.advance(dt);
        if debug && s.segment() != last_seg {
            last_seg = s.segment();
            eprintln!("foldback: {:7.2}s {last_seg} (dt {dt:.3})", started.elapsed().as_secs_f64());
        }
        if s.cycle_done {
            s.cycle_done = false;
            save(&a.data, &s.sheet);
        }
        if since.elapsed() >= Duration::from_secs(60) {
            if drawn > 0 {
                eprintln!(
                    "foldback: {drawn} frames drawn in the last minute, {:.1} ms on average, {worst_ms:.1} ms at worst",
                    draw_ms / drawn as f64
                );
            }
            (drawn, draw_ms, worst_ms, since) = (0, 0.0, 0.0, Instant::now());
        }
        let t_draw = Instant::now();
        if !e.frame(&mut s) {
            // Nothing changed (a hold, a pause): don't burn the battery.
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        let ms = t_draw.elapsed().as_secs_f64() * 1000.0;
        if debug && ms > 60.0 {
            eprintln!(
                "foldback: {:7.2}s slow frame {ms:.0} ms during {} (ink {:.0}, draw {:.0})",
                started.elapsed().as_secs_f64(),
                s.segment(),
                e.split.0,
                e.split.1
            );
        }
        (drawn, draw_ms, worst_ms) = (drawn + 1, draw_ms + ms, worst_ms.max(ms));
        sdl.present(&e.fb, w);
        let spent = now.elapsed();
        if spent < Duration::from_millis(33) {
            std::thread::sleep(Duration::from_millis(33) - spent);
        }
    }
    save(&a.data, &s.sheet);
}
