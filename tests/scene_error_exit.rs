//! A scene that does not compile says why and ends with 1, every time. The card is made on a
//! thread of its own while the scene is read (`gpu::Early`); the error used to end the process
//! with `process::exit`, whose exit handlers take NVIDIA's driver down while that thread is still
//! inside it: a segfault, `corrupted size vs. prev_size`, `double free`, or a process that hung,
//! instead of the error (ola's window, with an `include` of a file that was gone). Fast, and
//! without a card it still checks the error and the code.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn a_scene_that_does_not_compile_ends_with_its_error() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scene-error-exit-{}", std::process::id()));
    let home = dir.join("home");
    for d in [".config", ".cache", ".local/share", ".local/state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let scene = dir.join("missing-include.plm");
    std::fs::write(&scene, "surface { width: 200; height: 100 }\ncolumn { include \"gone.plm\" }\n").unwrap();
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    // The race is one of timing: a few runs, each a fraction of a second.
    for run in 0..6 {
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
            .env("PLEAMAR_NO_PORTAL", "1")
            .env("PLEAMAR_NO_SKILL_REFRESH", "1")
            .env("PLEAMAR_SCENES_KEPT", "0");
        c.arg("--scene").arg(&scene).arg("--film").arg(&frames).args(["--no-hud", "--no-permissions", "--seconds", "1"]);
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().expect("pleamar runs");
        let t = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break Some(s);
            }
            if t.elapsed() > Duration::from_secs(30) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        let status = status.unwrap_or_else(|| panic!("run {run}: it hung on its way out\nstderr: {err}"));
        assert!(err.contains("cannot find 'gone.plm'"), "run {run}: the error is said\nstderr: {err}");
        assert_eq!(status.code(), Some(1), "run {run}: it ends with 1, not killed by a signal ({status})\nstderr: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
