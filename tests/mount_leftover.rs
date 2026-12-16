//! A unit mounted inside a page (`include … while`) stays out of sight with the page.
//!
//! `mount_leftover.plm` is ola's «Needs you» panel boiled down: a card unit chosen by an expression
//! (`mount if(…) of {…}`), in a `for` in a loop of one, in a column with `view:`, in a clip and a group
//! shown while a spring is up, all in a part included while the panel is open or still moving. Folded
//! (`emit step` again), the spring goes to 0, the group hides, and the page falls asleep. The instance
//! of the card lives in the tail of the scene's lists, outside the page's range: its instructions were
//! still walked while those of its host's group (the move, the clip, the opacity) were asleep, so the
//! card was drawn at the window's top-left corner, over everything, until its grace ended (30 s).
//!
//! `mount_reuse.plm`: the same units mounted `while` a fact, shown, hidden until they are let go and shown
//! again (their blocks come from the free list): each fades in whole, by a number the host shares and by a
//! spring of its own.
//!
//! `mount_while.plm`: two pages mounted at the same place, each `while` its tab is chosen, no `show:` around
//! them (ola's settings). The page chosen away stayed attached for its grace and was drawn: over the next page
//! (the engines' page over the account's) and over nothing (all the pieces «lo construido» showed, over the chat).
//!
//! Films: `cargo test --release --test mount_leftover -- --ignored --test-threads=1`.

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

fn film(plm: &str, script: &str, seconds: &str) -> (String, Vec<image::RgbaImage>) {
    film_with(plm, script, seconds, &[])
}

fn film_with(plm: &str, script: &str, seconds: &str, env: &[(&str, &str)]) -> (String, Vec<image::RgbaImage>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mount-leftover-{}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    // (`MOUNT_LEFTOVER_BIN`: another build of pleamar to film with, to see the film fail without the fix.)
    let mut c = Command::new(std::env::var_os("MOUNT_LEFTOVER_BIN").unwrap_or_else(|| env!("CARGO_BIN_EXE_pleamar").into()));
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
        .env("PLEAMAR_READ_AHEAD", "off")
        .env("PLEAMAR_LAZY_CHECK", "1");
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

/// The pixels of the card's red (#ee3322), and the box they are in.
fn card(f: &image::RgbaImage) -> (usize, Option<(u32, u32, u32, u32)>) {
    let (mut n, mut bounds): (usize, Option<(u32, u32, u32, u32)>) = (0, None);
    for (x, y, p) in f.enumerate_pixels() {
        if p[0] > 200 && p[1] < 80 && p[2] < 60 {
            n += 1;
            bounds = Some(bounds.map_or((x, y, x, y), |(a, b, c, d)| (a.min(x), b.min(y), c.max(x), d.max(y))));
        }
    }
    (n, bounds)
}

#[test]
fn the_files_check() {
    for f in ["mount_leftover.plm", "mount_reuse.plm", "mount_while.plm"] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mount-leftover-check-{}", std::process::id()));
        let home = dir.join("home");
        for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let done = Command::new(env!("CARGO_BIN_EXE_pleamar"))
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .arg("--check")
            .arg(tests().join(f))
            .output()
            .expect("pleamar --check runs");
        let _ = std::fs::remove_dir_all(&dir);
        let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        assert!(done.status.success() && said.contains(": ok ·"), "{f}: {said}");
    }
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_card_mounted_in_a_folded_panel_is_not_drawn() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Opened at 0.3 s (the spring is up by 0.7 s), folded at 1.5 s (down by 2 s, the page asleep a
    // moment later), and the film goes on 3 s more: well inside the page's `keep` and the card's grace.
    let (said, f) = film("mount_leftover.plm", "emit:step@300 emit:step@1500", "5");
    assert!(said.lines().any(|l| l.contains("lazy   · attach") && l.contains("instance c_ask")), "the card was never attached: {said}");
    let at = |s: f32| (s * FPS as f32) as usize;
    // Open: the card is drawn inside the panel (10..310 × 20..210).
    let (n, b) = card(&f[at(1.2)]);
    let (x0, y0, x1, y1) = b.unwrap_or_else(|| panic!("the card is not drawn while the panel is open"));
    assert!(n > 3000 && x0 >= 10 && y0 >= 20 && x1 < 310 && y1 < 210, "the card is not in the panel: {n} pixels in {b:?}");
    // Folded, the whole way: nothing of it is drawn, however long the page sleeps.
    let seen: Vec<(usize, usize, Option<(u32, u32, u32, u32)>)> = (at(2.0)..f.len()).map(|k| (k, card(&f[k]).0, card(&f[k]).1)).filter(|(_, n, _)| *n > 0).collect();
    assert!(seen.is_empty(), "the card is still drawn after the panel folded: (frame, pixels, box) {seen:?}");
}

/// A unit mounted `while` a fact, hidden until it is let go and shown again: the block comes from the free
/// list, and what it fades by (the host's `lc_in` it shares, its own `fade`) is whole once it has settled.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_unit_shown_again_from_the_free_list_is_whole() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Open at 0.3 s, shut at 1.5 s (let go 0.5 s after, PLEAMAR_LET_GO_BRANCH_SECS), open at 3.5 s, shut at 4.7 s,
    // open at 6.5 s, to the end.
    let (said, f) = film_with("mount_reuse.plm", "emit:step@300 emit:step@1500 emit:step@3500 emit:step@4700 emit:step@6500", "9", &[("PLEAMAR_LET_GO_BRANCH_SECS", "0.5")]);
    let lines = |w: &str| said.lines().filter(|l| l.contains(w)).count();
    assert_eq!(lines("lazy   · detach slot"), 4, "the units were not let go twice: {said}");
    assert_eq!(lines(", reused)"), 4, "the units did not come back from the free list twice: {said}");
    let at = |s: f32| (s * FPS as f32) as usize;
    // Red: fades by the host's number; green: by its own spring. Each box's middle, as whole as the first time.
    let (red, green) = (|k: usize| *f[k].get_pixel(80, 70), |k: usize| *f[k].get_pixel(240, 70));
    let (r0, g0) = (red(at(1.2)), green(at(1.2)));
    assert!(r0[0] > 200 && g0[1] > 190, "not whole the first time: {r0:?} {g0:?}");
    for (from, to) in [(3.5, 4.6), (6.5, 8.9)] {
        for k in at(from + 1.0)..at(to) {
            assert_eq!((red(k), green(k)), (r0, g0), "frame {k}: not what it was the first time");
        }
    }
    // Shut: nothing of either.
    for k in at(2.5)..at(3.4) {
        assert!(red(k)[0] < 60 && green(k)[1] < 60, "frame {k}: still drawn when shut: {:?} {:?}", red(k), green(k));
    }
}

