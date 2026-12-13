//! What a row holds, and what it carries while it is far (`PLEAMAR_LAZY_ROWS=1`, §14 of
//! `docs/design-deferred-include.md`, B). Filmed with the switch on and off, the frames must be
//! the same:
//! - `tests/row_holds.plm`: a selection, the field being written in (also while its row is far),
//!   a step a press opened, a tab of the row's own and a spin's rest — a row away from the view
//!   is let go and comes back with what it had;
//! - `tests/row_holds_pieces.plm`: a piece from the record, put by a value mount. A far piece is
//!   let go whole (nothing drawn, nothing moving), its facts and texts stay and what its rules
//!   and springs had comes back; its events reach its record after records are added above and
//!   after the row went and came back, and a record's piece may change while its row is far.
//!
//! Run with: `cargo test --release --test row_holds -- --ignored --test-threads=1` (the films and
//! the headless window each want the card).

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(name: &str, script: &str, seconds: &str, on: bool) -> (String, Vec<image::RgbaImage>) {
    film_env(name, script, seconds, on, &[])
}

fn film_env(name: &str, script: &str, seconds: &str, on: bool, envs: &[(&str, &str)]) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-film-{}-{on}", std::process::id()));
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
        .env("PLEAMAR_LAZY_ROWS_SECS", "0.3")
        .env("PLEAMAR_LAZY_ROWS_LOG", "1");
    for (k, v) in envs {
        c.env(k, v);
    }
    if !on { c.env("PLEAMAR_ROWS", "all"); }
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    if std::env::var_os("ROW_HOLDS_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(done.status.success(), "the film failed (on={on}):\nstdout: {out}\nstderr: {err}");
    (format!("{out}{err}"), imgs)
}

/// The frames that differ, but for the first one (with every row made, the list is not at its end in it
/// yet) and those within these milliseconds: a record that comes into a list stuck to its end has its
/// height from the start, so the list sets out for its new end by itself (with every row made, some
/// heights come in a frame later, and take it there at once). It comes to rest at the same place but
/// for two thousandths of a pixel, so after a travel a colour may be one level of 255 away.
fn differs_but(on: &[image::RgbaImage], off: &[image::RgbaImage], travels: &[(usize, usize)]) -> Vec<usize> {
    assert_eq!(on.len(), off.len(), "the films have the same number of frames");
    let ms = |k: usize| k * 1000 / FPS as usize;
    let far = |k: usize| on[k].as_raw().iter().zip(off[k].as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    let slack = |k: usize| u8::from(travels.iter().any(|t| ms(k) >= t.1));
    (1..on.len())
        .filter(|&k| on[k] != off[k] && !travels.iter().any(|t| (t.0..t.1).contains(&ms(k))) && far(k) > slack(k))
        .collect()
}

/// Count of a word in the film's log.
fn count(log: &str, word: &str) -> usize {
    log.lines().filter(|l| l.contains(word)).count()
}

/// The values a fact was given, in order (`logic · Fact("name", v)`).
fn facts(log: &str, name: &str) -> Vec<f32> {
    let needle = format!("Fact(\"{name}\", ");
    log.lines()
        .filter_map(|l| l.split_once(&needle).map(|(_, rest)| rest.split(')').next().unwrap_or("")))
        .filter_map(|v| v.trim().parse::<f32>().ok())
        .collect()
}

/// A step opened, a tab of the row's own, a selection and the field being written in — and the
/// field typed into while its row is far: the row keeps being written in, and what a rule opened
/// is the same when the row comes back.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn rows_keep_what_a_hand_is_using() {
    if !has_card() { return; }
    let mut script = String::from("60,449@200 click@260 145,266@500 click@560 60,468@800 click@860 type:hey@920 30,325@1200 down@1260 250,345@1400 up@1500 emit:add_top@1700");
    for k in 0..25 { script += &format!(" wheel+@{}", 2900 + k * 30); }
    // Typed while the field's row is far: only a kept instance still has the field.
    script += " type:far@4000";
    for k in 0..25 { script += &format!(" wheel-@{}", 4100 + k * 30); }
    // Record 78 leaves and another takes a free copy: what the copy had open is what
    // `PLEAMAR_LAZY_ROWS=0` has too (the tab it was given at 560 ms).
    script += " type:back@4900 emit:leave@5300 emit:take@5550";
    let (on_log, on) = film("row_holds", &script, "7", true);
    let (off_log, off) = film("row_holds", &script, "7", false);
    assert!(count(&on_log, "lazy   · attach") > 20, "rows attached as they came near: {on_log}");
    assert!(count(&on_log, "lazy   · detach") > 10, "rows let go when far: {on_log}");
    assert!(!on_log.contains("reload ·"), "no scene read again: {on_log}");
    assert!(!off_log.contains("lazy   ·"), "switch off attaches nothing: {off_log}");
    // The step of the last row was pressed: its event reached its record.
    let picked = facts(&on_log, "picked");
    assert_eq!(picked, vec![80.0], "{on_log}");
    let differ = differs_but(&on, &off, &[(1700, 2900)]);
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_ROWS=1 vs 0: {differ:?} (of {})", on.len());
}

