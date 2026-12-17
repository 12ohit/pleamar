//! A group drawn as pixel art in its own coordinates (`pixel:`): its texels turn with it as
//! rigid squares (not cut again on the screen's grid), the outline rings what is filled, and its
//! picture is painted again only when what it holds changes.
//!
//! Films: `cargo test --release --test pixel_group -- --ignored --test-threads=1`.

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

#[test]
fn the_scene_checks() {
    let dir = home("pixel-check");
    let (ok, said) = check(&tests().join("pixel_group.plm"), &dir.join("home"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok && said.contains(": ok ·"), "{said}");
}

/// What it cannot do is said when the scene is read: without a `size:`, with another effect, nested.
#[test]
fn what_it_does_not_take_is_said() {
    let dir = home("pixel-bad");
    let cases = [
        ("group { pixel: 2\n box { at: 4, 4; size: 4, 4 } }", "size: w, h"),
        ("group { size: 8, 8; pixel: 2; blur: 3\n box { at: 4, 4; size: 4, 4 } }", "`pixel:` and `blur:`"),
        ("group { size: 8, 8; pixel: 2\n group { size: 4, 4; pixel: 1\n box { at: 2, 2; size: 2, 2 } } }", "holds no group with effects"),
        ("group { glow: 4, 50%\n group { size: 4, 4; pixel: 1\n box { at: 2, 2; size: 2, 2 } } }", "holds no group with effects"),
        ("group { size: 8, 8; pixel: 2, sparkle 3\n box { at: 4, 4; size: 4, 4 } }", "`outline`"),
    ];
    for (k, (body, wanted)) in cases.iter().enumerate() {
        let plm = dir.join(format!("bad{k}.plm"));
        std::fs::write(&plm, format!("language 0.16\nscene Bad {{\n    surface {{ size: 40, 40 }}\n    {body}\n}}\n")).unwrap();
        let (ok, said) = check(&plm, &dir.join("home"));
        assert!(!ok && said.contains(wanted), "case {k}: wanted «{wanted}» in:\n{said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn texels_turn_rigid_have_an_outline_and_are_painted_only_when_they_change() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("pixel-film");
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
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_PIXEL_LOG", "1");
    c.arg("--scene").arg(tests().join("pixel_group.plm")).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "2", "--fps", "15"]);
    let done = c.output().expect("pleamar runs");
    let (out, err) = (String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned());
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let f: Vec<image::RgbaImage> = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success() && f.len() > 10, "the film failed:\nstdout: {out}\nstderr: {err}");

    // How many times each picture was painted: the still one under a spinning parent, once; the one
    // whose insides move, again and again.
    let painted = |size: &str| out.lines().filter(|l| l.contains(&format!("pixel · painted {size} texels"))).count();
    assert_eq!(painted("4×4"), 1, "the still, turned group was painted more than once:\n{out}");
    assert_eq!(painted("5×5"), 1, "the still group under a spinning parent was painted again:\n{out}\nstderr: {err}");
    assert!(painted("6×6") >= 5, "the group whose insides move was not painted again as they moved:\n{out}");

    // The turned group, on the last frame: every point well inside a texel (two pixels from its
    // edges) is that texel's colour —red, the green outline on its four sides, nothing on its
    // corners—. A texel cut again on the screen's grid would be a staircase of upright blocks.
    let last = f.last().unwrap();
    let (s, c30) = (30f32.to_radians().sin(), 30f32.to_radians().cos());
    let (bg, red, green) = ([0x20u8, 0x20, 0x20], [255u8, 0, 0], [0u8, 255, 0]);
    let mut seen = [0usize; 3];
    for y in 20..100u32 {
        for x in 20..100u32 {
            // Back into the group's own units (texels of 1, from its 0, 0).
            let (dx, dy) = ((x as f32 + 0.5 - 60.0) / 16.0, (y as f32 + 0.5 - 60.0) / 16.0);
            let (u, v) = (c30 * dx + s * dy + 2.0, -s * dx + c30 * dy + 2.0);
            let margin = 2.0 / 16.0;
            let (fu, fv) = (u - u.floor(), v - v.floor());
            if fu < margin || fu > 1.0 - margin || fv < margin || fv > 1.0 - margin {
                continue;
            }
            let (tx, ty) = (u.floor() as i32, v.floor() as i32);
            let (want, k) = match (tx, ty) {
                (1, 1) => (red, 0),
                (0, 1) | (2, 1) | (1, 0) | (1, 2) => (green, 1),
                _ => (bg, 2),
            };
            let p = last.get_pixel(x, y).0;
            let near = p[..3].iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() <= 2);
            assert!(near, "({x}, {y}) is in texel ({tx}, {ty}) and is {p:?}, wanted {want:?}");
            seen[k] += 1;
        }
    }
    assert!(seen[0] > 100 && seen[1] > 400 && seen[2] > 400, "too few points looked at: {seen:?}");
}

