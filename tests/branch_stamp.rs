//! Branches of a row stamped at run time from a prototype (`crate::lazy`, the default with
//! `PLEAMAR_LET_GO=rows`), with what ola's cards and pieces hold (`tests/branch_stamp.plm`): a
//! branch deeper in the row's layout, a rule written before the zone it names, a branch inside the
//! branch (made with it), a literal repeat, a named list that scrolls with its window over a model.
//! Filmed with them stamped and with every branch made in every row (`PLEAMAR_BRANCHES=off`):
//! - 500 ms: row 3 shows kind 1 (an instance attached)
//! - 800–900 ms: the pointer over row 2's button (its hover spring) and a press (its rule)
//! - 1100–1200 ms: the wheel over row 5's inner list (a list inside an instance scrolls)
//! - 1600 ms: row 2 hides it (let go 0.5 s later, its block kept for the next one)
//! - 2600 ms: a row of kind 2 at the top (another prototype's instance; every row moves down)
//! - 3200 ms: row 2 shows kind 1 again (the block let go is used again)
//!
//! Every frame has to be the same. Run with: `cargo test --test branch_stamp -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(branches: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("branch-stamp-{}-{branches}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/branch_stamp.plm");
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
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_BRANCH_MIN", "20")
        .env("PLEAMAR_BRANCHES", branches)
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_ROWS", "0"); // (Only the branches: `row_instances` films the rows.)
    let script = "emit:flip@500 70,90@800 click@900 150,380@1100 wheel-@1150 wheel-@1200 out@1300 emit:close@1600 emit:more@2600 emit:again@3200";
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "4", "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({branches}):\nstdout: {out}\nstderr: {err}");
    (out, imgs)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn branches_stamped_are_drawn_as_always_made() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, on) = film("on");
    let (said_off, off) = film("off");
    assert!(said.contains("lazy   · attach"), "nothing was stamped: {said}");
    assert!(said.contains("lazy   · detach"), "the hidden branch was not let go: {said}");
    assert!(said.contains("reused)"), "the block let go was not used again: {said}");
    assert!(!said.contains("row branch(es)") && !said.contains("reload"), "the scene was read again: {said}");
    assert!(!said_off.contains("lazy   ·"), "PLEAMAR_BRANCHES=off stamped: {said_off}");
    assert_eq!(on.len(), off.len());
    // The press and the wheel did something (not two films where nothing happens).
    let changed = |a: usize, b: usize, ys: std::ops::Range<u32>| ys.into_iter().any(|y| (10..300).any(|x| on[a].get_pixel(x, y) != on[b].get_pixel(x, y)));
    assert!(changed(15, 22, 50..70), "the press in row 2's instance changed nothing");
    assert!(changed(21, 27, 330..420), "the wheel over row 5's inner list moved nothing");
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ stamped vs always made: {differ:?} (of {})", on.len());
}
