//! The live views of a process, from the frame thread's side: made when a `live` image is first drawn, kept while it is
//! asked for, put to sleep when it is not seen, woken when it is, started again when its files change, ended when
//! nobody asks for it any more. And what reaches them from the scene: the pointer, the wheel, the keys, the logic's
//! messages; what they tell the scene: `pleamar.emit`, a link, `ready`, `error`, `stopped`.
//!
//! The frame thread never waits for a view (but in a film, whose clock is virtual: there each round waits for the
//! views to have done what the round gave them, so that the same scene and the same script film the same frames).

use super::live::{self, Cfg, Exit, Geometry, Input, Msg, Shared, Stats};
use super::{Limits, LogLevel};
use crate::html::{Taken as HtmlTaken, View};
use crate::scene::HtmlOpts;
use blitz_dom::FontContext;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// How long a view that is not seen keeps its document and engine.
const SLEEP_AFTER: Duration = Duration::from_secs(3);
/// How long one that nobody asks for lives on (its picture stays with the cache of documents).
const END_AFTER: Duration = Duration::from_secs(60);
/// How often the files of the document are looked at for a change.
const LOOK_EVERY: Duration = Duration::from_millis(400);
/// How many views may be awake at once in a process (`PLEAMAR_LIVE_VIEWS`).
const MOST_AWAKE: usize = 8;

