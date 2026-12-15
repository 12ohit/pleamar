//! Track C of the theme architecture (`docs/design-units.md`, 6, "what a host shares" and 8.4):
//! - a shared file says more than values: `image`, `fact` and `prop` the unit sets, `event`, `model`;
//!   a unit reads them by their bare names and a host gives its own (`units_shared_wide.plm`, drawn
//!   as `units_shared_wide_inline.plm`);
//! - a unit's cache key has only the shared names its files mention;
//! - `input` and `focus` on a text inside a unit, on its own and on a shared one, per instance in
//!   rows (`units_input.plm`), and a field's text keeps its name in any copy (`units_input_rows.plm`).
//!
//! Films: `cargo test --release --test units_shared_more -- --ignored --test-threads=1`.

use pleamar::units::{self, SharedKind};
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

fn unit(name: &str) -> PathBuf {
    tests().join("units").join(name)
}

fn names<T>(v: &[(T, String)]) -> Vec<&str> {
    v.iter().map(|(_, n)| n.as_str()).collect()
}

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-shared-more-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(home: &Path) -> Command {
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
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
        .env("PLEAMAR_LAZY_CHECK", "1");
    c
}

fn check(plm: &Path) -> (bool, String) {
    let dir = scratch(&plm.file_name().unwrap().to_string_lossy());
    let done = command(&dir.join("home")).arg("--check").arg(plm).output().expect("pleamar --check runs");
    let _ = std::fs::remove_dir_all(&dir);
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

fn film(plm: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = scratch(plm);
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let mut c = command(&dir.join("home"));
    c.arg("--scene").arg(tests().join(plm)).arg("--film").arg(&frames).args(["--no-hud", "--seconds", seconds, "--fps", &FPS.to_string(), "--mouse", script]);
    let done = c.output().expect("pleamar runs");
    let out = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    files.sort();
    let imgs = files.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed ({plm}):\n{out}");
    (out, imgs)
}

fn changed(f: &[image::RgbaImage], a: usize, b: usize, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> bool {
    ys.into_iter().any(|y| xs.clone().any(|x| f[a].get_pixel(x, y) != f[b].get_pixel(x, y)))
}

#[test]
fn a_shared_file_says_every_kind() {
    let s = units::read_shared(&unit("shared-wide.plm")).unwrap_or_else(|e| panic!("{e}"));
    let kinds: Vec<String> = s.names.iter().map(|(n, k)| format!("{} {n}", k.word())).collect();
    assert_eq!(kinds, ["colour ink", "model items", "event go", "event picked", "image pic", "fact chosen", "prop slide", "text who"]);
    assert_eq!(s.decl("items"), Some("model items max 4 { name: text; v: number }"));
    assert_eq!(s.decl("picked"), Some("event picked(k)"));
    assert_eq!(s.decl("go"), Some("event go"));
    assert_eq!(s.decl("slide"), Some("prop slide = 0 ~calm"));
    // What a shared file cannot say.
    let dir = scratch("bad-shared");
    for (text, says) in [
        ("shared {\n    model items\n}\n", "says its fields"),
        ("shared {\n    image pic { }\n}\n", "has no braces"),
        ("shared {\n    widget w\n}\n", "`image`, `fact`, `prop`, `event` or `model`"),
        ("shared {\n    prop slide ~\n}\n", "after `~` goes the spring"),
    ] {
        let f = dir.join("bad.plm");
        std::fs::write(&f, text).unwrap();
        let e = units::read_shared(&f).err().unwrap_or_else(|| panic!("read: {text}"));
        assert!(e.contains(says), "{text}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_unit_reads_a_model_an_event_an_image_a_fact_and_a_prop() {
    let u = units::compile_unit(&unit("wide.plm"), None).unwrap_or_else(|e| panic!("{e}"));
    let p = &u.proto;
    eprintln!("props {:?} facts {:?} texts {:?} images {:?} signals {:?}", names(&p.ext_props), names(&p.ext_facts), names(&p.ext_texts), names(&p.ext_images), names(&u.ext_signals));
    let facts = names(&p.ext_facts);
    for n in ["shared.chosen", "shared.items.count", "shared.items.0.v", "shared.items.3.v"] {
        assert!(facts.contains(&n), "{n} not read: {facts:?}");
    }
    let texts = names(&p.ext_texts);
    for n in ["shared.who", "shared.items.0.name", "shared.items.3.name"] {
        assert!(texts.contains(&n), "{n} not read: {texts:?}");
    }
    assert!(names(&p.ext_props).contains(&"shared.slide"), "{:?}", names(&p.ext_props));
    assert!(names(&p.ext_props).contains(&"shared.ink.r"), "{:?}", names(&p.ext_props));
    assert_eq!(names(&p.ext_images), ["shared.pic"]);
    let signals = names(&u.ext_signals);
    assert!(signals.contains(&"shared.go") && signals.contains(&"shared.picked"), "{signals:?}");
    assert!(u.iface.shared.iter().any(|(n, k)| n == "items" && *k == SharedKind::Model));
    let numbers: Vec<u32> = u.ext_signals.iter().map(|(k, _)| *k).collect();
    assert!(pleamar::lazy::leaks(p, u.own_texts.len(), u.own_images.len(), &numbers, u.shaders.len()).is_empty());
}

#[test]
fn hosts_that_share_well_and_badly() {
    for f in ["units_shared_wide.plm", "units_shared_wide_inline.plm", "units_input.plm", "units_input_rows.plm"] {
        let (ok, said) = check(&tests().join(f));
        assert!(ok && said.contains(": ok ·"), "{f}: {said}");
    }
    let (ok, said) = check(&unit("field.plm"));
    assert!(ok && said.contains("reads draft"), "{said}");
    // A host that does not have what it shares as the file says.
    let dir = scratch("bad-hosts");
    let base = std::fs::read_to_string(tests().join("units_shared_wide.plm")).unwrap().replace("\"units/", &format!("\"{}/", tests().join("units").display()));
    for (from, to, says) in [
        ("model items max 4 {", "model items max 6 {", "'items' has 6 rows in this scene, and 4"),
        ("model items max 4 { name: text; v: number }", "model items max 4 { name: text; w: number }", "has the field 'v'"),
        ("event picked(k)", "event picked(k, j)", "'picked' carries (k, j) in this scene"),
        ("prop slide = 0 ~calm", "let slide = 0", "has no `prop slide`"),
        ("fact chosen = 0", "let chosen = 0", "has no `fact chosen`"),
        ("image pic = file", "image pik = file", "as an image, and this scene has none"),
    ] {
        let host = dir.join("host.plm");
        assert!(base.contains(from), "{from}");
        std::fs::write(&host, base.replacen(from, to, 1)).unwrap();
        let (ok, said) = check(&host);
        assert!(!ok && said.contains(says), "{to}: {said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The key has the shared names the unit mentions and nothing else of the shared file.
#[test]
fn the_key_has_only_the_shared_names_read() {
    let dir = scratch("key");
    std::fs::write(dir.join("u.plm"), "library U {\n    component Piece() {\n        size: bw, 20\n        box { from: 0, 0; size: bw, 20; color: card }\n    }\n}\n").unwrap();
    let key = |shared: &str| {
        std::fs::write(dir.join("s.plm"), shared).unwrap();
        let s = units::read_shared(&dir.join("s.plm")).unwrap_or_else(|e| panic!("{e}"));
        units::cache::key_for_shared(&dir.join("u.plm"), Some("Piece"), Some(&s)).expect("a key")
    };
    let a = key("shared {\n    colour card\n    number bw\n}\n");
    // Names it does not mention, added or changed: the same key.
    assert_eq!(a, key("shared {\n    colour card, ink\n    number bw, bh\n    model rows max 8 { name: text }\n}\n"));
    assert_eq!(a, key("// another comment\nshared {\n    number bw\n    colour card\n    model rows max 9 { name: text }\n}\n"));
    // A name it reads changed: another key.
    assert_ne!(a, key("shared {\n    colour card\n    prop bw ~calm\n}\n"));
    assert_ne!(a, key("shared {\n    colour card\n}\n"));
    // Compiled with only what it reads.
    std::fs::write(dir.join("s.plm"), "shared {\n    colour card, ink\n    number bw, bh\n}\n").unwrap();
    let s = units::read_shared(&dir.join("s.plm")).unwrap();
    let u = units::load_shared(&dir.join("u.plm"), Some("Piece"), Some(&s)).unwrap_or_else(|e| panic!("{e}"));
    let mut read: Vec<&str> = u.iface.shared.iter().map(|(n, _)| n.as_str()).collect();
    read.sort();
    assert_eq!(read, ["bw", "card"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fields_in_a_unit_compile() {
    let u = units::compile_unit(&unit("field.plm"), None).unwrap_or_else(|e| panic!("{e}"));
    let texts = names(&u.proto.ext_texts);
    assert!(texts.contains(&"iface.q") && texts.contains(&"shared.draft"), "{texts:?}");
}

/// Track C: the host's model, image, event, fact and property, shared with a unit, drawn and moved as
/// the piece imported inline draws and moves them.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn shared_beyond_values_is_drawn_as_inline() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let script = "60,60@300 click@400 out@700";
    let (said, on) = film("units_shared_wide.plm", script, "2");
    let (_, off) = film("units_shared_wide_inline.plm", script, "2");
    assert_eq!(said.lines().filter(|l| l.contains("lazy   · attach")).count(), 1, "{said}");
    assert!(changed(&on, 4, 12, 10..250, 10..130), "the press changed nothing in the piece");
    assert!(changed(&on, 4, 12, 300..310, 120..130), "the host did not hear the event's value");
    assert!(changed(&on, 12, 30, 10..250, 100..130), "the property did not keep moving with its spring");
    assert_eq!(on.len(), off.len());
    let differ: Vec<usize> = (0..on.len()).filter(|&k| on[k] != off[k]).collect();
    assert!(differ.is_empty(), "frames that differ mounted vs inline: {differ:?} (of {})", on.len());
}

/// Track C: typing in a unit mounted in each row: its own text is each row's, the shared one the host's.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn typing_in_a_unit_per_row() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Row 0 is at y 10..60, row 1 at y 66..116, each one's own field at x 14..154 and its line at
    // y 76..92; the host's draft is said at y 127..140, left. (The film shows the keys typed at
    // y 95..125, and the pointer as a ring of 20 around it: both are kept out of what is compared.)
    let script = "60,20@300 click@400 type:ab@600 key:Return@900 60,76@1100 click@1200 type:c@1400 out@1700";
    let (said, f) = film("units_input.plm", script, "2.2");
    assert_eq!(said.lines().filter(|l| l.contains("lazy   · attach")).count(), 2, "{said}");
    assert!(said.contains("Text(\"mount0.q#r0\", \"ab\")") && said.contains("Text(\"mount1.q#r1\", \"c\")"), "each row's own text: {said}");
    assert!(said.contains("Text(\"draft\", \"ab\")"), "the host's text: {said}");
    assert!(changed(&f, 6, 14, 10..310, 10..60), "typing in row 0 changed nothing there");
    assert!(!changed(&f, 6, 14, 10..310, 66..92), "typing in row 0 changed row 1");
    assert!(!changed(&f, 6, 14, 0..80, 127..140), "typing in its own text changed the host's");
    assert!(changed(&f, 14, 22, 0..80, 127..140), "submitting did not hand the text to the host's");
    assert!(changed(&f, 26, 36, 10..310, 66..92), "typing in row 1 changed nothing there");
    assert!(!changed(&f, 26, 36, 10..310, 10..50), "typing in row 1 changed row 0");
}
