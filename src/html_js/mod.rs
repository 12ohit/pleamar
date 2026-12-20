//! `image NAME = html from TEXT live`: a document with scripts that stays alive (docs/14-live-html.md).
//!
//! Two halves, built apart:
//!  · `dom`: what JavaScript sees —`document`, `Element`, events, timers, `pleamar.*`—, written over Blitz's
//!    document. It talks to this module only through the types below and the functions `view` calls
//!    (`install`, `run_scripts`, `dispatch`, `run_due`, `begin_task`/`commit_task`/`abort_task`, `deliver`).
//!  · `view`: the machinery around it: one thread per live view that holds the Blitz document and the QuickJS
//!    runtime together (the frame thread only ever receives a texture), its life (made, put to sleep when it
//!    is not seen, woken, reloaded when its files change, ended), its budgets (memory, time, three cuts in a
//!    row and it is stopped), the painter it reuses between paints, what reaches it from the scene (pointer,
//!    wheel, keys, messages) and what it tells the scene (`pleamar.emit`), and what it may read (its folder).
//!
//! Built with the `html-js` cargo feature; without it a `live` image draws as a static document and says so.

use std::cell::RefCell;
use std::rc::Rc;

pub mod dom;
pub mod live;
pub mod view;

mod check;
mod doc;
pub(crate) mod keys;
mod sandbox;

pub use check::check_cli;
pub use doc::DocHandle;

/// How a task of JavaScript ended badly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// An exception of the script's own (a mistake in it, a `throw`): reported with its line, the view lives on.
    Error,
    /// Cut for taking longer than its patience (`while (true) {}`): counts as a cut.
    Interrupted,
    /// Cut for going past the memory it may use: counts as a cut.
    Memory,
}

/// What a task of JavaScript failed with: what it said and where.
#[derive(Debug, Clone)]
pub struct JsFault {
    pub kind: FaultKind,
    pub message: String,
    /// The line of the script it was on, if the engine said.
    pub line: Option<u32>,
    /// Which script (`inline#0`, `app.js`).
    pub file: Option<String>,
}

impl JsFault {
    pub fn new(kind: FaultKind, message: impl Into<String>) -> JsFault {
        JsFault { kind, message: message.into(), line: None, file: None }
    }

    /// A fault from what the engine said: its message tells a cut from a mistake.
    pub fn from_message(message: impl Into<String>, line: Option<u32>, file: Option<String>) -> JsFault {
        let message = message.into();
        let kind = if message.contains("interrupted") {
            FaultKind::Interrupted
        } else if message.contains("out of memory") {
            FaultKind::Memory
        } else {
            FaultKind::Error
        };
        JsFault { kind, message, line, file }
    }

    /// `file:line: message`, as a mistake of a script is told.
    pub fn describe(&self) -> String {
        match (&self.file, self.line) {
            (Some(f), Some(l)) => format!("{f}:{l}: {}", self.message),
            (Some(f), None) => format!("{f}: {}", self.message),
            (None, Some(l)) => format!("line {l}: {}", self.message),
            (None, None) => self.message.clone(),
        }
    }
}

impl From<rquickjs::Error> for JsFault {
    fn from(e: rquickjs::Error) -> JsFault {
        JsFault::from_message(e.to_string(), None, None)
    }
}

/// What a failed call into the engine was, with the line of the script it happened on (read from the exception's
/// own stack: `at f (file.js:12:5)`), told by `file` if the stack names none. To be called right when the call
/// failed, in the same `ctx.with`, since it takes the pending exception out of the engine.
pub fn fault(ctx: &rquickjs::Ctx<'_>, e: rquickjs::Error, file: &str) -> JsFault {
    if !matches!(e, rquickjs::Error::Exception) {
        let mut f = JsFault::from(e);
        f.file = Some(file.to_owned());
        return f;
    }
    let caught = ctx.catch();
    let (message, stack) = match caught.as_exception() {
        Some(x) => (x.message().unwrap_or_default(), x.stack().unwrap_or_default()),
        None => (caught.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "an exception that is not an error".to_owned()), String::new()),
    };
    // The first frame that has a line: `    at <eval> (app.js:12:5)` or `    at app.js:12:5`.
    let at = stack.lines().find_map(|l| {
        let t = l.trim().strip_prefix("at ")?;
        let spot = t.rsplit_once('(').map_or(t, |(_, r)| r).trim_end_matches(')');
        let mut parts = spot.rsplitn(3, ':');
        let _col = parts.next()?;
        let line: u32 = parts.next()?.parse().ok()?;
        Some((parts.next().unwrap_or("").to_owned(), line))
    });
    let mut f = JsFault::from_message(message, at.as_ref().map(|a| a.1), None);
    f.file = Some(at.filter(|a| !a.0.is_empty() && a.0 != "<eval>").map_or_else(|| file.to_owned(), |a| a.0));
    f
}

