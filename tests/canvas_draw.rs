//! A pixel canvas the logic draws on (`image hero = canvas "hero", W, H`, the `canvas` table): its sheet is
//! drawn from memory, each pixel a sharp square.
//!
//! Films: `cargo test --release --test canvas_draw -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

const FPS: u32 = 20;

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

#[test]
fn the_scene_checks() {
    let dir = home("canvas-check");
    let home = dir.join("home");
    let done = Command::new(env!("CARGO_BIN_EXE_pleamar"))
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .arg("--check")
        .arg(tests().join("canvas_draw.plm"))
        .output()
        .expect("pleamar --check runs");
    let _ = std::fs::remove_dir_all(&dir);
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success() && said.contains(": ok ·"), "{said}");
}

/// A canvas's name that is not one is an error that says so, at compile time.
#[test]
fn a_bad_canvas_name_is_said() {
    let dir = home("canvas-bad");
    let home = dir.join("home");
    let plm = dir.join("bad.plm");
    std::fs::write(&plm, "language 0.15\nscene Bad {\n    surface { size: 40, 40 }\n    image x = canvas \"a b\", 40, 40\n    image x { at: 0, 0; size: 40, 40 }\n}\n").unwrap();
    let done = Command::new(env!("CARGO_BIN_EXE_pleamar"))
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .arg("--check")
        .arg(&plm)
        .output()
        .expect("pleamar --check runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!done.status.success() && said.contains("canvas's name"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn what_the_logic_draws_is_shown_as_sharp_squares() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("canvas-film");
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
    c.arg("--scene").arg(tests().join("canvas_draw.plm")).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "2", "--fps", &FPS.to_string(), "--mouse", "emit:draw@300"]);
    let done = c.output().expect("pleamar runs");
    let (out, err) = (String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned());
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let f: Vec<image::RgbaImage> = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success() && !f.is_empty(), "the film failed:\nstdout: {out}\nstderr: {err}");

    let (bg, red, blue, green, white) = ([0x20, 0x20, 0x20], [255, 0, 0], [0, 0, 255], [0, 255, 0], [255, 255, 255]);
    // Before the logic draws: nothing but the background.
    let first = &f[1];
    assert_eq!(first.get_pixel(26, 14).0[..3], bg, "something drawn before `draw`");
    let last = f.last().unwrap();
    for (top, what) in [(8u32, "hero"), (54, "copy")] {
        let px = |x: u32, y: u32| last.get_pixel(x, top + y).0;
        let is = |x: u32, y: u32, want: [u8; 3]| {
            let p = px(x, y);
            assert!(p[..3] == want && p[3] == 255, "{what}: ({x}, {y}) is {p:?}, wanted {want:?}");
        };
        // Frame 1 starts at x 20: its pixel (1, 1) is the square 24..28 × 4..8, sharp all round.
        for (x, y) in [(24, 4), (27, 4), (24, 7), (27, 7), (26, 5)] {
            is(x, y, red);
        }
        for (x, y) in [(23, 5), (28, 5), (26, 3), (26, 8)] {
            is(x, y, bg);
        }
        // Frame 2 starts at x 60: its line is the row 5, 20..24 down.
        for x in [60, 61, 80, 99] {
            for y in [20, 23] {
                is(x, y, blue);
            }
        }
        is(80, 19, bg);
        is(80, 24, bg);
        // Frame 3 starts at x 100: a white wall round the edge, green inside, nothing out of it.
        is(100, 0, white);
        is(103, 39, white);
        is(104, 4, green);
        is(135, 35, green);
        is(120, 20, green);
        // Frame 4 is empty.
        is(120 + 20, 20, bg);
    }
}

