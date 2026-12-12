//! Includes as units (track N of `docs/design-units.md`, section 8): a scene whose includes become
//! units is drawn the same as the same scene with them inline (`PLEAMAR_INCLUDE_UNITS=0`).
//! - `units_include.plm`: a panel (a hover, a press that writes the host's prop and emits the host's
//!   event, a list of the host's model, a fact/prop/event it declares that the host and the logic use)
//!   and a footer that reads what the panel declared.
//!
//! Films: `cargo test --release --test units_include -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn home(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-mount-{}-{tag}", std::process::id()));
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
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_CHECK", "1")
        .env("PLEAMAR_INCLUDE_UNITS", "1");
    c
}

fn film(plm: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    film_with(plm, script, seconds, &[])
}

fn film_with(plm: &str, script: &str, seconds: &str, env: &[(&str, &str)]) -> (String, Vec<image::RgbaImage>) {
    let dir = home(plm);
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let mut c = command(&dir.join("home"));
    c.envs(env.iter().copied());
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
    let dir = home(plm);
    let done = command(&dir.join("home")).arg("--check").arg(tests().join(plm)).output().expect("pleamar --check runs");
    let _ = std::fs::remove_dir_all(&dir);
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

fn lines<'a>(said: &'a str, has: &str) -> Vec<&'a str> {
    said.lines().filter(|l| l.contains(has)).collect()
}

fn same_frames(on: &[image::RgbaImage], off: &[image::RgbaImage]) {
    assert_eq!(on.len(), off.len());
    // From the third frame on (a logic's first writes race the first frame).
    let differ: Vec<usize> = (3..on.len()).filter(|&k| on[k] != off[k]).collect();
    let at = differ.first().map(|&k| {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in on[k].enumerate_pixels() {
            if *p != *off[k].get_pixel(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        format!("frame {k} differs inside x {x0}..{x1}, y {y0}..{y1}")
    });
    if let (Some(&k), Some(dir)) = (differ.first(), std::env::var_os("UNITS_DUMP")) {
        for j in [k, k + 8, k + 19] {
            on[j.min(on.len() - 1)].save(Path::new(&dir).join(format!("on{j}.png"))).unwrap();
            off[j.min(on.len() - 1)].save(Path::new(&dir).join(format!("off{j}.png"))).unwrap();
        }
    }
    assert!(differ.is_empty(), "frames that differ as units vs inline: {differ:?} (of {}): {at:?}", on.len());
}

fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

/// Both includes are units, and nothing is said of one left inline.
#[test]
fn the_includes_become_units() {
    let (ok, said) = check("units_include.plm");
    assert!(ok && said.contains(": ok ·"), "{said}");
    assert!(!said.contains("note · include"), "an include was left inline: {said}");
}

/// Includes inside a `group` of the scene are units too (drawn where the group puts them; the film of
/// `units_include.plm` covers the drawing, this one that the group's includes are made).
#[test]
fn the_includes_of_a_group_become_units() {
    let (ok, said) = check("units_include_group.plm");
    assert!(ok && said.contains(": ok ·"), "{said}");
    assert!(!said.contains("note · include"), "an include was left inline: {said}");
    assert!(said.contains("lazy   · 2 prototype"), "two units: {said}");
}

/// The switch: off, the same scene is read with its includes inline.
#[test]
fn the_switch_turns_it_off() {
    let dir = home("off");
    let done = command(&dir.join("home")).env("PLEAMAR_INCLUDE_UNITS", "0").arg("--check").arg(tests().join("units_include.plm")).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success() && said.contains(": ok ·"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn units_are_drawn_as_inline() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    
    let script = "40,20@400 click@600 40,160@1000 click@1100 out@1500";
    let (said, on) = film("units_include.plm", script, "2");
    let (said_off, off) = film_with("units_include.plm", script, "2", &[("PLEAMAR_INCLUDE_UNITS", "0")]);
    let attached = lines(&said, "lazy   · attach");
    assert_eq!(attached.len(), 2, "two units attached: {said}");
    assert!(attached.iter().any(|l| l.contains("inc·0")) && attached.iter().any(|l| l.contains("inc·1")), "{attached:?}");
    assert!(!said_off.contains("lazy   · attach"), "inline made something at run time: {said_off}");
    assert!(changed(&on, 6, 10, 10..230, 10..34), "the hover changed nothing");
    assert!(changed(&on, 10, 16, 10..320, 10..34), "the press changed nothing");
    assert!(changed(&on, 18, 24, 10..130, 150..170), "the footer's hover changed nothing");
    assert!(changed(&on, 22, 30, 10..320, 180..200), "the footer's press did not reach the host's fact");
    same_frames(&on, &off);
}
