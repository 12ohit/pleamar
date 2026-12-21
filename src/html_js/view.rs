//! The live views of a process, from the frame thread's side: made when a `live` image is first drawn, kept while it is
//! asked for, put to sleep when it is not seen (lightly, then deeply: the thread, the card's textures and the memory
//! of its heap go), woken when it is, started again when its files change, ended when nobody asks for it any more. And what reaches them from the scene: the pointer, the wheel, the keys, the logic's
//! messages; what they tell the scene: `pleamar.emit`, a link, `ready`, `error`, `stopped`.
//!
//! The frame thread never waits for a view (but in a film, whose clock is virtual: there each round waits for the
//! views to have done what the round gave them, so that the same scene and the same script film the same frames).

use super::live::{self, Cfg, Exit, Geometry, Input, Msg, Shared, Stats};
use super::{Limits, LogLevel};
use crate::gpu::LivePlace;
use crate::html::{Taken as HtmlTaken, View};
use crate::scene::{HtmlOpts, image_answers};
use blitz_dom::FontContext;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// How long a view that is not seen goes on before it is put to sleep (document and engine put down; its thread, its
/// textures and a still of its picture stay: seen again within this, it shows at once as it was). `PLEAMAR_LIVE_SLEEP`,
/// in seconds.
const SLEEP_AFTER: Duration = Duration::from_secs(3);
/// ... and before the sleep is deep: the thread ends and the card lets go of the textures; what stays is the view's
/// source, its `pleamar.state`, what the scene said meanwhile and the still. `PLEAMAR_LIVE_DEEP`, in seconds (`off`: never).
const DEEP_AFTER: Duration = Duration::from_secs(12);
/// How long one that nobody asks for lives on: a view in deep sleep costs a few KB, so its state is kept for long.
/// `PLEAMAR_LIVE_END`, in seconds.
const END_AFTER: Duration = Duration::from_secs(600);
/// How often the files of the document are looked at for a change.
const LOOK_EVERY: Duration = Duration::from_millis(400);
/// How many views may be awake at once in a process (`PLEAMAR_LIVE_VIEWS`).
const MOST_AWAKE: usize = 8;
/// How long a view that is down has to stay in sight before it is woken: a list put together again may draw, for a
/// frame or two, rows that are nowhere near where they end up. Its picture is there meanwhile. `PLEAMAR_LIVE_DWELL`,
/// in seconds.
const DWELL: Duration = Duration::from_millis(250);
/// One that comes towards the window that hides it (a list being scrolled) is woken before it is seen, from this many
/// windows away. `PLEAMAR_LIVE_AHEAD` (0: only when seen).
const AHEAD: f32 = 1.0;

/// The times of the stages of a view's sleep (see the constants above), settable by the environment for a test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timings {
    pub sleep: Duration,
    pub deep: Option<Duration>,
    pub end: Duration,
    pub dwell: Duration,
    pub ahead: f32,
    /// The most views awake at once.
    pub most: usize,
}

impl Timings {
    fn from_env() -> Timings {
        let secs = |name: &str| std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0).map(Duration::from_secs_f64);
        let sleep = secs("PLEAMAR_LIVE_SLEEP").unwrap_or(SLEEP_AFTER);
        let deep = match std::env::var("PLEAMAR_LIVE_DEEP") {
            Ok(v) if matches!(v.trim(), "off" | "never" | "no") => None,
            _ => Some(secs("PLEAMAR_LIVE_DEEP").unwrap_or(DEEP_AFTER).max(sleep)),
        };
        let ahead = std::env::var("PLEAMAR_LIVE_AHEAD").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(AHEAD);
        let most = std::env::var("PLEAMAR_LIVE_VIEWS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(MOST_AWAKE);
        Timings { sleep, deep, end: secs("PLEAMAR_LIVE_END").unwrap_or(END_AFTER), dwell: secs("PLEAMAR_LIVE_DWELL").unwrap_or(DWELL), ahead, most }
    }
}

fn timings() -> &'static Timings {
    static T: OnceLock<Timings> = OnceLock::new();
    T.get_or_init(Timings::from_env)
}

/// `PLEAMAR_LIVE_LOG=1`: each change of a view's stage in the log.
fn logging() -> bool {
    static L: OnceLock<bool> = OnceLock::new();
    *L.get_or_init(|| std::env::var("PLEAMAR_LIVE_LOG").is_ok_and(|v| !v.is_empty() && v != "0"))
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

/// How asleep a view is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Stage {
    Awake,
    /// Document and engine down; the thread, the textures and a still kept: it wakes at once.
    Light,
    /// The thread ended and the textures let go: a still, its state and its queue.
    Deep,
}

struct Entry {
    id: u64,
    name: String,
    /// What it is made from: kept for the thread of its waking.
    cfg: Cfg,
    tx: Sender<Msg>,
    sh: Arc<Shared>,
    /// What was taken from the thread's last paint: what the drawing uses, its textures uploaded.
    view: Option<Arc<View>>,
    geom: Geometry,
    style: u64,
    /// The last time the drawing asked for it, and the last time it was seen on the screen (the render's clock).
    asked: std::time::Instant,
    seen: std::time::Instant,
    stage: Stage,
    /// Since when it has been in sight without a break.
    visible_since: Option<std::time::Instant>,
    /// It has been in sight for that long at least once.
    was_seen: bool,
    /// How many windows away it is (`LivePlace::gap`), when that last changed, where it last stayed put, and since when
    /// it has been nearer than that: it is coming.
    gap: f32,
    moved: std::time::Instant,
    rest: Option<f32>,
    coming_since: Option<std::time::Instant>,
    /// The card holds no textures for its pages: its still goes up before it is shown.
    blank: bool,
    /// What the scene said to it while it is in deep sleep (its thread is not there to keep it).
    queue: Waiting,
    /// The css of its `style:` as last given.
    style_text: Option<String>,
    /// What of the picture the view was last told is on the screen (in its pixels), once it has been seen.
    told: Option<Vec<[u32; 4]>>,
    looked: std::time::Instant,
    join: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<Key, Entry>,
    by_id: HashMap<u64, Sender<Msg>>,
    next_id: u64,
    /// The pages the drawing holds now, and what of each is on the screen (its own pixels).
    drawn: HashSet<u32>,
    seen: HashMap<u32, [u32; 4]>,
    /// Where each view is in that drawing, by its id: whether it is seen, and if not how far from it.
    places: Places,
    /// The theme the scene gave a view by its name, for the ones made later.
    themes: HashMap<String, serde_json::Value>,
    said_full: bool,
}

