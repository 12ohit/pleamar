//! `--film-server`: many films (stills) of a few scenes for the price of one compile each.
//!
//! A program that films the same big scene over and over —ola's previews: a change's «before» and
//! «after», in light and dark, in several views— paid, film after film, for reading and compiling
//! the whole scene again (seconds, and hundreds of MB, each). This process stays: it compiles each
//! scene once, keeps the last few it compiled (`--keep N`, 3), and for each film asked of it forks
//! a copy of itself that already holds the compiled scene and runs exactly what
//! `pleamar --scene SCENE ARGS…` would run from there on: the same film, the same frames, the same
//! `--describe`. A copy starts no compile, so a film costs only its logic, its card and its frames;
//! several go side by side, each a process of its own, sharing the compiled scene's memory with
//! this one until they write over it.
//!
//! It speaks JSON, a line each way. Asked on its standard input:
//!
//! `{"id": 1, "scene": "/abs/ola.plm", "args": ["--no-hud", "--film", "/abs/out", …],
//!   "cwd": "/abs", "env": {"XDG_DATA_HOME": "/abs/data"}, "out": "/abs/said.txt", "nice": 10}`
//!
//! `args` are what would follow `--scene SCENE` on the command line; `env`, what is added to its
//! environment (this process's own, as it was started, under it); `out`, where what it says (its
//! standard and error output) is written; `nice`, how much lower its priority is. Answered on its
//! standard output, when that film has ended:
//!
//! `{"id": 1, "code": 0, "compiled_ms": 0, "ms": 840, "cpu_ms": 610, "rss_kb": 210000}`
//!
//! (Right after it is asked, `{"id": 1, "pid": 4242}`: the film's process.)
//! (`code`: as the process would have ended; `compiled_ms`: what compiling took for it, 0 when the
//! scene was kept; `rss_kb`: the film's peak, counting what it shares with this one.)
//! A scene is kept while its files (and everything its reading looked at) say the same: one
//! changed on disk is compiled again. One that does not compile is not kept: its film compiles it
//! itself, and says why it does not, as it always did.
//!
//! It ends when its standard input closes, or after `--idle S` seconds (120) with no film asked
//! and none going. `--film-server --probe` says whether this pleamar has it (`pleamar film-server 1`).
//! Unix only (it forks): elsewhere it says so and ends with 2, and a program films as before.

#[cfg(unix)]
pub fn serve(rest: &[String]) -> i32 {
    unix::serve(rest)
}

#[cfg(not(unix))]
pub fn serve(rest: &[String]) -> i32 {
    if rest.iter().any(|a| a == "--probe") {
        println!("pleamar film-server 0 · not on this system");
    } else {
        eprintln!("film-server · not on this system: film each scene with --film");
    }
    2
}

#[cfg(unix)]
mod unix {
    use std::collections::HashMap;
    use std::io::Write;
    use std::os::fd::FromRawFd;
    use std::time::{Duration, Instant};

    const VERSION: u32 = 1;

    struct Kept {
        path: String,
        scene: crate::scene::Scene,
        used: Instant,
    }

    struct Going {
        id: serde_json::Value,
        started: Instant,
        compiled_ms: u64,
    }

