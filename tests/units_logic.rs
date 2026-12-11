//! A mounted unit's logic (track K of `docs/design-units.md`, 7.1): a library with a `.luau` beside it
//! (`units/pad.plm`, `units/pad.luau`) runs as the plugin of the host when it is mounted, one logic per
//! `as NAME`, as it does when the scene imports the library.
//! - `units_logic.plm` vs `units_logic_inline.plm`, and the three rows of `units_logic_rows.plm` vs
//!   `units_logic_rows_inline.plm`: the logic sets a text and a model and hears a press; every frame
//!   the same; its logic started once.
//! - Scratch copies, filmed while the test writes their files: a change only in the unit's `.plm` does
//!   not start its logic again; a change in its `.luau` does; so does a change of its interface.
//! - Approval: the same as when imported (by the library's `.luau` file), a mount without `as`, an
//!   imported library and a mounted one of the same file both running, `--check` of the logic.
//!
//! Run with: `cargo test --release --test units_logic -- --ignored --test-threads=1`.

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

/// A scratch folder with a throwaway home (nothing of the real one is read or written).
fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-logic-{}-{tag}", std::process::id()));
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

/// Films `plm` (a scene of `tests/`) driven by a mouse script: what it said and its frames.
fn film(plm: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = scratch(plm);
    let mut c = command(&dir);
    c.arg("--scene").arg(tests().join(plm)).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let frames = frames_of(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({plm}): {said}");
    (said, frames)
}

fn lines<'a>(said: &'a str, has: &str) -> Vec<&'a str> {
    said.lines().filter(|l| l.contains(has)).collect()
}

/// How many times a logic file was run (started, or started again).
fn starts(said: &str, luau: &str) -> usize {
    said.lines().filter(|l| l.starts_with("logic  · ") && l.contains(luau) && l.contains(" running in ")).count()
}

/// Whether frames `a` and `b` differ inside the box `x0..x1` × `y0..y1`.
fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

/// Every frame the same from the third on: in the first two, a logic's first writes (a plugin's as
/// much as a mounted one's) race the first frame, and either may show them or not yet.
fn same_frames(on: &[image::RgbaImage], off: &[image::RgbaImage]) {
    assert_eq!(on.len(), off.len());
    let differ: Vec<usize> = (2..on.len()).filter(|&k| on[k] != off[k]).collect();
    let boxes: Vec<String> = differ
        .iter()
        .take(3)
        .map(|&k| {
            let (w, h) = on[k].dimensions();
            let xs = (0..w).filter(|&x| (0..h).any(|y| on[k].get_pixel(x, y) != off[k].get_pixel(x, y)));
            let ys = (0..h).filter(|&y| (0..w).any(|x| on[k].get_pixel(x, y) != off[k].get_pixel(x, y)));
            format!("frame {k}: x {:?}..{:?}, y {:?}..{:?}", xs.clone().next(), xs.last(), ys.clone().next(), ys.last())
        })
        .collect();
    assert!(differ.is_empty(), "frames that differ mounted vs imported: {differ:?} (of {}): {boxes:?}", on.len());
}

