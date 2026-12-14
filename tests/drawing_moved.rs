//! What is kept and only goes somewhere else (gpu.rs, `DrawList::place_again`): not evaluated again, only
//! its places worked out. `tests/drawing_moved.plm` scrolls one of each thing the drawing makes, by whole
//! pixels and by parts of one, and at each scale every frame is also put together whole and compared, bit
//! for bit (`PLEAMAR_CHECK_SHORTCUTS`).
//!
//! Run with: `cargo test --test drawing_moved -- --ignored`.

use std::path::Path;
use std::process::Command;

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

/// That scene at that scale filmed with those switches (`still`: without what asks for every frame whole, a
/// shader that reads the time and a picture that moves): its frames and what was said.
fn film(dir: &Path, zoom: &str, still: bool, switches: &[&str]) -> (Vec<Vec<u8>>, String) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    // (Its shader and its picture, by where they are: the scene at another scale is written apart.)
    let scene = std::fs::read_to_string(tests.join("drawing_moved.plm")).unwrap();
    let scene = scene.replace("\"shaders/", &format!("\"{}/shaders/", tests.display())).replace("\"../", &format!("\"{}/../", tests.display()));
    let scene = scene.lines().filter(|l| !still || !(l.contains("shader glow {") || l.contains("image spin {"))).collect::<Vec<_>>().join("\n");
    let (home, file, frames) = (dir.join("home"), dir.join("moved.plm"), dir.join("frames"));
    let _ = std::fs::remove_dir_all(&frames);
    std::fs::create_dir_all(&frames).unwrap();
    std::fs::create_dir_all(home.join("run")).unwrap();
    std::fs::write(&file, scene.replace("zoom: 1 }", &format!("zoom: {zoom} }}"))).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pleamar"));
    c.env_clear();
    for keep in ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    c.env("HOME", &home)
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PLEAMAR_SOCKETS", home.join("run"))
        .env("PLEAMAR_NO_SKILL_REFRESH", "1")
        .env("PLEAMAR_SCENE_CACHE", "off");
    switches.iter().for_each(|s| _ = c.env(s, "1"));
    c.arg("--scene").arg(&file).arg("--film").arg(&frames).args(["--no-hud", "--seconds", "1.4", "--fps", "20"]);
    let done = c.output().expect("pleamar film runs");
    let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success(), "the film failed:\n{said}");
    let mut names: Vec<_> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    (names.iter().map(|p| std::fs::read(p).unwrap()).collect(), said)
}

#[test]
#[ignore = "films with a graphics card; run with --ignored"]
fn moved_is_what_whole_gives() {
    if !has_card() {
        eprintln!("no graphics card: skipped");
        return;
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("moved-{}", std::process::id()));
    for zoom in ["1", "1.1", "1.25", "2"] {
        let (_, said) = film(&dir, zoom, false, &["PLEAMAR_CHECK_DIRTY", "PLEAMAR_CHECK_SHORTCUTS"]);
        assert!(!said.lines().any(|l| l.starts_with("check")), "a check failed at {zoom}:\n{said}");
    }
    // And painting only where something changed gives what painting it all does.
    let (pieces, whole) = (
        film(&dir, "1.25", true, &["PLEAMAR_FILM_HANDED"]).0,
        film(&dir, "1.25", true, &["PLEAMAR_FILM_HANDED", "PLEAMAR_FULL_REPAINT"]).0,
    );
    assert!(pieces.len() > 20 && pieces.len() == whole.len());
    let differ: Vec<usize> = (0..whole.len()).filter(|k| pieces[*k] != whole[*k]).collect();
    assert!(differ.is_empty(), "painted in pieces, these frames are others: {differ:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
