//! Units mounted at run time (track B of `docs/design-units.md`): instances of a unit's proto at
//! sites that are not rows' branches (`crate::units::add_instance`), attached and let go through
//! the same run time as a row's branch. The unit is the first kind of branch of `branch_stamp.plm`'s
//! rows, compiled alone (`units_runtime_ba.plm`) and mounted per row (`mount … while m.kind == 1 as ua`),
//! each instance with its own id maps and `when`, beside the second kind still stamped as a row's
//! branch; many instances share one proto. Filmed so, and against the same scene written whole with
//! every branch made in every row (`PLEAMAR_BRANCHES=off`): every frame the same.
//! - `units_runtime_stamp.plm` vs `branch_stamp.plm`, with `branch_stamp.rs`'s script: an instance
//!   attached, a press and a hover inside one (its rule, its event heard by its row), the wheel over a
//!   list inside a row's branch, one let go and its block used again.
//! - `units_runtime.plm` vs `units_runtime_inline.plm`: three instances of one unit attached in the
//!   same frame, then shown and hidden in several orders (with a row's branch) until none is: after
//!   each change the stamped tail adds up (`PLEAMAR_LAZY_CHECK`), and at the end nothing is attached.
//!
//! Run with: `cargo test --release --test units_runtime -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(plm: &str, branches: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-runtime-{}-{plm}-{branches}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(plm);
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
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_BRANCH_MIN", "20")
        .env("PLEAMAR_BRANCHES", branches)
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")
        .env("PLEAMAR_LAZY_CHECK", "1");
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({plm}, {branches}):\nstdout: {out}\nstderr: {err}");
    (out, imgs)
}

fn lines<'a>(said: &'a str, has: &str) -> Vec<&'a str> {
    said.lines().filter(|l| l.contains(has)).collect()
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn instances_are_drawn_as_always_made() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "emit:flip@500 70,90@800 click@900 150,380@1100 wheel-@1150 wheel-@1200 out@1300 emit:close@1600 emit:more@2600 emit:again@3200";
    let (said, on) = film("units_runtime_stamp.plm", "on", script, "4");
    let (said_off, off) = film("branch_stamp.plm", "off", script, "4");
    let attached = lines(&said, "lazy   · attach");
    assert!(attached.iter().filter(|l| l.contains("instance ua in row")).count() >= 2, "not attached as instances: {attached:?}");
    assert!(said.contains("lazy   · detach"), "the hidden instance was not let go: {said}");
    assert!(said.contains("reused)"), "the block let go was not used again: {said}");
    assert!(!said.contains("row branch(es)") && !said.contains("reload"), "the scene was read again: {said}");
    assert!(!said_off.contains("lazy   ·"), "PLEAMAR_BRANCHES=off stamped: {said_off}");
    assert_eq!(on.len(), off.len());
    let changed = |a: usize, b: usize, ys: std::ops::Range<u32>| ys.into_iter().any(|y| (10..300).any(|x| on[a].get_pixel(x, y) != on[b].get_pixel(x, y)));
    assert!(changed(15, 22, 50..70), "the press in row 2's instance changed nothing");
    assert!(changed(21, 27, 330..420), "the wheel over row 5's inner list moved nothing");
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ mounted as units vs always made: {differ:?} (of {})", on.len());
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn instances_come_and_go_in_any_order() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "emit:step@300 emit:step@900 emit:step@1700 emit:step@2300 emit:step@2900 emit:step@3500";
    let (said, on) = film("units_runtime.plm", "on", script, "4.5");
    let (_, off) = film("units_runtime_inline.plm", "off", script, "4.5");
    // (What each hides comes and goes on its own, §14.9.)
    let whole = |has: &str| lines(&said, has).into_iter().filter(|l| !l.contains("(part of")).collect::<Vec<_>>();
    let attached = whole("lazy   · attach");
    let detached = whole("lazy   · detach");
    // Steps 1, 3 and 4 show 3 + 3 + 1 (one of them the row's branch of the second kind); every one
    // is let go by the end.
    assert_eq!(attached.iter().filter(|l| l.contains("instance ua in row")).count(), 6, "attached as instances: {attached:?}");
    assert_eq!(attached.len(), 7, "attached: {attached:?}");
    assert_eq!(detached.len(), 7, "let go: {detached:?}");
    assert!(attached.iter().filter(|l| l.contains("reused")).count() >= 2, "blocks let go were not used again: {attached:?}");
    let checks = lines(&said, "lazy   · consistent");
    assert!(!checks.is_empty(), "never checked: {said}");
    assert!(checks.last().unwrap().contains(": 0 attached"), "something is still attached at the end: {checks:?}");
    assert_eq!(on.len(), off.len());
    assert!(on.first() != on.get(10), "nothing was shown");
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ mounted as units vs always made: {differ:?} (of {})", on.len());
}
