//! A live view's own thread: the Blitz document and the QuickJS runtime together, so that what a script asks of the
//! document is answered on the spot, and a script that never ends holds nobody but its own view.
//!
//! The thread sleeps in `recv` (or until the next timer) and nothing else: at rest it costs nothing. What wakes it
//! is a message —the scene's pointer, wheel, keys, a resize, a message from the logic— or a timer of its own script.
//! After each one the document is painted again if Blitz asked for it (`ShellProvider::request_redraw`) or an
//! animation is running, as often as once in a frame, and what was painted is handed over in a mailbox (`Shared`)
//! that the frame thread empties at the start of its round: it never waits for this thread, and this thread never
//! touches the card.

use super::dom;
use super::damage::{self, Damage, Snapshot};
use super::keys::{KeyInput, key_event};
use super::sandbox::{Provider, Sandbox};
use super::shell::{self, Grant, sys::Wanted};
use super::{DocHandle, FaultKind, HostHooks, JsFault, Limits, LogLevel, MOST_MESSAGE};
use crate::html::{Link, MOST_STRIPS, STRIP_ROWS, Strip, View};
use anyrender::{AntiAliasing, ImageRenderer, PaintScene as _};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, local_name, util::Color};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::*;
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use peniko::Fill;
use peniko::kurbo::Rect;
use rquickjs::{Context, Runtime};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One frame of the view's own clock, in milliseconds: it paints no oftener than this.
const FRAME_MS: f64 = 1000.0 / 60.0;
/// Three cuts in a row and the view is stopped.
const CUTS_TO_STOP: u32 = 3;
/// How many callbacks of timers run in one turn of the thread (the rest wait for the next turn).
const MOST_CALLBACKS: usize = 200;
/// What a script may say to the log, and what is kept of it for `--check-html`.
const MOST_LOGS: usize = 400;

/// Where and how big the view is drawn: in device pixels. `height` 0 is «as tall as the document comes out».
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Geometry {
    /// The layout viewport in device pixels: a document with no height of its own is laid out in 800 CSS rows, as the
    /// static ones are.
    fn viewport_px(&self) -> (u32, u32) {
        (self.width.max(1), if self.height > 0 { self.height } else { (800.0 * self.scale) as u32 })
    }
}

/// What the scene's input is, in the document's CSS pixels.
#[derive(Debug, Clone)]
pub enum Input {
    Move { x: f32, y: f32 },
    Leave,
    Down { x: f32, y: f32, button: u8 },
    Up { x: f32, y: f32, button: u8 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    Key(KeyInput),
    /// What an input method did to the field that has the focus: the bytes around the cursor it takes back (before,
    /// after), what it writes for good, what it is still composing (with its own cursor, in bytes).
    Ime { delete: (usize, usize), commit: Option<String>, preedit: Option<(String, Option<(usize, usize)>)> },
    Blur,
}

pub enum Msg {
    Input(Input),
    Resize(Geometry),
    /// `html.post`: a message of the scene, for `pleamar.on(name, …)`.
    Deliver(String, serde_json::Value),
    /// `html.theme`: `{ scheme, vars }`.
    Theme(serde_json::Value),
    /// The CSS of the image's `style:`, laid over the document's own.
    Style(String),
    /// A film's round: do what is due on the virtual clock, and answer when it is all done.
    Tick(Sender<()>),
    /// Put the document and the engine down (it is not seen); what is kept is its state and its last picture.
    Suspend,
    /// Make them again, from the state kept.
    Resume,
    /// Deep sleep: a view that is already down lets its thread go too. What it keeps for the next waking (what the
    /// scene said meanwhile, the css of `style:`) it leaves in `Shared::handoff`.
    Deep,
    /// `--describe`: the elements and the words of the document, answered on the channel.
    Elements(Sender<(Vec<crate::html::ElementInfo>, String)>),
    /// What is seen of the picture changed (`Shared::visible`): what was left unpainted out of sight may be wanted.
    Visible,
    /// The files changed: start again from them, with the state kept.
    Reload,
    /// A stopped view is let to try again.
    Restart,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    /// `pleamar.emit` of the script: it reaches the logic and, if the scene declares an event of that name, its rules.
    Script,
    /// Of the machinery: `ready`, `error`, `stopped`, `state`, `resume`: only the logic hears them.
    Status,
    /// A link pressed that the script did not stop: the scene's `on("link")`.
    Link,
}

#[derive(Debug, Clone)]
pub struct LiveEvent {
    pub name: String,
    pub data: serde_json::Value,
    pub kind: EventKind,
}

/// A part of a strip painted again: where it goes in the texture the card already has of it.
pub struct Patch {
    pub page: u32,
    /// The whole texture (a patch over one of another size is no patch).
    pub size: (u32, u32),
    /// `[x0, y0, x1, y1]` in the texture's pixels.
    pub rect: [u32; 4],
    pub rgba: Vec<u8>,
}

/// What a paint made: the picture of the view and the pixels of each of its strips, or of the parts that changed.
pub struct Painted {
    pub view: Arc<View>,
    /// Whole strips (a texture the card makes again, or fills).
    pub pixels: Vec<(u32, (u32, u32), Vec<u8>)>,
    /// Parts of strips the card has already, in the order they are to be written.
    pub patches: Vec<Patch>,
    /// The size or the strips changed from the paint before: what draws it is made again, not only painted.
    pub reshaped: bool,
    /// Pages the view no longer has.
    pub dropped: Vec<u32>,
}

#[derive(Default)]
pub struct Outbox {
    pub painted: Option<Painted>,
    pub events: Vec<LiveEvent>,
    pub logs: Vec<(LogLevel, String)>,
    /// The files the document is made of, with when they were last changed: a change starts the view again.
    pub watched: Vec<(PathBuf, std::time::SystemTime)>,
    pub stopped: Option<String>,
    pub asleep: bool,
    pub booted: bool,
    pub failed: Option<String>,
    pub stats: Stats,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub cuts: u32,
    pub js_bytes: u64,
    pub boot_ms: f64,
    pub paints: u64,
    pub paint_ms: f64,
    pub last_paint_ms: f64,
    /// Paints that painted the whole document, those that painted parts, and those that found nothing to paint.
    pub full_paints: u64,
    pub partial_paints: u64,
    pub skipped_paints: u64,
    /// Pixels (bytes) handed to the card, and the time the look at what changed took.
    pub bytes: u64,
    pub damage_ms: f64,
    pub width: u32,
    pub height: u32,
}

/// The most a view woken from a sleep holds back its first picture waiting for the scene.
const MOST_HELD_MS: f64 = 150.0;

/// What the thread and the frame thread share.
pub struct Shared {
    pub name: String,
    pub out: Mutex<Outbox>,
    /// What `pleamar.state.set` kept, for a sleep or a reload, and what `html.theme` said.
    pub state: Mutex<serde_json::Value>,
    pub theme: Mutex<serde_json::Value>,
    /// What survives a sleep: the pages the view paints into and how it was laid out when it was last painted.
    pub keep: Mutex<Keep>,
    /// The last picture of a view that went to sleep, compressed: what is shown at its place once the card has let go
    /// of its textures, until the view is up again and paints.
    pub still: Mutex<Option<Still>>,
    /// What a view's thread leaves when it ends in a deep sleep, for the thread of its waking.
    pub handoff: Mutex<Option<super::view::Handoff>>,
    /// Told when something is ready for the frame thread to take (a paint, an event).
    pub wake_render: Box<dyn Fn() + Send + Sync>,
    /// The thread is working on messages (the film waits for it to be done).
    pub idle: AtomicBool,
    /// What of the picture is on the screen now, in the picture's own pixels: only that is painted (`None`: not known,
    /// all of it is).
    pub visible: Mutex<Option<Vec<[u32; 4]>>>,
    /// Where the text cursor of the field that has the focus is, in the document's CSS pixels (x, y, width, height);
    /// `None` if the focus is not in a field. For the input method's window.
    pub caret: Mutex<Option<[f32; 4]>>,
    /// Where messages for the view's thread go (set by whoever runs it): what comes back from the system and the
    /// network, off this thread, arrives here.
    pub inbox: Mutex<Option<Sender<Msg>>>,
    /// What the page asked of the system, for a check.
    pub wanted: Wanted,
}

impl Shared {
    pub fn new(name: &str, wake_render: Box<dyn Fn() + Send + Sync>) -> Arc<Shared> {
        Arc::new(Shared {
            name: name.to_owned(),
            out: Mutex::new(Outbox::default()),
            state: Mutex::new(serde_json::Value::Null),
            theme: Mutex::new(serde_json::json!({ "scheme": "light", "vars": {} })),
            keep: Mutex::new(Keep::default()),
            still: Mutex::new(None),
            handoff: Mutex::new(None),
            wake_render,
            idle: AtomicBool::new(true),
            visible: Mutex::new(None),
            caret: Mutex::new(None),
            inbox: Mutex::new(None),
            wanted: Wanted::default(),
        })
    }

    /// A message for the view's thread, from any thread: dropped if the view is gone.
    pub fn post(&self, m: Msg) {
        if let Some(tx) = self.inbox.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(m);
        }
    }

    pub fn out(&self) -> std::sync::MutexGuard<'_, Outbox> {
        self.out.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn event(&self, name: &str, data: serde_json::Value, kind: EventKind) {
        self.out().events.push(LiveEvent { name: name.to_owned(), data, kind });
        (self.wake_render)();
    }

