//! `image NAME = html from TEXT`: an HTML document drawn inside a scene (a received e-mail as it
//! came, a page of help, a rich notification), made by Blitz without JavaScript.
//!
//! The frame thread never lays a document out nor paints it. What it does, when the drawing meets
//! the element (`gpu.rs`, `Instr::Html`), is ask `view` for the document the text says, at the
//! width it is drawn at (in the card's pixels) and the scale of its monitor. That is one entry of a
//! cache keyed by those three things; the first time, the answer is «not yet» and a job goes to
//! this module's thread, which reads the document, lays it out, paints it on the CPU into strips
//! (a card's textures are at most 8192 pixels a side: here, 4096 rows each, at most eight) and
//! finds where its links are. The render takes what was made at the start of a round (`take`),
//! uploads each strip as a texture of its own (`GpuTarget::upload_pictures`) and draws it 1:1, so
//! it is as sharp as the card is, at any scale.
//!
//! A document that says `live` (`html from body live`) is not made once: it is a live view (`html_js`), with a thread of
//! its own that holds the document and its scripts and paints it again when something changes. `view` hands it back
//! the same way, and `take` collects what it painted with the rest.
//!
//! Nothing here reaches the network, ever: the address of each picture, style sheet or font a
//! document asks for is looked at, and only `data:` and `file:` (and the relative paths that make)
//! are served; the rest is refused, so a tracking pixel is never loaded. There is no script, no
//! form and no navigation: a press on a link is told to the scene, as a markdown text's is.
//!
//! Built with the `html` cargo feature; without it `view` always says «not yet» and the first
//! document drawn says why, once.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How many rows of pixels one texture of a document has at most, and how many textures one
/// document may take: past `STRIP_ROWS * MOST_STRIPS` rows (32 768) a document is cut, which
/// `NAME.cut` tells.
#[cfg_attr(not(feature = "html"), allow(dead_code))]
pub const STRIP_ROWS: u32 = 4096;
#[cfg_attr(not(feature = "html"), allow(dead_code))]
pub const MOST_STRIPS: u32 = 8;
/// The widest a document is laid out, in the card's pixels: what a texture takes.
pub const MOST_WIDTH: u32 = 8192;
/// Where the documents' textures are numbered among the pictures of their own (`AtlasSlot::page`):
/// above the workshop's, which count from 1, and below the live sources' (`stream::PAGE_BASE`).
pub const PAGE_BASE: u32 = 0x00D0_0000;
const PAGE_END: u32 = 0x00EF_FFFF;
/// What the textures of the documents not drawn now may take before the oldest are let go.
const KEPT_BYTES: usize = 160 << 20;
/// A document that could not be made is tried again when it is drawn after this long.
const RETRY: Duration = Duration::from_secs(2);

/// One texture of a document: where its first row is in the document, and how many rows it has.
#[derive(Debug, Clone, Copy)]
pub struct Strip {
    pub page: u32,
    pub top: u32,
    pub height: u32,
}

/// A link of the document where it is, in CSS pixels from its top left corner, and what it says.
#[derive(Debug, Clone)]
pub struct Link {
    pub rect: [f32; 4],
    pub href: Arc<str>,
}

/// An element of the document as `--describe` tells it: where it is, what it is and what it says.
#[derive(Debug, Clone)]
pub struct ElementInfo {
    /// `[x0, y0, x1, y1]` in the picture's pixels (what is painted), from its top left corner.
    pub rect: [f32; 4],
    pub tag: String,
    pub id: String,
    pub classes: String,
    /// The words it holds itself (not those of its children), cut short.
    pub text: String,
}

/// Most elements a document tells of itself to `--describe`.
pub const MOST_ELEMENTS: usize = 600;

