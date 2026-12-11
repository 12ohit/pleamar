//! `mount` (track D of `docs/design-units.md`, section 3): a unit compiled alone and mounted where
//! the statement is written, filmed against the same piece unfolded inline (`import` + its component).
//! - `units_mount.plm` vs `units_mount_inline.plm`: a hover and a press inside the piece (its rule, its
//!   interface fact read by the host), the event it emits heard by the host (`on Pc.tell`) and by the
//!   logic (which changes its interface text), the wheel over its inner list: every frame the same.
//! - `units_mount_rows.plm` vs `units_mount_rows_inline.plm`: mounted in each row of a `for`, while
//!   its record says, shown and hidden per row: every frame the same, one instance per row.
//! - `units_mount_two.plm`: two instances (`as a`, `as b`): a hover and a press over one change
//!   nothing of the other.
//! - Errors: a parameter the unit does not have; a unit that does not compile alone (said in the
//!   unit, then where it is mounted).
//!
//! Films: `cargo test --release --test units_mount -- --ignored --test-threads=1`.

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
        .env("PLEAMAR_LAZY_CHECK", "1");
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

/// Whether frames `a` and `b` differ inside the box `x0..x1` × `y0..y1`.
fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

fn same_frames(on: &[image::RgbaImage], off: &[image::RgbaImage]) {
    assert_eq!(on.len(), off.len());
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ mounted vs inline: {differ:?} (of {})", on.len());
}

#[test]
fn mounted_files_check() {
    for f in ["units_mount.plm", "units_mount_rows.plm", "units_mount_two.plm", "units_mount_piece.plm"] {
        let (ok, said) = check(f);
        assert!(ok && said.contains(": ok ·"), "{f}: {said}");
    }
}

#[test]
fn a_parameter_the_unit_does_not_have() {
    let (ok, said) = check("units_mount_unknown_param.plm");
    assert!(!ok, "{said}");
    assert!(said.contains("'Piece' has no parameter 'widht': it has width. Did you mean 'width'?"), "{said}");
    assert!(said.contains("units_mount_unknown_param.plm:7:"), "not said at the mount: {said}");
}

