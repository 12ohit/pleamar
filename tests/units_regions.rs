//! A unit drawing a region of a window (`docs/design-units.md`, 7.3): `units/regions.plm`, mounted
//! by `units_regions.plm` as the window's own bar, holds two `z:` groups (the one on top written
//! first), a zone that is the window's handle (`handle: self`) and an `on key` heard by the whole
//! scene. Each works as it does written inline: the groups are drawn by their `z`, a press and a
//! move carry the window (the film says so, having no compositor), and the key reaches the unit.
//!
//! Run with: `cargo test --release --test units_regions -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn command(dir: &Path) -> Command {
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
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
        .env("PLEAMAR_SCENE_CACHE", "off");
    c
}

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-regions-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    dir
}

fn scene() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/units_regions.plm")
}

#[test]
fn the_unit_and_its_host_check() {
    let dir = scratch("check");
    for f in [scene(), Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/units/regions.plm")] {
        let done = command(&dir).arg("--check").arg(&f).output().expect("pleamar --check runs");
        let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        assert!(done.status.success() && said.contains(": ok ·"), "{}: {said}", f.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn z_handle_and_keys_work_inside_a_unit() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("film");
    let script = "100,30@200 click@300 click@600 key:F9@800 key:F9@900 key:F9@1000 200,30@1200 down@1300 240,30@1400 up@1500";
    let done = command(&dir)
        .arg("--scene")
        .arg(scene())
        .arg("--film")
        .arg(dir.join("frames"))
        .args(["--no-hud", "--seconds", "2", "--fps", "10", "--mouse", script, "--record", "F.hits,F.keys"])
        .output()
        .expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("frames")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let last = image::open(names.last().expect("frames written")).unwrap().to_rgba8();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed: {said}");
    // The last row recorded: time, F.hits, F.keys.
    let row: Vec<f32> = said.lines().filter(|l| l.split('\t').count() == 3).last().expect("recorded").split('\t').map(|x| x.trim().parse().unwrap()).collect();
    assert_eq!((row[1], row[2]), (3.0, 3.0), "presses and keys heard by the unit: {said}");
    assert!(said.contains("film   · the window is carried (edges 0)"), "the unit's handle did not carry the window: {said}");
    let red = last.get_pixel(25, 25);
    assert!(red[0] > 200 && red[1] < 40 && red[2] < 40, "the `z:` group on top is not drawn last: {red:?}");
}