/// The elements of a laid-out document, in document order, and everything it says as one block of text (a line for
/// each block of words): for an agent to say «the circle is over `<button id=buy>`» and for a reader of the screen.
#[cfg_attr(not(feature = "html"), allow(dead_code))]
pub fn collect_elements(doc: &blitz_dom::BaseDocument, scale: f32) -> (Vec<ElementInfo>, String) {
    use blitz_dom::NodeData;
    let mut out = Vec::new();
    let mut text = String::new();
    let mut last_block: Option<blitz_dom::NodeId> = None;
    doc.visit(|_, node| {
        match &node.data {
            NodeData::Text(t) => {
                let words = t.content.split_whitespace().collect::<Vec<_>>().join(" ");
                if words.is_empty() {
                    return;
                }
                let block = node.inline_root_ancestor().map(|n| n.id);
                if !text.is_empty() {
                    text.push(if block.is_some() && block == last_block { ' ' } else { '\n' });
                }
                last_block = block;
                text.push_str(&words);
            }
            NodeData::Element(e) => {
                let tag = &*e.name.local;
                if out.len() >= MOST_ELEMENTS || (matches!(tag, "html" | "head" | "style" | "script" | "meta" | "link" | "title" | "noscript" | "template" | "body") && e.id.is_none()) {
                    return;
                }
                // What it takes: its box, or for words that run on (`<b>` in a line) the boxes of its lines.
                let (o, size) = (node.absolute_position(0.0, 0.0), node.final_layout().size);
                let mut rect = [o.x, o.y, o.x + size.width, o.y + size.height];
                if let (Some(boxes), Some(root)) = (node.inline_fragment_boxes(), node.inline_root_ancestor()) {
                    let ro = root.absolute_position(0.0, 0.0);
                    let mut any = false;
                    for b in boxes {
                        let r = [ro.x + b.left, ro.y + b.top, ro.x + b.right, ro.y + b.bottom];
                        rect = if any { [rect[0].min(r[0]), rect[1].min(r[1]), rect[2].max(r[2]), rect[3].max(r[3])] } else { r };
                        any = true;
                    }
                }
                if rect[2] - rect[0] <= 0.0 || rect[3] - rect[1] <= 0.0 {
                    return;
                }
                let own: String = node
                    .children
                    .iter()
                    .filter_map(|c| doc.get_node(*c))
                    .filter_map(|c| c.text_data().map(|t| t.content.split_whitespace().collect::<Vec<_>>().join(" ")))
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let own = if own.chars().count() > 60 { own.chars().take(59).collect::<String>() + "…" } else { own };
                out.push(ElementInfo {
                    rect: [rect[0] * scale, rect[1] * scale, rect[2] * scale, rect[3] * scale],
                    tag: tag.to_owned(),
                    id: e.id.as_ref().map(|a| a.to_string()).unwrap_or_default(),
                    classes: e.classes.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" "),
                    text: own,
                });
            }
            _ => {}
        }
    });
    (out, text)
}

/// A document made: as many pixels as the card has, at the scale it was made for.
#[derive(Debug)]
pub struct View {
    /// Pixels across, and down (what is painted: at most `STRIP_ROWS * MOST_STRIPS`).
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// It was taller than what is painted.
    pub cut: bool,
    pub strips: Vec<Strip>,
    pub links: Vec<Link>,
    /// Its elements and the words it says (only for a document that is not live: a live one is asked, see `html_js`).
    pub elements: Vec<ElementInfo>,
    pub text: String,
}

/// What `take` hands the render: the textures to upload, those to let go, and whether a document
/// appeared or went (the drawing is then made again, since sizes and strips changed).
#[derive(Default)]
pub struct Taken {
    pub uploads: Vec<(u32, (u32, u32), Vec<u8>)>,
    /// Parts of textures the card has: the texture's page and size, the part (its own pixels) and what goes in it.
    pub patches: Vec<(u32, (u32, u32), [u32; 4], Vec<u8>)>,
    pub dropped: Vec<u32>,
    /// Pages of live views in deep sleep: the card lets go of their textures, the numbers stay with the views (their
    /// still is uploaded again when they wake).
    pub dropped_textures: Vec<u32>,
    pub reshaped: bool,
    /// A live document painted again over the textures it already had: what is drawn is the same, the pixels are
    /// not, so the frame before says nothing (the render takes it as an upload over something in use).
    pub repainted: bool,
    /// When the render is to come round again for a live view that is waiting to be woken.
    pub wake_at: Option<Instant>,
    /// What the live documents said since the last round: the image's name and the event.
    #[cfg(feature = "html-js")]
    pub live_events: Vec<(String, crate::html_js::live::LiveEvent)>,
}

