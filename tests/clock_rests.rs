//! What goes by the scene's `time` and stands still most of it —a blink, a hop, a cell of a strip,
//! a timer— wakes the scene only when it changes (render.rs, `ClockFed`). Filmed, where every
//! frame is made anyway: the engine says until when it would have rested, and with
//! `PLEAMAR_CHECK_SHORTCUTS` any frame that changes before that is said, as is any piece of the
//! drawing copied that should have been put together again.
//!
//! Run with: `cargo test --test clock_rests -- --ignored` (or `--release`).

use std::path::Path;
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

/// The film of `tests/clock_rests.plm` for eleven seconds: how many frames differ from the one
/// before, and what it said.
fn film(script: &str) -> (usize, usize, String) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("clock-rests-{}-{}", std::process::id(), script.len()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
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
        .env("PLEAMAR_TIMING", "1")
        .env("PLEAMAR_CHECK_DIRTY", "1")
        .env("PLEAMAR_CHECK_SHORTCUTS", "1");
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clock_rests.plm");
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "11", "--fps", "30"]);
    if !script.is_empty() {
        c.args(["--mouse", script]);
    }
    let done = c.output().expect("pleamar film runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "the film failed:\n{said}");
    let wrong: Vec<&str> = said.lines().filter(|l| l.starts_with("check")).collect();
    assert!(wrong.is_empty(), "a check failed:\n{}", wrong.join("\n"));
    let mut names: Vec<_> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let frames: Vec<Vec<u8>> = names.iter().map(|p| image::open(p).unwrap().to_rgba8().into_raw()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    (frames.len(), frames.windows(2).filter(|f| f[0] != f[1]).count(), said)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_face_that_goes_by_the_clock_rests_between_its_changes() {
    if !has_card() {
        eprintln!("no graphics card: skipped");
        return;
    }
    let awake = |said: &str| -> u32 {
        let line = said.lines().find(|l| l.starts_with("timing · awake, of 300 rounds")).unwrap_or("").to_owned();
        line.split("something alive ").nth(1).and_then(|r| r.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(0)
    };
    let (frames, changed, said) = film("");
    assert!(frames > 300 && changed > 40, "it moves: {changed} of {frames}");
    // Easing (the hop: three tenths of a second every three), it goes round; the rest, it waits.
    assert!(awake(&said) < 60, "kept awake {} rounds of 300", awake(&said));
    // A press shows what never stops, and another hides it: with it in sight, every round.
    let (_, _, said) = film("10,10@3000 click@3050 click@7000");
    assert!((110..200).contains(&awake(&said)), "kept awake {} rounds of 300", awake(&said));
}
