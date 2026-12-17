//! `steps:` on a box: its rounded corners drawn as a pixel staircase, in its own coordinates, with
//! every pixel in or out (none half covered), the outline following the steps, and `steps: 0` the
//! smooth corners of always. And `caret: block` on an input: a solid block one letter wide that
//! blinks on and off, never in between.
//!
//! Films: `cargo test --release --test stepped_corners -- --include-ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn home(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{tag}-{}", std::process::id()));
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(dir.join("home").join(d)).unwrap();
    }
    dir
}

fn check(plm: &Path, home: &Path) -> (bool, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_pleamar"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .arg("--check")
        .arg(plm)
        .output()
        .expect("pleamar --check runs");
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

/// Films a scene and gives back its frames, in order.
fn film(scene: &Path, dir: &Path, args: &[&str]) -> Vec<image::RgbaImage> {
    let home = dir.join("home");
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PLEAMAR_SOCKETS", home.join("run"))
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_SCENE_CACHE", "off")
        .env("PLEAMAR_READ_AHEAD", "off");
    c.arg("--scene").arg(scene).arg("--film").arg(&frames).arg("--no-hud").args(args);
    let done = c.output().expect("pleamar runs");
    let (out, err) = (String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned());
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let f: Vec<image::RgbaImage> = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    assert!(done.status.success() && !f.is_empty(), "the film failed:\nstdout: {out}\nstderr: {err}");
    f
}

/// The staircase, as the docs say it: in each corner, a cell of `s` by `s` counted from the corner
/// is filled when its middle is inside the rounding of radius `r`. Whether the point `(x, y)` of a
/// box of `w` by `h` from its 0, 0 is filled.
fn in_stepped(x: f32, y: f32, w: f32, h: f32, r: f32, s: f32) -> bool {
    if x < 0.0 || y < 0.0 || x > w || y > h {
        return false;
    }
    // How far in from the nearest side, on each axis; the cell that is in from the corner.
    let (ux, uy) = (x.min(w - x), y.min(h - y));
    if ux >= r || uy >= r {
        return true;
    }
    let (i, j) = ((ux / s).floor(), (uy / s).floor());
    let (cx, cy) = ((i + 0.5) * s, (j + 0.5) * s);
    cx >= r || cy >= r || (r - cx).hypot(r - cy) <= r
}

/// Whether the box's staircase passes within `t` of a point, measured square (the largest of the
/// two axes): what an outline of `stroke: 2 t` covers. Looked for on a grid of twentieths.
fn within(x: f32, y: f32, t: f32, w: f32, h: f32, r: f32, s: f32) -> bool {
    let inside = in_stepped(x, y, w, h, r, s);
    let n = (t / 0.05).round() as i32;
    (-n..=n).any(|i| (-n..=n).any(|j| in_stepped(x + i as f32 * 0.05, y + j as f32 * 0.05, w, h, r, s) != inside))
}

fn near(p: [u8; 4], want: [u8; 3]) -> bool {
    p[..3].iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() <= 2)
}

