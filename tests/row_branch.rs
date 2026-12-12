//! A heavy branch of a `for`'s row (`show:` reads only its record) is made only in the rows whose
//! record shows it, the scene read again when another one does, and let go after a while
//! (`docs/design-deferred-include.md` §13). Filmed (`--film`, a virtual clock): 40 records, three
//! showing a list of 60; at 1 s one hides it and another shows it; at 2.5 s ten records more, one
//! showing it. Filmed the same with every branch made (`PLEAMAR_BRANCHES=off`): the frames are
//! the same but for those after a record shows its branch, while the reading with it is on its
//! way (the row drawn without it) and the list stuck to its end glides back to it, and never after.
//! Without a card to paint with, it says so and passes:
//! `cargo test --release --test row_branch -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(branches: &str) -> (String, Vec<image::RgbaImage>) {
    // (Each film its own folder: two tests film the same mode at once.)
    static FILMS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = FILMS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("row-branch-{}-{branches}-{n}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/row-branch.plm");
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
        .env("PLEAMAR_LAZY_ROWS", "0") // Exercise the lists that still grow by reading again.
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_LET_GO", "rows")
        .env("PLEAMAR_BRANCHES", branches)
        .env("PLEAMAR_LET_GO_BRANCH_SECS", "0.5");
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "5", "--fps", &FPS.to_string(), "--mouse", "emit:flip@1000 emit:more@2500"]);
    let done = c.output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "the film failed: {}", String::from_utf8_lossy(&done.stderr));
    (out, imgs)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_rows_branch_made_where_its_record_shows_it_is_drawn_as_one_always_made() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, made) = film("reread");
    let (said_off, all) = film("off");
    assert!(said.contains("a row's branch shown") || said.contains("row branch(es) in"), "no branch was asked for: {said}");
    assert!(said.contains("row branch(es) out"), "the hidden branch was not let go: {said}");
    assert!(!said_off.contains("row branch"), "PLEAMAR_BRANCHES=off left a branch out: {said_off}");
    assert_eq!(made.len(), all.len());
    // Right after a record shows its branch (the start, `flip`, `more`) it may still be missing while
    // its reading is on its way: only there, and only until it comes, never after.
    // The most a channel of a pixel differs: a list stuck to its end that glided keeps, until something
    // else moves it, the last part of a pixel of its spring (2 in 255 on thin lines).
    let most = |a: &image::RgbaImage, b: &image::RgbaImage| a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    let differ: Vec<usize> = (0..made.len()).filter(|&k| most(&made[k], &all[k]) > 3).collect();
    let shown = [0u32, 1000 * FPS / 1000, 2500 * FPS / 1000];
    // (A branch that comes above what is seen in a list stuck to its end makes it glide to its end
    // again, a few frames, as a row grown there does.) After a second of film, the same frames.
    for &k in &differ {
        let from = shown.iter().copied().filter(|&o| o as usize <= k).max().unwrap() as usize;
        assert!(k < from + FPS as usize, "frame {k} differs more than 1 s after a record showed its branch: {differ:?}");
    }
    eprintln!("frames that differ (in between): {differ:?}");
}

/// The same film with the branch stamped at run time from its prototype (the default): no reading
/// again, and every frame the one of the always-made film.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_rows_branch_stamped_is_drawn_as_one_always_made() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, made) = film("on");
    let (_, all) = film("off");
    assert!(said.contains("lazy   · attach"), "no branch was stamped: {said}");
    assert!(said.contains("lazy   · detach"), "the hidden branch was not let go: {said}");
    assert!(!said.contains("row branch(es)"), "a branch was read again: {said}");
    assert_eq!(made.len(), all.len());
    let differ: Vec<usize> = (0..made.len()).filter(|&k| made[k] != all[k]).collect();
    assert!(differ.is_empty(), "frames that differ stamped vs always made: {differ:?} (of {})", made.len());
}
