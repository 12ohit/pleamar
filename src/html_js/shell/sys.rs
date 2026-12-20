//! `pleamar.sys`, `pleamar.run` and `pleamar.spawn` of a live document: the system's services and programs, reached
//! through the SAME table Luau's `sys`, `run` and `spawn` reach (`platform::service`, `platform::command`,
//! `platform::query`) and over the SAME checks (`crate::permissions::{service_refused, command_refused, say_refused,
//! env_denied}`), so a name is the same in both languages and a refusal says the same words.
//!
//! The document has nothing unless the scene gave it `system`, and then exactly what the scene's `permissions { }` say.
//! Without `system` the functions exist and refuse, with the scene's own words and the line that is missing.
//!
//! Everything that waits (`ask`, `run`, `spawn`) goes on a thread of its own and answers with a message to the
//! view's thread (`Msg::Deliver("@sys", …)`, which the page's side turns into a resolved promise or a callback): the
//! view never waits for the system.

use super::Grant;
use crate::permissions::{self, Refused};
use crate::platform::{self, SysValue};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// How a document is told something that happened off its thread: a JSON message for its page.
pub type Post = Arc<dyn Fn(serde_json::Value) + Send + Sync>;

/// The most a program's collected output may weigh to be handed to a page (a message between the scene and a
/// document weighs 1 MB at most): the rest is cut, and said.
pub const MOST_OUT: usize = 700 << 10;

/// What a document asked of the system (and was refused or, in a check, only recorded): the words for a person.
#[derive(Default, Clone)]
pub struct Wanted {
    pub list: Arc<Mutex<Vec<String>>>,
}

pub struct SysRt {
    pub grant: Grant,
    pub folder: PathBuf,
    pub post: Post,
    /// In a check (`--check-html`) nothing is done to the system: what the page asks for is recorded.
    pub dry: bool,
    pub wanted: Wanted,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    next: u32,
    running: HashMap<u32, Arc<Mutex<Option<std::process::Child>>>>,
    inputs: HashMap<u32, crate::logic_luau::Writer>,
    watching: HashSet<String>,
}

impl SysRt {
    pub fn new(grant: Grant, folder: PathBuf, post: Post, dry: bool, wanted: Wanted) -> SysRt {
        SysRt { grant, folder, post, dry, wanted, state: Arc::new(Mutex::new(State::default())) }
    }

    /// What this document may do: its scene's permissions if it is `system`, nothing if not.
    fn effective(&self) -> crate::scene::Permissions {
        if self.grant.system { self.grant.permissions.clone() } else { crate::scene::Permissions::default() }
    }

    /// A refusal in the words Luau uses (the scene gives no permission to …), and, for a document that is not
    /// `system`, the line it is missing.
    fn tell(&self, r: Refused) -> String {
        let said = r.text(None, false);
        if self.grant.system { said } else { format!("{said}. This document is not `system`: its image has to say `image NAME = html from … live system` to use the system at all") }
    }

    fn note(&self, what: String) {
        let mut l = self.wanted.list.lock().unwrap_or_else(|e| e.into_inner());
        if !l.contains(&what) && l.len() < 200 {
            l.push(what);
        }
    }

    fn service_check(&self, name: &str, commands: bool) -> Result<(), String> {
        // The scene's own terminals need no permission, as in Luau: they are the scene's.
        if name.starts_with("terminal.") && self.grant.system {
            return Ok(());
        }
        match permissions::service_refused(&self.effective(), name, commands) {
            None => Ok(()),
            Some(r) => Err(self.tell(r)),
        }
    }

    fn command_check(&self, command: &str, args: &[String]) -> Result<(), String> {
        match permissions::command_refused(&self.effective().commands, command, args) {
            None => Ok(()),
            Some(r) => Err(self.tell(r)),
        }
    }

