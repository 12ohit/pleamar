//! The drawing put together in place (gpu.rs, `DrawList::patch`): only what changed is made again
//! and written over what it was. `tests/drawing_in_place.plm` moves a bit of everything, and each frame
//! is also put together whole and compared, and every number that changed has to be in what the
//! drawing says changed (`PLEAMAR_CHECK_SHORTCUTS`).
//!
//! Run with: `cargo test --test drawing_in_place -- --ignored`.

use std::path::Path;
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn in_place_is_what_whole_gives() {
    if !has_card() {
        eprintln!("no graphics card: skipped");
        return;
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("in-place-{}", std::process::id()));
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("run")).unwrap();
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.env("HOME", &home)
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PLEAMAR_SOCKETS", home.join("run"))
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_SCENE_CACHE", "off")
        .env("PLEAMAR_CHECK_DIRTY", "1")
        .env("PLEAMAR_CHECK_SHORTCUTS", "1");
    c.arg("--scene").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/drawing_in_place.plm"));
    c.arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "4", "--fps", "30", "--mouse", "120,60@200 click@300 click@1800 click@2100 click@3100"]);
    let done = c.output().expect("pleamar film runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "the film failed:\n{said}");
    assert!(!said.lines().any(|l| l.starts_with("check")), "a check failed:\n{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
