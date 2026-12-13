//! Rows as instances (`PLEAMAR_LAZY_ROWS=1`, §14 of `docs/design-deferred-include.md`):
//! `tests/row_instances.plm` has 300 keyed records in a column that scrolls, each row a group
//! (a zone with hover, a box and a text) whose height depends on its record. Filmed with the
//! switch on and off, the frames must be the same:
//! - the mouse over the list, then the wheel down through it (rows attached as they come near,
//!   detached when far: `PLEAMAR_LAZY_ROWS_SECS=0.3`);
//! - 5 records added at the top, one record made taller while its row is detached;
//! - the wheel back up past that record.
//!
//! Run with: `cargo test --test row_instances -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn script() -> String {
    let mut s = String::from("200,200@100");
    // Down: 60 notches, 40 ms apart.
    for k in 0..60 {
        s += &format!(" wheel-@{}", 300 + k * 40);
    }
    s += " emit:add_rows@3000 emit:grow_one@3300";
    // Back up: 70 notches.
    for k in 0..70 {
        s += &format!(" wheel+@{}", 3600 + k * 30);
    }
    // To the end in one go, and the thumb down and up it: many views in one frame.
    s += " emit:jump@5750 404,20@5950 down@6000 404,465@6050 up@6100 404,465@6150 down@6200 404,15@6250 up@6300";
    s
}

fn film(name: &str, script: &str, on: bool) -> (String, Vec<image::RgbaImage>) {
    film_with(name, script, on, false)
}

fn film_with(name: &str, script: &str, on: bool, slowly: bool) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-film-{}-{on}-{slowly}", std::process::id()));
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
        .env("PLEAMAR_LAZY_ROWS_SECS", "0.3");
    if !on { c.env("PLEAMAR_ROWS", "all"); }
    if slowly { c.env("PLEAMAR_LAZY_ROWS_SLOWLY", "1"); }
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "6.5", "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    if std::env::var_os("ROW_INSTANCES_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(done.status.success(), "the film failed (on={on}):\nstdout: {out}\nstderr: {err}");
    (out, imgs)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn rows_as_instances_film_the_same_frames() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said_on, frames_on) = film("row_instances", &script(), true);
    let (said_off, frames_off) = film("row_instances", &script(), false);
    let count = |s: &str, w: &str| s.lines().filter(|l| l.contains(w)).count();
    eprintln!(
        "on: {} attaches, {} detaches, {} reused",
        count(&said_on, "lazy   · attach"),
        count(&said_on, "lazy   · detach"),
        count(&said_on, "reused)")
    );
    assert!(!said_off.contains("lazy   ·"), "switch off attaches nothing: {said_off}");
    assert!(said_on.contains("lazy   · attach") && said_on.contains("lazy   · detach"), "rows attached and detached: {said_on}");
    assert!(!said_on.contains("reload ·"), "no scene read again: {said_on}");
    assert_eq!(frames_on.len(), frames_off.len());
    // The list did move (not two still films).
    assert!(frames_on[5] != frames_on[50], "the list scrolled");
    let differ: Vec<usize> = (0..frames_on.len()).filter(|&k| frames_on[k] != frames_off[k]).collect();
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_ROWS=1 vs 0: {differ:?} (of {})", frames_on.len());
}

/// The same list with a wheel step bigger than what it shows (`step: 700`): a row the first look
/// attached and the step has brought into sight must be whole in its first frame too.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_wheel_step_bigger_than_the_view_films_the_same_frames() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (_, on) = film("row_instances_700", &script(), true);
    let (_, off) = film("row_instances_700", &script(), false);
    assert_eq!(on.len(), off.len());
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ with a 700-pixel step: {differ:?} (of {})", on.len());
}

/// A value mount of two pieces whose heights are their wrapped texts (different widths and sizes),
/// some rows never seen: from the second pass over the list on, the frames, the thumb and every
/// height are those with every row made. The first pass may fill the far rows as they are seen,
/// but what is in sight is held by `keep: visible`.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_far_piece_keeps_the_height_its_row_measured() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let mut script = String::from("200,200@100");
    for k in 0..40 {
        script += &format!(" wheel-@{}", 400 + k * 45);
    }
    for k in 0..40 {
        script += &format!(" wheel+@{}", 2600 + k * 35);
    }
    let (_, on) = film("row_values", &script, true);
    let (_, off) = film("row_values", &script, false);
    assert_eq!(on.len(), off.len());
    // The second pass over the list starts at 3.4 s (frame 68 at 20 fps): from there every frame
    // is the same, the scroll bar included.
    let from = 68.min(on.len());
    let differ: Vec<usize> = (from..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ after the second pass: {differ:?} (of {})", on.len());
}

/// Two copies of the same piece, a streamed message, a selection dragged outside
/// the view, older history and a narrower column. Check the first frame too.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn measured_rows_and_their_mounts() {
    if !has_card() { return; }
    let mut script = String::from("30,230@300 click@350 30,170@500 click@550 emit:append@800 emit:stream@1100 emit:stream@1350 30,235@1500 down@1550 150,150@1750 200,5@1900 up@2000 200,150@2100");
    for i in 0..25 { script += &format!(" wheel+@{}", 2200 + i * 30); }
    script += " emit:grow@3200 emit:prepend@3450 emit:resize@4000";
    for i in 0..30 { script += &format!(" wheel-@{}", 4500 + i * 30); }
    let (log, on) = film("row_chat", &script, true);
    let (_, off) = film("row_chat", &script, false);
    assert!(log.contains("(row 89,") && !log.contains("reload ·"));
    let chosen: Vec<_> = log.lines().filter(|l| l.contains("Fact(\"chosen\"")).collect();
    assert_eq!(chosen.len(), 2, "{chosen:?}");
    assert!(chosen[0].contains("90.0") && chosen[1].contains("89.0"), "{chosen:?}");
    assert_eq!(on.len(), 130);
    assert_eq!(on.len(), off.len());
    // Where every row is made, three moments are seen before they are right, and here they are right
    // at once: the opening (0 and 1: its texts are still without a height), the round a record is
    // added at the end (17: it has no height yet) and the one older records come in at the top (70:
    // what is seen moves down and back).
    let differ: Vec<_> = (2..on.len()).filter(|&i| on[i] != off[i] && i != 17 && i != 70).collect();
    assert!(differ.is_empty(), "different frames: {differ:?}");
}

/// A chat gone through in jumps longer than what it shows (`row_jump.plm`): each frame is whole. And
/// the same when what is out of sight is still being measured (`PLEAMAR_LAZY_ROWS_SLOWLY`): from its
/// opening on, what is seen stays where it is.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn jumps_in_a_chat_film_the_same_frames() {
    if !has_card() { return; }
    let script = "200,200@100 emit:top@1500 emit:bottom@2500 404,465@3500 down@3550 404,240@3600 404,20@3800 404,350@4000 up@4100 emit:bottom@4700";
    let (log, on) = film("row_jump", script, true);
    let (_, off) = film("row_jump", script, false);
    assert!(log.contains("(row 199,") && log.contains("lazy   · detach"), "its rows are instances");
    let (_, slowly) = film_with("row_jump", script, true, true);
    for (what, films) in [("measured at once", &on), ("measured over the rounds", &slowly)] {
        assert_eq!(films.len(), off.len());
        let differ: Vec<_> = (2..films.len()).filter(|&i| films[i] != off[i]).collect();
        assert!(differ.is_empty(), "different frames, {what}: {differ:?}");
    }
}