/// A piece from the record: drawn in its first frame, its events reaching its record after
/// records are added above and after its row went and came back, a record's piece changing while
/// its row is far, and what the piece had (a fact, a logic's text, a spring and a spin's rest)
/// the same when it comes back. A far piece is let go whole: its row detaches and stays detached.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn pieces_come_and_go_with_their_state() {
    if !has_card() { return; }
    let mut script = String::from("200,200@30");
    for k in 0..100 { script += &format!(" wheel+@{}", 100 + k * 25); }
    // The piece of records 1, 2, 3 and 4, each telling the record it is in.
    script += " 164,58@3200 click@3250 74,121@3600 click@3650 164,193@4000 click@4050 59,261@4400 click@4450";
    for k in 0..100 { script += &format!(" wheel-@{}", 4800 + k * 25); }
    // Far: record 5's piece changes, and a record comes in above.
    script += " emit:switch@7600 emit:prepend@7800";
    for k in 0..100 { script += &format!(" wheel+@{}", 9200 + k * 25); }
    // Back at the top: record 2's piece, then record 5's (now the other one).
    script += " 74,189@12000 click@12050 59,385@12400 click@12450";
    // And away, so the first row's piece is far at the end.
    for k in 0..100 { script += &format!(" wheel-@{}", 12800 + k * 25); }
    let (on_log, on) = film("row_holds_pieces", &script, "16", true);
    let (off_log, off) = film("row_holds_pieces", &script, "16", false);
    assert!(!on_log.contains("reload ·"), "no scene read again: {on_log}");
    let picked_on = facts(&on_log, "picked");
    let picked_off = facts(&off_log, "picked");
    assert_eq!(picked_on, vec![1.0, 2.0, 3.0, 4.0, 2.0, 5.0], "{on_log}");
    assert_eq!(picked_off, picked_on, "the same events with every row made: {off_log}");
    // The piece's own: the fact its rule toggled went on and off, the logic's count stayed.
    assert_eq!(facts(&on_log, "three.on"), vec![1.0, 0.0], "{on_log}");
    assert_eq!(facts(&off_log, "four.count"), vec![1.0], "{off_log}");
    assert_eq!(facts(&on_log, "four.count"), vec![1.0], "its logic answered while far: {on_log}");
    // Far at the end: the first row, and so its piece, is let go and not attached again while far.
    let tail = &on_log[on_log.rfind("detach slot 1 (row 1)").expect("the first row was let go")..];
    assert!(!tail.contains("attach slot 1 (row 1"), "far, it is not stamped again: {tail}");
    let last = on_log.lines().filter(|l| l.contains("rows   · frame")).last().expect("frames logged");
    let attached: usize = last.split(" ms, ").nth(1).and_then(|s| s.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(usize::MAX);
    assert!(attached < 40, "only what is near is attached at the end: {last}");
    let differ = differs_but(&on, &off, &[(7800, 9200)]);
    assert!(differ.is_empty(), "frames that differ with PLEAMAR_LAZY_ROWS=1 vs 0: {differ:?} (of {})", on.len());
}

/// While a screen reader listens, the rows of the list are stamped a few a round, nearest first,
/// until every present row is there, and they stay; with it gone, a far row is let go as before.
/// The frames are those of every row made.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_reader_gets_every_row_a_few_at_a_time() {
    if !has_card() { return; }
    let (log, on) = film_env("row_holds", "200,200@50", "3", true, &[("PLEAMAR_READER_TEST", "1")]);
    let (_, off) = film("row_holds", "200,200@50", "3", false);
    let counts: Vec<usize> = log
        .lines()
        .filter(|l| l.contains("rows   · frame"))
        .filter_map(|l| l.split(" ms, ").nth(1).and_then(|s| s.split(' ').next()).and_then(|n| n.parse().ok()))
        .collect();
    assert!(counts.len() > 20, "frames with rows logged: {counts:?}");
    assert_eq!(*counts.last().unwrap(), 80, "every present row is stamped: {counts:?}");
    let worst = counts.windows(2).skip(2).map(|w| w[1].saturating_sub(w[0])).max().unwrap_or(0);
    assert!(worst <= 6, "a few a round, nearest first (max +{worst} in one): {counts:?}");
    let differ = differs_but(&on, &off, &[]);
    assert!(differ.is_empty(), "frames that differ with a reader listening vs every row made: {differ:?} (of {})", on.len());
}

