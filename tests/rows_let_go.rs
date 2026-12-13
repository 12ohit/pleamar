//! Rows made are let go when a list has stayed well under them (`language::rows::shrunk`,
//! `from_file::let_go_and_grow`): the scene is read again with fewer, by the same road as with
//! more, and nothing on screen may change. Filmed (`--film`, a virtual clock) with the rows let
//! go after half a second (`PLEAMAR_LET_GO_ROWS_SECS`) and with nothing let go
//! (`PLEAMAR_LET_GO=off`): a chat stuck to its end, with a list in each record, and a list
//! without key, that grow to 160 records (one with nine options) and go back to 20 records with
//! one or two. Every frame after the lists grew is the same in both films.
//! Without a card to paint with, it says so and passes:
//! `cargo test --release --test rows_let_go -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

/// Films the scene with `let_go` as `PLEAMAR_LET_GO`: what it printed, and its frames.
fn film(let_go: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rows-let-go-{}-{let_go}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rows-let-go.plm");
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
        .env("PLEAMAR_LAZY_ROWS", "0") // Exercise the lists that still grow by reading again.
        .env("PLEAMAR_ROWS_LIGHT", "0") // (its rows are light: whole from the start otherwise)
        .env("PLEAMAR_LET_GO", let_go)
        .env("PLEAMAR_LET_GO_ROWS_SECS", "0.5");
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "6", "--fps", &FPS.to_string(), "--mouse", "emit:g1@500 emit:g2@2500"]);
    let done = c.output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed: {}", String::from_utf8_lossy(&done.stderr));
    (out, imgs)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn rows_let_go_change_nothing_on_screen() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, let_go) = film("on");
    let (said_off, kept) = film("off");
    assert!(said.contains("rows let go") && said.contains("said back to 48") && said.contains("plain back to 48") && said.contains("said.*.opts back to 4"), "the rows were not let go: {said}");
    assert!(!said_off.contains("rows let go"), "PLEAMAR_LET_GO=off let go of rows: {said_off}");
    assert_eq!(let_go.len(), kept.len());
    // From a second after they grew (the reading with more rows comes at its own moment in each film).
    let from = (1500 * FPS / 1000) as usize;
    let differ: Vec<usize> = (from..let_go.len()).filter(|&k| let_go[k] != kept[k]).collect();
    assert!(differ.is_empty(), "frames that differ with the rows let go: {differ:?}");
}