    /// `pleamar.sys.watch(name, …)`: the service is listened to; what it says comes back as `{k:"watch", name, v}`.
    /// `Ok(whether this system has it)`.
    pub fn watch(&self, name: &str) -> Result<bool, String> {
        self.service_check(name, false)?;
        self.note(format!("watch {name}"));
        if self.dry {
            return Ok(true);
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.watching.insert(name.to_owned()) {
                return Ok(true);
            }
        }
        // A tag of its own: one listener per (scene, service, tag), so this view's does not replace another's.
        let tag = format!("html:{}:{}", self.grant.view, self.grant.copy);
        let (post, n) = (self.post.clone(), name.to_owned());
        let found = platform::service(&self.grant.owner, name, &tag, Box::new(move |v| {
            post(serde_json::json!({ "k": "watch", "name": n, "v": platform::files::to_json(&v) }));
        }));
        if !found {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).watching.remove(name);
        }
        Ok(found)
    }

    /// `pleamar.sys.call(name, …args)`.
    pub fn call(&self, name: &str, args: &[serde_json::Value]) -> Result<(), String> {
        if name == "image.data" {
            return Err("`image.data` is for a scene's own pictures: a document draws its own, with a data: address in an <img src>".into());
        }
        if name == "say" {
            if let Some(serde_json::Value::String(scene)) = args.first() {
                if let Some(r) = permissions::say_refused(&self.effective().services, scene) {
                    return Err(self.tell(r));
                }
            }
        } else {
            self.service_check(name, true)?;
        }
        self.note(format!("call {name}"));
        if self.dry {
            return Ok(());
        }
        let args: Vec<SysValue> = args.iter().cloned().map(platform::files::from_json).collect();
        platform::command(&self.grant.owner, name, &args)
    }

    /// `pleamar.sys.ask(name, …args)`: answered later as `{k:"ask", id, v | e}`.
    pub fn ask(&self, name: &str, args: &[serde_json::Value], id: u32) -> Result<(), String> {
        if name == "live values" {
            return Err("`live values` is about the scene on screen: a document asks its own page".into());
        }
        self.service_check(name, false)?;
        self.note(format!("ask {name}"));
        if self.dry {
            let post = self.post.clone();
            post(serde_json::json!({ "k": "ask", "id": id, "v": null }));
            return Ok(());
        }
        let args: Vec<SysValue> = args.iter().cloned().map(platform::files::from_json).collect();
        let (post, owner, name) = (self.post.clone(), self.grant.owner.clone(), name.to_owned());
        std::thread::spawn(move || {
            let answer = platform::query(&owner, &name, &args);
            post(match answer {
                Ok(v) => serde_json::json!({ "k": "ask", "id": id, "v": platform::files::to_json(&v) }),
                Err(e) => serde_json::json!({ "k": "ask", "id": id, "e": e }),
            });
        });
        Ok(())
    }

    fn environment(&self, how: &How) -> Result<Vec<(String, String)>, String> {
        let declared = self.effective().env;
        for (name, _) in &how.env {
            if let Some(r) = permissions::env_denied(&declared, false, name) {
                return Err(self.tell(r));
            }
        }
        Ok(how.env.clone())
    }

    /// `pleamar.run(command, args, how)`: answered later as `{k:"run", id, code, out}`.
    pub fn run(&self, command: &str, args: Vec<String>, how: How, id: u32) -> Result<(), String> {
        self.command_check(command, &args)?;
        let vars = self.environment(&how)?;
        self.note(format!("run {command}"));
        if self.dry {
            (self.post)(serde_json::json!({ "k": "run", "id": id, "code": 0, "out": "" }));
            return Ok(());
        }
        let cwd = crate::logic_luau::working_dir(&self.folder, how.cwd.clone());
        let (post, command) = (self.post.clone(), command.to_owned());
        std::thread::spawn(move || {
            let (out, code) = exec(&command, args, &how, vars, &cwd);
            let (out, cut) = clip(out);
            post(serde_json::json!({ "k": "run", "id": id, "code": code, "out": out, "cut": cut }));
        });
        Ok(())
    }

    /// `pleamar.spawn(command, args, how)`: each line it writes comes as `{k:"line", id, line}`, its end as
    /// `{k:"exit", id, code}`. The id is the one to `kill` and `write` it by.
    pub fn spawn(&self, command: &str, args: Vec<String>, how: How) -> Result<u32, String> {
        self.command_check(command, &args)?;
        let vars = self.environment(&how)?;
        self.note(format!("spawn {command}"));
        let id = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.next += 1;
            st.next
        };
        if self.dry {
            (self.post)(serde_json::json!({ "k": "exit", "id": id, "code": 0 }));
            return Ok(id);
        }
        let cwd = crate::logic_luau::working_dir(&self.folder, how.cwd.clone());
        let mut launch = std::process::Command::new(crate::logic_luau::program_in(command, &cwd));
        crate::child_env(&mut launch);
        launch.args(&args).envs(vars).current_dir(&cwd).stdout(std::process::Stdio::piped());
        launch.stderr(if how.errors { std::process::Stdio::piped() } else { std::process::Stdio::null() });
        launch.stdin(std::process::Stdio::null());
        if how.input.is_some() || how.stdin_open {
            launch.stdin(std::process::Stdio::piped());
        }
        crate::platform::die_with_parent(&mut launch);
        crate::platform::apart(&mut launch);
        let mut child = launch.spawn().map_err(|e| format!("cannot run '{command}': {e}"))?;
        crate::platform::tie_to_us(&child);
        let kept = if how.stdin_open {
            let writer = child.stdin.take().map(crate::logic_luau::Writer::new);
            if let (Some(t), Some(w)) = (&how.input, writer.as_ref()) {
                w.write(t.as_bytes().to_vec());
            }
            writer
        } else {
            crate::logic_luau::give_input(&mut child, how.input.clone());
            None
        };
        let output = child.stdout.take();
        let complaints = child.stderr.take();
        let child = Arc::new(Mutex::new(Some(child)));
        crate::logic_luau::CHILDREN.lock().unwrap_or_else(|e| e.into_inner()).push(child.clone());
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.running.insert(id, child.clone());
            if let Some(w) = kept {
                st.inputs.insert(id, w);
            }
        }
        let post = self.post.clone();
        let complained = complaints.map(|s| {
            let post = post.clone();
            std::thread::spawn(move || crate::logic_luau::each_line(s, |line| {
                post(serde_json::json!({ "k": "line", "id": id, "line": line }));
                true
            }))
        });
        let state = self.state.clone();
        std::thread::spawn(move || {
            if let Some(s) = output {
                crate::logic_luau::each_line(s, |line| {
                    post(serde_json::json!({ "k": "line", "id": id, "line": line }));
                    true
                });
            }
            if let Some(t) = complained {
                let _ = t.join();
            }
            let code = child.lock().unwrap_or_else(|e| e.into_inner()).take().and_then(|mut h| h.wait().ok()).and_then(|s| s.code()).unwrap_or(-1);
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.running.remove(&id);
                st.inputs.remove(&id);
            }
            post(serde_json::json!({ "k": "exit", "id": id, "code": code }));
        });
        Ok(id)
    }

    /// `kill(id)`, or `kill(id, "int" | "term")` to ask it.
    pub fn kill(&self, id: u32, how: Option<&str>) -> Result<(), String> {
        let signal = match how {
            None => None,
            Some("int") => Some(2),
            Some("term") => Some(15),
            Some(other) => return Err(format!("kill(id, \"{other}\"): it is \"int\" or \"term\" to ask, or nothing to kill")),
        };
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match signal {
            Some(signal) => {
                if let Some(child) = st.running.get(&id) {
                    if let Some(h) = child.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        #[cfg(unix)]
                        unsafe {
                            libc::kill(h.id() as libc::pid_t, signal);
                        }
                        let _ = (h, signal);
                    }
                }
            }
            None => {
                st.inputs.remove(&id);
                if let Some(child) = st.running.remove(&id) {
                    if let Some(mut h) = child.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = h.kill();
                        let _ = h.wait();
                    }
                }
            }
        }
        Ok(())
    }

    /// `write(id, text)` to a program started with `stdin: "open"`; `write(id)` closes its input. Whether it got there.
    pub fn write(&self, id: u32, text: Option<&str>) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(text) = text else { return st.inputs.remove(&id).is_some() };
        let Some(w) = st.inputs.get(&id) else { return false };
        let ok = w.write(text.as_bytes().to_vec());
        if !ok && w.queue.send(Vec::new()).is_err() {
            st.inputs.remove(&id);
        }
        ok
    }

    /// The view is put down (it sleeps, reloads or ends): what it started goes with it.
    pub fn end_all(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.inputs.clear();
        for (_, child) in st.running.drain() {
            if let Some(mut h) = child.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = h.kill();
                let _ = h.wait();
            }
        }
        st.watching.clear();
    }
}

