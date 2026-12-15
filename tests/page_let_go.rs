//! A page (`include … while`) whose condition does not hold is left out of the reading, made when
//! it opens (the scene read again with it, `from_file::let_go_and_grow`) and let go after its
//! `keep`. Filmed (`--film`, a virtual clock) opened at 0.5 s, closed at 1.5 s, opened again at
//! 4.5 s, and filmed the same with nothing left out (`PLEAMAR_LET_GO=off`): the frames are the same
//! but for the few after each opening, while the reading with the page is on its way, and what
//! the logic said of its boundary while it was closed is drawn when it comes.
//! Without a card to paint with, it says so and passes:
//! `cargo test --release --test page_let_go -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

const FPS: u32 = 20;

fn film(scene: &str, let_go: &str) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{scene}-{}-{let_go}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/{scene}.plm"));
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
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_LET_GO", let_go);
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "6", "--fps", &FPS.to_string(), "--mouse", "emit:open@500 emit:close@1500 emit:open@4500"]);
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
fn a_page_opened_closed_and_opened_again_is_drawn_as_one_never_left_out() {
    opened_closed_and_opened_again("page-let-go");
}

/// The same, with the page one of a `pages`, which slides in and out (#194).
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_page_of_pages_is_let_go_too() {
    opened_closed_and_opened_again("page-let-go-pages");
}

fn opened_closed_and_opened_again(scene: &str) {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let (said, paged) = film(scene, "on");
    let (said_off, kept) = film(scene, "off");
    assert_eq!(said.matches("a page opened").count(), 2, "the page was not read in twice: {said}");
    assert!(said.contains("a page let go"), "the page was not let go: {said}");
    assert!(!said_off.contains("a page opened"), "PLEAMAR_LET_GO=off left the page out: {said_off}");
    assert_eq!(paged.len(), kept.len());
    // Right after each opening the page may still be missing, while its reading is on its way: a
    // film makes frames faster than the clock it films (a millisecond each here), so a reading of a
    // few milliseconds is many frames of it. Only there, and only until it comes, never after.
    let differ: Vec<usize> = (0..paged.len()).filter(|&k| paged[k] != kept[k]).collect();
    let opened = [500u32 * FPS / 1000, 4500 * FPS / 1000];
    for &k in &differ {
        let from = opened.iter().copied().filter(|&o| o as usize <= k).max();
        let Some(from) = from else { panic!("frame {k} differs before the page opened: {differ:?}") };
        assert!((from as usize + 1..=k).all(|j| differ.contains(&j)), "frame {k} differs after the page had come: {differ:?}");
        assert!(k < from as usize + 2 * FPS as usize, "the page took more than 2 s of film to come: {differ:?}");
    }
    // And the page is there, its rows and its fact as the logic said them while it was closed.
    let last = paged.last().unwrap();
    let s = last.width() as f32 / 300.0;
    let px = |x: f32, y: f32| last.get_pixel((x * s) as u32, (y * s) as u32).0;
    assert!(px(150.0, 20.0)[2] > 120, "the page's first row is drawn");
    assert!(px(150.0, 170.0)[0] > 200 && px(150.0, 170.0)[1] < 60, "its fact said while it was closed is drawn");
}
