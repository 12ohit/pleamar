//! The DOM layer of the JavaScript a live `html` document runs (QuickJS-NG through rquickjs).
//!
//! QuickJS is only the language: `document`, `Element`, events, timers, `console`, `Intl`, `URL`… are
//! made here, in JS (`prelude.js`, `polyfills.js`) over a few dozen native primitives (`natives.rs`) that
//! call Blitz's `DocumentMutator` and queries. The document lives in the same thread as the engine, so
//! every call is synchronous (`getBoundingClientRect` answers on the spot).
//!
//! This module is self-contained (no `crate::` paths): the view machinery around it (thread per view,
//! budgets, `live` syntax) is `html_js/view.rs`, someone else's. The contract between the two:
//!
//! * [`DocHandle`] is `Rc<RefCell<BaseDocument>>`. It is borrowed only while one native runs, never while
//!   JS runs, so the host may keep its own clone and paint with it between tasks. Blitz's event driver
//!   releases its own borrow around each handler call, so JS may touch the document from a listener.
//! * Every entry point (`run_scripts`, `dispatch`, `run_due`, `deliver`) is one *task*. The host wraps it:
//!   `begin_task`, the call under its own time budget, then `commit_task` (it went through) or
//!   `abort_task` (it was cut): the DOM changes the task made are undone, so the last frame stays whole.
//! * Time is the host's: `now_ms` of [`run_due`] / [`set_now`] on any clock that starts near 0, so a
//!   `--film` on a virtual clock gives the same pictures every time.

mod events;
mod journal;
mod natives;
mod timers;

use blitz_dom::BaseDocument;
use blitz_traits::events::UiEvent;
use rquickjs::{CatchResultExt, Ctx, Function, Object, Persistent};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

pub use events::flush_pending;

const PRELUDE: &str = include_str!("prelude.js");
const POLYFILLS: &str = include_str!("polyfills.js");

/// The document the JS sees. Borrowed (`borrow_mut`) for the length of one native call, never across JS.
pub type DocHandle = Rc<RefCell<BaseDocument>>;

/// How serious a line of `console` (or an error of the page) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Log,
    Info,
    Debug,
    Warn,
    Error,
}

/// What the host gives the document: the only ways out of it. Plain callbacks, called on the view's thread
/// (hence `Fn`, and `Send` so the host can build them on another thread and move them in).
pub struct HostHooks {
    /// `pleamar.emit(name, data)`: the page says something to its scene.
    pub emit: Box<dyn Fn(&str, serde_json::Value) + Send>,
    /// `pleamar.state.get()`: the saved state of the view (`Null` if none).
    pub state_get: Box<dyn Fn() -> serde_json::Value + Send>,
    /// `pleamar.state.set(obj)`: the view's state changed.
    pub state_set: Box<dyn Fn(serde_json::Value) + Send>,
    /// `pleamar.theme`: `{ scheme: "dark"|"light", vars: {…} }`, read every time it is asked.
    pub theme: Box<dyn Fn() -> serde_json::Value + Send>,
    /// `console.*`, and the errors a listener, timer or script threw (already caught: the page goes on).
    pub log: Box<dyn Fn(LogLevel, &str) + Send>,
    /// Something was scheduled out of a task (a timer, a frame, a message answer): the host should call
    /// [`next_wake`] again to know when to come back. Called at most once per task that changed it.
    pub wake: Box<dyn Fn() + Send>,
}

impl HostHooks {
    /// Hooks that do nothing: for tests and for views nobody listens to.
    pub fn silent() -> HostHooks {
        HostHooks {
            emit: Box::new(|_, _| {}),
            state_get: Box::new(|| serde_json::Value::Null),
            state_set: Box::new(|_| {}),
            theme: Box::new(|| serde_json::json!({ "scheme": "light", "vars": {} })),
            log: Box::new(|_, _| {}),
            wake: Box::new(|| {}),
        }
    }
}

