//! First selection of a mounted unit, including a bad candidate and a disk-cached host.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("lazy-unit-{}-{name}", std::process::id()));
        for dir in ["home", "cache", "run"] {
            std::fs::create_dir_all(path.join(dir)).unwrap();
        }
        let fixture = Self(path);
        fixture.write("good.plm", r##"library Good {
    text title = "initial"
    fact lit = false
    event tell ->
    model items max 2 { label: text }
    component Piece() {
        size: 240, 32
        box { from: 0, 0; size: 240, 32; color: if(lit, #11ee44, #bb1122) }
        text title { at: 4, 16; size: 12; color: #000000 }
    }
}"##);
        fixture.write("good.luau", r#"text.title = "piece starts with " .. text.title .. " / " .. tostring(fact.lit) .. " / " .. model.items[1].label
emit("tell")
"#);
        fixture.write("bad.plm", r#"library Bad {
    component Piece() {
        size: 240, 32
        box { from: 0, 0; size: unbound_width, 32 }
    }
}"#);
        fixture.write("host.plm", r##"scene Test {
    surface { size: 330, 100 }
    fact selection = 0
    fact heard = 0
    event before ->
    event first ->
    event second ->
    on before { emit good.tell }
    on first { selection = 1 }
    on second { selection = 2 }
    box { from: 0, 0; size: 330, 100; color: #101010 }
    column { at: 10, 10
        mount selection of {
            1: "good.plm" Piece() as good
            2: "bad.plm" Piece() as bad
        }
    }
}"##);
        fixture.write("host.luau", r#"text["good.title"] = "set by host"
fact["good.lit"] = true
model["good.items"] = {{ label = "host row" }}
on("good.tell", function() fact.heard = fact.heard + 1 end)
"#);
        fixture
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.0.join(name), content).unwrap();
    }

    fn pleamar(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pleamar"));
        command.current_dir(&self.0);
        for var in ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "PLEAMAR_TIMING", "PLEAMAR_SOCKETS", "PLEAMAR_SCENE_CACHE"] {
            command.env_remove(var);
        }
        command.env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("home").join(".config"))
            .env("XDG_DATA_HOME", self.0.join("home").join(".local/share"))
            .env("XDG_STATE_HOME", self.0.join("home").join(".local/state"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("PLEAMAR_READ_AHEAD", "off")
            .env("PLEAMAR_NO_SKILL_REFRESH", "1")
            .env("PLEAMAR_SCENE_CACHE_LOG", "1");
        command
    }

    fn entries(&self, extension: &str) -> usize {
        fn count(path: &Path, extension: &str) -> usize {
            std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| {
                let p = e.path();
                if p.is_dir() {
                    count(&p, extension)
                } else {
                    usize::from(p.extension().is_some_and(|ext| ext == extension))
                }
            }).sum()
        }
        count(&self.0.join("cache"), extension)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn output(result: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr))
}

#[test]
#[ignore = "run through the shared build lock"]
fn full_check_checks_hidden_bodies_but_host_only_keeps_their_interfaces() {
    let fixture = Fixture::new("check");
    let host = fixture.pleamar().args(["--check", "--host-only", "host.plm"]).output().unwrap();
    assert!(host.status.success(), "{}", output(&host));
    assert_eq!(fixture.entries("unit"), 0);
    assert_eq!(fixture.entries("iface"), 2);

    let all = fixture.pleamar().args(["--check", "host.plm"]).output().unwrap();
    assert!(!all.status.success(), "{}", output(&all));
    assert!(output(&all).contains("bad.plm:4:"), "{}", output(&all));
}

#[test]
#[ignore = "films with a graphics card; run through the shared build lock"]
fn first_selection_loads_one_unit_and_keeps_the_live_interface() {
    let fixture = Fixture::new("show");
    let checked = fixture.pleamar().args(["--check", "host.plm", "--host-only"]).output().unwrap();
    assert!(checked.status.success(), "{}", output(&checked));
    let hidden = fixture.pleamar().args(["--scene", "host.plm", "--film", "hidden", "--seconds", "0.5", "--fps", "30"]).output().unwrap();
    let hidden_log = output(&hidden);
    assert!(hidden.status.success(), "{hidden_log}");
    assert!(hidden_log.contains("cache  · host.plm: read from"), "{hidden_log}");
    assert_eq!(fixture.entries("unit"), 0, "{hidden_log}");
    assert!(!hidden_log.contains("piece starts"), "{hidden_log}");
    let shown = fixture.pleamar().args([
        "--scene", "host.plm", "--film", "shown", "--no-hud", "--seconds", "2",
        "--fps", "30", "--mouse", "emit:before@30 emit:first@100 emit:second@1000", "--record", "heard",
    ]).output().unwrap();
    let said = output(&shown);
    assert!(shown.status.success(), "{said}");
    assert_eq!(fixture.entries("unit"), 1, "{said}");
    assert_eq!(said.matches("piece starts with set by host / true / host row").count(), 1, "{said}");
    let heard: Vec<_> = said.lines().filter_map(|line| {
        let (ms, count) = line.split_once('\t')?;
        Some((ms.parse::<f64>().ok()?, count.parse::<f32>().ok()?))
    }).collect();
    assert!(heard.iter().any(|&(ms, count)| ms < 100.0 && count == 1.0), "{said}");
    assert_eq!(heard.last().map(|&(_, count)| count), Some(2.0), "{said}");
    assert_eq!(said.matches("bad.plm:4:").count(), 1, "{said}");
    assert!(said.contains("instance good") && said.contains("instance bad"), "{said}");

    let first = image::open(fixture.0.join("shown/frame-00001.png")).unwrap().to_rgba8();
    let good = image::open(fixture.0.join("shown/frame-00024.png")).unwrap().to_rgba8();
    assert_ne!(first.get_pixel(200, 21), good.get_pixel(200, 21));
    let [r, g, b, _] = good.get_pixel(200, 21).0;
    assert!(g > r && g > b, "the host's fact should light the piece: ({r}, {g}, {b})");
}

#[test]
#[ignore = "films with a graphics card; run through the shared build lock"]
fn editing_a_hidden_body_refreshes_the_interface_without_compiling() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new("hidden-edit");
    let mut film = fixture.pleamar()
        .args(["--scene", "host.plm", "--film", "edit-film", "--no-hud", "--seconds", "20000",
            "--fps", "8"])
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (send, lines) = mpsc::channel();
    let stdout = film.stdout.take().unwrap();
    let stderr = film.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let errors = std::thread::spawn(move || std::io::read_to_string(stderr).unwrap_or_default());

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut log = Vec::new();
    let mut edited = false;
    while let Ok(line) = lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        if line.contains("first frame") && !edited {
            let path = fixture.0.join("good.plm");
            let changed = std::fs::read_to_string(&path).unwrap().replace("#11ee44", "#2277ff");
            std::fs::write(path, changed).unwrap();
            edited = true;
        }
        let refreshed = line.contains("refreshed 1 deferred unit interface");
        log.push(line);
        if refreshed {
            break;
        }
    }
    let _ = film.kill();
    film.wait().unwrap();
    drop(lines);
    reader.join().unwrap();
    let said = format!("{}\n{}", log.join("\n"), errors.join().unwrap());
    assert!(said.contains("refreshed 1 deferred unit interface"), "{said}");
    assert!(!said.contains("piece starts") && !said.contains("lazy   · attach"), "{said}");
    assert_eq!(fixture.entries("unit"), 0, "{said}");
}