#[test]
fn the_scenes_check() {
    let dir = home("steps-check");
    for plm in ["stepped_corners.plm", "block_caret.plm"] {
        let (ok, said) = check(&tests().join(plm), &dir.join("home"));
        assert!(ok && said.contains(": ok ·"), "{plm}: {said}");
    }
    // A caret is a bar or a block.
    let bad = dir.join("bad.plm");
    std::fs::write(&bad, "language 0.17\nscene Bad {\n    surface { size: 40, 40 }\n    text q = \"\"\n    input q { at: 0, 0; width: 30; caret: underline }\n}\n").unwrap();
    let (ok, said) = check(&bad, &dir.join("home"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!ok && said.contains("bar") && said.contains("block"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn stepped_corners_are_a_crisp_staircase_at_any_scale_and_their_outline_follows() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("steps-film");
    let f = film(&tests().join("stepped_corners.plm"), &dir, &["--seconds", "0.5", "--fps", "4"]);
    let _ = std::fs::remove_dir_all(&dir);
    let last = f.last().unwrap();
    let (bg, red, green, blue) = ([0x20u8, 0x20, 0x20], [255u8, 0, 0], [0u8, 255, 0], [0x40u8, 0x60, 0xe0]);

    // At 1×, with its steps from a prop: every pixel of the box and round it is the box's red or
    // the background, as the staircase says, none half covered.
    let mut stepped = 0;
    for y in 6..44u32 {
        for x in 6..54u32 {
            let inside = in_stepped(x as f32 + 0.5 - 10.0, y as f32 + 0.5 - 10.0, 40.0, 30.0, 8.0, 2.0);
            let want = if inside { red } else { bg };
            let p = last.get_pixel(x, y).0;
            assert!(near(p, want), "stepped box at 1×: ({x}, {y}) is {p:?}, wanted {want:?}");
            stepped += (!inside && x >= 10 && x < 50 && y >= 10 && y < 40) as usize;
        }
    }
    // It is a staircase: the corner's pixel is out, and the first row is cut by more than the second.
    assert!(stepped > 20, "no corner was cut ({stepped} pixels)");
    let row = |y: u32| (10..50u32).filter(|x| near(last.get_pixel(*x, y).0, red)).count();
    assert!(row(10) < row(12) && row(12) < row(16), "the rows do not widen as a staircase: {} {} {}", row(10), row(12), row(16));
    assert_eq!(row(10), row(11), "a step is two pixels tall at steps: 2");

    // `steps: 0` is the box with no `steps:`, pixel by pixel, and that one has soft corners.
    let mut soft = 0;
    for y in 6..44u32 {
        for x in 0..48u32 {
            let (a, b) = (last.get_pixel(56 + x, y).0, last.get_pixel(106 + x, y).0);
            assert_eq!(a, b, "steps: 0 differs from no steps at ({}, {y})", 56 + x);
            soft += (!near(a, red) && !near(a, bg)) as usize;
        }
    }
    assert!(soft > 8, "a smooth corner should have pixels between red and the background: {soft}");

    // The outline (`stroke: 2`, one unit either side of the edge) follows the staircase, square.
    for y in 54..96u32 {
        for x in 4..56u32 {
            let (px, py) = (x as f32 + 0.5 - 10.0, y as f32 + 0.5 - 60.0);
            // Pixel middles are half a pixel from the edges or more: within 0.6 is within the band.
            let want = if within(px, py, 0.6, 40.0, 30.0, 8.0, 2.0) { green } else { bg };
            let p = last.get_pixel(x, y).0;
            assert!(near(p, want), "outline: ({x}, {y}) is {p:?}, wanted {want:?}");
        }
    }

    // Under a group that turns it 90° and doubles it, the staircase turns and grows with it: steps
    // of four pixels, still every pixel whole. The group's point (x, y) goes to (150 - 2y, 60 + 2x).
    let mut cut = 0;
    for y in 56..124u32 {
        for x in 106..154u32 {
            let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (lx, ly) = ((sy - 60.0) / 2.0, (150.0 - sx) / 2.0);
            let inside = in_stepped(lx, ly, 30.0, 20.0, 6.0, 2.0);
            let want = if inside { blue } else { bg };
            let p = last.get_pixel(x, y).0;
            assert!(near(p, want), "turned and doubled: ({x}, {y}) is {p:?}, wanted {want:?}");
            cut += (!inside && (0.0..30.0).contains(&lx) && (0.0..20.0).contains(&ly)) as usize;
        }
    }
    assert!(cut > 40, "the turned box's corners were not cut: {cut}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_block_caret_is_a_solid_letter_cell_that_blinks_on_and_off() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("caret-film");
    // Clicked, "ab" typed, and the cursor taken back before the b: the block is the b's cell.
    let f = film(&tests().join("block_caret.plm"), &dir, &["--seconds", "2", "--fps", "20", "--mouse", "100,22@100 click@150 type:ab@250 key:Left@400"]);
    let _ = std::fs::remove_dir_all(&dir);
    let yellow = [0xffu8, 0xcc, 0x00];
    // In each frame, the caret's pixels: its box, how many, and how many look half yellow.
    let mut on = Vec::new();
    for (k, frame) in f.iter().enumerate() {
        let (mut x0, mut y0, mut x1, mut y1, mut n, mut half) = (u32::MAX, u32::MAX, 0, 0, 0, 0);
        for y in 0..60u32 {
            for x in 0..240u32 {
                let p = frame.get_pixel(x, y).0;
                if near(p, yellow) {
                    (x0, y0, x1, y1, n) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y), n + 1);
                } else if p[0] > 0x60 && p[2] < 0x60 && p[1] > 0x40 {
                    // Yellowish but not yellow: a caret fading would be this.
                    half += 1;
                }
            }
        }
        assert!(half <= 2, "frame {k}: {half} pixels are a faded caret");
        if n > 0 {
            let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
            assert_eq!(n, w * h, "frame {k}: the caret is not a solid block ({w}×{h}, {n} pixels)");
            assert!((4..=14).contains(&w) && (10..=24).contains(&h), "frame {k}: a block of {w}×{h} is not one letter of 16 px");
            // Before typing it is at the start; once back before the b (0.4 s), after the a.
            if k as f32 / 20.0 >= 0.45 {
                assert!(x0 > 16 + 3, "frame {k}: the block starts at {x0}, not after the a");
            } else if k as f32 / 20.0 < 0.25 {
                assert_eq!(x0, 16, "frame {k}: an empty field's block is not at its start");
            }
        }
        on.push(n > 0);
    }
    // After the last key (0.4 s) it is on for about half a second, then off, then on again.
    let at = |t: f32| on[((t * 20.0) as usize).min(on.len() - 1)];
    assert!(at(0.6) && at(0.8), "the block is not on right after typing: {on:?}");
    assert!(!at(1.1) && !at(1.3), "the block does not blink off: {on:?}");
    assert!(at(1.6), "the block does not come back: {on:?}");
}