// ── `--say` on a detached row: a headless compositor, a real window, its own sockets ────────────

fn uid() -> Option<u32> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines().find(|l| l.starts_with("Uid:"))?.split_whitespace().nth(1)?.parse().ok()
}

fn wm_binary() -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        if let Some(p) = std::env::split_paths(&paths).map(|d| d.join("pleamar-wm")).find(|p| p.is_file()) {
            return Some(p);
        }
    }
    let p = PathBuf::from(std::env::var_os("HOME")?).join(".local/bin/pleamar-wm");
    p.is_file().then_some(p)
}

/// A headless compositor and a window of `tests/<scene>.plm`, its own home, cache and sockets.
struct Window {
    wm: std::process::Child,
    app: std::process::Child,
    dir: PathBuf,
    run: PathBuf,
    socks: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        for pid in [self.app.id(), self.wm.id()] {
            let _ = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("kill -TERM -- -{pid} 2>/dev/null; sleep 0.2; kill -KILL -- -{pid} 2>/dev/null"))
                .status();
        }
        if std::env::var_os("ROW_HOLDS_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
            let _ = std::fs::remove_dir_all(&self.run);
        }
    }
}

fn open_window(scene: &str, on: bool) -> Option<Window> {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    let wm = wm_binary()?;
    let uid = uid()?;
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("row-holds-say-{}-{}", std::process::id(), if on { 1 } else { 0 }));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).ok()?;
    let run = PathBuf::from(format!("/run/user/{uid}")).join(format!("pleamar-row-holds-{}-{on}", std::process::id()));
    let _ = std::fs::remove_dir_all(&run);
    std::fs::create_dir_all(&run).ok()?;
    // A socket's path is short (the system's limit is 108 bytes): it lives in the runtime folder.
    let socks = run.join("socks");
    std::fs::create_dir_all(&socks).ok()?;
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state"] {
        std::fs::create_dir_all(base.join(d)).ok()?;
    }
    let wm_scene = base.join("wm.plm");
    // The scene `pleamar-wm headless` runs (as the app's rig uses it): a whole surface and windows.
    std::fs::write(&wm_scene, "language 0.12\nscene RowHoldsWm {\n    surface { size: full, full }\n    windows win max 2\n    body { color: #202020;  box { from: 0, 0; size: 400, 300 } }\n}\n").ok()?;
    let keep = ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"];
    let mut w = std::process::Command::new(wm);
    w.arg("headless").arg(&wm_scene).env_clear();
    for k in keep {
        if let Some(v) = std::env::var_os(k) {
            w.env(k, v);
        }
    }
    w.env("HOME", base.join("home"))
        .env("XDG_RUNTIME_DIR", &run)
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}/no-bus", run.display()))
        .env("PLEAMAR_NO_PORTAL", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::fs::File::create(base.join("wm.err")).ok()?)
        .process_group(0);
    let mut wm = w.spawn().ok()?;
    let mut out = std::io::BufReader::new(wm.stdout.take()?);
    let mut display = None;
    let mut line = String::new();
    while out.read_line(&mut line).ok().is_some_and(|n| n > 0) {
        if let Some(rest) = line.split_once("WAYLAND_DISPLAY=") {
            display = Some(rest.1.trim().to_owned());
            break;
        }
        line.clear();
    }
    std::thread::spawn(move || {
        let mut sink = String::new();
        while out.read_line(&mut sink).ok().is_some_and(|n| n > 0) {
            sink.clear();
        }
    });
    let display = display?;
    let mut a = std::process::Command::new(env!("CARGO_BIN_EXE_pleamar"));
    a.arg("--scene").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(format!("{scene}.plm"))).arg("--no-hud").env_clear();
    for k in keep {
        if let Some(v) = std::env::var_os(k) {
            a.env(k, v);
        }
    }
    a.env("HOME", base.join("home"))
        .env("XDG_CONFIG_HOME", base.join("home/.config"))
        .env("XDG_CACHE_HOME", base.join("home/.cache"))
        .env("XDG_DATA_HOME", base.join("home/.local/share"))
        .env("XDG_STATE_HOME", base.join("home/.local/state"))
        .env("XDG_RUNTIME_DIR", &run)
        .env("WAYLAND_DISPLAY", &display)
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}/no-bus", run.display()))
        .env("PLEAMAR_NO_PORTAL", "1")
        .env("PLEAMAR_SOCKETS", &socks)
        .env("PLEAMAR_LAZY_ROWS", if on { "1" } else { "0" })
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_LIVE_VALUES", "1")
        .env("PLEAMAR_SCENES_THREAD", "off")
        .env("PLEAMAR_SCENE_CACHE", "off")
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_READER_TEST", "0")
        .stdout(std::fs::File::create(base.join("app.log")).ok()?)
        .stderr(std::process::Stdio::null())
        .process_group(0);
    if !on {
        a.env("PLEAMAR_ROWS", "all");
    }
    let app = a.spawn().ok()?;
    let w = Window { wm, app, dir: base, run, socks };
    for _ in 0..300 {
        if std::fs::read_dir(&w.socks).ok().is_some_and(|d| d.filter_map(Result::ok).any(|e| e.path().extension().is_some_and(|x| x == "sock"))) {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            return Some(w);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Some(w)
}

fn say(window: &Window, command: &str) -> String {
    let keep = ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"];
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.arg("--say").arg(command).env_clear();
    for k in keep {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    let done = c.env("PLEAMAR_SOCKETS", &window.socks).output().expect("pleamar --say runs");
    format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr))
}