/// How serious what a script logged was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Log,
    Warn,
    Error,
}

/// What the view lends the DOM layer: the ways out of the document. Every one is called on the view's thread,
/// from inside JavaScript, so they are `Rc`s and may not wait for anything.
#[derive(Clone)]
pub struct HostHooks {
    /// The view's own clock, in milliseconds since it was made: the time of `performance.now()`, of the timers
    /// and of `requestAnimationFrame`. The scene's clock (pleamar's), so a film is the same every time.
    pub now: Rc<dyn Fn() -> f64>,
    /// `pleamar.emit(name, value)`: to the scene (`on("html:NAME", …)`, and its rules if it has an `event` of that name).
    pub emit: Rc<dyn Fn(&str, serde_json::Value)>,
    /// `pleamar.state.get()`: what `pleamar.state.set` kept (JSON; `null` when nothing).
    pub state_get: Rc<dyn Fn() -> serde_json::Value>,
    /// `pleamar.state.set(obj)`: kept by the view for a sleep or a reload, and told to the logic (`"state"`).
    pub state_set: Rc<dyn Fn(serde_json::Value)>,
    /// `pleamar.theme`: `{ scheme: "dark" | "light", vars: { … } }` as the scene says it now.
    pub theme: Rc<dyn Fn() -> serde_json::Value>,
    /// `console.log/warn/error`, and what the layer wants said: to pleamar's log, with the view's name.
    pub log: Rc<dyn Fn(LogLevel, &str)>,
    /// The document changed or a timer was set from outside a task: the loop should look again.
    pub wake: Rc<dyn Fn()>,
    /// Reads a text file the document names (`<script src>`, a module): by its path relative to the document's
    /// folder, and only inside what a live document may read (its folder and the libraries included). The layer
    /// reads scripts through this, never with `std::fs` straight.
    pub read_text: Rc<dyn Fn(&str) -> Result<String, String>>,
    /// The folder of the document and the name of the image, for messages.
    pub base_dir: Rc<std::path::Path>,
    pub name: Rc<str>,
    /// Whether the scene gave this document `system` (what its `permissions { }` allow). F1 has no `pleamar.sys` yet.
    pub system: bool,
    /// The size of the view as it is laid out now, in CSS pixels, and its scale: `window.innerWidth` and friends.
    pub viewport: Rc<RefCell<[f64; 3]>>,
}

impl HostHooks {
    /// Hooks that do nothing (the document stands alone): for tests of the DOM layer.
    pub fn quiet() -> HostHooks {
        let t0 = std::time::Instant::now();
        HostHooks {
            now: Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0),
            emit: Rc::new(|_, _| {}),
            state_get: Rc::new(|| serde_json::Value::Null),
            state_set: Rc::new(|_| {}),
            theme: Rc::new(|| serde_json::json!({ "scheme": "light", "vars": {} })),
            log: Rc::new(|_, _| {}),
            wake: Rc::new(|| {}),
            read_text: Rc::new(|p| std::fs::read_to_string(p).map_err(|e| e.to_string())),
            base_dir: Rc::from(std::path::Path::new(".")),
            name: Rc::from("test"),
            system: false,
            viewport: Rc::new(RefCell::new([420.0, 300.0, 1.0])),
        }
    }
}

/// The most JSON a message between the scene and a document may weigh.
pub const MOST_MESSAGE: usize = 1 << 20;

/// The budgets of a view (decision 9): memory for the JavaScript heap, the time of the first load, and the time of
/// each task after it.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub memory: usize,
    pub load: std::time::Duration,
    pub task: std::time::Duration,
}

impl Limits {
    pub fn for_view(system: bool) -> Limits {
        let (mut memory, mut load, mut task) = (if system { 64 << 20 } else { 32 << 20 }, std::time::Duration::from_secs(2), std::time::Duration::from_millis(250));
        // To try the cuts without waiting for them: `PLEAMAR_HTML_PATIENCE=ms` for a task, `PLEAMAR_HTML_MEMORY=MB`.
        if let Some(ms) = std::env::var("PLEAMAR_HTML_PATIENCE").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|m| *m > 0) {
            task = std::time::Duration::from_millis(ms);
            load = load.max(task);
        }
        if let Some(mb) = std::env::var("PLEAMAR_HTML_MEMORY").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|m| *m > 0) {
            memory = mb << 20;
        }
        Limits { memory, load, task }
    }
}