    pub fn log(&self, level: LogLevel, text: &str) {
        let tag = match level {
            LogLevel::Log | LogLevel::Info | LogLevel::Debug => "",
            LogLevel::Warn => " (warning)",
            LogLevel::Error => " (error)",
        };
        eprintln!("html   · {}{tag}: {text}", self.name);
        let mut o = self.out();
        if o.logs.len() < MOST_LOGS {
            o.logs.push((level, text.to_owned()));
        }
    }
}

#[derive(Default)]
pub struct Keep {
    pub pages: Vec<u32>,
    pub shape: Option<(u32, u32, f32)>,
}

/// The picture a view had when it went to sleep, each strip a PNG (deflate, fast): a few KB for a page that is mostly
/// flat colour. Decoded into the textures the view had when it is seen again before it has painted.
pub struct Still {
    /// Per strip: its page, its size (width, rows) and the PNG.
    pub strips: Vec<(u32, (u32, u32), Vec<u8>)>,
}

/// More than this of a still and it is not kept (the place shows nothing until the view paints).
const MOST_STILL: usize = 512 << 10;

impl Still {
    pub fn bytes(&self) -> usize {
        self.strips.iter().map(|s| s.2.len()).sum()
    }

    /// The pixels of each strip, as the card takes them.
    pub fn decode(&self) -> Vec<(u32, (u32, u32), Vec<u8>)> {
        self.strips
            .iter()
            .filter_map(|(page, size, png)| {
                let im = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
                (im.dimensions() == *size).then(|| (*page, *size, im.into_raw()))
            })
            .collect()
    }
}

/// What a view is made from.
#[derive(Clone)]
pub struct Cfg {
    pub name: String,
    /// A path to a `.html` file or the HTML itself.
    pub text: String,
    pub dir: PathBuf,
    pub clear: bool,
    pub system: bool,
    pub fonts: FontContext,
    pub limits: Limits,
    /// What the scene gave the document to reach beyond its page: the system, if it is `system`, and the hosts.
    pub grant: Grant,
    /// A check (`--check-html`): what the page asks of the system is recorded and not done.
    pub dry: bool,
}

/// The deadline of the task that is running, and whether it was passed: what the engine's interrupt handler reads.
struct Budget {
    deadline: Cell<Option<Instant>>,
    tripped: Cell<bool>,
}

/// Blitz asks for a frame, and wants the cursor to be this: remembered, for the thread to look at.
struct Shell {
    redraw: Arc<AtomicBool>,
}

impl ShellProvider for Shell {
    fn request_redraw(&self) {
        self.redraw.store(true, Ordering::Release);
    }
}

/// A link pressed and not stopped by the script goes to the scene, as a text's does.
struct Nav(Arc<Shared>);

impl NavigationProvider for Nav {
    fn navigate_to(&self, options: NavigationOptions) {
        let url = options.url.to_string();
        // What points inside the document, or runs a script, is not a link of the scene.
        if url.contains('#') && options.url.fragment().is_some() && options.url.scheme() == "file" {
            return;
        }
        let href = if options.url.scheme() == "file" { options.url.path().to_owned() } else { url };
        self.0.event("link", serde_json::Value::String(href), EventKind::Link);
    }
}

/// The painter, kept between paints: a new one for each paint cost 2.7 ms of 840×600, this one 0.8 (it is reset
/// each time, or its commands pile up and a paint takes 14 to 40 ms).
#[derive(Default)]
pub struct Painter {
    renderers: Vec<((u32, u32), VelloCpuImageRenderer)>,
}

impl Painter {
    /// Lets the renderers go (a view that is quiet does not need them kept: the next paint makes one again, a few ms).
    pub fn trim(&mut self) {
        self.renderers = Vec::new();
    }

    /// The part `rect` (`[x0, y0, x1, y1]`, device pixels of the picture) painted over white or over nothing. The
    /// document is scrolled to it for the paint (its own scroll kept and put back), so what is outside is not even
    /// walked: a small region costs what is in it.
    pub fn region(&mut self, doc: &mut BaseDocument, rect: [u32; 4], scale: f32, clear: bool) -> Vec<u8> {
        let (width, rows) = ((rect[2] - rect[0]).max(1), (rect[3] - rect[1]).max(1));
        let at = match self.renderers.iter().position(|(k, _)| *k == (width, rows)) {
            Some(i) => i,
            None => {
                // A few sizes at most: the full strip, the last one of a document that grows, a region that repeats.
                if self.renderers.len() >= 6 {
                    self.renderers.remove(0);
                }
                self.renderers.push(((width, rows), VelloCpuImageRenderer::new(width, rows)));
                self.renderers.len() - 1
            }
        };
        let renderer = &mut self.renderers[at].1;
        renderer.reset();
        let own = doc.viewport_scroll();
        let moved = rect[0] != 0 || rect[1] != 0;
        if moved {
            doc.set_viewport_scroll(blitz_dom::Point { x: own.x + rect[0] as f64 / scale as f64, y: own.y + rect[1] as f64 / scale as f64 });
        }
        let mut buf = Vec::new();
        renderer.render_to_vec(
            |scene| {
                if !clear {
                    scene.fill(Fill::NonZero, Default::default(), Color::WHITE, Default::default(), &Rect::new(0.0, 0.0, width as f64, rows as f64), AntiAliasing::Enabled);
                }
                paint_scene(scene, doc, scale as f64, width, rows, 0, 0);
            },
            &mut buf,
        );
        if moved {
            doc.set_viewport_scroll(own);
        }
        buf
    }
}