#[test]
fn a_unit_that_does_not_compile_is_said_in_it_then_where_mounted() {
    let (ok, said) = check("units_mount_unit_error.plm");
    assert!(!ok, "{said}");
    let unit = said.find("reads-unknown.plm:5:").unwrap_or_else(|| panic!("not said in the unit: {said}"));
    let host = said.find("mounted at ").unwrap_or_else(|| panic!("not said where mounted: {said}"));
    assert!(unit < host, "{said}");
    assert!(said[host..].contains("units_mount_unit_error.plm:8:"), "{said}");
    assert!(said.contains("'panel.width' is not something this unit can see"), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn mounted_is_drawn_as_inline() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The piece's bar is at y 30..54, its list at y 60..120.
    let script = "60,40@400 click@600 150,95@900 wheel-@1000 wheel-@1100 out@1400";
    let (said, on) = film("units_mount.plm", script, "2");
    let (said_inline, off) = film("units_mount_inline.plm", script, "2");
    let attached = lines(&said, "lazy   · attach");
    assert!(attached.len() == 1 && attached[0].contains("instance Pc"), "not attached as the instance Pc: {said}");
    assert!(!said_inline.contains("lazy   ·"), "inline made something at run time: {said_inline}");
    assert!(changed(&on, 6, 10, 10..310, 30..54), "the hover changed nothing");
    assert!(changed(&on, 10, 15, 10..310, 10..54), "the press changed nothing (heard, count, title)");
    assert!(changed(&on, 18, 25, 10..310, 60..130), "the wheel over its list moved nothing");
    assert!(changed(&on, 10, 15, 10..310, 136..150), "the host did not read its count");
    same_frames(&on, &off);
}

/// A mount in a page (`include … while`) closed: not attached until the page opens, let go after it
/// closes; with the pages only put to sleep (`PLEAMAR_LET_GO=rows`, ola's own) and with the closed ones
/// left out of the reading.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_mount_in_a_closed_page_waits_for_it() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    for go in ["rows", "all"] {
        let env = [("PLEAMAR_LET_GO", go)];
        let (shut, a) = film_with("units_mount_page.plm", "out@100", "1", &env);
        assert!(lines(&shut, "lazy   · attach").is_empty(), "attached with the page closed (let go {go}): {shut}");
        assert!(lines(&shut, "lazy   · consistent").is_empty() || lines(&shut, "lazy   · consistent").iter().all(|l| l.contains(": 0 attached")), "{shut}");
        // Opened at 0.3 s, closed at 2.3 s.
        let (said, b) = film_with("units_mount_page.plm", "emit:step@300 emit:step@2300", "4", &env);
        let attached = lines(&said, "lazy   · attach");
        let detached = lines(&said, "lazy   · detach");
        assert_eq!(attached.len(), 1, "attached (let go {go}): {attached:?}\n{said}");
        assert!(attached[0].contains("instance Pc"), "not the instance Pc: {attached:?}");
        assert_eq!(detached.len(), 1, "let go (let go {go}): {detached:?}\n{said}");
        let checks = lines(&said, "lazy   · consistent");
        assert!(checks.last().is_some_and(|l| l.contains(": 0 attached")), "something is still attached: {checks:?}");
        assert!(a.first() != b.get(10), "the page showed nothing");
    }
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn mounted_in_rows_while_its_record_says() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "emit:step@300 emit:step@900 emit:step@1500 emit:step@2100";
    let (said, on) = film("units_mount_rows.plm", script, "3");
    let (_, off) = film("units_mount_rows_inline.plm", script, "3");
    let attached = lines(&said, "lazy   · attach");
    let detached = lines(&said, "lazy   · detach");
    // Steps show 2, then 1 more, then 1 more, then none: 4 made, all let go by the end.
    assert_eq!(attached.len(), 4, "attached: {attached:?}\n{said}");
    assert!(attached.iter().all(|l| l.contains("instance Pc in row")), "not instances in rows: {attached:?}");
    assert_eq!(detached.len(), 4, "let go: {detached:?}");
    let checks = lines(&said, "lazy   · consistent");
    assert!(checks.last().is_some_and(|l| l.contains(": 0 attached")), "something is still attached: {checks:?}");
    assert!(on.first() != on.get(10), "nothing was shown");
    same_frames(&on, &off);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn two_instances_are_apart() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // a's bar is at y 10..34, b's at y 116..140.
    let script = "60,20@400 click@700 out@1000";
    let (said, f) = film("units_mount_two.plm", script, "1.5");
    let attached = lines(&said, "lazy   · attach");
    assert!(attached.len() == 2 && attached.iter().any(|l| l.contains("instance a")) && attached.iter().any(|l| l.contains("instance b")), "{said}");
    assert!(changed(&f, 6, 10, 10..310, 10..34), "the hover over a changed nothing in a");
    assert!(changed(&f, 6, 18, 10..310, 10..34), "the press on a changed nothing in a");
    // (From the frame its list is filled by the logic.)
    for k in 4..f.len() {
        assert!(!changed(&f, 4, k, 0..320, 112..240), "frame {k}: b changed with what was done to a");
    }
}

/// Track G: a unit reading what its host shares (`card`, `ink`, `bw`, `bh`, `dark`), mounted twice,
/// drawn as the same piece inline, while the host's theme value animates (`go`: a spring to 1).
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn shared_names_are_drawn_as_inline() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "emit:go@400";
    let (said, on) = film("units_shared.plm", script, "2");
    let (said_inline, off) = film("units_shared_inline.plm", script, "2");
    let attached = lines(&said, "lazy   · attach");
    assert_eq!(attached.len(), 2, "{said}");
    assert!(!said_inline.contains("lazy   ·"), "inline made something at run time: {said_inline}");
    // Its colour and width move with the host's spring: before, during and after differ.
    assert!(!changed(&on, 2, 7, 0..320, 0..140), "something moved before `go`");
    assert!(changed(&on, 7, 12, 10..290, 10..130), "nothing moved after `go`");
    assert!(changed(&on, 12, 39, 10..290, 10..130), "it did not keep moving");
    same_frames(&on, &off);
}

/// Track G: one `as T` in three rows of a `for` is one interface: the host reads `T.count` above
/// the mount and writes it once, and every row shows it, as the piece inline does.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn one_name_is_one_interface() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "emit:go@500";
    let (said, on) = film("units_mount_one_iface.plm", script, "1.5");
    let (_, off) = film("units_mount_one_iface_inline.plm", script, "1.5");
    let attached = lines(&said, "lazy   · attach");
    assert_eq!(attached.len(), 3, "{said}");
    assert!(attached.iter().all(|l| l.contains("instance T in row")), "{attached:?}");
    let last = on.len() - 1;
    assert!(changed(&on, 5, last, 10..310, 4..18), "the host did not read T.count");
    for row in 0..3u32 {
        let y = 24 + row * 24;
        assert!(changed(&on, 5, last, 10..310, y..y + 20), "row {row} did not see T.count");
    }
    same_frames(&on, &off);
}