/// Why a task did not end well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    /// The host's interrupt handler cut it (its time budget ran out): not catchable by the page.
    Interrupted,
    /// The heap limit of the runtime was hit.
    OutOfMemory,
    /// An error the page threw and nothing caught (reported too through `HostHooks::log`).
    Exception,
    /// The layer itself failed (a bug here, or a document that is gone).
    Host,
}

/// A fault of a JS task.
#[derive(Clone, Debug)]
pub struct JsFault {
    pub kind: FaultKind,
    pub message: String,
    /// `name (file:line:col)` frames, when the engine gave a stack.
    pub stack: Option<String>,
    pub line: Option<u32>,
}

impl std::fmt::Display for JsFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(l) = self.line {
            write!(f, " (line {l})")?;
        }
        Ok(())
    }
}
impl std::error::Error for JsFault {}

impl JsFault {
    pub(crate) fn host(msg: impl Into<String>) -> JsFault {
        JsFault { kind: FaultKind::Host, message: msg.into(), stack: None, line: None }
    }

    /// From what rquickjs says after a failed call (the exception is read from the context).
    pub(crate) fn from_caught(e: rquickjs::CaughtError<'_>) -> JsFault {
        use rquickjs::CaughtError as C;
        let (message, stack, line) = match &e {
            C::Exception(x) => {
                let m = x.message().unwrap_or_default();
                let st = x.stack();
                let line = st.as_deref().and_then(first_line_number);
                (if m.is_empty() { e.to_string() } else { m }, st, line)
            }
            C::Value(v) => (format!("uncaught {v:?}"), None, None),
            C::Error(err) => (err.to_string(), None, None),
        };
        let kind = if message.contains("interrupted") {
            FaultKind::Interrupted
        } else if message.contains("out of memory") {
            FaultKind::OutOfMemory
        } else {
            FaultKind::Exception
        };
        JsFault { kind, message, stack, line }
    }
}

fn first_line_number(stack: &str) -> Option<u32> {
    // frames look like `    at name (file:LINE:COL)`
    for l in stack.lines() {
        let l = l.trim_end_matches(')');
        let mut it = l.rsplit(':');
        let _col = it.next()?;
        if let Some(n) = it.next().and_then(|n| n.parse::<u32>().ok()) {
            return Some(n);
        }
    }
    None
}

/// What is shared between the natives, the event handler and the entry points (one per view, one thread).
pub(crate) struct Shared {
    pub doc: DocHandle,
    pub host: HostHooks,
    pub now: Cell<f64>,
    pub epoch_ms: Cell<f64>,
    pub frame_ms: Cell<f64>,
    pub timers: RefCell<timers::Timers>,
    /// Event types somebody listens to: a type nobody listens to never enters JS.
    pub listened: RefCell<HashSet<String>>,
    pub journal: RefCell<journal::Journal>,
    pub dirty: Cell<bool>,
    pub layout_reads: Cell<u32>,
    pub errors: RefCell<Vec<JsFault>>,
    pub locale: RefCell<String>,
    pub woke: Cell<bool>,
    /// Nodes the page holds a wrapper of (a detached node nobody holds is dropped).
    pub wrapped: RefCell<HashSet<blitz_dom::NodeId>>,
    /// A ResizeObserver exists: look at the sizes after every task.
    pub observing: Cell<bool>,
    pub api: RefCell<Option<Persistent<Object<'static>>>>,
}

impl Shared {
    pub(crate) fn log(&self, level: LogLevel, msg: &str) {
        (self.host.log)(level, msg);
    }
    pub(crate) fn wake(&self) {
        self.woke.set(true);
    }
    /// Called at the end of a task: tell the host once if something was scheduled.
    pub(crate) fn flush_wake(&self) {
        if self.woke.replace(false) {
            (self.host.wake)();
        }
    }
}

/// The installed layer: hold it as long as the JS context lives.
pub struct Bindings {
    pub(crate) sh: Rc<Shared>,
}

