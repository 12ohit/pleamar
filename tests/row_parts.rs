//! What a row does not show is not made (§14.9 of `docs/design-deferred-include.md`). Filmed with
//! the prototypes cut and whole (`PLEAMAR_LAZY_PARTS=0`), the frames must be the same, all of them:
//! - `tests/row_parts.plm`: a menu a press opens and closes with a spring, a card that comes with its
//!   record and has a part of its own, a property a rule moves, and the wheel up and back past all of
//!   it (an open menu is still open when its row comes back);
//! and nothing the checkers compare may differ while the list scrolls.
//!
//! Run with: `cargo test --test row_parts -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn film(name: &str, script: &str, seconds: &str, cut: bool) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-parts-{}-{cut}", std::process::id()));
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
        .env("PLEAMAR_SCENES_THREAD", "off")
        .env("PLEAMAR_LAZY_CHECK", "1")
        .env("PLEAMAR_CHECK_SHORTCUTS", "1")
        .env("PLEAMAR_CHECK_DIRTY", "1")
        .env("PLEAMAR_LAZY_ROWS_SECS", "0.3")
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_PARTS", if cut { "1" } else { "0" });
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", "20", "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    if std::env::var_os("ROW_PARTS_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(done.status.success(), "the film failed (cut={cut}):\nstdout: {out}\nstderr: {err}");
    let said: Vec<&str> = err.lines().filter(|l| l.starts_with("check")).collect();
    assert!(said.is_empty(), "the checkers found something (cut={cut}): {said:#?}");
    (out, imgs)
}

/// How many instructions were stamped in all (`attach slot … (N instrs, …`).
fn stamped(log: &str) -> usize {
    log.lines().filter(|l| l.contains("· attach slot")).filter_map(|l| l.rsplit_once(" instrs").and_then(|(a, _)| a.rsplit_once('(')).and_then(|(_, n)| n.parse::<usize>().ok())).sum()
}

fn same(name: &str, script: &str, seconds: &str) -> (String, String) {
    let (cut_log, cut) = film(name, script, seconds, true);
    let (whole_log, whole) = film(name, script, seconds, false);
    assert_eq!(cut.len(), whole.len(), "the films have the same number of frames");
    let differ: Vec<usize> = (0..cut.len()).filter(|&k| cut[k] != whole[k]).collect();
    println!("{name}: {} instructions stamped cut, {} whole", stamped(&cut_log), stamped(&whole_log));
    assert!(differ.is_empty(), "frames that differ with the prototypes cut: {differ:?} (of {})", cut.len());
    assert!(stamped(&cut_log) < stamped(&whole_log), "something was cut");
    (cut_log, whole_log)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_row_cut_is_the_same_frame_by_frame() {
    if !has_card() { return; }
    // The last row's menu, opened; then its card comes, its «more» is opened, and it goes.
    let mut script = String::from("60,418@200 down@300 up@340 emit:bring@1200 60,330@1800");
    for y in [250, 270, 290, 310, 330, 350, 370, 390] { script += &format!(" 60,{y}@{} down@{} up@{}", 1900 + (y - 250) * 5, 1910 + (y - 250) * 5, 1930 + (y - 250) * 5); }
    // Up through many rows, pressing on the way, and back down.
    for k in 0..30 { script += &format!(" wheel+@{}", 3000 + k * 35); }
    script += " 60,200@4300 down@4320 up@4350 60,120@4450 down@4470 up@4500 emit:above@4550";
    for k in 0..30 { script += &format!(" wheel-@{}", 4700 + k * 35); }
    script += " emit:take@6200";
    same("row_parts", &script, "7.5");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_piece_cut_is_the_same_frame_by_frame() {
    if !has_card() { return; }
    // The one on its own: another page, its panel, the first page again, the panel closed.
    let mut script = String::from("100,20@200 down@240 up@280 230,20@500 down@540 up@580 165,20@1000 down@1040 up@1080 230,20@1500 down@1540 up@1580");
    // The last row's: its panel and another page, then far up and back.
    script += " 230,395@1800";
    for y in [300, 320, 340, 360, 380, 400] { script += &format!(" 230,{y}@{} down@{} up@{}", 1900 + (y - 300) * 4, 1910 + (y - 300) * 4, 1930 + (y - 300) * 4); }
    for y in [300, 320, 340, 360, 380, 400] { script += &format!(" 100,{y}@{} down@{} up@{}", 2400 + (y - 300) * 4, 2410 + (y - 300) * 4, 2430 + (y - 300) * 4); }
    for k in 0..20 { script += &format!(" wheel+@{}", 3000 + k * 35); }
    for k in 0..20 { script += &format!(" wheel-@{}", 4000 + k * 35); }
    same("units_parts", &script, "5.5");
}

/// The largest row stamped (`attach slot N (row N, …) … (M instrs`) in `log`.
fn row_instrs(log: &str) -> usize {
    log.lines().filter(|l| l.contains("· attach slot") && l.contains("(row ")).filter_map(|l| l.rsplit_once(" instrs").and_then(|(a, _)| a.rsplit_once('(')).and_then(|(_, n)| n.parse::<usize>().ok())).max().unwrap_or(0)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_scene_read_again_is_cut_too() {
    if !has_card() { return; }
    // A scratch copy, saved once its rows are made: the scene read again stamps its rows as cut as
    // the first one did (only the first was cut, and after a save every row was stamped whole).
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("row-parts-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for f in ["row_parts.plm", "row_parts.luau"] {
        std::fs::copy(here.join(f), dir.join(f)).unwrap();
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
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_LAZY_ROWS_SECS", "0.3");
    c.arg("--scene").arg(dir.join("row_parts.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "20000", "--fps", "4"]);
    let mut child = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().expect("pleamar runs");
    let (mut before, mut after, mut saved, mut read_again) = (String::new(), String::new(), false, false);
    let started = std::time::Instant::now();
    use std::io::BufRead;
    for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if read_again {
            after.push_str(&line);
            after.push('\n');
        } else {
            before.push_str(&line);
            before.push('\n');
        }
        if !saved && line.contains("· attach slot") {
            saved = true;
            std::thread::sleep(std::time::Duration::from_millis(300));
            let p = dir.join("row_parts.plm");
            let s = std::fs::read_to_string(&p).unwrap().replacen("fact picked = 0", "fact picked = 0\n    fact saved_once = 0", 1);
            std::fs::write(&p, s).unwrap();
        }
        read_again |= line.starts_with("reload ·") && line.contains(" read in ");
        if (read_again && row_instrs(&after) > 0) || started.elapsed().as_secs() > 60 {
            break;
        }
    }
    // Ours: stopped by its own PID.
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(read_again, "the scene was not read again:\n{before}");
    let (first, again) = (row_instrs(&before), row_instrs(&after));
    println!("a row stamped: {first} instructions at first, {again} read again");
    assert!(first > 0 && again == first, "a row stamped {again} instructions after a save, {first} before:\n{after}");
}
