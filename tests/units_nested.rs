//! A unit mounting another (7.2 of `docs/design-units.md`): `units/outer.plm` mounts
//! `units/inner.plm` in its component; its interface is `F.label`, `F.n` in the outer one and
//! `P.F.n` in the host. The mount is a site of the outer unit's own, made with each instance of it,
//! so the piece is drawn as its unfolded equivalent (`units_nested_inline.plm`); a change in the
//! inner file swaps the outer unit alone (the scene is not read again). `units/nest_thread.plm`
//! mounts units per row of its own `for`, with parameters, `while` and a value.
//!
//! Run with: `cargo test --release --test units_nested -- --ignored --test-threads=1`.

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

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-nested-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state", "home/run", "frames", "units"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    dir
}

fn command(dir: &Path) -> Command {
    let home = dir.join("home");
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
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_CHECK", "1");
    c
}

fn frames_of(dir: &Path) -> Vec<image::RgbaImage> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("frames")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect()
}

fn film(plm: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = scratch(plm);
    let done = command(&dir).arg("--scene").arg(tests().join(plm)).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string()]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let frames = frames_of(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({plm}): {said}");
    (said, frames)
}

fn lines<'a>(said: &'a str, has: &str) -> Vec<&'a str> {
    said.lines().filter(|l| l.contains(has)).collect()
}

/// Whether frames `a` and `b` differ inside the box `x0..x1` × `y0..y1`.
fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