/// The `face` of record 2's piece (`label: "off"`, the third kind) at the top of the list.
fn off_piece_name(describe: &str) -> Option<String> {
    fn walk(n: &serde_json::Value, found: &mut Option<String>) {
        if n["role"] == "button" && n["label"] == "off" {
            let y = n["box"].as_array().and_then(|b| b.get(1)).and_then(|v| v.as_f64()).unwrap_or(999.0);
            if y < 200.0 {
                *found = n["name"].as_str().map(str::to_owned);
            }
        }
        if let Some(cs) = n["children"].as_array() {
            for c in cs {
                walk(c, found);
            }
        }
    }
    let j: serde_json::Value = serde_json::from_str(describe.lines().next()?).ok()?;
    let mut found = None;
    for part in j.as_array()? {
        for n in part["nodes"].as_array()? {
            walk(n, &mut found);
        }
    }
    found
}

/// `--say` reaches a zone of a row that is not attached: it is stamped for the order, the order is
/// carried out as with every row made, and it is let go afterwards. Both a row never stamped (its
/// prototype's names) and a piece's zone (a name its last block had) are checked.
#[test]
#[ignore = "a headless compositor and a graphics card; run with --ignored"]
fn an_order_reaches_a_detached_row() {
    if !has_card() {
        return;
    }
    if wm_binary().is_none() || uid().is_none() {
        eprintln!("no pleamar-wm or no /run/user: not tested");
        return;
    }
    for on in [true, false] {
        let Some(w) = open_window("row_holds", on) else { eprintln!("no window: not tested"); return };
        let pressed = say(&w, "press hit#m10");
        assert!(pressed.contains("pressed hit#m10") && pressed.contains("picked: 0 → 11"), "a far row is stamped and pressed (on={on}): {pressed}");
        let body = say(&w, "get said.10.body");
        assert!(body.contains("Message **11**"), "its words by name (on={on}): {body}");
    }
    for on in [true, false] {
        let Some(w) = open_window("row_holds_pieces", on) else { return };
        say(&w, "wheel chat 100");
        std::thread::sleep(std::time::Duration::from_secs(1));
        say(&w, "wheel chat 100");
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let described = say(&w, "describe json");
        let name = off_piece_name(&described).unwrap_or_else(|| panic!("record 2's piece is described (on={on}): {described}"));
        say(&w, "wheel chat -100");
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let pressed = say(&w, &format!("press {name}"));
        assert!(pressed.contains(&format!("pressed {name}")), "a far piece's zone is stamped and pressed (on={on}): {pressed}");
        assert_eq!(say(&w, "get picked").trim(), "2", "the event reached its record (on={on}): {pressed}");
    }
}