fn most_awake() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("PLEAMAR_LIVE_VIEWS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(MOST_AWAKE))
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Key {
    name: String,
    text: (u64, u64),
    dir: u64,
    clear: bool,
    system: bool,
    /// The monitor's copy of the scene it is drawn in (`screens: each`): one view each.
    copy: u32,
}

struct Entry {
    id: u64,
    name: String,
    tx: Sender<Msg>,
    sh: Arc<Shared>,
    /// What was taken from the thread's last paint: what the drawing uses, its textures uploaded.
    view: Option<Arc<View>>,
    geom: Geometry,
    style: u64,
    /// The last time the drawing asked for it, and the last time it was seen on the screen (the render's clock).
    asked: std::time::Instant,
    seen: std::time::Instant,
    asleep: bool,
    looked: std::time::Instant,
    join: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<Key, Entry>,
    by_id: HashMap<u64, Sender<Msg>>,
    next_id: u64,
    /// The pages the drawing holds now.
    drawn: HashSet<u32>,
    fonts: Option<FontContext>,
    /// The theme the scene gave a view by its name, for the ones made later.
    themes: HashMap<String, serde_json::Value>,
    said_full: bool,
}

static LIVE: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> MutexGuard<'static, Registry> {
    LIVE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn hash_text(text: &str) -> (u64, u64) {
    crate::html::hash(text.as_bytes())
}

/// What the drawing gets for a live image.
pub enum Answer {
    /// The view, once it has its first picture.
    Live(Option<Arc<View>>),
    /// There is no room for one more live view (or none could be made): drawn as a static document.
    Static,
}

/// The live view of an image (`html from body live`) at the size it is drawn at, made if it is not there yet. Never
/// waits (except in a film, where it waits for the first picture).
#[allow(clippy::too_many_arguments)]
pub fn view(text: &str, dir: &Path, opts: &HtmlOpts, copy: u32, width: u32, height: u32, scale: f32, style: Option<&str>) -> Answer {
    if text.trim().is_empty() {
        return Answer::Live(None);
    }
    let virtual_clock = crate::clock::is_virtual();
    let geom = Geometry { width: width.max(1), height, scale };
    let key = Key { name: opts.name.clone(), text: hash_text(text), dir: hash_text(&dir.to_string_lossy()).0, clear: opts.clear, system: opts.system, copy };
    let style_hash = style.map_or(0, |s| hash_text(s).0 | 1);
    let now = crate::clock::now();
    let mut guard = registry();
    let r = &mut *guard;
    if !r.entries.contains_key(&key) {
        // Room for it: the awake ones are at most so many; the oldest of those not seen goes to sleep.
        let awake = r.entries.values().filter(|e| !e.asleep).count();
        if awake >= most_awake() {
            let oldest = r.entries.iter().filter(|(_, e)| !e.asleep && !seen_now(e, &r.drawn)).min_by_key(|(_, e)| e.seen).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    if let Some(e) = r.entries.get_mut(&k) {
                        e.asleep = true;
                        let _ = e.tx.send(Msg::Suspend);
                    }
                }
                None => {
                    if !std::mem::replace(&mut r.said_full, true) {
                        eprintln!("html   · {} live views are seen at once: the next ones are drawn as documents with no scripts (PLEAMAR_LIVE_VIEWS)", most_awake());
                    }
                    return Answer::Static;
                }
            }
        }
        let fonts = r.fonts.get_or_insert_with(FontContext::default).clone();
        let id = r.next_id;
        r.next_id += 1;
        let grant = super::shell::Grant::of(opts, copy);
        let cfg = Cfg { name: opts.name.clone(), text: text.to_owned(), dir: dir.to_owned(), clear: opts.clear, system: opts.system, fonts, limits: Limits::for_view(opts.system), grant, dry: false };
        let sh = Shared::new(&opts.name, Box::new(crate::stream::wake_render));
        if let Some(t) = r.themes.get(&opts.name) {
            *sh.theme.lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
        }
        let (tx, rx) = channel::<Msg>();
        *sh.inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
        let (ready_tx, ready_rx) = channel::<()>();
        let (sh2, cfg2) = (sh.clone(), cfg);
        let spawned = std::thread::Builder::new().name(format!("pleamar-live-{}", opts.name)).stack_size(8 << 20).spawn(move || thread_main(cfg2, rx, sh2, ready_tx, geom, virtual_clock));
        let join = match spawned {
            Ok(j) => j,
            Err(e) => {
                eprintln!("html   · the thread of a live view could not start: {e}");
                return Answer::Static;
            }
        };
        r.by_id.insert(id, tx.clone());
        r.entries.insert(key.clone(), Entry { id, name: opts.name.clone(), tx, sh, view: None, geom, style: 0, asked: now, seen: now, asleep: false, looked: now, join: Some(join) });
        if virtual_clock {
            // A film is the same every time: its first frame has the view (waited for here, and nowhere else).
            drop(guard);
            let _ = ready_rx.recv_timeout(Duration::from_secs(20));
            guard = registry();
        }
    }
    let r = &mut *guard;
    let Some(e) = r.entries.get_mut(&key) else { return Answer::Live(None) };
    e.asked = now;
    if e.geom != geom {
        e.geom = geom;
        let _ = e.tx.send(Msg::Resize(geom));
    }
    if style_hash != e.style {
        e.style = style_hash;
        let _ = e.tx.send(Msg::Style(style.unwrap_or("").to_owned()));
    }
    // The files it is made of, looked at now and then: a change starts the view again, with its state.
    if !virtual_clock && e.looked.elapsed_on_real() >= LOOK_EVERY {
        e.looked = now;
        let changed = e.sh.out().watched.iter().any(|(p, was)| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|m| m != *was));
        if changed {
            // What it was, is what it was: the new times are read at the boot.
            let _ = e.tx.send(Msg::Reload);
        }
    }
    Answer::Live(e.view.clone())
}

trait ElapsedOnReal {
    fn elapsed_on_real(&self) -> Duration;
}
impl ElapsedOnReal for std::time::Instant {
    fn elapsed_on_real(&self) -> Duration {
        crate::clock::now().saturating_duration_since(*self)
    }
}

fn seen_now(e: &Entry, drawn: &HashSet<u32>) -> bool {
    e.view.as_ref().is_some_and(|v| v.strips.iter().any(|s| drawn.contains(&s.page)))
}

