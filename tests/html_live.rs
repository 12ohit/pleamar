//! Live documents (`image NAME = html from TEXT live`, src/html_js): scripts that run in an html image. The
//! `--check-html` ones need no window and no card; the filmed ones (`--film`, a click simulated with `--mouse`)
//! say so and pass without a graphics card: `cargo test --features html-js --test html_live -- --ignored`.
#![cfg(feature = "html-js")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn sandbox_home(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-live-{}-{}", std::process::id(), name));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    dir
}

fn pleamar(dir: &Path, extra_env: &[(&str, &str)]) -> Command {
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
        .env("PLEAMAR_NO_SKILL_REFRESH", "1");
    for (k, v) in extra_env {
        c.env(k, v);
    }
    c
}

/// `--check-html` on a page written to a folder of its own; with the folder, what it printed.
fn check_page(name: &str, html: &str, env: &[(&str, &str)], extra_files: &[(&str, &str)]) -> (Output, String, PathBuf) {
    let dir = sandbox_home(name);
    let site = dir.join("site");
    std::fs::create_dir_all(&site).unwrap();
    for (f, text) in extra_files {
        std::fs::write(dir.join(f), text).unwrap();
    }
    let file = site.join("page.html");
    std::fs::write(&file, html).unwrap();
    let done = pleamar(&dir, env).arg("--check-html").arg(&file).args(["--seconds", "1"]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    (done, said, dir)
}

#[test]
fn a_page_that_runs_checks_clean_and_says_what_it_emitted() {
    let (done, said, dir) = check_page("clean", "<body><p id='p'>hi</p><script>document.getElementById('p').textContent = 'there'; pleamar.emit('up', 7);</script></body>", &[], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "a clean page failed its check: {said}");
    assert!(said.contains("emitted") && said.contains("up"), "what it emitted is listed: {said}");
}

#[test]
fn a_script_error_is_reported_with_its_line() {
    let (done, said, dir) = check_page("error", "<body>\n<p>x</p>\n<script>\nlet a = 1;\nundefinedFunction();\n</script></body>", &[], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!done.status.success(), "an error is a failed check: {said}");
    let line = said.lines().find(|l| l.contains("error") && l.contains("undefinedFunction")).unwrap_or_else(|| panic!("the error is said: {said}"));
    assert!(line.chars().any(|c| c.is_ascii_digit()), "it says where: {line}");
}

#[test]
fn a_script_that_never_ends_is_cut_and_the_check_ends() {
    let (done, said, dir) = check_page("loop", "<body><script>while (true) {}</script></body>", &[("PLEAMAR_HTML_PATIENCE", "150")], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!done.status.success(), "a page that never ends fails its check: {said}");
    assert!(said.contains("interrupt") || said.contains("cut") || said.contains("stopped"), "the cut is said: {said}");
}

/// `--check-html` for `seconds` seconds on a page, with a patience that cuts a loop quickly.
fn check_page_for(name: &str, html: &str, seconds: &str) -> (Output, String) {
    let dir = sandbox_home(name);
    let site = dir.join("site");
    std::fs::create_dir_all(&site).unwrap();
    let file = site.join("page.html");
    std::fs::write(&file, html).unwrap();
    let done = pleamar(&dir, &[("PLEAMAR_HTML_PATIENCE", "80")]).arg("--check-html").arg(&file).args(["--seconds", seconds]).output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    (done, said)
}

#[test]
fn a_cut_interval_comes_back_and_three_cuts_in_a_row_stop_the_view() {
    // The interval is slower than the retry after a cut (50 ms): looking at the timers where none is due must not
    // count as a good task, or the page would be cut for ever. A timer of the page that is not at fault still runs.
    let (_, said) = check_page_for("cut-interval", "<body><p id='p'>a</p><script>setInterval(function () { while (true) {} }, 300); setTimeout(function () { pleamar.emit('fine', 1); }, 350);</script></body>", "3");
    assert!(said.contains("stopped after 3 cuts in a row"), "the view is stopped: {said}");
    assert!(said.contains("fine"), "the other timer ran: {said}");
}

#[test]
fn a_cut_one_shot_and_the_timers_due_with_it_are_not_lost() {
    let (_, said) = check_page_for(
        "cut-oneshot",
        "<body><p id='p'>a</p><script>var first = true; setTimeout(function () { if (first) { first = false; while (true) {} } pleamar.emit('back', 1); }, 100); setTimeout(function () { pleamar.emit('second', 1); }, 100);</script></body>",
        "2",
    );
    assert!(said.contains("back") && said.contains("second"), "the cut one-shot came back and the one due with it ran: {said}");
    assert!(!said.contains("stopped"), "one cut does not stop the view: {said}");
}

#[test]
fn a_file_outside_the_documents_folder_is_refused() {
    let (done, said, dir) = check_page(
        "escape",
        "<body><p>x</p><img src='file:///etc/hostname' width='4' height='4'><img src='../secret.png' width='4' height='4'><img src='http://example.invalid/t.gif' width='1' height='1'></body>",
        &[],
        &[("secret.png", "not an image")],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!done.status.success(), "refused resources fail the check: {said}");
    assert!(said.matches("refused").count() >= 3, "the three were refused and listed: {said}");
}

#[test]
fn a_file_inside_the_folder_is_read() {
    let (done, said, dir) = check_page("inside", "<body><p>x</p><img src='dot.svg' width='4' height='4'></body>", &[], &[]);
    // The page above has no `dot.svg` next to it: written now and checked again.
    std::fs::write(dir.join("site").join("dot.svg"), "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='red'/></svg>").unwrap();
    let again = pleamar(&dir, &[]).arg("--check-html").arg(dir.join("site/page.html")).args(["--seconds", "1"]).output().unwrap();
    let said_again = format!("{}{}", String::from_utf8_lossy(&again.stdout), String::from_utf8_lossy(&again.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = (done, said);
    assert!(again.status.success() && !said_again.contains("refused"), "a file beside the page is its own: {said_again}");
}

/// Films `scene` with a mouse script and returns what `--record names` printed, a row of values per frame, with the log.
fn film(scene: &str, mouse: &str, seconds: &str, names: &str, env: &[(&str, &str)]) -> (Vec<Vec<String>>, Vec<PathBuf>, String) {
    let dir = sandbox_home(Path::new(scene).file_stem().unwrap().to_str().unwrap());
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join(scene);
    let mut c = pleamar(&dir, env);
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--mouse", mouse, "--seconds", seconds, "--record", names]);
    let done = c.output().expect("pleamar runs");
    let log = String::from_utf8_lossy(&done.stderr).into_owned();
    assert!(done.status.success(), "the film failed: {log}");
    let said = String::from_utf8_lossy(&done.stdout).into_owned();
    let rows = said.lines().map(|l| l.split('\t').map(str::to_owned).collect::<Vec<_>>()).filter(|r| r.len() > 1 && r[0].trim().parse::<f64>().is_ok()).collect();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    (rows, names, log)
}

fn clean(scene: &str) {
    let _ = std::fs::remove_dir_all(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-live-{}-{}", std::process::id(), Path::new(scene).file_stem().unwrap().to_str().unwrap())));
}

#[test]
fn the_live_scenes_check() {
    let dir = sandbox_home("scenes");
    for scene in ["tests/html-live-counter.plm", "tests/html-live-loop.plm", "tests/html-live-post.plm", "tests/html-live-tick.plm", "tests/html-live-input.plm", "tests/html-live-style.plm", "tests/html-live-sleep.plm", "tests/html-live-peek.plm", "tests/html-live-cap.plm"] {
        let done = pleamar(&dir, &[]).arg("--check").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(scene)).output().unwrap();
        assert!(done.status.success(), "{scene} did not check: {}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_live_counter_counts_a_simulated_click() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The button is at (10, 10) of the scene, 200 × 50: two clicks on it, one beside it.
    let scene = "tests/html-live-counter.plm";
    let (rows, frames, log) = film(scene, "60,30@1500 click@1600 60,35@2000 click@2100 270,140@2500 click@2600", "3.5", "clicks", &[]);
    clean(scene);
    let last = rows.last().expect("--record printed its rows");
    assert_eq!(last[1].trim().parse::<f32>().unwrap(), 2.0, "two presses on the button were counted, the third was beside it: {last:?}\n{log}");
    assert!(frames.len() > 10, "the film has frames");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_page_changed_by_its_timer_changes_the_scene() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Nobody touches it: only its own `setInterval` changes the page, every 200 ms. A view painted again in its
    // place once went to the card and was never shown (the scene kept the frame before).
    let scene = "tests/html-live-tick.plm";
    let (_, frames, log) = film(scene, "0,0@100", "2", "seen", &[]);
    assert!(frames.len() >= 100, "the film has frames: {}", frames.len());
    let read = |i: usize| std::fs::read(&frames[i]).unwrap();
    let pictures: std::collections::HashSet<Vec<u8>> = (30..frames.len()).step_by(6).map(read).collect();
    clean(scene);
    assert!(pictures.len() >= 4, "the page's timer changed what the scene shows ({} different pictures)\n{log}", pictures.len());
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_page_that_never_ends_is_stopped_and_the_scene_goes_on() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let scene = "tests/html-live-loop.plm";
    let started = std::time::Instant::now();
    let (_, frames, log) = film(scene, "0,0@100", "3", "seen", &[("PLEAMAR_HTML_PATIENCE", "100")]);
    clean(scene);
    assert!(started.elapsed().as_secs() < 60, "the scene did not freeze behind the page");
    assert!(frames.len() >= 60, "the scene kept making frames: {}", frames.len());
    assert!(log.contains("stopped") || log.contains("parada"), "the reason is in the log: {log}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_page_and_the_logic_talk_both_ways() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let scene = "tests/html-live-post.plm";
    let (rows, _, log) = film(scene, "0,0@100", "2", "heard_it", &[]);
    clean(scene);
    let last = rows.last().expect("--record printed its rows");
    assert_eq!(last[1].trim().parse::<f32>().unwrap(), 14.0, "ping 7 went to the logic, pong 14 came back to the page, and it told the scene: {last:?}\n{log}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn typing_in_a_field_of_the_page_reaches_its_value() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The field is at (10, 10), 200 × 30; the text area under it at (10, 50), 200 × 60. A press on the field gives it the
    // keyboard: «hello», then a Backspace (`hell`), then a press on the text area and «ab».
    let scene = "tests/html-live-input.plm";
    let (rows, _, log) = film(scene, "60,25@500 click@600 type:hello@1000 key:BackSpace@2500 60,80@3000 click@3100 type:ab@3500", "5", "length,total,area_length", &[]);
    clean(scene);
    let last = rows.last().expect("--record printed its rows");
    let (length, total, area) = (last[1].trim().parse::<f32>().unwrap(), last[2].trim().parse::<f32>().unwrap(), last[3].trim().parse::<f32>().unwrap());
    // «hell» is 104 + 101 + 108 + 108 = 421.
    assert_eq!((length, total, area), (4.0, 421.0, 2.0), "the field says what was typed in it (hello, then Backspace), the text area what was typed in it (ab): {last:?}\n{log}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_view_scrolled_far_away_sleeps_deeply_and_wakes_with_its_state_and_what_was_said() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The page counts how many times it was made (in `pleamar.state`). It is scrolled out of sight at 1 s, and well
    // away from it at 4 s (the end of the scroll), when the logic says three things to it; sleep times are short (0.3 s,
    // deep at 0.8 s), so the view is in deep sleep by then. Scrolled back at 6 s: made again, its state back (2), the three things in order.
    let scene = "tests/html-live-sleep.plm";
    let mouse = "150,100@300 wheel-@1000 wheel-@1150 wheel-@1300 wheel-@1450 wheel-@4000 wheel-@4150 wheel-@4300 wheel-@4450 wheel+@6000 wheel+@6150 wheel+@6300 wheel+@6450 wheel+@6600 wheel+@6750 wheel+@6900 wheel+@7050";
    let (rows, frames, log) = film(scene, mouse, "9", "boots_n,got_n,got_sum", &[("PLEAMAR_LIVE_SLEEP", "0.3"), ("PLEAMAR_LIVE_DEEP", "0.8"), ("PLEAMAR_LIVE_LOG", "1")]);
    let last = rows.last().expect("--record printed its rows");
    let v = |i: usize| last[i].trim().parse::<f32>().unwrap();
    assert_eq!((v(1), v(2), v(3)), (2.0, 3.0, 123.0), "made twice (its state came back), three messages heard in order: {last:?}\n{log}");
    assert!(log.contains("c: deep sleep") && log.contains("c: awake (deep sleep)"), "it went to deep sleep and woke from it: {log}");
    // It was not left blank: the last frame shows its blue page where the scene scrolled back to it (the scroll ends a little short of the top).
    let png = image::open(frames.last().unwrap()).unwrap().to_rgb8();
    let px = png.get_pixel(150, 50);
    assert!(px[2] > px[0] + 40, "the page is drawn at the top of the scene (blue over red): {px:?}");
    clean(scene);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn only_a_view_really_in_sight_is_woken_and_its_picture_is_there_at_once() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The view sleeps far to one side (0.3 s, deep at 0.8 s). At 2 s it is shown for 66 ms and hidden again: nothing
    // is woken. At 3 s it is shown to stay: the same frame has its picture, and it is woken a moment later.
    let scene = "tests/html-live-peek.plm";
    let mouse = "150,150@300 click@2000 click@2066 click@3000";
    let (rows, frames, log) = film(scene, mouse, "4.5", "boots_n,peek", &[("PLEAMAR_LIVE_SLEEP", "0.3"), ("PLEAMAR_LIVE_DEEP", "0.8"), ("PLEAMAR_LIVE_LOG", "1")]);
    let value = |row: &[String], i: usize| row[i].trim().parse::<f32>().unwrap();
    assert!(log.contains("c: deep sleep"), "it was in deep sleep when it was shown: {log}");
    assert_eq!(log.matches("c: awake").count(), 1, "woken once, by the showing that stayed: {log}");
    assert_eq!(value(rows.last().unwrap(), 1), 2.0, "made twice in all, its state back: {log}");
    // Every frame in which the scene has it in its place shows it (blue over red), from the first one.
    assert_eq!(rows.len(), frames.len(), "a row per frame");
    let shown: Vec<usize> = (0..rows.len()).filter(|&i| value(&rows[i], 2) == 1.0 && i > 120).collect();
    assert!(!shown.is_empty(), "it was shown: {rows:?}");
    for &i in &shown {
        let px = image::open(&frames[i]).unwrap().to_rgb8().get_pixel(150, 50).0;
        assert!(px[2] > px[0] + 40, "frame {i} (first shown: {}) has no picture of it: {px:?}\n{log}", shown[0]);
    }
    clean(scene);
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn waking_keeps_to_the_cap_of_awake_views() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Three views, one seen at a time, room for two awake, and none put to sleep by time: scrolled down to the third
    // and back to the first, only the cap sends any to sleep, and it holds at every step.
    let scene = "tests/html-live-cap.plm";
    let mouse = "150,100@300 wheel-@1000 wheel-@1150 wheel-@2000 wheel-@2150 wheel+@3500 wheel+@3650 wheel+@4500 wheel+@4650";
    let (_, frames, log) = film(scene, mouse, "6", "list.scroll", &[("PLEAMAR_LIVE_VIEWS", "2"), ("PLEAMAR_LIVE_SLEEP", "60"), ("PLEAMAR_LIVE_LOG", "1")]);
    let mut awake = std::collections::BTreeSet::new();
    let mut woken = 0;
    for line in log.lines().filter_map(|l| l.strip_prefix("html   · ")) {
        let Some((name, what)) = line.split_once(": ") else { continue };
        if what == "made" || what.starts_with("awake") {
            awake.insert(name.to_owned());
            woken += what.starts_with("awake") as usize;
        } else if what.starts_with("light sleep") || what.starts_with("deep sleep") {
            awake.remove(name);
        }
        assert!(awake.len() <= 2, "{} views awake after `{line}`: {log}", awake.len());
    }
    assert!(woken >= 2, "views were woken on the way down and back: {log}");
    let px = image::open(frames.last().unwrap()).unwrap().to_rgb8().get_pixel(100, 50).0;
    assert!(px[2] > px[0] + 40, "the first view is drawn at the end: {px:?}\n{log}");
    clean(scene);
}