/// Install the layer in `ctx`: the primitives, the polyfills and the DOM (JS), then `window`, `document`,
/// `pleamar`… exist as globals. Scripts are not run (see [`run_scripts`]).
pub fn install(ctx: &Ctx<'_>, doc: DocHandle, host: HostHooks) -> rquickjs::Result<Bindings> {
    let sh = Rc::new(Shared {
        doc,
        host,
        now: Cell::new(0.0),
        epoch_ms: Cell::new(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0),
        ),
        frame_ms: Cell::new(1000.0 / 60.0),
        timers: RefCell::new(timers::Timers::default()),
        listened: RefCell::new(HashSet::new()),
        journal: RefCell::new(journal::Journal::default()),
        dirty: Cell::new(false),
        layout_reads: Cell::new(0),
        errors: RefCell::new(Vec::new()),
        locale: RefCell::new(system_locale()),
        woke: Cell::new(false),
        wrapped: RefCell::new(HashSet::new()),
        observing: Cell::new(false),
        api: RefCell::new(None),
    });
    natives::install(ctx, &sh)?;
    ctx.eval::<(), _>(POLYFILLS).catch(ctx).map_err(|e| rquickjs::Error::new_from_js_message("polyfills", "install", e.to_string()))?;
    let api: Object = ctx.eval(PRELUDE).catch(ctx).map_err(|e| rquickjs::Error::new_from_js_message("prelude", "install", e.to_string()))?;
    *sh.api.borrow_mut() = Some(Persistent::save(ctx, api));
    Ok(Bindings { sh })
}

fn system_locale() -> String {
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(k) {
            let base = v.split('.').next().unwrap_or("");
            if !base.is_empty() && base != "C" && base != "POSIX" {
                return base.replace('_', "-");
            }
        }
    }
    "en-US".to_string()
}

impl Drop for Bindings {
    /// The api object holds JS values: letting go of it here, while the runtime is still alive (so drop
    /// the `Bindings` *before* the `Runtime`), is what lets QuickJS free the runtime without leftovers.
    fn drop(&mut self) {
        self.sh.api.borrow_mut().take();
    }
}

impl Bindings {
    /// The host's clock, in ms, for `performance.now()`, `Event.timeStamp` and the timers. Entry points that
    /// bring a time ([`run_due`]) set it themselves.
    pub fn set_now(&self, now_ms: f64) {
        self.sh.now.set(now_ms);
    }

    /// The wall clock the page's `Date.now()` starts from, ms since the Unix epoch at `now = 0`. Set it
    /// from a virtual clock to get the same dates every run.
    pub fn set_epoch_ms(&self, ms: f64) {
        self.sh.epoch_ms.set(ms);
    }

    /// Minimum time between two `requestAnimationFrame` rounds (default 1000/60 ms: the rate of the surface).
    pub fn set_frame_ms(&self, ms: f64) {
        self.sh.frame_ms.set(ms.max(1.0));
    }

    /// `navigator.language` and the default locale of `Intl` (default: from `LC_ALL`/`LANG`).
    pub fn set_locale(&self, tag: &str) {
        *self.sh.locale.borrow_mut() = tag.to_string();
    }

    /// Has the document changed since the last [`take_dirty`](Self::take_dirty)? The view paints when it has
    /// (or when the document animates).
    pub fn take_dirty(&self) -> bool {
        self.sh.dirty.replace(false)
    }

    /// How many times a task read the layout after changing the document (`getBoundingClientRect`,
    /// `offsetWidth`, `getComputedStyle`…): a high count in a loop is the read-write-read trap. Reset by the call.
    pub fn take_layout_reads(&self) -> u32 {
        self.sh.layout_reads.replace(0)
    }

    /// The errors the page threw and nothing caught since the last call, with their line and stack.
    pub fn take_errors(&self) -> Vec<JsFault> {
        std::mem::take(&mut self.sh.errors.borrow_mut())
    }

    /// When to come back (ms of the host's clock): the nearest timer or frame. `None`: nothing pending, the
    /// view may sleep for good.
    pub fn next_wake(&self) -> Option<f64> {
        self.sh.timers.borrow().next_wake(self.sh.frame_ms.get())
    }

    /// Start a task: from here on the DOM changes are journaled, to be undone by [`abort_task`].
    pub fn begin_task(&self) {
        let mut j = self.sh.journal.borrow_mut();
        j.clear();
        j.pending_drop.clear();
        j.open = true;
    }

