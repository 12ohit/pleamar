//! The shell layer end to end, with no window: a live document made and let run on its own thread loop, what its page
//! asks of the system and of the network, and the checks both scripting languages go through.

use super::sys::{Post, Wanted};
use super::{Grant, manifest};
use crate::html_js::live::{Awake, Cfg, Clock, EventKind, Geometry, Msg, Shared, run};
use crate::html_js::Limits;
use crate::scene::Permissions;
use blitz_dom::FontContext;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

fn perms(services: &[&str], commands: &[&str], hosts: &[&str]) -> Permissions {
    let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Permissions { commands: v(commands), services: v(services), hosts: v(hosts), env: Vec::new() }
}

fn grant(p: Permissions, system: bool) -> Grant {
    Grant { owner: "shelltest".into(), permissions: p, system, view: "ui".into(), copy: 0, screen_name: String::new() }
}

/// A page made, run for `ms` on the real clock (what comes back from threads is delivered meanwhile), and what it
/// emitted: `(name, data)` in order.
fn page(html: &str, g: Grant, dry: bool, ms: u64) -> (Vec<(String, serde_json::Value)>, Arc<Shared>, Vec<String>) {
    let dir = std::env::temp_dir();
    let mut cfg = Cfg { name: "ui".into(), text: html.to_owned(), dir, clear: false, system: g.system, fonts: FontContext::default(), limits: Limits::for_view(g.system), grant: g, dry };
    cfg.limits.task = Duration::from_secs(5);
    let sh = Shared::new("ui", Box::new(|| {}));
    let (tx, rx) = channel::<Msg>();
    *sh.inbox.lock().unwrap() = Some(tx.clone());
    let t0 = Instant::now();
    let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
    let mut a = Awake::boot(&cfg, &sh, Geometry { width: 320, height: 0, scale: 1.0 }, clock, false).expect("the page boots");
    let quit: Sender<Msg> = tx;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        let _ = quit.send(Msg::Quit);
    });
    a.settle();
    run(&mut a, &rx, false);
    let events = sh.out().events.iter().filter(|e| e.kind == EventKind::Script).map(|e| (e.name.clone(), e.data.clone())).collect();
    let errors = sh.out().logs.iter().filter(|l| l.0 == crate::html_js::LogLevel::Error).map(|l| l.1.clone()).collect();
    drop(a);
    (events, sh, errors)
}

fn emitted(events: &[(String, serde_json::Value)], name: &str) -> serde_json::Value {
    events.iter().find(|e| e.0 == name).map(|e| e.1.clone()).unwrap_or(serde_json::Value::Null)
}

// ---- one table, one comparison: Luau and the page ----

/// The services of the table (`platform::start_service`'s names, and the commands and questions its docs list).
const SERVICES: &[&str] = &[
    "clock", "clock.seconds", "microphone", "apps", "audio", "audio.level", "battery", "brightness", "network", "bluetooth", "media", "notifications", "polkit",
    "notification_history", "tray", "thumbnails", "video", "gamepad", "workspaces", "window", "files:x.json", "stream", "camera", "screen", "clipboard", "sound", "say",
    // What is commanded or asked of them.
    "audio.volume", "audio.mute", "workspaces.focus", "window.close", "apps.launch", "media.toggle", "brightness.set", "network.connect", "bluetooth.connect",
    "tray.menu", "tray.activate", "clipboard.set", "clipboard.image.save", "clipboard.image", "files.write", "files.read", "thumbnails.want", "thumbnails.live", "notifications.dismiss", "microphone.open",
];