fn thread_main(cfg: Cfg, rx: std::sync::mpsc::Receiver<Msg>, sh: Arc<Shared>, ready: Sender<()>, geom0: Geometry, virtual_clock: bool) {
    let origin = crate::clock::now();
    let clock: live::Clock = Rc::new(move || crate::clock::since(origin).as_secs_f64() * 1000.0);
    let mut geom = geom0;
    let mut resumed = false;
    let mut ready = Some(ready);
    loop {
        let booted = live::Awake::boot(&cfg, &sh, geom, clock.clone(), resumed);
        if let Some(r) = ready.take() {
            let _ = r.send(());
        }
        let revive = match booted {
            Ok(mut a) => {
                let exit = live::run(&mut a, &rx, virtual_clock);
                geom = a.geom;
                // Engine and document are put down here, in the thread that made them.
                drop(a);
                match exit {
                    Exit::Quit => return,
                    Exit::Reload => {
                        resumed = false;
                        continue;
                    }
                    Exit::Suspend => {
                        sh.out().asleep = true;
                        true
                    }
                }
            }
            Err(why) => {
                sh.log(LogLevel::Error, &format!("the document could not be made: {why}"));
                {
                    let mut o = sh.out();
                    o.failed = Some(why.clone());
                    o.booted = true;
                }
                sh.event("error", serde_json::json!({ "message": why, "fatal": true }), live::EventKind::Status);
                false
            }
        };
        // Down: until it is woken (or its files are changed, or it is let to try again).
        loop {
            match rx.recv() {
                Ok(Msg::Resume) => {
                    resumed = revive;
                    break;
                }
                Ok(Msg::Reload) | Ok(Msg::Restart) => {
                    resumed = false;
                    break;
                }
                Ok(Msg::Resize(g)) => geom = g,
                Ok(Msg::Tick(reply)) => {
                    let _ = reply.send(());
                }
                Ok(Msg::Quit) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }
}

pub use crate::html::PlacedLive;

/// The id of a live image's view, as the drawing places it: for the input to find it by.
pub fn id_of(text: &str, dir: &Path, opts: &HtmlOpts, copy: u32) -> Option<u64> {
    let key = Key { name: opts.name.clone(), text: hash_text(text), dir: hash_text(&dir.to_string_lossy()).0, clear: opts.clear, system: opts.system, copy };
    registry().entries.get(&key).map(|e| e.id)
}

/// At the start of a round: what the views painted is the frame thread's now (their textures are to be uploaded, the
/// drawing is made again if a size changed), what they said goes to the scene, those not seen go to sleep, those
/// seen that were asleep wake, and those nobody asks for end.
pub fn take(taken: &mut HtmlTaken) {
    let Some(reg) = LIVE.get() else { return };
    let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *guard;
    let now = crate::clock::now();
    if crate::clock::is_virtual() {
        // The round's tick: every view awake does what is due on the virtual clock and says when it is done.
        let waits: Vec<_> = r
            .entries
            .values()
            .filter(|e| !e.asleep)
            .filter_map(|e| {
                let (tx, rx) = channel::<()>();
                e.tx.send(Msg::Tick(tx)).ok().map(|_| rx)
            })
            .collect();
        for w in waits {
            let _ = w.recv_timeout(Duration::from_secs(10));
        }
    }
    let drawn = std::mem::take(&mut r.drawn);
    let mut ended = Vec::new();
    for (key, e) in r.entries.iter_mut() {
        {
            let mut o = e.sh.out();
            if let Some(p) = o.painted.take() {
                e.view = Some(p.view);
                taken.uploads.extend(p.pixels);
                taken.dropped.extend(p.dropped);
                taken.reshaped |= p.reshaped;
                taken.repainted |= !p.reshaped;
            }
            for ev in o.events.drain(..) {
                taken.live_events.push((e.name.clone(), ev));
            }
        }
        let seen = seen_now(e, &drawn);
        if seen {
            e.seen = now;
            if e.asleep {
                e.asleep = false;
                let _ = e.tx.send(Msg::Resume);
            }
        } else if !e.asleep && now.saturating_duration_since(e.seen) > SLEEP_AFTER && e.view.is_some() {
            e.asleep = true;
            let _ = e.tx.send(Msg::Suspend);
        }
        if now.saturating_duration_since(e.asked) > END_AFTER {
            ended.push(key.clone());
        }
    }
    r.drawn = drawn;
    for k in ended {
        if let Some(mut e) = r.entries.remove(&k) {
            let _ = e.tx.send(Msg::Quit);
            r.by_id.remove(&e.id);
            if let Some(v) = &e.view {
                taken.dropped.extend(v.strips.iter().map(|s| s.page));
            }
            taken.dropped.extend(e.sh.keep.lock().unwrap_or_else(|x| x.into_inner()).pages.drain(..));
            taken.reshaped = true;
            // Its thread ends by itself; not waited for.
            e.join.take();
        }
    }
}

/// The pages the drawing holds now (`html::note_drawn`): a view with none of them in it is not seen.
pub fn note_drawn(pages: &[u32]) {
    if let Some(reg) = LIVE.get() {
        reg.lock().unwrap_or_else(|e| e.into_inner()).drawn = pages.iter().copied().collect();
    }
}

/// `html.post(name, event, data)` of the logic: to every live view of that image, for `pleamar.on(event, …)`.
pub fn post(name: &str, event: &str, data: serde_json::Value) -> usize {
    let Some(reg) = LIVE.get() else { return 0 };
    let r = reg.lock().unwrap_or_else(|e| e.into_inner());
    r.entries.values().filter(|e| e.name == name).filter(|e| e.tx.send(Msg::Deliver(event.to_owned(), data.clone())).is_ok()).count()
}

/// `html.theme(name, { scheme, vars })`: the scheme of the document and the variables of its theme.
pub fn theme(name: &str, theme: serde_json::Value) -> usize {
    let mut r = registry();
    r.themes.insert(name.to_owned(), theme.clone());
    r.entries.values().filter(|e| e.name == name).filter(|e| e.tx.send(Msg::Theme(theme.clone())).is_ok()).count()
}

/// `html.restart(name)`: a view that was stopped is let to try again.
pub fn restart(name: &str) -> usize {
    let r = registry();
    r.entries.values().filter(|e| e.name == name).filter(|e| e.tx.send(Msg::Restart).is_ok()).count()
}

/// What each view is doing, for `html.stats` and the measurements.
pub fn stats() -> Vec<(String, Stats, Option<String>, bool)> {
    let Some(reg) = LIVE.get() else { return Vec::new() };
    let r = reg.lock().unwrap_or_else(|e| e.into_inner());
    r.entries.values().map(|e| {
        let o = e.sh.out();
        (e.name.clone(), o.stats.clone(), o.stopped.clone().or_else(|| o.failed.clone()), e.asleep)
    }).collect()
}

/// How many views are awake now.
pub fn awake() -> usize {
    LIVE.get().map_or(0, |r| r.lock().unwrap_or_else(|e| e.into_inner()).entries.values().filter(|e| !e.asleep).count())
}

// ----- input -----

#[derive(Default)]
struct Pointing {
    /// The view the pointer is over, the one that has the pointer while a button is down, and the one with the keyboard.
    hover: Option<u64>,
    held: Option<(u64, u8)>,
    focus: Option<u64>,
}

static POINTING: Mutex<Pointing> = Mutex::new(Pointing { hover: None, held: None, focus: None });

fn pointing() -> MutexGuard<'static, Pointing> {
    POINTING.lock().unwrap_or_else(|e| e.into_inner())
}

fn send(id: u64, m: Msg) -> bool {
    LIVE.get().is_some_and(|r| r.lock().unwrap_or_else(|e| e.into_inner()).by_id.get(&id).is_some_and(|tx| tx.send(m).is_ok()))
}

/// The pointer, in CSS pixels of a view whose picture is on the scene at `p.whole`.
fn local(v: &PlacedLive, p: (f32, f32)) -> (f32, f32) {
    let w = (v.whole[2] - v.whole[0]).max(0.001);
    let h = (v.whole[3] - v.whole[1]).max(0.001);
    ((p.0 - v.whole[0]) / w * v.css.0, (p.1 - v.whole[1]) / h * v.css.1)
}

fn inside(v: &PlacedLive, p: (f32, f32)) -> bool {
    p.0 >= v.visible[0] && p.0 < v.visible[2] && p.1 >= v.visible[1] && p.1 < v.visible[3]
}

/// The view under the pointer: the one drawn last.
fn under<'a>(live: &'a [PlacedLive], p: (f32, f32)) -> Option<&'a PlacedLive> {
    live.iter().rev().find(|v| inside(v, p))
}

