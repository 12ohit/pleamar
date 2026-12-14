//! Rows that hold far more texts than they show (`tests/rows-hidden-texts.plm`: 120 records, 40
//! hidden texts each). Only what shows is asked of the workshop. Asked for all of them, the ones
//! nobody draws were let go past the 512 kept, asked for again, and no row was ever whole: a round
//! never stopped asking, and the list opened with the heights of rows half measured.
//!
//! Run with: `cargo test --test rows_hidden_texts -- --ignored`.

use std::path::Path;
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn hidden_texts_are_not_asked_for() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rows-hidden-texts-{}", std::process::id()));
    let (home, frames) = (dir.join("home"), dir.join("frames"));
    for d in [home.join("run"), frames.clone()] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut script = String::from("200,200@100");
    for k in 0..30 {
        script += &format!(" wheel+@{}", 300 + k * 50);
    }
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.env("HOME", &home).env("XDG_CACHE_HOME", home.join(".cache")).env("XDG_RUNTIME_DIR", home.join("run")).env("PLEAMAR_SOCKETS", home.join("run"));
    c.env("PLEAMAR_NO_SKILL_REFRESH", "1").env("PLEAMAR_SCENE_CACHE", "off").env("PLEAMAR_LIVE_VALUES", "1").env("PLEAMAR_LET_GO", "rows");
    c.env("PLEAMAR_LAZY_ROWS", "1").env("PLEAMAR_LAZY_ROWS_LOG", "1").env("PLEAMAR_LAZY_ROWS_SECS", "0.3");
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rows-hidden-texts.plm");
    c.arg("--scene").arg(scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "2.5", "--fps", "20", "--mouse", &script]);
    let done = c.output().expect("pleamar film runs");
    let _ = std::fs::remove_dir_all(&dir);
    let (out, err) = (String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "the film failed: {err}");
    let asked: Vec<u64> = out.lines().filter(|l| l.contains("rows   · frame")).filter_map(|l| l.rsplit(", ").next()?.split(' ').next()?.parse().ok()).collect();
    assert!(asked.len() > 40, "a line a frame: {asked:?}");
    assert_eq!(asked[asked.len() - 8], asked[asked.len() - 1], "still, nothing more is asked for: {asked:?}");
    // (A body a record and the few words of one in five, and no more.)
    assert!(*asked.last().unwrap() < 2 * 120, "only what shows is asked for, once: {asked:?}");
}