/// A page mounted `while` its tab is chosen is not drawn once another is: not over the page chosen next, and
/// not over nothing, during the grace it stays attached for.
#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn a_page_chosen_away_is_not_drawn_while_it_waits_to_be_let_go() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    // Red from the start; green at 0.5 s; red again at 1.5 s; no tab at 2.5 s. All inside the grace (30 s).
    let (said, f) = film("mount_while.plm", "emit:step@500 emit:step@1500 emit:step@2500", "3.5");
    assert!(said.lines().any(|l| l.contains("lazy   · attach") && l.contains("instance pg_green")), "green was never attached: {said}");
    assert!(!said.contains("lazy   · detach"), "a page was let go inside its grace: the film shows nothing: {said}");
    let at = |s: f32| (s * FPS as f32) as usize;
    let px = |k: usize| *f[k].get_pixel(80, 70);
    let (red, green, none) = (|p: image::Rgba<u8>| p[0] > 200 && p[1] < 80, |p: image::Rgba<u8>| p[1] > 190 && p[0] < 60, |p: image::Rgba<u8>| p[0] < 30 && p[1] < 30);
    assert!(red(px(at(0.3))), "red is not drawn first: {:?}", px(at(0.3)));
    for k in at(0.8)..at(1.4) { assert!(green(px(k)), "frame {k}: green chosen, {:?} drawn", px(k)); }
    for k in at(1.8)..at(2.4) { assert!(red(px(k)), "frame {k}: red chosen again, {:?} drawn (green over it)", px(k)); }
    for k in at(2.8)..f.len() { assert!(none(px(k)), "frame {k}: no tab chosen, {:?} drawn", px(k)); }
}