/// A refusal in Luau and in a page, for every service of the table, every verb and a few permission sets: the same
/// words. (What would be allowed is not run: it would reach the real system.)
#[test]
fn every_service_of_the_table_is_refused_alike_in_luau_and_in_a_page() {
    use crate::logic::Script;
    use crate::logic_luau::LuauScript;
    use crate::scene::{Event, ToRender};
    let sets: &[(&str, Permissions)] = &[
        ("none", perms(&[], &[], &[])),
        ("audio", perms(&["audio"], &[], &[])),
        ("clock files", perms(&["clock", "files:x.json", "battery.*"], &["date"], &[])),
        ("star", perms(&["audio.*", "say:bar", "workspaces"], &["node tools/usage.js"], &[])),
    ];
    let mut checked = 0;
    for (label, p) in sets {
        // What both sides are asked: (label, Luau, JavaScript).
        let mut cases: Vec<(String, String, String)> = Vec::new();
        for name in SERVICES {
            let key = |verb: &str| format!("{name}@{verb}");
            if *name != "say" {
                if crate::permissions::service_refused(p, name, false).is_some() {
                    cases.push((key("watch"), format!("sys.watch(\"{name}\", function() end)"), format!("pleamar.sys.watch(\"{name}\", function() {{}})")));
                    cases.push((key("ask"), format!("sys.ask(\"{name}\")"), format!("pleamar.sys.ask(\"{name}\")")));
                }
                if crate::permissions::service_refused(p, name, true).is_some() && !name.starts_with("terminal.") {
                    cases.push((key("call"), format!("sys.call(\"{name}\", 1)"), format!("pleamar.sys.call(\"{name}\", 1)")));
                }
            }
        }
        for scene in ["bar", "toasts"] {
            if crate::permissions::say_refused(&p.services, scene).is_some() {
                cases.push((format!("say:{scene}@call"), format!("sys.call(\"say\", \"{scene}\", \"emit x\")"), format!("pleamar.sys.call(\"say\", \"{scene}\", \"emit x\")")));
            }
        }
        for (cmd, args) in [("date", vec!["+%H"]), ("node", vec!["-e", "1"]), ("node", vec!["tools/usage.js"]), ("sh", vec!["-c", "true"])] {
            let list: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            if crate::permissions::command_refused(&p.commands, cmd, &list).is_some() {
                let lua_args = format!("{{{}}}", args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(", "));
                let js_args = format!("[{}]", args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(", "));
                let tag = format!("{cmd} {}", args.join(" "));
                cases.push((format!("{tag}@run"), format!("run(\"{cmd}\", {lua_args}, function() end)"), format!("pleamar.run(\"{cmd}\", {js_args})")));
                cases.push((format!("{tag}@spawn"), format!("spawn(\"{cmd}\", {lua_args}, function() end)"), format!("pleamar.spawn(\"{cmd}\", {js_args}, function() {{}})")));
            }
        }
        // An environment variable that decides which code runs.
        cases.push(("env@run".into(), "run(\"date\", {}, function() end, { env = { LD_PRELOAD = \"x\" } })".into(), "pleamar.run(\"date\", [], { env: { LD_PRELOAD: \"x\" } })".into()));
        if cases.is_empty() {
            continue;
        }

        // ---- Luau ----
        let dir = std::env::temp_dir().join(format!("pleamar-parity-{}-{}", std::process::id(), label.replace(' ', "_")));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let quote = |l: &[String]| l.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(", ");
        let mut block = Vec::new();
        if !p.commands.is_empty() {
            block.push(format!("run: {}", quote(&p.commands)));
        }
        if !p.services.is_empty() {
            block.push(format!("services: {}", quote(&p.services)));
        }
        let (scene, logic) = (dir.join("walk.plm"), dir.join("walk.luau"));
        std::fs::write(&scene, format!("scene Walk {{\n    surface {{ size: 10, 10 }}\n    permissions {{ {} }}\n    text out = \"\"\n}}\n", block.join("; "))).unwrap();
        let mut src = String::from("local out = {}\nlocal function t(label, f)\n    local ok, e = pcall(f)\n    table.insert(out, label .. \"|\" .. (ok and \"ok\" or tostring(e)))\nend\n");
        for (l, lua, _) in &cases {
            src.push_str(&format!("t({l:?}, function() {lua} end)\n"));
        }
        src.push_str("text.out = table.concat(out, \"\\1\")\n");
        std::fs::write(&logic, src).unwrap();
        let (tx, rx) = channel();
        let (to_logic, _) = channel();
        let blocked = Arc::default();
        let mut s = LuauScript::new(&scene.to_string_lossy(), &logic.to_string_lossy(), tx.clone(), to_logic, Arc::clone(&blocked));
        s.scene();
        s.on_event(Event::ReloadLogic, &mut crate::logic::Context::for_plugin(tx, blocked));
        let luau: Vec<String> = rx.try_iter().filter_map(|m| if let ToRender::Text(k, v) = m { (k == "out").then_some(v) } else { None }).last().expect("the logic wrote its answers").split('\u{1}').map(|l| l.split("\nstack traceback").next().unwrap_or(l).to_owned()).collect();
        let _ = std::fs::remove_dir_all(&dir);

        // ---- the page ----
        let mut js = String::from("const out = []; const later = [];\nconst t = (l, f) => { try { f(); out.push(l + '|ok'); } catch (e) { out.push(l + '|' + e.message); } };\nconst ta = (l, f) => { try { const r = f(); if (r && r.then) later.push(r.then(() => out.push(l + '|ok'), (e) => out.push(l + '|' + e.message))); else out.push(l + '|ok'); } catch (e) { out.push(l + '|' + e.message); } };\n");
        for (l, _, j) in &cases {
            js.push_str(&format!("ta({l:?}, () => {j});\n"));
        }
        js.push_str("Promise.all(later).then(() => pleamar.emit('walk', out));\n");
        let html = format!("<body><script>{js}</script></body>");
        let (events, _sh, errors) = page(&html, grant(p.clone(), true), false, 500);
        assert!(errors.is_empty(), "{label}: {errors:?}");
        let theirs: Vec<String> = emitted(&events, "walk").as_array().expect("the page answered").iter().map(|v| v.as_str().unwrap().to_owned()).collect();

        assert_eq!(luau.len(), cases.len(), "{label}: Luau answered {} of {}", luau.len(), cases.len());
        assert_eq!(theirs.len(), cases.len(), "{label}: the page answered {} of {}", theirs.len(), cases.len());
        for line in &luau {
            let (key, said) = line.split_once('|').unwrap();
            let js_line = theirs.iter().find(|t| t.starts_with(&format!("{key}|"))).unwrap_or_else(|| panic!("{label}: the page did not answer {key}"));
            let js_said = &js_line[key.len() + 1..];
            assert_ne!(said, "ok", "{label}: {key} was allowed in Luau");
            assert!(said.contains(js_said), "{label}: {key}\n  Luau: {said}\n  page: {js_said}");
            assert!(js_said.contains("gives no permission to") || js_said.contains("is allowed only as"), "{label}: {key}: {js_said}");
            checked += 1;
        }
    }
    println!("walked {checked} refusals, the same in both");
    assert!(checked > 150, "the walk covered too little: {checked}");
}

