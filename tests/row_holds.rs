//! What a row holds, and what it carries while it is far (`PLEAMAR_LAZY_ROWS=1`, §14 of
//! `docs/design-deferred-include.md`, B). Filmed with the switch on and off, the frames must be
//! the same:
//! - `tests/row_holds.plm`: a selection, the field being written in (also while its row is far),
//!   a step a press opened, a tab of the row's own and a spin's rest — a row away from the view
//!   is let go and comes back with what it had;
//! - `tests/row_holds_pieces.plm`: a piece from the record, put by a value mount. A far piece is
//!   let go whole (nothing drawn, nothing moving), its facts and texts stay and what its rules
//!   and springs had comes back; its events reach its record after records are added above and
//!   after the row went and came back, and a record's piece may change while its row is far.
//!
//! Run with: `cargo test --release --test row_holds -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(name: &str, script: &str, seconds: &str, on: bool) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-film-{}-{on}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/{name}.plm"));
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
        .env("PLEAMAR_LIVE_VALUES", "1")
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_SCENES_THREAD", "off")
        .env("PLEAMAR_LAZY_CHECK", "1")
        .env("PLEAMAR_LAZY_ROWS", if on { "1" } else { "0" })
        .env("PLEAMAR_LAZY_ROWS_SECS", "0.3")
        .env("PLEAMAR_LAZY_ROWS_LOG", "1");
    if !on { c.env("PLEAMAR_ROWS", "all"); }
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    if std::env::var_os("ROW_HOLDS_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(done.status.success(), "the film failed (on={on}):\nstdout: {out}\nstderr: {err}");
    (format!("{out}{err}"), imgs)
}

fn differs(on: &[image::RgbaImage], off: &[image::RgbaImage]) -> Vec<usize> {
    assert_eq!(on.len(), off.len(), "the films have the same number of frames");
    (0..on.len()).filter(|&k| on[k] != off[k]).collect()
}

/// Count of a word in the film's log.
fn count(log: &str, word: &str) -> usize {
    log.lines().filter(|l| l.contains(word)).count()
}

/// The values a fact was given, in order (`logic · Fact("name", v)`).
fn facts(log: &str, name: &str) -> Vec<f32> {
    let needle = format!("Fact(\"{name}\", ");
    log.lines()
        .filter_map(|l| l.split_once(&needle).map(|(_, rest)| rest.split(')').next().unwrap_or("")))
        .filter_map(|v| v.trim().parse::<f32>().ok())
        .collect()
}

/// A step opened, a tab of the row's own, a selection and the field being written in — and the
/// field typed into while its row is far: the row keeps being written in, and what a rule opened
/// is the same when the row comes back.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn rows_keep_what_a_hand_is_using() {
    if !has_card() { return; }
    let mut script = String::from("60,449@200 click@260 145,266@500 click@560 60,468@800 click@860 type:hey@920 30,325@1200 down@1260 250,345@1400 up@1500 emit:add_top@1700");
    for k in 0..25 { script += &format!(" wheel+@{}", 1900 + k * 30); }
    // Typed while the field's row is far: only a kept instance still has the field.
    script += " type:far@3000";
    for k in 0..25 { script += &format!(" wheel-@{}", 3100 + k * 30); }
    script += " type:back@3900";
    let (on_log, on) = film("row_holds", &script, "5", true);
    let (off_log, off) = film("row_holds", &script, "5", false);
    assert!(count(&on_log, "lazy   · attach") > 20, "rows attached as they came near: {on_log}");
    assert!(count(&on_log, "lazy   · detach") > 10, "rows let go when far: {on_log}");
    assert!(!on_log.contains("reload ·"), "no scene read again: {on_log}");
    assert!(!off_log.contains("lazy   ·"), "switch off attaches nothing: {off_log}");
    // The step of the last row was pressed: its event reached its record.
    let picked = facts(&on_log, "picked");
    assert_eq!(picked, vec![80.0], "{on_log}");
    let differ = differs(&on, &off);
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_ROWS=1 vs 0: {differ:?} (of {})", on.len());
}

/// A piece from the record: drawn in its first frame, its events reaching its record after
/// records are added above and after its row went and came back, a record's piece changing while
/// its row is far, and what the piece had (a fact, a logic's text, a spring and a spin's rest)
/// the same when it comes back. A far piece is let go whole: its row detaches and stays detached.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn pieces_come_and_go_with_their_state() {
    if !has_card() { return; }
    let mut script = String::from("200,200@30");
    for k in 0..100 { script += &format!(" wheel+@{}", 100 + k * 25); }
    // The piece of records 1, 2, 3 and 4, each telling the record it is in.
    script += " 164,58@3200 click@3250 74,121@3600 click@3650 164,193@4000 click@4050 59,261@4400 click@4450";
    for k in 0..100 { script += &format!(" wheel-@{}", 4800 + k * 25); }
    // Far: record 5's piece changes, and a record comes in above.
    script += " emit:switch@7600 emit:prepend@7800";
    for k in 0..100 { script += &format!(" wheel+@{}", 8200 + k * 25); }
    // Back at the top: record 2's piece, then record 5's (now the other one).
    script += " 74,189@11000 click@11050 59,385@11400 click@11450";
    // And away, so the first row's piece is far at the end.
    for k in 0..100 { script += &format!(" wheel-@{}", 11800 + k * 25); }
    let (on_log, on) = film("row_holds_pieces", &script, "15", true);
    let (off_log, off) = film("row_holds_pieces", &script, "15", false);
    assert!(!on_log.contains("reload ·"), "no scene read again: {on_log}");
    let picked_on = facts(&on_log, "picked");
    let picked_off = facts(&off_log, "picked");
    assert_eq!(picked_on, vec![1.0, 2.0, 3.0, 4.0, 2.0, 5.0], "{on_log}");
    assert_eq!(picked_off, picked_on, "the same events with every row made: {off_log}");
    // The piece's own: the fact its rule toggled went on and off, the logic's count stayed.
    assert_eq!(facts(&on_log, "three.on"), vec![1.0, 0.0], "{on_log}");
    assert_eq!(facts(&off_log, "four.count"), vec![1.0], "{off_log}");
    assert_eq!(facts(&on_log, "four.count"), vec![1.0], "its logic answered while far: {on_log}");
    // Far at the end: the first row, and so its piece, is let go and not attached again while far.
    let tail = &on_log[on_log.rfind("detach slot 1 (row 1)").expect("the first row was let go")..];
    assert!(!tail.contains("attach slot 1 (row 1"), "far, it is not stamped again: {tail}");
    let last = on_log.lines().filter(|l| l.contains("rows   · frame")).last().expect("frames logged");
    let attached: usize = last.split(" ms, ").nth(1).and_then(|s| s.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(usize::MAX);
    assert!(attached < 40, "only what is near is attached at the end: {last}");
    let differ = differs(&on, &off);
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_ROWS=1 vs 0: {differ:?} (of {})", on.len());
}