/// `PLEAMAR_HTML_PAINT=full`: paint the whole document at each paint (what the view did before it painted parts), to
/// compare and to get out of trouble.
fn paint_whole_always() -> bool {
    static FULL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FULL.get_or_init(|| std::env::var("PLEAMAR_HTML_PAINT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("full")))
}

fn area(r: &[u32; 4]) -> u64 {
    (r[2].saturating_sub(r[0]) as u64) * (r[3].saturating_sub(r[1]) as u64)
}

fn overlap(a: &[u32; 4], b: &[u32; 4]) -> Option<[u32; 4]> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

/// `a` without `b`: up to four rectangles.
fn minus(a: [u32; 4], b: &[u32; 4]) -> Vec<[u32; 4]> {
    let Some(i) = overlap(&a, b) else { return vec![a] };
    let mut out = Vec::with_capacity(4);
    if i[1] > a[1] {
        out.push([a[0], a[1], a[2], i[1]]);
    }
    if i[3] < a[3] {
        out.push([a[0], i[3], a[2], a[3]]);
    }
    if i[0] > a[0] {
        out.push([a[0], i[1], i[0], i[3]]);
    }
    if i[2] < a[2] {
        out.push([i[2], i[1], a[2], i[3]]);
    }
    out
}

/// The rows of the picture past the edge of what is seen that are painted too, so that a scroll finds them ready.
fn padded(v: &[u32; 4], width: u32, height: u32) -> [u32; 4] {
    let m = ((v[3] - v[1]) / 4).max(128);
    [0, v[1].saturating_sub(m), width, (v[3] + m).min(height)]
}

/// A part of a picture copied out of a bigger one painted for it, `from` and `rect` both in picture pixels.
fn crop(buf: &[u8], from: [u32; 4], rect: [u32; 4]) -> Vec<u8> {
    let stride = ((from[2] - from[0]) * 4) as usize;
    let row = ((rect[2] - rect[0]) * 4) as usize;
    let mut out = Vec::with_capacity(row * (rect[3] - rect[1]) as usize);
    for y in rect[1]..rect[3] {
        let at = (y - from[1]) as usize * stride + ((rect[0] - from[0]) * 4) as usize;
        out.extend_from_slice(&buf[at..at + row]);
    }
    out
}

/// `patch` written into the strip's pixels `into` (width `w`).
fn blit(into: &mut [u8], w: u32, rect: [u32; 4], patch: &[u8]) {
    let row = ((rect[2] - rect[0]) * 4) as usize;
    for (k, y) in (rect[1]..rect[3]).enumerate() {
        let at = (y * w + rect[0]) as usize * 4;
        into[at..at + row].copy_from_slice(&patch[k * row..(k + 1) * row]);
    }
}

/// How the view's own clock tells the time, in milliseconds since it was made.
pub type Clock = Rc<dyn Fn() -> f64>;

/// The real thing: what is awake in a thread.
pub struct Awake {
    // Drop order is the order of the fields, and it matters: the layer's bindings hold JavaScript values, so they go
    // before the context and the runtime (or QuickJS asserts in `JS_FreeRuntime`).
    bind: dom::Bindings,
    ctx: Context,
    rt: Runtime,
    /// What the page started (programs, sockets) ends with it.
    #[allow(dead_code)]
    shell: Option<shell::Guard>,
    pub sh: Arc<Shared>,
    cfg: Cfg,
    doc: DocHandle,
    pub sandbox: Arc<Sandbox>,
    budget: Rc<Budget>,
    painter: Painter,
    pub geom: Geometry,
    clock: Clock,
    redraw: Arc<AtomicBool>,
    /// What the script asked to be woken for, in the view's clock.
    next_wake: Option<f64>,
    next_paint_ok: f64,
    viewport: Rc<RefCell<[f64; 3]>>,
    consecutive_cuts: u32,
    pub stopped: Option<String>,
    wanted: Rc<Cell<bool>>,
    /// The file the document is, for the folder its paths start at.
    folder: PathBuf,
    /// Gone from here once a paint is made of it: a view that was painted at least once.
    painted_once: bool,
    /// Made again after a sleep: its first picture waits, until this time at the latest, for what the scene gives it
    /// back, so that what its place shows meanwhile is not swapped for a page with nothing in it yet.
    hold: Option<f64>,
    /// The `<pleamar-slot>` rectangles last told, as the event's JSON (told again only when they change).
    slots: String,
    theme_css_node: Option<blitz_dom::NodeId>,
    style_css_node: Option<blitz_dom::NodeId>,
    /// What the document looked like at the last paint (to see what changed since), and what changed that is not
    /// painted yet because it is out of sight (picture pixels).
    snap: Option<Snapshot>,
    pending: Vec<[u32; 4]>,
    /// The css of the image's `style:` as last given.
    style_text: Option<String>,
    /// Paint the whole document each time (`PLEAMAR_HTML_PAINT=full`; the tests set it to have the picture to compare).
    pub whole: bool,
    /// The view did something since it last gave back what it keeps only to be quick (see `trim_if_quiet`).
    busy: bool,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// The text of the document and the folder its relative paths start at.
fn read_document(text: &str, dir: &std::path::Path) -> Result<(String, PathBuf, Option<PathBuf>), String> {
    let t = text.trim_start();
    if t.starts_with('<') {
        return Ok((text.to_owned(), dir.to_owned(), None));
    }
    let written = t.trim();
    let path = match written.strip_prefix("file://") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(written),
    };
    let path = if path.is_relative() { dir.join(path) } else { path };
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > super::sandbox::MOST_FILE {
        return Err(format!("{}: too big for a document", path.display()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let folder = path.parent().map(std::path::Path::to_owned).unwrap_or_default();
    Ok((String::from_utf8_lossy(&bytes).into_owned(), folder, Some(path)))
}

impl Awake {
    /// Makes the engine and the document, runs the scripts and paints the first picture. `state` is what the view had
    /// kept (a reload, a waking). Fails with why if there is no document.
    pub fn boot(cfg: &Cfg, sh: &Arc<Shared>, geom: Geometry, clock: Clock, resumed: bool) -> Result<Awake, String> {
        let t0 = Instant::now();
        let (html, folder, file) = read_document(&cfg.text, &cfg.dir)?;
        let sandbox = Sandbox::new(&folder);
        // The network the scene granted, if any: the hosts of its `permissions { }`.
        for h in &cfg.grant.permissions.hosts {
            sandbox.grant_host(h);
        }
        // The pictures of windows: only a `system` document that may use the `thumbnails` service.
        let p = &cfg.grant.permissions;
        sandbox.allow_thumbnails(cfg.grant.system && p.services.iter().any(|s| s == "thumbnails" || s == "thumbnails.*"));
        // What the document is made of, for the reload when one of them changes.
        let mut watched = Vec::new();
        if let Some(f) = &file {
            if let Ok(m) = std::fs::metadata(f).and_then(|m| m.modified()) {
                watched.push((f.clone(), m));
            }
        }
        dom::mem_mark("boot start");
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        dom::mem_mark("Runtime::new");
        rt.set_memory_limit(cfg.limits.memory);
        rt.set_max_stack_size(1 << 20);
        let budget = Rc::new(Budget { deadline: Cell::new(None), tripped: Cell::new(false) });
        {
            let b = budget.clone();
            rt.set_interrupt_handler(Some(Box::new(move || {
                if b.deadline.get().is_some_and(|d| Instant::now() > d) {
                    b.tripped.set(true);
                    return true;
                }
                false
            })));
        }
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        dom::mem_mark("Context::full");
        let redraw = Arc::new(AtomicBool::new(true));
        let (pw, ph) = geom.viewport_px();
        let scheme = if sh.theme.lock().unwrap_or_else(|e| e.into_inner())["scheme"] == "dark" { ColorScheme::Dark } else { ColorScheme::Light };
        let base = url_of_folder(&folder);
        let parsed = HtmlDocument::from_html(
            &html,
            DocumentConfig {
                base_url: base,
                net_provider: Some(Arc::new(Provider(sandbox.clone()))),
                navigation_provider: Some(Arc::new(Nav(sh.clone()))),
                shell_provider: Some(Arc::new(Shell { redraw: redraw.clone() })),
                // Without it `innerHTML` does nothing, and says nothing.
                html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
                font_ctx: Some(cfg.fonts.clone()),
                viewport: Some(Viewport::new(pw, ph, geom.scale, scheme)),
                ..Default::default()
            },
        );
        dom::mem_mark("document parsed");
        let doc = DocHandle::new(parsed.into());
        // Laid out, then again once what is local (pictures, styles, fonts) has arrived.
        doc.with(|d| {
            for _ in 0..3 {
                d.resolve_at_time_origin();
            }
        });
        dom::mem_mark("document laid out");
        let wanted = Rc::new(Cell::new(false));
        let hooks = hooks_for(cfg, sh, &sandbox, &clock, &wanted, &folder, geom);
        let hooks_viewport = hooks.viewport.clone();
        // A canvas draws its text with the fonts of the document (this thread's).
        dom::use_fonts(&cfg.fonts);
        let bind = ctx.with(|c| dom::install(&c, doc.clone(), hooks)).map_err(|e| format!("the page's layer could not be installed: {e}"))?;
        dom::mem_mark("dom::install (JS layer)");
        // What the page may reach beyond itself: `pleamar.sys`, `run`, `spawn`, `fetch`, WebSocket…
        let post: shell::sys::Post = {
            let s = sh.clone();
            Arc::new(move |v| s.post(Msg::Deliver("@sys".to_owned(), v)))
        };
        let guard = ctx.with(|c| shell::install(&c, cfg.grant.clone(), &sandbox, &folder, post, cfg.dry, sh.wanted.clone())).map_err(|e| format!("the page's system layer could not be installed: {e}"))?;
        dom::mem_mark("shell::install");
        let mut me = Awake {
            sh: sh.clone(),
            cfg: cfg.clone(),
            rt,
            ctx,
            shell: Some(guard),
            doc,
            bind,
            sandbox,
            budget,
            painter: Painter::default(),
            geom,
            clock,
            redraw,
            next_wake: None,
            next_paint_ok: 0.0,
            viewport: hooks_viewport,
            consecutive_cuts: 0,
            stopped: None,
            wanted,
            folder,
            painted_once: false,
            hold: None,
            slots: String::new(),
            theme_css_node: None,
            style_css_node: None,
            snap: None,
            pending: Vec::new(),
            style_text: None,
            whole: paint_whole_always(),
            busy: true,
        };
        me.sh.out().watched = watched;
        me.apply_theme_css();
        // The scripts, in the time of the load; `ready` once they ran, with the mistakes (told as they came).
        // (a script that throws is caught inside the layer: told by `report_page_errors`, the next one runs)
        let loaded = me.task("load", cfg.limits.load, |ctx, b| dom::run_scripts(ctx, b));
        if let Some(Err(f)) = loaded {
            me.report(&f);
        }
        dom::mem_mark("scripts run");
        if me.stopped.is_none() {
            me.after_task();
            if resumed {
                me.hold = Some((me.clock)() + MOST_HELD_MS);
            } else {
                let _ = me.paint(true);
            }
        }
        dom::mem_mark("first paint");
        let boot_ms = ms(t0);
        {
            let mut o = me.sh.out();
            o.booted = true;
            o.asleep = false;
            o.stopped = None;
            o.stats.boot_ms = boot_ms;
        }
        me.sh.event(if resumed { "resume" } else { "ready" }, serde_json::json!({ "ms": boot_ms }), EventKind::Status);
        Ok(me)
    }

    /// A task of JavaScript under the view's budget: what it does to the document stays if it ends, and is taken
    /// back if it is cut. `None` if it was cut (or the view is stopped).
    fn task<R>(&mut self, label: &str, patience: Duration, f: impl FnOnce(&rquickjs::Ctx<'_>, &dom::Bindings) -> Result<R, JsFault>) -> Option<Result<R, JsFault>> {
        if self.stopped.is_some() {
            return None;
        }
        let asked = self.redraw.load(Ordering::Acquire);
        self.busy = true;
        self.bind.set_now((self.clock)());
        self.bind.begin_task();
        self.budget.tripped.set(false);
        self.budget.deadline.set(Some(Instant::now() + patience));
        let bind = &self.bind;
        let out = self.ctx.with(|ctx| {
            let r = f(&ctx, bind);
            // The promises that were settled: inside the same patience.
            while ctx.drain_jobs().is_err() {}
            r
        });
        self.budget.deadline.set(None);
        let cut = self.budget.tripped.get() || matches!(&out, Err(e) if e.kind.is_cut());
        if cut {
            // The deadline is down: the layer may run a little JavaScript of its own to put its timers back.
            let bind = &self.bind;
            self.ctx.with(|ctx| bind.abort_task(&ctx));
            // What the cut task threw before it was cut is not told: the task is taken back whole.
            self.bind.take_errors();
            self.bind.take_ran();
            // What the cut task asked to be painted is not wanted: the picture stays the last good one.
            self.redraw.store(asked, Ordering::Release);
            self.consecutive_cuts += 1;
            self.sh.out().stats.cuts += 1;
            let why = match &out {
                Err(e) if e.kind == FaultKind::OutOfMemory => format!("{label}: cut for going past the {} MB it may use", self.cfg.limits.memory >> 20),
                _ => format!("{label}: cut for taking more than {} ms", patience.as_millis()),
            };
            self.sh.log(LogLevel::Error, &why);
            self.sh.event("error", serde_json::json!({ "message": why, "cut": true }), EventKind::Status);
            if self.consecutive_cuts >= CUTS_TO_STOP {
                let reason = format!("stopped after {CUTS_TO_STOP} cuts in a row (the last: {why})");
                self.stop(reason);
            }
            return None;
        }
        self.bind.commit_task();
        // A look at the timers where none was due says nothing of the page: the cuts in a row go on counting (a
        // cut interval comes back at its time, and the third cut in a row stops the view).
        if self.bind.take_ran() > 0 || label != "timers" {
            self.consecutive_cuts = 0;
        }
        self.report_page_errors();
        Some(out)
    }

    fn stop(&mut self, reason: String) {
        self.sh.log(LogLevel::Error, &format!("the view is {reason}; its last good picture stays"));
        self.sh.out().stopped = Some(reason.clone());
        self.sh.event("stopped", serde_json::json!({ "reason": reason }), EventKind::Status);
        self.stopped = Some(reason);
        self.next_wake = None;
    }

    /// A mistake of the script, told to the log and to the scene with its line.
    fn report(&self, f: &JsFault) {
        self.sh.log(LogLevel::Error, &f.describe());
        self.sh.event("error", serde_json::json!({ "message": f.message, "line": f.line, "file": f.file }), EventKind::Status);
    }

    /// What the page threw in the task that just ended and nothing caught (a script, a listener, a timer): the layer
    /// already put it in the log, with its line; the scene is told too (`error`).
    fn report_page_errors(&self) {
        for f in self.bind.take_errors() {
            self.sh.event("error", serde_json::json!({ "message": f.message, "line": f.line, "file": f.file }), EventKind::Status);
        }
    }

    /// After a task: what the script set to wake it for. What is due runs a callback at a time, each under the whole
    /// budget of its own: one that takes too long is cut alone (and what the rest did stays).
    fn after_task(&mut self) {
        if self.stopped.is_some() {
            return;
        }
        let now = (self.clock)();
        let mark = dom::timer_mark(&self.bind);
        // (A page whose callbacks make more of them due each time is let breathe: the rest comes in the next turn.)
        let mut more = false;
        for turn in 0..MOST_CALLBACKS {
            let step = self.task("timers", self.cfg.limits.task, |ctx, b| dom::run_one(ctx, b, now, mark));
            match step {
                Some(Ok(true)) => {
                    more = turn + 1 == MOST_CALLBACKS;
                    continue;
                }
                Some(Ok(false)) => {}
                Some(Err(f)) => self.report(&f),
                // A cut: what was due is tried again soon; a page that is cut three times in a row is stopped.
                None => {
                    self.next_wake = self.stopped.is_none().then(|| (self.clock)() + 50.0);
                    self.wanted.set(false);
                    return;
                }
            }
            break;
        }
        self.next_wake = self.bind.next_wake();
        if more {
            self.next_wake = Some((self.clock)());
        }
        self.wanted.set(false);
    }

    /// Whether anything on the page needs a new picture: Blitz asked for a frame, or something on it moves.
    fn wants_paint(&self) -> bool {
        self.redraw.load(Ordering::Acquire) || self.doc.with(|d| d.is_animating()) || self.pending_seen()
    }

    /// Something that changed out of sight is in sight now.
    fn pending_seen(&self) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        let Some(seen) = self.sh.visible.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return true };
        let (w, h) = self.sh.keep.lock().unwrap_or_else(|e| e.into_inner()).shape.map_or((0, 0), |s| (s.0, s.1));
        seen.iter().any(|v| self.pending.iter().any(|p| overlap(p, &padded(v, w, h)).is_some()))
    }

    fn timestamp(&self) -> Timestamp {
        Timestamp::from_duration(Duration::from_secs_f64(((self.clock)() / 1000.0).max(0.0)))
    }

    /// The document laid out and painted into strips, handed to the frame thread. `first` paints whatever. Only what
    /// changed since the last paint, and is on the screen (or near it), is painted again: see `damage.rs`.
    pub fn paint(&mut self, first: bool) -> bool {
        if self.stopped.is_some() && !first {
            return false;
        }
        let t0 = Instant::now();
        self.busy = true;
        self.redraw.store(false, Ordering::Release);
        let (w, scale, clear) = (self.geom.width.max(1), self.geom.scale, self.cfg.clear);
        let ts = self.timestamp();
        let fixed = self.geom.height;
        let content = self.doc.with(|d| {
            d.resolve_frame(ts);
            d.root_element().final_layout().size.height.max(1.0)
        });
        let most = STRIP_ROWS * MOST_STRIPS;
        let full = (content * scale).ceil().max(1.0) as u32;
        let (height, cut) = if fixed > 0 { (fixed.min(most), fixed > most) } else if full > most { (most, true) } else { (full, false) };
        // Strips: as many rows as a texture takes.
        let mut rows_of = Vec::new();
        let mut top = 0;
        while top < height {
            let rows = STRIP_ROWS.min(height - top);
            rows_of.push((top, rows));
            top += rows;
        }
        let shape = (w, height, scale);
        let mut dropped = Vec::new();
        let (reshaped, pages) = {
            let mut keep = self.sh.keep.lock().unwrap_or_else(|e| e.into_inner());
            let reshaped = keep.shape != Some(shape) || keep.pages.len() != rows_of.len();
            while keep.pages.len() > rows_of.len() {
                dropped.extend(keep.pages.pop());
            }
            while keep.pages.len() < rows_of.len() {
                keep.pages.push(crate::html::alloc_live_page());
            }
            keep.shape = Some(shape);
            (reshaped, keep.pages.clone())
        };

        // What changed: the whole picture, or the places where the document is not what it was.
        let td = Instant::now();
        let whole = [0, 0, w, height];
        let whole_always = self.whole;
        let now_snap = (!whole_always).then(|| self.doc.with(|d| Snapshot::take(d, scale)));
        let (sx, sy) = self.doc.with(|d| {
            let p = d.viewport_scroll();
            ((p.x * scale as f64) as f32, (p.y * scale as f64) as f32)
        });
        let damage = match (&self.snap, &now_snap) {
            (Some(old), Some(now)) if !first && !reshaped && self.painted_once => old.damage(now),
            _ => Damage::Full,
        };
        let bleed = now_snap.as_ref().map_or(0.0, |s| s.bleed);
        self.snap = now_snap;
        let mut todo = std::mem::take(&mut self.pending);
        let mut full_paint = false;
        match damage {
            Damage::Full => {
                todo.clear();
                todo.push(whole);
                full_paint = true;
            }
            Damage::Nothing => {}
            Damage::Rects(rs) => {
                let moved: Vec<damage::Rect> = rs.iter().map(|r| [r[0] - sx, r[1] - sy, r[2] - sx, r[3] - sy]).collect();
                let mut regions = damage::regions(&moved, 0.0, w, height, 4);
                // Most of the picture: one pass over it is cheaper than the parts.
                if regions.iter().map(area).sum::<u64>() * 100 >= area(&whole) * 55 {
                    regions = vec![whole];
                    todo.clear();
                    full_paint = true;
                }
                todo.extend(regions);
            }
        }
        let damage_ms = ms(td);

        // What is seen (and a margin) is painted; the rest waits until it is seen.
        let seen: Vec<[u32; 4]> = match self.sh.visible.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(v) if !first && self.painted_once && !whole_always => v.iter().filter_map(|r| overlap(&padded(r, w, height), &whole)).collect(),
            _ => vec![whole],
        };
        let mut jobs: Vec<[u32; 4]> = Vec::new();
        let mut waiting: Vec<[u32; 4]> = Vec::new();
        for r in todo {
            let mut rest = vec![r];
            for v in &seen {
                if let Some(i) = overlap(&r, v) {
                    jobs.push(i);
                }
                rest = rest.into_iter().flat_map(|x| minus(x, v)).collect();
            }
            waiting.extend(rest);
        }
        // (The same pixels twice are painted once: a region inside another is not asked again.)
        jobs.sort_by_key(|r| std::cmp::Reverse(area(r)));
        let mut once: Vec<[u32; 4]> = Vec::new();
        for r in jobs {
            let mut pieces = vec![r];
            for o in &once {
                pieces = pieces.into_iter().flat_map(|x| minus(x, o)).collect();
            }
            once.extend(pieces);
        }
        let jobs = once;
        if waiting.len() > 8 {
            let all = waiting.iter().fold([u32::MAX, u32::MAX, 0, 0], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
            waiting = vec![all];
        }
        self.pending = waiting;

        // Each region into the strips it falls in: a whole strip is a texture made again, a part is a patch.
        let mut pixels: Vec<(u32, (u32, u32), Vec<u8>)> = Vec::new();
        let mut patches: Vec<Patch> = Vec::new();
        let mut painted_area = 0u64;
        for r in &jobs {
            for (k, (top, rows)) in rows_of.iter().copied().enumerate() {
                let Some(part) = overlap(r, &[0, top, w, top + rows]) else { continue };
                // Painted with room around it (what bleeds into it from what is not in it), and cut to what is asked.
                let grown = [part[0].saturating_sub(bleed.ceil() as u32), part[1].saturating_sub(bleed.ceil() as u32), (part[2] + bleed.ceil() as u32).min(w), (part[3] + bleed.ceil() as u32).min(height)];
                let rgba = self.doc.with(|d| self.painter.region(d, grown, scale, clear));
                let rgba = if grown == part { rgba } else { crop(&rgba, grown, part) };
                painted_area += area(&part);
                let local = [part[0], part[1] - top, part[2], part[3] - top];
                if local == [0, 0, w, rows] {
                    pixels.push((pages[k], (w, rows), rgba));
                } else {
                    patches.push(Patch { page: pages[k], size: (w, rows), rect: local, rgba });
                }
            }
        }
        let skipped = pixels.is_empty() && patches.is_empty() && !reshaped && self.painted_once;
        if skipped {
            // Nothing that shows changed: the card keeps what it has, and is not woken.
            let mut o = self.sh.out();
            o.stats.skipped_paints += 1;
            o.stats.damage_ms += damage_ms;
            return false;
        }
        let links = self.doc.with(|d| collect_links(d));
        // Where the page's `<pleamar-slot>`s are, for the scene to draw its own elements there (`slots` status event).
        let slots = self.doc.with(|d| collect_slots(d)).to_string();
        if slots != self.slots {
            if slots != "[]" || !self.slots.is_empty() {
                self.sh.event("slots", serde_json::from_str(&slots).unwrap_or_default(), EventKind::Status);
            }
            self.slots = slots;
        }
        let strips: Vec<Strip> = rows_of.iter().enumerate().map(|(k, (top, rows))| Strip { page: pages[k], top: *top, height: *rows }).collect();
        let view = Arc::new(View { width: w, height, scale, cut, strips, links, elements: Vec::new(), text: String::new() });
        self.painted_once = true;
        let took = ms(t0);
        {
            let mut o = self.sh.out();
            // The styles, scripts and pictures it has read since: a change in any of them starts the view again.
            for f in self.sandbox.read_files() {
                if !o.watched.iter().any(|(p, _)| *p == f) {
                    if let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) {
                        o.watched.push((f, m));
                    }
                }
            }
            // A paint the frame thread never took: what it dropped is still to be dropped, and its textures are out of date.
            let (before, mut dropped, mut base, mut base_patches) = match o.painted.take() {
                Some(p) => (p.reshaped, [p.dropped, dropped].concat(), p.pixels, p.patches),
                None => (false, dropped, Vec::new(), Vec::new()),
            };
            dropped.sort_unstable();
            dropped.dedup();
            dropped.retain(|d| !view.strips.iter().any(|s| s.page == *d));
            // What the last paint made is the base: a whole strip replaces what was for it, a part is written over it
            // (or kept, to be written over the texture the card has).
            let fits = |page: u32, size: (u32, u32)| view.strips.iter().any(|s| s.page == page && (view.width, s.height) == size);
            base.retain(|b| fits(b.0, b.1));
            base_patches.retain(|p| fits(p.page, p.size));
            for (page, size, rgba) in pixels {
                base_patches.retain(|p| p.page != page);
                match base.iter_mut().find(|b| b.0 == page) {
                    Some(b) => *b = (page, size, rgba),
                    None => base.push((page, size, rgba)),
                }
            }
            for patch in patches {
                match base.iter_mut().find(|b| b.0 == patch.page && b.1 == patch.size) {
                    Some(b) => blit(&mut b.2, patch.size.0, patch.rect, &patch.rgba),
                    None => base_patches.push(patch),
                }
            }
            let bytes = base.iter().map(|b| b.2.len() as u64).sum::<u64>() + base_patches.iter().map(|p| p.rgba.len() as u64).sum::<u64>();
            o.painted = Some(Painted { view, pixels: base, patches: base_patches, reshaped: reshaped || before, dropped });
            o.stats.paints += 1;
            if full_paint { o.stats.full_paints += 1 } else { o.stats.partial_paints += 1 }
            let _ = bytes;
            o.stats.bytes += painted_area * 4;
            o.stats.damage_ms += damage_ms;
            o.stats.paint_ms += took;
            o.stats.last_paint_ms = took;
            o.stats.width = w;
            o.stats.height = height;
            o.stats.js_bytes = self.rt.memory_usage().memory_used_size as u64;
        }
        self.next_paint_ok = (self.clock)() + FRAME_MS;
        (self.sh.wake_render)();
        true
    }

    /// The page is about to be put down (it has not been seen for a while): `pleamar.on("sleep", …)` is its last
    /// word, the time to put into `pleamar.state` what it wants back (its variables go with the engine).
    pub fn going_to_sleep(&mut self) {
        self.deliver("sleep", serde_json::Value::Null);
    }

    /// The picture as it is now, whole and compressed, for the place to show while the view is down and the card has
    /// let go of its textures. `None` if it was never painted, was stopped, or comes out too big to keep.
    pub fn still(&mut self) -> Option<Still> {
        if !self.painted_once || self.stopped.is_some() {
            return None;
        }
        let (pages, shape) = {
            let k = self.sh.keep.lock().unwrap_or_else(|e| e.into_inner());
            (k.pages.clone(), k.shape?)
        };
        let (w, height, scale) = shape;
        let (clear, ts) = (self.cfg.clear, self.timestamp());
        self.doc.with(|d| d.resolve_frame(ts));
        let mut strips = Vec::new();
        let mut top = 0;
        let mut total = 0;
        for page in pages {
            if top >= height {
                break;
            }
            let rows = STRIP_ROWS.min(height - top);
            let rgba = self.doc.with(|d| self.painter.region(d, [0, top, w, top + rows], scale, clear));
            let mut png = Vec::new();
            let enc = image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
            image::ImageEncoder::write_image(enc, &rgba, w, rows, image::ExtendedColorType::Rgba8).ok()?;
            total += png.len();
            if total > MOST_STILL {
                return None;
            }
            strips.push((page, (w, rows), png));
            top += rows;
        }
        Some(Still { strips })
    }

    /// What to do after anything: timers due, a paint if one is wanted and it is time. Returns when to be woken next
    /// (in the view's clock), if ever.
    pub fn settle(&mut self) -> Option<f64> {
        if self.stopped.is_some() {
            return None;
        }
        let now = (self.clock)();
        if self.next_wake.is_some_and(|t| t <= now) || self.wanted.get() {
            self.after_task();
        }
        let now = (self.clock)();
        if self.hold.is_some_and(|t| now < t) {
            let until = self.hold;
            return self.next_wake.into_iter().chain(until).reduce(f64::min);
        }
        self.hold = None;
        let wants = self.wants_paint() || !self.painted_once;
        if wants && now >= self.next_paint_ok {
            let _ = self.paint(false);
        }
        let now = (self.clock)();
        let animating = self.doc.with(|d| d.is_animating());
        let mut wake = self.next_wake;
        if wants || animating {
            let at = self.next_paint_ok.max(now);
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        self.trim_if_quiet(wake, now);
        wake
    }

    /// When nothing is due for a while, gives back what the view keeps only to be quick: the painter's renderers, the garbage
    /// of the script engine and what the allocator holds free. Once for each stretch of work: a view that animates is not trimmed.
    fn trim_if_quiet(&mut self, wake: Option<f64>, now: f64) {
        const QUIET_MS: f64 = 400.0;
        if !self.busy || wake.is_some_and(|w| w - now < QUIET_MS) {
            return;
        }
        self.busy = false;
        self.painter.trim();
        self.rt.run_gc();
        crate::alloc_report::give_back();
    }

    pub fn has_painted(&self) -> bool {
        self.painted_once
    }

    /// The scene has told a held view something: its first picture goes in a moment, with whatever else comes with it.
    fn told(&mut self) {
        let soon = (self.clock)() + FRAME_MS;
        self.hold = self.hold.map(|t| t.min(soon));
    }

    /// An input of the scene into the document.
    pub fn input(&mut self, i: Input) {
        if self.stopped.is_some() {
            return;
        }
        let ts = self.timestamp();
        let events: Vec<UiEvent> = match i {
            Input::Move { x, y } => vec![UiEvent::new(UiEventData::PointerMove(pointer(x, y, 0, true)), ts)],
            Input::Leave => vec![UiEvent::new(UiEventData::PointerLeave(pointer(-1.0, -1.0, 0, false)), ts)],
            Input::Down { x, y, button } => vec![UiEvent::new(UiEventData::PointerMove(pointer(x, y, 1 << button.min(2), true)), ts), UiEvent::new(UiEventData::PointerDown(pointer_button(x, y, button, true)), ts)],
            Input::Up { x, y, button } => vec![UiEvent::new(UiEventData::PointerUp(pointer_button(x, y, button, false)), ts)],
            Input::Wheel { x, y, dx, dy } => vec![UiEvent::new(UiEventData::Wheel(wheel(x, y, dx, dy)), ts)],
            Input::Key(k) => {
                let ev = key_event(&k);
                vec![UiEvent::new(if k.down { UiEventData::KeyDown(ev) } else { UiEventData::KeyUp(ev) }, ts)]
            }
            Input::Ime { delete, commit, preedit } => {
                // In the order the protocol gives: what is taken back, what is written, what is still composing.
                let mut v = Vec::new();
                let mut push = |e: BlitzImeEvent| v.push(UiEvent::new(UiEventData::Ime(e), ts));
                // An empty preedit first clears the old one, as winit does before a commit or a deletion.
                if commit.is_some() || delete != (0, 0) {
                    push(BlitzImeEvent::Preedit(String::new(), None));
                }
                if delete != (0, 0) {
                    push(BlitzImeEvent::DeleteSurrounding { before_bytes: delete.0, after_bytes: delete.1 });
                }
                if let Some(t) = commit {
                    push(BlitzImeEvent::Commit(t));
                }
                if let Some((t, cur)) = preedit {
                    push(BlitzImeEvent::Preedit(t, cur));
                }
                v
            }
            Input::Blur => {
                self.doc.with(|d| d.clear_focus());
                *self.sh.caret.lock().unwrap() = None;
                return;
            }
        };
        // Blitz works out the target from the layout as it stands: the document is laid out first.
        self.doc.with(|d| d.resolve_frame(ts));
        for ev in events {
            let step = self.task("event", self.cfg.limits.task, |ctx, b| dom::dispatch(ctx, b, ev));
            if let Some(Err(f)) = step {
                self.report(&f);
            }
            if self.stopped.is_some() {
                return;
            }
        }
        self.note_caret();
    }

    /// Remember where the text cursor of the focused field is (for the input method's window).
    fn note_caret(&mut self) {
        let ts = self.timestamp();
        let now = self.doc.with(|d| {
            d.resolve_frame(ts);
            let id = d.get_focussed_node_id()?;
            let node = d.get_node(id)?;
            let data = node.element_data()?.text_input_data()?;
            let o = node.absolute_position(0.0, 0.0);
            let l = node.final_layout();
            let scale = data.editor.get_scale().max(0.01);
            let c = data.editor.cursor_geometry(1.5)?;
            let (px, py) = (l.border.left + l.padding.left, l.border.top + l.padding.top);
            let scroll = data.scroll_offset;
            let x = if data.is_multiline { o.x + px + c.x0 as f32 / scale } else { o.x + px + c.x0 as f32 / scale - scroll };
            let y = if data.is_multiline { o.y + py + c.y0 as f32 / scale - scroll } else { o.y + py + c.y0 as f32 / scale };
            Some([x, y, ((c.x1 - c.x0) as f32 / scale).max(1.0), ((c.y1 - c.y0) as f32 / scale).max(1.0)])
        });
        *self.sh.caret.lock().unwrap() = now;
    }

    /// A message of the scene to the script.
    pub fn deliver(&mut self, name: &str, msg: serde_json::Value) {
        if msg.to_string().len() > MOST_MESSAGE {
            self.sh.log(LogLevel::Error, &format!("html.post(\"{name}\"): the message is over {MOST_MESSAGE} bytes"));
            return;
        }
        let step = self.task("message", self.cfg.limits.task, |ctx, b| {
            dom::deliver(ctx, b, name, msg)
        });
        if let Some(Err(f)) = step {
            self.report(&f);
        }
    }

    /// The scene's viewport changed.
    pub fn resize(&mut self, g: Geometry) {
        if g == self.geom {
            return;
        }
        self.geom = g;
        let (pw, ph) = g.viewport_px();
        let scheme = self.scheme();
        self.doc.with(|d| d.set_viewport(Viewport::new(pw, ph, g.scale, scheme)));
        if let Ok(mut v) = self.viewport.try_borrow_mut() {
            *v = [g.width as f64 / g.scale as f64, ph as f64 / g.scale as f64, g.scale as f64];
        }
        self.redraw.store(true, Ordering::Release);
    }

    fn scheme(&self) -> ColorScheme {
        if self.sh.theme.lock().unwrap_or_else(|e| e.into_inner())["scheme"] == "dark" { ColorScheme::Dark } else { ColorScheme::Light }
    }

    /// The scene's theme changed: the scheme of the document, its variables, and what the script is told.
    pub fn theme(&mut self, t: serde_json::Value) {
        *self.sh.theme.lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
        let (pw, ph) = self.geom.viewport_px();
        let scheme = self.scheme();
        self.doc.with(|d| d.set_viewport(Viewport::new(pw, ph, self.geom.scale, scheme)));
        self.apply_theme_css();
        self.deliver("theme", t);
        self.redraw.store(true, Ordering::Release);
    }

    /// The theme's variables as a `:root { --name: value }` rule in a style of the document's own.
    fn apply_theme_css(&mut self) {
        let theme = self.sh.theme.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // A slot is a block unless the page says otherwise (`:where` has no weight: any rule of the page wins).
        let mut css = String::from(":where(pleamar-slot) { display: block; } :root {");
        if let Some(vars) = theme["vars"].as_object() {
            for (k, v) in vars {
                let k: String = k.trim_start_matches('-').chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
                let v = match v {
                    serde_json::Value::String(s) => s.replace([';', '{', '}'], ""),
                    other => other.to_string(),
                };
                css.push_str(&format!(" --{k}: {v};"));
            }
        }
        css.push_str(" }");
        self.theme_css_node = Some(self.put_style(self.theme_css_node, &css));
    }

    /// The CSS of the image's `style:`: laid over the document's own.
    pub fn style(&mut self, css: &str) {
        self.style_text = Some(css.to_owned());
        self.style_css_node = Some(self.put_style(self.style_css_node, css));
        self.redraw.store(true, Ordering::Release);
    }

    /// A `<style>` of ours at the end of the head, with this text (made the first time, its text set after).
    fn put_style(&mut self, node: Option<blitz_dom::NodeId>, css: &str) -> blitz_dom::NodeId {
        self.doc.with(|d| {
            if let Some(n) = node.filter(|n| d.get_node(*n).is_some()) {
                if let Some(t) = d.get_node(n).and_then(|e| e.children.first().copied()) {
                    d.mutate().set_node_text(t, css);
                }
                // The text of a style element does not make its sheet again by itself.
                d.upsert_stylesheet_for_node(n);
                return n;
            }
            let head = d.query_selector("head").ok().flatten().unwrap_or_else(|| d.root_element().id);
            let mut m = d.mutate();
            let style = m.create_element(blitz_dom::QualName::new(None, blitz_dom::ns!(html), local_name!("style")), Vec::new());
            let text = m.create_text_node(css);
            m.append_children(style, &[text]);
            m.append_children(head, &[style]);
            style
        })
    }

    /// The elements of the document where they are now, and the words it says.
    pub fn elements(&mut self) -> (Vec<crate::html::ElementInfo>, String) {
        let ts = self.timestamp();
        let scale = self.geom.scale;
        self.doc.with(|d| {
            d.resolve_frame(ts);
            crate::html::collect_elements(d, scale)
        })
    }

    pub fn style_text(&self) -> Option<&str> {
        self.style_text.as_deref()
    }

    pub fn memory(&self) -> u64 {
        self.rt.memory_usage().memory_used_size as u64
    }

    pub fn folder(&self) -> &std::path::Path {
        &self.folder
    }

    /// When to wake next, with nothing else known.
    pub fn next_wake(&self) -> Option<f64> {
        self.next_wake
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }
}

fn hooks_for(cfg: &Cfg, sh: &Arc<Shared>, sandbox: &Arc<Sandbox>, clock: &Clock, wanted: &Rc<Cell<bool>>, folder: &std::path::Path, geom: Geometry) -> HostHooks {
    let viewport = Rc::new(RefCell::new([geom.width as f64 / geom.scale as f64, geom.viewport_px().1 as f64 / geom.scale as f64, geom.scale as f64]));
    let (s1, s2, s3, s4, s5) = (sh.clone(), sh.clone(), sh.clone(), sh.clone(), sh.clone());
    let (sb, w, c) = (sandbox.clone(), wanted.clone(), clock.clone());
    HostHooks {
        now: c,
        emit: Rc::new(move |name, value| s1.event(name, value, EventKind::Script)),
        state_get: Rc::new(move || s2.state.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        state_set: Rc::new(move |v| {
            if v.to_string().len() > MOST_MESSAGE {
                s3.log(LogLevel::Error, &format!("pleamar.state.set: the state is over {MOST_MESSAGE} bytes"));
                return;
            }
            *s3.state.lock().unwrap_or_else(|e| e.into_inner()) = v.clone();
            s3.event("state", v, EventKind::Status);
        }),
        theme: Rc::new(move || s4.theme.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        log: Rc::new(move |level, text| s5.log(level, text)),
        wake: Rc::new(move || w.set(true)),
        read_text: Rc::new(move |p| sb.read_text(p)),
        base_dir: Rc::from(folder),
        name: Rc::from(cfg.name.as_str()),
        system: cfg.system,
        viewport,
    }
}

fn url_of_folder(folder: &std::path::Path) -> Option<String> {
    blitz_traits::net::Url::from_directory_path(folder).ok().map(|u| u.to_string())
}

/// The links of the document where they are, in CSS pixels from its top left corner (as the static document's).
pub fn collect_links(doc: &BaseDocument) -> Vec<Link> {
    let mut links = Vec::new();
    doc.visit(|_, node| {
        let Some(e) = node.element_data() else { return };
        if e.name.local != local_name!("a") {
            return;
        }
        let Some(href) = e.attr(local_name!("href")).map(str::trim) else { return };
        if href.is_empty() || href.starts_with('#') || href.len() >= 11 && href[..11].eq_ignore_ascii_case("javascript:") {
            return;
        }
        let href: Arc<str> = href.into();
        let mut add = |l: f32, t: f32, r: f32, b: f32| {
            if r > l && b > t {
                links.push(Link { rect: [l, t, r, b], href: href.clone() });
            }
        };
        match (node.inline_fragment_boxes(), node.inline_root_ancestor()) {
            (Some(boxes), Some(root)) => {
                let o = root.absolute_position(0.0, 0.0);
                for b in boxes {
                    add(o.x + b.left, o.y + b.top, o.x + b.right, o.y + b.bottom);
                }
            }
            _ => {
                let (o, s) = (node.absolute_position(0.0, 0.0), node.final_layout().size);
                add(o.x, o.y, o.x + s.width, o.y + s.height);
            }
        }
    });
    links
}

/// The `<pleamar-slot id="x">` elements of the page and where each is, in document pixels: `[{id, x, y, width, height}]`.
pub fn collect_slots(doc: &BaseDocument) -> serde_json::Value {
    let mut out = Vec::new();
    doc.visit(|_, node| {
        let Some(e) = node.element_data() else { return };
        if &*e.name.local != "pleamar-slot" {
            return;
        }
        let id = e.attr(local_name!("id")).unwrap_or_default();
        let (o, s) = (node.absolute_position(0.0, 0.0), node.final_layout().size);
        out.push(serde_json::json!({ "id": id, "x": o.x, "y": o.y, "width": s.width, "height": s.height }));
    });
    serde_json::Value::Array(out)
}

fn coords(x: f32, y: f32) -> PointerCoords {
    PointerCoords { page_x: x, page_y: y, screen_x: x, screen_y: y, client_x: x, client_y: y }
}

fn button_of(b: u8) -> (MouseEventButton, MouseEventButtons) {
    match b {
        0 => (MouseEventButton::Main, MouseEventButtons::Primary),
        1 => (MouseEventButton::Secondary, MouseEventButtons::Secondary),
        _ => (MouseEventButton::Auxiliary, MouseEventButtons::Auxiliary),
    }
}

/// A pointer that moves; `held` the buttons down (bits of the scene's: 1 left, 2 right, 4 middle).
fn pointer(x: f32, y: f32, held: u8, down: bool) -> BlitzPointerEvent {
    let mut buttons = MouseEventButtons::None;
    for (bit, b) in [(1u8, MouseEventButtons::Primary), (2, MouseEventButtons::Secondary), (4, MouseEventButtons::Auxiliary)] {
        if held & bit != 0 {
            buttons |= b;
        }
    }
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: coords(x, y),
        button: MouseEventButton::Main,
        buttons,
        mods: Default::default(),
        details: PointerDetails { pressure: if down && held != 0 { 0.5 } else { 0.0 }, ..Default::default() },
        element: Point::default(),
        active_pointers: Default::default(),
    }
}

fn pointer_button(x: f32, y: f32, b: u8, down: bool) -> BlitzPointerEvent {
    let (button, buttons) = button_of(b);
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: coords(x, y),
        button,
        buttons: if down { buttons } else { MouseEventButtons::None },
        mods: Default::default(),
        details: PointerDetails { pressure: if down { 0.5 } else { 0.0 }, ..Default::default() },
        element: Point::default(),
        active_pointers: Default::default(),
    }
}

fn wheel(x: f32, y: f32, dx: f32, dy: f32) -> BlitzWheelEvent {
    BlitzWheelEvent {
        // A notch of the scene's wheel is a few lines of text.
        delta: BlitzWheelDelta::Lines(dx as f64, dy as f64),
        phase: Default::default(),
        source: BlitzWheelSource::Wheel,
        coords: coords(x, y),
        buttons: MouseEventButtons::None,
        mods: Default::default(),
        element: Point::default(),
    }
}

/// The loop of a view's thread: wait for a message or the next wake, deal with it, settle. Ends with what to do next.
pub enum Exit {
    Quit,
    Suspend,
    /// Down, and the thread with it (it was already awake again by a reload when the deep sleep came).
    Deep,
    Reload,
}

/// The messages of one turn of the loop. `real` waits on the system's clock for the timers; a film's clock is
/// virtual and only moves when a round says so (`Msg::Tick`).
pub fn run(a: &mut Awake, rx: &Receiver<Msg>, virtual_clock: bool) -> Exit {
    loop {
        a.sh.idle.store(true, Ordering::Release);
        let wake = a.settle();
        let msg = match (wake, virtual_clock) {
            (Some(at), false) => {
                let wait = (at - (a.clock)()).max(0.0);
                match rx.recv_timeout(Duration::from_secs_f64(wait / 1000.0)) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Exit::Quit,
                }
            }
            _ => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return Exit::Quit,
            },
        };
        a.sh.idle.store(false, Ordering::Release);
        match msg {
            None => {}
            Some(Msg::Quit) => return Exit::Quit,
            Some(Msg::Suspend) => return Exit::Suspend,
            Some(Msg::Deep) => return Exit::Deep,
            Some(Msg::Reload) => return Exit::Reload,
            Some(Msg::Restart) => {
                if a.stopped.is_some() {
                    return Exit::Reload;
                }
            }
            Some(Msg::Resume) | Some(Msg::Visible) => {}
            Some(Msg::Elements(reply)) => {
                let _ = reply.send(a.elements());
            }
            Some(Msg::Input(i)) => a.input(i),
            Some(Msg::Resize(g)) => a.resize(g),
            Some(Msg::Deliver(name, v)) => {
                a.deliver(&name, v);
                a.told();
            }
            Some(Msg::Theme(t)) => {
                a.theme(t);
                a.told();
            }
            Some(Msg::Style(css)) => a.style(&css),
            Some(Msg::Tick(reply)) => {
                // The film's round: everything before it is done, and the timers and the paint that are due.
                a.settle();
                let _ = reply.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// The CPU a thread has used, in clock ticks (user + system), from /proc.
    #[cfg(target_os = "linux")]
    fn thread_ticks() -> u64 {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        let after = &stat[stat.rfind(')').unwrap() + 2..];
        let f: Vec<&str> = after.split(' ').collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    }

    /// A view on the real clock, left alone: the ticks its thread used while it waited, for a page with `script`.
    #[cfg(target_os = "linux")]
    fn idle_ticks(script: &str, wait: Duration) -> u64 {
        let html = format!("<body><p id='p'>idle</p><script>{script}</script></body>");
        std::thread::scope(|s| {
            s.spawn(|| {
                let cfg = Cfg { name: "idle".into(), text: html.clone(), dir: std::env::temp_dir(), clear: false, system: false, fonts: FontContext::default(), limits: crate::html_js::Limits::for_view(false), grant: Grant::default(), dry: false };
                let sh = Shared::new("idle", Box::new(|| {}));
                let t0 = Instant::now();
                let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
                let mut a = Awake::boot(&cfg, &sh, Geometry { width: 300, height: 0, scale: 1.0 }, clock, false).expect("boots");
                let (tx, rx) = std::sync::mpsc::channel::<Msg>();
                // Ends after `wait`: the quit comes from another thread.
                let quit = tx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    let _ = quit.send(Msg::Quit);
                });
                // Settle what the boot left to do, then count what the waiting costs.
                a.settle();
                let before = thread_ticks();
                let t = Instant::now();
                run(&mut a, &rx, false);
                assert!(t.elapsed() >= wait / 2);
                let used = thread_ticks() - before;
                *RESULT.lock().unwrap() = used;
            });
        });
        let used = *RESULT.lock().unwrap();
        used
    }

    static RESULT: Mutex<u64> = Mutex::new(0);

    /// A view on a clock of the test's own: made, and its picture read as it is.
    fn view_on(html: &str, geom: Geometry, whole: bool) -> (Awake, Rc<Cell<f64>>, Arc<Shared>) {
        let cfg = Cfg { name: "lock".into(), text: html.to_owned(), dir: std::env::temp_dir(), clear: false, system: false, fonts: FontContext::default(), limits: crate::html_js::Limits::for_view(false), grant: Grant::default(), dry: false };
        let sh = Shared::new("lock", Box::new(|| {}));
        let now = Rc::new(Cell::new(0.0f64));
        let clock: Clock = {
            let n = now.clone();
            Rc::new(move || n.get())
        };
        let mut a = Awake::boot(&cfg, &sh, geom, clock, false).expect("boots");
        a.whole = whole;
        (a, now, sh)
    }

    /// What the view has painted so far, strip after strip (what is not taken by the frame thread is kept whole).
    fn picture(sh: &Arc<Shared>) -> Vec<u8> {
        let o = sh.out();
        o.painted.as_ref().map(|p| p.pixels.iter().flat_map(|x| x.2.iter().copied()).collect()).unwrap_or_default()
    }

    fn first_difference(a: &[u8], b: &[u8], width: u32) -> String {
        if a.len() != b.len() {
            return format!("sizes {} and {}", a.len(), b.len());
        }
        match a.iter().zip(b).position(|(x, y)| x != y) {
            Some(i) => format!("first at pixel ({}, {}): {:?} against {:?}", (i / 4) as u32 % width, (i / 4) as u32 / width, &a[i / 4 * 4..i / 4 * 4 + 4], &b[i / 4 * 4..i / 4 * 4 + 4]),
            None => String::new(),
        }
    }

    /// The same page run twice on the same clock, once painting what changed and once all of it, with the same
    /// inputs, and the two pictures compared at every step. Returns what the first one did: (partial paints, skipped).
    fn same_both_ways(html: &str, geom: Geometry, steps: u32, tolerance: u8, input: impl Fn(u32) -> Vec<Input>) -> (u64, u64, u64) {
        let (mut a, na, sa) = view_on(html, geom, false);
        let (mut b, nb, sb) = view_on(html, geom, true);
        assert_eq!(picture(&sa), picture(&sb), "the first picture is the same");
        for i in 1..=steps {
            let t = i as f64 * 1000.0 / 60.0;
            na.set(t);
            nb.set(t);
            for e in input(i) {
                a.input(e.clone());
                b.input(e);
            }
            a.settle();
            b.settle();
            let (pa, pb) = (picture(&sa), picture(&sb));
            let worst = if pa.len() == pb.len() { pa.iter().zip(&pb).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0) } else { 255 };
            assert!(worst <= tolerance, "step {i}: painted in parts, the picture differs from the whole one by {worst}: {}", first_difference(&pa, &pb, geom.width));
        }
        let o = sa.out();
        (o.stats.partial_paints, o.stats.skipped_paints, o.stats.full_paints)
    }

    const LIVELY: &str = r#"<body style="margin:0;padding:8px;font:14px sans-serif;background:#fff;color:#222"><style>.on{color:#c00} .on + .sib{background:#fe8} .card{box-shadow:0 4px 12px rgba(0,0,0,.4);padding:8px;margin:12px;border-radius:8px;background:#eef}</style>
<div id=clk style="font:22px monospace">0</div>
<div style="height:10px;background:#ddd;margin:6px 0"><div id=fill style="height:10px;width:0;background:#38f"></div></div>
<ul id=list></ul>
<p id=para>one two three four five six seven eight nine ten eleven twelve thirteen <b id=bold>bold</b> and <i>italic</i> text that wraps over some lines</p>
<div class=card>card <span id=card>0</span></div>
<div id=a>A</div><div class=sib id=b>B</div>
<script>
var $=function(i){return document.getElementById(i)};var k=0;
setInterval(function(){k++;
 $('clk').textContent=String(k);
 $('fill').style.width=(k*7%200)+'px';
 if(k%3==0){var li=document.createElement('li');li.textContent='item '+k;$('list').appendChild(li)}
 if(k%7==0&&$('list').firstChild)$('list').removeChild($('list').firstChild);
 $('bold').textContent='bold'+(k%5==0?' much longer':'');
 $('card').textContent=String(k);
 $('a').className=k%4<2?'on':'';
 if(k%11==0)$('para').style.fontSize=(14+(k%3))+'px';
},100);
</script></body>"#;

    /// A partial paint is the same picture as a whole one, at the scale of a pixel and at one and a half, with a
    /// shadow, a sibling selector, text that wraps, boxes that come, go and grow.
    #[test]
    fn a_partial_repaint_is_the_same_picture_as_a_whole_one() {
        // Without the shadow the two pictures are the same to the last bit; the blur of a shadow is worked out from
        // coordinates that are not the same in a part as in the whole (it may be a level off in a few pixels).
        let flat = LIVELY.replace("box-shadow:0 4px 12px rgba(0,0,0,.4);", "");
        for scale in [1.0f32, 1.5] {
            let (partial, skipped, full) = same_both_ways(&flat, Geometry { width: (320.0 * scale) as u32, height: 0, scale }, 150, 1, |_| Vec::new());
            println!("scale {scale}: {partial} partial paints, {skipped} with nothing to paint, {full} whole");
            assert!(partial > 5, "at scale {scale} it painted parts {partial} times");
            same_both_ways(LIVELY, Geometry { width: (320.0 * scale) as u32, height: 0, scale }, 150, 1, |_| Vec::new());
        }
        // And in a box of its own height, with the pointer going over it (hover is a change of style).
        let hover = |i: u32| if i % 10 == 0 { vec![Input::Move { x: 30.0 + (i % 50) as f32, y: 40.0 + (i % 30) as f32 }] } else { Vec::new() };
        same_both_ways(&flat, Geometry { width: 320, height: 240, scale: 1.0 }, 100, 1, hover);
    }

    /// What is replaced by an equal thing is not painted again: a whole list written again by `innerHTML` with one
    /// number changed paints the one number (this is the shape of the bench page).
    #[test]
    fn what_is_written_again_equal_is_not_painted() {
        let html = r#"<body style="margin:0;padding:10px;font:13px sans-serif;background:#fff;color:#222"><div id=clk style="font:22px monospace">0</div><div id=list></div><script>
var items=[];for(var i=0;i<30;i++)items.push({n:'Tarea '+i,d:(i*7)%100});
function draw(){document.getElementById('list').innerHTML=items.map(function(x){return "<div class='c' style='padding:4px 8px;margin:3px 0;border:1px solid #ccc;border-radius:6px'><b>"+x.n+"</b> <span>"+x.d+" %</span></div>"}).join('')}
draw();var k=0;setInterval(function(){k++;document.getElementById('clk').textContent=String(k);items[k%30].d=(items[k%30].d+1)%100;draw()},500);</script></body>"#;
        let (partial, _, _) = same_both_ways(html, Geometry { width: 300, height: 380, scale: 1.0 }, 240, 1, |_| Vec::new());
        assert!(partial >= 6, "the list changed {partial} times in four seconds");
    }

    /// A document taller than a strip, seen only in part: the part that changes out of sight waits, and is painted
    /// when it comes into sight; at the end the picture is the whole one.
    #[test]
    fn what_changes_out_of_sight_is_painted_when_it_is_seen() {
        let rows: String = (0..60).map(|i| format!("<div id=r{i} style='height:200px;background:#{:02x}ee{:02x}'>row {i}</div>", 0x40 + i * 3, 0xff - i * 3)).collect();
        let html = format!("<body style='margin:0;font:16px sans-serif'>{rows}<script>var k=0;setInterval(function(){{k++;document.getElementById('r55').textContent='row 55 at '+k;document.getElementById('r1').style.background=k%2?'#f00':'#0f0'}},100)</script></body>");
        let geom = Geometry { width: 200, height: 0, scale: 1.0 };
        let (mut a, na, sa) = view_on(&html, geom, false);
        let (mut b, nb, sb) = view_on(&html, geom, true);
        // Only the top is seen.
        *sa.visible.lock().unwrap() = Some(vec![[0, 0, 200, 600]]);
        for i in 1..=12u32 {
            let t = i as f64 * 100.0 + 10.0;
            na.set(t);
            nb.set(t);
            a.settle();
            b.settle();
        }
        let (pa, pb) = (picture(&sa), picture(&sb));
        // The top (what is seen and a margin) is as it should be; row 55 (11000 pixels down) is not.
        let top = 200 * 4 * 700;
        assert!(pa[..top] == pb[..top], "the part in sight is the same: {}", first_difference(&pa[..top], &pb[..top], 200));
        assert!(pa != pb, "what changed out of sight is not painted yet");
        assert!(!a.pending.is_empty(), "and it waits");
        // Now it is seen.
        *sa.visible.lock().unwrap() = Some(vec![[0, 10600, 200, 11200]]);
        na.set(1300.0);
        nb.set(1300.0);
        a.settle();
        b.settle();
        let (pa, pb) = (picture(&sa), picture(&sb));
        let seen = 200 * 4 * 10000..200 * 4 * 11800;
        assert!(pa[seen.clone()] == pb[seen.clone()], "once seen it is painted: {}", first_difference(&pa[seen.clone()], &pb[seen.clone()], 200));
    }

    /// `style:`: css of the scene laid over the document and changed with no new load (the page keeps its state).
    #[test]
    fn the_scenes_css_is_worn_and_changes_with_no_new_load() {
        let html = "<body style='margin:0'><div id='b' style='width:40px;height:20px;background:var(--accent,#00f)'></div><script>pleamar.emit('loaded', 1); var n = 0; setInterval(function () { n++; }, 100);</script></body>";
        let geom = Geometry { width: 100, height: 0, scale: 1.0 };
        let (mut a, now, sh) = view_on(html, geom, false);
        let corner = |sh: &Arc<Shared>| {
            let o = sh.out();
            let rgba = &o.painted.as_ref().unwrap().pixels[0].2;
            [rgba[(5 * 100 + 5) * 4], rgba[(5 * 100 + 5) * 4 + 1], rgba[(5 * 100 + 5) * 4 + 2]]
        };
        assert_eq!(corner(&sh), [0, 0, 255], "the page's own colour without css");
        a.style(":root { --accent: #f00 }");
        now.set(50.0);
        a.settle();
        assert_eq!(corner(&sh), [255, 0, 0], "the scene's css is worn");
        a.style(":root { --accent: #0f0 }");
        now.set(100.0);
        a.settle();
        assert_eq!(corner(&sh), [0, 255, 0], "and changed again");
        let loads = sh.out().events.iter().filter(|e| e.name == "loaded").count();
        assert_eq!(loads, 1, "the document was not loaded again");
    }

    /// «Rest = 0 % CPU»: a page with nothing scheduled costs its thread nothing while it waits, and one with a
    /// timer a second apart costs next to nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_view_at_rest_uses_no_cpu() {
        let none = idle_ticks("", Duration::from_secs(3));
        assert!(none <= 1, "a page with nothing scheduled used {none} ticks (10 ms each) in 3 s");
        let timer = idle_ticks("let n = 0; setInterval(function () { n++; document.getElementById('p').textContent = 'tick ' + n; }, 1000);", Duration::from_secs(3));
        println!("idle view: {none} ticks with nothing, {timer} ticks with a 1 s timer, in 3 s");
        assert!(timer <= 8, "a 1 s timer used {timer} ticks in 3 s");
    }
}