/// A unit's own logic (a piece's `NAME.luau` beside its `NAME.plm`) draws on the canvases its library
/// declares, and they are its own: two units mounted side by side and the scene all name their canvas
/// `"sheet"`, and each shows its own colour. It saves its PNG (and the `.json` beside it) in its own folder
/// with no permission, and nothing that leads out of that folder (`..`, a whole path, a link out) or
/// that is not a `.png` is written.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_units_logic_draws_its_own_canvas_and_saves_only_in_its_folder() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("canvas-unit");
    let home = dir.join("home");
    let frames = dir.join("frames");
    let scene = dir.join("scene");
    let outside = dir.join("outside");
    for d in [&frames, &scene.join("units"), &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, scene.join("units/link")).unwrap();
    std::fs::write(
        scene.join("host.plm"),
        "language 0.16\nscene Host {\n    surface { size: 120, 40 }\n    box { from: 0, 0; size: 120, 40; color: #202020 }\n    image mine = canvas \"sheet\", 40, 40\n    row { at: 0, 0; gap: 0\n        mount \"units/red.plm\" Piece() as red\n        mount \"units/blue.plm\" Piece() as blue\n        group { size: 40, 40\n            image mine { at: 0, 0; size: 40, 40 } } }\n}\n",
    )
    .unwrap();
    std::fs::write(scene.join("host.luau"), "canvas.new(\"sheet\", 4, 4)\ncanvas.rect(\"sheet\", 0, 0, 4, 4, \"#00ff00\", true)\n").unwrap();
    // Both libraries are called the same, and so are their canvases: the mount's name is what tells them apart.
    for (unit, colour) in [("red", "#ff0000"), ("blue", "#0000ff")] {
        std::fs::write(
            scene.join(format!("units/{unit}.plm")),
            "library Sketch {\n    image pic = canvas \"sheet\", 40, 40\n    component Piece() {\n        size: 40, 40\n        image pic { at: 0, 0; size: 40, 40 }\n    }\n}\n",
        )
        .unwrap();
        let mut logic = format!("canvas.new(\"sheet\", 4, 4)\ncanvas.rect(\"sheet\", 0, 0, 4, 4, \"{colour}\", true)\n");
        if unit == "red" {
            // (A whole path, even one inside its own folder, is refused: it names this machine's folders.)
            let whole = scene.join("units/art/whole.png");
            logic.push_str("local function try(path) local ok = pcall(canvas.save, \"sheet\", path) return tostring(ok) end\n");
            logic.push_str(&format!("log(\"canvas-saves\", try(\"art/red.png\"), try(\"../escape.png\"), try(\"{}\"), try(\"link/escape.png\"), try(\"art/red.luau\"))\n", whole.display()));
            logic.push_str("local loaded = pcall(canvas.load, \"again\", \"art/red.png\")\n");
            logic.push_str("log(\"canvas-loads\", tostring(loaded), tostring(pcall(canvas.load, \"again\", \"../host.luau\")))\n");
        }
        std::fs::write(scene.join(format!("units/{unit}.luau")), logic).unwrap();
    }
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
    c.arg("--scene").arg(scene.join("host.plm")).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "1", "--fps", "10"]);
    let done = c.output().expect("pleamar runs");
    let (out, err) = (String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned());
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let last = names.last().map(|p| image::open(p).unwrap().to_rgba8());
    let saved = scene.join("units/art/red.png").is_file() && scene.join("units/art/red.json").is_file();
    let leaked = [scene.join("escape.png"), scene.join("units/art/whole.png"), outside.join("escape.png"), scene.join("units/art/red.luau")].into_iter().find(|p| p.exists());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed:\nstdout: {out}\nstderr: {err}");
    assert!(out.contains("canvas-saves true false false false false"), "what the unit's logic could save:\n{out}\nstderr: {err}");
    assert!(out.contains("canvas-loads true false"), "what the unit's logic could load:\n{out}\nstderr: {err}");
    assert!(saved, "the unit's PNG and its .json were not saved in its folder:\n{out}");
    assert!(leaked.is_none(), "written outside the unit's folder, or not a picture: {leaked:?}");
    let last = last.expect("a frame");
    for (x, want, what) in [(20u32, [255u8, 0, 0], "the red unit"), (60, [0, 0, 255], "the blue unit"), (100, [0, 255, 0], "the scene")] {
        let p = last.get_pixel(x, 20).0;
        assert!(p[..3] == want, "{what}'s canvas at ({x}, 20) is {p:?}, wanted {want:?}:\n{out}\nstderr: {err}");
    }
}