/// The names the walk uses are the table's: every name `start_service` knows is in the list, so a service added there
/// is walked here too (the test fails until it is).
#[test]
fn the_walk_lists_every_service_the_platform_starts() {
    let src = include_str!("../../platform/mod.rs");
    let start = src.find("fn start_service").expect("start_service");
    let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
    let mut names = std::collections::BTreeSet::new();
    for line in body.lines().filter(|l| l.contains("=>") || l.contains("name ==") || l.contains("matches!(name")) {
        let mut rest = line;
        while let Some(i) = rest.find('"') {
            let after = &rest[i + 1..];
            let Some(j) = after.find('"') else { break };
            names.insert(after[..j].to_owned());
            rest = &after[j + 1..];
        }
    }
    // `files:` is a prefix; the others are names.
    names.remove("files:");
    names.remove("apps");
    names.insert("apps".into());
    for n in names.iter().filter(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '_')) {
        assert!(SERVICES.contains(&n.as_str()), "the service «{n}» is in platform::start_service but not in the walk: add it to SERVICES");
    }
}

#[test]
fn a_page_that_is_not_system_is_refused_with_the_line_it_lacks() {
    let html = "<body><script>try { pleamar.sys.call('audio.volume', 0.5); } catch (e) { pleamar.emit('said', e.message); }\
        pleamar.run('date', []).catch((e) => pleamar.emit('run', e.message));</script></body>";
    // The scene gave it everything, but the image does not say `system`.
    let (events, _, errors) = page(html, grant(perms(&["audio.*"], &["date"], &[]), false), false, 200);
    assert!(errors.is_empty(), "{errors:?}");
    let said = emitted(&events, "said");
    let said = said.as_str().unwrap();
    assert!(said.contains("the scene gives no permission to ask the system for 'audio.volume'"), "{said}");
    assert!(said.contains("not `system`") && said.contains("html from … live system"), "{said}");
    assert!(emitted(&events, "run").as_str().unwrap().contains("not `system`"));
}

