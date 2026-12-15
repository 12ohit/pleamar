//! What each mounted unit costs its scene (`src/cost.rs`, `docs/design-units.md` 11): `--check` says what
//! one instance of each holds; filmed (`--film`, a virtual clock), `cost 1s json` over the socket says
//! that the unit whose spin never rests keeps the window going round and the one that rests does not.
//! The film needs a card (software Vulkan on a machine without one): `cargo test --release --test
//! unit_cost -- --ignored`; the `--check` part runs always.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn has_card() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

/// The program, with a home and a sockets folder of its own: nothing of the person's is read or written.
fn pleamar(home: &Path) -> Command {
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
        .env("XDG_RUNTIME_DIR", sockets(home))
        .env("PLEAMAR_SOCKETS", sockets(home))
        .env("PLEAMAR_SCENE_CACHE", "off")
        .env("PLEAMAR_NO_SKILL_REFRESH", "1");
    c
}

/// Where the scene listens: a short path (a socket's has a limit, which the target's folder may pass),
/// in the session's runtime folder when there is one.
fn sockets(home: &Path) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    base.join(home.file_name().unwrap())
}

fn home(name: &str) -> PathBuf {
    let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in [".config", ".cache", ".local/share", ".local/state", "frames"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::create_dir_all(sockets(&dir)).unwrap();
    dir
}

fn scene() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/unit_cost.plm")
}

#[test]
fn check_says_what_each_unit_holds() {
    let dir = home("unit-cost-check");
    let done = pleamar(&dir).arg("--check").arg(scene()).output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let _ = std::fs::remove_dir_all(sockets(&dir));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done.status.success(), "{out}{}", String::from_utf8_lossy(&done.stderr));
    let line = |name: &str| out.lines().find(|l| l.starts_with(&format!("cost   · {name} "))).unwrap_or_else(|| panic!("no cost line for {name}: {out}")).to_owned();
    let spin = line("Spinner");
    assert!(spin.contains("cost_spin.plm") && spin.contains("(1 moving by itself)") && spin.contains("KB each") && spin.ends_with("· 1 site"), "{spin}");
    let still = line("Still");
    assert!(!still.contains("moving by itself") && still.contains("instructions") && still.contains("cost_still.plm"), "{still}");
    // A unit checked alone says it too.
    let alone = home("unit-cost-alone");
    let done = pleamar(&alone).arg("--check").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/units/cost_spin.plm")).output().expect("pleamar runs");
    let out = String::from_utf8_lossy(&done.stdout);
    let _ = std::fs::remove_dir_all(sockets(&alone));
    let _ = std::fs::remove_dir_all(&alone);
    assert!(out.lines().any(|l| l.starts_with("cost   · Piece: ") && l.contains("(1 moving by itself)")), "{out}");
}

struct Running {
    dir: PathBuf,
    child: Child,
}

impl Running {
    fn say(&self, line: &str) -> String {
        let done = pleamar(&self.dir).args(["--say", "unit_cost", line]).output().expect("--say runs");
        String::from_utf8_lossy(&done.stdout).trim().to_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.say("quit");
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(sockets(&self.dir));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
#[ignore = "films with a graphics card (software Vulkan on a machine without one); run with --ignored"]
fn the_unit_that_never_rests_keeps_the_window_going() {
    if !has_card() {
        eprintln!("no graphics card: not filmed");
        return;
    }
    let dir = home("unit-cost-film");
    let child = pleamar(&dir).arg("--scene").arg(scene()).arg("--film").arg(dir.join("frames")).args(["--no-hud", "--seconds", "400", "--fps", "30"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("pleamar runs");
    let run = Running { dir, child };
    let until = Instant::now() + Duration::from_secs(60);
    // (The socket answers `hello` before the render is up; `cost` is the render's to answer.)
    while !run.say("cost stop").starts_with("not measuring") {
        assert!(Instant::now() < until, "the render never answered");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(run.say("cost soon").starts_with('?'), "a word it does not know is said back");
    // Not measuring: `cost` starts; asked again, it says what it saw since, as text.
    assert!(run.say("cost").starts_with("measuring"));
    std::thread::sleep(Duration::from_millis(500));
    let text = run.say("cost");
    assert!(text.starts_with("cost · ") && text.contains("\nSpinner (") && text.contains("kept the window going"), "{text}");
    let got: serde_json::Value = serde_json::from_str(&run.say("cost 1s json")).expect("json");
    assert!(got["rounds"].as_u64().unwrap() > 5, "{got}");
    let unit = |name: &str| got["units"].as_array().unwrap().iter().find(|u| u["name"] == name).unwrap_or_else(|| panic!("no {name}: {got}")).clone();
    let (spin, still) = (unit("Spinner"), unit("Still"));
    assert_eq!((spin["instances"].as_u64(), still["instances"].as_u64()), (Some(1), Some(1)), "{got}");
    assert!(spin["path"].as_str().unwrap().ends_with("cost_spin.plm"), "{spin}");
    assert!(spin["awake_per_s"].as_f64().unwrap() > 10.0, "the spin keeps it going: {spin}");
    assert_eq!(still["awake_per_s"].as_f64(), Some(0.0), "{still}");
    assert!(spin["behaviors"].as_u64().unwrap() > 5 && spin["ms_frame"].as_f64().unwrap() > 0.0, "{spin}");
    assert_eq!(spin["holds"]["by_itself"].as_u64(), Some(1), "{spin}");
    assert!(spin["drawn"].as_u64().unwrap() > 0, "its instructions were put together: {spin}");
    // Stopped: the next `cost` starts again.
    assert!(run.say("cost").starts_with("measuring"));
    assert!(run.say("cost stop").starts_with("cost · "));
}
