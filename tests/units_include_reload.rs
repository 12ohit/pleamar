//! Hot reload of an include made a unit (track N, `docs/design-units.md` 8): a scene whose include is a
//! unit, filmed while the test writes the include's file in a scratch copy.
//! - a change in what the part draws swaps its unit alone (the host is not read again) and the frame
//!   after it is the one of a fresh start with the new file;
//! - a change in what it declares for the host (a new fact) reads the whole scene again.
//!
//! Run with: `cargo test --release --test units_include_reload -- --ignored --test-threads=1`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const HOST: &str = "language 0.14
scene Host {
    surface { size: 200, 80 }
    fact tick = 0
    let ink = #f0f0f0
    box { from: 0, 0; size: 200, 80; color: #101010 }
    include \"chat/bar.plm\"
}
";

fn bar(color: &str, extra: &str) -> String {
    format!(
        "part Bar {{
{extra}
    box {{ from: 10, 10; size: 180, 30; color: {color} }}
    text \"bar {{tick, 0}}\" {{ at: 14, 25; anchor: left center; size: 10; color: ink }}
}}
"
    )
}

/// A scratch copy: the host and its include.
fn scratch(tag: &str, color: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-include-reload-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state", "home/run", "frames", "chat"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("host.plm"), HOST).unwrap();
    std::fs::write(dir.join("chat/bar.plm"), bar(color, "")).unwrap();
    dir
}

fn command(dir: &Path, seconds: &str) -> Command {
    let home = dir.join("home");
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME", "PLEAMAR_TIMING"] {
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
        .env("PLEAMAR_SCENE_CACHE_LOG", "1")
        .env("PLEAMAR_LAZY_CHECK", "1")
        .env("PLEAMAR_INCLUDE_UNITS", "1");
    c.arg("--scene").arg(dir.join("host.plm")).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", seconds, "--fps", "4"]);
    c
}

/// The frame `back` places from the last one written.
fn frame_back(dir: &Path, back: usize) -> image::RgbaImage {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("frames")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let p = &names[names.len().checked_sub(1 + back).expect("a frame")];
    image::open(p).unwrap().to_rgba8()
}

/// A short film of the scratch copy as its files are now: its last frame.
fn fresh(dir: &Path) -> image::RgbaImage {
    let _ = std::fs::remove_dir_all(dir.join("frames"));
    std::fs::create_dir_all(dir.join("frames")).unwrap();
    let done = command(dir, "1").output().expect("pleamar runs");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    frame_back(dir, 0)
}

/// A change of the scratch copy's files, and what is printed once it is done with.
type Step = (Box<dyn FnOnce(&Path)>, &'static [&'static str]);

/// Films the scratch copy; once its unit is attached, each step writes its files in turn (the next
/// once the one before is done with); the film goes on a moment after the last, then it is stopped.
/// What it said, and its last frame.
fn film_with_steps(dir: &Path, steps: Vec<Step>) -> (String, image::RgbaImage) {
    let mut child = command(dir, "20000").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("pleamar runs");
    let err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut said = String::new();
    let mut steps = steps.into_iter();
    let mut waiting: Option<&'static [&'static str]> = None;
    let mut attached = false;
    let mut done_at: Option<std::time::Instant> = None;
    let started = std::time::Instant::now();
    let mut next = |dir: &Path, waiting: &mut Option<&'static [&'static str]>, done_at: &mut Option<std::time::Instant>| match steps.next() {
        Some((change, until)) => {
            // A moment on screen first.
            std::thread::sleep(std::time::Duration::from_millis(300));
            change(dir);
            *waiting = Some(until);
        }
        None => *done_at = Some(std::time::Instant::now()),
    };
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    for line in lines.map_while(Result::ok) {
        said.push_str(&line);
        said.push('\n');
        if !attached && line.contains("lazy   · attach slot") {
            attached = true;
            next(dir, &mut waiting, &mut done_at);
        } else if done_at.is_none() && waiting.is_some_and(|u| u.iter().any(|x| line.contains(x))) {
            waiting = None;
            next(dir, &mut waiting, &mut done_at);
        }
        if done_at.is_some_and(|t| t.elapsed().as_millis() > 1200) || started.elapsed().as_secs() > 90 {
            break;
        }
    }
    // Ours: stopped by its own PID.
    let _ = child.kill();
    let _ = child.wait();
    said.push_str(&errs.join().unwrap());
    assert!(done_at.is_some(), "the changes were not done with: {said}");
    // The one before the last: the last may have been cut short by the stop.
    let last = frame_back(dir, 1);
    (said, last)
}

fn film_with_change(dir: &Path, change: impl FnOnce(&Path) + 'static, until: &'static [&'static str]) -> (String, image::RgbaImage) {
    film_with_steps(dir, vec![(Box::new(change), until)])
}

fn timing(said: &str) {
    for l in said.lines().filter(|l| l.contains("reload ·") || l.contains("units  ·") || l.contains("timing · reload")) {
        println!("    {l}");
    }
}


#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn an_include_changed_is_swapped_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("swap", "#224466");
    let (said, last) = film_with_change(&dir, |d| std::fs::write(d.join("chat/bar.plm"), bar("#884422", "")).unwrap(), &["reload · the new scene on screen"]);
    timing(&said);
    assert!(said.contains("only units changed:"), "the include's unit was not swapped alone: {said}");
    assert!(!said.contains("host.plm read in") && !said.contains("given back as it was read"), "the whole scene was read again: {said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the swap is not the one of a fresh start with the new file");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn what_an_include_declares_reads_the_whole_scene() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("declares", "#224466");
    let (said, last) = film_with_change(&dir, |d| std::fs::write(d.join("chat/bar.plm"), bar("#448822", "    fact other = 1")).unwrap(), &["reload · the new scene on screen"]);
    timing(&said);
    assert!(said.contains("read again whole") || said.contains("is read again"), "{said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the reload is not the one of a fresh start");
}
