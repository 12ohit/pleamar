//! pleamar#200: a `group { z: … }` that is all of a component's body is sorted among the copies, as if
//! the `z:` were the copy's, loose in the scene and in a `for` over a model; one alone where it is, said.
//!
//! Films: `cargo test --test component_z -- --include-ignored --test-threads=1`.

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

/// The colour at (x, y) of a frame, in the scene's pixels (the scenes are 200 wide).
fn at(f: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let s = (f.width() / 200).max(1);
    f.get_pixel(x * s, y * s).0
}

const GREEN: [u8; 3] = [0x4a, 0x7a, 0x4a];

#[test]
fn a_lone_z_is_said_and_a_z_inside_a_z_copy_is_still_an_error() {
    let dir = home("component-z-check");
    let h = dir.join("home");
    for quiet in ["component-z.plm", "component-z-for.plm", "component-z-quiet.plm", "z-in-for.plm"] {
        let (ok, said) = check(&tests().join(quiet), &h);
        assert!(ok && said.contains(": ok ·") && !said.contains("alone where it is"), "{quiet}: {said}");
    }
    let (ok, said) = check(&tests().join("component-z-alone.plm"), &h);
    assert!(ok && said.contains("component-z-alone.plm:7: this group with `z:` is alone where it is"), "{said}");
    assert_eq!(said.matches("alone where it is").count(), 1, "once, not once per copy: {said}");
    let (ok, said) = check(&tests().join("component-z-twice.plm"), &h);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!ok && said.contains("a group with `z:` inside another one with `z:`"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_z_group_that_is_all_of_a_component_is_sorted_among_the_copies() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    for scene in ["component-z.plm", "component-z-for.plm"] {
        let dir = home("component-z-film");
        let f = film(&tests().join(scene), &dir, &["--seconds", "0.6", "--fps", "10", "--no-permissions"]);
        let _ = std::fs::remove_dir_all(&dir);
        let last = &f[f.len() - 1];
        // Where the two cards overlap: the green one, with the bigger `z`, on top of the red one written after it.
        assert!(near(at(last, 90, 60), GREEN), "{scene}: 90,60 is {:?}, not the green card", at(last, 90, 60));
    }
}
