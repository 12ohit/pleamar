//! A mount chosen by a value (`docs/design-units.md` section 9): one slot per site whose unit the
//! selector (a number or a text) picks, out of candidates that are each a unit — also inside a `for`
//! (one slot per row), with the candidate's events heard per row.
//!
//! - `units_value.plm`: the value changes (a rule sets it): the shown candidate is let go and the
//!   other attached in the same slot.
//! - `units_value_rows.plm` vs its logic: one slot per row, a different candidate in each, and a
//!   press in a row reaches the host as the candidate's event (`on one.tell`).
//! - `units_value_text.plm`: a text of the host picks the candidate.
//! - `units_value_bad.plm`: a candidate that does not compile says its own error at its line.
//! - A change in one candidate's file swaps that candidate alone (the scene is not read again).
//!
//! `cargo test --release --test units_value -- --ignored --test-threads=1`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn home(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-value-{}-{tag}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    dir
}

fn command(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PLEAMAR_SOCKETS", home.join("run"))
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_SCENE_CACHE", "off")
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_LAZY_CHECK", "1");
    c
}

fn film(plm: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = home(plm);
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let mut c = command(&dir.join("home"));
    c.arg("--scene").arg(tests().join(plm)).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({plm}):\nstdout: {out}\nstderr: {err}");
    (out, imgs)
}

fn check(plm: &str) -> (bool, String) {
    let dir = home(&format!("check-{plm}"));
    let done = command(&dir.join("home")).arg("--check").arg(tests().join(plm)).output().expect("pleamar --check runs");
    let _ = std::fs::remove_dir_all(&dir);
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

fn lines<'a>(said: &'a str, has: &str) -> Vec<&'a str> {
    said.lines().filter(|l| l.contains(has)).collect()
}

fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

#[test]
fn value_mount_files_check() {
    for f in ["units_value.plm", "units_value_rows.plm", "units_value_text.plm"] {
        let (ok, said) = check(f);
        assert!(ok && said.contains(": ok ·"), "{f}: {said}");
    }
    let (ok, said) = check("units_value_bad.plm");
    assert!(!ok, "{said}");
    assert!(said.contains("units/reads-unknown.plm:2:1"), "not the unit's own error: {said}");
    assert!(said.contains("units_value_bad.plm:10:9"), "not said at the candidate's line: {said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn the_value_picks_the_candidate_and_lets_go_of_the_old_one() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, f) = film("units_value.plm", "emit:step@500", "1.5");
    let attached = lines(&said, "lazy   · attach slot 0");
    let detached = lines(&said, "lazy   · detach slot 0");
    assert_eq!(attached.len(), 2, "the two candidates were not attached in the one slot: {attached:?}\n{said}");
    assert!(detached.len() >= 1, "the first candidate was not let go: {said}");
    assert!(attached.iter().any(|l| l.contains("instance")), "the attach does not name the candidate: {attached:?}");
    assert!(changed(&f, 4, f.len() - 1, 10..290, 10..60), "the shown candidate did not change");
    // `Piece(room: 120)` after the candidates is the argument of one that gives none (its own is 80).
    assert_eq!(f[4].get_pixel(120, 16).0[..3], [0x33, 0x55, 0x77], "the mount's arguments did not reach the candidate");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn inside_a_for_one_slot_per_row_and_its_events_reach_the_host() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Row 1's room piece is at y 10..50, x 10..170.
    let (said, f) = film("units_value_rows.plm", "40,25@500 click@800 out@1200", "1.6");
    let attached = lines(&said, "lazy   · attach slot");
    assert_eq!(attached.len(), 2, "not one instance per row: {attached:?}\n{said}");
    assert!(attached.iter().all(|l| l.contains("instance")), "an attach does not name its candidate: {attached:?}");
    assert!(said.contains("Signal(\"one.tell\""), "the press did not reach the candidate's event: {said}");
    assert!(said.contains("Signal(\"got\"") && said.contains("Fact(\"got_n\", 1.0)"), "the row's handler did not reach the host: {said}");
    assert!(changed(&f, 2, 10, 10..170, 10..50), "the row's piece was not drawn");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_text_picks_the_candidate() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, f) = film("units_value_text.plm", "emit:step@500", "1.2");
    let attached = lines(&said, "lazy   · attach slot 0");
    let detached = lines(&said, "lazy   · detach slot 0");
    assert_eq!(attached.len(), 2, "{attached:?}\n{said}");
    assert!(detached.len() >= 1, "{said}");
    assert!(changed(&f, 4, f.len() - 1, 10..250, 10..100), "the text did not change the candidate");
}

// ── hot reload of one candidate ─────────────────────────────────────────────

fn unit(color: &str) -> String {
    format!(
        "library V {{
    component Piece(room: number = 100) {{
        size: room, 40
        box {{ from: 0, 0; size: room, 40; corner: 4; color: {color} }}
    }}
}}
"
    )
}

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-value-reload-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state", "home/run", "frames", "units"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let host = "language 0.14\nscene Host {\n    surface { size: 200, 80 }\n    fact which = 1\n    box { from: 0, 0; size: 200, 80; color: #101010 }\n    mount which of {\n        1: \"units/a.plm\" as a\n        2: \"units/b.plm\" as b\n    } Piece(room: 160)\n}\n";
    std::fs::write(dir.join("host.plm"), host).unwrap();
    std::fs::write(dir.join("units/a.plm"), unit("#224466")).unwrap();
    std::fs::write(dir.join("units/b.plm"), unit("#442266")).unwrap();
    dir
}

fn frame_back(dir: &Path, back: usize) -> image::RgbaImage {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("frames")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let p = &names[names.len().checked_sub(1 + back).expect("a frame")];
    image::open(p).unwrap().to_rgba8()
}

fn fresh(dir: &Path) -> image::RgbaImage {
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let mut c = command(&dir.join("home"));
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "1", "--fps", "4"]);
    let done = c.output().expect("pleamar runs");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    frame_back(dir, 0)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_candidate_changed_is_swapped_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("swap");
    let mut c = command(&dir.join("home"));
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "20000", "--fps", "4"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("pleamar runs");
    let err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut said = String::new();
    let mut changed_once = false;
    let started = std::time::Instant::now();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        said.push_str(&line);
        said.push('\n');
        if !changed_once && line.contains("lazy   · attach slot") {
            changed_once = true;
            std::thread::sleep(std::time::Duration::from_millis(300));
            std::fs::write(dir.join("units/a.plm"), unit("#884422")).unwrap();
        }
        if changed_once && line.contains("reload · the new scene on screen") && line.contains("ms after its files changed") {
            std::thread::sleep(std::time::Duration::from_millis(400));
            break;
        }
        if started.elapsed().as_secs() > 90 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    said.push_str(&errs.join().unwrap());
    let last = frame_back(&dir, 1);
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(changed_once, "it was never attached: {said}");
    assert!(said.contains("only units changed:"), "the candidate was not swapped alone: {said}");
    assert!(said.contains("units/a.plm"), "the swap does not name the changed candidate: {said}");
    assert!(!said.contains("host.plm read in") && !said.contains("given back as it was read"), "the whole scene was read again: {said}");
    assert!(!said.contains("panicked"), "{said}");
    assert!(last == again, "the frame after the swap is not a fresh start's with the new candidate");
}