    pub fn serve(rest: &[String]) -> i32 {
        let mut idle = Duration::from_secs(120);
        let mut keep = 3usize;
        let mut it = rest.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--probe" => {
                    println!("pleamar film-server {VERSION}");
                    return 0;
                }
                "--idle" => match it.next().and_then(|v| v.parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0) {
                    Some(s) => idle = Duration::from_secs_f64(s),
                    None => return said_wrong("--idle wants seconds"),
                },
                "--keep" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                    Some(n) => keep = n,
                    None => return said_wrong("--keep wants a number of scenes"),
                },
                other => return said_wrong(&format!("I don't understand «{other}»: --idle S, --keep N, --probe")),
            }
        }
        // The answers go down a copy of the standard output; the standard output itself is the
        // error output from now on, so whatever a compile says never mixes with them.
        // SAFETY: plain descriptor calls on descriptors of this process.
        let answers_fd = unsafe { libc::dup(1) };
        if answers_fd < 0 {
            return said_wrong("its output cannot be copied");
        }
        unsafe {
            libc::dup2(2, 1);
            libc::fcntl(answers_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        // SAFETY: the descriptor was just made and nothing else owns it.
        let mut answers = unsafe { std::fs::File::from_raw_fd(answers_fd) };
        eprintln!("film-server · ready (pid {}, keeps {keep} scenes, ends after {} s idle)", std::process::id(), idle.as_secs());
        let mut kept: Vec<Kept> = Vec::new();
        let mut going: HashMap<libc::pid_t, Going> = HashMap::new();
        let mut pending: Vec<u8> = Vec::new();
        let mut input_open = true;
        let mut last = Instant::now();
        loop {
            // Films that ended: their answers.
            loop {
                let mut status = 0;
                // SAFETY: a zeroed rusage is a valid one to fill.
                let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
                let pid = unsafe { libc::wait4(-1, &mut status, libc::WNOHANG, &mut usage) };
                if pid <= 0 {
                    break;
                }
                let Some(g) = going.remove(&pid) else { continue };
                let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { 128 + libc::WTERMSIG(status) };
                let cpu_ms = (usage.ru_utime.tv_sec * 1000 + usage.ru_utime.tv_usec / 1000 + usage.ru_stime.tv_sec * 1000 + usage.ru_stime.tv_usec / 1000) as u64;
                let answer = serde_json::json!({"id": g.id, "code": code, "compiled_ms": g.compiled_ms, "ms": g.started.elapsed().as_millis() as u64,
                    "cpu_ms": cpu_ms, "rss_kb": usage.ru_maxrss});
                let _ = writeln!(answers, "{answer}");
                let _ = answers.flush();
                last = Instant::now();
            }
            if !input_open && going.is_empty() {
                return 0;
            }
            if going.is_empty() && last.elapsed() > idle {
                eprintln!("film-server · {} s with nothing to film: it ends", idle.as_secs());
                return 0;
            }
            // What is asked: a line at a time, waiting a moment at most (ended films are looked at meanwhile).
            if input_open {
                let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
                // SAFETY: one descriptor of this process, looked at for up to 100 ms.
                let r = unsafe { libc::poll(&mut p, 1, 100) };
                if r > 0 {
                    let mut buf = [0u8; 65536];
                    // SAFETY: reading into a buffer of ours, no longer than it.
                    let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
                    if n <= 0 {
                        input_open = false;
                    } else {
                        pending.extend_from_slice(&buf[..n as usize]);
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(50));
            }
            while let Some(at) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=at).collect();
                let line = String::from_utf8_lossy(&line).trim().to_owned();
                if line.is_empty() {
                    continue;
                }
                last = Instant::now();
                match serde_json::from_str::<serde_json::Value>(&line) {
                    Ok(asked) => match film(&asked, &mut kept, keep) {
                        Ok((pid, compiled_ms)) => {
                            // Its process, at once: whoever asked can end it if it takes too long.
                            let _ = writeln!(answers, "{}", serde_json::json!({"id": asked["id"].clone(), "pid": pid}));
                            let _ = answers.flush();
                            going.insert(pid, Going { id: asked["id"].clone(), started: Instant::now(), compiled_ms });
                        }
                        Err(m) => {
                            let _ = writeln!(answers, "{}", serde_json::json!({"id": asked["id"].clone(), "code": -1, "error": m}));
                            let _ = answers.flush();
                        }
                    },
                    Err(e) => {
                        let _ = writeln!(answers, "{}", serde_json::json!({"id": null, "code": -1, "error": format!("not JSON: {e}")}));
                        let _ = answers.flush();
                    }
                }
            }
        }
    }

    fn said_wrong(m: &str) -> i32 {
        eprintln!("film-server · {m}");
        2
    }

    /// The environment a request adds, set here (this process has one thread): it is what its
    /// compile and its film read. What was there before, to put back.
    fn set_env(env: &serde_json::Map<String, serde_json::Value>) -> Vec<(String, Option<std::ffi::OsString>)> {
        let mut before = Vec::new();
        for (k, v) in env {
            before.push((k.clone(), std::env::var_os(k)));
            // SAFETY: this process has a single thread while it serves.
            unsafe {
                match v.as_str() {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
        before
    }

    fn put_env_back(before: Vec<(String, Option<std::ffi::OsString>)>) {
        for (k, v) in before.into_iter().rev() {
            // SAFETY: as in set_env.
            unsafe {
                match v {
                    Some(v) => std::env::set_var(&k, v),
                    None => std::env::remove_var(&k),
                }
            }
        }
    }

    /// One film: its scene compiled here (or kept), and a copy of this process that films it.
    fn film(asked: &serde_json::Value, kept: &mut Vec<Kept>, keep: usize) -> Result<(libc::pid_t, u64), String> {
        let scene = asked["scene"].as_str().ok_or("no scene")?.to_owned();
        let args: Vec<String> = asked["args"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        let cwd = asked["cwd"].as_str().map(str::to_owned);
        let out = asked["out"].as_str().ok_or("no out")?.to_owned();
        let nice = asked["nice"].as_i64().unwrap_or(0).clamp(0, 19) as i32;
        let empty = serde_json::Map::new();
        let env = asked["env"].as_object().unwrap_or(&empty);
        let here = std::env::current_dir().ok();
        if let Some(d) = &cwd {
            std::env::set_current_dir(d).map_err(|e| format!("{d}: {e}"))?;
        }
        let before = set_env(env);
        // Kept, and saying the same as when it was compiled; else compiled now (and kept, if it compiles).
        let mut compiled_ms = 0;
        let mut scene_ready = match kept.iter().position(|k| k.path == scene) {
            Some(at) if crate::scenes::from_file::server_fresh(&kept[at].scene, &scene) => {
                let mut k = kept.remove(at);
                k.used = Instant::now();
                Some(k)
            }
            Some(at) => {
                drop(kept.remove(at));
                None
            }
            None => None,
        };
        if scene_ready.is_none() {
            let t = Instant::now();
            match crate::scenes::from_file::server_compile(&scene) {
                Ok(e) => {
                    compiled_ms = t.elapsed().as_millis() as u64;
                    eprintln!("film-server · {scene} compiled in {compiled_ms} ms");
                    scene_ready = Some(Kept { path: scene.clone(), scene: e, used: Instant::now() });
                }
                // Its film compiles it again, and says why it does not compile where it always did.
                Err(_) => compiled_ms = t.elapsed().as_millis() as u64,
            }
        }
        let had = scene_ready.is_some();
        if let Some(k) = scene_ready {
            crate::scenes::from_file::server_hand(&k.path, k.scene);
        }
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        // SAFETY: this process has one thread here (every thread a compile starts has ended).
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            child(&scene, args, &out, nice);
        }
        // Here: the scene handed back, kept the newest.
        let back = if had { crate::scenes::from_file::server_take_back(&scene) } else { None };
        put_env_back(before);
        if let Some(d) = here {
            let _ = std::env::set_current_dir(d);
        }
        if let Some(e) = back {
            kept.insert(0, Kept { path: scene.clone(), scene: e, used: Instant::now() });
            kept.sort_by(|a, b| b.used.cmp(&a.used));
            let gone = kept.split_off(kept.len().min(keep));
            drop(gone);
        }
        if pid < 0 {
            return Err("it could not fork".into());
        }
        Ok((pid, compiled_ms))
    }

    /// The copy: what it says to `out`, nothing to read, its priority lowered, and then the
    /// program as `pleamar --scene SCENE ARGS…` runs it. It never comes back.
    fn child(scene: &str, args: Vec<String>, out: &str, nice: i32) -> ! {
        let path = std::ffi::CString::new(out).unwrap_or_default();
        // SAFETY: descriptor calls in the copy, before any thread of its own.
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC, 0o644);
            if fd >= 0 {
                libc::dup2(fd, 1);
                libc::dup2(fd, 2);
                libc::close(fd);
            }
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
            if null >= 0 {
                libc::dup2(null, 0);
                libc::close(null);
            }
            if nice > 0 {
                libc::setpriority(libc::PRIO_PROCESS, 0, nice);
            }
        }
        let mut options = vec!["--scene".to_owned(), scene.to_owned()];
        options.extend(args);
        crate::run_with(options);
        crate::leave(0)
    }
}
