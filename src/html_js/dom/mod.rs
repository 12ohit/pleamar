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

mod canvas;
mod events;
mod journal;
mod libs;
mod natives;
mod timers;

use blitz_traits::events::UiEvent;
use rquickjs::{CatchResultExt, Ctx, Function, Object, Persistent};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::rc::Rc;

pub use canvas::use_fonts;
pub use libs::{Cached, CHART_VERSION, last_cache_use};
pub use events::flush_pending;

/// `PLEAMAR_HTML_MEM=1`: says the memory of the process (private, and from files) at the steps of a view's making
/// (`label`), and what each step added. For finding where a view's memory goes; it costs nothing when it is off.
/// `PLEAMAR_HTML_MEM=smaps` adds the biggest mappings.
pub fn mem_mark(label: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("PLEAMAR_HTML_MEM").is_some()) {
        return;
    }
    thread_local!(static LAST: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) });
    let (mut anon, mut file) = (0.0, 0.0);
    for l in std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines() {
        let kb = |p: &str| l.strip_prefix(p).and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok()).map(|v| v / 1024.0);
        if let Some(v) = kb("RssAnon:") {
            anon = v;
        }
        if let Some(v) = kb("RssFile:") {
            file = v;
        }
    }
    let (ba, bf) = LAST.with(|l| l.replace((anon, file)));
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    let ms = T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0;
    let thread = std::thread::current();
    eprintln!("mem    · {:<26} anon {anon:7.2} ({:+6.2})  file {file:7.2} ({:+6.2})  {ms:8.1} ms  [{}]", label, if ba > 0.0 { anon - ba } else { 0.0 }, if bf > 0.0 { file - bf } else { 0.0 }, thread.name().unwrap_or("?"));
    if std::env::var("PLEAMAR_HTML_MEM").is_ok_and(|v| v == "smaps") {
        smaps_summary();
    }
}

/// The resident memory of the process by mapping (anonymous, and each file), biggest first: `PLEAMAR_HTML_MEM=smaps`.
fn smaps_summary() {
    let Ok(text) = std::fs::read_to_string("/proc/self/smaps") else { return };
    let mut rows: Vec<(String, u64)> = Vec::new();
    let mut cur = String::new();
    for l in text.lines() {
        if l.chars().next().is_some_and(|c| c.is_ascii_hexdigit()) && l.contains('-') && l.split_whitespace().count() >= 5 {
            let f: Vec<&str> = l.split_whitespace().collect();
            cur = if f.len() >= 6 { f[5..].join(" ") } else { "[anon]".to_owned() };
        } else if let Some(v) = l.strip_prefix("Rss:") {
            let kb: u64 = v.trim().trim_end_matches(" kB").trim().parse().unwrap_or(0);
            match rows.iter_mut().find(|r| r.0 == cur) {
                Some(r) => r.1 += kb,
                None => rows.push((cur.clone(), kb)),
            }
        }
    }
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    for (n, kb) in rows.iter().take(8) {
        eprintln!("smaps  ·   {:8.2} MB  {n}", *kb as f64 / 1024.0);
    }
}

const PRELUDE: &str = include_str!("prelude.js");
const POLYFILLS: &str = include_str!("polyfills.js");
const CANVAS: &str = include_str!("canvas.js");

// The types shared with the view (`DocHandle`, `HostHooks`, `JsFault`, `FaultKind`, `LogLevel`) are defined once, in
// `html_js/mod.rs`; this layer uses them as they are.
pub use super::{DocHandle, FaultKind, HostHooks, JsFault, LogLevel};

impl JsFault {
    /// From what rquickjs says after a failed call (the exception is read from the context).
    pub(crate) fn from_caught(e: rquickjs::CaughtError<'_>) -> JsFault {
        use rquickjs::CaughtError as C;
        let (message, stack, at) = match &e {
            C::Exception(x) => {
                let m = x.message().unwrap_or_default();
                let st = x.stack();
                let at = st.as_deref().and_then(first_frame);
                (if m.is_empty() { e.to_string() } else { m }, st, at)
            }
            C::Value(v) => (format!("uncaught {v:?}"), None, None),
            C::Error(err) => (err.to_string(), None, None),
        };
        let mut f = JsFault::from_message(message, at.as_ref().map(|a| a.1), at.and_then(|a| Some(a.0).filter(|n| !n.is_empty() && n != "<eval>")));
        f.stack = stack;
        f
    }
}

/// The first frame of a stack that has a line: `    at name (file:LINE:COL)` or `    at file:LINE:COL`.
pub(crate) fn first_frame(stack: &str) -> Option<(String, u32)> {
    stack.lines().find_map(|l| {
        let t = l.trim().strip_prefix("at ")?;
        let spot = t.rsplit_once('(').map_or(t, |(_, r)| r).trim_end_matches(')');
        let mut parts = spot.rsplitn(3, ':');
        let _col = parts.next()?;
        let line: u32 = parts.next()?.parse().ok()?;
        Some((parts.next().unwrap_or("").to_owned(), line))
    })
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
    /// The `<canvas>` elements the page has asked a context of (canvas.rs).
    pub canvases: RefCell<canvas::Canvases>,
    /// The canvas a main-button press began on (its release over the same one is a `click`: events.rs).
    pub canvas_down: Cell<Option<blitz_dom::NodeId>>,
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
        canvases: RefCell::new(canvas::Canvases::default()),
        canvas_down: Cell::new(None),
    });
    natives::install(ctx, &sh)?;
    ctx.eval::<(), _>(POLYFILLS).catch(ctx).map_err(|e| rquickjs::Error::new_from_js_message("polyfills", "install", e.to_string()))?;
    ctx.eval::<(), _>(CANVAS).catch(ctx).map_err(|e| rquickjs::Error::new_from_js_message("canvas", "install", e.to_string()))?;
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

    /// How many timer or frame rounds ran to the end since the last call: a task that ran none (the host looked and
    /// nothing was due) is not a sign of a page that works, for the host's count of cuts in a row.
    pub fn take_ran(&self) -> u32 {
        std::mem::take(&mut self.sh.timers.borrow_mut().ran)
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
        // The timers and frame callbacks the cut task had taken are still the page's: back they go.
        self.sh.timers.borrow_mut().requeue_cut(self.sh.now.get());
        let _ = call_api(ctx, &self.sh, "afterCut", ());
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

/// Where a round of timers starts, for [`run_one`]: what is made after it waits for the next round.
pub fn timer_mark(b: &Bindings) -> u64 {
    timers::mark(&b.sh)
}

/// Run one callback of those due at `now_ms` (see [`timer_mark`]) and say whether one ran. The host calls it once per
/// callback, each in a task of its own, so that a slow callback is cut alone: [`run_due`] runs them all in one call.
pub fn run_one(ctx: &Ctx<'_>, b: &Bindings, now_ms: f64, mark: u64) -> Result<bool, JsFault> {
    b.sh.now.set(now_ms.max(b.sh.now.get()));
    timers::run_one(ctx, &b.sh, now_ms, mark)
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
