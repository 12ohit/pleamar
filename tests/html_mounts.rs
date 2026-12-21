//! A unit's `html` image that shows a text of its interface is one per mount (`units::mount::own_images_for`):
//! every mount shows its own document, live or not, and what its page says is heard by the image's name
//! (with the mount) and by the mount's own (`Lib.doc@a`).
//! - `html-mounts.plm` / `.luau`: one unit mounted three times, non-live and live, three `page_file`s;
//!   the events and `html.post` to all of them or to one.
//! - `html-mounts-more.plm` / `.luau`: in the rows of a list (one interface, so one page for them), chosen
//!   by a value, and inside another unit.
//!
//! Films need a graphics card: `cargo test --features html-js --test html_mounts -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn home(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("html-mounts-{}-{tag}", std::process::id()));
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(dir.join("home").join(d)).unwrap();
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
        .env("PLEAMAR_READ_AHEAD", "off");
    c
}

/// Films `plm` and returns what was printed and, of its last frame, each document: the image's name and
/// the words of its first element.
fn film(plm: &str, tag: &str, mouse: &str) -> (String, Vec<(String, String)>) {
    let dir = home(tag);
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let described = dir.join("described.json");
    let mut c = command(&dir);
    // (A film does not wait for the static documents, made on a thread of their own: enough frames for them.)
    c.arg("--scene").arg(tests().join(plm)).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "6", "--fps", "30", "--mouse", mouse, "--describe"]).arg(&described);
    let done = c.output().expect("pleamar runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "the film failed ({plm}): {said}");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&described).unwrap_or_else(|e| panic!("nothing described ({e}): {said}"))).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut documents: Vec<(String, String)> = json
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|surface| surface["nodes"].as_array().unwrap())
        .filter(|n| n["role"] == "document")
        .map(|n| (n["name"].as_str().unwrap().to_owned(), n["elements"][0]["text"].as_str().unwrap_or_default().to_owned()))
        .collect();
    // (A candidate swapped in is described last: the order is not what is tested.)
    documents.sort();
    (said, documents)
}

fn owned(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

/// `list` as `film` gives the documents: in order of name.
fn sorted(mut list: Vec<(String, String)>) -> Vec<(String, String)> {
    list.sort();
    list
}

#[test]
fn mounted_scenes_check() {
    // (A unit that mounts the page unit twice used to hang the check: its own images leaked into the
    // outer prototype.)
    for plm in ["html-mounts.plm", "html-mounts-more.plm"] {
        let dir = home(&format!("check-{plm}"));
        let done = command(&dir).arg("--check").arg(tests().join(plm)).output().expect("pleamar --check runs");
        let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(done.status.success() && said.contains(": ok ·"), "{plm}: {said}");
    }
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn each_mount_shows_its_own_page_and_is_heard_as_itself() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, documents) = film("html-mounts.plm", "plain", "0,0@100");
    let mut expected = owned(&[("Page.doc@a", "static page A"), ("Page.doc@b", "static page B"), ("Page.doc@c", "static page C")]);
    if cfg!(feature = "html-js") {
        expected.extend(owned(&[("PageLive.doc@d", "live page A"), ("PageLive.doc@e", "live page B"), ("PageLive.doc@f", "live page C")]));
        for line in ["heard d hello A", "heard e hello B", "heard f hello C", "only e B", "posted 3", "posted one 1", "heard d got A all", "heard e got B all", "heard f got C all", "heard f got C one"] {
            assert!(said.lines().any(|l| l.ends_with(line)), "not said: '{line}'\n{said}");
        }
        assert!(!said.lines().any(|l| l.ends_with("heard d got A one") || l.ends_with("only e A")), "one mount's went to another: {said}");
    } else {
        // Without scripts the live ones are drawn as the documents they are.
        expected.extend(owned(&[("PageLive.doc@d", "before script A"), ("PageLive.doc@e", "before script B"), ("PageLive.doc@f", "before script C")]));
    }
    assert_eq!(documents, sorted(expected), "{said}");
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn mounts_in_rows_by_value_and_inside_a_unit_show_their_own() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // The rows' mount has one interface (`row_doc.page_file`): each row sets it, the last one wins, and
    // the three share one image.
    let rows = [("Page.doc@row_doc", "static page C"); 3];
    let nested = [("Page.doc@outer.x", "static page D"), ("Page.doc@outer.y", "static page E")];
    let (said, documents) = film("html-mounts-more.plm", "more", "emit:fill@300");
    let mut expected = owned(&rows);
    expected.extend(owned(&[("Page.doc@vone", "static page D")]));
    expected.extend(owned(&nested));
    assert_eq!(documents, sorted(expected), "{said}");

    // The value changes: the other candidate, a live one, with its own page.
    let (said, documents) = film("html-mounts-more.plm", "switched", "emit:fill@300 emit:step@600");
    let mut expected = owned(&rows);
    let live = if cfg!(feature = "html-js") { "live page E" } else { "before script E" };
    expected.extend(owned(&[("PageLive.doc@vtwo", live)]));
    expected.extend(owned(&nested));
    assert_eq!(documents, sorted(expected), "{said}");
}