#[test]
fn a_system_page_runs_a_declared_program_and_hears_each_line_of_a_long_one() {
    let html = "<body><script>\
        pleamar.run('echo', ['hello', 'from a page']).then((r) => pleamar.emit('ran', r));\
        const lines = [];\
        pleamar.spawn('sh', ['-c', 'echo one; echo two; exit 3'], (l) => lines.push(l), (code) => pleamar.emit('spawned', { lines, code }));\
        </script></body>";
    // `sh` is declared with its `-c`, as an interpreter is with its script.
    let (events, _, errors) = page(html, grant(perms(&[], &["echo", "sh -c"], &[]), true), false, 800);
    assert!(errors.is_empty(), "{errors:?}");
    let ran = emitted(&events, "ran");
    assert_eq!(ran["out"], "hello from a page");
    assert_eq!(ran["code"], 0);
    let spawned = emitted(&events, "spawned");
    assert_eq!(spawned["lines"], serde_json::json!(["one", "two"]));
    assert_eq!(spawned["code"], 3);
}

#[test]
fn a_page_hears_a_service_it_watches() {
    // `clock` is answered without calling anyone: it works anywhere.
    let html = "<body><script>pleamar.sys.watch('clock', (c) => pleamar.emit('clock', c));\
        pleamar.sys.ask('env', 'PLEAMAR_SHELL_TEST').then((v) => pleamar.emit('env', v));</script></body>";
    // SAFETY: a test of its own variable, set before the page's threads read it.
    unsafe { std::env::set_var("PLEAMAR_SHELL_TEST", "yes") };
    let (events, _, errors) = page(html, grant(perms(&["clock", "env"], &[], &[]), true), false, 600);
    assert!(errors.is_empty(), "{errors:?}");
    let c = emitted(&events, "clock");
    assert!(c["hour"].is_number() && c["time"].is_string(), "{c}");
    assert_eq!(emitted(&events, "env"), "yes");
}

#[test]
fn in_a_check_the_system_is_asked_and_nothing_is_done() {
    let html = "<body><script>pleamar.sys.call('audio.volume', 0.1); pleamar.run('rm', ['-rf', '/tmp/never']).then((r) => pleamar.emit('r', r));</script></body>";
    let wanted = Wanted::default();
    let _ = &wanted;
    let (events, sh, errors) = page(html, grant(perms(&["audio.volume"], &["rm"], &[]), true), true, 300);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(emitted(&events, "r")["code"], 0);
    let asked = sh.wanted.list.lock().unwrap().clone();
    assert_eq!(asked, ["call audio.volume", "run rm"]);
}

// ---- the network, against servers of the test's own ----