fn same_frames(on: &[image::RgbaImage], off: &[image::RgbaImage]) {
    assert_eq!(on.len(), off.len());
    let differ: Vec<usize> = (2..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ nested vs unfolded: {differ:?} (of {})", on.len());
}

#[test]
fn nested_files_check() {
    for f in ["units_nested.plm", "units_nested_inline.plm"] {
        let dir = scratch("check");
        let done = command(&dir).arg("--check").arg(tests().join(f)).output().expect("pleamar --check runs");
        let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(done.status.success() && said.contains(": ok ·"), "{f}: {said}");
    }
}

fn check_text(path: &Path) -> (bool, String) {
    let dir = scratch("check-error");
    let done = command(&dir).arg("--check").arg(path).output().expect("pleamar --check runs");
    let _ = std::fs::remove_dir_all(&dir);
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

#[test]
fn a_nested_mount_needs_a_name_and_no_cycles() {
    let dir = scratch("nested-errors");
    std::fs::write(dir.join("inner.plm"), "library Inner { component Card(width: number = 10) { size: width, 10\n    box { from: 0, 0; size: width, 10; color: #ffffff }\n} }\n").unwrap();
    std::fs::write(dir.join("no-name.plm"), "library L { component Box() { size: 10, 10\n    box { from: 0, 0; size: 10, 10; color: #ffffff }\n    mount \"inner.plm\" Card(width: 10)\n} }\n").unwrap();
    let (ok, said) = check_text(&dir.join("no-name.plm"));
    assert!(!ok && said.contains("a unit mounting another names it"), "{said}");
    std::fs::write(dir.join("with-arg.plm"), "library L { component Box() { size: 10, 10\n    box { from: 0, 0; size: 10, 10; color: #ffffff }\n    mount \"inner.plm\" Card(width: 10) as C\n} }\n").unwrap();
    let (ok, said) = check_text(&dir.join("with-arg.plm"));
    assert!(ok && said.contains(": ok ·"), "a nested mount takes parameters: {said}");
    std::fs::write(dir.join("with-while.plm"), "library L { fact open = 1\n component Box() { size: 10, 10\n    box { from: 0, 0; size: 10, 10; color: #ffffff }\n    mount \"inner.plm\" Card(width: 10) while open > 0 as C\n} }\n").unwrap();
    let (ok, said) = check_text(&dir.join("with-while.plm"));
    assert!(ok && said.contains(": ok ·"), "a nested mount says `while`: {said}");
    // Three levels: refused.
    std::fs::write(dir.join("top.plm"), "library T { component Box() { size: 10, 10\n    mount \"with-arg.plm\" Box() as W\n} }\n").unwrap();
    let (ok, said) = check_text(&dir.join("top.plm"));
    assert!(!ok && said.contains("two levels of nesting are enough"), "{said}");
    std::fs::write(dir.join("a.plm"), "library A { component Box() { size: 10, 10\n    box { from: 0, 0; size: 10, 10; color: #ffffff }\n    mount \"b.plm\" Box() as B\n} }\n").unwrap();
    std::fs::write(dir.join("b.plm"), "library B { component Box() { size: 10, 10\n    box { from: 0, 0; size: 10, 10; color: #ffffff }\n    mount \"a.plm\" Box() as A2\n} }\n").unwrap();
    let (ok, said) = check_text(&dir.join("a.plm"));
    assert!(!ok && said.contains("a unit cannot mount itself: a.plm → b.plm → a.plm"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn an_imported_librarys_logic_runs_when_the_unit_is_mounted() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("imported-logic");
    let done = command(&dir).arg("--scene").arg(tests().join("units_imported_logic.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "1", "--fps", "4"]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "{said}");
    let starts = said.lines().filter(|l| l.starts_with("logic  · ") && l.contains("units/beat.luau") && l.contains(" running in ")).count();
    assert_eq!(starts, 2, "one logic per mount name: {said}");
    assert_eq!(lines(&said, "plugin 'A__Beat' · permissions").len(), 1, "{said}");
    assert_eq!(lines(&said, "plugin 'B__Beat' · permissions").len(), 1, "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn nested_is_drawn_as_unfolded() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, on) = film("units_nested.plm", "1");
    let (said_inline, off) = film("units_nested_inline.plm", "1");
    // The outer instance and the inner one, a site of it.
    assert_eq!(lines(&said, "lazy   · attach").len(), 2, "{said}");
    assert!(!said_inline.contains("lazy   ·"), "the unfolded one made something at run time: {said_inline}");
    same_frames(&on, &off);
}

const HOST: &str = "language 0.14
scene Host {
    surface { size: 320, 140 }
    box { from: 0, 0; size: 320, 140; color: #0b0e12 }
    column { at: 10, 10; gap: 6
        mount \"units/outer.plm\" Body() as P
        group { size: 300, 14
            text \"host reads {P.F.n, 0}\" { at: 0, 7; anchor: left center; size: 10; color: #aaffaa }
        }
    }
}
";

fn inner(color: &str) -> String {
    std::fs::read_to_string(tests().join("units/inner.plm")).unwrap().replace("color: #224466", &format!("color: {color}"))
}

fn copy_scratch(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    std::fs::write(dir.join("host.plm"), HOST).unwrap();
    std::fs::copy(tests().join("units/outer.plm"), dir.join("units/outer.plm")).unwrap();
    std::fs::write(dir.join("units/inner.plm"), inner("#224466")).unwrap();
    dir
}

/// Films the scratch copy in real time; once the outer unit is attached, writes the inner file.
fn film_change(dir: &Path) -> String {
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let mut c = command(dir);
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "20000", "--fps", "4"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("pleamar runs");
    let err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut said = String::new();
    let mut changed = false;
    let mut done_at: Option<std::time::Instant> = None;
    let started = std::time::Instant::now();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        said.push_str(&line);
        said.push('\n');
        if !changed && line.contains("lazy   · attach slot") {
            changed = true;
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::fs::write(dir.join("units/inner.plm"), inner("#884422")).unwrap();
        } else if changed
            && done_at.is_none()
            && (line.contains("reload · the new scene on screen") || line.contains("is read again whole"))
        {
            done_at = Some(std::time::Instant::now());
        }
        if done_at.is_some_and(|t| t.elapsed().as_millis() > 1200) || started.elapsed().as_secs() > 90 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    said.push_str(&errs.join().unwrap());
    assert!(done_at.is_some(), "the change was not done with: {said}");
    said
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_change_in_the_inner_unit_swaps_the_outer_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = copy_scratch("swap");
    let said = film_change(&dir);
    assert!(said.contains("only units changed:"), "the outer unit was not swapped alone: {said}");
    assert!(!said.contains("host.plm read in"), "the whole scene was read again: {said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A unit in three rows whose logic answers in the row it was told in (`emit(…, row)`): only that
/// instance hears its own event.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn emit_to_a_row_reaches_that_row_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("emit-row");
    let host = "language 0.14\nscene Host {\n    surface { size: 320, 300 }\n    model rows max 3 { id: number }\n    box { from: 0, 0; size: 320, 300; color: #0b0e12 }\n    column { at: 10, 10; gap: 6\n        for r in rows key r.id {\n            mount \"units/pad.plm\" Piece(width: 300) as Pad\n        }\n    }\n}\n";
    std::fs::write(dir.join("host.plm"), host).unwrap();
    let pad = std::fs::read_to_string(tests().join("units/pad.plm")).unwrap()
        .replace("    fact count = 0", "    fact count = 0\n    fact mine = 0")
        .replace("    event tell ->", "    event tell ->\n    event answer ->")
        .replace("            text \"count {count, 0}\" { at: width - 8, 12; anchor: right center; size: 10; color: #ffcc00 }", "            text \"count {count, 0}\" { at: width - 8, 12; anchor: right center; size: 10; color: #ffcc00 }\n            text \"mine {mine, 0}\" { at: 8, 22; anchor: left center; size: 8; color: #88ff88 }")
        .replace("            on press hit { emit tell; count = count + 1 }", "            on press hit { emit tell; count = count + 1 }\n            on answer { mine = mine + 1 }");
    std::fs::write(dir.join("units/pad.plm"), pad).unwrap();
    std::fs::write(dir.join("units/pad.luau"), "on(\"tell\", function(payload, row)\n    emit(\"answer\", 1, row)\nend)\n").unwrap();
    let done = command(&dir).arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "1.5", "--fps", &FPS.to_string(), "--mouse", "60,106@600 out@1000"]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let frames = frames_of(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "{said}");
    assert!(frames.len() > 16, "short film: {}", frames.len());
    // The bars are at y 10..34, 96..120 (the one pressed) and 182..206.
    assert!(!changed(&frames, 9, 16, 10..310, 10..34), "the first row changed: {said}");
    assert!(changed(&frames, 9, 16, 10..310, 96..120), "the pressed row did not change (mine): {said}");
    assert!(!changed(&frames, 9, 16, 10..310, 182..206), "the third row changed: {said}");
}

/// Pixel `(x, y)` of the last frame.
fn at(f: &[image::RgbaImage], x: u32, y: u32) -> [u8; 4] {
    f.last().unwrap().get_pixel(x, y).0
}

fn near(a: [u8; 4], hex: u32) -> bool {
    let b = [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8];
    (0..3).all(|k| (a[k] as i32 - b[k] as i32).abs() <= 6)
}

/// A unit mounting units in its own rows (`units/nest_thread.plm`): one above with a parameter, one
/// per row picked by the record's value, while the record says so, each with its parameter.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn nested_in_rows_with_parameters_while_and_a_value() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, f) = film("units_nested_rows.plm", "1");
    assert!(f.len() > 10, "short film: {said}");
    // Above: `Top`, half the width (150).
    assert!(near(at(&f, 15, 20), 0x2255cc) && near(at(&f, 155, 20), 0x2255cc), "Top: {:?} {said}", at(&f, 15, 20));
    assert!(near(at(&f, 165, 20), 0x0b0e12), "Top is wider than its parameter: {said}");
    // Row 0: A (280 wide); row 1: B (260 wide); row 2: not shown (`while`).
    assert!(near(at(&f, 15, 55), 0x2255cc) && near(at(&f, 285, 55), 0x2255cc) && near(at(&f, 295, 55), 0x0b0e12), "row 0: {said}");
    assert!(near(at(&f, 15, 90), 0xcc3322) && near(at(&f, 265, 90), 0xcc3322) && near(at(&f, 275, 90), 0x0b0e12), "row 1: {said}");
    assert!(near(at(&f, 15, 125), 0x0b0e12), "row 2 shows a card: {said}");
    assert!(said.contains("instance P.Top"), "{said}");
}

/// A change in a unit mounted in the rows of another swaps the outer one (the scene is not read again).
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_change_in_a_unit_of_the_rows_swaps_the_outer_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("rows-swap");
    std::fs::write(dir.join("host.plm"), std::fs::read_to_string(tests().join("units_nested_rows.plm")).unwrap()).unwrap();
    for f in ["nest_thread.plm", "nest_thread.luau", "nest_a.plm", "nest_b.plm"] {
        std::fs::copy(tests().join("units").join(f), dir.join("units").join(f)).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let mut c = command(&dir);
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "20000", "--fps", "4"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("pleamar runs");
    let err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut said = String::new();
    let (mut changed_at, mut done_at) = (None::<std::time::Instant>, None::<std::time::Instant>);
    let started = std::time::Instant::now();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        said.push_str(&line);
        said.push('\n');
        if changed_at.is_none() && line.contains("instance P.A") {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let a = std::fs::read_to_string(dir.join("units/nest_a.plm")).unwrap().replace("#2255cc", "#22cc55");
            std::fs::write(dir.join("units/nest_a.plm"), a).unwrap();
            changed_at = Some(std::time::Instant::now());
        } else if changed_at.is_some() && done_at.is_none() && (line.contains("reload · the new scene on screen") || line.contains("is read again whole")) {
            done_at = Some(std::time::Instant::now());
        }
        if done_at.is_some_and(|t| t.elapsed().as_millis() > 1500) || started.elapsed().as_secs() > 90 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    said.push_str(&errs.join().unwrap());
    let f = frames_of(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done_at.is_some(), "the change was not done with: {said}");
    assert!(said.contains("only units changed:"), "the outer unit was not swapped alone: {said}");
    assert!(near(at(&f, 15, 55), 0x22cc55) && near(at(&f, 15, 20), 0x22cc55), "the changed card is not on screen: {:?} {said}", at(&f, 15, 55));
    assert!(near(at(&f, 15, 90), 0xcc3322), "the other card is gone: {said}");
}
