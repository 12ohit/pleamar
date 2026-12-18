//! The `html` image (`image NAME = html from TEXT`, src/html.rs): a document is laid out and painted off
//! the frame thread and drawn in the scene; the scene reads its height (`measure`); a press on a link of
//! it reaches the scene as a markdown text's does (`event link`); and what a document asks of the
//! network is refused. Filmed (`--film`, with `--record` for the numbers): without a graphics card it
//! says so and passes: `cargo test --test html_element -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

/// Films `scene` with the given mouse script and returns what `--record names` printed, a row of values per frame.
fn film(scene: &str, mouse: &str, seconds: &str, names: &str) -> (Vec<Vec<String>>, Vec<PathBuf>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-element-{}-{}", std::process::id(), Path::new(scene).file_stem().unwrap().to_string_lossy()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join(scene);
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
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--mouse", mouse, "--seconds", seconds, "--record", names]);
    let done = c.output().expect("pleamar runs");
    assert!(done.status.success(), "the film failed: {}", String::from_utf8_lossy(&done.stderr));
    let said = String::from_utf8_lossy(&done.stdout).into_owned();
    let rows = said.lines().map(|l| l.split('\t').map(str::to_owned).collect::<Vec<_>>()).filter(|r| r.len() > 1 && r[0].trim().parse::<f64>().is_ok()).collect();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    (rows, names)
}

/// `image note = html from body transparent` checks; any other word after the text is an error that says so.
#[test]
fn a_transparent_html_image_checks_and_another_word_does_not() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-transparent-check-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html-transparent.plm");
    let check = |file: &Path| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
        c.env_clear().env("HOME", &dir).env("XDG_CACHE_HOME", dir.join("cache")).env("PLEAMAR_NO_SKILL_REFRESH", "1").arg("--check").arg(file);
        c.output().expect("pleamar runs")
    };
    let ok = check(&scene);
    assert!(ok.status.success(), "the scene did not check: {}{}", String::from_utf8_lossy(&ok.stdout), String::from_utf8_lossy(&ok.stderr));
    let bad = dir.join("bad.plm");
    std::fs::write(&bad, std::fs::read_to_string(&scene).unwrap().replace("html from body transparent", "html from body opaque")).unwrap();
    let no = check(&bad);
    let said = format!("{}{}", String::from_utf8_lossy(&no.stdout), String::from_utf8_lossy(&no.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!no.status.success() && said.contains("may say `transparent`"), "a wrong word was not refused: {said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_document_is_drawn_measured_and_its_links_are_pressed() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // A press on the block link, one on the inline link (the words at the start of its line), one on
    // nothing, one on `#inside` and one on `javascript:`, which are not links of a document that is not navigated.
    let mouse = "100,30@1500 click@1600 30,80@2000 click@2100 200,260@2500 click@2600 20,110@3000 click@3100 100,110@3300 click@3400";
    let (rows, frames) = film("tests/html-element.plm", mouse, "4.5", "m.height,links");
    let last = rows.last().expect("--record printed its rows");
    let height: f32 = last[1].trim().parse().unwrap();
    let links: f32 = last[2].trim().parse().unwrap();
    assert!(height > 40.0, "the document's height was read through `measure`: {height}");
    assert_eq!(links, 2.0, "two links were pressed, and nothing else was told: {last:?}");
    let first_height = rows.iter().find(|r| r[1].trim().parse::<f32>().is_ok_and(|h| h > 0.0));
    assert!(first_height.is_some(), "it measured 0 until it was ready, and then more");
    // And it is on the frames: the block link's background, at (50, 20) of the scene.
    let img = image::open(frames.last().unwrap()).unwrap().to_rgb8();
    let s = img.width() as f32 / 400.0;
    let p = img.get_pixel((50.0 * s) as u32, (20.0 * s) as u32);
    let _ = std::fs::remove_dir_all(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-element-{}-html-element", std::process::id())));
    assert!(p[0] < 40 && (p[1] as i32 - 0x88).abs() < 24 && p[2] > 220, "the document is painted in the scene: {p:?}");
}

/// An html image declared and drawn inside a component of a keyed `for` (a row that is made once and stamped):
/// its prototype is refused for declaring an image, and the rows are read as before. Rolling the prototype back
/// used to leave the image's name and its site pointing at the id it dropped, and the row read again took that id
/// for no image at all: «`measure:` is for an image that is a document».
#[test]
fn an_html_image_in_a_keyed_row_checks() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-in-rows-check-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html-in-rows.plm");
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear().env("HOME", &dir).env("XDG_CACHE_HOME", dir.join("cache")).env("PLEAMAR_NO_SKILL_REFRESH", "1").arg("--check").arg(&scene);
    let done = c.output().expect("pleamar runs");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the scene did not check: {}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn each_row_of_a_keyed_list_has_its_own_document_and_measure() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Two mails (tests/html-in-rows.luau): one line, and five blocks. Their measures are `page` of each copy of `Mail`.
    let (rows, _) = film("tests/html-in-rows.plm", "0,0@100", "3", "page#r0#Mail2.height,page#r1#Mail3.height");
    let _ = std::fs::remove_dir_all(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-element-{}-html-in-rows", std::process::id())));
    let last = rows.last().expect("--record printed its rows");
    let (a, b): (f32, f32) = (last[1].trim().parse().unwrap(), last[2].trim().parse().unwrap());
    assert!(a > 0.0 && b > 0.0, "each row read its own document's height: {last:?}");
    assert!((a - b).abs() > 50.0, "the two rows are as tall as their own documents, not the same: {a} and {b}");
    assert!(b > a, "the second mail (five blocks) is taller than the first (one line): {a} and {b}");
}