type Places = HashMap<u64, (bool, f32)>;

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
        // Room for it: the awake ones are at most so many; the least recently seen of those not in sight goes to sleep.
        let most = timings().most;
        if !make_room(&mut r.entries, &r.places, most, None) {
            if !std::mem::replace(&mut r.said_full, true) {
                eprintln!("html   · {most} live views are seen at once: the next ones are drawn as documents with no scripts (PLEAMAR_LIVE_VIEWS)");
            }
            return Answer::Static;
        }
        // The fonts are the thread's to take from the shared ones (`html_fonts`): the frame thread never waits for them.
        crate::html_fonts::warm();
        let fonts = crate::html_fonts::placeholder();
        let id = r.next_id;
        r.next_id += 1;
        let grant = super::shell::Grant::of(opts, copy);
        let cfg = Cfg { name: opts.name.clone(), text: text.to_owned(), dir: dir.to_owned(), clear: opts.clear, system: opts.system, fonts, limits: Limits::for_view(opts.system), grant, dry: false };
        let sh = Shared::new(&opts.name, Box::new(crate::stream::wake_render));
        if let Some(t) = r.themes.get(&opts.name).or_else(|| r.themes.get(crate::scene::base_image_name(&opts.name))) {
            *sh.theme.lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
        }
        let (ready_tx, ready_rx) = channel::<()>();
        let (tx, join) = match spawn(&cfg, &sh, geom, virtual_clock, Some(ready_tx), Start::default()) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("html   · the thread of a live view could not start: {e}");
                return Answer::Static;
            }
        };
        r.by_id.insert(id, tx.clone());
        r.entries.insert(key.clone(), Entry { id, name: opts.name.clone(), cfg, tx, sh, view: None, geom, style: 0, asked: now, seen: now, stage: Stage::Awake, visible_since: None, was_seen: false, gap: f32::INFINITY, moved: now, rest: None, coming_since: None, blank: false, queue: Waiting::default(), style_text: None, told: None, looked: now, join: Some(join) });
        if logging() {
            eprintln!("html   · {}: made", opts.name);
        }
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
    // (In deep sleep there is no thread to tell: it is given its size and its css when it is made again.)
    let deep = e.stage == Stage::Deep;
    if e.geom != geom {
        e.geom = geom;
        if !deep {
            let _ = e.tx.send(Msg::Resize(geom));
        }
    }
    if style_hash != e.style {
        e.style = style_hash;
        e.style_text = Some(style.unwrap_or("").to_owned());
        if !deep {
            let _ = e.tx.send(Msg::Style(style.unwrap_or("").to_owned()));
        }
    }
    // The files it is made of, looked at now and then: a change starts the view again, with its state. (One in deep
    // sleep reads them anew when it wakes.)
    if !deep && !virtual_clock && e.looked.elapsed_on_real() >= LOOK_EVERY {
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

/// Room for one more awake view (`most` at most): if there is none, the least recently seen of those not in sight goes
/// to light sleep. `ahead_of`: the one to be woken is not seen yet, only coming from that far, and takes the place of
/// none that is as near as it is. `false`, there is no room.
fn make_room(entries: &mut HashMap<Key, Entry>, places: &Places, most: usize, ahead_of: Option<f32>) -> bool {
    loop {
        if entries.values().filter(|e| e.stage == Stage::Awake).count() < most {
            return true;
        }
        let victim = entries
            .values_mut()
            .filter(|e| e.stage == Stage::Awake && !places.get(&e.id).is_some_and(|p| p.0))
            .filter(|e| ahead_of.is_none_or(|g| e.gap > g))
            .min_by_key(|e| (e.seen, e.id));
        let Some(e) = victim else { return false };
        e.stage = Stage::Light;
        let _ = e.tx.send(Msg::Suspend);
        if logging() {
            eprintln!("html   · {}: light sleep (over the cap)", e.name);
        }
    }
}

/// The card gets the still of a view that has no textures: what its place shows until it paints.
fn cover(e: &mut Entry, taken: &mut HtmlTaken) {
    let Some(pixels) = e.sh.still.lock().unwrap_or_else(|x| x.into_inner()).as_ref().map(|s| s.decode()) else { return };
    // (Whatever the round was to let go of them is not to.)
    taken.dropped.retain(|p| !pixels.iter().any(|s| s.0 == *p));
    taken.uploads.extend(pixels);
    taken.repainted = true;
    e.blank = false;
}

/// Where the live views are in the drawing just put together. `true`: one that is not awake is in sight or coming, and
/// another round is wanted to see to it.
pub fn note_places(places: &[LivePlace]) -> bool {
    let Some(reg) = LIVE.get() else { return false };
    let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *guard;
    r.places.clear();
    for p in places {
        // (Drawn in two places: the nearer.)
        let at = r.places.entry(p.id).or_insert((p.visible, p.gap));
        *at = (at.0 || p.visible, at.1.min(p.gap));
    }
    r.entries.values().any(|e| r.places.get(&e.id).is_some_and(|p| (p.0 || e.rest.is_some_and(|x| p.1 < x)) && (e.stage != Stage::Awake || e.blank)))
}

/// After the drawing and before it is painted: a view in deep sleep that is in sight (or coming) gets its still in this
/// very frame.
pub fn uncover(taken: &mut HtmlTaken) {
    let Some(reg) = LIVE.get() else { return };
    let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *guard;
    let ahead = timings().ahead;
    let now = crate::clock::now();
    for e in r.entries.values_mut().filter(|e| e.blank) {
        let Some(&(visible, gap)) = r.places.get(&e.id) else { continue };
        if visible || (gap <= ahead && e.rest.is_some_and(|x| gap < x - STEP)) {
            cover(e, taken);
            e.seen = now;
        }
    }
}

/// The least a view has to come nearer, in windows, to be coming.
const STEP: f32 = 0.005;

/// How many messages of the scene wait for a view that is asleep, at most: past it the oldest are let go (the
/// scene's `html.post` is told nothing, the view's log says so once the view is awake).
const MOST_QUEUED: usize = 64;
/// ... and how many bytes of them (as json), whichever comes first.
const MOST_QUEUED_BYTES: usize = 4 << 20;

/// What a view is sent while it sleeps, kept for when it wakes: its messages in order (`html.post`), the theme (the
/// last), and the css of its `style:` (the last).
#[derive(Default)]
pub struct Waiting {
    messages: std::collections::VecDeque<(String, serde_json::Value, usize)>,
    bytes: usize,
    lost: usize,
}

impl Waiting {
    /// What was queued after this, in the order it came (the same limits and the same single theme apply).
    fn append(&mut self, later: Waiting) {
        self.lost += later.lost;
        for (name, value, _) in later.messages {
            self.push(name, value);
        }
    }

    fn push(&mut self, name: String, value: serde_json::Value) {
        // A theme is what it last was, not every step to it.
        if name == "theme" {
            self.messages.retain(|m| m.0 != "theme");
            self.bytes = self.messages.iter().map(|m| m.2).sum();
        }
        let size = value.to_string().len() + name.len();
        while !self.messages.is_empty() && (self.messages.len() >= MOST_QUEUED || self.bytes + size > MOST_QUEUED_BYTES) {
            if let Some(old) = self.messages.pop_front() {
                self.bytes -= old.2;
                self.lost += 1;
            }
        }
        self.bytes += size;
        self.messages.push_back((name, value, size));
    }
}

/// What a thread of a view begins with when it is not the view's first: the queue and the css it had, and whether it
/// comes back from a deep sleep (the page is told).
#[derive(Default)]
pub struct Handoff {
    pub waiting: Waiting,
    pub style: Option<String>,
    /// It was put down for a sleep (and may be made again), not stopped by a failure.
    pub revive: bool,
}

#[derive(Default)]
struct Start {
    handoff: Handoff,
    /// The view is made again (`resume`), not for the first time.
    resumed: bool,
    /// ... after a deep sleep.
    from_deep: bool,
}

/// The thread of a view, with its channel: a new view, or one waking from a deep sleep.
fn spawn(cfg: &Cfg, sh: &Arc<Shared>, geom: Geometry, virtual_clock: bool, ready: Option<Sender<()>>, start: Start) -> std::io::Result<(Sender<Msg>, std::thread::JoinHandle<()>)> {
    let (tx, rx) = channel::<Msg>();
    *sh.inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
    let (sh2, cfg2) = (sh.clone(), cfg.clone());
    let join = std::thread::Builder::new().name(format!("pleamar-live-{}", cfg.name)).stack_size(8 << 20).spawn(move || thread_main(cfg2, rx, sh2, ready, geom, virtual_clock, start))?;
    Ok((tx, join))
}

fn thread_main(mut cfg: Cfg, rx: std::sync::mpsc::Receiver<Msg>, sh: Arc<Shared>, ready: Option<Sender<()>>, geom0: Geometry, virtual_clock: bool, start: Start) {
    cfg.fonts = crate::html_fonts::shared();
    let origin = crate::clock::now();
    let clock: live::Clock = Rc::new(move || crate::clock::since(origin).as_secs_f64() * 1000.0);
    let mut geom = geom0;
    let mut resumed = start.resumed;
    let mut from_deep = start.from_deep;
    let mut ready = ready;
    let mut waiting = start.handoff.waiting;
    // The css of the image's `style:` as last told: a view made again (woken, reloaded) wears it from its first picture.
    let mut style: Option<String> = start.handoff.style;
    loop {
        let booted = live::Awake::boot(&cfg, &sh, geom, clock.clone(), resumed);
        if let Some(r) = ready.take() {
            let _ = r.send(());
        }
        let revive = match booted {
            Ok(mut a) => {
                if let Some(css) = &style {
                    a.style(css);
                }
                if waiting.lost > 0 {
                    let why = format!("{} messages of the scene were let go while the view slept (it keeps the last {MOST_QUEUED})", std::mem::take(&mut waiting.lost));
                    sh.log(LogLevel::Warn, &why);
                }
                // A page made again is told so (`pleamar.on("wake")`), before what the scene said while it slept.
                if resumed {
                    a.deliver("wake", serde_json::json!({ "deep": std::mem::take(&mut from_deep) }));
                }
                // What the scene said while it was asleep, in the order it was said.
                waiting.bytes = 0;
                for (name, value, _) in std::mem::take(&mut waiting.messages) {
                    a.deliver(&name, value);
                }
                let exit = live::run(&mut a, &rx, virtual_clock);
                geom = a.geom;
                style = a.style_text().map(str::to_owned).or(style);
                if matches!(exit, Exit::Suspend | Exit::Deep) {
                    // The page's last word, and the picture it leaves.
                    a.going_to_sleep();
                    let still = if timings().deep.is_some() { a.still() } else { None };
                    if logging() {
                        eprintln!("html   · {}: still {}", cfg.name, still.as_ref().map_or("none".to_owned(), |s| format!("{} bytes", s.bytes())));
                    }
                    // (One woken and put down before it painted leaves the still it had.)
                    if a.has_painted() {
                        *sh.still.lock().unwrap_or_else(|e| e.into_inner()) = still;
                    }
                }
                // Engine and document are put down here, in the thread that made them.
                drop(a);
                // What they left free in this thread's heap goes back to the system.
                crate::alloc_report::give_back();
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
                    Exit::Deep => {
                        sh.out().asleep = true;
                        *sh.handoff.lock().unwrap_or_else(|e| e.into_inner()) = Some(Handoff { waiting: std::mem::take(&mut waiting), style: style.take(), revive: true });
                        return;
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
                Ok(Msg::Deliver(name, value)) if revive => waiting.push(name, value),
                Ok(Msg::Theme(t)) if revive => {
                    // The scheme and variables are the document's at its next boot; the page is told when it is up.
                    *sh.theme.lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
                    waiting.push("theme".to_owned(), t);
                }
                Ok(Msg::Style(css)) => style = Some(css),
                Ok(Msg::Deep) => {
                    // The thread goes: what the scene said so far, and the css, wait for the next one in the handoff.
                    *sh.handoff.lock().unwrap_or_else(|e| e.into_inner()) = Some(Handoff { waiting: std::mem::take(&mut waiting), style: style.take(), revive });
                    return;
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
/// drawing is made again if a size changed), what they said goes to the scene, those not seen go to sleep (lightly,
/// then deeply), those seen that were asleep wake, and those nobody asks for end.
pub fn take(taken: &mut HtmlTaken) {
    take_at(taken, crate::clock::now(), timings());
}

fn take_at(taken: &mut HtmlTaken, now: std::time::Instant, t: &Timings) {
    let Some(reg) = LIVE.get() else { return };
    let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *guard;
    let virtual_clock = crate::clock::is_virtual();
    if virtual_clock {
        // The round's tick: every view awake does what is due on the virtual clock and says when it is done.
        let waits: Vec<_> = r
            .entries
            .values()
            .filter(|e| e.stage != Stage::Deep)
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
    // Those to be woken: the key and whether it is in sight (or only coming).
    let mut wake: Vec<(Key, bool)> = Vec::new();
    for (key, e) in r.entries.iter_mut() {
        {
            let mut o = e.sh.out();
            if let Some(p) = o.painted.take() {
                e.view = Some(p.view);
                taken.uploads.extend(p.pixels);
                taken.patches.extend(p.patches.into_iter().map(|q| (q.page, q.size, q.rect, q.rgba)));
                taken.dropped.extend(p.dropped);
                taken.reshaped |= p.reshaped;
                taken.repainted |= !p.reshaped;
                e.blank = false;
                // Its own picture is up: the still is not wanted (one that went down since keeps the one it left).
                if e.stage == Stage::Awake {
                    *e.sh.still.lock().unwrap_or_else(|x| x.into_inner()) = None;
                }
            }
            for ev in o.events.drain(..) {
                taken.live_events.push((e.name.clone(), ev));
            }
        }
        // What of its picture is on the screen, in its own pixels: a view that paints only that is told when it changes.
        if let Some(v) = &e.view {
            if e.told.is_some() || v.strips.iter().any(|s| drawn.contains(&s.page)) {
                let mut parts: Vec<[u32; 4]> = v.strips.iter().filter_map(|s| r.seen.get(&s.page).filter(|_| drawn.contains(&s.page)).map(|q| [q[0], s.top + q[1], q[2], s.top + q[3]])).collect();
                parts.sort_unstable();
                if e.told.as_ref() != Some(&parts) {
                    *e.sh.visible.lock().unwrap_or_else(|x| x.into_inner()) = Some(parts.clone());
                    e.told = Some(parts);
                    if e.stage == Stage::Awake {
                        let _ = e.tx.send(Msg::Visible);
                    }
                }
            }
        }
        let (visible, gap) = r.places.get(&e.id).copied().unwrap_or((false, f32::INFINITY));
        if visible {
            e.visible_since.get_or_insert(now);
        }
        // (In a still scene there are no rounds meanwhile: how long it was in sight is known when it leaves.)
        e.was_seen |= e.visible_since.is_some_and(|s| now.saturating_duration_since(s) >= t.dwell);
        if !visible {
            e.visible_since = None;
        }
        if gap != e.gap {
            e.gap = gap;
            e.moved = now;
        }
        // Coming: nearer than where it stayed put. A list put together again that shows it elsewhere for a moment and
        // then where it was is not.
        if !visible && gap <= t.ahead && e.rest.is_some_and(|x| gap < x - STEP) {
            e.coming_since.get_or_insert(now);
        } else {
            e.coming_since = None;
        }
        let held = |since: Option<std::time::Instant>| since.is_some_and(|s| now.saturating_duration_since(s) >= t.dwell);
        let (in_sight, on_its_way) = (held(e.visible_since), held(e.coming_since));
        if gap.is_finite() && (e.rest.is_none() || now.saturating_duration_since(e.moved) >= t.dwell) {
            e.rest = Some(gap);
        }
        if e.stage == Stage::Awake && (visible || e.coming_since.is_some()) {
            e.seen = now;
        }
        let unseen = now.saturating_duration_since(e.seen);
        let wanted = visible || e.coming_since.is_some();
        if e.stage != Stage::Awake && (in_sight || on_its_way) {
            wake.push((key.clone(), in_sight));
        } else if e.stage != Stage::Awake && wanted {
            // Not long enough yet: the render comes round again when it is.
            for since in [e.visible_since, e.coming_since].into_iter().flatten() {
                let at = since + t.dwell;
                if at > now {
                    taken.wake_at = Some(taken.wake_at.map_or(at, |w| w.min(at)));
                }
            }
        } else if !wanted && e.view.is_some() {
            if e.stage == Stage::Awake && unseen > t.sleep {
                e.stage = Stage::Light;
                let _ = e.tx.send(Msg::Suspend);
                if logging() {
                    eprintln!("html   · {}: light sleep", e.name);
                }
            }
            // One never seen goes all the way down as soon as it goes down at all: a list put together again makes
            // the views of rows far from here, and they are not to stay for the long wait.
            let deep = t.deep.map(|d| if e.was_seen { d } else { t.sleep });
            if deep.is_some_and(|d| unseen > d) && (e.stage == Stage::Light || (e.stage == Stage::Deep && !e.blank)) {
                // The textures the card holds for it go (the numbers of its pages stay): a still comes back with it.
                if let Some(v) = &e.view {
                    taken.dropped_textures.extend(v.strips.iter().map(|s| s.page));
                    e.blank = true;
                }
                if e.stage == Stage::Light {
                    e.stage = Stage::Deep;
                    let _ = e.tx.send(Msg::Deep);
                    if logging() {
                        eprintln!("html   · {}: deep sleep", e.name);
                    }
                }
            }
        }
        if now.saturating_duration_since(e.asked) > t.end {
            ended.push(key.clone());
        }
    }
    r.drawn = drawn;
    // Those in sight first; then those coming. With the cap reached, the least recently seen goes to sleep for each.
    wake.sort_by_key(|w| (!w.1, r.entries.get(&w.0).map_or(0, |e| e.id)));
    for (key, in_sight) in wake {
        let Some(e) = r.entries.get(&key) else { continue };
        // (A thread that is still on its way out: next round.)
        if e.stage == Stage::Deep && e.join.as_ref().is_some_and(|j| !j.is_finished()) {
            taken.wake_at = Some(now + Duration::from_millis(10));
            continue;
        }
        let ahead_of = (!in_sight).then_some(e.gap);
        if !make_room(&mut r.entries, &r.places, t.most, ahead_of) {
            continue;
        }
        let Some(e) = r.entries.get_mut(&key) else { continue };
        match e.stage {
            Stage::Awake => {}
            Stage::Light => {
                e.stage = Stage::Awake;
                e.seen = now;
                let _ = e.tx.send(Msg::Resume);
                if logging() {
                    eprintln!("html   · {}: awake (light sleep){}", e.name, if in_sight { "" } else { " ahead" });
                }
            }
            Stage::Deep => {
                // Made again from its source, with what it kept.
                let mut handoff = e.sh.handoff.lock().unwrap_or_else(|x| x.into_inner()).take().unwrap_or_default();
                handoff.waiting.append(std::mem::take(&mut e.queue));
                if handoff.style.is_none() {
                    handoff.style = e.style_text.clone();
                }
                // The place shows the still until the view has painted.
                if e.blank {
                    cover(e, taken);
                }
                let start = Start { handoff: Handoff { revive: true, ..handoff }, resumed: true, from_deep: true };
                match spawn(&e.cfg, &e.sh, e.geom, virtual_clock, None, start) {
                    Ok((tx, join)) => {
                        r.by_id.insert(e.id, tx.clone());
                        e.tx = tx;
                        e.join = Some(join);
                        e.stage = Stage::Awake;
                        e.seen = now;
                        if logging() {
                            eprintln!("html   · {}: awake (deep sleep){}", e.name, if in_sight { "" } else { " ahead" });
                        }
                    }
                    Err(why) => eprintln!("html   · the thread of a live view could not start: {why}"),
                }
            }
        }
    }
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
pub fn note_drawn(pages: &[u32], seen: &[(u32, [u32; 4])]) {
    if let Some(reg) = LIVE.get() {
        let mut r = reg.lock().unwrap_or_else(|e| e.into_inner());
        r.drawn = pages.iter().copied().collect();
        r.seen = seen.iter().copied().collect();
    }
}

/// `html.post(name, event, data)` of the logic: to every live view of that image, for `pleamar.on(event, …)`.
pub fn post(name: &str, event: &str, data: serde_json::Value) -> usize {
    let Some(reg) = LIVE.get() else { return 0 };
    let mut r = reg.lock().unwrap_or_else(|e| e.into_inner());
    r.entries
        .values_mut()
        .filter(|e| image_answers(&e.name, name))
        .filter_map(|e| match e.stage {
            // In deep sleep nobody is there to keep it: it waits here, for the thread of the waking.
            Stage::Deep => Some(e.queue.push(event.to_owned(), data.clone())),
            _ => e.tx.send(Msg::Deliver(event.to_owned(), data.clone())).ok(),
        })
        .count()
}

/// `html.theme(name, { scheme, vars })`: the scheme of the document and the variables of its theme.
pub fn theme(name: &str, theme: serde_json::Value) -> usize {
    let mut r = registry();
    // The image's theme is all its mounts': one given to a mount before goes.
    r.themes.retain(|k, _| k == name || crate::scene::base_image_name(k) != name);
    r.themes.insert(name.to_owned(), theme.clone());
    r.entries
        .values_mut()
        .filter(|e| image_answers(&e.name, name))
        .filter_map(|e| match e.stage {
            // (As the thread does when it is down: the theme is the document's at its next boot.)
            Stage::Deep => {
                *e.sh.theme.lock().unwrap_or_else(|x| x.into_inner()) = theme.clone();
                Some(e.queue.push("theme".to_owned(), theme.clone()))
            }
            _ => e.tx.send(Msg::Theme(theme.clone())).ok(),
        })
        .count()
}

/// `html.restart(name)`: a view that was stopped is let to try again.
pub fn restart(name: &str) -> usize {
    let r = registry();
    r.entries.values().filter(|e| image_answers(&e.name, name)).filter(|e| e.tx.send(Msg::Restart).is_ok()).count()
}

/// What each view is doing, for `html.stats` and the measurements.
pub fn stats() -> Vec<(String, Stats, Option<String>, bool)> {
    let Some(reg) = LIVE.get() else { return Vec::new() };
    let r = reg.lock().unwrap_or_else(|e| e.into_inner());
    r.entries.values().map(|e| {
        let o = e.sh.out();
        (e.name.clone(), o.stats.clone(), o.stopped.clone().or_else(|| o.failed.clone()), e.stage != Stage::Awake)
    }).collect()
}

/// How many views are awake now.
pub fn awake() -> usize {
    LIVE.get().map_or(0, |r| r.lock().unwrap_or_else(|e| e.into_inner()).entries.values().filter(|e| e.stage == Stage::Awake).count())
}

/// The stage of each view, by its image's name: for the log, the tests and the measurements.
pub fn stages() -> Vec<(String, Stage)> {
    let Some(reg) = LIVE.get() else { return Vec::new() };
    let r = reg.lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<_> = r.entries.values().map(|e| (e.name.clone(), e.stage)).collect();
    v.sort();
    v
}

/// What a live document holds, as `--describe` tells it: its elements (device pixels of its picture) and what it says.
/// The thread that has the document is asked, and answers between two tasks.
pub fn elements(id: u64) -> Option<(Vec<crate::html::ElementInfo>, String)> {
    let (tx, rx) = channel();
    if !send(id, Msg::Elements(tx)) {
        return None;
    }
    rx.recv_timeout(Duration::from_millis(400)).ok()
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

/// Where the text cursor is, on the scene (x, y, width, height), if the view that has the keyboard has the focus in a
/// field: the input method's window opens beside it.
pub fn ime_caret(live: &[PlacedLive]) -> Option<[f32; 4]> {
    let id = pointing().focus?;
    let v = live.iter().find(|v| v.id == id)?;
    let c = (*registry().entries.values().find(|e| e.id == id)?.sh.caret.lock().unwrap())?;
    let (kx, ky) = ((v.whole[2] - v.whole[0]) / v.css.0.max(0.001), (v.whole[3] - v.whole[1]) / v.css.1.max(0.001));
    Some([v.whole[0] + c[0] * kx, v.whole[1] + c[1] * ky, c[2] * kx, c[3] * ky])
}

/// What an input method did, for the field of the view that has the keyboard: `false` if there is none, or it has no
/// field with the focus (the scene's own fields get it then).
pub fn ime(live: &[PlacedLive], delete: (usize, usize), commit: Option<String>, preedit: Option<(String, Option<(usize, usize)>)>) -> bool {
    let Some(id) = pointing().focus else { return false };
    if !live.iter().any(|v| v.id == id) || ime_caret(live).is_none() {
        return false;
    }
    send(id, Msg::Input(Input::Ime { delete, commit, preedit }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html_js::live::{EventKind, Shared};

    /// A view's thread on the real clock, with a channel to talk to it and the state it shares.
    fn thread_for(html: &str, geom: Geometry) -> (Sender<Msg>, Arc<Shared>, std::thread::JoinHandle<()>) {
        let cfg = Cfg { name: "asleep".into(), text: html.to_owned(), dir: std::env::temp_dir(), clear: false, system: false, fonts: FontContext::default(), limits: Limits::for_view(false), grant: Default::default(), dry: false };
        let sh = Shared::new("asleep", Box::new(|| {}));
        let (tx, rx) = channel::<Msg>();
        let (ready_tx, ready_rx) = channel::<()>();
        let sh2 = sh.clone();
        let join = std::thread::spawn(move || thread_main(cfg, rx, sh2, Some(ready_tx), geom, false, Start::default()));
        ready_rx.recv_timeout(Duration::from_secs(20)).expect("it boots");
        (tx, sh, join)
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let t0 = std::time::Instant::now();
        while !ok() {
            assert!(t0.elapsed() < Duration::from_secs(20), "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn heard(sh: &Arc<Shared>) -> Vec<f64> {
        sh.out().events.iter().filter(|e| e.name == "got" && e.kind == EventKind::Script).filter_map(|e| e.data.as_f64()).collect()
    }

    const LISTENER: &str = "<body style='margin:0'><div id='b' style='width:40px;height:20px;background:var(--accent,#00f)'></div><script>pleamar.on('ping', function (d) { pleamar.emit('got', d.n); });</script></body>";

    /// `html.post` while a view sleeps is not lost: it waits (a few, the last ones) and is delivered, in order, when
    /// the view wakes. The css of its `style:` given meanwhile is worn from its first picture.
    #[test]
    fn what_the_scene_says_to_a_sleeping_view_is_told_when_it_wakes() {
        let (tx, sh, join) = thread_for(LISTENER, Geometry { width: 100, height: 0, scale: 1.0 });
        tx.send(Msg::Suspend).unwrap();
        wait_for("the view to sleep", || sh.out().asleep);
        for n in 1..=3 {
            tx.send(Msg::Deliver("ping".into(), serde_json::json!({ "n": n }))).unwrap();
        }
        tx.send(Msg::Style(":root { --accent: #f00 }".into())).unwrap();
        tx.send(Msg::Resume).unwrap();
        wait_for("the three messages", || heard(&sh).len() >= 3);
        assert_eq!(heard(&sh), vec![1.0, 2.0, 3.0], "in the order they were said");
        // The picture after waking wears the css: red at its corner (the one it had before sleeping is blue).
        let corner = || {
            let o = sh.out();
            o.painted.as_ref().map(|p| {
                let rgba = &p.pixels[0].2;
                [rgba[(5 * 100 + 5) * 4], rgba[(5 * 100 + 5) * 4 + 1], rgba[(5 * 100 + 5) * 4 + 2]]
            })
        };
        wait_for("the css to be worn", || corner() == Some([255, 0, 0]));
        let px = corner().unwrap();
        assert_eq!(px, [255, 0, 0], "the css given while it slept is worn");
        tx.send(Msg::Quit).unwrap();
        join.join().unwrap();
    }

    /// More than a view can hold while it sleeps: the oldest are let go, and the view says so.
    #[test]
    fn a_sleeping_view_keeps_the_last_messages_and_says_how_many_were_let_go() {
        let (tx, sh, join) = thread_for(LISTENER, Geometry { width: 100, height: 0, scale: 1.0 });
        tx.send(Msg::Suspend).unwrap();
        wait_for("the view to sleep", || sh.out().asleep);
        for n in 1..=100 {
            tx.send(Msg::Deliver("ping".into(), serde_json::json!({ "n": n }))).unwrap();
        }
        tx.send(Msg::Resume).unwrap();
        wait_for("the last message", || heard(&sh).last() == Some(&100.0));
        let said = heard(&sh);
        assert_eq!(said.len(), MOST_QUEUED, "it kept the last {MOST_QUEUED}");
        assert_eq!(said[0], (100 - MOST_QUEUED + 1) as f64, "the oldest were the ones let go");
        assert!(sh.out().logs.iter().any(|l| l.1.contains("let go while the view slept")), "and it says so");
        tx.send(Msg::Quit).unwrap();
        join.join().unwrap();
    }

    /// A page that counts how many times it was made, remembers it in `pleamar.state`, and tells the scene what it hears.
    const COUNTER: &str = "<body style='margin:0'><div id='b' style='width:40px;height:20px;background:#00f'></div><script>\
        var s = pleamar.state.get() || { boots: 0 }; s.boots++; pleamar.state.set(s);\
        pleamar.on('ping', function (d) { pleamar.emit('got', d.n); });\
        pleamar.on('wake', function (d) { pleamar.emit('woke', d.deep ? 1 : 0); });\
        pleamar.on('sleep', function () { pleamar.emit('slept', s.boots); });\
        pleamar.emit('boots', s.boots);</script></body>";

    fn names(sh: &Arc<Shared>) -> Vec<String> {
        sh.out().events.iter().map(|e| e.name.clone()).collect()
    }

    /// Deep sleep ends the thread and leaves, for the next one, what the page keeps (its state), what the scene said
    /// meanwhile and a still; the page made again gets its state back, is told it woke, and then hears what was said,
    /// in order, in the order the docs promise (`ready`/`resume`, `wake`, the messages).
    #[test]
    fn a_deep_sleep_ends_the_thread_and_the_waking_gets_back_state_and_messages() {
        let geom = Geometry { width: 100, height: 0, scale: 1.0 };
        let (tx, sh, join) = thread_for(COUNTER, geom);
        wait_for("the first boot", || names(&sh).iter().any(|n| n == "boots"));
        assert_eq!(sh.state.lock().unwrap()["boots"], 1);
        sh.out().events.clear();
        tx.send(Msg::Suspend).unwrap();
        wait_for("the view to sleep", || sh.out().asleep);
        // The last word of the page, and a picture left behind.
        assert!(names(&sh).iter().any(|n| n == "slept"), "the page was told it was going down: {:?}", names(&sh));
        let still = sh.still.lock().unwrap().take().expect("a view that went to sleep leaves its picture");
        assert!(still.bytes() < 4096, "a mostly flat page compresses to nothing: {} bytes", still.bytes());
        let px = still.decode();
        assert_eq!(px.len(), 1);
        let (_, (w, rows), rgba) = &px[0];
        assert_eq!(*w, 100);
        assert_eq!(rgba.len(), (*w * *rows * 4) as usize);
        assert_eq!(&rgba[(5 * 100 + 5) * 4..(5 * 100 + 5) * 4 + 4], &[0, 0, 255, 255], "the still is the page's picture");
        // Said while it sleeps lightly: the thread keeps it. Then the deep sleep: the thread goes, and hands it over.
        for n in 1..=2 {
            tx.send(Msg::Deliver("ping".into(), serde_json::json!({ "n": n }))).unwrap();
        }
        tx.send(Msg::Style(":root { --x: 1 }".into())).unwrap();
        tx.send(Msg::Deep).unwrap();
        join.join().expect("the thread ends by itself");
        let mut handoff = sh.handoff.lock().unwrap().take().expect("it leaves what it kept");
        assert_eq!(handoff.waiting.messages.len(), 2);
        assert_eq!(handoff.style.as_deref(), Some(":root { --x: 1 }"));
        assert_eq!(sh.state.lock().unwrap()["boots"], 1, "the state is in the shared part, not in the thread");
        // Said while it is deep: the frame thread keeps it, and gives it after.
        let mut later = Waiting::default();
        later.push("ping".into(), serde_json::json!({ "n": 3 }));
        handoff.waiting.append(later);
        sh.out().events.clear();
        sh.out().asleep = true;
        let (tx2, rx2) = channel::<Msg>();
        let (sh2, cfg) = (sh.clone(), Cfg { name: "asleep".into(), text: COUNTER.to_owned(), dir: std::env::temp_dir(), clear: false, system: false, fonts: FontContext::default(), limits: Limits::for_view(false), grant: Default::default(), dry: false });
        let join2 = std::thread::spawn(move || thread_main(cfg, rx2, sh2, None, geom, false, Start { handoff: Handoff { revive: true, ..handoff }, resumed: true, from_deep: true }));
        wait_for("the three messages", || heard(&sh).len() >= 3);
        assert_eq!(heard(&sh), vec![1.0, 2.0, 3.0], "in the order they were said");
        // Its first picture waits a moment for what the scene says on waking, not for ever.
        wait_for("its own picture", || sh.out().painted.is_some());
        let order = names(&sh);
        let at = |n: &str| order.iter().position(|x| x == n).unwrap_or_else(|| panic!("{n} in {order:?}"));
        assert!(at("boots") < at("resume") && at("resume") < at("woke") && at("woke") < at("got"), "state, then `resume`, then `wake`, then the messages: {order:?}");
        let woke: Vec<f64> = sh.out().events.iter().filter(|e| e.name == "woke").filter_map(|e| e.data.as_f64()).collect();
        assert_eq!(woke, vec![1.0], "the page is told the sleep was a deep one");
        let boots: Vec<f64> = sh.out().events.iter().filter(|e| e.name == "boots").filter_map(|e| e.data.as_f64()).collect();
        assert_eq!(boots, vec![2.0], "its state came back: this is its second boot");
        tx2.send(Msg::Quit).unwrap();
        join2.join().unwrap();
        drop(tx);
    }

    /// The registry is one for the process: the tests of the frame thread's side take turns.
    static TURN: Mutex<()> = Mutex::new(());

    /// Rounds of the frame thread with the times and the places given, so nothing waits.
    struct Rounds {
        t: Timings,
        t0: std::time::Instant,
        events: Vec<(String, f64)>,
    }

    impl Rounds {
        fn new(most: usize) -> Rounds {
            let t = Timings { sleep: Duration::from_secs(3), deep: Some(Duration::from_secs(12)), end: Duration::from_secs(600), dwell: Duration::from_millis(250), ahead: 1.0, most };
            Rounds { t, t0: std::time::Instant::now(), events: Vec::new() }
        }

        /// A round at `at` seconds, with the last drawing having these views: by name, seen or so many windows away.
        fn go(&mut self, at: f64, places: &[(&str, bool, f32)]) -> HtmlTaken {
            let id = |name: &str| LIVE.get().and_then(|l| l.lock().unwrap().entries.values().find(|e| e.name == name).map(|e| e.id));
            let drawn: Vec<LivePlace> = places.iter().filter_map(|p| Some(LivePlace { id: id(p.0)?, visible: p.1, gap: p.2 })).collect();
            note_places(&drawn);
            let mut taken = HtmlTaken::default();
            take_at(&mut taken, self.t0 + Duration::from_secs_f64(at), &self.t);
            self.events.extend(taken.live_events.iter().map(|(_, ev)| (ev.name.clone(), ev.data.as_f64().unwrap_or(-1.0))));
            taken
        }

        /// Views of these names, made and with their first picture; their pages.
        fn made(&mut self, names: &[&str]) -> Vec<Vec<u32>> {
            names
                .iter()
                .map(|name| {
                    let opts = crate::scene::HtmlOpts { live: true, name: (*name).into(), ..Default::default() };
                    let mut pages = Vec::new();
                    wait_for("its first picture", || {
                        self.go(0.0, &[]);
                        if let Answer::Live(Some(v)) = view(COUNTER, &std::env::temp_dir(), &opts, 0, 100, 0, 1.0, None) {
                            pages = v.strips.iter().map(|s| s.page).collect();
                        }
                        !pages.is_empty()
                    });
                    pages
                })
                .collect()
        }

        /// All of them ended, for the next test.
        fn end(mut self) {
            self.go(10_000.0, &[]);
        }
    }

    fn stage(name: &str) -> Option<Stage> {
        stages().into_iter().find(|s| s.0 == name).map(|s| s.1)
    }

    fn entry_is(name: &str, what: impl Fn(&Entry) -> bool) -> bool {
        LIVE.get().is_some_and(|l| l.lock().unwrap().entries.values().any(|e| e.name == name && what(e)))
    }

    /// The frame thread's side: unseen views go to light sleep, then deep sleep (the card's textures let go, the thread
    /// ended), what the scene says to one in deep sleep waits in its entry, and a seen one wakes with its still and its
    /// state. Times are given to `take_at`, so no waiting.
    #[test]
    fn views_unseen_go_down_by_stages_and_come_back_with_what_they_kept() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rounds::new(8);
        let pages = r.made(&["stages"]).remove(0);
        let seen = [("stages", true, 0.0)];
        assert_eq!(stage("stages"), Some(Stage::Awake));
        // Seen: stays awake. Unseen for a while: light sleep, textures kept.
        r.go(1.0, &seen);
        assert_eq!(stage("stages"), Some(Stage::Awake));
        let taken = r.go(2.0, &[]);
        assert_eq!(stage("stages"), Some(Stage::Awake), "not yet");
        assert!(taken.dropped_textures.is_empty());
        let taken = r.go(5.0, &[]);
        assert_eq!(stage("stages"), Some(Stage::Light), "unseen for 4 s: light sleep");
        assert!(taken.dropped_textures.is_empty(), "light sleep keeps the card's textures");
        wait_for("the view to put its document down", || entry_is("stages", |e| e.sh.out().asleep));
        // Light sleep: the scene says something, it is queued by the thread.
        assert_eq!(post("stages", "ping", serde_json::json!({ "n": 1 })), 1);
        // Deep sleep: the textures go with the page's numbers kept; the thread ends.
        let taken = r.go(14.0, &[]);
        assert_eq!(stage("stages"), Some(Stage::Deep));
        assert_eq!(taken.dropped_textures, pages, "the card lets go of the strips' textures");
        assert!(taken.dropped.is_empty(), "the numbers of the pages stay with the view");
        wait_for("the thread to end", || entry_is("stages", |e| e.join.as_ref().is_some_and(|j| j.is_finished())));
        assert_eq!(post("stages", "ping", serde_json::json!({ "n": 2 })), 1, "to a view in deep sleep the scene's message is kept, and counted");
        assert!(entry_is("stages", |e| e.queue.messages.len() == 1));
        // In sight again: its still goes up with the very drawing that shows it, before it is woken.
        r.events.clear();
        let id = LIVE.get().unwrap().lock().unwrap().entries.values().find(|e| e.name == "stages").map(|e| e.id).unwrap();
        assert!(note_places(&[LivePlace { id, visible: true, gap: 0.0 }]), "another round is wanted");
        let mut taken = HtmlTaken::default();
        uncover(&mut taken);
        assert_eq!(taken.uploads.len(), pages.len(), "the still goes back into the textures");
        assert_eq!(taken.uploads[0].1.0, 100);
        assert_eq!(stage("stages"), Some(Stage::Deep), "and the view is not woken by the drawing alone");
        // Waking: seen for a moment more.
        let taken = r.go(20.0, &seen);
        assert_eq!(stage("stages"), Some(Stage::Deep), "not before it has stayed in sight");
        assert!(taken.wake_at.is_some(), "the render is asked to come back");
        r.go(20.3, &seen);
        assert_eq!(stage("stages"), Some(Stage::Awake));
        wait_for("the messages after the waking", || {
            r.go(20.3, &seen);
            r.events.iter().filter(|e| e.0 == "got").count() >= 2
        });
        let got: Vec<f64> = r.events.iter().filter(|e| e.0 == "got").map(|e| e.1).collect();
        assert_eq!(got, vec![1.0, 2.0], "what was said lightly asleep and what was said deep, in order");
        let boots: Vec<f64> = r.events.iter().filter(|e| e.0 == "boots").map(|e| e.1).collect();
        assert_eq!(boots, vec![2.0], "it kept its state through the deep sleep");
        // Not asked for in ten minutes: ended, with everything it had.
        let taken = r.go(20.0 + 700.0, &[]);
        assert!(stage("stages").is_none() && !taken.dropped.is_empty(), "ended: its pages are let go for good");
    }

    /// A view made out of sight (a list that stamps its far rows) is not kept for the long wait before the deep sleep:
    /// it goes all the way down when it would go down at all. One that stayed in sight, even in a scene with no rounds
    /// meanwhile, waits the whole time.
    #[test]
    fn a_view_never_seen_goes_all_the_way_down_at_once() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rounds::new(8);
        r.made(&["far", "near", "glimpsed"]);
        r.go(1.0, &[("far", false, 2.0), ("near", true, 0.0), ("glimpsed", true, 0.0)]);
        r.go(1.1, &[("far", false, 2.0), ("near", true, 0.0), ("glimpsed", false, 2.0)]);
        r.go(5.0, &[("far", false, 2.0), ("near", false, 2.0), ("glimpsed", false, 2.0)]);
        assert_eq!((stage("far"), stage("glimpsed"), stage("near")), (Some(Stage::Deep), Some(Stage::Deep), Some(Stage::Light)));
        r.end();
    }

    /// Only what stays in sight, or keeps coming towards it, is woken: not what a list shows elsewhere for a moment
    /// while it is put together again, nor what is near and still.
    #[test]
    fn a_view_is_woken_by_what_stays_in_sight_or_comes_towards_it() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rounds::new(8);
        r.made(&["coming"]);
        r.go(1.0, &[("coming", true, 0.0)]);
        r.go(2.0, &[("coming", false, 0.8)]);
        r.go(6.0, &[("coming", false, 0.8)]);
        assert_eq!(stage("coming"), Some(Stage::Light), "unseen: asleep, near or not");
        // Near and still: never woken.
        r.go(8.0, &[("coming", false, 0.8)]);
        assert_eq!(stage("coming"), Some(Stage::Light));
        // Shown for a moment, then back where it was.
        r.go(9.0, &[("coming", true, 0.0)]);
        r.go(9.1, &[("coming", false, 0.8)]);
        r.go(9.6, &[("coming", false, 0.8)]);
        assert_eq!(stage("coming"), Some(Stage::Light), "a moment in sight wakes nothing");
        // The same, nearer for a moment.
        r.go(10.0, &[("coming", false, 0.2)]);
        r.go(10.1, &[("coming", false, 0.8)]);
        r.go(10.6, &[("coming", false, 0.8)]);
        assert_eq!(stage("coming"), Some(Stage::Light), "nor a moment nearer");
        // Not placed at all for a while (its row is not made), then where it was: nothing.
        r.go(11.0, &[]);
        r.go(11.5, &[("coming", false, 0.8)]);
        r.go(12.0, &[("coming", false, 0.8)]);
        assert_eq!(stage("coming"), Some(Stage::Light));
        // Too far to be woken ahead, however much it comes.
        r.go(12.1, &[("coming", false, 3.0)]);
        r.go(12.5, &[("coming", false, 3.0)]);
        r.go(12.6, &[("coming", false, 2.0)]);
        r.go(12.9, &[("coming", false, 2.0)]);
        assert_eq!(stage("coming"), Some(Stage::Light));
        // Scrolled towards: woken before it is seen.
        r.go(13.0, &[("coming", false, 1.5)]);
        r.go(13.4, &[("coming", false, 1.5)]);
        wait_for("its thread to end", || entry_is("coming", |e| e.join.as_ref().is_none_or(|j| j.is_finished())));
        let taken = r.go(13.5, &[("coming", false, 0.9)]);
        assert_eq!(stage("coming"), Some(Stage::Deep), "not before it has come for a moment (unseen this long, it sleeps deeply)");
        assert!(taken.wake_at.is_some());
        r.go(13.6, &[("coming", false, 0.6)]);
        r.go(13.8, &[("coming", false, 0.4)]);
        assert_eq!(stage("coming"), Some(Stage::Awake), "woken ahead");
        r.end();
    }

    /// The cap on awake views holds for waking too: the least recently seen goes to sleep first, and nothing that is in
    /// sight does.
    #[test]
    fn waking_keeps_to_the_cap_of_awake_views() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = Rounds::new(2);
        r.made(&["cap-a", "cap-b", "cap-c"]);
        let (a, b, c) = ("cap-a", "cap-b", "cap-c");
        let at = |n, seen: bool| (n, seen, if seen { 0.0 } else { 3.0 });
        r.go(1.0, &[at(a, true), at(b, true), at(c, true)]);
        r.go(2.0, &[at(a, false), at(b, true), at(c, true)]);
        r.go(6.0, &[at(a, false), at(b, true), at(c, true)]);
        assert_eq!((stage(a), stage(b), stage(c)), (Some(Stage::Light), Some(Stage::Awake), Some(Stage::Awake)));
        // `a` comes back into sight as `b` leaves it: `b` makes room.
        r.go(7.0, &[at(a, true), at(b, false), at(c, true)]);
        r.go(7.3, &[at(a, true), at(b, false), at(c, true)]);
        assert_eq!((stage(a), stage(b), stage(c)), (Some(Stage::Awake), Some(Stage::Light), Some(Stage::Awake)));
        assert_eq!(awake(), 2);
        // All the awake ones in sight: no room, `b` waits (its place shows what it showed).
        r.go(8.0, &[at(a, true), at(b, true), at(c, true)]);
        r.go(8.5, &[at(a, true), at(b, true), at(c, true)]);
        assert_eq!(stage(b), Some(Stage::Light));
        assert_eq!(awake(), 2);
        // `a` goes out of sight: now there is room, at its cost.
        r.go(9.0, &[at(a, false), at(b, true), at(c, true)]);
        r.go(9.3, &[at(a, false), at(b, true), at(c, true)]);
        assert_eq!((stage(a), stage(b), stage(c)), (Some(Stage::Light), Some(Stage::Awake), Some(Stage::Awake)));
        r.end();
    }
}