/// The pointer moved (or left the scene): to the view it is over; a view it left is told; while a button is held
/// the view that was pressed keeps hearing it, wherever it goes.
pub fn pointer(live: &[PlacedLive], p: Option<(f32, f32)>) {
    let mut st = pointing();
    if let (Some((id, _)), Some(p)) = (st.held, p) {
        if let Some(v) = live.iter().find(|v| v.id == id) {
            let (x, y) = local(v, p);
            send(id, Msg::Input(Input::Move { x, y }));
        }
        return;
    }
    let over = p.and_then(|p| under(live, p).map(|v| (v, p)));
    let now = over.map(|(v, _)| v.id);
    if st.hover != now {
        if let Some(old) = st.hover {
            send(old, Msg::Input(Input::Leave));
        }
        st.hover = now;
    }
    if let Some((v, p)) = over {
        let (x, y) = local(v, p);
        send(v.id, Msg::Input(Input::Move { x, y }));
    }
}

/// A button went down or up. True if a live view took it: a press on one, the release of a press that began on one.
pub fn button(live: &[PlacedLive], p: Option<(f32, f32)>, b: u8, down: bool) -> bool {
    let mut st = pointing();
    if down {
        let Some(p) = p else { return false };
        match under(live, p) {
            Some(v) => {
                let (x, y) = local(v, p);
                if st.hover != Some(v.id) {
                    st.hover = Some(v.id);
                }
                // A press on it gives it the keyboard; a press on another view takes it from this one.
                if st.focus != Some(v.id) {
                    if let Some(old) = st.focus {
                        send(old, Msg::Input(Input::Blur));
                    }
                    st.focus = Some(v.id);
                }
                st.held.get_or_insert((v.id, b));
                send(v.id, Msg::Input(Input::Down { x, y, button: b }));
                true
            }
            None => {
                // On anything else: the keyboard is not a view's any more.
                if let Some(old) = st.focus.take() {
                    send(old, Msg::Input(Input::Blur));
                }
                false
            }
        }
    } else {
        let Some((id, held)) = st.held.filter(|(_, held)| *held == b) else { return false };
        st.held = None;
        let (x, y) = match (p, live.iter().find(|v| v.id == id)) {
            (Some(p), Some(v)) => local(v, p),
            _ => (-1.0, -1.0),
        };
        send(id, Msg::Input(Input::Up { x, y, button: held }));
        true
    }
}

