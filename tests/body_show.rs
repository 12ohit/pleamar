//! pleamar#197: inside a `body`, a shape's `show:` leaves it out of the silhouette —not painted,
//! not melted with its neighbours—, also when it follows a prop that changes; and its `opacity:`,
//! which the body decides, is said when the scene is read.
//!
//! Films: `cargo test --release --test body_show -- --include-ignored --test-threads=1`.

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

fn near(p: [u8; 4], want: [u8; 3]) -> bool {
    p[..3].iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() <= 2)
}

/// The colour at (x, y) of a frame, in the scene's pixels (a frame may be filmed at a scale).
fn at(f: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let s = f.width() / 400;
    f.get_pixel(x * s.max(1), y * s.max(1)).0
}

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

#[test]
fn the_scenes_check_and_an_opacity_in_a_body_is_said() {
    let dir = home("body-show-check");
    let (ok, said) = check(&tests().join("body_show.plm"), &dir.join("home"));
    assert!(ok && said.contains(": ok ·") && !said.contains("decides the opacity"), "{said}");
    let (ok, said) = check(&tests().join("body-shape-opacity.plm"), &dir.join("home"));
    assert!(ok && said.contains("inside a body the body decides the opacity"), "{said}");
    // A loose shape's opacity, and a body's, are their own: nothing to say.
    let loose = dir.join("loose.plm");
    std::fs::write(&loose, "language 0.16\nscene Loose {\n    surface { size: 100, 100 }\n    box { at: 50, 50; size: 40, 40; opacity: 50% }\n    body {\n        color: #000000\n        opacity: 50%\n        box { at: 50, 50; size: 40, 40 }\n    }\n}\n").unwrap();
    let (ok, said) = check(&loose, &dir.join("home"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok && !said.contains("decides the opacity"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_hidden_shape_in_a_body_is_not_painted_nor_melted_and_follows_its_prop() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("body-show-film");
    // `a` at 300 ms sends the prop to 0 (with its spring), `b` at 1000 ms back to 1.
    let f = film(&tests().join("body_show.plm"), &dir, &["--seconds", "2", "--fps", "10", "--mouse", "key:a@300 key:b@1000"]);
    let _ = std::fs::remove_dir_all(&dir);
    let (first, middle, last) = (&f[2], &f[9], &f[f.len() - 1]);
    // The issue's scene: `show: false` leaves the page as it was; `show: true` paints.
    assert!(near(at(first, 50, 50), WHITE), "show: false was painted: {:?}", at(first, 50, 50));
    assert!(near(at(first, 50, 150), BLACK), "its body's other shape is still painted: {:?}", at(first, 50, 150));
    assert!(near(at(first, 150, 50), BLACK), "show: true was not painted: {:?}", at(first, 150, 50));
    // Next to a hidden ellipse, a melted box keeps its own outline: no bridge between them.
    assert!(near(at(first, 355, 150), WHITE), "a box melted with a hidden ellipse: {:?}", at(first, 355, 150));
    assert!(near(at(first, 330, 150), WHITE), "the hidden ellipse was painted: {:?}", at(first, 330, 150));
    assert!(near(at(first, 370, 150), BLACK), "the box next to it was not painted: {:?}", at(first, 370, 150));
    // Copies of a component: the second and the fourth hide their box, the others do not.
    for (k, x) in [30, 60, 90, 120].into_iter().enumerate() {
        let want = if k % 2 == 1 { WHITE } else { BLACK };
        assert!(near(at(first, x, 180), want), "copy {k}: {:?}", at(first, x, 180));
    }
    // `show:` that follows a prop: there, gone after `a`, back after `b`.
    assert!(near(at(first, 250, 50), BLACK), "before `a`: {:?}", at(first, 250, 50));
    assert!(near(at(middle, 250, 50), WHITE), "after `a` it is still painted: {:?}", at(middle, 250, 50));
    assert!(near(at(middle, 250, 150), BLACK), "after `a` its body's other shape went too: {:?}", at(middle, 250, 150));
    assert!(near(at(last, 250, 50), BLACK), "after `b` it did not come back: {:?}", at(last, 250, 50));
}