#[test]
#[ignore = "run with --ignored (through the build lock)"]
fn check_says_the_logic_and_reads_it() {
    let dir = scratch("check");
    let run = |args: &[&Path]| {
        let done = command(&dir).arg("--check").args(args).output().expect("pleamar --check runs");
        (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
    };
    for f in ["units_logic.plm", "units_logic_inline.plm", "units_logic_rows.plm", "units_logic_rows_inline.plm"] {
        let (ok, said) = run(&[&tests().join(f)]);
        assert!(ok && said.contains(": ok ·"), "{f}: {said}");
        assert!(!said.contains("warning"), "{f}: {said}");
    }
    // The unit alone keeps its line, no longer «from F2».
    let (ok, said) = run(&[&tests().join("units/pad.plm")]);
    assert!(ok, "{said}");
    let line = lines(&said, "its logic is")[0];
    assert!(line.contains("pad.luau") && line.contains("once for each name it is mounted as") && !line.contains("F2"), "{line}");
    // A name the logic writes that the unit does not declare: said as for a plugin's, with the logic's line.
    std::fs::copy(tests().join("units/pad.plm"), dir.join("units/pad.plm")).unwrap();
    std::fs::write(dir.join("units/pad.luau"), "text.titel = \"x\"\nemit(\"tel\")\n").unwrap();
    std::fs::write(dir.join("host.plm"), "language 0.14\nscene Host {\n    surface { size: 100, 100 }\n    mount \"units/pad.plm\" Piece(width: 90) as M\n}\n").unwrap();
    let (ok, said) = run(&[&dir.join("host.plm")]);
    assert!(ok, "{said}");
    assert!(said.contains("pad.luau:1:") && said.contains("there is no text 'titel' in the boundary of plugin 'M'"), "{said}");
    assert!(said.contains("pad.luau:2:") && said.contains("there is no event 'tel' in the boundary of plugin 'M'"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn mounted_logic_is_drawn_as_the_imported_plugin() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The piece's bar is at y 10..34.
    let script = "60,20@400 click@600 click@900 out@1300";
    let (said, on) = film("units_logic.plm", script, "2");
    let (said_inline, off) = film("units_logic_inline.plm", script, "2");
    assert!(lines(&said, "lazy   · attach").len() == 1, "{said}");
    assert!(!said_inline.contains("lazy   ·"), "the imported one made something at run time: {said_inline}");
    // One logic, started once, as the plugin of the name it is mounted as.
    assert_eq!(starts(&said, "units/pad.luau"), 1, "{said}");
    assert_eq!(lines(&said, "plugin 'Pad' · permissions").len(), 1, "{said}");
    assert_eq!(starts(&said_inline, "units/pad.luau"), 1, "{said_inline}");
    // It set the text and the model, and heard the presses: «told 1», «told 2».
    assert!(said.contains("Text(\"Pad.title\", \"told 2\")"), "the logic did not hear the presses: {said}");
    // (Frames at 20 a second: the hover at 8, the presses at 12 and 18.)
    assert!(changed(&on, 9, 16, 10..310, 10..34), "the first press did not change its text");
    assert!(changed(&on, 9, 16, 10..310, 40..90), "the first press did not change its model");
    assert!(changed(&on, 16, 22, 10..310, 10..90), "the second press did nothing");
    same_frames(&on, &off);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn one_logic_for_the_three_rows() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The bars are at y 10..34, 96..120 and 182..206.
    let script = "60,20@400 click@600 60,106@800 click@900 60,192@1100 click@1200 out@1500";
    let (said, on) = film("units_logic_rows.plm", script, "2.5");
    let (said_inline, off) = film("units_logic_rows_inline.plm", script, "2.5");
    let attached = lines(&said, "lazy   · attach");
    assert_eq!(attached.len(), 3, "{said}");
    assert!(attached.iter().all(|l| l.contains("instance Pad in row")), "{attached:?}");
    assert!(!said_inline.contains("lazy   ·"), "{said_inline}");
    assert_eq!(starts(&said, "units/pad.luau"), 1, "one logic for the three rows: {said}");
    assert_eq!(starts(&said_inline, "units/pad.luau"), 1, "{said_inline}");
    // Every press of any row reached it, once: «told 3».
    assert!(said.contains("Text(\"Pad.title\", \"told 3\")"), "{said}");
    assert!(!said.contains("Text(\"Pad.title\", \"told 4\")"), "heard more than once: {said}");
    same_frames(&on, &off);
}

/// The host of the scratch copies: the unit mounted as `Pad`.
const HOST: &str = "language 0.14
scene Host {
    surface { size: 320, 140 }
    box { from: 0, 0; size: 320, 140; color: #0b0e12 }
    column { at: 10, 10; gap: 6
        mount \"units/pad.plm\" Piece(width: 300) as Pad
        group { size: 300, 14
            text \"host reads {Pad.count, 0}\" { at: 0, 7; anchor: left center; size: 10; color: #aaffaa }
        }
    }
}
";

/// The unit of the scratch copies: its box colour, and what else its interface says.
fn unit(color: &str, extra: &str) -> String {
    let src = std::fs::read_to_string(tests().join("units/pad.plm")).unwrap();
    src.replace("color: mix(#335577, #66aaee, hit.hover)", &format!("color: mix({color}, #66aaee, hit.hover)")).replace("    event tell ->", &format!("    event tell ->\n{extra}"))
}

/// The logic of the scratch copies: the text it gives its title at its start.
fn logic(title: &str) -> String {
    std::fs::read_to_string(tests().join("units/pad.luau")).unwrap().replace("\"ready\"", &format!("\"{title}\""))
}

fn copy_scratch(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    std::fs::write(dir.join("host.plm"), HOST).unwrap();
    std::fs::write(dir.join("units/pad.plm"), unit("#335577", "")).unwrap();
    std::fs::write(dir.join("units/pad.luau"), logic("ready")).unwrap();
    dir
}

type Step = (Box<dyn FnOnce(&Path)>, &'static [&'static str]);

/// Films the scratch copy in real time; once its unit is attached, each step writes its files in turn
/// (the next once the one before is done with); then it is stopped by its own PID.
fn film_with_steps(dir: &Path, steps: Vec<Step>) -> (String, image::RgbaImage) {
    // (Frames of an earlier film in this folder would be taken for these.)
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let mut c = command(dir);
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "20000", "--fps", "4"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("pleamar runs");
    let err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut said = String::new();
    let mut steps = steps.into_iter();
    let mut waiting: Option<&'static [&'static str]> = None;
    let mut attached = false;
    let mut done_at: Option<std::time::Instant> = None;
    let started = std::time::Instant::now();
    let mut next = |waiting: &mut Option<&'static [&'static str]>, done_at: &mut Option<std::time::Instant>| match steps.next() {
        Some((change, until)) => {
            std::thread::sleep(std::time::Duration::from_millis(400));
            change(dir);
            *waiting = Some(until);
        }
        None => *done_at = Some(std::time::Instant::now()),
    };
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        said.push_str(&line);
        said.push('\n');
        if !attached && line.contains("lazy   · attach slot") {
            attached = true;
            next(&mut waiting, &mut done_at);
        } else if done_at.is_none() && waiting.is_some_and(|u| u.iter().any(|x| line.contains(x))) {
            waiting = None;
            next(&mut waiting, &mut done_at);
        }
        if done_at.is_some_and(|t| t.elapsed().as_millis() > 1500) || started.elapsed().as_secs() > 90 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    said.push_str(&errs.join().unwrap());
    assert!(done_at.is_some(), "the changes were not done with: {said}");
    let mut frames = frames_of(dir);
    let last = frames.remove(frames.len() - 2);
    (said, last)
}

/// A short film of the scratch copy as its files are now: its last frame.
fn fresh(dir: &Path) -> image::RgbaImage {
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let done = command(dir).arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "1", "--fps", "4"]).output().expect("pleamar runs");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    frames_of(dir).pop().unwrap()
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn only_its_luau_or_its_interface_starts_it_again() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = copy_scratch("restart");
    let luau = "units/pad.luau";
    // The unit's `.plm` alone (its colour): swapped in, the logic keeps running.
    let (said, _) = film_with_steps(&dir, vec![(Box::new(|d: &Path| std::fs::write(d.join("units/pad.plm"), unit("#884422", "")).unwrap()), &["reload · the new scene on screen"])]);
    assert!(said.contains("only units changed:"), "the unit was not swapped alone: {said}");
    assert!(!said.contains("host.plm read in"), "the whole scene was read again: {said}");
    assert_eq!(starts(&said, luau), 1, "the logic started again with a change of the unit's `.plm`: {said}");
    // Its `.luau`: started again, and only it; what it writes at its start is on screen.
    let (said, last) = film_with_steps(&dir, vec![(Box::new(|d: &Path| std::fs::write(d.join("units/pad.luau"), logic("changed")).unwrap()), &["plugin 'Pad' · permissions"])]);
    assert_eq!(starts(&said, luau), 2, "its `.luau` did not start it again: {said}");
    assert!(!said.contains("host.plm read in"), "the whole scene was read again: {said}");
    let again = fresh(&dir);
    assert!(last == again, "the frame after saving its `.luau` is not the one of a fresh start");
    // Its interface (a fact more): the whole scene is read again, and the logic starts again.
    let (said, _) = film_with_steps(&dir, vec![(Box::new(|d: &Path| std::fs::write(d.join("units/pad.plm"), unit("#884422", "    fact other = 1")).unwrap()), &["interface changed"])]);
    assert!(said.contains("is read again whole"), "{said}");
    assert!(said.contains("plugin 'Pad' · its interface changed"), "{said}");
    assert_eq!(starts(&said, luau), 2, "{said}");
    assert!(!said.contains("panicked"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The unit asks for something (`permissions`), with a mount without `as`, and the same file imported.
fn asking_scratch(tag: &str, host: &str) -> PathBuf {
    let dir = scratch(tag);
    let pad = std::fs::read_to_string(tests().join("units/pad.plm")).unwrap().replace("    text title", "    permissions { run: \"date\" }\n    text title");
    std::fs::write(dir.join("units/pad.plm"), pad).unwrap();
    std::fs::write(dir.join("units/pad.luau"), logic("ready")).unwrap();
    std::fs::write(dir.join("host.plm"), host).unwrap();
    dir
}

fn short_film(dir: &Path) -> String {
    let done = command(dir).arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "1", "--fps", "4"]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "{said}");
    said
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn it_is_approved_as_the_imported_plugin_is() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let host = "language 0.14\nscene Host {\n    surface { size: 320, 100 }\n    box { from: 0, 0; size: 320, 100; color: #0b0e12 }\n    mount \"units/pad.plm\" Piece(width: 300)\n}\n";
    let imported = "language 0.14\nimport \"units/pad.plm\"\nscene Host {\n    surface { size: 320, 100 }\n    box { from: 0, 0; size: 320, 100; color: #0b0e12 }\n    Piece(width: 300)\n}\n";
    let dir = asking_scratch("approval", host);
    // Not approved: it runs touching nothing, and says so, under the hidden name of the site.
    let said = short_film(&dir);
    assert_eq!(starts(&said, "units/pad.luau"), 1, "{said}");
    assert!(said.contains("plugin 'mount0' · ⚠ NOT APPROVED"), "{said}");
    assert!(said.contains("pleamar --approve"), "{said}");
    // `--approve` shows it, by the library's file.
    let done = command(&dir).arg("--approve").arg(dir.join("host.plm")).arg("--yes").output().unwrap();
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    assert!(out.contains("'mount0'") && out.contains("commands: date"), "{out}");
    let said = short_film(&dir);
    assert!(!said.contains("NOT APPROVED"), "approved, and still not: {said}");
    assert!(said.contains("plugin 'mount0' · permissions · commands: date"), "{said}");
    // The same file imported by another scene: already approved (the key is the file), and both run
    // when one scene has them both, each under its own name.
    std::fs::write(dir.join("host.plm"), imported).unwrap();
    let said = short_film(&dir);
    assert!(!said.contains("NOT APPROVED") && said.contains("plugin 'Pad' · permissions · commands: date"), "{said}");
    let both = "language 0.14\nimport \"units/pad.plm\"\nscene Host {\n    surface { size: 320, 200 }\n    box { from: 0, 0; size: 320, 200; color: #0b0e12 }\n    column { at: 10, 10; gap: 6\n        Piece(width: 300)\n        mount \"units/pad.plm\" Piece(width: 300) as M\n    }\n}\n";
    std::fs::write(dir.join("host.plm"), both).unwrap();
    let said = short_film(&dir);
    assert_eq!(starts(&said, "units/pad.luau"), 2, "the imported and the mounted one did not both run: {said}");
    assert!(said.contains("plugin 'Pad' · permissions") && said.contains("plugin 'M' · permissions"), "{said}");
    assert!(!said.contains("NOT APPROVED"), "{said}");
    // A change of what it asks for is not approved any more.
    let pad = std::fs::read_to_string(dir.join("units/pad.plm")).unwrap().replace("run: \"date\"", "run: \"date\", \"ls\"");
    std::fs::write(dir.join("units/pad.plm"), pad).unwrap();
    let said = short_film(&dir);
    assert!(said.contains("plugin 'Pad' · ⚠ NOT APPROVED") && said.contains("plugin 'M' · ⚠ NOT APPROVED"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