/// Pixel-art pictures inside a `pixel:` group —a canvas the logic draws, a `pixels` PNG— keep their
/// exact colours: the group's picture is painted at several samples a texel, and a sharp image read
/// there must give each sample its own texel, never a blend of it with the next (a red line that
/// came out half orange, a dark frame turned brown).
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn pixel_art_inside_a_pixel_group_keeps_its_colours() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("pixel-images");
    let home = dir.join("home");
    let frames = dir.join("frames");
    let scene = dir.join("scene");
    std::fs::create_dir_all(&frames).unwrap();
    std::fs::create_dir_all(&scene).unwrap();
    // Every texel a colour none of its four neighbours has.
    const COLOURS: [[u8; 3]; 5] = [[0x1c, 0x1b, 0x20], [0xe0, 0x40, 0x60], [0xe0, 0xa4, 0x3a], [0x40, 0x60, 0xe0], [0x40, 0xc0, 0x60]];
    let colour = |x: u32, y: u32| COLOURS[((x * 3 + y) % 5) as usize];
    let png = image::RgbaImage::from_fn(8, 8, |x, y| {
        let c = colour(x, y);
        image::Rgba([c[0], c[1], c[2], 255])
    });
    png.save(scene.join("p.png")).unwrap();
    std::fs::write(
        scene.join("images.plm"),
        "language 0.16\nscene PixelImages {\n    surface { size: 200, 100 }\n    box { from: 0, 0; size: 200, 100; color: #202020 }\n    image t = canvas \"pixel-images-t\", 8, 8\n    image p = pixels \"p.png\", 8, 8\n    group { move: 20, 20; pivot: 0, 0; scale: 8\n        group { size: 8, 8; pixel: 1\n            image t { at: 0, 0; size: 8, 8 } } }\n    group { move: 110, 20; pivot: 0, 0; scale: 8\n        group { size: 8, 8; pixel: 1\n            image p { at: 0, 0; size: 8, 8 } } }\n}\n",
    )
    .unwrap();
    let hex = |c: [u8; 3]| format!("\"#{:02x}{:02x}{:02x}\"", c[0], c[1], c[2]);
    let list = COLOURS.iter().map(|c| hex(*c)).collect::<Vec<_>>().join(", ");
    std::fs::write(
        scene.join("images.luau"),
        format!("local c = {{{list}}}\ncanvas.new(\"pixel-images-t\", 8, 8)\nfor y = 0, 7 do\n    for x = 0, 7 do\n        canvas.set(\"pixel-images-t\", x, y, c[(x * 3 + y) % 5 + 1])\n    end\nend\n"),
    )
    .unwrap();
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
    c.arg("--scene").arg(scene.join("images.plm")).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "1", "--fps", "10"]);
    let done = c.output().expect("pleamar runs");
    let (out, err) = (String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned());
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let last = names.last().map(|p| image::open(p).unwrap().to_rgba8());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed:\nstdout: {out}\nstderr: {err}");
    let last = last.expect("a frame");
    // Each texel is a square of 8: the middle of each (two pixels in from its edges) is its colour.
    for (left, what) in [(20u32, "canvas"), (110, "pixels")] {
        for ty in 0..8u32 {
            for tx in 0..8u32 {
                let want = colour(tx, ty);
                for (dx, dy) in [(2u32, 2u32), (5, 2), (2, 5), (5, 5), (4, 4)] {
                    let (x, y) = (left + tx * 8 + dx, 20 + ty * 8 + dy);
                    let p = last.get_pixel(x, y).0;
                    let near = p[..3].iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() <= 2);
                    assert!(near, "{what}: texel ({tx}, {ty}) at ({x}, {y}) is {p:?}, wanted {want:?}");
                }
            }
        }
    }
}