/// A server that answers each connection with `handler(request head, stream)` and goes away when dropped.
struct Server {
    port: u16,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Server {
    fn start(handler: impl Fn(String, TcpStream) + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (flag, handler) = (stop.clone(), Arc::new(handler));
        std::thread::spawn(move || {
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let h = handler.clone();
                        std::thread::spawn(move || {
                            let mut r = BufReader::new(s.try_clone().unwrap());
                            let mut head = String::new();
                            loop {
                                let mut line = String::new();
                                if r.read_line(&mut line).unwrap_or(0) == 0 {
                                    break;
                                }
                                head.push_str(&line);
                                if line == "\r\n" {
                                    break;
                                }
                            }
                            // A body that was announced is read, so the answer does not race it.
                            if let Some(n) = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))) {
                                let mut body = vec![0u8; n];
                                let _ = r.read_exact(&mut body);
                                head.push_str(&String::from_utf8_lossy(&body));
                            }
                            h(head, s);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Server { port, stop }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn answer(mut s: TcpStream, status: &str, headers: &str, body: &str) {
    let _ = write!(s, "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

#[test]
fn fetch_and_xhr_reach_a_granted_host_and_only_that_one() {
    let server = Server::start(|head, s| {
        if head.starts_with("POST /echo") {
            let body = head.rsplit("\r\n\r\n").next().unwrap_or("").to_owned();
            answer(s, "201 Created", "Content-Type: text/plain\r\nX-Seen: yes\r\n", &format!("got {body}"));
        } else {
            answer(s, "200 OK", "Content-Type: application/json\r\n", "{\"n\": 7, \"name\": \"café\"}");
        }
    });
    let p = server.port;
    let html = format!(
        "<body><script>\
        fetch('http://127.0.0.1:{p}/data').then((r) => r.json()).then((j) => pleamar.emit('json', j));\
        fetch('http://127.0.0.1:{p}/echo', {{ method: 'POST', body: 'hi there', headers: {{ 'Content-Type': 'text/plain' }} }}).then(async (r) => pleamar.emit('post', {{ status: r.status, ok: r.ok, seen: r.headers.get('x-seen'), text: await r.text() }}));\
        const x = new XMLHttpRequest(); x.open('GET', 'http://127.0.0.1:{p}/data'); x.responseType = 'json'; x.onload = () => pleamar.emit('xhr', {{ status: x.status, n: x.response.n }}); x.send();\
        fetch('http://example.invalid/never').catch((e) => pleamar.emit('refused', e.message));\
        </script></body>"
    );
    let (events, sh, errors) = page(&html, grant(perms(&[], &[], &["127.0.0.1"]), true), false, 1200);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(emitted(&events, "json"), serde_json::json!({ "n": 7, "name": "café" }));
    assert_eq!(emitted(&events, "post"), serde_json::json!({ "status": 201, "ok": true, "seen": "yes", "text": "got hi there" }));
    assert_eq!(emitted(&events, "xhr"), serde_json::json!({ "status": 200, "n": 7 }));
    let refused = emitted(&events, "refused");
    assert!(refused.as_str().unwrap().contains("no permission to reach example.invalid"), "{refused}");
    drop(sh);
}

#[test]
fn without_a_grant_the_network_is_closed_and_the_refusal_is_listed() {
    let server = Server::start(|_, s| answer(s, "200 OK", "", "no"));
    let html = format!("<body><script>fetch('http://127.0.0.1:{}/').then(() => pleamar.emit('got', 1), (e) => pleamar.emit('refused', e.message));</script></body>", server.port);
    let (events, _, _) = page(&html, grant(perms(&[], &[], &[]), true), false, 400);
    assert!(emitted(&events, "refused").as_str().unwrap().contains("no permission to reach 127.0.0.1"));
    assert!(emitted(&events, "got").is_null());
}

#[test]
fn a_granted_host_cannot_send_the_page_to_one_that_is_not() {
    let other = Server::start(|_, s| answer(s, "200 OK", "", "secret"));
    let op = other.port;
    let first = Server::start(move |_, mut s| {
        let _ = write!(s, "HTTP/1.1 302 Found\r\nLocation: http://localhost:{op}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    let html = format!("<body><script>fetch('http://127.0.0.1:{}/').then((r) => pleamar.emit('got', r.status), (e) => pleamar.emit('refused', e.message));</script></body>", first.port);
    // Only 127.0.0.1 is granted: the redirect goes to `localhost`.
    let (events, _, _) = page(&html, grant(perms(&[], &[], &["127.0.0.1"]), true), false, 600);
    assert!(emitted(&events, "refused").as_str().unwrap().contains("no permission to reach localhost"), "{events:?}");
}

#[test]
fn any_host_is_granted_by_a_star_and_a_port_by_naming_it() {
    let server = Server::start(|_, s| answer(s, "200 OK", "", "ok"));
    let p = server.port;
    let ok = format!("<body><script>fetch('http://127.0.0.1:{p}/').then((r) => r.text()).then((t) => pleamar.emit('t', t));</script></body>");
    let exact = format!("127.0.0.1:{p}");
    for hosts in [vec!["*"], vec![exact.as_str()], vec!["127.0.0.1:*"]] {
        let (events, _, _) = page(&ok, grant(perms(&[], &[], &hosts), true), false, 500);
        assert_eq!(emitted(&events, "t"), "ok", "{hosts:?}");
    }
    let (events, _, _) = page(&ok, grant(perms(&[], &[], &["127.0.0.1:1"]), true), false, 400);
    assert!(emitted(&events, "t").is_null(), "another port is another grant");
}

#[test]
fn a_page_reads_its_own_folder_with_fetch_and_nothing_above_it() {
    let dir = std::env::temp_dir().join(format!("pleamar-fetchfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("site")).unwrap();
    std::fs::write(dir.join("site/data.json"), "{\"a\":1}").unwrap();
    std::fs::write(dir.join("secret.txt"), "no").unwrap();
    std::fs::write(dir.join("site/index.html"), "<body><script>\
        fetch('data.json').then((r) => r.json()).then((j) => pleamar.emit('mine', j));\
        fetch('../secret.txt').catch((e) => pleamar.emit('above', e.message));</script></body>").unwrap();
    let g = grant(perms(&[], &[], &[]), true);
    let mut cfg = Cfg { name: "ui".into(), text: dir.join("site/index.html").to_string_lossy().into_owned(), dir: dir.join("site"), clear: false, system: true, fonts: FontContext::default(), limits: Limits::for_view(true), grant: g, dry: false };
    cfg.limits.task = Duration::from_secs(5);
    let sh = Shared::new("ui", Box::new(|| {}));
    let (tx, rx) = channel::<Msg>();
    *sh.inbox.lock().unwrap() = Some(tx.clone());
    let t0 = Instant::now();
    let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
    let mut a = Awake::boot(&cfg, &sh, Geometry { width: 320, height: 0, scale: 1.0 }, clock, false).unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let _ = tx.send(Msg::Quit);
    });
    a.settle();
    run(&mut a, &rx, false);
    let events: Vec<_> = sh.out().events.iter().filter(|e| e.kind == EventKind::Script).map(|e| (e.name.clone(), e.data.clone())).collect();
    assert_eq!(emitted(&events, "mine"), serde_json::json!({ "a": 1 }));
    assert!(emitted(&events, "above").as_str().unwrap().contains("outside the folder"), "{events:?}");
    drop(a);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn event_source_hears_the_events_of_a_stream() {
    let server = Server::start(|_, mut s| {
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
        let _ = write!(s, "data: one\n\nevent: tick\ndata: two\ndata: lines\n\n");
        let _ = s.flush();
        std::thread::sleep(Duration::from_millis(150));
        let _ = write!(s, ": a comment\ndata: three\n\n");
    });
    let html = format!(
        "<body><script>const got = []; const es = new EventSource('http://127.0.0.1:{}/s');\
        es.onmessage = (e) => got.push(e.data); es.addEventListener('tick', (e) => got.push('tick:' + e.data));\
        setTimeout(() => {{ es.close(); pleamar.emit('es', got); }}, 600);</script></body>",
        server.port
    );
    let (events, _, errors) = page(&html, grant(perms(&[], &[], &["127.0.0.1"]), true), false, 1100);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(emitted(&events, "es"), serde_json::json!(["one", "tick:two\nlines", "three"]));
}

#[test]
fn a_web_socket_talks_to_a_granted_host() {
    // A server that echoes every message in capitals and says goodbye when told to close.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(stream).unwrap();
        loop {
            match ws.read() {
                Ok(tungstenite::Message::Text(t)) => ws.send(tungstenite::Message::Text(t.to_uppercase())).unwrap(),
                Ok(tungstenite::Message::Binary(b)) => ws.send(tungstenite::Message::Binary(b.iter().rev().copied().collect())).unwrap(),
                Ok(tungstenite::Message::Close(_)) | Err(_) => break,
                Ok(_) => {}
            }
        }
    });
    let html = format!(
        "<body><script>const got = []; const ws = new WebSocket('ws://127.0.0.1:{port}/');\
        ws.binaryType = 'arraybuffer';\
        ws.onopen = () => {{ pleamar.emit('open', 1); ws.send('hello'); ws.send(new Uint8Array([1, 2, 3])); }};\
        ws.onmessage = (e) => {{ got.push(typeof e.data === 'string' ? e.data : Array.from(new Uint8Array(e.data))); if (got.length === 2) ws.close(1000, 'bye'); }};\
        ws.onerror = (e) => pleamar.emit('wserr', String(e.message || e.type));\
        ws.onclose = (e) => pleamar.emit('ws', {{ got, code: e.code }});</script></body>"
    );
    let (events, sh, errors) = page(&html, grant(perms(&[], &[], &["127.0.0.1"]), true), false, 1500);
    assert!(errors.is_empty(), "{errors:?}");
    let ws = emitted(&events, "ws");
    assert!(!ws.is_null(), "no close: {events:?} {:?}", sh.out().logs);
    assert_eq!(ws["got"], serde_json::json!(["HELLO", [3, 2, 1]]), "{ws}");
    server.join().unwrap();
    // Not granted: the constructor refuses, with the same words.
    let html = "<body><script>try { new WebSocket('ws://127.0.0.1:9/'); } catch (e) { pleamar.emit('refused', e.message); }</script></body>";
    let (events, _, _) = page(html, grant(perms(&[], &[], &[]), true), false, 300);
    assert!(emitted(&events, "refused").as_str().unwrap().contains("no permission to reach 127.0.0.1"));
}

// ---- files the page is made of ----

#[test]
fn the_styles_and_scripts_a_page_names_are_watched_with_it() {
    let dir = std::env::temp_dir().join(format!("pleamar-watched-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.css"), "body { color: #123456 }").unwrap();
    std::fs::write(dir.join("a.js"), "document.title = 'x'").unwrap();
    std::fs::write(dir.join("index.html"), "<link rel=stylesheet href=a.css><body><p>hi</p><script src=a.js></script></body>").unwrap();
    let cfg = Cfg { name: "ui".into(), text: dir.join("index.html").to_string_lossy().into_owned(), dir: dir.clone(), clear: false, system: false, fonts: FontContext::default(), limits: Limits::for_view(false), grant: Grant::default(), dry: false };
    let sh = Shared::new("ui", Box::new(|| {}));
    let t0 = Instant::now();
    let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
    let a = Awake::boot(&cfg, &sh, Geometry { width: 320, height: 0, scale: 1.0 }, clock, false).unwrap();
    let watched: Vec<String> = sh.out().watched.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert!(watched.contains(&"index.html".to_owned()) && watched.contains(&"a.css".to_owned()) && watched.contains(&"a.js".to_owned()), "{watched:?}");
    drop(a);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_scene_a_page_means_compiles() {
    let html = r#"<!doctype html>
<meta name="pleamar-surface" content="size: 320, full; anchor: left; level: top; reserve: 320">
<meta name="pleamar-permissions" content='services: "audio", "audio.volume"; run: "date"; hosts: "api.example.com"'>
<meta name="pleamar-view" content="transparent">
<body>hi</body>"#;
    let dir = std::env::temp_dir().join(format!("pleamar-manifest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("lateral.html"), html).unwrap();
    let m = manifest::read(&dir.join("lateral.html").to_string_lossy()).unwrap();
    let plm = dir.join("lateral.plm");
    std::fs::write(&plm, manifest::scene_text(&m)).unwrap();
    let scene = crate::scenes::from_file::read(&plm.to_string_lossy()).unwrap_or_else(|e| panic!("{e}\n{}", manifest::scene_text(&m)));
    assert_eq!(scene.permissions.services, ["audio", "audio.volume"]);
    assert_eq!(scene.permissions.hosts, ["api.example.com"]);
    let (src, _) = scene.images.iter().find(|(s, _)| matches!(s, crate::scene::ImageSource::Html(..))).expect("the page is an image of the scene");
    let crate::scene::ImageSource::Html(_, _, opts) = src else { unreachable!() };
    assert!(opts.live && opts.system && opts.clear, "{opts:?}");
    assert_eq!(opts.permissions, scene.permissions, "the scene's permissions go with the document");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the page and pleamar's own elements ----

#[test]
fn a_slot_tells_where_it_is_and_again_when_it_moves() {
    let html = "<body style='margin:0'><div style='height:20px'></div><pleamar-slot id='player' style='height:50px'></pleamar-slot>\
        <pleamar-slot id='side' style='display:block;width:100px;height:30px'></pleamar-slot></body>";
    let (_, sh, errors) = page(html, grant(perms(&[], &[], &[]), true), false, 300);
    assert!(errors.is_empty(), "{errors:?}");
    let o = sh.out();
    let told: Vec<&crate::html_js::live::LiveEvent> = o.events.iter().filter(|e| e.name == "slots").collect();
    assert_eq!(told.len(), 1, "told once: {told:?}");
    assert_eq!(told[0].kind, EventKind::Status);
    let slots = told[0].data.as_array().unwrap();
    let find = |id: &str| slots.iter().find(|s| s["id"] == id).unwrap_or_else(|| panic!("no slot {id}: {slots:?}"));
    assert_eq!((find("player")["y"].as_f64().unwrap(), find("player")["height"].as_f64().unwrap(), find("player")["width"].as_f64().unwrap()), (20.0, 50.0, 320.0));
    assert_eq!((find("side")["y"].as_f64().unwrap(), find("side")["width"].as_f64().unwrap()), (70.0, 100.0));
}

/// A window's live picture (`thumbnails:7`) is a picture of the page for a `system` page that may use the service.
#[cfg(target_os = "linux")]
#[test]
fn a_window_picture_is_named_by_its_src() {
    crate::platform::put_thumbnail_frame(7_000_007, 8, 6, [0, 0, 255, 255]); // blue, green, red, alpha: red
    let html = "<body style='margin:0;background:#fff'><img src='thumbnails:7000007?1' style='display:block;width:40px;height:30px'></body>";
    let pixel_at_img = |services: &[&str]| {
        let (_, sh, errors) = page(html, grant(perms(services, &[], &[]), true), false, 500);
        assert!(errors.is_empty(), "{errors:?}");
        let o = sh.out();
        let p = o.painted.as_ref().expect("painted");
        let (_, (w, _), rgba) = &p.pixels[0];
        let i = ((15 * w + 20) * 4) as usize;
        (rgba[i], rgba[i + 1], rgba[i + 2])
    };
    let (r, g, b) = pixel_at_img(&["thumbnails"]);
    assert!(r > 200 && g < 60 && b < 60, "the window's red picture: {r} {g} {b}");
    let (r, g, b) = pixel_at_img(&[]);
    assert!(r > 200 && g > 200 && b > 200, "without the service the picture is not served: {r} {g} {b}");
}

#[test]
fn a_change_to_the_tags_of_a_page_writes_its_scene_again() {
    let dir = std::env::temp_dir().join(format!("pleamar-tags-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: only this test makes a shell's scene, and it points its cache at its own folder before anything reads it.
    unsafe { std::env::set_var("XDG_CACHE_HOME", dir.join("cache")) };
    let page = dir.join("bar.html");
    std::fs::write(&page, "<meta name='pleamar-surface' content='size: 300, full; anchor: left'><body>hi</body>").unwrap();
    let scene = manifest::prepare(&page.to_string_lossy()).unwrap();
    assert!(std::fs::read_to_string(&scene).unwrap().contains("size: 300, full; anchor: left"));
    // A later modification time, whatever the file system's clock grain.
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(&page, "<meta name='pleamar-surface' content='size: 200, full; anchor: right'><body>hi</body>").unwrap();
    let t0 = Instant::now();
    while !std::fs::read_to_string(&scene).unwrap().contains("anchor: right") {
        assert!(t0.elapsed() < Duration::from_secs(4), "the scene was not written again");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// «Rest = 0 % CPU» for the whole example sidebar (its clock, workspaces, volume, battery and buttons): its view thread
/// used next to nothing in the seconds it was left alone. (The services run on their own threads of the platform.)
#[cfg(target_os = "linux")]
#[test]
fn the_example_sidebar_at_rest_uses_no_cpu() {
    fn ticks() -> u64 {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        let f: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split(' ').collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    }
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/html-sidebar/sidebar.html");
    let m = manifest::read(&file.to_string_lossy()).unwrap();
    let used = std::thread::scope(|s| {
        s.spawn(|| {
            let g = Grant { owner: m.name.clone(), permissions: m.permissions.clone(), system: true, view: "ui".into(), copy: 0, screen_name: String::new() };
            let cfg = Cfg { name: "ui".into(), text: file.to_string_lossy().into_owned(), dir: file.parent().unwrap().to_owned(), clear: true, system: true, fonts: FontContext::default(), limits: Limits::for_view(true), grant: g, dry: false };
            let sh = Shared::new("ui", Box::new(|| {}));
            let (tx, rx) = channel::<Msg>();
            *sh.inbox.lock().unwrap() = Some(tx.clone());
            let t0 = Instant::now();
            let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
            let mut a = Awake::boot(&cfg, &sh, Geometry { width: 300, height: 720, scale: 1.0 }, clock, false).expect("boots");
            // Two seconds to start (first paints, the services' first answers), then two seconds alone, counted.
            a.settle();
            let mut phase = |wait: Duration| {
                let quit = tx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    let _ = quit.send(Msg::Quit);
                });
                let before = ticks();
                run(&mut a, &rx, false);
                ticks() - before
            };
            let start = phase(Duration::from_secs(2));
            let alone = phase(Duration::from_secs(2));
            (start, alone)
        })
        .join()
        .unwrap()
    });
    println!("the example sidebar: {} ticks (10 ms each) in its first 2 s, {} in the next 2 s alone", used.0, used.1);
    assert!(used.1 <= 3, "the sidebar left alone used {} ticks in 2 s", used.1);
}

#[allow(dead_code)]
fn _unused(_: Post) {}
