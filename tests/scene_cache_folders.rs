//! The disk cache of compiled scenes (`scene_cache`) keyed apart from the scene's folder: the same
//! design checked in one folder and read in another (a draft, a film in a temporary folder, the
//! window's own) is one entry, read back with its paths in the folder it is read in; and never a
//! scene some file of which says something else where it is read now (`--check` with
//! `PLEAMAR_SCENE_CACHE_LOG=1`, no graphics card).
//!
//! Run with: `cargo test --release --test scene_cache_folders`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scene-cache-folders-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/.config", "home/.cache", "home/.local/share", "home/.local/state", "home/run", "cache"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    dir
}

fn check(dir: &Path, scene: &Path, from: &Path) -> String {
    check_with(dir, scene, from, &[])
}

fn check_with(dir: &Path, scene: &Path, from: &Path, extra: &[(&str, &str)]) -> String {
    let home = dir.join("home");
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.envs(extra.iter().copied());
    let done = c
        .current_dir(from)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PLEAMAR_SOCKETS", home.join("run"))
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_SCENE_CACHE", dir.join("cache"))
        .env("PLEAMAR_SCENE_CACHE_LOG", "1")
        .arg("--check")
        .arg(scene)
        .output()
        .expect("pleamar --check runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success() && said.contains(": ok ·"), "{}: {said}", scene.display());
    said
}

fn hit(said: &str) -> bool {
    said.lines().any(|l| l.starts_with("cache  · ") && l.contains(": read from "))
}

const MAIN: &str = "language 0.14
scene Folders {
    surface { size: 200, 100 }
    fact n = 0
    box { from: 0, 0; size: 200, 100; color: #101418 }
    include \"parts/bar.plm\"
    mount \"units/pad.plm\" Pad(width: 180) as P
}
";

const BAR: &str = "part Bar {
    box { from: 0, 0; size: 200, 20; color: #335577 }
}
";

const PAD: &str = "library PadLib {
    fact count = 0
    component Pad(width: number = 100) {
        size: width, 30
        box { from: 0, 0; size: width, 30; color: #224466 }
    }
}
";

const LOGIC: &str = "on(\"tick\", function() end)\n";

/// A design in `root`: the scene, an included part, a mounted unit, the scene's logic.
fn design(root: &Path, bar: &str) {
    for d in ["parts", "units"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::write(root.join("app.plm"), MAIN).unwrap();
    std::fs::write(root.join("app.luau"), LOGIC).unwrap();
    std::fs::write(root.join("parts/bar.plm"), bar).unwrap();
    std::fs::write(root.join("units/pad.plm"), PAD).unwrap();
}

#[test]
fn one_design_in_two_folders_is_one_entry() {
    let dir = scratch("two");
    let (a, b) = (dir.join("drafts/one/draft"), dir.join("app"));
    design(&a, BAR);
    design(&b, BAR);
    let first = check(&dir, &a.join("app.plm"), &dir);
    assert!(!hit(&first) && first.contains("apart from its folder"), "kept apart from its folder: {first}");
    // Another folder, at another depth, run from elsewhere: the entry of the first.
    let second = check(&dir, &b.join("app.plm"), &a);
    assert!(hit(&second), "the same design in another folder is read back: {second}");
    // Its inputs are checked where it is read now: the first folder gone, still the same entry.
    std::fs::remove_dir_all(dir.join("drafts")).unwrap();
    let third = check(&dir, &b.join("app.plm"), &b);
    assert!(hit(&third), "read back with its inputs where it is now: {third}");
    // What the scene names of its folder is the folder it is read in: its logic is read from there.
    assert!(!third.contains("drafts/one"), "it names the folder it was compiled in: {third}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_says_something_else_is_not_read_back() {
    let dir = scratch("other");
    let (a, b) = (dir.join("a"), dir.join("b"));
    design(&a, BAR);
    design(&b, &BAR.replace("#335577", "#775533"));
    let first = check(&dir, &a.join("app.plm"), &dir);
    assert!(!hit(&first), "{first}");
    let second = check(&dir, &b.join("app.plm"), &dir);
    assert!(!hit(&second), "a part that says something else here was read back: {second}");
    // A unit that says something else.
    let c = dir.join("c");
    design(&c, BAR);
    std::fs::write(c.join("units/pad.plm"), PAD.replace("#224466", "#664422")).unwrap();
    let third = check(&dir, &c.join("app.plm"), &dir);
    assert!(!hit(&third), "a unit that says something else here was read back: {third}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part reached from outside the folder (`../shared/bar.plm`): in a folder whose `../shared` says
/// something else, never the entry of the first.
#[test]
fn a_file_outside_the_folder_is_where_the_path_leads() {
    let dir = scratch("outside");
    for (top, colour) in [("x", "#335577"), ("y", "#aa0000")] {
        let root = dir.join(top).join("app");
        design(&root, BAR);
        std::fs::write(root.join("app.plm"), MAIN.replace("parts/bar.plm", "../shared/bar.plm")).unwrap();
        std::fs::create_dir_all(dir.join(top).join("shared")).unwrap();
        std::fs::write(dir.join(top).join("shared/bar.plm"), BAR.replace("#335577", colour)).unwrap();
    }
    let first = check(&dir, &dir.join("x/app/app.plm"), &dir);
    assert!(!hit(&first), "{first}");
    let second = check(&dir, &dir.join("y/app/app.plm"), &dir);
    assert!(!hit(&second), "a part outside the folder that says something else there was read back: {second}");
    // Its own entry, read back where it was made.
    let third = check(&dir, &dir.join("y/app/app.plm"), &dir);
    assert!(hit(&third), "{third}");
    // The same bytes outside, in another place: the path leads elsewhere, not the same entry.
    std::fs::write(dir.join("y/shared/bar.plm"), BAR).unwrap();
    let fourth = check(&dir, &dir.join("y/app/app.plm"), &dir);
    assert!(!hit(&fourth), "{fourth}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder whose name is the start of another's (`app` and `app2` beside it): the scene names the
/// other one, so it is kept by its folder, as before.
#[test]
fn a_folder_named_in_another_way_keeps_its_scene_by_its_folder() {
    let dir = scratch("named");
    let a = dir.join("app");
    design(&a, BAR);
    std::fs::create_dir_all(dir.join("app2")).unwrap();
    std::fs::write(dir.join("app2/bar.plm"), BAR).unwrap();
    std::fs::write(a.join("app.plm"), MAIN.replace("parts/bar.plm", "../app2/bar.plm")).unwrap();
    let first = check(&dir, &a.join("app.plm"), &dir);
    assert!(first.contains("by its folder"), "{first}");
    let again = check(&dir, &a.join("app.plm"), &dir);
    assert!(hit(&again), "read back in its own folder: {again}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A host mounting several units, each mounting an inner unit twice under `show:` conditions
/// (`LazyBranches::nested`: a map whose sites hold expressions shared with the rest of the scene). The map's entries are written in
/// the order of their keys; its values were written apart and moved, so the shared nodes in them
/// were numbered in one order and read in another: the second check said `let go (a node numbered
/// before it was read)` and compiled everything again. Now it is read back, and written again it
/// is the same bytes.
#[test]
fn nested_units_are_read_back_as_written() {
    let dir = scratch("nested");
    let root = dir.join("app");
    std::fs::create_dir_all(root.join("cards")).unwrap();
    std::fs::create_dir_all(root.join("faces")).unwrap();
    std::fs::write(
        root.join("faces/face.plm"),
        "library Face {\n    fact n = 0\n    component Face(tone: number = 1) {\n        size: 40, 40\n        box { from: 0, 0; size: 40, 40; corner: 20; color: rgb(0.2 * tone, 0.4, 0.6) }\n        text \"{n, 0}\" { at: 20, 20; anchor: center; size: 10; color: #ffffff }\n    }\n}\n",
    )
    .unwrap();
    let mut host = String::from("language 0.14\nscene Nested {\n    surface { size: 400, 400 }\n    fact on = 1\n    column { at: 0, 0; gap: 4\n");
    for k in 0..4 {
        std::fs::write(
            root.join(format!("cards/card{k}.plm")),
            format!(
                "library Card{k} {{\n    fact open = 1\n    fact mode = 0\n    component Card(w: number = 300) {{\n        size: w, 50\n        column {{ show: open > 0 and w > 10\n            row {{ gap: 4; show: mode < 3 or w > 100\n                group {{ pivot: 0, 0; scale: 0.52; size: 46, 46; show: mode == 0;  mount \"../faces/face.plm\" Face(tone: w / 300) as a }}\n                box {{ from: 0, 0; size: w - 100, 40; color: #22334{k} }}\n                group {{ pivot: 0, 0; scale: 0.39; size: 46, 46; show: mode != 0 and w > 50;  mount \"../faces/face.plm\" Face(tone: {k}) while open > 0 as b }}\n            }}\n        }}\n    }}\n}}\n"
            ),
        )
        .unwrap();
        host.push_str(&format!("        mount \"cards/card{k}.plm\" Card(w: 300 - {k} * 10) while on > 0 as c{k}\n"));
    }
    host.push_str("    }\n}\n");
    std::fs::write(root.join("app.plm"), host).unwrap();
    let verify = [("PLEAMAR_SCENE_CACHE_VERIFY", "1")];
    let first = check_with(&dir, &root.join("app.plm"), &root, &verify);
    assert!(!hit(&first), "{first}");
    assert!(first.contains(": verified: read back, it writes the same"), "written again, other bytes: {first}");
    let second = check_with(&dir, &root.join("app.plm"), &root, &verify);
    assert!(hit(&second) && !second.contains("let go"), "not read back: {second}");
    let _ = std::fs::remove_dir_all(&dir);
}
