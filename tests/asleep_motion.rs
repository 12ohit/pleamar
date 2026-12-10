//! The blinks and waves nobody sees sleep (render.rs, `Sleepers`) and wake in the round something
//! comes to see what they move: `tests/asleep_motion.plm` hides two blinks and a wave in a group
//! that a click shows and hides again, over and over, with a blink always seen and another hidden
//! the other way round. Filmed as it is, and with a rule that names every moving property (so none
//! of them can sleep), the frames must be the same, one by one: same waves, same blinks at the
//! same moments (an asleep blink keeps its appointments and its draws of chance).
//!
//! Run with: `cargo test --test asleep_motion -- --ignored` (or `--release`).

use std::path::Path;
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

fn film(all_seen: bool, script: &str) -> Vec<image::RgbaImage> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("asleep-motion-{}-{all_seen}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let mut text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/asleep_motion.plm")).unwrap();
    if all_seen {
        // Named by a rule (that never fires): seen, so never asleep.
        let at = text.rfind('}').unwrap();
        text.insert_str(at, "    fact named = false\n    on change lid + lid2 + lid3 + sway + seen_lid + tilt > 1000 { toggle named }\n");
    }
    let scene = dir.join("asleep_motion.plm");
    std::fs::write(&scene, text).unwrap();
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
        .env("PLEAMAR_CHECK_DIRTY", "1")
        .env("PLEAMAR_CHECK_SHORTCUTS", "1");
    c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "5", "--fps", "30", "--mouse", script]);
    let done = c.output().expect("pleamar film runs");
    let err = String::from_utf8_lossy(&done.stderr).into_owned();
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    assert!(done.status.success(), "the film failed (all seen: {all_seen}):\nstdout: {out}\nstderr: {err}");
    assert!(!err.lines().chain(out.lines()).any(|l| l.starts_with("check")), "a check failed (all seen: {all_seen}):\n{out}\n{err}");
    let mut names: Vec<_> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let imgs = names.iter().map(|p| image::open(p).unwrap().to_rgba8()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    imgs
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn what_wakes_is_where_it_would_have_been() {
    if !has_card() {
        eprintln!("no graphics card: skipped");
        return;
    }
    for script in ["120,60@900 click@1000 click@2500 click@3200 click@4100", "120,60@100 click@300 click@450 click@1290 click@1333 click@1800 click@2010 click@2777 click@2900 click@3500 click@3533 click@4400"] {
        let asleep = film(false, script);
        let seen = film(true, script);
        assert_eq!(asleep.len(), seen.len(), "as many frames");
        assert!(asleep.len() > 100, "a film of five seconds: {} frames", asleep.len());
        let distinct: std::collections::HashSet<&[u8]> = asleep.iter().map(|f| f.as_raw().as_slice()).collect();
        assert!(distinct.len() > 20, "it moves: {} different frames", distinct.len());
        for (k, (a, b)) in asleep.iter().zip(&seen).enumerate() {
            assert!(a == b, "frame {k} differs from the one where nothing sleeps ({script})");
        }
    }
}