/// The wheel, over a live view: to it. True if there was one.
pub fn wheel(live: &[PlacedLive], p: Option<(f32, f32)>, dx: f32, dy: f32) -> bool {
    let Some(p) = p else { return false };
    let Some(v) = under(live, p) else { return false };
    let (x, y) = local(v, p);
    send(v.id, Msg::Input(Input::Wheel { x, y, dx, dy }))
}

/// A key, for the view that has the keyboard (the one pressed last), if it is drawn. True if it took it.
pub fn key(live: &[PlacedLive], k: super::keys::KeyInput) -> bool {
    let st = pointing();
    let Some(id) = st.focus else { return false };
    if !live.iter().any(|v| v.id == id) {
        return false;
    }
    send(id, Msg::Input(Input::Key(k)))
}

/// Whether a live view has the keyboard now (so the scene's own text editing leaves the keys alone).
pub fn has_keyboard(live: &[PlacedLive]) -> bool {
    pointing().focus.is_some_and(|id| live.iter().any(|v| v.id == id))
}

/// The keyboard is taken from the views (the scene lost it).
pub fn blur() {
    let mut st = pointing();
    if let Some(old) = st.focus.take() {
        send(old, Msg::Input(Input::Blur));
    }
}

#[allow(dead_code)]
fn unused(_: PathBuf) {}