    /// The task went through: forget the journal.
    pub fn commit_task(&self) {
        {
            let mut j = self.sh.journal.borrow_mut();
            j.open = false;
            j.ops_clear();
        }
        self.sh.settle_detached();
    }

    /// The task was cut half way: put the DOM back as it was at [`begin_task`] (attributes, text, styles,
    /// the tree). JS variables are not rolled back, and neither are text typed into a field or the focus.
    pub fn abort_task(&self, ctx: &Ctx<'_>) {
        journal::undo(&self.sh, ctx);
        self.sh.dirty.set(true);
    }
}

/// Run the document's `<script>` elements in order (Blitz leaves them inert), the way a browser does while
/// it parses: inline text, or `src` relative to the document's base (files only). A script that throws is
/// reported (log + [`Bindings::take_errors`]) and the next one runs; a cut (budget, memory) ends the task
/// with `Err`. Then `DOMContentLoaded` and `load` fire, and `readyState` goes `interactive` → `complete`.
pub fn run_scripts(ctx: &Ctx<'_>, b: &Bindings) -> Result<(), JsFault> {
    natives::run_scripts(ctx, &b.sh)
}

/// Hand a user event (pointer, wheel, key, input method…) to the document: Blitz hit-tests, updates hover,
/// focus and its own defaults, and every JS listener runs with capture and bubbling. Queued events the
/// listeners cause (`focus`, `change`…) are delivered before it returns.
pub fn dispatch(ctx: &Ctx<'_>, b: &Bindings, ev: UiEvent) -> Result<(), JsFault> {
    events::dispatch(ctx, &b.sh, ev)
}

/// Run what is due at `now_ms`: timers (in order of time, then of creation) and, if a frame is due,
/// the `requestAnimationFrame` callbacks. Each callback is a task of its own for the host's budget only if
/// the host calls this once per callback; here one call runs every callback due *at the start*. Returns when
/// to come back ([`Bindings::next_wake`]), `None` if nothing is pending.
pub fn run_due(ctx: &Ctx<'_>, b: &Bindings, now_ms: f64) -> Result<Option<f64>, JsFault> {
    b.sh.now.set(now_ms.max(b.sh.now.get()));
    timers::run_due(ctx, &b.sh, now_ms)?;
    Ok(b.next_wake())
}

/// A message of the scene to the page (`html.post(name, data)`): what `pleamar.on(name, fn)` listens to.
/// The names `theme` and `resume` are the engine's own.
pub fn deliver(ctx: &Ctx<'_>, b: &Bindings, name: &str, msg: serde_json::Value) -> Result<(), JsFault> {
    natives::deliver(ctx, &b.sh, name, msg)
}

/// Run the JS garbage collector now (nodes the page let go of are freed when their wrappers are collected).
/// The view calls it when idle after a task that removed many nodes.
pub fn collect_garbage(ctx: &Ctx<'_>, b: &Bindings) -> Result<(), JsFault> {
    ctx.run_gc();
    natives::finish_task(ctx, &b.sh)
}

/// Evaluate a snippet in the page (tests, `--check-html`, the agent's «dime qué ves»): the result as a string.
pub fn eval(ctx: &Ctx<'_>, b: &Bindings, src: &str) -> Result<String, JsFault> {
    natives::eval(ctx, &b.sh, src)
}

pub(crate) fn call_api<'js, A: rquickjs::function::IntoArgs<'js>>(ctx: &Ctx<'js>, sh: &Shared, name: &str, args: A) -> Result<rquickjs::Value<'js>, JsFault> {
    let api = sh.api.borrow();
    let api = api.as_ref().ok_or_else(|| JsFault::host("the layer is not installed"))?;
    let api: Object = api.clone().restore(ctx).map_err(|e| JsFault::host(e.to_string()))?;
    let f: Function = api.get(name).map_err(|e| JsFault::host(format!("api.{name}: {e}")))?;
    f.call(args).catch(ctx).map_err(JsFault::from_caught)
}
