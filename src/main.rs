//! foldback: a sheet of paper that remembers every fold.
//!
//! It folds itself under a desk lamp, holds the form, unfolds, and each fold
//! stays on the flat sheet as a crease drawn in origami notation (valley
//! dashed, mountain dash-dot, newest darkest). Over an evening the sheet
//! becomes a crease pattern written by its own history. The sheet persists
//! between runs; starting a new one archives the old drawing as a PNG.

mod geom;
mod paper;
mod render;
mod scene;
mod sdl;

use paper::Sheet;
use render::{Renderer, H, TEX, W};
use scene::Scene;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HELP: &str = "\
foldback: a sheet of paper that remembers every fold

usage: foldback [options]

  --data DIR         where the sheet lives      [$FOLDBACK_DATA, else ./foldback-data]
  --seed N           fold choices (default: from the clock)
  --speed K          run time K times faster
  --window           windowed even on Linux (default: fullscreen on Linux)
  --fresh            start a new sheet without archiving the current one

checks (no window):
  --frames DIR --at T1,T2,...   write PNG frames at those seconds
  --cycles N --diagram FILE     run N cycles headless, write the crease drawing
  --bench N                     time N frames of the fold animation

keys:  A/space advance · X/d hold the diagram · Start/p pause
       hold Y/n 2 s: new sheet (the old drawing is kept as a PNG) · B/Menu/Esc quit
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
}

fn args() -> Result<Args, String> {
    let mut a = Args {
        data: std::env::var_os("FOLDBACK_DATA").map(PathBuf::from).unwrap_or_else(|| "foldback-data".into()),
        seed: None,
        speed: 1.0,
        window: !cfg!(target_os = "linux"),
        fresh: false,
        frames: None,
        at: Vec::new(),
        cycles: None,
        diagram: None,
        bench: None,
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
            other => return Err(format!("unknown option {other} (see --help)")),
        }
    }
    Ok(a)
}

fn clock_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

fn load(data: &Path) -> Sheet {
    std::fs::read_to_string(data.join("sheet.txt")).ok().and_then(|t| Sheet::from_text(&t)).unwrap_or_else(Sheet::new)
}

fn save(data: &Path, sheet: &Sheet) {
    let _ = std::fs::create_dir_all(data);
    let tmp = data.join("sheet.txt.tmp");
    // Write then rename: the Brick's SD card is FAT32 and may lose power.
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

/// Keep the finished drawing: sheets/sheet-001.png, -002, ...
fn archive(data: &Path, r: &Renderer) -> Option<PathBuf> {
    let dir = data.join("sheets");
    std::fs::create_dir_all(&dir).ok()?;
    let n = (1..10000).find(|i| !dir.join(format!("sheet-{i:03}.png")).exists())?;
    let p = dir.join(format!("sheet-{n:03}.png"));
    write_png(&p, &r.front, TEX, TEX).ok()?;
    Some(p)
}

struct Engine {
    r: Renderer,
    fb: Vec<u32>,
    lamp_at: f64,
}

impl Engine {
    fn new(scene: &Scene) -> Engine {
        let mut r = Renderer::new();
        r.light(&scene::lamp(scene.clock));
        Engine { r, fb: vec![0; W * H], lamp_at: scene.clock }
    }
    fn frame(&mut self, s: &mut Scene) {
        if s.ink_dirty {
            self.r.ink(&s.sheet.creases, s.sheet.folds.saturating_sub(1));
            s.ink_dirty = false;
        }
        // The lamp drifts over minutes; relight the desk every 20 s.
        if s.clock - self.lamp_at > 20.0 {
            self.r.light(&scene::lamp(s.clock));
            self.lamp_at = s.clock;
        }
        scene::draw(&self.r, &mut self.fb, &s.view(), &scene::lamp(s.clock));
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
    let mut s = Scene::new(sheet, a.seed.unwrap_or_else(clock_seed));

    if let Some(dir) = &a.frames {
        std::fs::create_dir_all(dir).expect("frames dir");
        let mut e = Engine::new(&s);
        let mut times = a.at.clone();
        times.sort_by(f64::total_cmp);
        let mut t = 0.0;
        for target in times {
            while t + 1e-9 < target {
                let dt = (target - t).min(1.0 / 30.0);
                s.advance(dt);
                t += dt;
            }
            e.frame(&mut s);
            let p = dir.join(format!("frame-{:07.2}.png", target));
            write_png(&p, &e.fb, W, H).expect("png");
            println!("{}", p.display());
        }
        return;
    }

    if let Some(n) = a.cycles {
        let target = s.sheet.cycles + n;
        while s.sheet.cycles < target {
            s.advance(0.25);
        }
        let mut r = Renderer::new();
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
        let t0 = Instant::now();
        for _ in 0..n {
            s.advance(1.0 / 30.0);
            e.frame(&mut s);
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("{ms:.2} ms/frame over {n} frames ({:.0} fps possible)", 1000.0 / ms);
        let (cam, lamp) = (s.camera(), scene::lamp(s.clock));
        let t1 = Instant::now();
        for _ in 0..n {
            e.r.mat(&mut e.fb, &cam, &lamp);
        }
        println!("  of which the mat: {:.2} ms", t1.elapsed().as_secs_f64() * 1000.0 / n as f64);
        return;
    }

    let mut sdl = match sdl::Sdl::open(W, H, !a.window) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("foldback: {e}");
            std::process::exit(1);
        }
    };
    let mut e = Engine::new(&s);
    let mut last = Instant::now();
    let mut y_down: Option<Instant> = None;
    let mut drawn_once = false;
    'run: loop {
        for i in sdl.events() {
            match i {
                sdl::Input::Quit => break 'run,
                sdl::Input::Advance => s.skip(),
                sdl::Input::Diagram => s.diagram_lock = !s.diagram_lock,
                sdl::Input::Pause => s.paused = !s.paused,
                sdl::Input::NewDown => y_down = Some(Instant::now()),
                sdl::Input::NewUp => y_down = None,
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
        if s.cycle_done {
            s.cycle_done = false;
            save(&a.data, &s.sheet);
        }
        if s.still() && drawn_once {
            // Nothing moves in the diagram hold: don't burn the battery.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        e.frame(&mut s);
        sdl.present(&e.fb, W);
        drawn_once = true;
        let spent = now.elapsed();
        if spent < Duration::from_millis(33) {
            std::thread::sleep(Duration::from_millis(33) - spent);
        }
    }
    save(&a.data, &s.sheet);
}