/// How a program is run: what `run` and `spawn` take as their last word.
#[derive(Default, Debug, Clone)]
pub struct How {
    pub stdin: Option<String>,
    pub input: Option<String>,
    pub stdin_open: bool,
    pub output: bool,
    pub errors: bool,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
}

impl How {
    pub fn from_json(v: &serde_json::Value) -> How {
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
        How {
            stdin: text("stdin").filter(|s| s != "open"),
            stdin_open: v.get("stdin").and_then(|x| x.as_str()) == Some("open"),
            input: text("input"),
            output: v.get("output").and_then(|x| x.as_bool()).unwrap_or(true),
            errors: v.get("errors").and_then(|x| x.as_bool()).unwrap_or(false),
            cwd: text("cwd"),
            env: v.get("env").and_then(|e| e.as_object()).map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned()))).collect()).unwrap_or_default(),
        }
    }
}

fn clip(out: String) -> (String, bool) {
    if out.len() <= MOST_OUT {
        return (out, false);
    }
    let mut end = MOST_OUT;
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    (out[..end].to_owned(), true)
}

/// The program, run as Luau's `run` does: its output (trimmed) and its code.
fn exec(command: &str, args: Vec<String>, how: &How, vars: Vec<(String, String)>, cwd: &std::path::Path) -> (String, i32) {
    let mut launch = std::process::Command::new(crate::logic_luau::program_in(command, cwd));
    crate::child_env(&mut launch);
    launch.args(args).envs(vars).current_dir(cwd);
    crate::platform::apart(&mut launch);
    // No input unless it is given one, as with Luau's `run`.
    launch.stdin(std::process::Stdio::null());
    if let Some(path) = &how.stdin {
        match std::fs::File::open(path) {
            Ok(f) => {
                launch.stdin(f);
            }
            Err(e) => return (format!("{path}: {e}"), -1),
        }
    }
    if how.input.is_some() {
        launch.stdin(std::process::Stdio::piped());
    }
    if how.output {
        let out = launch.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().and_then(|mut child| {
            crate::logic_luau::give_input(&mut child, how.input.clone());
            child.wait_with_output()
        });
        match out {
            Ok(o) if how.errors && !o.stderr.is_empty() => {
                let said = format!("{}\n{}", String::from_utf8_lossy(&o.stdout).trim_end(), String::from_utf8_lossy(&o.stderr).trim_end());
                (said.trim().to_owned(), o.status.code().unwrap_or(-1))
            }
            Ok(o) => (String::from_utf8_lossy(&o.stdout).trim_end().to_owned(), o.status.code().unwrap_or(-1)),
            Err(e) => (e.to_string(), -1),
        }
    } else {
        match launch.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().and_then(|mut child| {
            crate::logic_luau::give_input(&mut child, how.input.clone());
            child.wait()
        }) {
            Ok(s) => (String::new(), s.code().unwrap_or(-1)),
            Err(e) => (e.to_string(), -1),
        }
    }
}
