//! Hot reload of one unit (track H, F2 of `docs/design-units.md`): a scene that mounts a unit, filmed
//! while the test writes the unit's files in a scratch copy.
//! - a change only in the unit's `.plm` swaps the unit in the running scene: the log says so and the
//!   scene is not read again; the frames after it are those of a fresh start with the new unit;
//! - a unit that does not compile: the one running stays (and the error is said);
//! - a change in its interface: the whole scene is read again, as before;
//! - a change in an image it carries: its key changes, it is compiled again (whole reload).
//!
//! Run with: `cargo test --release --test units_reload -- --ignored --test-threads=1`.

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
    box { from: 0, 0; size: 200, 80; color: #101010 }
    column { at: 10, 10; gap: 6
        mount \"units/badge.plm\" Badge(width: 180) as B
        group { size: 180, 14
            text \"host {B.count, 0}\" { at: 0, 7; anchor: left center; size: 10; color: #ffffff }
        }
    }
}
";

fn badge(color: &str, extra: &str) -> String {
    format!(
        "library Badge {{
    fact count = 2
    image logo = file \"logo.png\", 8, 8
{extra}
    component Badge(width: number = 100) {{
        size: width, 30
        box {{ from: 0, 0; size: width, 30; color: {color} }}
        image logo {{ at: 4, 4; size: 8, 8 }}
    }}
}}
"
    )
}

fn logo(path: &Path, rgba: [u8; 4]) {
    image::RgbaImage::from_pixel(8, 8, image::Rgba(rgba)).save(path).unwrap();
}

/// A scratch copy: the host, its unit and the unit's image.
fn scratch(tag: &str, color: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-reload-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state", "home/run", "frames", "units"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("host.plm"), HOST).unwrap();
    std::fs::write(dir.join("units/badge.plm"), badge(color, "")).unwrap();
    logo(&dir.join("units/logo.png"), [255, 255, 0, 255]);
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
        .env("PLEAMAR_LAZY_CHECK", "1");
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
fn a_unit_changed_is_swapped_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("swap", "#224466");
    let (said, last) = film_with_change(&dir, |d| std::fs::write(d.join("units/badge.plm"), badge("#884422", "")).unwrap(), &["reload · the new scene on screen"]);
    timing(&said);
    assert!(said.contains("only units changed:"), "the unit was not swapped alone: {said}");
    assert!(!said.contains("host.plm read in") && !said.contains("given back as it was read"), "the whole scene was read again: {said}");
    assert!(!said.contains("panicked"), "{said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the swap is not the one of a fresh start with the new unit");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_unit_that_does_not_compile_leaves_the_old_one() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("broken", "#224466");
    let before = fresh(&dir);
    // Broken, then put back as it was: the old one ran all along, and its error goes.
    let (said, last) = film_with_steps(
        &dir,
        vec![
            (Box::new(|d: &Path| std::fs::write(d.join("units/badge.plm"), badge("#224466", "    nonsense here")).unwrap()), &["a unit does not compile"]),
            (Box::new(|d: &Path| std::fs::write(d.join("units/badge.plm"), badge("#224466", "")).unwrap()), &["nothing to do"]),
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(said.contains("the one running stays"), "{said}");
    assert!(!said.contains("host.plm read in"), "the whole scene was read again: {said}");
    assert!(last == before, "the old unit is not what is on screen");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn an_interface_change_reads_the_whole_scene() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("iface", "#224466");
    let (said, last) = film_with_change(&dir, |d| std::fs::write(d.join("units/badge.plm"), badge("#448822", "    fact other = 1")).unwrap(), &["reload · the new scene on screen"]);
    timing(&said);
    assert!(said.contains("is read again whole"), "{said}");
    assert!(said.contains("host.plm read in"), "the whole scene was not read again: {said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the reload is not the one of a fresh start");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn an_image_change_compiles_the_unit_again() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("image", "#224466");
    let (said, last) = film_with_change(&dir, |d| logo(&d.join("units/logo.png"), [0, 255, 255, 255]), &["reload · the new scene on screen"]);
    assert!(said.contains("a file it carries"), "{said}");
    assert!(said.matches("badge.plm: compiled in").count() >= 2, "the unit was not compiled again: {said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the reload is not the one of a fresh start with the new image");
}

/// A host that shares names (`share`), and a unit that reads them without a `share` of its own, as
/// ola's pieces do: hot reload compiles it with the host's shared file, or it does not compile.
const HOST_SHARING: &str = "language 0.14
scene Host {
    surface { size: 200, 80 }
    let card = #203040
    let ink = #f0f0f0
    share \"units/shared.plm\"
    box { from: 0, 0; size: 200, 80; color: #101010 }
    column { at: 10, 10; gap: 6
        mount \"units/tinted.plm\" Tinted() as T
    }
}
";

fn tinted(color: &str) -> String {
    format!(
        "library Tinted {{
    component Tinted() {{
        size: 180, 40
        box {{ from: 0, 0; size: 180, 40; color: card }}
        box {{ from: 6, 6; size: 60, 28; color: {color} }}
        box {{ from: 80, 6; size: 60, 28; color: ink }}
    }}
}}
"
    )
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_unit_reading_shared_names_is_swapped_alone() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = scratch("shared", "#224466");
    std::fs::write(dir.join("host.plm"), HOST_SHARING).unwrap();
    std::fs::write(dir.join("units/shared.plm"), "shared {\n    colour card, ink\n}\n").unwrap();
    std::fs::write(dir.join("units/tinted.plm"), tinted("#224466")).unwrap();
    let (said, last) = film_with_change(&dir, |d| std::fs::write(d.join("units/tinted.plm"), tinted("#884422")).unwrap(), &["reload · the new scene on screen", "the one running stays"]);
    timing(&said);
    assert!(!said.contains("the one running stays"), "the unit did not compile with the host's shared names: {said}");
    assert!(said.contains("only units changed:"), "the unit was not swapped alone: {said}");
    assert!(!said.contains("host.plm read in"), "the whole scene was read again: {said}");
    let again = fresh(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(last == again, "the frame after the swap is not the one of a fresh start with the new unit");
}
