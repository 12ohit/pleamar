//! Units, track C: the cache of compiled units (`pleamar::units::cache`, section 5 of
//! `docs/design-units.md`). Keys change only with what should change; a unit is kept and read
//! back whole; the same key in one process is one `Arc`; a broken entry is compiled again;
//! `PLEAMAR_SCENE_CACHE=off` keeps nothing; past the cap the units read longest ago go.
//!
//! Every folder is this test's own (`UNITS_CACHE_TEST_DIR`, else cargo's tmp dir): never the
//! person's cache. The compile step is a fake (`compile_unit` belongs to track A): it makes a
//! small `UnitProto` by hand and counts how many times it was called.

use pleamar::lazy::LazyProto;
use pleamar::scene::{FactId, PropId, Spring, TextId};
use pleamar::units::cache::UnitCache;
use pleamar::units::{Param, UnitIface, UnitKey, UnitProto};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn base() -> PathBuf {
    std::env::var_os("UNITS_CACHE_TEST_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("units-cache"))
}

/// A fresh folder for one test.
fn fresh(name: &str) -> PathBuf {
    let d = base().join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A unit `u.plm` importing `lib.plm`, which imports `deep.plm`.
fn unit_files(d: &Path) -> PathBuf {
    std::fs::write(d.join("deep.plm"), "library D { let d = 3 }\n").unwrap();
    std::fs::write(d.join("lib.plm"), "import \"deep.plm\"\nlibrary L { let l = 2 }\n").unwrap();
    std::fs::write(d.join("u.plm"), "import \"lib.plm\"\nlibrary U {\n    let u = 1\n}\n").unwrap();
    d.join("u.plm")
}

/// What a compiled unit could be: a row-less proto with a little of everything a proto keeps by name.
fn fake(component: Option<&str>) -> UnitProto {
    let (row_var, row_model, row_k, row_keyed, row_count) = UnitProto::neutral_row();
    let spring = Spring { stiffness: 170.0, damping: 26.0 };
    let proto = LazyProto {
        row_var,
        row_model,
        row_k,
        row_keyed,
        row_count,
        src_props: 3,
        src_instrs: 0,
        src_behaviors: 0,
        src_zblocks: 0,
        src_facts: 1,
        src_zparent: 0,
        src_copies: 0,
        copies_span: 0,
        zparent_span: 0,
        instrs: vec![],
        props: vec![("unit.w", 620.0, spring), ("unit.h", 48.5, spring)],
        behaviors: vec![],
        zones: vec![],
        rules: vec![],
        zblocks: vec![],
        zone_springs: vec![],
        facts: vec![("unit.open", 1.0)],
        prop_aliases: vec![("unit.width", PropId(0))],
        counters: vec![("box".into(), 4)],
        springs: vec![(PropId(1), spring)],
        ext_facts: vec![(FactId(7), "time".into()), (FactId(8), "iface.count".into())],
        ext_texts: vec![(TextId(2), "iface.title".into())],
        ext_props: vec![(PropId(9), "param.room".into())],
        ext_images: vec![],
        ..Default::default()
    };
    let iface = UnitIface {
        component: component.unwrap_or("Piece").to_owned(),
        params: vec![Param { name: "room".into(), default: Some(620.0), ..Default::default() }],
        texts: vec!["title".into()],
        facts: vec!["count".into()],
        models: vec![],
        events: vec!["tell".into()],
        logic: None,
        imports: vec![],
        ..Default::default()
    };
    UnitProto { key: UnitKey([0, 0]), iface, proto: proto.into(), ext_signals: Vec::new(), own_texts: Vec::new(), own_images: Vec::new(), shaders: Vec::new(), fonts: Vec::new(), assets: Vec::new(), files_key: None, nested: Vec::new(), inner: Vec::new(), cut: Default::default() }
}

/// A compile step that counts its calls.
fn counting(n: &AtomicUsize) -> impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String> + '_ {
    move |_, c| {
        n.fetch_add(1, Ordering::SeqCst);
        Ok(fake(c))
    }
}

fn same(a: &UnitProto, b: &UnitProto) -> bool {
    a.key == b.key && a.iface == b.iface && format!("{:?}", a.proto) == format!("{:?}", b.proto)
}

/// Every file under `d`, at any depth.
fn files_under(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(files_under(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn a_key_changes_with_the_unit_its_imports_and_its_component_and_nothing_else() {
    let d = fresh("keys");
    let u = unit_files(&d);
    let key = |c: Option<&str>| pleamar::units::key_for(&u, c).expect("a key");
    let k0 = key(Some("Piece"));
    assert_eq!(key(Some("Piece")), k0);

    // Not with the folder it is run from, the time, its files' dates, or a file it does not read.
    let here = std::env::current_dir().unwrap();
    std::env::set_current_dir(&d).unwrap();
    let in_d = pleamar::units::key_for(Path::new("u.plm"), Some("Piece"));
    std::env::set_current_dir(&here).unwrap();
    assert_eq!(in_d, Some(k0), "the folder it is run from is not in the key");
    std::thread::sleep(std::time::Duration::from_millis(30));
    for f in ["u.plm", "lib.plm", "deep.plm"] {
        std::fs::File::options().write(true).open(d.join(f)).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    }
    std::fs::write(d.join("other.plm"), "library O { let o = 9 }\n").unwrap();
    assert_eq!(key(Some("Piece")), k0, "time, dates and an unrelated file are not in the key");
    // Nor where the unit is: the same files elsewhere are the same unit.
    let e = d.join("elsewhere");
    std::fs::create_dir_all(&e).unwrap();
    let moved = unit_files(&e);
    assert_eq!(pleamar::units::key_for(&moved, Some("Piece")), Some(k0), "the unit's path is not in the key");

    // The component.
    assert_ne!(key(Some("Other")), k0);
    assert_ne!(key(None), k0);
    assert_ne!(key(None), key(Some("Other")));

    // The unit's bytes (and back: the key is its content's).
    std::fs::write(&u, "import \"lib.plm\"\nlibrary U {\n    let u = 2\n}\n").unwrap();
    assert_ne!(key(Some("Piece")), k0, "the unit's bytes are in the key");
    unit_files(&d);
    assert_eq!(key(Some("Piece")), k0);

    // An imported file's bytes, one import away and two.
    std::fs::write(d.join("lib.plm"), "import \"deep.plm\"\nlibrary L { let l = 22 }\n").unwrap();
    let k_lib = key(Some("Piece"));
    assert_ne!(k_lib, k0, "an imported file's bytes are in the key");
    unit_files(&d);
    std::fs::write(d.join("deep.plm"), "library D { let d = 33 }\n").unwrap();
    let k_deep = key(Some("Piece"));
    assert_ne!(k_deep, k0, "a file imported by an import is in the key");
    assert_ne!(k_deep, k_lib);

    // A file it imports that is not there: no key.
    std::fs::remove_file(d.join("deep.plm")).unwrap();
    assert_eq!(pleamar::units::key_for(&u, Some("Piece")), None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_unit_kept_is_read_back_the_same_and_one_arc_per_key() {
    let d = fresh("round");
    let u = unit_files(&d);
    let scenes = d.join("cache/scenes");
    let compiled = AtomicUsize::new(0);
    let cache = UnitCache::new(Some(scenes.clone()), 1 << 30);
    let a = cache.load_with(&u, Some("Piece"), counting(&compiled)).unwrap();
    let key = pleamar::units::key_for(&u, Some("Piece")).unwrap();
    assert_eq!(a.key, key, "the proto carries its key");
    assert_eq!(compiled.load(Ordering::SeqCst), 1);
    let file = cache.file_for(key).unwrap();
    assert!(file.starts_with(scenes.join("units")) && file.is_file(), "kept in units/ under the scene cache: {}", file.display());
    assert!(!files_under(&scenes).iter().any(|f| f.to_string_lossy().ends_with(".part")), "no part left behind");

    // The second load in this process: the same Arc, nothing compiled.
    let b = cache.load_with(&u, Some("Piece"), counting(&compiled)).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(compiled.load(Ordering::SeqCst), 1);

    // Another process (a fresh cache over the same folder): read from the disk, equal.
    let again = UnitCache::new(Some(scenes.clone()), 1 << 30);
    let c = again.load_with(&u, Some("Piece"), counting(&compiled)).unwrap();
    assert_eq!(compiled.load(Ordering::SeqCst), 1, "read back, not compiled");
    assert!(same(&a, &c), "read back equal:\n{a:?}\n{c:?}");
    assert!(Arc::ptr_eq(&c, &again.load_with(&u, Some("Piece"), counting(&compiled)).unwrap()));

    // The unit changed: compiled again, another key, another Arc.
    std::fs::write(&u, "import \"lib.plm\"\nlibrary U {\n    let u = 5\n}\n").unwrap();
    let e = again.load_with(&u, Some("Piece"), counting(&compiled)).unwrap();
    assert_eq!(compiled.load(Ordering::SeqCst), 2);
    assert_ne!(e.key, a.key);
    assert!(!Arc::ptr_eq(&e, &c));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_broken_entry_is_compiled_again_never_an_error() {
    let d = fresh("broken");
    let u = unit_files(&d);
    let scenes = d.join("cache/scenes");
    let compiled = AtomicUsize::new(0);
    let first = UnitCache::new(Some(scenes.clone()), 1 << 30).load_with(&u, Some("Piece"), counting(&compiled)).unwrap();
    let file = UnitCache::new(Some(scenes.clone()), 1 << 30).file_for(first.key).unwrap();
    let whole = std::fs::read(&file).unwrap();
    let breakings: Vec<(&str, Vec<u8>)> = vec![
        ("a byte flipped in the body", {
            let mut b = whole.clone();
            let k = b.len() - 3;
            b[k] ^= 0x5a;
            b
        }),
        ("cut short", whole[..whole.len() / 2].to_vec()),
        ("not a unit", b"hello, this is not a unit at all".to_vec()),
        ("empty", Vec::new()),
        ("another format", {
            let mut b = whole.clone();
            b[8] ^= 1;
            b
        }),
    ];
    for (n, (what, bytes)) in breakings.into_iter().enumerate() {
        std::fs::write(&file, bytes).unwrap();
        let u2 = UnitCache::new(Some(scenes.clone()), 1 << 30).load_with(&u, Some("Piece"), counting(&compiled)).unwrap_or_else(|e| panic!("{what}: an error: {e}"));
        assert_eq!(compiled.load(Ordering::SeqCst), n + 2, "{what}: compiled again");
        assert!(same(&first, &u2), "{what}: the same unit");
        assert_eq!(std::fs::read(&file).unwrap(), whole, "{what}: written again whole");
    }
    // An unreadable entry (a folder where the file goes): compiled, not an error.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(&file).unwrap();
    let n = compiled.load(Ordering::SeqCst);
    UnitCache::new(Some(scenes.clone()), 1 << 30).load_with(&u, Some("Piece"), counting(&compiled)).expect("not an error");
    assert_eq!(compiled.load(Ordering::SeqCst), n + 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// Run by `the_environment_says_where_units_go_and_off_keeps_none` as a process of its own, with
/// the environment it is testing (`scene_cache::dir` is read once per process).
#[test]
#[ignore]
fn child_loads_through_the_programs_cache() {
    let Some(u) = std::env::var_os("UNITS_CACHE_CHILD_UNIT") else { return };
    let compiled = AtomicUsize::new(0);
    let a = pleamar::units::load_with(Path::new(&u), Some("Piece"), counting(&compiled)).unwrap();
    let b = pleamar::units::load_with(Path::new(&u), Some("Piece"), counting(&compiled)).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(compiled.load(Ordering::SeqCst), 1);
    println!("child: loaded {:?}", a.key);
}

#[test]
fn the_environment_says_where_units_go_and_off_keeps_none() {
    let d = fresh("env");
    let src = d.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let u = unit_files(&src);
    let run = |cache: &std::ffi::OsStr, xdg: &Path, home: &Path| {
        std::fs::create_dir_all(xdg).unwrap();
        std::fs::create_dir_all(home).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_loads_through_the_programs_cache", "--ignored", "--nocapture", "--test-threads=1"])
            .env("UNITS_CACHE_CHILD_UNIT", &u)
            .env("PLEAMAR_SCENE_CACHE", cache)
            .env("XDG_CACHE_HOME", xdg)
            .env("HOME", home)
            .env_remove("PLEAMAR_SCENE_CACHE_MB")
            .output()
            .unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && said.contains("child: loaded"), "the child failed:\n{said}");
    };

    // off: nothing written anywhere (not under the scene cache, not under XDG_CACHE_HOME or HOME).
    let off = d.join("off");
    for word in ["off", "0"] {
        run(word.as_ref(), &off.join("xdg"), &off.join("home"));
        assert_eq!(files_under(&off), Vec::<PathBuf>::new(), "PLEAMAR_SCENE_CACHE={word} wrote files");
    }

    // A folder: units go in its units/.
    let on = d.join("on");
    let scenes = on.join("scenes");
    run(scenes.as_os_str(), &on.join("xdg"), &on.join("home"));
    let written = files_under(&on);
    assert_eq!(written.len(), 1, "one entry: {written:?}");
    assert!(written[0].starts_with(scenes.join("units")) && written[0].extension().is_some_and(|e| e == "unit"), "{written:?}");

    // Not said: under XDG_CACHE_HOME, pleamar/scenes/units/.
    let xdg = d.join("xdg-only");
    run("".as_ref(), &xdg.join("xdg"), &xdg.join("home"));
    let written = files_under(&xdg);
    assert_eq!(written.len(), 1, "one entry: {written:?}");
    assert!(written[0].starts_with(xdg.join("xdg/pleamar/scenes/units")), "{written:?}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn past_the_cap_the_units_read_longest_ago_go_and_scenes_count() {
    let d = fresh("cap");
    let u = unit_files(&d);
    let scenes = d.join("cache/scenes");
    let compiled = AtomicUsize::new(0);
    let set_age = |f: &Path, secs: u64| std::fs::File::options().write(true).open(f).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();

    // One entry's size, to set the cap at two and a half of them.
    let probe = UnitCache::new(Some(scenes.clone()), 1 << 30);
    let a = probe.load_with(&u, Some("A"), counting(&compiled)).unwrap();
    let fa = probe.file_for(a.key).unwrap();
    let size = std::fs::metadata(&fa).unwrap().len();
    let cache = UnitCache::new(Some(scenes.clone()), size * 5 / 2);
    let file = |c: &str| {
        let k = cache.load_with(&u, Some(c), counting(&compiled)).unwrap().key;
        cache.file_for(k).unwrap()
    };
    // A, B kept; A read longest ago; C comes: A goes.
    let fb = file("B");
    set_age(&fa, 300);
    set_age(&fb, 200);
    let fc = file("C");
    assert!(!fa.exists() && fb.exists() && fc.exists(), "A, the oldest, goes: {:?}", files_under(&scenes));

    // B read again (it is the newest now); D comes: C goes, not B.
    set_age(&fc, 100);
    set_age(&fb, 400);
    let again = UnitCache::new(Some(scenes.clone()), size * 5 / 2);
    let n = compiled.load(Ordering::SeqCst);
    again.load_with(&u, Some("B"), counting(&compiled)).unwrap();
    assert_eq!(compiled.load(Ordering::SeqCst), n, "B read from disk");
    let fd = file("D");
    assert!(fb.exists() && !fc.exists() && fd.exists(), "C, read longest ago, goes: {:?}", files_under(&scenes));

    // Scenes share the cap: a scene as big as one unit leaves room for one unit beside it.
    std::fs::write(scenes.join("0123456789abcdef0123456789abcdef-0000000000000000.scene"), vec![0u8; size as usize]).unwrap();
    let fe = file("E");
    assert!(fe.exists() && !fb.exists() && !fd.exists(), "with a scene, only the newest unit stays: {:?}", files_under(&scenes));
    assert!(scenes.join("0123456789abcdef0123456789abcdef-0000000000000000.scene").exists(), "scenes are not the units' to let go");
    let _ = std::fs::remove_dir_all(&d);
}

/// `pleamar --check FILE` of a unit, run headless with `scenes` as its scene cache: (ok, stdout, stderr).
fn check_unit(unit: &Path, scenes: &Path) -> (bool, String, String) {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pleamar"));
    for gone in ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "PLEAMAR_SOCKETS", "PLEAMAR_TIMING", "PLEAMAR_SCENE_CACHE_MB"] {
        c.env_remove(gone);
    }
    let xdg = scenes.parent().unwrap().join("xdg");
    c.env("PLEAMAR_SCENE_CACHE", scenes).env("XDG_CACHE_HOME", &xdg).env("PLEAMAR_NO_SKILL_REFRESH", "1");
    let done = c.arg("--check").arg(unit).output().expect("pleamar --check runs");
    (done.status.success(), String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned())
}

fn kept_units(scenes: &Path) -> Vec<PathBuf> {
    files_under(&scenes.join("units")).into_iter().filter(|f| f.extension().is_some_and(|e| e == "unit")).collect()
}

/// Track F: `pleamar --check` of a unit goes through the cache: the first check compiles it and
/// keeps its entry; a second check of the unchanged unit reads it back; a change in a file it
/// imports (two imports away) compiles it again, under another key.
#[test]
fn check_of_a_unit_keeps_it_and_reads_it_back_until_an_import_changes() {
    let d = fresh("check");
    std::fs::write(d.join("deep.plm"), "library Deep {\n    let accent = #ff8800\n}\n").unwrap();
    std::fs::write(d.join("helper.plm"), "import \"deep.plm\"\nlibrary Helper {\n    component Dot(r: number = 4) {\n        size: r * 2, r * 2\n        ellipse { at: r, r; radius: r; color: accent }\n    }\n}\n").unwrap();
    let u = d.join("badge.plm");
    std::fs::write(&u, "import \"helper.plm\"\nlibrary Badge {\n    component Piece(room: number = 40) {\n        size: room, 20\n        box { from: 0, 0; size: room, 20; corner: 4; color: #336699 }\n        Dot(r: 6)\n    }\n}\n").unwrap();
    let scenes = d.join("cache/scenes");

    let (ok, out, err) = check_unit(&u, &scenes);
    assert!(ok, "{out}{err}");
    assert!(out.contains("timing · unit Piece: compiled in ") && out.contains(", kept in "), "the first check compiles and keeps it:\n{out}");
    assert!(out.contains(": ok · unit Piece · ") && out.contains("compiled in"), "{out}");
    let first = kept_units(&scenes);
    assert_eq!(first.len(), 1, "one entry kept: {first:?}");

    let (ok, out, err) = check_unit(&u, &scenes);
    assert!(ok, "{out}{err}");
    assert!(out.contains("timing · unit Piece: from the cache in "), "the second check reads it back:\n{out}");
    assert!(!out.contains("compiled in"), "{out}");
    assert_eq!(kept_units(&scenes), first, "nothing new kept");

    // An import's import changes: compiled again, another entry.
    std::fs::write(d.join("deep.plm"), "library Deep {\n    let accent = #0088ff\n}\n").unwrap();
    let (ok, out, err) = check_unit(&u, &scenes);
    assert!(ok, "{out}{err}");
    assert!(out.contains("timing · unit Piece: compiled in "), "an import changed: compiled again:\n{out}");
    let now = kept_units(&scenes);
    assert_eq!(now.len(), 2, "a second entry, under the new key: {now:?}");
    let (_, out, _) = check_unit(&u, &scenes);
    assert!(out.contains("from the cache in "), "and that one is read back too:\n{out}");

    // The unit itself changes: compiled again.
    std::fs::write(&u, std::fs::read_to_string(&u).unwrap().replace("corner: 4", "corner: 5")).unwrap();
    let (ok, out, err) = check_unit(&u, &scenes);
    assert!(ok && out.contains("timing · unit Piece: compiled in "), "{out}{err}");

    // An error is said, with how long it took, and nothing is kept for it.
    let before = kept_units(&scenes).len();
    std::fs::write(&u, "library Badge {\n    component Piece() {\n        size: 10, 10\n        box { from: 0, 0; size: nowhere_w, 10 }\n    }\n}\n").unwrap();
    let (ok, out, err) = check_unit(&u, &scenes);
    assert!(!ok && err.contains("'nowhere_w' is not something this unit can see") && err.contains("unit   · Piece: not compiled ("), "{out}{err}");
    assert_eq!(kept_units(&scenes).len(), before);
    let _ = std::fs::remove_dir_all(&d);
}