impl Taken {
    pub fn is_empty(&self) -> bool {
        self.uploads.is_empty() && self.patches.is_empty() && self.dropped.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Source {
    text: (u64, u64),
    dir: u64,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Key {
    source: Source,
    width: u32,
    scale: u32,
    /// Painted over nothing (`html from body transparent`), not over white: the same text drawn both ways is two documents.
    clear: bool,
}

enum State {
    Making,
    Ready(Arc<View>),
    Failed(Instant),
}

struct Entry {
    state: State,
    /// The last round it was asked for in.
    used: u64,
    bytes: usize,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<Key, Entry>,
    /// Of each source, the newest of its documents that is ready: what is shown while another width is made.
    latest: HashMap<Source, Key>,
    /// What the thread has made, until the render takes it.
    done: Vec<Done>,
    gone: Vec<u32>,
    /// The pages the drawing holds now (`note_drawn`): never let go.
    drawn: HashSet<u32>,
    next_page: u32,
    /// The textures that live views paint into: numbered among the documents' own, never given twice.
    #[cfg_attr(not(feature = "html-js"), allow(dead_code))]
    live_pages: HashSet<u32>,
    round: u64,
    #[cfg_attr(not(feature = "html"), allow(dead_code))]
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    #[cfg_attr(feature = "html", allow(dead_code))]
    said_off: bool,
}

struct Done {
    key: Key,
    made: Result<Made, String>,
}

struct Made {
    view: View,
    pixels: Vec<(u32, (u32, u32), Vec<u8>)>,
}

#[cfg_attr(not(feature = "html"), allow(dead_code))]
struct Job {
    key: Key,
    text: String,
    dir: std::path::PathBuf,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A quick hash of a whole text, in two lanes: it is made every time the element is drawn.
pub(crate) fn hash(text: &[u8]) -> (u64, u64) {
    let (mut a, mut b) = (0x243f_6a88_85a3_08d3_u64 ^ text.len() as u64, 0x1319_8a2e_0370_7344_u64);
    let mut words = text.chunks_exact(8);
    for w in &mut words {
        let w = u64::from_le_bytes(w.try_into().unwrap_or_default());
        a = (a.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
        b = (b.rotate_left(29) ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    for &x in words.remainder() {
        a = (a.rotate_left(5) ^ x as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        b = (b.rotate_left(29) ^ x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    (a ^ (a >> 32), b ^ (b >> 29))
}

/// The document `text` says (a path to a `.html` file, relative to `dir`; or the HTML itself, if it
/// starts with `<`), laid out `width` pixels wide at `scale`, if it is made. `None` while it is being
/// made (the first time, or after the text or the width changed) and when it cannot be. Meanwhile
/// the one made for another width of the same text, if there is one, is the answer: it stays
/// where it was until the new one is there. Never waits.
pub fn view(text: &str, dir: &Path, opts: &crate::scene::HtmlOpts, copy: u32, width: u32, height: u32, scale: f32, style: Option<&str>) -> Option<Arc<View>> {
    if text.trim().is_empty() {
        return None;
    }
    let clear = opts.clear;
    let _ = (height, style);
    if opts.live {
        #[cfg(feature = "html-js")]
        {
            let width = width.clamp(1, MOST_WIDTH);
            let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
            match crate::html_js::view::view(text, dir, opts, copy, width, height, scale, style) {
                crate::html_js::view::Answer::Live(v) => return v,
                // No room for one more: it is drawn as the document it is, with no scripts.
                crate::html_js::view::Answer::Static => {}
            }
        }
        #[cfg(not(feature = "html-js"))]
        {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!("html   · this build of pleamar has no scripts for a `live` document (built without the `html-js` feature): it is drawn with none");
            }
        }
    }
    let width = width.clamp(1, MOST_WIDTH);
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let source = Source { text: hash(text.as_bytes()), dir: hash(dir.as_os_str().as_encoded_bytes()).0 };
    let key = Key { source: source.clone(), width, scale: scale.to_bits(), clear };
    let mut guard = registry();
    let r = &mut *guard;
    let round = r.round;
    enum Next {
        Ready(Arc<View>),
        Wait,
        Failed,
        Start,
    }
    let next = match r.entries.get_mut(&key) {
        Some(e) => {
            e.used = round;
            match &e.state {
                State::Ready(v) => Next::Ready(v.clone()),
                State::Making => Next::Wait,
                State::Failed(at) if at.elapsed() < RETRY => Next::Failed,
                State::Failed(_) => {
                    e.state = State::Making;
                    Next::Start
                }
            }
        }
        None => {
            r.entries.insert(key.clone(), Entry { state: State::Making, used: round, bytes: 0 });
            Next::Start
        }
    };
    match next {
        Next::Ready(v) => {
            r.latest.insert(source, key);
            return Some(v);
        }
        Next::Failed => return None,
        Next::Start => start(r, key, text, dir),
        Next::Wait => {}
    }
    let k = r.latest.get(&source)?.clone();
    match &r.entries.get(&k)?.state {
        State::Ready(v) => Some(v.clone()),
        _ => None,
    }
}

#[cfg(feature = "html")]
fn start(r: &mut Registry, key: Key, text: &str, dir: &Path) {
    let jobs = r.jobs.get_or_insert_with(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("pleamar-html".into()).spawn(move || make::work(rx));
        if let Err(e) = spawned {
            eprintln!("html   · the thread that makes documents could not start: {e}");
        }
        tx
    });
    let _ = jobs.send(Job { key, text: text.to_owned(), dir: dir.to_owned() });
}

#[cfg(not(feature = "html"))]
fn start(r: &mut Registry, key: Key, _text: &str, _dir: &Path) {
    if !std::mem::replace(&mut r.said_off, true) {
        eprintln!("html   · this build of pleamar has no HTML element (built without the `html` feature): the document is not drawn");
    }
    if let Some(e) = r.entries.get_mut(&key) {
        e.state = State::Failed(Instant::now() + Duration::from_secs(3600));
    }
}

/// What the thread made is the render's, at the start of a round: it is the entries' now, and its
/// textures are to be uploaded before the drawing that uses them is shown. Textures of documents
/// not drawn that are over what is kept are let go, the oldest first.
pub fn take() -> Taken {
    let Some(reg) = REGISTRY.get() else { return Taken::default() };
    let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *guard;
    r.round += 1;
    let mut taken = Taken::default();
    for d in std::mem::take(&mut r.done) {
        let Some(e) = r.entries.get_mut(&d.key) else {
            // Nobody asks for it any more (let go while it was made).
            if let Ok(m) = d.made {
                r.gone.extend(m.view.strips.iter().map(|s| s.page));
            }
            continue;
        };
        match d.made {
            Ok(m) => {
                e.bytes = m.pixels.iter().map(|p| p.2.len()).sum();
                e.state = State::Ready(Arc::new(m.view));
                taken.uploads.extend(m.pixels);
                taken.reshaped = true;
            }
            Err(why) => {
                eprintln!("html   · a document could not be made: {why}");
                e.state = State::Failed(Instant::now());
            }
        }
    }
    // Over what is kept: the oldest of those not drawn go.
    let mut total: usize = r.entries.values().map(|e| e.bytes).sum();
    if total > KEPT_BYTES {
        let mut old: Vec<(u64, Key)> = r
            .entries
            .iter()
            .filter(|(_, e)| matches!(e.state, State::Ready(_)))
            .filter(|(_, e)| match &e.state {
                State::Ready(v) => !v.strips.iter().any(|s| r.drawn.contains(&s.page)),
                _ => false,
            })
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        old.sort_by_key(|o| o.0);
        for (_, k) in old {
            if total <= KEPT_BYTES {
                break;
            }
            if let Some(e) = r.entries.remove(&k) {
                total -= e.bytes;
                if let State::Ready(v) = e.state {
                    r.gone.extend(v.strips.iter().map(|s| s.page));
                }
                if r.latest.get(&k.source) == Some(&k) {
                    r.latest.remove(&k.source);
                }
                taken.reshaped = true;
            }
        }
    }
    taken.dropped = std::mem::take(&mut r.gone);
    drop(guard);
    #[cfg(feature = "html-js")]
    {
        crate::html_js::view::take(&mut taken);
        let mut r = registry();
        for p in &taken.dropped {
            r.live_pages.remove(p);
        }
        let released = std::mem::take(&mut taken.dropped_textures);
        taken.dropped.extend(released);
    }
    taken
}

/// The pages the drawing holds now: a document with none of them in it may be let go when the
/// textures kept are too many.
pub fn note_drawn(pages: &[u32], seen: &[(u32, [u32; 4])]) {
    if let Some(reg) = REGISTRY.get() {
        reg.lock().unwrap_or_else(|e| e.into_inner()).drawn = pages.iter().copied().collect();
    }
    #[cfg(feature = "html-js")]
    crate::html_js::view::note_drawn(pages, seen);
    #[cfg(not(feature = "html-js"))]
    let _ = seen;
}

/// Where the live documents are in the drawing just put together, seen or not (`DrawList::live_places`). `true`: one
/// that is not awake is seen or coming, and another round is wanted to see to it.
pub fn note_places(places: &[crate::gpu::LivePlace]) -> bool {
    #[cfg(feature = "html-js")]
    {
        crate::html_js::view::note_places(places)
    }
    #[cfg(not(feature = "html-js"))]
    {
        let _ = places;
        false
    }
}

/// After the drawing and before it is painted: a view that comes into sight with no textures (deep sleep) gets its
/// still in this same frame.
pub fn uncover(taken: &mut Taken) {
    #[cfg(feature = "html-js")]
    crate::html_js::view::uncover(taken);
    #[cfg(not(feature = "html-js"))]
    let _ = taken;
}

/// The pages the drawing may name that are a document's.
pub fn is_page(page: u32) -> bool {
    (PAGE_BASE..=PAGE_END).contains(&page)
}

/// A number for a texture of a live view, kept until the view lets it go (`take` drops it with the view's).
#[cfg(feature = "html-js")]
pub fn alloc_live_page() -> u32 {
    let mut r = registry();
    let p = page(&mut r);
    r.live_pages.insert(p);
    p
}

/// The next free number for a texture: wrapping, past those that are still in use.
#[cfg_attr(not(feature = "html"), allow(dead_code))]
fn page(r: &mut Registry) -> u32 {
    loop {
        let p = if r.next_page < PAGE_BASE || r.next_page >= PAGE_END { PAGE_BASE } else { r.next_page + 1 };
        r.next_page = p;
        let used = r.entries.values().any(|e| matches!(&e.state, State::Ready(v) if v.strips.iter().any(|s| s.page == p))) || r.live_pages.contains(&p);
        if !used {
            return p;
        }
    }
}

#[cfg(feature = "html")]
mod make {
    use super::*;
    use anyrender::{AntiAliasing, ImageRenderer as _, PaintScene as _};
    use anyrender_vello_cpu::VelloCpuImageRenderer;
    use blitz_dom::{DocumentConfig, FontContext, Point, local_name, util::Color};
    use blitz_html::HtmlDocument;
    use blitz_paint::paint_scene;
    use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request, Url};
    use blitz_traits::shell::{ColorScheme, Viewport};
    use peniko::Fill;
    use peniko::kurbo::Rect;

    /// The most a file a document names may weigh.
    const MOST_FILE: u64 = 48 << 20;

    /// Serves what is in the document or on this machine and refuses the rest: `data:` addresses and
    /// `file:` ones (which is what a relative path becomes). `http:`, `https:` and anything else is
    /// refused: a picture, a style sheet or a font that is not here does not load, and a tracking
    /// pixel is never fetched.
    pub(super) struct Local;

    impl NetProvider for Local {
        fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
            let url = request.url;
            match url.scheme() {
                "data" => match data_url::DataUrl::process(url.as_str()).ok().and_then(|d| d.decode_to_vec().ok()) {
                    Some((bytes, _)) => handler.bytes(url.to_string(), Bytes::from(bytes)),
                    None => handler.error(url.to_string(), "a data: address that is not one".into()),
                },
                "file" => {
                    let read = url.to_file_path().ok().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MOST_FILE)).and_then(|p| std::fs::read(p).ok());
                    match read {
                        Some(b) => handler.bytes(url.to_string(), Bytes::from(b)),
                        None => handler.error(url.to_string(), "that file is not here".into()),
                    }
                }
                _ => handler.error(url.to_string(), "pleamar's documents reach no network: only data: and file: are served".into()),
            }
        }
    }

    // The painter of this thread, kept from one strip to the next: made again for each one it cost 2.7 ms of a 840×600
    // document, reset and reused 0.8 (a card's strips are of two or three sizes at most).
    thread_local! {
        static PAINTER: std::cell::RefCell<Vec<((u32, u32), VelloCpuImageRenderer)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    pub fn work(rx: std::sync::mpsc::Receiver<Job>) {
        // The fonts of the system are looked for once, for every document.
        let fonts = crate::html_fonts::shared();
        while let Ok(job) = rx.recv() {
            // Only the newest of what is waiting for the same text matters: the older widths are skipped
            // when a newer one is behind them (a window being stretched asks for many).
            let mut job = job;
            while let Ok(next) = rx.try_recv() {
                if next.key.source == job.key.source && next.key.scale == job.key.scale && next.key.clear == job.key.clear {
                    let skipped = std::mem::replace(&mut job, next);
                    let mut r = registry();
                    r.entries.remove(&skipped.key);
                } else {
                    run(&fonts, std::mem::replace(&mut job, next));
                }
            }
            run(&fonts, job);
        }
    }

    fn run(fonts: &FontContext, job: Job) {
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(fonts, &job))).unwrap_or_else(|_| Err("the document made the layout fail".to_owned()));
        registry().done.push(Done { key: job.key, made });
        // The render is woken for a round, in which it takes it.
        crate::stream::wake_render();
    }

    /// The document's HTML and the folder its relative paths start at.
    fn read(text: &str, dir: &Path) -> Result<(String, std::path::PathBuf), String> {
        let t = text.trim_start();
        if t.starts_with('<') {
            return Ok((text.to_owned(), dir.to_owned()));
        }
        let written = t.trim();
        let path = match written.strip_prefix("file://") {
            Some(p) => std::path::PathBuf::from(p),
            None => std::path::PathBuf::from(written),
        };
        let path = if path.is_relative() { dir.join(path) } else { path };
        let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > MOST_FILE {
            return Err(format!("{}: too big for a document", path.display()));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let folder = path.parent().map(Path::to_owned).unwrap_or_default();
        Ok((String::from_utf8_lossy(&bytes).into_owned(), folder))
    }

    #[cfg(test)]
    pub(super) fn made(fonts: &FontContext, job: &Job) -> Result<Made, String> {
        make(fonts, job)
    }

    fn make(fonts: &FontContext, job: &Job) -> Result<Made, String> {
        let scale = f32::from_bits(job.key.scale);
        let width = job.key.width;
        let (html, folder) = read(&job.text, &job.dir)?;
        let base = Url::from_directory_path(&folder).ok().map(|u| u.to_string());
        let mut doc = HtmlDocument::from_html(
            &html,
            DocumentConfig {
                base_url: base,
                net_provider: Some(Arc::new(Local)),
                font_ctx: Some(fonts.clone()),
                viewport: Some(Viewport::new(width, (800.0 * scale) as u32, scale, ColorScheme::Light)),
                ..Default::default()
            },
        );
        // Laid out, then again once what is local (pictures, styles, fonts) has arrived.
        for _ in 0..3 {
            doc.resolve_at_time_origin();
        }
        let content = doc.root_element().final_layout().size.height.max(1.0);
        let full = (content * scale).ceil().max(1.0) as u32;
        let most = STRIP_ROWS * MOST_STRIPS;
        let (height, cut) = if full > most { (most, true) } else { (full, false) };
        let mut links = Vec::new();
        doc.visit(|_, node| {
            let Some(e) = node.element_data() else { return };
            if e.name.local != local_name!("a") {
                return;
            }
            let Some(href) = e.attr(local_name!("href")).map(str::trim) else { return };
            // A document is not navigated: what points inside it, or runs a script, is not a link.
            if href.is_empty() || href.starts_with('#') || href.len() >= 11 && href[..11].eq_ignore_ascii_case("javascript:") {
                return;
            }
            let href: Arc<str> = href.into();
            let mut add = |l: f32, t: f32, r: f32, b: f32| {
                if r > l && b > t {
                    links.push(Link { rect: [l, t, r, b], href: href.clone() });
                }
            };
            // Part of a line of text has no box of its own: one for each line it is on.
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
        // Each strip: the document scrolled to it, painted over white (as a page of the web is) or, if it
        // is `transparent`, over nothing. The buffer comes out premultiplied, which is how the picture
        // shader takes it, so what is half see-through blends with what is behind with no dark edge.
        let clear = job.key.clear;
        let mut pixels = Vec::new();
        let mut strips = Vec::new();
        let mut top = 0;
        while top < height {
            let rows = STRIP_ROWS.min(height - top);
            doc.set_viewport_scroll(Point { x: 0.0, y: top as f64 / scale as f64 });
            let rgba = PAINTER.with(|p| {
                let mut p = p.borrow_mut();
                let at = match p.iter().position(|(k, _)| *k == (width, rows)) {
                    Some(i) => i,
                    None => {
                        if p.len() >= 3 {
                            p.remove(0);
                        }
                        p.push(((width, rows), VelloCpuImageRenderer::new(width, rows)));
                        p.len() - 1
                    }
                };
                let renderer = &mut p[at].1;
                // Its commands from the strip before are let go, or they pile up and each paint takes longer.
                renderer.reset();
                let mut buf = Vec::new();
                renderer.render_to_vec(
                    |scene| {
                        if !clear {
                            scene.fill(Fill::NonZero, Default::default(), Color::WHITE, Default::default(), &Rect::new(0.0, 0.0, width as f64, rows as f64), AntiAliasing::Enabled);
                        }
                        paint_scene(scene, &mut doc, scale as f64, width, rows, 0, 0);
                    },
                    &mut buf,
                );
                buf
            });
            let page = page(&mut registry());
            strips.push(Strip { page, top, height: rows });
            pixels.push((page, (width, rows), rgba));
            top += rows;
        }
        let (elements, text) = collect_elements(&doc, scale);
        Ok(Made { view: View { width, height, scale, cut, strips, links, elements, text }, pixels })
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::make::*;
    use super::*;
    use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request, Url};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Counts what a document's pictures, styles and fonts got: served or refused.
    struct Answer(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl NetHandler for Answer {
        fn bytes(self: Box<Self>, _: String, _: Bytes) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn error(self: Box<Self>, _: String, _: String) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Nothing from the network is ever fetched: `http:`, `https:` and the rest are refused, `data:` is served.
    #[test]
    fn the_network_is_refused_and_data_is_served() {
        let (served, refused) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        for url in ["https://tracker.example.invalid/pixel.gif", "http://tracker.example.invalid/a.css", "ftp://example.invalid/f", "data:image/gif;base64,R0lGODlhAQABAAAAACw="] {
            let handler = Box::new(Answer(served.clone(), refused.clone()));
            Local.fetch(0, Request::get(Url::parse(url).unwrap()), handler);
        }
        assert_eq!((served.load(Ordering::SeqCst), refused.load(Ordering::SeqCst)), (1, 3));
    }

    /// A document laid out at a width has a height, strips of pixels and the places of its links, and a
    /// longer one is cut where it says.
    #[test]
    fn a_document_has_a_height_strips_and_links() {
        let fonts = blitz_dom::FontContext::default();
        let job = |text: &str, width: u32| Job { key: Key { source: Source { text: hash(text.as_bytes()), dir: 0 }, width, scale: 1.0f32.to_bits(), clear: false }, text: text.to_owned(), dir: std::path::PathBuf::new() };
        let html = "<body style='margin:0'><a href='https://example.invalid/x' style='display:block;height:30px'>one</a><p><a href='#in'>no</a></p><div style='height:5000px'></div></body>";
        let one = made(&fonts, &job(html, 200)).expect("a document is made");
        assert_eq!(one.view.width, 200);
        assert!(one.view.height >= 5030 && !one.view.cut, "its height is the document's: {}", one.view.height);
        assert_eq!(one.view.strips.len(), 2, "5 000 rows are two strips of at most {STRIP_ROWS}");
        assert!(one.pixels.iter().all(|(_, (w, h), px)| px.len() == (*w * *h * 4) as usize));
        assert_eq!(one.view.links.len(), 1, "one link: the one to the outside, not `#in`");
        assert_eq!(&*one.view.links[0].href, "https://example.invalid/x");
        assert_eq!(one.view.links[0].rect, [0.0, 0.0, 200.0, 30.0]);
        // Taller than eight strips: cut.
        let tall = "<body style='margin:0'><div style='height:40000px'></div></body>";
        let tall = made(&fonts, &job(tall, 100)).expect("a tall document is made");
        assert!(tall.view.cut && tall.view.height == STRIP_ROWS * MOST_STRIPS && tall.view.strips.len() == MOST_STRIPS as usize);
    }

    /// `html from body transparent`: painted over nothing, so an empty area has no alpha and the text is
    /// opaque; without the word it is over white. A half see-through pixel comes out premultiplied (the
    /// colour no brighter than its alpha), which is how the picture shader blends it: no dark edge.
    #[test]
    fn a_transparent_document_has_no_paper() {
        let fonts = blitz_dom::FontContext::default();
        let job = |clear: bool| Job {
            key: Key { source: Source { text: hash(PAGE.as_bytes()), dir: 0 }, width: 120, scale: 1.0f32.to_bits(), clear },
            text: PAGE.to_owned(),
            dir: std::path::PathBuf::new(),
        };
        const PAGE: &str = "<body style='margin:0'><div style='width:40px;height:20px;background:#ff0000'></div><div style='width:40px;height:20px;background:rgba(0,0,255,0.5)'></div></body>";
        let at = |m: &Made, x: u32, y: u32| {
            let (_, (w, _), px) = &m.pixels[0];
            let o = ((y * *w + x) * 4) as usize;
            [px[o], px[o + 1], px[o + 2], px[o + 3]]
        };
        let clear = made(&fonts, &job(true)).expect("a transparent document is made");
        let paper = made(&fonts, &job(false)).expect("a document is made");
        assert_eq!(at(&clear, 100, 5)[3], 0, "an empty area has no alpha");
        assert_eq!(at(&clear, 100, 30)[3], 0);
        assert_eq!(at(&clear, 10, 5), [255, 0, 0, 255], "an opaque colour is itself");
        let half = at(&clear, 10, 30);
        assert!((120..=135).contains(&half[3]), "half see-through: {half:?}");
        assert!(half[0] <= half[3] && half[1] <= half[3] && half[2] <= half[3] && half[2] >= half[3] - 2, "premultiplied, not straight: {half:?}");
        assert_eq!(at(&paper, 100, 5), [255, 255, 255, 255], "without the word it is over white");
        assert_eq!(at(&paper, 10, 5), [255, 0, 0, 255]);
        // The same text drawn both ways is two documents.
        assert_ne!(job(true).key, job(false).key);
    }
}

/// Where the live documents are drawn this round: for the pointer, the wheel and the keys.
#[derive(Debug, Clone)]
pub struct PlacedLive {
    pub id: u64,
    /// The whole picture on the scene, and what of it is seen (clipped).
    pub whole: [f32; 4],
    pub visible: [f32; 4],
    /// Its size in CSS pixels.
    pub css: (f32, f32),
}

/// A document drawn, as `--describe` tells it: its elements placed on the scene (through the transform it was drawn with).
pub fn seen_document(d: &crate::gpu::SeenDocument) -> crate::agent::SeenDoc {
    let (elements, text) = match d.live_view {
        Some(id) => live_elements(id).unwrap_or_else(|| (d.view.elements.clone(), d.view.text.clone())),
        None => (d.view.elements.clone(), d.view.text.clone()),
    };
    let vs = d.per_pixel.max(0.01);
    let placed = elements
        .into_iter()
        .map(|e| {
            let own = [d.origin.0 + e.rect[0] / vs, d.origin.1 + e.rect[1] / vs, d.origin.0 + e.rect[2] / vs, d.origin.1 + e.rect[3] / vs];
            crate::agent::DocElement { at: d.affine.bounds(own), tag: e.tag, id: e.id, classes: e.classes, text: e.text }
        })
        .collect();
    crate::agent::SeenDoc { at: d.at, name: d.name.clone(), live: d.live_view.is_some(), bounds: d.bounds, text, elements: placed }
}

/// The elements and the words of a live document, asked of its own thread (it holds the document): `None` if it is
/// asleep, stopped, or does not answer in a moment.
pub fn live_elements(id: u64) -> Option<(Vec<ElementInfo>, String)> {
    #[cfg(feature = "html-js")]
    {
        crate::html_js::view::elements(id)
    }
    #[cfg(not(feature = "html-js"))]
    {
        let _ = id;
        None
    }
}

/// The live documents among the placed links, in the order they were drawn.
pub fn live_placed(links: &[crate::gpu::PlacedLink]) -> Vec<PlacedLive> {
    // (The drawing lists those it cuts to nothing too: the input has nothing to do with them.)
    links.iter().filter(|l| l.rect[2] > l.rect[0] && l.rect[3] > l.rect[1]).filter_map(|l| l.live.map(|(id, css)| PlacedLive { id, whole: l.whole, visible: l.rect, css })).collect()
}

/// What the scene's input does for live documents; without scripts in the build, nothing.
#[cfg(feature = "html-js")]
pub mod input {
    use super::PlacedLive;
    use crate::html_js::view as v;
    pub fn pointer(live: &[PlacedLive], p: Option<(f32, f32)>) {
        v::pointer(live, p)
    }
    pub fn button(live: &[PlacedLive], p: Option<(f32, f32)>, b: u8, down: bool) -> bool {
        v::button(live, p, b, down)
    }
    pub fn wheel(live: &[PlacedLive], p: Option<(f32, f32)>, dx: f32, dy: f32) -> bool {
        v::wheel(live, p, dx, dy)
    }
    pub fn key(live: &[PlacedLive], name: &str, typed: Option<&str>, m: crate::scene::Mods, down: bool) -> bool {
        v::key(live, crate::html_js::keys::KeyInput { name: name.to_owned(), typed: typed.map(str::to_owned), ctrl: m.ctrl, alt: m.alt, shift: m.shift, logo: m.logo, down })
    }
    pub fn has_keyboard(live: &[PlacedLive]) -> bool {
        v::has_keyboard(live)
    }
    /// The text cursor of the field a live view has the focus in, on the scene: where an input method opens its window.
    pub fn ime_caret(live: &[PlacedLive]) -> Option<[f32; 4]> {
        v::ime_caret(live)
    }
    pub fn ime(live: &[PlacedLive], delete: (usize, usize), commit: Option<String>, preedit: Option<(String, Option<(usize, usize)>)>) -> bool {
        v::ime(live, delete, commit, preedit)
    }
    #[allow(dead_code)]
    pub fn blur() {
        v::blur()
    }
    pub fn post(name: &str, event: &str, data: serde_json::Value) -> usize {
        v::post(name, event, data)
    }
    pub fn theme(name: &str, theme: serde_json::Value) -> usize {
        v::theme(name, theme)
    }
    pub fn restart(name: &str) -> usize {
        v::restart(name)
    }
}
#[cfg(not(feature = "html-js"))]
pub mod input {
    use super::PlacedLive;
    pub fn pointer(_: &[PlacedLive], _: Option<(f32, f32)>) {}
    pub fn button(_: &[PlacedLive], _: Option<(f32, f32)>, _: u8, _: bool) -> bool {
        false
    }
    pub fn wheel(_: &[PlacedLive], _: Option<(f32, f32)>, _: f32, _: f32) -> bool {
        false
    }
    pub fn key(_: &[PlacedLive], _: &str, _: Option<&str>, _: crate::scene::Mods, _: bool) -> bool {
        false
    }
    pub fn has_keyboard(_: &[PlacedLive]) -> bool {
        false
    }
    pub fn ime_caret(_: &[PlacedLive]) -> Option<[f32; 4]> {
        None
    }
    pub fn ime(_: &[PlacedLive], _: (usize, usize), _: Option<String>, _: Option<(String, Option<(usize, usize)>)>) -> bool {
        false
    }
    #[allow(dead_code)]
    pub fn blur() {}
    pub fn post(_: &str, _: &str, _: serde_json::Value) -> usize {
        0
    }
    pub fn theme(_: &str, _: serde_json::Value) -> usize {
        0
    }
    pub fn restart(_: &str) -> usize {
        0
    }
}
