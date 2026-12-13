//! Lazy conditional branch prototype (`PLEAMAR_LAZY_BRANCH=1`):
//! `tests/lazy_branch.plm` has 40 keyed rows, each with a text and a heavy conditional branch
//! (measured height, detail text, clickable button zone with hover spring and rule, and a
//! scrollable inner list of 60 items). Filmed with `PLEAMAR_LAZY_BRANCH=1` (with 0.5 s grace
//! time) and with `PLEAMAR_LAZY_BRANCH=0` (always unrolled):
//! - starts with 3 open rows (1, 3, 6)
//! - 500 ms: flips row 2 open (runtime attach, no scene re-read)
//! - 1000 ms: clicks row 2's button zone inside the newly attached branch (hit-testing + rule)
//! - 1500 ms: flips row 1 closed (hidden at once, detached after 0.5 s grace to free list)
//! - 2800 ms: adds a new open keyed row at the top (reuses the freed block from the free list)
//! - 3600 ms: reopens row 1 (re-attaches a previously detached slot)
//!
//! Run with: `cargo test --test lazy_branch -- --ignored` (or `--release`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn run_check(lazy: bool) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("lazy-branch-check-{}-{lazy}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lazy_branch.plm");
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH"] {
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
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_BRANCH_MIN", "100")
        .env("PLEAMAR_LAZY_ROWS", "0") // (Only the branches: the rows are a prototype too.)
        .env("PLEAMAR_BRANCHES", if lazy { "on" } else { "off" });
    c.arg("--check").arg(&scene);
    let done = c.output().expect("pleamar --check runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "--check failed (lazy={lazy}):\nstdout: {out}\nstderr: {err}");
    out
}

fn film(lazy: bool) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("lazy-branch-film-{}-{lazy}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lazy_branch.plm");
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
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_BRANCH_MIN", "100")
        .env("PLEAMAR_BRANCHES", if lazy { "on" } else { "off" })
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_ROWS", "0"); // (Only the branches: `row_instances` films the rows.)
    // Script:
    //  500 ms: open row 2
    // 1000 ms: move over row 2's button and click it (row 1 is ~142 px tall + 6 gap + row 2 title + detail)
    // 1100 ms: move over row 2's inner scrollable list and wheel down twice (nested wheel/scroll + clip)
    // 1500 ms: close row 1 (detaches ~500 ms later to free list)
    // 2800 ms: insert new open row 101 at top (reuses freed block!)
    // 3600 ms: reopen row 1
    let script = "emit:flip_open@500 80,222@900 click@1000 150,265@1050 wheel-@1100 wheel-@1150 out@1250 emit:flip_close@1500 emit:add_row@2800 emit:flip_reopen@3600";
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "4.5", "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed (lazy={lazy}):\nstdout: {out}\nstderr: {err}");
    (out, imgs)
}

#[test]
fn check_reports_lazy_prototype_and_smaller_base_scene() {
    let off = run_check(false);
    let on = run_check(true);
    assert!(!off.contains("lazy   ·"), "switch off should not create lazy prototypes: {off}");
    assert!(on.contains("lazy   · 1 prototype(s)") && on.contains("40 slots"), "switch on should report 1 prototype and 40 slots: {on}");

    let parse_counts = |s: &str| -> (usize, usize) {
        let line = s.lines().find(|l| l.contains("properties,") && l.contains("instructions,")).expect("summary line");
        let after = line.split("ok · ").nth(1).expect("counts");
        let parts: Vec<&str> = after.split(", ").collect();
        let props: usize = parts[0].split_whitespace().next().unwrap().parse().unwrap();
        let instrs: usize = parts[1].split_whitespace().next().unwrap().parse().unwrap();
        (props, instrs)
    };
    let (props_off, instrs_off) = parse_counts(&off);
    let (props_on, instrs_on) = parse_counts(&on);
    eprintln!("--check OFF: {props_off} props, {instrs_off} instrs");
    eprintln!("--check ON : {props_on} props, {instrs_on} instrs");
    assert!(instrs_on * 10 < instrs_off, "expected >10x fewer instructions with lazy branch on: off={instrs_off} on={instrs_on}");
    assert!(props_on < props_off, "expected fewer properties with lazy branch on: off={props_off} on={props_on}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn lazy_branch_film_matches_always_made() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said_on, frames_on) = film(true);
    let (said_off, frames_off) = film(false);

    eprintln!("--- lazy ON stdout ---\n{said_on}");
    assert!(!said_off.contains("lazy   ·"), "switch off should not attach lazy branches: {said_off}");
    assert!(said_on.contains("lazy   · attach"), "expected runtime attaches: {said_on}");
    assert!(said_on.contains("lazy   · detach"), "expected runtime detach after grace: {said_on}");
    assert!(said_on.contains("reused)"), "expected free-list reuse after detach: {said_on}");
    assert!(!said_on.contains("reload ·"), "expected no scene re-read: {said_on}");

    assert_eq!(frames_on.len(), frames_off.len());
    // Sanity: confirm the click on row 2's button actually turned it green (#2ecc71) and the
    // nested wheel scroll actually moved row 2's inner list (not two identical inert films).
    let btn_before = frames_on[16].get_pixel(36, 222).0;
    let btn_after = frames_on[26].get_pixel(36, 222).0;
    assert!(btn_after[1] > 180 && btn_after[0] < 80 && btn_before[1] < 140,
        "expected clicked button to turn green (#2ecc71): before={btn_before:?} after={btn_after:?}");
    let inner_moved = (250..290).any(|y| (32..100).any(|x| frames_on[16].get_pixel(x, y) != frames_on[26].get_pixel(x, y)));
    assert!(inner_moved, "expected wheel over row 2's inner list to scroll its pixels");

    let differ: Vec<usize> = (0..frames_on.len()).filter(|&k| frames_on[k] != frames_off[k]).collect();
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_BRANCH=1 vs 0: {differ:?} (of {})", frames_on.len());
}
