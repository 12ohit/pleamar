//! A scene that comes from a file in the language, and that reloads by itself
//! when the file changes. The logic that comes with it is the minimum: it listens.

use crate::scene::*;
use crate::logic::{Context, Script};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// Reads and compiles a scene. The error already comes with its file, its line and its arrow.
/// A scene compiled a moment ago to look at it (`script_for`) is not compiled again.
pub fn read(path: &str) -> Result<Scene, String> {
    let ready = READY.lock().unwrap().take();
    match ready {
        Some((p, e)) if p == path => Ok(e),
        _ => compile(path),
    }
}

/// A big scene costs hundreds of MB to compile (pleamar-wm's session): at
/// start it was compiled three times —to see whether it had logic, to show
/// it, and to know which files to watch—, two of them at once.
static READY: std::sync::Mutex<Option<(String, Scene)>> = std::sync::Mutex::new(None);
/// The files the last compilation of each scene read: what to watch.
static FILES: std::sync::Mutex<Option<(String, Vec<std::path::PathBuf>)>> = std::sync::Mutex::new(None);
/// The logic files of the plugins of the last compilation of each scene: what the
/// logic's watcher watches besides the scene's own `.luau`. Kept here so that it does
/// not compile the whole scene again to find them out (a big shell's start compiled it
/// twice, the second time while the first frame was being made).
static PLUGIN_LOGIC: std::sync::Mutex<Option<(String, Vec<String>)>> = std::sync::Mutex::new(None);

/// The colours of the scene on screen with `live values`, and its files as they say now: what a
/// change is compared with before compiling it (`language::live_changes`).
static LIVE: std::sync::Mutex<Option<(String, std::sync::Arc<LiveValues>)>> = std::sync::Mutex::new(None);

fn note_live(path: &str, e: &Scene) {
    LIVE_VALUES_ON.store(e.live.is_some(), std::sync::atomic::Ordering::Relaxed);
    *LIVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = e.live.clone().map(|l| (path.to_owned(), l));
}

/// Files of `path` changed: when only in the colours of a scene with `live values`, their
/// facts and the texts it knows them by now (None: it is compiled again, as always).
fn live_now(path: &str, changed: &[std::path::PathBuf]) -> Option<(Vec<(FactId, f32)>, bool)> {
    let mut held = LIVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (p, live) = held.as_mut()?;
    if p != path {
        return None;
    }
    let (set, texts, fonts) = crate::language::live_changes(live, changed)?;
    let live = std::sync::Arc::make_mut(live);
    for (k, t) in texts {
        live.files[k].1 = t;
    }
    Some((set, fonts))
}

fn note_plugins(path: &str, e: &Scene) {
    *PLUGIN_LOGIC.lock().unwrap() = Some((path.to_owned(), e.plugins.iter().map(|p| p.logic.to_string_lossy().into_owned()).collect()));
    *MOUNTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((path.to_owned(), crate::units::reload::Mounted::of(e)));
}

/// The units the scene on screen mounts, and the files its host read (track H): a change only in
/// a unit's files swaps that unit in the running scene (`units::reload`), not read again whole.
static MOUNTED: std::sync::Mutex<Option<(String, crate::units::reload::Mounted)>> = std::sync::Mutex::new(None);

fn mounted(path: &str) -> Option<crate::units::reload::Mounted> {
    MOUNTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().filter(|(p, m)| p == path && (!m.sources.is_empty() || !m.deferred.is_empty())).map(|(_, m)| m.clone())
}

/// A selected unit's drawing is now known. Its asset dependencies can be watched too.
pub(crate) fn unit_loaded(source: &crate::units::DeferredUnit, unit: &crate::units::UnitProto) {
    let mut held = MOUNTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some((_, scene)) = held.as_mut() else { return };
    if scene.deferred.iter().any(|s| s == source) {
        let loaded = crate::units::UnitSource {
            key: unit.key, path: source.path.clone(), component: source.component.clone(), shared: source.shared.clone(),
        };
        if !scene.sources.contains(&loaded) {
            scene.sources.push(loaded);
        }
    }
}

fn add_deferred_watches(path: &str, watched: &mut Vec<std::path::PathBuf>) {
    if let Some(m) = mounted(path) {
        for s in &m.sources {
            if !m.deferred.iter().any(|d| d.path == s.path && d.component == s.component) {
                continue;
            }
            if let Some(unit) = crate::units::cache::UnitCache::global().by_key(s.key) {
                for (file, _) in &unit.assets {
                    if !watched.contains(file) {
                        watched.push(file.clone());
                    }
                }
            }
        }
    }
}

fn refresh_units(units: Vec<crate::units::DeferredUnit>, to_render: &Sender<ToRender>, watched: &mut Vec<std::path::PathBuf>) {
    if units.is_empty() {
        return;
    }
    let mut held = MOUNTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, m)) = held.as_mut() {
        for fresh in &units {
            if let Some(old) = m.deferred.iter_mut().find(|s| s.path == fresh.path && s.component == fresh.component && s.shared == fresh.shared) {
                *old = fresh.clone();
            }
            for f in &fresh.files {
                if !watched.contains(f) {
                    watched.push(f.clone());
                }
            }
        }
    }
    drop(held);
    let _ = to_render.send(ToRender::RefreshUnits(units));
}

/// What `units_now` did with a change.
enum UnitsDid {
    /// Swapped (or nothing to swap), or a unit that does not compile left as it ran: the scene is not read.
    Done,
    /// The scene is read again whole.
    Whole,
}

/// Files of `path` changed: when only units' files, each unit changed swapped in the running scene
/// (the render says whether it could). New files the units read now are added to `watched`.
fn units_now(path: &str, changed: &[std::path::PathBuf], to_render: &Sender<ToRender>, watched: &mut Vec<std::path::PathBuf>, seen_at: std::time::Instant) -> UnitsDid {
    use crate::units::reload::Plan;
    let Some(m) = mounted(path) else { return UnitsDid::Whole };
    let t0 = std::time::Instant::now();
    match crate::units::reload::plan(&m, changed) {
        Plan::NotUnits => UnitsDid::Whole,
        Plan::Whole(why) => {
            println!("reload · {path}: only units changed, but {why}: the scene is read again whole");
            UnitsDid::Whole
        }
        Plan::Broken(e) => {
            println!("reload · {path}: a unit does not compile: the one running stays");
            eprintln!("reload · a unit does not compile: the one running stays:\n{e}");
            let _ = to_render.send(ToRender::ReloadError(Some(e)));
            UnitsDid::Done
        }
        Plan::Swap(list, refresh) if list.is_empty() => {
            if refresh.is_empty() {
                println!("reload · {path}: its units' files changed, not what they are: nothing to do");
            } else {
                println!("reload · {path}: refreshed {} deferred unit interface(s)", refresh.len());
                refresh_units(refresh, to_render, watched);
            }
            // Put back as it runs (after one that did not compile): its error goes.
            let _ = to_render.send(ToRender::ReloadError(None));
            UnitsDid::Done
        }
        Plan::Swap(list, refresh) => {
            let loaded_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let (tx, rx) = std::sync::mpsc::channel();
            *RELOAD_SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(seen_at);
            crate::scene::SCENES_SENT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if to_render.send(ToRender::Units(list.clone(), tx)).is_err() {
                return UnitsDid::Done;
            }
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(said)) => {
                    refresh_units(refresh, to_render, watched);
                    println!("reload · {path}: only units changed: {said} (loaded in {loaded_ms:.1} ms), the scene not read again");
                    let _ = to_render.send(ToRender::ReloadError(None));
                    // What the scene runs with now, and what those units read now.
                    let mut held = MOUNTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some((_, m)) = held.as_mut() {
                        for w in &list {
                            for s in m.sources.iter_mut().filter(|s| s.key == w.old.key) {
                                s.key = w.new.key;
                            }
                        }
                    }
                    drop(held);
                    for w in &list {
                        let mut more: Vec<std::path::PathBuf> = crate::language::unit_files::unit_files(&w.path).map(|v| v.into_iter().map(|(p, _)| p).filter(|p| crate::language::include_units::real_of(p).is_none()).collect()).unwrap_or_default();
                        more.extend(crate::language::include_units::real_of(&w.path));
                        more.extend(w.new.assets.iter().map(|(p, _)| p.clone()));
                        more.extend(w.new.iface.imports.iter().cloned());
                        for f in more {
                            if !f.to_string_lossy().starts_with("pleamar:") && !watched.contains(&f) {
                                watched.push(f);
                            }
                        }
                    }
                    UnitsDid::Done
                }
                Ok(Err(why)) => {
                    println!("reload · {path}: a unit cannot be swapped in place ({why}): the scene is read again whole");
                    UnitsDid::Whole
                }
                Err(_) => {
                    println!("reload · {path}: the render did not answer the units' swap: the scene is read again whole");
                    UnitsDid::Whole
                }
            }
        }
    }
}

/// The files the last compilation of `path` read (empty if it was another scene).
pub fn files_read(path: &str) -> Vec<std::path::PathBuf> {
    FILES.lock().unwrap().as_ref().filter(|(p, _)| p == path).map(|(_, f)| f.clone()).unwrap_or_default()
}

/// The name a reading says it does not know (`there is nothing called 'row.hover'`), if the
/// mistake is one of a name: what a reading again with more rows, branches or pages could find
/// only if some of them declares it.
fn missing_name(m: &str) -> Option<&str> {
    m.split(" called '").nth(1).and_then(|x| x.split('\'').next()).filter(|n| !n.is_empty())
}

/// Whether every mistake a reading says is a colour that is none (`expected a colour here`), and
/// the compiler named each: said by the count that ends the message (`one error`, `3 errors`).
fn only_unseen_colours(m: &str) -> bool {
    let told = m.matches("expected a colour here").count();
    let said = match m.lines().last() {
        Some("one error") => 1,
        Some(last) => last.strip_suffix(" errors").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0),
        None => 0,
    };
    told > 0 && told == said && !crate::language::unseen_colours().is_empty()
}

/// A reading of the scene at `path` whose big lists make the rows they have reached
/// (`language::rows`): the scene says which, and where to read it again with more.
/// If it does not read so —something names a row not made yet— it is read with all of them,
/// from then on.
fn read_file(path: &str) -> Result<(Scene, Vec<std::path::PathBuf>), String> {
    crate::language::forget_unseen_colours();
    let (mut r, mut cut) = crate::language::rows::reading(path, || crate::language::read_file(path));
    // A name that no file of the scene declares cannot be in a row, a branch or a page left out of
    // this reading: reading it again with more of them would only say the same, later (with all the
    // rows and branches of a big scene, until it ran out of memory). It is said now.
    if let Err(m) = &r
        && let Some(name) = missing_name(m)
        && !crate::language::declares_anywhere(path, name)
    {
        return Err(m.clone());
    }
    // The same for a colour: every mistake is a name where a colour goes that nothing of the scene
    // gives a meaning (`color: mention_ink`). Reading it again with every branch and then every row
    // only said the same, three times as slow and with the rows of every list in memory.
    if let Err(m) = &r
        && only_unseen_colours(m)
        && !crate::language::unseen_colours().iter().any(|n| crate::language::could_be_declared(path, n))
    {
        return Err(m.clone());
    }
    // A page left out (`include … while`) that something outside names past its boundary: read with
    // every page made, and so from now on (section 4 of `docs/design-deferred-include.md`).
    if r.is_err() && crate::language::rows::left_pages_out() {
        crate::language::rows::every_page(path);
        let again = crate::language::rows::reading(path, || crate::language::read_file(path));
        if again.0.is_ok() {
            println!("pages  · {path} does not read with its closed pages left out: they are all made");
            (r, cut) = again;
        } else {
            crate::language::rows::unwant(path, "page:*", 0, 0);
        }
    }
    // A row's branch left out (`rows::branch_left_out`) that something outside it names: read with
    // every branch made, and so from now on (`docs/design-deferred-include.md` §13).
    // Only some of them, first: those written where the mistake names something (`of_d_appr.height`,
    // a named layout of a card read by the row beside it) are made in every row, and the rest stay out.
    let mut kept_sites = Vec::new();
    while kept_sites.len() < 16
        && let Err(m) = &r
        && crate::language::rows::left_branches_out()
    {
        let named = missing_name(m).unwrap_or("");
        let sites = if named.is_empty() { Vec::new() } else { crate::language::rows::branch_sites_naming(named) };
        if sites.is_empty() {
            break;
        }
        for s in &sites {
            crate::language::rows::keep_branch_site(path, s);
        }
        kept_sites.extend(sites);
        (r, cut) = crate::language::rows::reading(path, || crate::language::read_file(path));
    }
    if !kept_sites.is_empty() && r.is_ok() {
        println!("rows   · {path}: the branches written at {} are named from outside them: made in every row", kept_sites.join(", "));
    }
    if r.is_err() && crate::language::rows::left_branches_out() {
        let why = r.as_ref().err().map(|m| m.lines().take(3).collect::<Vec<_>>().join(" / ")).unwrap_or_default();
        crate::language::rows::every_branch(path);
        let again = crate::language::rows::reading(path, || crate::language::read_file(path));
        if again.0.is_ok() {
            println!("rows   · {path} does not read with its rows' branches left out: they are all made ({why})");
            (r, cut) = again;
        } else {
            crate::language::rows::unwant(path, "branch:*", 0, 0);
        }
    }
    match r {
        Ok((mut e, files)) => {
            // Read again later with more rows or fewer, or with a page or a row's branch in or out.
            if cut || !e.rows.cut.is_empty() || e.pages.iter().any(|p| p.leavable) || !e.rows.branches.is_empty() {
                e.rows.path = path.to_owned();
            }
            Ok((e, files))
        }
        Err(m) if cut => {
            let why = m.lines().take(3).collect::<Vec<_>>().join(" / ");
            let r = crate::language::read_file(path);
            if r.is_ok() {
                crate::language::rows::all(path);
                println!("rows   · {path} does not read with only the first rows of its lists: all of them are made ({why})");
            }
            r
        }
        Err(m) => Err(m),
    }
}

/// A reading of the scene at `path` that notes what it took from the disk (`language::inputs`)
/// and says where it comes from (`Scene::origin`): the render, when it lets the scene go, hands
/// it to `keep`. The files it returns are the ones to watch: the scene's and what they attach.
fn read_noted(path: &str) -> Result<(Scene, Vec<std::path::PathBuf>), String> {
    // Kept on disk, its files saying the same: read back, not compiled (`scene_cache`).
    if let Some((e, files)) = crate::scene_cache::load(path) {
        note_live(path, &e);
        return Ok((e, files));
    }
    let rows_before = crate::language::rows::asked(path);
    let (r, noted) = crate::language::inputs::noting(|| read_file(path));
    let (mut e, mut files) = r?;
    files.extend(e.attachments.iter().cloned());
    // What the render works out of it, worked out here and kept on the disk with it: read back,
    // it is not worked out again (half a second of a page opening on ola's scene).
    let prepared = crate::scene_cache::on().then(|| crate::render::work_out_prepared(&e));
    crate::scene_cache::store(path, &rows_before, &e, prepared.as_ref(), &noted, &files);
    // Asked after reading: a scene that only reads with all its rows asked for them while it was read.
    let rows = crate::language::rows::asked(path);
    e.origin = Some(Box::new(crate::language::inputs::Origin { path: path.to_owned(), rows, noted, files: files.clone(), prepared }));
    note_live(path, &e);
    Ok((e, files))
}

/// What the render would work out of a scene when it arrives, worked out where it was read
/// (`render::prepare_readers`) and kept with it; a scene given back has it already, and it is
/// only put in place again.
pub fn prepare(e: &mut Scene) {
    crate::lazy::cut::cut_scene(e);
    put_in_place(e);
    carry_if_kept(e);
}

fn put_in_place(e: &mut Scene) {
    match e.origin.as_ref().and_then(|o| o.prepared.as_ref()) {
        Some(p) => crate::render::put_prepared(p, e),
        None => {
            let p = crate::render::prepare_readers(e);
            if let Some(o) = e.origin.as_mut() {
                o.prepared = Some(p);
            }
        }
    }
}

/// What a scene arrives with is only for when it is given back (`kept`): a scene too big to be
/// kept does not carry it (on ola's scene, tens of MB for as long as it is shown).
fn carry_if_kept(e: &mut Scene) {
    if !could_be_kept(e)
        && let Some(o) = e.origin.as_mut()
    {
        o.prepared = None;
    }
}

/// The scenes thread: where every scene the window shows is read (compiled or read back from the
/// disk), worked out (`prepare`), and let go, and where the heap is collected after each (step 0
/// of `docs/design-scene-parts.md`). A block freed by a thread that does not own its page is
/// only put on the page's list of blocks freed from elsewhere: the page stays the owner's, and
/// in the system's memory, until the owner allocates there again or collects. A scene read on
/// the watcher's thread and let go on another one stayed resident until the next reading, and
/// `mi_collect` on the thread that let it go collects only its own heap. Here what is let go was
/// allocated here, and is given back at once. `PLEAMAR_SCENES_THREAD=off`: as before (each
/// reading on its caller's thread, the old scene let go on a thread of its own).
type SceneJob = Box<dyn FnOnce() + Send>;

thread_local! {
    static ON_SCENES_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn scenes_thread() -> Option<&'static std::sync::Mutex<Sender<SceneJob>>> {
    static T: std::sync::OnceLock<Option<std::sync::Mutex<Sender<SceneJob>>>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        if std::env::var("PLEAMAR_SCENES_THREAD").is_ok_and(|v| v.trim() == "off" || v.trim() == "0") {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel::<SceneJob>();
        std::thread::Builder::new()
            .name("scenes".into())
            .spawn(move || {
                ON_SCENES_THREAD.with(|o| o.set(true));
                for job in rx {
                    job();
                    // What the job let go of (a reading's temporaries, a scene) goes back to the
                    // system now: this thread's pages, and the arenas' free ones.
                    crate::alloc_report::collect();
                    collect_elsewhere();
                }
            })
            .ok()
            .map(|_| std::sync::Mutex::new(tx))
    })
    .as_ref()
}

/// `f` run on the scenes thread, waited for (a panic in it goes on here). Here if this is the
/// scenes thread already, if it is off, or if a reading on this thread is asked for other rows
/// (`rows::as_if`, a reading ahead) or stamping is forced (a test): that is said on this thread only.
pub fn on_scenes_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    let here = ON_SCENES_THREAD.with(std::cell::Cell::get) || crate::language::rows::as_if_here() || crate::language::stamp_forced_here();
    let Some(t) = scenes_thread().filter(|_| !here) else { return f() };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let job: SceneJob = Box::new(move || {
        let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)));
    });
    let sent = t.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(job);
    if let Err(std::sync::mpsc::SendError(job)) = sent {
        job();
    }
    match rx.recv() {
        Ok(Ok(r)) => r,
        Ok(Err(p)) => std::panic::resume_unwind(p),
        Err(_) => panic!("the scenes thread ended"),
    }
}

/// `f` run on the scenes thread when it is free, not waited for (a scene let go: `keep`).
/// Off, on a thread of its own, as before.
fn later_on_scenes_thread(f: impl FnOnce() + Send + 'static) {
    let job: SceneJob = Box::new(f);
    let job = match scenes_thread() {
        Some(t) => match t.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(job) {
            Ok(()) => return,
            Err(std::sync::mpsc::SendError(job)) => job,
        },
        None => job,
    };
    let _ = std::thread::Builder::new().name("old scene".into()).spawn(job);
}

/// The heaps of the scenes alive (`alloc_report::Arena`), by the place of what each scene says of
/// its reading (`Scene::origin`, which stays where it is: the lists move when rows are made at run
/// time), and what their pages took when last looked at, in bytes.
static SCENE_HEAPS: std::sync::Mutex<Vec<(usize, crate::alloc_report::Arena, usize)>> = std::sync::Mutex::new(Vec::new());

fn heap_key(e: &Scene) -> Option<usize> {
    e.origin.as_deref().map(|o| std::ptr::from_ref(o) as usize)
}

/// A reading of the scene at `path` on the scenes thread, in a heap of its own (kept with the
/// scene until it is let go, `drop_scene`), its lists made exact and what it left free given back.
fn read_on_scenes_thread(path: &str) -> Result<(Scene, Vec<std::path::PathBuf>), String> {
    let at = path.to_owned();
    crate::alloc_report::reading();
    on_scenes_thread(move || {
        let heap = if ON_SCENES_THREAD.with(std::cell::Cell::get) { crate::alloc_report::Arena::new() } else { None };
        let read = || {
            read_noted(&at).map(|(mut e, files)| {
                e.shrink();
                (e, files)
            })
        };
        let r = match &heap {
            Some(h) => h.within(read),
            None => read(),
        };
        if let Some(h) = heap {
            match r.as_ref().ok().and_then(|(e, _)| heap_key(e)) {
                Some(k) => {
                    let mut heaps = SCENE_HEAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    // One at the same place is of a scene gone without `drop_scene` (a film server's).
                    if let Some(at) = heaps.iter().position(|(h, ..)| *h == k) {
                        heaps.swap_remove(at).1.delete();
                    }
                    let bytes = h.bytes().unwrap_or(0);
                    heaps.push((k, h, bytes));
                }
                None => h.delete(),
            }
        }
        crate::alloc_report::collect();
        r
    })
}

/// The units the scene of `path` on screen has loaded so far (`deferred::preload`).
fn shown_units(path: &str) -> Vec<crate::units::UnitSource> {
    mounted(path).map(|m| m.sources).unwrap_or_default()
}

/// `prepare` on the scenes thread, in the scene's heap. Its prototypes cut as the first scene's
/// are: a scene read again (a save, its rows grown) stamped every row's parts whole.
fn prepare_on_scenes_thread(e: Scene, shown: Vec<crate::units::UnitSource>) -> Scene {
    on_scenes_thread(move || {
        let mut e = e;
        let key = heap_key(&e);
        let mut heaps = SCENE_HEAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let work = |e: &mut Scene| {
            crate::lazy::cut::cut_scene(e);
            put_in_place(e);
        };
        match heaps.iter_mut().find(|(k, ..)| Some(*k) == key) {
            Some((_, h, bytes)) => {
                h.within(|| work(&mut e));
                *bytes = h.bytes().unwrap_or(0);
            }
            None => work(&mut e),
        }
        drop(heaps);
        carry_if_kept(&mut e);
        crate::render::ready_up(&mut e, &shown);
        e
    })
}

/// A scene let go, and its heap after it (on the scenes thread).
fn drop_scene(e: Scene) {
    let key = heap_key(&e);
    drop(e);
    let heap = key.and_then(|k| {
        let mut heaps = SCENE_HEAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = heaps.iter().position(|(h, ..)| *h == k)?;
        Some(heaps.swap_remove(at).1)
    });
    if let Some(h) = heap {
        if ON_SCENES_THREAD.with(std::cell::Cell::get) {
            h.delete();
        } else {
            later_on_scenes_thread(move || h.delete());
        }
    }
}

/// A scene the render has let go, to `keep` on the scenes thread (where it was read): called by
/// the render, which does not wait for it.
pub fn let_go(scene: Scene) {
    later_on_scenes_thread(move || keep(scene));
}

/// `let_go`, of one that was on screen: first back to how it was read, without the branches
/// stamped while it showed (`lazy::back_to_base`), there too: a chat's thousands took the render
/// tens of milliseconds in the very frame that put the next scene in place.
pub fn let_go_shown(mut scene: Scene) {
    later_on_scenes_thread(move || {
        crate::lazy::back_to_base(&mut scene);
        keep(scene);
    });
}

/// Threads that own pages a scene let go of may hold some of its blocks (the render's own
/// parts of a scene, the logic's copies): they collect their heap at their next turn.
static COLLECT_WANTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn collect_elsewhere() {
    COLLECT_WANTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// For a long-lived thread (the render's) at a quiet moment of its round: collects its heap if
/// a scene was let go since it last did (`seen` is its own count).
pub fn collect_if_let_go(seen: &mut u32) {
    let now = COLLECT_WANTED.load(std::sync::atomic::Ordering::Relaxed);
    if now != *seen {
        *seen = now;
        crate::alloc_report::collect();
    }
}

/// The scenes the render let go, newest first (`keep`): a theme swapped and swapped back, a
/// file saved and put back as it was, is given back (`kept`) instead of compiled again —seconds
/// for a big scene—. The render lets go of a scene exactly as it arrived (it never changes it).
/// Each with when it was let go: one not asked for in `PLEAMAR_SCENES_KEPT_FOR` is let go too.
static KEPT: std::sync::Mutex<Vec<(Scene, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// The scenes kept, taken (`PLEAMAR_MEMORY=owners`, to measure what they hold).
pub fn let_go_kept() -> Vec<(Scene, std::time::Instant)> {
    KEPT.lock().map(|mut k| std::mem::take(&mut *k)).unwrap_or_default()
}

/// How many scenes are kept besides the one shown: `PLEAMAR_SCENES_KEPT` (2; 0 keeps none).
/// Each is as big as the scene in memory.
fn scenes_kept() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("PLEAMAR_SCENES_KEPT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}

/// How big the kept scenes may be together, in instructions: `PLEAMAR_SCENES_KEPT_INSTRS`
/// (1 000 000). The newest are kept while they fit, the rest let go. ola's factory window (some
/// 340 000 instructions) keeps its two, as before; a design that agents have made three times as
/// big (1.1 million, about 500 MB each) keeps none: its agents edit it every few minutes, each
/// edit left another scene kept that was never given back, and the window grew by a gigabyte.
/// (A swap of theme no longer reads the scene again: its colours are live values.)
fn kept_instrs() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("PLEAMAR_SCENES_KEPT_INSTRS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1_000_000))
}

/// How big the kept scenes may be together, in MB of memory: `PLEAMAR_SCENES_KEPT_MB` (300).
/// What each takes is measured (`scene_bytes`). 300 keeps ola's factory
/// window's two (some 340 000 instructions, ~140 MB each), and no scene bigger than ~700 000
/// instructions: one of those kept was as much again as the window at rest, for ten minutes after
/// every save, to save a compile only when the file was put back as it was. Both budgets hold.
fn kept_bytes() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("PLEAMAR_SCENES_KEPT_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(300).saturating_mul(1 << 20))
}

/// Whether `keep` would keep this scene by itself (with none other kept).
fn could_be_kept(e: &Scene) -> bool {
    scenes_kept() > 0 && e.instrs.len() <= kept_instrs() && scene_bytes(e) <= kept_bytes()
}

/// What a scene takes in memory: what the pages of its own heap took when it was handed over
/// (`read_on_scenes_thread`, `prepare_on_scenes_thread`) or kept (`pack`). One with no heap of its own (a program
/// without mimalloc) is reckoned, 420 bytes an instruction, as ola's scene measured; others hold
/// twice that for each (texts, zones and rules weigh more than what is drawn).
pub fn scene_bytes(e: &Scene) -> usize {
    let heaps = SCENE_HEAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let measured = heap_key(e).and_then(|key| heaps.iter().find(|(k, ..)| *k == key)).map_or(0, |(.., bytes)| *bytes);
    if measured > 0 { measured } else { e.instrs.len().saturating_mul(420) }
}

/// How long a kept scene waits to be given back before it is let go: `PLEAMAR_SCENES_KEPT_FOR`,
/// in seconds (600). ola's scene is some 250 MB: a theme swapped once and never back held it
/// for as long as the window lived.
fn kept_for() -> Duration {
    static S: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *S.get_or_init(|| Duration::from_secs_f64(std::env::var("PLEAMAR_SCENES_KEPT_FOR").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|s| *s >= 0.0).unwrap_or(600.0)))
}

/// How long this kept scene waits: `kept_for`, and a minute at most when the disk gives it back as
/// good as at once (it only takes memory then) or when the system's memory is short.
fn waits_for(e: &Scene, short: bool) -> Duration {
    const SOON: Duration = Duration::from_secs(60);
    // Under what a person sees as waiting, with the render going on meanwhile.
    const AT_ONCE: Duration = Duration::from_millis(50);
    let back = || e.origin.as_ref().and_then(|o| crate::scene_cache::would_take(o)).is_some_and(|d| d <= AT_ONCE);
    if kept_for() > SOON && (short || back()) { SOON } else { kept_for() }
}

/// Less than a tenth of the system's memory is left to give (where it says it: Linux).
fn memory_short() -> bool {
    crate::report::meminfo().is_some_and(|(total, available, _)| available < total * 0.1)
}

/// The thread that lets go of the kept scenes past what they wait (`waits_for`): it sleeps until
/// one is due, looking every half minute whether memory got short, and parks while none is kept.
fn expire_kept() -> &'static std::thread::Thread {
    static T: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("kept scenes".into()).spawn(|| loop {
            let (gone, next) = {
                let mut k = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let now = std::time::Instant::now();
                let short = !k.is_empty() && memory_short();
                let (mut stay, mut gone, mut next) = (Vec::new(), Vec::new(), None::<Duration>);
                for (e, at) in std::mem::take(&mut *k) {
                    match waits_for(&e, short).checked_sub(now.saturating_duration_since(at)).filter(|left| !left.is_zero()) {
                        Some(left) => {
                            next = Some(next.unwrap_or(Duration::from_secs(30)).min(left));
                            stay.push((e, at));
                        }
                        None => gone.push((e, at)),
                    }
                }
                *k = stay;
                (gone, next)
            };
            if !gone.is_empty() {
                let waited = gone.iter().map(|(_, at)| at.elapsed().as_secs_f64()).fold(0.0, f64::max);
                println!("reload · {} kept scene(s) let go: not asked for in {waited:.0} s", gone.len());
            }
            if !gone.is_empty() {
                // Let go where they were read (`on_scenes_thread`).
                later_on_scenes_thread(move || gone.into_iter().for_each(|(e, _)| drop_scene(e)));
            }
            match next {
                Some(left) => std::thread::park_timeout(left),
                None => std::thread::park(),
            }
        });
        match spawned {
            Ok(h) => h.thread().clone(),
            Err(_) => std::thread::current(),
        }
    })
}

/// A scene about to be kept, its lists made exact again in its own heap —rows made at run time had
/// them grow, up to twice what they hold, outside it— and weighed as it is now.
fn pack(e: &mut Scene) {
    let key = heap_key(e);
    let mut heaps = SCENE_HEAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match heaps.iter_mut().find(|(k, ..)| Some(*k) == key) {
        Some((_, h, bytes)) if ON_SCENES_THREAD.with(std::cell::Cell::get) => {
            h.within(|| e.shrink());
            *bytes = h.bytes().unwrap_or(0);
        }
        _ => e.shrink(),
    }
}

/// A scene the render has let go: kept, if it was read from a file, with the newest; the
/// oldest past `PLEAMAR_SCENES_KEPT` is let go. Called where the render lets go of it, off its thread.
pub fn keep(mut scene: Scene) {
    // The disk entry is the host as read. Runtime name maps and assets are not reusable
    // as that host, because a later selection must validate the unit's source again.
    if scene.lazy.deferred_touched {
        drop_scene(scene);
        return;
    }
    let n = scenes_kept();
    // One read with fewer rows than are asked for now (more rows were made since) will never
    // be given back: it would only take the place of one that may.
    if n == 0 || scene.origin.as_ref().is_none_or(|o| o.rows != crate::language::rows::asked(&o.path)) {
        drop_scene(scene);
        crate::alloc_report::collect();
        return;
    }
    pack(&mut scene);
    if crate::gpu::timing_enabled() {
        let back = scene.origin.as_ref().and_then(|o| crate::scene_cache::would_take(o));
        let disk = back.map_or("the disk does not have it, or not timed yet".into(), |d| format!("the disk would give it back in {:.0} ms", d.as_secs_f32() * 1000.0));
        println!("timing · a scene to keep: {:.1} MB; {disk}", scene_bytes(&scene) as f32 / (1 << 20) as f32);
    }
    let gone = {
        let mut k = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        k.insert(0, (scene, std::time::Instant::now()));
        let mut past = k.len().min(n);
        let (budget, mut sum, bytes, mut sum_bytes) = (kept_instrs(), 0usize, kept_bytes(), 0usize);
        for (i, (e, _)) in k.iter().enumerate().take(past) {
            sum += e.instrs.len();
            sum_bytes += scene_bytes(e);
            if sum > budget || sum_bytes > bytes {
                past = i;
                break;
            }
        }
        k.split_off(past)
    };
    if !gone.is_empty() {
        for (e, _) in gone {
            drop_scene(e);
        }
        crate::alloc_report::collect();
    }
    expire_kept().unpark();
}

/// A kept scene of `path` whose files say now what they said when it was read, with the rows
/// asked for now: taken out (the render will hand it back when it lets it go again), with
/// what its reading left said outside it said again, and the files to watch for it.
fn kept(path: &str) -> Option<(Scene, Vec<std::path::PathBuf>)> {
    let rows = crate::language::rows::asked(path);
    let mut k = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = k.iter().position(|(e, _)| e.origin.as_ref().is_some_and(|o| o.path == path && o.rows == rows && o.noted.same_now()))?;
    let (mut e, _) = k.remove(at);
    drop(k);
    // Read again with more rows once, it is not that now: it is a scene saved.
    e.rows.grown = false;
    note_live(path, &e);
    let o = e.origin.as_ref()?;
    o.noted.say_again();
    let files = o.files.clone();
    Some((e, files))
}

/// Held while the scene is read again and sent (a save, more rows): what is sent last is
/// what was read last.
static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// A reading with more rows is on its way.
static GROWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the render remembers between rounds to let go of what a scene made and no longer needs
/// (`let_go_and_grow`): since when each list has stayed well under its rows.
#[derive(Default)]
pub struct LetGo {
    /// By what a list's rows are asked for (`RowsMade::asked`): since when it could make fewer.
    low: std::collections::HashMap<String, std::time::Instant>,
    /// By page (`Page::def`), made: since when it is there, and since when its condition has not held.
    page_made: std::collections::HashMap<u32, (std::time::Instant, Option<std::time::Instant>)>,
    /// When the last page was asked for, and the scene it was asked from: how long until it came.
    pub asked_at: Option<(std::time::Instant, u32)>,
    /// By key, a row's branch made: since when it is there, and since when its condition has not held.
    branch_made: std::collections::HashMap<String, (std::time::Instant, Option<std::time::Instant>)>,
    /// When the last row's branch was asked for (its condition held), and which: how long until it came.
    pub branch_asked_at: Option<(std::time::Instant, String)>,
}

/// After the render takes in what arrived: if a list nears the end of the rows its `for`s made
/// (`Scene::rows`; a list inside a record, if it went past them), the scene is read again with
/// more on a thread of its own and sent as a saved one is. What has a name carries on
/// (`render`'s `ToRender::Scene`); rows made are kept. Nothing waits for it meanwhile.
/// `count_of` says how many records each list has now (its `count`, or what is held of it).
#[cfg(test)]
pub fn grow_rows(scene: &Scene, count_of: &dyn Fn(&RowsMade) -> usize, to_render: &Sender<ToRender>, to_logic: &Sender<Event>) {
    let _ = let_go_and_grow(scene, count_of, &|_| false, &|_| false, false, &mut LetGo::default(), to_render, to_logic);
}

/// `grow_rows`, and the other way: a list that has stayed well under its rows (`rows::shrunk`) for
/// `rows::rows_wait` seconds —while `quiet`: nothing pressed, dragged or scrolled— is read again
/// with fewer, by the same road. And the pages (`include … while`): one left out whose condition
/// holds (`holds`) is asked for at once, and one made whose condition has not held for its `keep`
/// (and that is there for a second at least) is let go. Says when to look again.
pub fn let_go_and_grow(
    scene: &Scene,
    count_of: &dyn Fn(&RowsMade) -> usize,
    holds: &dyn Fn(&crate::scene::Page) -> bool,
    true_now: &dyn Fn(&Expr) -> bool,
    quiet: bool,
    st: &mut LetGo,
    to_render: &Sender<ToRender>,
    to_logic: &Sender<Event>,
) -> Option<std::time::Instant> {
    use crate::language::rows;
    if scene.rows.path.is_empty() {
        return None;
    }
    let path = &scene.rows.path;
    let now = crate::clock::now();
    note_round(scene, quiet);
    let mut wake: Option<std::time::Instant> = None;
    let mut more: Vec<(String, usize)> = Vec::new();
    // By what each list's rows are asked for: the rows made, the longest count, its `max`.
    let mut lists: Vec<(&str, usize, usize, usize)> = Vec::new();
    for r in &scene.rows.cut {
        let count = count_of(r);
        // A model's own list asks for more when it nears the end of its rows (seven eighths), so
        // they are made before it needs them. A list inside a record (`said.3.opts`) is asked for
        // in every record (`said.*.opts`): growing every record's ahead would cost too much for
        // what is mostly empty, so only one that goes past them asks.
        let own = r.asked == r.model;
        if if own { rows::near_its_end(r.made, count) } else { count > r.made } {
            let n = if own { rows::grown(r.made, count, r.capacity) } else { rows::grown_inner(r.made, count, r.capacity) };
            // Asked for already (its reading is on its way, or failed): not again.
            if rows::wanted(path, &r.asked) < n {
                match more.iter_mut().find(|(m, _)| *m == r.asked) {
                    Some((_, k)) => *k = (*k).max(n),
                    None => more.push((r.asked.clone(), n)),
                }
            }
        }
        // A record past its model's count is not shown: what its list said last does not count.
        let shown = own
            || r.model.split_once('.').and_then(|(m, rest)| Some((m, rest.split('.').next()?.parse::<usize>().ok()?))).is_none_or(|(m, k)| {
                scene.rows.lists.get(m).and_then(|&i| scene.rows.cut.get(i)).is_none_or(|parent| k < count_of(parent))
            });
        let count = if shown { count } else { 0 };
        match lists.iter_mut().find(|l| l.0 == r.asked) {
            Some(l) => l.2 = l.2.max(count),
            None => lists.push((&r.asked, r.made, count, r.capacity)),
        }
    }
    // Rows let go: a list well under them for a while.
    let mut fewer: Vec<(String, usize, usize)> = Vec::new();
    if rows::let_go_rows() && more.is_empty() {
        let wait = Duration::from_secs_f32(rows::rows_wait());
        st.low.retain(|k, _| lists.iter().any(|l| l.0 == k.as_str()));
        for &(asked, made, count, capacity) in &lists {
            let own = !asked.contains('*');
            let to = if own { rows::shrunk(made, count, capacity) } else { rows::shrunk_inner(made, count) };
            let Some(to) = to else {
                st.low.remove(asked);
                continue;
            };
            let floor = if own { rows::FIRST } else { rows::INNER_FIRST };
            // Asked for already (on its way): not again.
            if rows::wanted(path, asked).max(floor) <= to {
                continue;
            }
            let due = *st.low.entry(asked.to_owned()).or_insert(now) + wait;
            if now >= due && quiet {
                fewer.push((asked.to_owned(), to, floor));
            } else {
                let at = if now >= due { now + Duration::from_secs(1) } else { due };
                wake = Some(wake.map_or(at, |w| w.min(at)));
            }
        }
    }
    // Pages: by `def` (a page in a copy per monitor is one for every copy), whether it holds in any.
    let mut page_in: Vec<u32> = Vec::new();
    let mut page_out: Vec<u32> = Vec::new();
    if scene.pages.iter().any(|p| p.leavable) {
        let mut by_def: Vec<(u32, bool, bool, Option<f32>)> = Vec::new();
        for p in scene.pages.iter().filter(|p| p.leavable) {
            let h = holds(p);
            match by_def.iter_mut().find(|d| d.0 == p.def) {
                Some(d) => d.1 |= h,
                None => by_def.push((p.def, h, p.out, p.keep)),
            }
        }
        st.page_made.retain(|def, _| by_def.iter().any(|d| d.0 == *def && !d.2));
        for &(def, h, out, keep) in &by_def {
            if out {
                // Asked for already (its reading is on its way): not again.
                if h && !rows::page_wanted(path, def as usize) {
                    page_in.push(def);
                }
                continue;
            }
            let made = st.page_made.entry(def).or_insert((now, None));
            if h {
                made.1 = None;
                continue;
            }
            let Some(keep) = keep else { continue };
            let since = *made.1.get_or_insert(now);
            let due = (since + Duration::from_secs_f32(keep)).max(made.0 + Duration::from_secs(1));
            if now >= due && quiet {
                if rows::page_wanted(path, def as usize) {
                    page_out.push(def);
                }
            } else {
                let at = if now >= due { now + Duration::from_secs(1) } else { due };
                wake = Some(wake.map_or(at, |w| w.min(at)));
            }
        }
    }
    // A row's branch (`docs/design-deferred-include.md` §13): one left out whose condition holds is asked
    // for at once —all those of this round in one reading—, one made whose condition has not held for
    // `rows::branch_keep` (and that is there for a second at least) is let go.
    let mut branch_in: Vec<&str> = Vec::new();
    let mut branch_out: Vec<&str> = Vec::new();
    if !scene.rows.branches.is_empty() {
        st.branch_made.retain(|k, _| scene.rows.branches.iter().any(|b| b.made && b.key == *k));
        let keep = Duration::from_secs_f32(rows::branch_keep());
        for b in &scene.rows.branches {
            let h = true_now(&b.when);
            if !b.made {
                // Asked for already (its reading is on its way): not again.
                if h && !rows::branch_wanted(path, &b.key) {
                    branch_in.push(&b.key);
                }
                continue;
            }
            let made = st.branch_made.entry(b.key.clone()).or_insert((now, None));
            if h {
                made.1 = None;
                continue;
            }
            let since = *made.1.get_or_insert(now);
            let due = (since + keep).max(made.0 + Duration::from_secs(1));
            if now >= due && quiet {
                if rows::branch_wanted(path, &b.key) {
                    branch_out.push(&b.key);
                }
            } else {
                let at = if now >= due { now + Duration::from_secs(1) } else { due };
                wake = Some(wake.map_or(at, |w| w.min(at)));
            }
        }
    }
    if more.is_empty() && fewer.is_empty() && page_in.is_empty() && page_out.is_empty() && branch_in.is_empty() && branch_out.is_empty() {
        return wake;
    }
    if GROWING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // One reading at a time: looked at again when it comes (or in a second).
        let at = now + Duration::from_secs(1);
        return Some(wake.map_or(at, |w| w.min(at)));
    }
    for (model, n) in &more {
        rows::want(path, model, *n);
    }
    for (model, n, floor) in &fewer {
        rows::unwant(path, model, *n, *floor);
        st.low.remove(model);
    }
    for def in &page_in {
        rows::want_page(path, *def as usize, true);
    }
    for def in &page_out {
        rows::want_page(path, *def as usize, false);
        st.page_made.remove(def);
    }
    if let Some(def) = page_in.first() {
        st.asked_at = Some((std::time::Instant::now(), *def));
    }
    if !branch_in.is_empty() || !branch_out.is_empty() {
        for k in &branch_in {
            rows::want_branch(path, k, true);
        }
        for k in &branch_out {
            rows::want_branch(path, k, false);
            st.branch_made.remove(*k);
        }
        // Asked for rows this scene no longer makes (rows let go, records gone): forgotten.
        rows::forget_branches_but(path, &|k| scene.rows.branches.iter().any(|b| b.key == k));
        if let Some(k) = branch_in.first() {
            st.branch_asked_at = Some((std::time::Instant::now(), (*k).to_owned()));
        }
    }
    let file = |def: &u32| scene.pages.iter().find(|p| p.def == *def).map_or(String::new(), |p| p.file.clone());
    let said: Vec<String> = more
        .iter()
        .map(|(m, n)| format!("{m} {n}"))
        .chain(fewer.iter().map(|(m, n, _)| format!("{m} back to {n}")))
        .chain(page_in.iter().map(|d| format!("page {} in", file(d))))
        .chain(page_out.iter().map(|d| format!("page {} out", file(d))))
        .chain((!branch_in.is_empty()).then(|| format!("{} row branch(es) in", branch_in.len())))
        .chain((!branch_out.is_empty()).then(|| format!("{} row branch(es) out", branch_out.len())))
        .collect();
    let what = match (more.is_empty() && fewer.is_empty(), page_in.is_empty() && page_out.is_empty()) {
        (true, true) if !branch_in.is_empty() => "a row's branch shown",
        (true, true) => "a row's branch let go",
        (true, _) if !page_in.is_empty() => "a page opened",
        (true, _) => "a page let go",
        (false, false) => "rows and pages",
        _ if fewer.is_empty() => "more rows made",
        _ if more.is_empty() => "rows let go",
        _ => "rows made and let go",
    };
    read_again(path.clone(), what, said, to_render.clone(), to_logic.clone());
    wake
}

/// What to read ahead (`read_ahead`): the scene's path, what it is asked for now, and its pages
/// left out (`Page::def`).
static AHEAD: std::sync::Mutex<Option<(String, std::collections::HashMap<String, usize>, Vec<usize>)>> = std::sync::Mutex::new(None);
/// When the person last held, dragged or scrolled something, or a reading last came (the system's
/// clock): reading ahead waits for a few seconds of neither.
static LAST_BUSY: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn busy_now() {
    *LAST_BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
}

/// `PLEAMAR_READ_AHEAD`: `off` reads no page ahead. `PLEAMAR_READ_AHEAD_SECS`: how long the render
/// rests before (5).
fn read_ahead_rest() -> Option<Duration> {
    if std::env::var("PLEAMAR_READ_AHEAD").is_ok_and(|v| ["off", "0", "no"].contains(&v.trim())) || crate::scene_cache::dir().is_none() {
        return None;
    }
    Some(Duration::from_secs_f32(std::env::var("PLEAMAR_READ_AHEAD_SECS").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| *s >= 0.0).unwrap_or(5.0)))
}

/// A round of the render: whether the person is doing something, and what to read ahead.
fn note_round(scene: &Scene, quiet: bool) {
    if read_ahead_rest().is_none() {
        return;
    }
    {
        let mut b = LAST_BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !quiet || b.is_none() {
            *b = Some(std::time::Instant::now());
        }
    }
    let mut out: Vec<usize> = scene.pages.iter().filter(|p| p.leavable && p.out).map(|p| p.def as usize).collect();
    out.dedup();
    // Only from the scene with every page closed: with one open, the next is most often opened
    // after it is closed (and each of its combinations would be another whole scene on disk).
    if scene.pages.iter().any(|p| p.leavable && !p.out) {
        out.clear();
    }
    let wanted = crate::language::rows::asked_now(&scene.rows.path);
    let mut a = AHEAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if a.as_ref().is_some_and(|(p, w, o)| *p == scene.rows.path && *o == out && *w == wanted) || (a.is_none() && out.is_empty()) {
        return;
    }
    *a = (!out.is_empty()).then(|| (scene.rows.path.clone(), wanted, out));
    drop(a);
    read_ahead();
}

/// Reading ahead: once the render has rested a few seconds (`read_ahead_rest`), each page left out
/// whose reading with it is not kept on disk yet is read so —the scene with it, compiled and kept
/// in the disk cache, then let go—, one at a time, on a thread at the lowest priority. Opening it
/// later reads it back from the disk (a fraction of compiling it). A reading the window asks for
/// meanwhile is not held up by it.
fn read_ahead() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("read ahead".into()).spawn(|| {
            #[cfg(target_os = "linux")]
            unsafe {
                // The lowest priority there is: only when nothing else wants the processor.
                libc::setpriority(libc::PRIO_PROCESS, 0, 19);
                let p = libc::sched_param { sched_priority: 0 };
                libc::sched_setscheduler(0, libc::SCHED_IDLE, &p);
            }
            let mut tried: std::collections::HashSet<String> = Default::default();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(rest) = read_ahead_rest() else { return };
                let rested = LAST_BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some_and(|t| t.elapsed() >= rest);
                if !rested || GROWING.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let Some((path, wanted, out)) = AHEAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() else { continue };
                let next = out.iter().map(|&def| (def, crate::language::rows::with_page(wanted.clone(), def))).find(|(_, w)| {
                    crate::language::rows::as_if(&path, w.clone(), || {
                        let asked = crate::language::rows::asked(&path);
                        !tried.contains(&asked) && !crate::scene_cache::kept_on_disk(&path)
                    })
                });
                let Some((def, w)) = next else { continue };
                let t0 = std::time::Instant::now();
                let done = crate::language::rows::as_if(&path, w, || {
                    tried.insert(crate::language::rows::asked(&path));
                    let rows_before = crate::language::rows::asked(&path);
                    let (r, noted) = crate::language::inputs::noting(|| read_file(&path));
                    r.map(|(e, mut files)| {
                        files.extend(e.attachments.iter().cloned());
                        let prepared = crate::render::work_out_prepared(&e);
                        crate::scene_cache::store(&path, &rows_before, &e, Some(&prepared), &noted, &files);
                    })
                });
                crate::alloc_report::collect();
                match done {
                    Ok(()) => println!("pages  · page {def} read ahead in {:.0} ms: opening it reads it from the disk", t0.elapsed().as_secs_f64() * 1000.0),
                    Err(_) => println!("pages  · page {def} could not be read ahead"),
                }
            }
        });
    });
}

/// The scene at `path` read again on a thread of its own, with the rows (and pages) asked for now,
/// and sent as a saved one is (`GROWING` is held until it is sent).
fn read_again(path: String, what: &'static str, said: Vec<String>, to_render: Sender<ToRender>, to_logic: Sender<Event>) {
    #[cfg(test)]
    let rows_off = crate::lazy::ROWS_OFF.with(std::cell::Cell::get);
    let spawned = std::thread::Builder::new().name("rows".into()).spawn(move || {
        #[cfg(test)]
        crate::lazy::ROWS_OFF.with(|o| o.set(rows_off));
        {
            let _turn = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let t0 = std::time::Instant::now();
            // `PLEAMAR_ROWS_SLOW_MS`: the reading takes that much longer, as a big scene's does
            // (seconds): for the films that check nothing on screen waits for it.
            if let Some(ms) = std::env::var("PLEAMAR_ROWS_SLOW_MS").ok().and_then(|v| v.trim().parse::<u64>().ok()) {
                std::thread::sleep(Duration::from_millis(ms));
            }
            match read_on_scenes_thread(&path) {
                Ok((mut e, _)) => {
                    e.rows.grown = true;
                    println!("rows   · {what} ({}): read again in {:.0} ms", said.join(", "), t0.elapsed().as_secs_f32() * 1000.0);
                    let told = new_scene(&e);
                    let e = prepare_on_scenes_thread(e, shown_units(&path));
                    // The scene first: what the logic writes of its new names reaches a render that has them.
                    let _ = to_render.send(ToRender::Scene(e));
                    let _ = to_logic.send(told);
                    busy_now();
                }
                Err(m) => eprintln!("rows   · the scene could not be read again ({what}: {}):\n{m}", said.join(", ")),
            }
        }
        GROWING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
    if spawned.is_err() {
        GROWING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

fn compile(path: &str) -> Result<Scene, String> {
    // What reading it left free goes back to the system (`alloc_report::collect`).
    let (e, files) = read_on_scenes_thread(path)?;
    let peak = crate::alloc_report::peak_take().map_or(String::new(), |b| format!(", {:.1} MB at most while reading", b as f64 / (1024.0 * 1024.0)));
    crate::alloc_report::say(&format!("the scene read ({} properties, {} instructions{peak})", e.props.len(), e.instrs.len()), &[]);
    *FILES.lock().unwrap() = Some((path.to_owned(), files));
    note_plugins(path, &e);
    Ok(e)
}

/// For `--film-server` (film_server.rs): a scene compiled, and what the render works out of it
/// when it arrives, worked out too, to hand to each film of it.
#[cfg(unix)]
pub fn server_compile(path: &str) -> Result<Scene, String> {
    let mut e = compile(path)?;
    prepare(&mut e);
    Ok(e)
}

/// Whether a scene compiled for `--film-server` says what its files (and what its reading looked
/// at) say now, with the rows asked for now: if not, it is compiled again.
#[cfg(unix)]
pub fn server_fresh(e: &Scene, path: &str) -> bool {
    e.origin.as_ref().is_some_and(|o| o.path == path && o.rows == crate::language::rows::asked(path) && o.noted.same_now())
}

/// A compiled scene handed to the next film (a copy of the process is made right after): what
/// `read` gives instead of compiling, with what its compile left said outside it, as `kept` does.
#[cfg(unix)]
pub fn server_hand(path: &str, e: Scene) {
    if let Some(o) = e.origin.as_ref() {
        o.noted.say_again();
        *FILES.lock().unwrap() = Some((path.to_owned(), o.files.clone()));
    }
    note_plugins(path, &e);
    *READY.lock().unwrap() = Some((path.to_owned(), e));
}

/// And taken back by the process that keeps it, once the copy is made.
#[cfg(unix)]
pub fn server_take_back(path: &str) -> Option<Scene> {
    match READY.lock().unwrap().take() {
        Some((p, e)) if p == path => Some(e),
        _ => None,
    }
}

pub struct FromFile {
    path: String,
    /// What it takes to become a Luau script, and the one it became: a scene
    /// that started with no logic, plugins or services gets them when a reload
    /// brings them, instead of only when it starts again.
    #[allow(dead_code)]
    grow: Option<(Sender<ToRender>, Sender<Event>, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    grown: Option<Box<dyn Script>>,
}

impl FromFile {
    pub fn new(path: &str) -> Self {
        FromFile { path: path.to_owned(), grow: None, grown: None }
    }

    /// When a reload brings it what only a logic does: started there and then,
    /// with the scene as it is now.
    #[cfg(feature = "luau")]
    fn grow_if_needed(&mut self, e: &Event, c: &mut Context) -> bool {
        let logic = logic_path_for(&self.path);
        let wants = match e {
            Event::NewScene(_, _, _, _, _, plugins, _, services, _) => !plugins.is_empty() || !services.is_empty() || std::path::Path::new(&logic).is_file(),
            Event::ReloadLogic | Event::ReloadLogicOf(_) => std::path::Path::new(&logic).is_file(),
            _ => false,
        };
        if !wants {
            return false;
        }
        let Some((tx, to_logic, blocked)) = self.grow.take() else { return false };
        println!("logic  · the scene brings logic now: it starts");
        let mut script = crate::logic_luau::LuauScript::new(&self.path, &logic, tx, to_logic, blocked);
        let _ = script.scene();
        script.on_event(Event::Alarm("start"), c);
        self.grown = Some(Box::new(script));
        true
    }
}

impl Script for FromFile {
    fn scene(&mut self) -> Scene {
        read(&self.path).unwrap_or_else(|m| {
            eprintln!("{m}");
            // Not `process::exit`: the card is being made on its own thread meanwhile (see `crate::leave`).
            crate::leave(1)
        })
    }

    fn on_event(&mut self, e: Event, c: &mut Context) {
        if let Some(grown) = &mut self.grown {
            return grown.on_event(e, c);
        }
        #[cfg(feature = "luau")]
        if self.grow_if_needed(&e, c) {
            return;
        }
        match e {
            // Without a mouse, `--demo` fires the "demo" signal: the scene will say what it does with it.
            Event::Demo => c.signal("demo"),
            Event::Layer(_, _) => c.work(),
            Event::Text(n, v) => println!("logic  · '{n}' now says: {v:?}"),
            Event::Submit(n, v) => println!("logic  · enter in '{n}': {v:?}"),
            Event::Paste(n, p) => println!("logic  · paste in '{n}': {p:?}"),
            Event::Received(z, kind, d) => println!("logic  · something was dropped on '{z}', a {kind}: {d:?}"),
            Event::Signal(s, None) => println!("logic  · '{s}' happened"),
            Event::Signal(s, Some(v)) => println!("logic  · '{s}' happened, with {v:.2}"),
            Event::SignalTable(s, values) => println!("logic  · '{s}' happened, with {values:?}"),
            _ => {}
        }
    }

    fn next_deadline(&self) -> Option<std::time::Instant> {
        self.grown.as_ref().and_then(|g| g.next_deadline())
    }

    fn tick(&mut self, c: &mut Context) {
        if let Some(grown) = &mut self.grown {
            grown.tick(c);
        }
    }
}

/// The script for a file scene: if next to it there is a `.luau` with the same
/// name, that is its logic; if not, one that only listens.
pub fn script_for(path: &str, tx: Sender<ToRender>, to_logic: Sender<Event>, blocked: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Box<dyn Script> {
    let logic = logic_path_for(path);
    // There is logic if the scene has its `.luau`, if any of its plugins has its own,
    // or if the scene asks for some service: the script also sets that up and hands it out,
    // even if there is not a single line of Luau.
    #[cfg(feature = "luau")]
    {
        if std::path::Path::new(&logic).is_file() {
            return Box::new(crate::logic_luau::LuauScript::new(path, &logic, tx, to_logic, blocked));
        }
        // Compiled to look at it, and kept for the script to show it.
        if let Ok(e) = compile(path) {
            let wants_logic = !e.plugins.is_empty() || !e.services.is_empty();
            *READY.lock().unwrap() = Some((path.to_owned(), e));
            if wants_logic {
                return Box::new(crate::logic_luau::LuauScript::new(path, &logic, tx, to_logic, blocked));
            }
        }
    }
    let _ = logic;
    let mut plain = FromFile::new(path);
    plain.grow = Some((tx, to_logic, blocked));
    Box::new(plain)
}

fn logic_path_for(path: &str) -> String {
    std::path::Path::new(path).with_extension("luau").to_string_lossy().into_owned()
}

/// Hot reload: it checks the file's date four times per second —which
/// works the same on any system— and, if it changed, reads it again. If it is
/// fine, the new scene replaces the old one without losing what was moving; if not,
/// it says why and the old one stays.
/// The program itself: if the binary changes —you just recompiled—, it relaunches
/// with the same arguments.
///
/// A live process keeps the compiler it was born with, so a
/// scene that uses something new in the language will not compile for it however many times it is
/// saved: it keeps the last good one and says so, which is correct, but
/// it looks as if hot reload does not work. This closes that hole.
///
/// `PLEAMAR_NO_RELAUNCH=1` turns it off, for whoever does not want updating the
/// package to restart their bar.
fn watch_binary() {
    if std::env::var_os("PLEAMAR_NO_RELAUNCH").is_some() || super::STAY_ON_UPDATE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Ok(me) = std::env::current_exe() else { return };
    let date = |r: &std::path::Path| std::fs::metadata(r).and_then(|m| m.modified()).ok();
    let Some(mut last) = date(&me) else { return };
    let _ = std::thread::Builder::new().name("relaunch".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_millis(400));
        let Some(now) = date(&me) else { continue };
        if now == last {
            continue;
        }
        last = now;
        // Writing a binary is not instantaneous: it waits for it to stay still,
        // or it would relaunch with half a file.
        loop {
            std::thread::sleep(Duration::from_millis(150));
            match date(&me) {
                Some(d) if d == last => break,
                Some(d) => last = d,
                None => continue,
            }
        }
        println!("pleamar · the program changed on disk: starting again");
        let args: Vec<String> = std::env::args().skip(1).collect();
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // With the name it was started with: started as `pleamar` from the PATH, it stays `pleamar`, not
            // `/home/…/.local/bin/pleamar`, so whatever finds it by its command line (`pgrep -f '^pleamar --scene …'`,
            // a keeper deciding whether to start another) still finds it after an update.
            let mut command = std::process::Command::new(&me);
            if let Some(name) = std::env::args_os().next() {
                command.arg0(name);
            }
            let error = command.args(&args).exec();
            eprintln!("pleamar · could not start again: {error}");
        }
        #[cfg(not(unix))]
        {
            let _ = std::process::Command::new(&me).args(&args).spawn();
            std::process::exit(0);
        }
    });
}

/// When the files of the scene last sent to the render were seen changed: the render says how
/// long after that it was on screen.
pub static RELOAD_SEEN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// What the logic is told when the scene it runs with has been reloaded.
pub fn new_scene(e: &Scene) -> Event {
    Event::NewScene(e.facts.clone(), e.texts.clone(), e.permissions.clone(), e.models.clone(), e.types.clone(), e.plugins.clone(), e.signals.iter().map(|s| s.0).collect(), e.services.clone(), e.translations.clone())
}

fn modified(file: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// What the scene's watcher and the logic's share, so that a scene and its logic changed in
/// the same moment (a branch switched under a running shell, an install) reload in that
/// order. A new logic often names what only the new scene declares: loaded against the old
/// scene it failed, and the old logic stayed with the new scene.
#[derive(Default)]
struct Turn {
    /// The scene's files, with the dates its watcher last read them with.
    seen: Vec<(std::path::PathBuf, Option<std::time::SystemTime>)>,
    /// The scene's watcher has seen a change and is reading it.
    reading: bool,
    /// And the files have settled: it is being compiled now. That always ends, however long it
    /// takes (seconds, for a big scene): the logic waits for it with no limit.
    compiling: bool,
    /// Logic files that changed meanwhile: the scene's watcher sends them after the scene.
    waiting: Vec<std::path::PathBuf>,
    /// Since when they wait.
    since: Option<std::time::Instant>,
}

impl Turn {
    /// Whether the scene has changed on disk and has not been sent yet: being read, or
    /// written since its watcher last looked (it will see it on its next turn).
    fn scene_coming(&self) -> bool {
        self.reading || self.seen.iter().any(|(f, d)| modified(f).is_some_and(|now| Some(now) != *d))
    }

    /// Whether a changed logic waits for the scene: while it is compiled, and while it comes,
    /// not for long. A scene that never settles (a file of it left empty) must not keep the logic
    /// from reloading. One being compiled always arrives: a new logic started against the old
    /// scene while the new one was compiled (a theme swapped: a big scene takes seconds) named
    /// what only the new one declares, and started again when it came.
    fn holds(&self) -> bool {
        self.compiling || self.scene_coming() && self.since.is_none_or(|t| t.elapsed() < Duration::from_secs(2))
    }

    fn take(&mut self) -> Vec<std::path::PathBuf> {
        self.since = None;
        std::mem::take(&mut self.waiting)
    }

    fn wait(&mut self, changed: Vec<std::path::PathBuf>) {
        self.since.get_or_insert_with(std::time::Instant::now);
        for f in changed {
            if !self.waiting.contains(&f) {
                self.waiting.push(f);
            }
        }
    }
}

pub fn watch(path: String, to_render: Sender<ToRender>, to_logic: Sender<Event>) {
    watch_binary();
    // The logic reloads too: same trick, another file.
    let logic = logic_path_for(&path);
    let to_the_logic = to_logic.clone();
    let scene_for_logic = path.clone();
    let turn = std::sync::Arc::new(std::sync::Mutex::new(Turn::default()));
    let scene_turn = turn.clone();
    std::thread::Builder::new()
        .name("reload-logic".into())
        .spawn(move || {
            // The scene's logic, its plugins' and the modules they load with `require`: saving
            // one starts again the logic it belongs to, and only that one.
            let plugins_now = |scene: &str| PLUGIN_LOGIC.lock().unwrap().as_ref().filter(|(p, _)| p == scene).map(|(_, l)| l.clone());
            let date = |r: &str| std::fs::metadata(r).and_then(|m| m.modified()).ok();
            let with_modules = |plugins: &[String]| -> Vec<String> {
                let mut v = vec![logic.clone()];
                v.extend(plugins.iter().cloned());
                #[cfg(feature = "luau")]
                v.extend(crate::logic_luau::REQUIRED.lock().unwrap().iter().map(|p| p.to_string_lossy().into_owned()));
                v
            };
            // Before the scene has been read here: read once to know its plugins.
            let mut plugins = plugins_now(&scene_for_logic)
                .or_else(|| read(&scene_for_logic).ok().map(|e| e.plugins.iter().map(|p| p.logic.to_string_lossy().into_owned()).collect()))
                .unwrap_or_default();
            let mut watched = with_modules(&plugins);
            let mut last: Vec<_> = watched.iter().map(|r| date(r)).collect();
            loop {
                std::thread::sleep(Duration::from_millis(250));
                // A reload of the scene may have brought a plugin, and a logic may have required
                // a module for the first time: watched from here on, as they are now (they have
                // just been read: arriving is not changing). A plugin brought hot was never
                // watched before, and saving its logic did nothing.
                if let Some(p) = plugins_now(&scene_for_logic) {
                    plugins = p;
                }
                let current = with_modules(&plugins);
                if current != watched {
                    last = current.iter().map(|r| watched.iter().position(|w| w == r).map_or_else(|| date(r), |i| last[i])).collect();
                    watched = current;
                }
                let now: Vec<_> = watched.iter().map(|r| date(r)).collect();
                let mut changed: Vec<std::path::PathBuf> = watched.iter().zip(now.iter().zip(&last)).filter(|(_, (n, l))| n.is_some() && n != l).map(|(r, _)| r.into()).collect();
                if changed.is_empty() {
                    // One that is gone is remembered as gone: coming back is a change.
                    last = now;
                    // What waited for a scene that never came (it did not read, or was put
                    // back as it was) is not kept waiting: the scene's watcher sends it otherwise.
                    let mut t = turn.lock().unwrap();
                    if t.waiting.is_empty() || t.holds() {
                        continue;
                    }
                    changed = t.take();
                } else {
                    // An editor saves in steps: let it finish.
                    std::thread::sleep(Duration::from_millis(80));
                    last = watched.iter().map(|r| date(r)).collect();
                    // The scene changed too: it goes first, and the logic right after it.
                    let mut t = turn.lock().unwrap();
                    t.wait(changed);
                    if t.holds() {
                        continue;
                    }
                    // With whatever still waited from before, said once.
                    changed = t.take();
                }
                if to_logic.send(Event::ReloadLogicOf(changed.into())).is_err() {
                    return;
                }
            }
        })
        .unwrap();
    std::thread::Builder::new()
        .name("reload".into())
        .spawn(move || {
            // The scene and whatever it imports: touching a library also reloads it.
            // The scene, its libraries and whatever they bring attached —the SVGs of their
            // figures—: you draw the hat, save, and it is on.
            // Those the scene's compilation read, if it has already been: not compiled again for this.
            let known = FILES.lock().unwrap().take().filter(|(p, _)| *p == path).map(|(_, f)| f);
            let mut watched: Vec<std::path::PathBuf> = known.unwrap_or_else(|| {
                crate::language::read_file(&path).map_or_else(
                    |_| vec![path.clone().into()],
                    |(e, mut f)| {
                        f.extend(e.attachments.iter().cloned());
                        f
                    },
                )
            });
            let date = |v: &[std::path::PathBuf]| v.iter().map(|r| std::fs::metadata(r).and_then(|m| m.modified()).ok()).collect::<Vec<_>>();
            let mut last = date(&watched);
            let mut stale_in_a_row = 0;
            scene_turn.lock().unwrap().seen = watched.iter().cloned().zip(last.iter().copied()).collect();
            loop {
                // Eight times a second: looking at a hundred files' dates costs well under a
                // millisecond, and a theme swapped is seen sooner.
                std::thread::sleep(Duration::from_millis(120));
                let before = watched.len();
                add_deferred_watches(&path, &mut watched);
                last.extend(date(&watched[before..]));
                let mut now = date(&watched);
                if now == last || now.iter().all(Option::is_none) {
                    continue;
                }
                let seen_at = std::time::Instant::now();
                scene_turn.lock().unwrap().reading = true;
                // An editor saves in several steps —truncates, writes, sometimes renames—:
                // it waits for the file to have been still for a moment and not be empty.
                loop {
                    std::thread::sleep(Duration::from_millis(60));
                    // A reading thrown away (below) holds the logic until the next one; a file
                    // that does not settle does not hold it for ever.
                    if seen_at.elapsed() > Duration::from_secs(2) {
                        scene_turn.lock().unwrap().compiling = false;
                    }
                    let after = date(&watched);
                    // Only what is on disk: a library of pleamar's own
                    // (`pleamar:ui`) has no file, and taking it for one half
                    // saved left this waiting forever —no reload ever again—.
                    let empty = watched.iter().any(|r| std::fs::metadata(r).is_ok_and(|m| m.len() == 0));
                    if after == now && !empty {
                        break;
                    }
                    now = after;
                }
                // What it reads is what the files said at this moment: whatever is written while
                // it reads (an install rewriting every file, one after another) is a change for
                // the next turn. Taking the dates after reading took those writes as seen: a file
                // read half written left the scene with an error that no reload came to mend.
                let read_as = now.clone();
                // Only colours changed, in a scene with `live values`: set, not compiled again.
                let changed: Vec<std::path::PathBuf> = watched.iter().zip(read_as.iter().zip(&last)).filter(|(_, (n, l))| n != l).map(|(f, _)| f.clone()).collect();
                let t_live = std::time::Instant::now();
                if let Some((set, fonts)) = live_now(&path, &changed) {
                    println!("reload · {path}: only its values changed ({} values{} in {} file(s)): set live in {:.1} ms, not compiled again", set.len(), if fonts { ", and a font" } else { "" }, changed.len(), t_live.elapsed().as_secs_f32() * 1000.0);
                    *RELOAD_SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(seen_at);
                    crate::scene::SCENES_SENT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if to_render.send(ToRender::LiveValues(set, fonts)).is_err() {
                        return;
                    }
                    last = read_as;
                    let waiting = {
                        let mut t = scene_turn.lock().unwrap();
                        t.seen = watched.iter().cloned().zip(last.iter().copied()).collect();
                        t.reading = false;
                        t.compiling = false;
                        t.take()
                    };
                    if !waiting.is_empty() && to_the_logic.send(Event::ReloadLogicOf(waiting.into())).is_err() {
                        return;
                    }
                    continue;
                }
                // Only units changed: each swapped in the running scene, the scene not read again.
                let before_units = watched.len();
                if let UnitsDid::Done = units_now(&path, &changed, &to_render, &mut watched, seen_at) {
                    last = read_as;
                    last.extend(date(&watched[before_units..]));
                    let waiting = {
                        let mut t = scene_turn.lock().unwrap();
                        t.seen = watched.iter().cloned().zip(last.iter().copied()).collect();
                        t.reading = false;
                        t.compiling = false;
                        t.take()
                    };
                    if !waiting.is_empty() && to_the_logic.send(Event::ReloadLogicOf(waiting.into())).is_err() {
                        return;
                    }
                    continue;
                }
                let watched_before = watched.clone();
                let t0 = std::time::Instant::now();
                let cpu0 = crate::render::thread_cpu_ms();
                scene_turn.lock().unwrap().compiling = true;
                let turn = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                // A scene kept whose files say the same again (a theme swapped back) is not compiled again.
                let given_back = kept(&path);
                let was_kept = given_back.is_some();
                let read = match given_back {
                    Some(k) => Ok(k),
                    None => read_on_scenes_thread(&path),
                };
                // Written again while it was read —several files saved one after another, a theme
                // put in place file by file—: what was read is already old, and is not sent (a
                // scene half one thing and half the other, or an error that the next turn mends,
                // each one more scene put in place). Read again at once; three times at most, so a
                // file that never stops changing still shows something.
                if date(&watched_before) != read_as && stale_in_a_row < 3 {
                    stale_in_a_row += 1;
                    println!("reload · its files changed while it was read: read again");
                    drop(turn);
                    if let Ok((e, _)) = read {
                        // Kept all the same: a scene that was right is right again if its files go back.
                        if e.origin.is_some() {
                            let_go(e);
                        } else {
                            later_on_scenes_thread(move || drop_scene(e));
                        }
                    }
                    last = read_as;
                    continue;
                }
                stale_in_a_row = 0;
                match read {
                    Ok((e, files)) => {
                        let shown = shown_units(&path);
                        note_plugins(&path, &e);
                        println!(
                            "reload · {path} {} in {:.1} ms{}",
                            if was_kept { "given back as it was read before (not compiled again)" } else { "read" },
                            t0.elapsed().as_secs_f32() * 1000.0,
                            if files.len() > 1 { format!(" · with {} more files", files.len() - 1) } else { String::new() }
                        );
                        if crate::gpu::timing_enabled() {
                            println!("timing · reload: {:.0} ms of this thread's CPU in it (the rest, waiting for a core)", crate::render::thread_cpu_ms() - cpu0);
                        }
                        // It may import other things now.
                        watched = files;
                        let _ = to_render.send(ToRender::ReloadError(None));
                        // Told after the scene is sent (below): until then the old scene is the one
                        // on screen, and what the logic wrote of the new one's names was lost there.
                        let told = new_scene(&e);
                        // What the render would work out when it arrives, worked out here instead
                        // (or put in place again, for a scene given back).
                        let t1 = std::time::Instant::now();
                        let e = prepare_on_scenes_thread(e, shown);
                        if crate::gpu::timing_enabled() {
                            println!("timing · reload: who reads what worked out in {:.0} ms", t1.elapsed().as_secs_f32() * 1000.0);
                        }
                        *RELOAD_SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(seen_at);
                        crate::scene::SCENES_SENT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if to_render.send(ToRender::Scene(e)).is_err() {
                            return;
                        }
                        let _ = to_the_logic.send(told);
                    }
                    Err(m) => {
                        eprintln!("reload · the scene stays as it was:\n{m}");
                        let _ = to_render.send(ToRender::ReloadError(Some(m)));
                    }
                }
                drop(turn);
                // The same files: what they said when read, so a later write is seen. Others now
                // (it imports something new): their dates as they are.
                last = if watched == watched_before { read_as } else { date(&watched) };
                // The logic files that changed with it, now that the logic knows the scene.
                let waiting = {
                    let mut t = scene_turn.lock().unwrap();
                    t.seen = watched.iter().cloned().zip(last.iter().copied()).collect();
                    t.reading = false;
                    t.compiling = false;
                    t.take()
                };
                if !waiting.is_empty() && to_the_logic.send(Event::ReloadLogicOf(waiting.into())).is_err() {
                    return;
                }
            }
        })
        .unwrap();
}

#[cfg(test)]
mod tests {
    use crate::scene::{Rule, Trigger};

    /// A zone made in a `repeat` of a scene with one copy per monitor: each copy
    /// has its own, and each copy's rule presses its own. Both used to be one
    /// name, the second copy's, and the first monitor's zone was deaf.
    #[test]
    fn repeated_zones_belong_to_their_screen_copy() {
        let dir = std::env::temp_dir().join(format!("pleamar-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("copies.plm");
        std::fs::write(&path, "scene Copies {
    surface { size: 200, 40; anchor: top; screens: each max 2 }
    fact hit = 0
    repeat k in 1..3 {
        prop glow.$k = 0 ~140ms
        zone box glow.$k { at: 40 * k, 20; size: 30, 30 }
        on press glow.$k { hit = k; glow.$k: 1 }
    }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let ids: Vec<&str> = scene.zones.iter().map(|z| z.id).collect();
        for name in ["glow.1#screen0", "glow.1#screen1", "glow.2#screen0", "glow.2#screen1"] {
            assert!(ids.contains(&name), "no zone {name} in {ids:?}");
        }
        let pressed: Vec<&str> = scene.rules.iter().filter_map(|r: &Rule| match r.when {
            Trigger::Press(z) => Some(scene.zones[z.0 as usize].id),
            _ => None,
        }).collect();
        for name in ["glow.1#screen0", "glow.1#screen1"] {
            assert!(pressed.contains(&name), "no rule presses {name}: {pressed:?}");
        }
    }

    /// A `for` inside a `grid`: a cell past the end of its list is neither
    /// seen nor pressed, as in a row or a column. It used to keep showing the
    /// records of the last longer list.
    #[test]
    fn a_grid_only_has_the_cells_its_list_reaches() {
        let dir = std::env::temp_dir().join(format!("pleamar-grid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("grid.plm");
        std::fs::write(&path, "scene Cells {
    surface { size: 200, 100 }
    model rows max 4 { title: text }
    grid {
        at: 0, 0; columns: 2; width: 200; gap: 10; row: 40
        for r in rows {
            group {
                size: 95, 40
                zone box hit { from: 0, 0; size: 95, 40 }
                text r.title { at: 4, 20; size: 12; color: #fff }
            }
        }
    }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut facts: Vec<f32> = scene.facts.iter().map(|f| f.1).collect();
        let count = scene.facts.iter().position(|f| f.0 == "rows.count").expect("rows.count");
        let active = |facts: &[f32]| scene.zones.iter().filter(|z| z.active.is_true(crate::scene::Ctx { props: &[], facts, seen: None })).count();
        assert_eq!(scene.zones.len(), 4);
        facts[count] = 4.0;
        assert_eq!(active(&facts), 4);
        facts[count] = 1.0;
        assert_eq!(active(&facts), 1, "a cell the list does not reach can still be pressed");
        facts[count] = 0.0;
        assert_eq!(active(&facts), 0);
    }

    /// A rule that names nothing of its copy is the same rule once per monitor:
    /// only the first one may act, or a count goes up twice per monitor.
    #[test]
    fn a_shared_rule_acts_once_whatever_the_copies() {
        let dir = std::env::temp_dir().join(format!("pleamar-twins-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("twins.plm");
        std::fs::write(&path, "scene Twins {
    surface { size: 200, 40; anchor: top; screens: each max 2 }
    event landed
    fact n = 0
    on landed { n = n + 1 }
    zone box hit { from: 0, 0; size: 20, 20 }
    on press hit { n = 0 }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let twins: Vec<usize> = (0..scene.rules.len()).filter(|&k| scene.twin_of[k] != k).collect();
        // The count is one rule written twice; the press is each copy's own zone.
        assert_eq!(twins.len(), 1, "twins: {:?}", scene.twin_of);
        assert!(matches!(scene.rules[twins[0]].when, crate::scene::Trigger::On(_)));
    }

    /// A big `let` is computed in a property: read in every monitor's copy,
    /// it is one property, or the rules naming it differ per copy and each
    /// copy's acts —a `toggle` undoes itself—.
    #[test]
    fn a_big_let_is_one_property_whatever_the_copies() {
        let dir = std::env::temp_dir().join(format!("pleamar-twin-lets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lets.plm");
        std::fs::write(&path, "scene Lets {
    surface { size: 200, 40; anchor: top; screens: each max 2 }
    event go
    fact a = 0
    fact b = 0
    fact t = 0
    repeat i in 0..1 {
        let big = max(a, b) + (a - b) * 3 + min(a * 2, b) + abs(a)
        on go { t = if(big > 1, 1 - t, t) }
    }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let bound = scene.behaviors.iter().filter(|b| matches!(b, crate::scene::Behavior::Bind { .. })).count();
        assert_eq!(bound, 1, "one property for the let, not one per copy");
        let twins: Vec<usize> = (0..scene.rules.len()).filter(|&k| scene.twin_of[k] != k).collect();
        assert_eq!(twins.len(), 1, "twins: {:?}", scene.twin_of);
    }

    /// The copies of a `for … key` start after the children written before the `for`, not at
    /// the layout's padding: a header above a chat's rows is not covered by them.
    #[test]
    fn keyed_copies_start_after_what_goes_before_them() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-keyed-after-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("headed.plm");
        std::fs::write(&path, "language 0.9
scene Headed {
    surface { size: 320, 320 }
    model said max 3 { id: number; h: number }
    column chat { at: 10, 10; view: 300, 300; gap: 4; padding: 6
        box head { size: 300, 40; color: #5a4033 }
        for m in said key m.id {
            box { size: 300, m.h; corner: 8; color: #33405a }
        }
    }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        // Three records, the last one put first: copy 2 is at place 0.
        let given = [
            ("said.0.h", 30.0), ("said.1.h", 50.0), ("said.2.h", 20.0),
            ("said.0.__there", 1.0), ("said.1.__there", 1.0), ("said.2.__there", 1.0),
            ("said.0.__place", 1.0), ("said.1.__place", 2.0), ("said.2.__place", 0.0),
        ];
        for (g, _) in &given {
            assert!(scene.facts.iter().any(|(n, _)| n == g), "no fact {g}");
        }
        let facts: Vec<f32> = scene.facts.iter().map(|(n, v)| given.iter().find(|(g, _)| g == n).map_or(*v, |g| g.1)).collect();
        let mut props: Vec<crate::scene::Animated> = scene.props.iter().map(|(_, x, s)| crate::scene::Animated::at(*x, *s)).collect();
        for b in &scene.behaviors {
            if let crate::scene::Behavior::Bind { prop, to } = b {
                props[prop.0 as usize].x = to.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None });
            } else if let crate::scene::Behavior::Places { places, lengths, start, at } = b {
                crate::scene::run_places(places, lengths, start, at, &mut props, &facts, |_| {});
            }
        }
        let placed: Vec<f32> = scene.props.iter().zip(&props).filter(|((n, _, _), _)| n.starts_with("·placed")).map(|(_, a)| a.x).collect();
        // Padding 6, the header's 40 and a gap of 4: 50 for the first place; then each after the one before and a gap.
        assert_eq!(placed, vec![74.0, 108.0, 50.0]);
    }

    /// What each fact a rule sets would be set to, with the facts as they
    /// start (or as given) and every big `let` computed once, in order.
    fn set_by_rules(source: &str, given: &[(&str, f32)]) -> std::collections::HashMap<String, Vec<f32>> {
        let dir = std::env::temp_dir().join(format!("pleamar-set-{}-{}", std::process::id(), source.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("set.plm");
        std::fs::write(&path, source).unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        let facts: Vec<f32> = scene.facts.iter().map(|(n, v)| given.iter().find(|(g, _)| g == n).map_or(*v, |g| g.1)).collect();
        let mut props: Vec<crate::scene::Animated> = scene.props.iter().map(|(_, x, s)| crate::scene::Animated::at(*x, *s)).collect();
        for b in &scene.behaviors {
            if let crate::scene::Behavior::Bind { prop, to } = b {
                props[prop.0 as usize].x = to.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None });
            } else if let crate::scene::Behavior::Sort { keys, ord, pos } = b {
                crate::scene::run_sort(keys, ord, pos, &mut props, &facts, |_| {});
            } else if let crate::scene::Behavior::Places { places, lengths, start, at } = b {
                crate::scene::run_places(places, lengths, start, at, &mut props, &facts, |_| {});
            }
        }
        let mut out = std::collections::HashMap::new();
        for r in &scene.rules {
            for e in &r.effects {
                if let crate::scene::Effect::Fact(h, e) = e {
                    let v = e.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None });
                    out.entry(scene.facts[h.0 as usize].0.to_owned()).or_insert_with(Vec::new).push(v);
                } else if let crate::scene::Effect::FactAt(hs, i, e) = e {
                    let c = crate::scene::Ctx { props: &props, facts: &facts, seen: None };
                    if let Some(h) = Some(i.eval(c).round()).filter(|k| *k >= 0.0).and_then(|k| hs.get(k as usize)) {
                        out.entry(scene.facts[h.0 as usize].0.to_owned()).or_insert_with(Vec::new).push(e.eval(c));
                    }
                }
            }
        }
        out
    }

    /// A column measures its children and the gaps between them: with the last ones not there,
    /// no gap is left after the last one that is (it was, under a list's end).
    #[test]
    fn no_gap_after_the_last_child_there() {
        let source = "scene Gaps {
    surface { size: 200, 200 }
    fact k = 2
    column col { at: 0, 0; gap: 5
        repeat i in 0..4 {
            box { size: 10, 10; show: i < k; color: #fff }
        }
    }
    on demo { h = col.height }
    fact h = 0
}
";
        for (k, h) in [(0.0, 0.0), (1.0, 10.0), (2.0, 25.0), (4.0, 55.0)] {
            assert_eq!(set_by_rules(source, &[("k", k)])["h"][0], h, "{k} there");
        }
    }

    #[test]
    fn an_array_is_read_by_a_place_known_or_not() {
        let set = set_by_rules("scene Arrays {
    surface { size: 200, 40 }
    fact k = 2
    fact far = 9
    let sq[4]
    repeat i in 0..4 {
        let twice = i * 2
        sq[i] = twice * twice + k * 0
    }
    let last = sq[3]
    on demo { a = sq[k]; b = last; c = sq[far]; d = sq[k - 3]; e = sq[1] }
    fact a = 0
    fact b = 0
    fact c = 0
    fact d = 0
    fact e = 0
}
", &[]);
        assert_eq!(set["a"][0], 16.0);
        assert_eq!(set["b"][0], 36.0);
        assert_eq!(set["c"][0], -1.0, "past the last element");
        assert_eq!(set["d"][0], -1.0, "before the first");
        assert_eq!(set["e"][0], 4.0);
    }

    #[test]
    fn an_index_reads_names_with_numbers_in_them() {
        let set = set_by_rules("scene Windows {
    surface { size: 200, 40 }
    windows win max 4
    fact s = 1
    let n[win.max]
    repeat i in 0..win.max {
        n[i] = win[i].screen * 10 + i
    }
    on demo { a = n[s + 1]; b = win.reserved[s].top; c = win[s].screen }
    fact a = 0
    fact b = 0
    fact c = 0
}
", &[("win.2.screen", 3.0), ("win.reserved.1.top", 44.0), ("win.1.screen", 1.0)]);
        assert_eq!(set["a"][0], 32.0);
        assert_eq!(set["b"][0], 44.0);
        assert_eq!(set["c"][0], 1.0);
    }

    #[test]
    fn an_element_that_reads_its_monitor_is_each_copys_own() {
        let set = set_by_rules("scene Copies {
    surface { size: full, 40; anchor: top; screens: each max 2 }
    let half[2]
    repeat i in 0..2 {
        half[i] = screen.width / 2 + i
    }
    let both = half[0] + 1000
    on demo { a = half[0]; b = both }
    fact a = 0
    fact b = 0
}
", &[("screen.0.width", 100.0), ("screen.1.width", 300.0)]);
        let mut a = set["a"].clone();
        a.sort_by(f32::total_cmp);
        assert_eq!(a, vec![50.0, 150.0]);
        let mut b = set["b"].clone();
        b.sort_by(f32::total_cmp);
        assert_eq!(b, vec![1050.0, 1150.0]);
    }

    #[test]
    fn a_named_surface_beside_the_copies_reads_the_copy_on_its_monitor() {
        // A panel of its own (`screens: on`) sent to the second monitor said copy 0's
        // `screen.index` and `screen.width`, so a `let` it shared with the copies
        // —"the panel is on this copy"— was false there.
        let set = set_by_rules("scene Beside {
    surface { size: full, 40; anchor: top; screens: each max 2 }
    text on = \"B\"
    fact panel_on = 1
    let mine = if(panel_on == screen.index, 1, 0)
    surface sheet {
        size: 200, 200; anchor: top; screens: on
        on demo { a = mine; b = screen.width; c = screen.index }
    }
    fact a = 0
    fact b = 0
    fact c = 0
}
", &[("screen.0.width", 100.0), ("screen.1.width", 300.0), ("sheet.screen.index", 1.0), ("sheet.screen.width", 300.0)]);
        assert_eq!(set["a"], vec![1.0]);
        assert_eq!(set["b"], vec![300.0]);
        assert_eq!(set["c"], vec![1.0]);
    }

    #[test]
    fn each_copy_of_a_surface_measures_its_own_monitor() {
        // A phone's monitor of 442 came last and said `bar.width` for every copy: the bar on
        // the 1920 one was laid out for 442, and stayed so when the phone went.
        let dir = std::env::temp_dir().join(format!("pleamar-measures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.plm");
        std::fs::write(&path, "scene Measures {
    surface bar {
        size: full, 40
        anchor: top
        screens: each max 2
        on demo { a = bar.width / 2 }
    }
    fact a = 0
}
").unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        let sizes: Vec<_> = scene.surfaces.iter().filter(|s| s.name == "bar").map(|s| s.size_props.unwrap().0).collect();
        assert_eq!(sizes.len(), 2);
        assert_ne!(sizes[0], sizes[1], "each copy, its own width");
        let facts: Vec<f32> = scene.facts.iter().map(|(_, v)| *v).collect();
        let mut props: Vec<crate::scene::Animated> = scene.props.iter().map(|(_, x, s)| crate::scene::Animated::at(*x, *s)).collect();
        props[sizes[0].0 as usize].x = 1920.0;
        props[sizes[1].0 as usize].x = 442.0;
        let mut a = Vec::new();
        for r in &scene.rules {
            for e in &r.effects {
                if let crate::scene::Effect::Fact(_, e) = e {
                    a.push(e.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None }));
                }
            }
        }
        a.sort_by(f32::total_cmp);
        assert_eq!(a, vec![221.0, 960.0]);
    }

    #[test]
    fn a_fold_adds_up_across_a_repeat() {
        let set = set_by_rules("scene Folds {
    surface { size: 200, 40 }
    fact w.0 = 30
    fact w.1 = 10
    fact w.2 = 50
    fact w.3 = 20
    let total = 0
    let best = 99999
    let at = -1
    let left[4]
    repeat i in 0..4 {
        left[i] = total
        total += w.$i
        at = if(w.$i < best, i, at)
        best = min(best, w.$i)
    }
    on demo { a = total; b = at; c = best; d = left[2]; e = left[3] }
    fact a = 0
    fact b = 0
    fact c = 0
    fact d = 0
    fact e = 0
}
", &[]);
        assert_eq!(set["a"][0], 110.0);
        assert_eq!(set["b"][0], 1.0, "the smallest is the second");
        assert_eq!(set["c"][0], 10.0);
        assert_eq!(set["d"][0], 40.0, "what the ones before it add up to");
        assert_eq!(set["e"][0], 90.0);
    }

    #[test]
    fn a_turn_reads_a_fold_as_it_was_then() {
        let set = set_by_rules("scene Turns {
    surface { size: 200, 40 }
    let x = 0
    repeat i in 0..3 {
        x += 10
        on demo { r.$i = x }
        fact r.$i = 0
    }
    on demo { after = x }
    fact after = 0
}
", &[]);
        assert_eq!(set["r.0"][0], 10.0);
        assert_eq!(set["r.2"][0], 30.0);
        assert_eq!(set["after"][0], 30.0);
    }

    #[test]
    fn a_fold_that_reads_its_monitor_is_each_copys_own() {
        let set = set_by_rules("scene Copies {
    surface { size: full, 40; anchor: top; screens: each max 2 }
    let room = 0
    repeat i in 0..3 {
        room += screen.width / 10
    }
    on demo { a = room }
    fact a = 0
}
", &[("screen.0.width", 100.0), ("screen.1.width", 300.0)]);
        let mut a = set["a"].clone();
        a.sort_by(f32::total_cmp);
        assert_eq!(a, vec![30.0, 90.0]);
    }

    #[test]
    fn a_sort_orders_the_slots_by_their_keys() {
        let set = set_by_rules("scene Sorted {
    surface { size: 200, 40 }
    windows win max 4
    fact row.0 = 1
    fact row.1 = 0
    fact row.2 = 1
    fact row.3 = 0
    fact col.0 = 5
    fact col.1 = 2
    fact col.2 = 5
    fact col.3 = 1
    let ord[win.max] = sort(i in win by row.$i, col.$i)
    // Where each one starts in its row: the widths of the ones before it there.
    let x = 0
    let at[win.max]
    repeat p in 0..win.max {
        let s = ord[p]
        x = if(row[s] != row[ord[p - 1]], 0, x)
        at[p] = x
        x += 10 + s
    }
    on demo { o0 = ord[0]; o1 = ord[1]; o2 = ord[2]; o3 = ord[3]; p1 = ord.pos[1]; left2 = at[ord.pos[2]] }
    fact o0 = 0
    fact o1 = 0
    fact o2 = 0
    fact o3 = 0
    fact p1 = 0
    fact left2 = 0
}
", &[]);
        let order: Vec<f32> = ["o0", "o1", "o2", "o3"].iter().map(|k| set[*k][0]).collect();
        assert_eq!(order, vec![3.0, 1.0, 0.0, 2.0], "by row, then by column, ties by slot");
        assert_eq!(set["p1"][0], 1.0);
        assert_eq!(set["left2"][0], 10.0, "slot 2 comes after slot 0 in its row");
    }

    #[test]
    fn a_repeat_in_a_rule_is_its_effects_in_turn() {
        let set = set_by_rules("scene Effects {
    surface { size: 200, 40 }
    repeat k in 0..3 { fact v.$k = 0 }
    on demo {
        repeat k in 0..3 {
            v.$k = 10 * k + 1
        }
    }
}
", &[]);
        assert_eq!([set["v.0"][0], set["v.1"][0], set["v.2"][0]], [1.0, 11.0, 21.0]);
        assert_eq!(set.values().map(Vec::len).sum::<usize>(), 3, "one rule, three effects");
    }

    #[test]
    fn a_rule_writes_the_fact_at_a_place() {
        let set = set_by_rules("scene Writes {
    surface { size: 200, 40 }
    fact at = 2
    repeat k in 0..4 {
        fact x.$k = 0
        fact b.$k.y = 0
    }
    on demo { x[at] = 7; b[at - 1].y = at * 10; x[0] = 5 }
}
", &[]);
        assert_eq!(set["x.2"], vec![7.0]);
        assert_eq!(set["b.1.y"], vec![20.0]);
        assert_eq!(set["x.0"], vec![5.0], "a place known when loading is that fact");
    }

    #[test]
    fn a_text_is_read_by_its_place() {
        let dir = std::env::temp_dir().join(format!("pleamar-texts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("texts.plm");
        std::fs::write(&path, "scene Texts {
    surface { size: 200, 100 }
    windows win max 3
    fact at = 1
    text win[at].title { at: 0, 0; size: 12; color: #fff }
    text \"{win[at + 1].app} and {upper(win[0].title)} and {win[at].title}\" { at: 0, 20; size: 12; color: #fff }
    text win[2].app { at: 0, 40; size: 12; color: #fff }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        let mut texts: Vec<String> = scene.texts.iter().map(|t| t.1.clone()).collect();
        for (name, value) in [("win.0.title", "zero"), ("win.1.title", "one"), ("win.2.app", "foot")] {
            texts[scene.texts.iter().position(|t| t.0 == name).unwrap()] = value.to_owned();
        }
        let facts: Vec<f32> = scene.facts.iter().map(|f| f.1).collect();
        let props: Vec<crate::scene::Animated> = Vec::new();
        let c = crate::scene::Ctx { props: &props, facts: &facts, seen: None };
        let shown: Vec<String> = scene.instrs.iter().filter_map(|i| match i {
            crate::scene::Instr::Text { content, .. } => Some(crate::gpu::content_text(content, c, &texts).into_owned()),
            _ => None,
        }).collect();
        assert_eq!(shown, ["one", "foot and ZERO and one", "foot"]);
    }

    #[test]
    fn a_windows_rule_values_are_any_names_the_scene_reads_and_it_knows_if_it_is_see_through() {
        let dir = std::env::temp_dir().join(format!("pleamar-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rules.plm");
        std::fs::write(&path, "scene Rules {
    surface { size: 200, 100 }
    windows win max 2
    fact at = 1
    repeat i in 0..2 {
        box { from: 0, 0; size: 10, 10; color: #fff; opacity: if(win.$i.translucent, win.$i.rule.opacity, 1) }
    }
    box { from: 0, 20; size: 10, 10; color: #fff; show: win[at].rule.no_shadow < 1 }
    text \"{win.0.rule.label}\" { at: 0, 40; size: 12; color: #fff }
}
").unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<&str> = scene.facts.iter().map(|f| f.0).collect();
        for k in 0..2 {
            for f in ["translucent", "rule.opacity", "rule.no_shadow", "rule.label"] {
                let n = format!("win.{k}.{f}");
                let at = names.iter().position(|x| *x == n).unwrap_or_else(|| panic!("no {n}"));
                assert_eq!(scene.facts[at].1, 0.0, "{n} starts at 0");
            }
        }
        // Only the names it reads: no vocabulary of the compositor's.
        assert!(!names.iter().any(|n| n.contains(".rule.") && !n.ends_with("opacity") && !n.ends_with("no_shadow") && !n.ends_with("label")));
    }

    #[test]
    fn a_fold_inside_a_turn_is_that_turns_own() {
        let set = set_by_rules("scene Local {
    surface { size: 200, 40 }
    fact w.0 = 10
    fact w.1 = 20
    fact w.2 = 30
    repeat i in 0..3 {
        fact r.$i = 0
        fact first.$i = 0
        // What the others weigh, without itself; and the first heavier one.
        let others = 0
        let heavier = -1
        repeat j in 0..3 {
            others += (j != i) * w.$j
            heavier = if(heavier < 0 and w.$j > w.$i, j, heavier)
        }
        on demo { r.$i = others; first.$i = heavier }
    }
}
", &[]);
        assert_eq!([set["r.0"][0], set["r.1"][0], set["r.2"][0]], [50.0, 40.0, 30.0]);
        assert_eq!([set["first.0"][0], set["first.1"][0], set["first.2"][0]], [1.0, 2.0, -1.0]);
    }

    #[test]
    fn a_blocks_fold_is_what_its_rules_read() {
        let set = set_by_rules("scene Free {
    surface { size: 200, 40 }
    fact used.0 = 1
    fact used.1 = 0
    fact used.2 = 0
    fact got = -1
    repeat q in 0..1 {
        let free = -1
        repeat j in 0..3 {
            free = if(free < 0 and used.$j < 0.5, j, free)
        }
        repeat j in 0..3 {
            on demo while free == j { got = j }
        }
    }
}
", &[]);
        assert_eq!(set["got"], vec![0.0, 1.0, 2.0], "each rule's value");
        let guards = set_by_rules_guards("scene Free {
    surface { size: 200, 40 }
    fact used.0 = 1
    fact used.1 = 0
    fact used.2 = 0
    fact got = -1
    repeat q in 0..1 {
        let free = -1
        repeat j in 0..3 {
            free = if(free < 0 and used.$j < 0.5, j, free)
        }
        repeat j in 0..3 {
            on demo while free == j { got = j }
        }
    }
}
");
        assert_eq!(guards, vec![false, true, false], "only the rule of the first free one fires");
    }

    /// Whether each rule's guard holds, with the facts as they start.
    fn set_by_rules_guards(source: &str) -> Vec<bool> {
        let dir = std::env::temp_dir().join(format!("pleamar-guards-{}-{}", std::process::id(), source.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("guards.plm");
        std::fs::write(&path, source).unwrap();
        let scene = super::read(path.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let scene = scene.unwrap_or_else(|e| panic!("{e}"));
        let facts: Vec<f32> = scene.facts.iter().map(|f| f.1).collect();
        let mut props: Vec<crate::scene::Animated> = scene.props.iter().map(|(_, x, s)| crate::scene::Animated::at(*x, *s)).collect();
        for b in &scene.behaviors {
            if let crate::scene::Behavior::Bind { prop, to } = b {
                props[prop.0 as usize].x = to.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None });
            }
        }
        scene.rules.iter().map(|r| r.guard.as_ref().is_none_or(|g| g.eval(crate::scene::Ctx { props: &props, facts: &facts, seen: None }) > 0.5)).collect()
    }

    #[test]
    fn a_table_is_read_by_its_two_places() {
        let set = set_by_rules("scene Table {
    surface { size: 200, 40 }
    fact s = 1
    fact k = 2
    let at[2][3]
    repeat i in 0..2 {
        repeat j in 0..3 {
            at[i][j] = 10 * i + j
        }
    }
    on demo { a = at[s][k]; b = at[1][0]; c = at[s][k + 5]; d = at[s - 2][0] }
    fact a = 0
    fact b = 0
    fact c = 0
    fact d = 0
}
", &[]);
        assert_eq!(set["a"][0], 12.0);
        assert_eq!(set["b"][0], 10.0);
        assert_eq!(set["c"][0], -1.0, "past the last column");
        assert_eq!(set["d"][0], -1.0, "before the first row");
    }

    #[test]
    fn a_known_place_past_the_last_is_outside() {
        let set = set_by_rules("scene Past {
    surface { size: 200, 40 }
    windows win max 4
    on demo { a = win[4].screen; b = win.order[win.max]; c = win[3].screen }
    fact a = 0
    fact b = 0
    fact c = 0
}
", &[("win.3.screen", 2.0)]);
        assert_eq!(set["a"][0], -1.0);
        assert_eq!(set["b"][0], -1.0);
        assert_eq!(set["c"][0], 2.0);
    }

    #[test]
    fn a_turn_reads_a_fold_as_it_is_where_it_reads_it() {
        let set = set_by_rules("scene Where {
    surface { size: 200, 40 }
    fact q.0 = 3
    fact q.1 = 5
    let x = 0
    let left[2]
    repeat i in 0..2 {
        let mine = x
        x += q.$i
        left[i] = mine
        on demo { r.$i = mine; after.$i = x }
        fact r.$i = 0
        fact after.$i = 0
    }
    on demo { a = left[1] }
    fact a = 0
}
", &[]);
        assert_eq!(set["a"][0], 3.0);
        assert_eq!([set["r.0"][0], set["r.1"][0]], [0.0, 3.0], "its rules read what it read before the link");
        assert_eq!([set["after.0"][0], set["after.1"][0]], [3.0, 8.0]);
    }

    #[test]
    fn a_fold_from_a_copys_own_start_ends_in_its_result() {
        let set = set_by_rules("scene Start {
    surface { size: full, 40; anchor: top; screens: each max 2 }
    fact open.0 = 1
    fact open.1 = 0
    let x = screen.width
    repeat i in 0..2 {
        x = if(open.$i, 10 + i, -1)
    }
    on demo { a = x }
    fact a = 0
}
", &[("screen.0.width", 100.0), ("screen.1.width", 300.0)]);
        assert_eq!(set["a"], vec![-1.0, -1.0], "each copy's: the last link, not its monitor's width");
    }

    #[test]
    fn a_sort_ties_minus_zero_with_zero() {
        let set = set_by_rules("scene Zero {
    surface { size: 200, 40 }
    fact sign.0 = 1
    fact sign.1 = -1
    fact sign.2 = 1
    fact sign.3 = -1
    let ord[4] = sort(i in 0..4 by 0 * sign.$i)
    on demo { a = ord[0]; b = ord[1]; c = ord[2]; d = ord[3] }
    fact a = 0
    fact b = 0
    fact c = 0
    fact d = 0
}
", &[]);
        assert_eq!([set["a"][0], set["b"][0], set["c"][0], set["d"][0]], [0.0, 1.0, 2.0, 3.0]);
    }

    /// A scene and its logic written in the same moment (a branch switched under it) reach
    /// the logic scene first: a new logic that names what only the new scene declares used
    /// to arrive first half of the time, fail, and leave the old one running.
    #[test]
    fn a_scene_and_its_logic_changed_at_once_arrive_scene_first() {
        use crate::scene::Event;
        use std::time::{Duration, Instant};
        super::super::STAY_ON_UPDATE.store(true, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pleamar-scene-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (scene, logic) = (dir.join("first.plm"), dir.join("first.luau"));
        // Big enough to take a while to read, as a shell does: the logic's watcher, which
        // does not read the scene, used to be done long before.
        let filler: String = (0..60_000).map(|k| format!("    fact filler{k} = 0\n")).collect();
        let write = |k: usize| {
            std::fs::write(&logic, format!("fact.f{k} = 1\n")).unwrap();
            std::fs::write(&scene, format!("scene First {{\n    surface {{ size: 10, 10 }}\n    fact f{k} = 0\n{filler}}}\n")).unwrap();
        };
        write(0);
        let (to_render, _render) = std::sync::mpsc::channel();
        let (to_logic, letters) = std::sync::mpsc::channel();
        super::watch(scene.to_string_lossy().into_owned(), to_render, to_logic);
        // Both watchers have taken the files' dates: the scene's once it has read it, which in a
        // debug build takes longer than the second this waited, so it took them after the first
        // change and never saw it.
        std::thread::sleep(Duration::from_millis(if cfg!(debug_assertions) { 5000 } else { 1000 }));
        // Several times: the two watchers poll on their own, and which one looks first is chance.
        for k in 1..=4 {
            write(k);
            let mut arrived = Vec::new();
            // Until both have come —reading this scene takes 1.5 s in a debug build, as long as
            // the 1.5 s this waited— and a little more, for one that came twice.
            let mut until = Instant::now() + Duration::from_secs(8);
            while Instant::now() < until {
                if arrived.len() == 2 {
                    until = until.min(Instant::now() + Duration::from_millis(300));
                }
                match letters.recv_timeout(Duration::from_millis(50)) {
                    Ok(Event::NewScene(..)) => arrived.push("scene"),
                    // The modules other tests require are watched too (the list is the process's): only this one counts.
                    Ok(Event::ReloadLogicOf(f)) if f.iter().any(|f| *f == logic) => arrived.push("logic"),
                    _ => {}
                }
            }
            assert_eq!(arrived, ["scene", "logic"], "round {k}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scene read back from the disk cache brings what the render works out of it, worked out
    /// when it was compiled, and it is what working it out of the scene read back makes.
    #[test]
    fn a_scene_read_back_from_the_disk_brings_what_the_render_works_out_of_it() {
        if !crate::scene_cache::on() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("pleamar-prepared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let scene = dir.join("prepared.plm");
        std::fs::write(&scene, ROWS).unwrap();
        let path = scene.to_string_lossy().into_owned();
        let (a, _) = super::read_noted(&path).unwrap();
        let worked = a.origin.as_ref().and_then(|o| o.prepared.clone()).expect("worked out where it was read");
        crate::scene_cache::flush();
        drop(a);
        let (b, _) = crate::scene_cache::load(&path).expect("kept on the disk");
        let back = b.origin.as_ref().and_then(|o| o.prepared.clone()).expect("read back with the scene");
        assert!(back.same_work(&crate::render::work_out_prepared(&b)), "what came back is what the scene read back makes");
        assert!(back.same_work(&worked));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scene the render let go is given back while its files —an included part too— say
    /// what they said when it was read, and compiled again when one does not: what is given
    /// back is what reading those files again makes. A theme swapped back and forth.
    #[test]
    fn a_scene_let_go_is_given_back_while_its_files_say_the_same() {
        let dir = std::env::temp_dir().join(format!("pleamar-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (scene, part) = (dir.join("kept.plm"), dir.join("part.plm"));
        std::fs::write(&scene, "scene Kept {\n    surface { size: 10, 10 }\n    include \"part.plm\"\n}\n").unwrap();
        let theme = |c: &str| std::fs::write(&part, format!("part Shade {{\n    box {{ from: 0, 0; size: 10, 10; color: {c} }}\n}}\n")).unwrap();
        let path = scene.to_string_lossy().into_owned();
        theme("#ff0000");
        let (a, _) = super::read_noted(&path).unwrap();
        let first = compiled(&a);
        super::keep(a);
        theme("#00ff00");
        assert!(super::kept(&path).is_none(), "a part says something else now");
        let (b, _) = super::read_noted(&path).unwrap();
        let second = compiled(&b);
        assert_ne!(first, second);
        super::keep(b);
        theme("#ff0000");
        let (again, files) = super::kept(&path).expect("its files say what they said");
        assert_eq!(compiled(&again), first);
        assert!(files.iter().any(|f| f.ends_with("part.plm")), "{files:?}");
        // Taken out while it is shown; the other one is still kept.
        assert!(super::kept(&path).is_none());
        theme("#00ff00");
        assert_eq!(compiled(&super::kept(&path).expect("the other one").0), second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A kept scene weighs what its heap holds, not what its instructions are reckoned at, and
    /// waits a minute instead of ten when memory is short.
    #[test]
    fn a_kept_scene_weighs_what_it_holds() {
        let (e, _) = super::read_on_scenes_thread("tests/styles-kept-once.plm").unwrap();
        let mut e = super::prepare_on_scenes_thread(e, Vec::new());
        let lists = std::mem::size_of_val(&e.instrs[..]) + std::mem::size_of_val(&e.zones[..]);
        let weight = super::scene_bytes(&e);
        assert!(weight > lists, "{weight} bytes, and two of its lists are {lists}");
        if cfg!(feature = "mimalloc") {
            assert_ne!(weight, e.instrs.len() * 420, "measured");
        }
        // Rows made at run time move its lists: it is the same scene.
        e.instrs.reserve(100_000);
        assert_eq!(super::scene_bytes(&e), weight);
        let e = super::on_scenes_thread(move || {
            super::pack(&mut e);
            e
        });
        assert_eq!(e.instrs.capacity(), e.instrs.len());
        assert_eq!(super::waits_for(&e, true), std::time::Duration::from_secs(60));
        super::drop_scene(e);
    }

    /// What a scene compiles to, list by list, as `examples/scene-fingerprint.rs` reads it.
    fn compiled(s: &crate::scene::Scene) -> String {
        format!(
            "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
            s.props, s.instrs, s.behaviors, s.prop_aliases, s.zones, s.zblocks, s.zone_springs, s.texts, s.facts, s.rules, s.models, s.spans, s.pages
        )
    }

    const ROWS: &str = "scene Rows {
    surface { size: 320, 320 }
    model said max 100 { id: number; h: number; text: text }
    model dots max 80 { x: number }
    model few max 30 { x: number }
    column chat { at: 10, 10; view: 300, 300; gap: 4; stick: end; keep: visible
        box head { size: 300, 40; color: #5a4033 }
        for m in said key m.id {
            column bub { padding: 8; corner: 10; fill: #33405a
                text m.text { width: 280; size: 12; color: #ffffff }
                group { size: 280, 24
                    zone box hit { from: 0, 0; size: 280, 24; label: m.text }
                }
            }
        }
        box foot { size: 300, 20; color: #335a40 }
    }
    for d in dots {
        ellipse { at: d.x, 5; radius: 2; color: #ffffff }
    }
    for f in few {
        ellipse { at: f.x, 9; radius: 2; color: #ffffff }
    }
}
";

    /// A `for` over a big model makes the rows its list reached (`language::rows`), and
    /// read with all of them it is the scene read as before, list by list.
    #[test]
    fn a_big_list_makes_its_first_rows_and_all_of_them_when_asked() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-rows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rows.plm");
        std::fs::write(&path, ROWS).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (lazy, _) = super::read_file(&path).unwrap();
        let (all, _) = crate::language::read_file(&path).unwrap();
        assert_eq!(lazy.rows.path, path);
        let cut: Vec<(&str, usize, usize)> = lazy.rows.cut.iter().map(|r| (r.model.as_str(), r.made, r.capacity)).collect();
        let first = crate::language::rows::FIRST;
        assert_eq!(cut, vec![("said", first, 100), ("dots", first, 80)]);
        assert!(lazy.instrs.len() < all.instrs.len() && lazy.zones.len() < all.zones.len() && lazy.props.len() < all.props.len());
        // Facts and texts are the model's, every record of it: the logic sees no change.
        assert_eq!(format!("{:?}{:?}", lazy.facts, lazy.texts), format!("{:?}{:?}", all.facts, all.texts));
        // The rows made are named as before.
        let ids: std::collections::HashSet<&str> = all.zones.iter().map(|z| z.id).collect();
        assert!(lazy.zones.iter().all(|z| ids.contains(z.id)));
        assert!(lazy.zones.iter().any(|z| z.id == format!("hit#m{}", first - 1)) && !lazy.zones.iter().any(|z| z.id == format!("hit#m{first}")));
        // Asked for all of them: the same scene as read with no limit.
        crate::language::rows::want(&path, "said", 100);
        crate::language::rows::want(&path, "dots", 80);
        let (grown, _) = super::read_file(&path).unwrap();
        // (Still noted, all of them made: so that they can be let go.)
        assert!(grown.rows.cut.iter().all(|r| r.made == r.capacity));
        assert!(compiled(&grown) == compiled(&all), "read with all its rows, the scene is not the one read as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A colour no file gives a meaning to, in a row of a big list, is said after one reading: not
    /// read again with every branch and every row (three times as slow, the rows of every list in
    /// memory), as a name that nothing declares already was. The message is the same.
    #[test]
    fn an_unknown_colour_in_a_row_is_said_after_one_reading() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-colour-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scene = |colour: &str| {
            format!(
                "scene Rows {{
    surface {{ size: 320, 320 }}
    let ink = #ffffff
    model said max 64 {{ id: number; on: bool; text: text }}
    column chat {{ at: 10, 10; view: 300, 300; gap: 4
        for m in said key m.id {{
            column bub {{ padding: 8; fill: #33405a
                text m.text {{ width: 280; size: 12; color: {colour} }}
                box mark {{ size: 10, 10; show: m.on; color: ink }}
            }}
        }}
    }}
}}
"
            )
        };
        let (bad, good) = (dir.join("bad.plm"), dir.join("good.plm"));
        std::fs::write(&bad, scene("nope_ink")).unwrap();
        std::fs::write(&good, scene("ink")).unwrap();
        let (bad, good) = (bad.to_str().unwrap().to_owned(), good.to_str().unwrap().to_owned());
        let before = crate::language::reads();
        let said = super::read_file(&bad).err().expect("an unknown colour does not read");
        assert_eq!(crate::language::reads() - before, 1, "an unknown colour was read again: {said}");
        assert!(said.contains("expected a colour here") && said.contains("nope_ink") && said.contains("bad.plm:8:"), "{said}");
        assert!(said.ends_with("one error"), "{said}");
        // The scene that has it reads, and its colour declared in a row's branch is a name that could be.
        assert!(super::read_file(&good).is_ok());
        assert!(crate::language::could_be_declared(&bad, "ink") && !crate::language::could_be_declared(&bad, "nope_ink"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_light_list_is_whole_from_the_start_and_a_heavy_one_is_not() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-rows-light-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("light.plm");
        let heavy: String = (0..40).map(|k| format!("box {{ from: {k}, 0; size: 4, 4; color: #ffffff }}\n")).collect();
        std::fs::write(
            &path,
            format!("language 0.14\nscene L {{ surface {{ size: 100, 100 }}\nmodel names max 128 {{ t: text }}\nmodel cards max 128 {{ t: text }}\ncolumn {{ at: 0, 0\nfor n in names {{ group {{ size: 90, 20\ntext n.t {{ at: 0, 0; size: 10; color: #ffffff }} }} }} }}\ncolumn {{ at: 0, 0\nfor c in cards {{ group {{ size: 90, 20\n{heavy} }} }} }} }}"),
        )
        .unwrap();
        crate::language::rows::LIGHT_ON.with(|l| l.set(true));
        let (scene, _) = super::read_file(path.to_str().unwrap()).unwrap();
        crate::language::rows::LIGHT_ON.with(|l| l.set(false));
        let cut: Vec<(&str, usize, usize)> = scene.rows.cut.iter().map(|r| (r.model.as_str(), r.made, r.capacity)).collect();
        assert_eq!(cut, vec![("cards", crate::language::rows::FIRST, 128)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One reading with more rows at a time (`GROWING`): the tests that grow take turns.
    static GROWING_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const INNER: &str = "scene Inner {
    surface { size: 320, 320 }
    model said max 100 { id: number; text: text
        list opts max 12 { t: text; on: bool }
        list qr max 16 { k: text; v: text }
        list pics max 3 { name: text } }
    model menu max 8 { label: text; list children max 6 depth 2 }
    column chat { at: 10, 10; view: 300, 300; gap: 4; stick: end
        for m in said key m.id {
            column bub { padding: 8; gap: 4
                text m.text { width: 280; size: 12; color: #ffffff }
                row { gap: 4; show: m.opts.count > 0
                    for o in m.opts {
                        group { size: 40, 20
                            zone box ob { from: 0, 0; size: 40, 20; label: o.t }
                            box { from: 0, 0; size: 40, 20; color: if(o.on, #ffffff, #333333) }
                        }
                    }
                }
                for r in m.qr {
                    text \"{r.k}: {r.v}\" { width: 280; size: 11; color: #ffffff }
                }
                row { gap: 4
                    for a in m.pics {
                        text a.name { size: 10; color: #ffffff }
                    }
                }
            }
        }
    }
    column tree { at: 10, 10; gap: 2
        for a in menu {
            text a.label { size: 12; color: #ffffff }
            for b in a.children {
                text b.label { size: 11; color: #ffffff }
                for c in b.children {
                    group { size: 100, 12
                        zone box leaf { from: 0, 0; size: 100, 12; label: c.label }
                    }
                }
            }
        }
    }
}
";

    /// A list inside the records of a big model makes its first rows in every record, a tree's
    /// deepest level too, and read with all of them it is the scene read as before.
    #[test]
    fn a_list_in_a_record_makes_its_first_rows_in_every_record_and_all_when_asked() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-rows-inner-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inner.plm");
        std::fs::write(&path, INNER).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (lazy, _) = super::read_file(&path).unwrap();
        let (all, _) = crate::language::read_file(&path).unwrap();
        let first = crate::language::rows::FIRST;
        let inner = crate::language::rows::INNER_FIRST;
        let mut cut: Vec<(&str, usize, usize, usize)> = Vec::new();
        for r in &lazy.rows.cut {
            match cut.iter_mut().find(|c| c.0 == r.asked) {
                Some(c) => c.3 += 1,
                None => cut.push((r.asked.as_str(), r.made, r.capacity, 1)),
            }
        }
        // The model's own rows; each record's `opts` and `qr`, all 100 of them (`pics`, of 3, whole);
        // the tree's deepest level (8 × 6 × 6 records), not the one above (8 × 6).
        cut.sort();
        assert_eq!(cut, vec![("menu.*.children.*.children", inner, 6, 48), ("said", first, 100, 1), ("said.*.opts", inner, 12, 100), ("said.*.qr", inner, 16, 100)]);
        assert_eq!(lazy.rows.lists.len(), lazy.rows.cut.len());
        assert_eq!(lazy.rows.cut[lazy.rows.lists["said.7.opts"]].model, "said.7.opts");
        let zones = |s: &crate::scene::Scene, z: &str| s.zones.iter().filter(|x| x.id.starts_with(z)).count();
        assert_eq!((zones(&lazy, "ob#"), zones(&all, "ob#")), (first * inner, 100 * 12));
        assert_eq!((zones(&lazy, "leaf#"), zones(&all, "leaf#")), (8 * 6 * inner, 8 * 6 * 6));
        // Facts and texts are every record's, `count` and `total` of every list included.
        assert_eq!(format!("{:?}{:?}", lazy.facts, lazy.texts), format!("{:?}{:?}", all.facts, all.texts));
        assert!(lazy.facts.iter().any(|f| f.0 == "said.99.qr.15.k") || lazy.texts.iter().any(|t| t.0 == "said.99.qr.15.k"));
        assert!(lazy.facts.iter().any(|f| f.0 == "said.99.opts.total") && lazy.facts.iter().any(|f| f.0 == "menu.7.children.5.children.count"));
        // Asked for all of them: the same scene as read with no limit.
        for (model, rows) in [("said", 100), ("said.*.opts", 12), ("said.*.qr", 16), ("menu.*.children.*.children", 6)] {
            crate::language::rows::want(&path, model, rows);
        }
        let (grown, _) = super::read_file(&path).unwrap();
        // (Still noted, all of them made: so that they can be let go.)
        assert!(grown.rows.cut.iter().all(|r| r.made == r.capacity));
        assert!(compiled(&grown) == compiled(&all), "read with all its rows, the scene is not the one read as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One record's list past its first rows brings the scene again with more in every record;
    /// the model's own rows stay as they were.
    #[test]
    fn a_list_in_a_record_past_its_rows_brings_the_scene_again_with_more() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let _turn = GROWING_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("pleamar-rows-inner-grow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inner-grow.plm");
        std::fs::write(&path, INNER).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (lazy, _) = super::read_file(&path).unwrap();
        let inner = crate::language::rows::INNER_FIRST;
        let mut facts: Vec<f32> = lazy.facts.iter().map(|f| f.1).collect();
        let count = |list: &str| lazy.rows.cut[lazy.rows.lists[list]].count.0 as usize;
        let (to_render, from_rows) = std::sync::mpsc::channel();
        let (to_logic, logic) = std::sync::mpsc::channel();
        // Within the rows made: nothing.
        facts[count("said.5.opts")] = inner as f32;
        facts[count("menu.2.children.1.children")] = inner as f32;
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(300)).is_err());
        // Record 5 has seven options, and a leaf of the tree six children.
        facts[count("said.5.opts")] = 7.0;
        facts[count("menu.2.children.1.children")] = 6.0;
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        let grown = match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => e,
            _ => panic!("no scene with more rows came"),
        };
        assert!(matches!(logic.recv_timeout(std::time::Duration::from_secs(5)), Ok(crate::scene::Event::NewScene(..))));
        let made = |asked: &str| grown.rows.cut.iter().find(|r| r.asked == asked).map(|r| r.made);
        assert_eq!(made("said"), Some(crate::language::rows::FIRST));
        assert_eq!(made("said.*.opts"), Some(crate::language::rows::grown_inner(inner, 7, 12)));
        assert_eq!(made("said.*.qr"), Some(inner));
        // The tree's level has all six now (still noted, so that they can be let go).
        assert_eq!(made("menu.*.children.*.children"), Some(6));
        assert_eq!(grown.zones.iter().filter(|z| z.id.starts_with("leaf#")).count(), 8 * 6 * 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list that goes past its rows asks for the scene again, with room to grow, and it comes
    /// as a saved one does, with its facts and texts as they were named.
    #[test]
    fn a_list_past_its_rows_brings_the_scene_again_with_more() {
        crate::lazy::ROWS_OFF.with(|o| o.set(true));
        let _turn = GROWING_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("pleamar-rows-grow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("grow.plm");
        std::fs::write(&path, ROWS).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (lazy, _) = super::read_file(&path).unwrap();
        let first = crate::language::rows::FIRST;
        let mut facts: Vec<f32> = lazy.facts.iter().map(|f| f.1).collect();
        let (to_render, from_rows) = std::sync::mpsc::channel();
        let (to_logic, logic) = std::sync::mpsc::channel();
        // Not near their end yet: nothing.
        let near = (first * 7).div_ceil(8);
        facts[lazy.rows.cut[0].count.0 as usize] = (near - 1) as f32;
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(300)).is_err());
        // Near their end (seven eighths): read again with more before it goes past them.
        facts[lazy.rows.cut[0].count.0 as usize] = near as f32;
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        let grown = match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => e,
            _ => panic!("no scene with more rows came"),
        };
        assert!(matches!(logic.recv_timeout(std::time::Duration::from_secs(5)), Ok(crate::scene::Event::NewScene(..))));
        assert!(grown.rows.grown);
        let made: Vec<(&str, usize)> = grown.rows.cut.iter().map(|r| (r.model.as_str(), r.made)).collect();
        // `said` (100 records) grew by a step that is most of it: all of it, so it is no longer cut.
        assert_eq!(crate::language::rows::grown(first, near, 100), 100);
        assert_eq!(made, vec![("said", 100), ("dots", first)]);
        assert_eq!(grown.zones.iter().filter(|z| z.id.starts_with("hit#")).count(), 100);
        // Asked once: the same facts again ask for nothing more.
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list that has stayed well under its rows for `PLEAMAR_LET_GO_ROWS_SECS` is read again with
    /// fewer (`rows::shrunk`), and what is asked for of it goes back: a save makes as few.
    #[test]
    fn a_list_well_under_its_rows_for_a_while_is_read_again_with_fewer() {
        let _turn = GROWING_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("pleamar-rows-shrink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shrink.plm");
        std::fs::write(&path, WINDOWED.replace("max 200", "max 400")).unwrap();
        let path = path.to_str().unwrap().to_owned();
        crate::language::rows::want(&path, "feed", 192);
        let (big, _) = super::read_file(&path).unwrap();
        assert_eq!(big.rows.cut[0].made, 192);
        let mut facts: Vec<f32> = big.facts.iter().map(|f| f.1).collect();
        facts[big.rows.cut[0].count.0 as usize] = 30.0;
        let (to_render, from_rows) = std::sync::mpsc::channel();
        let (to_logic, _logic) = std::sync::mpsc::channel();
        let mut st = super::LetGo::default();
        let wait = crate::language::rows::rows_wait();
        // The first time it is seen so: only a time to look again, `rows_wait` on.
        let wake = super::let_go_and_grow(&big, &|r| facts[r.count.0 as usize] as usize, &|_| false, &|_| false, true, &mut st, &to_render, &to_logic);
        assert!(wake.is_some_and(|w| w > crate::clock::now() + std::time::Duration::from_secs_f32(wait * 0.9)));
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(200)).is_err());
        // Past it (the time it was first seen moved back), but something held: not yet.
        for v in st.low.values_mut() {
            *v -= std::time::Duration::from_secs_f32(wait + 1.0);
        }
        let _ = super::let_go_and_grow(&big, &|r| facts[r.count.0 as usize] as usize, &|_| false, &|_| false, false, &mut st, &to_render, &to_logic);
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(200)).is_err());
        // Nothing held: read again with the first rows, and asked for no more than them.
        let _ = super::let_go_and_grow(&big, &|r| facts[r.count.0 as usize] as usize, &|_| false, &|_| false, true, &mut st, &to_render, &to_logic);
        let fewer = match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => e,
            _ => panic!("no scene with fewer rows came"),
        };
        assert!(fewer.rows.grown);
        assert_eq!(fewer.rows.cut[0].made, crate::language::rows::FIRST);
        assert_eq!(crate::language::rows::wanted(&path, "feed"), 0);
        assert!(fewer.instrs.len() < big.instrs.len() && fewer.zones.len() < big.zones.len());
        assert_eq!(format!("{:?}{:?}", fewer.facts, fewer.texts), format!("{:?}{:?}", big.facts, big.texts));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const PAGED: &str = "scene Paged {
    surface { size: 320, 320 }
    fact panel = 0
    fact deep_on = false
    box { from: 0, 0; size: 320, 320; color: #000000 }
    zone box open { from: 0, 0; size: 40, 40 }
    on press open { panel = 1 }
    group { move: 10, 50
        include \"settings.plm\" while panel == 1 keep 2s
    }
    include \"top.plm\" while panel == 2
    group { include \"deep.plm\" while deep_on }
}
";
    const SETTINGS: &str = "part Settings {
    fact st_dark = false
    model st_rows max 8 { name: text; on: bool }
    text st_title = \"Ajustes\"
    event st_save ->
    prop st_slide = 0 ~200ms
    let st_w = 200
    column st { at: 0, 0; gap: 4
        for r in st_rows {
            group { size: st_w, 20
                zone box st_row { from: 0, 0; size: st_w, 20; color: if(r.on, #ff0000, #3050a0) }
                on press st_row { st_dark = true; emit st_save }
            }
        }
    }
    text st_title { at: 0, 200; size: 12; color: #ffffff }
}
";
    const TOP: &str = "part Top {
    measure top_m
    prop top_x = 0 ~300ms
    box top_m { at: top_x, 0; size: 50, 50; color: #00ff00 }
}
";
    const DEEP: &str = "part Deep {
    group {
        fact deep_inner = false
        box { from: 0, 0; size: 10, 10; color: if(deep_inner, #ffffff, #000000) }
    }
}
";

    /// A page (`include … while`) whose condition does not hold is left out of a reading from a
    /// file: only its boundary is read (facts, models, live texts, events), and the scene with it
    /// asked for is the scene read as before. One that declares a fact below its own level is made.
    #[test]
    fn a_closed_page_is_left_out_and_made_when_asked() {
        let dir = std::env::temp_dir().join(format!("pleamar-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (f, t) in [("paged.plm", PAGED), ("settings.plm", SETTINGS), ("top.plm", TOP), ("deep.plm", DEEP)] {
            std::fs::write(dir.join(f), t).unwrap();
        }
        let path = dir.join("paged.plm").to_str().unwrap().to_owned();
        let (all, _) = crate::language::read_file(&path).unwrap();
        let (lazy, _) = super::read_file(&path).unwrap();
        assert_eq!(lazy.rows.path, path);
        let pages: Vec<(&str, bool, bool)> = lazy.pages.iter().map(|p| (p.file.as_str(), p.leavable, p.out)).collect();
        assert_eq!(pages, vec![("settings.plm", true, true), ("top.plm", true, true), ("deep.plm", false, false)]);
        assert!(lazy.instrs.len() < all.instrs.len() && lazy.zones.len() < all.zones.len() && lazy.rules.len() < all.rules.len());
        // Its boundary is the scene's, as before: the logic and `--say` see no change.
        assert_eq!(format!("{:?}{:?}{:?}", lazy.facts, lazy.texts, lazy.models), format!("{:?}{:?}{:?}", all.facts, all.texts, all.models));
        assert!(!lazy.zones.iter().any(|z| z.id.starts_with("st_row")) && all.zones.iter().any(|z| z.id.starts_with("st_row")));
        // Asked for, each page is made; both, the scene read as before.
        crate::language::rows::want_page(&path, 0, true);
        let (one, _) = super::read_file(&path).unwrap();
        assert!(!one.pages[0].out && one.pages[1].out && one.zones.iter().any(|z| z.id.starts_with("st_row")));
        crate::language::rows::want_page(&path, 1, true);
        let (both, _) = super::read_file(&path).unwrap();
        assert!(compiled(&both) == compiled(&all), "read with its pages made, the scene is not the one read as before");
        // The window: page 0 not holding, made, past its `keep` and a second: let go (read again without).
        let (to_render, from_rows) = std::sync::mpsc::channel();
        let (to_logic, _logic) = std::sync::mpsc::channel();
        let facts: Vec<f32> = both.facts.iter().map(|f| f.1).collect();
        let mut st = super::LetGo::default();
        let holds = |p: &crate::scene::Page| p.def == 1;
        let wake = super::let_go_and_grow(&both, &|_| 0, &holds, &|_| false, true, &mut st, &to_render, &to_logic);
        assert!(wake.is_some());
        assert!(from_rows.recv_timeout(std::time::Duration::from_millis(200)).is_err());
        for v in st.page_made.values_mut() {
            v.0 -= std::time::Duration::from_secs(5);
            if let Some(c) = v.1.as_mut() {
                *c -= std::time::Duration::from_secs(5);
            }
        }
        let _ = super::let_go_and_grow(&both, &|_| 0, &holds, &|_| false, true, &mut st, &to_render, &to_logic);
        let back = match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => e,
            _ => panic!("the page was not let go"),
        };
        assert!(back.pages[0].out && !back.pages[1].out);
        let _ = facts;
        // And it opens again: its condition holds, it is asked for at once.
        let opens = |p: &crate::scene::Page| p.def == 0 || p.def == 1;
        let _ = super::let_go_and_grow(&back, &|_| 0, &opens, &|_| false, false, &mut st, &to_render, &to_logic);
        match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => assert!(!e.pages[0].out),
            _ => panic!("the page was not made again"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    const BRANCHED: &str = "scene Branched {
    surface { size: 320, 320 }
    model said max 20 { id: number; n: number; big: number; text: text }
    model inner max 60 { v: number }
    column chat { at: 10, 10; view: 300, 300; gap: 2; stick: end
        for m in said key m.id {
            column bub { padding: 4; fill: #33405a; show: m.big == 0
                text m.text { width: 280; size: 12; color: #ffffff }
            }
            column heavy { gap: 1; show: m.big == 1
                for i in inner {
                    group { size: 22, 6
                        box { from: 0, 0; size: 22, 6; color: #ff0000 }
                        zone box cell { from: 0, 0; size: 22, 6 }
                        box { from: 2, 2; size: 18, 2; color: if(cell.hover, #ffffff, #202020) }
                        box { from: 0, 5; size: 22, 1; color: #303030 }
                    }
                }
            }
            group { size: 30, 10; show: m.big == 2
                box { from: 0, 0; size: 30, 10; color: #00ff00 }
            }
        }
    }
}
";

    /// A heavy child of a row whose `show:` reads only its record and does not hold for a record as
    /// written is made only in the rows asked for; asked for in every row, the scene is the one read
    /// as before. Something outside naming it makes every branch; `--check`'s reading makes each once.
    #[test]
    fn a_rows_branch_is_made_only_in_the_rows_asked_for() {
        crate::language::rows::REREAD_HERE.with(|r| r.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-branch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("branch.plm");
        std::fs::write(&path, BRANCHED).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (all, _) = crate::language::read_file(&path).unwrap();
        let (lazy, _) = super::read_file(&path).unwrap();
        assert_eq!(lazy.rows.path, path);
        // One branch a row (the bubble shows for a record as written, the small group weighs little).
        assert_eq!(lazy.rows.branches.len(), 20);
        assert!(lazy.rows.branches.iter().all(|b| !b.made && b.key.starts_with("branch:said:")));
        assert!(lazy.instrs.len() * 4 < all.instrs.len() && lazy.zones.len() < all.zones.len());
        assert_eq!(format!("{:?}{:?}", lazy.facts, lazy.texts), format!("{:?}{:?}", all.facts, all.texts));
        assert!(!lazy.zones.iter().any(|z| z.id.starts_with("cell")));
        // Row 3's asked for: made there only, its zones named as in the whole scene.
        let k3 = lazy.rows.branches[3].key.clone();
        crate::language::rows::want_branch(&path, &k3, true);
        let (one, _) = super::read_file(&path).unwrap();
        assert!(one.rows.branches[3].made && one.rows.branches.iter().filter(|b| b.made).count() == 1);
        let ids: std::collections::HashSet<&str> = all.zones.iter().map(|z| z.id).collect();
        assert!(one.zones.iter().any(|z| z.id.starts_with("cell") && z.id.contains("#m3")) && one.zones.iter().all(|z| ids.contains(z.id)));
        // Every one asked for: the scene read as before.
        for b in &lazy.rows.branches {
            crate::language::rows::want_branch(&path, &b.key, true);
        }
        let (every, _) = super::read_file(&path).unwrap();
        assert!(compiled(&every) == compiled(&all), "read with every branch, the scene is not the one read as before");
        // Let go: asked for no more, none made.
        crate::language::rows::forget_branches_but(&path, &|_| false);
        let (none, _) = super::read_file(&path).unwrap();
        assert!(none.rows.branches.iter().all(|b| !b.made));
        // What `--check` reads: each branch once.
        let w = crate::language::rows::everything_once(&path);
        let (once, _) = crate::language::rows::as_if(&path, w, || crate::language::rows::reading(&path, || crate::language::read_file(&path)).0).unwrap();
        assert_eq!(once.rows.branches.iter().filter(|b| b.made).count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As ola's chat writes them: the branches deeper in the row's own layout, one of them named by
    /// something beside it in the row (a card's `of_d_appr.height`). That one is made in every row,
    /// and only it: the other stays out.
    #[test]
    fn a_rows_branch_deeper_in_it_and_one_named_from_outside() {
        crate::language::rows::REREAD_HERE.with(|r| r.set(true));
        let dir = std::env::temp_dir().join(format!("pleamar-branch-deep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let heavy = |name: &str, n: u32| {
            format!(
                "                column {name} {{ gap: 1; show: m.big == {n}\n                    for i in inner {{\n                        group {{ size: 22, 6\n                            box {{ from: 0, 0; size: 22, 6; color: #ff0000 }}\n                            zone box cell{n} {{ from: 0, 0; size: 22, 6 }}\n                            box {{ from: 2, 2; size: 18, 2; color: if(cell{n}.hover, #ffffff, #202020) }}\n                            box {{ from: 0, 5; size: 22, 1; color: #303030 }}\n                        }}\n                    }}\n                }}\n"
            )
        };
        let scene = format!(
            "scene Deep {{\n    surface {{ size: 320, 320 }}\n    model said max 20 {{ id: number; big: number }}\n    model inner max 60 {{ v: number }}\n    column chat {{ at: 10, 10; view: 300, 300; gap: 2\n        for m in said key m.id {{\n            column {{ gap: 2\n                group {{ size: 300, 10\n                    box {{ from: 0, 0; size: 300, 10; color: #3050a0 }}\n                }}\n{}{}                group {{ size: 300, max(1, one.height * 0)\n                    box {{ from: 0, 0; size: 300, 1; color: #ffffff }}\n                }}\n            }}\n        }}\n    }}\n}}\n",
            heavy("one", 1),
            heavy("two", 2)
        );
        let path = dir.join("deep.plm");
        std::fs::write(&path, &scene).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (all, _) = crate::language::read_file(&path).unwrap();
        let (lazy, _) = super::read_file(&path).unwrap();
        // Only `two` is a branch now: `one` is named beside it, and made in every row.
        assert_eq!(lazy.rows.branches.len(), 20, "{:?}", lazy.rows.branches.iter().map(|b| &b.key).collect::<Vec<_>>());
        assert!(lazy.rows.branches.iter().all(|b| !b.made));
        assert_eq!(lazy.zones.iter().filter(|z| z.id.starts_with("cell1")).count(), all.zones.iter().filter(|z| z.id.starts_with("cell1")).count());
        assert!(!lazy.zones.iter().any(|z| z.id.starts_with("cell2")) && all.zones.iter().any(|z| z.id.starts_with("cell2")));
        for b in &lazy.rows.branches {
            crate::language::rows::want_branch(&path, &b.key, true);
        }
        let (every, _) = super::read_file(&path).unwrap();
        assert!(compiled(&every) == compiled(&all), "read with every branch, the scene is not the one read as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const WINDOWED: &str = "scene Windowed {
    surface { size: 320, 320 }
    model feed max 200 { title: text; on: bool }
    column list { at: 10, 10; view: 300, 300; gap: 4
        for r in feed {
            group { size: 300, 40
                box { from: 0, 0; size: 300, 40; color: if(r.on, #5a4033, #33405a) }
                zone box tap { from: 0, 0; size: 300, 40; label: r.title }
                text r.title { at: 8, 20; anchor: left center; size: 12; color: #ffffff }
                on press tap { r.on = r.on == false }
            }
        }
    }
}
";

    /// A window the layout works out (`view:`, a `for` with no `key` and no `from`) makes the
    /// rows its list reached too: the copies past the slice the logic sent are not there
    /// either, and its zones and rules wait for them. Asked for all, the scene read as before.
    #[test]
    fn a_window_the_layout_works_out_makes_its_first_rows_and_grows() {
        let _turn = GROWING_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("pleamar-rows-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.plm");
        std::fs::write(&path, WINDOWED).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let (lazy, _) = super::read_file(&path).unwrap();
        let (all, _) = crate::language::read_file(&path).unwrap();
        let first = crate::language::rows::FIRST;
        let cut: Vec<(&str, usize, usize)> = lazy.rows.cut.iter().map(|r| (r.model.as_str(), r.made, r.capacity)).collect();
        assert_eq!(cut, vec![("feed", first, 200)]);
        assert_eq!(lazy.zones.len(), all.zones.len() - (200 - first));
        assert!(lazy.rules.len() < all.rules.len() && lazy.instrs.len() < all.instrs.len());
        assert_eq!(format!("{:?}{:?}", lazy.facts, lazy.texts), format!("{:?}{:?}", all.facts, all.texts));
        let ids: std::collections::HashSet<&str> = all.zones.iter().map(|z| z.id).collect();
        assert!(lazy.zones.iter().all(|z| ids.contains(z.id)));
        // Past its rows: read again with more.
        let mut facts: Vec<f32> = lazy.facts.iter().map(|f| f.1).collect();
        let (to_render, from_rows) = std::sync::mpsc::channel();
        let (to_logic, _logic) = std::sync::mpsc::channel();
        facts[lazy.rows.cut[0].count.0 as usize] = (first + 1) as f32;
        super::grow_rows(&lazy, &|r| facts[r.count.0 as usize] as usize, &to_render, &to_logic);
        let grown = match from_rows.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(crate::scene::ToRender::Scene(e)) => e,
            _ => panic!("no scene with more rows came"),
        };
        assert_eq!(grown.rows.cut.iter().map(|r| r.made).collect::<Vec<_>>(), vec![crate::language::rows::grown(first, first + 1, 200)]);
        // Asked for all of them: the same scene as read with no limit.
        crate::language::rows::want(&path, "feed", 200);
        let (whole, _) = super::read_file(&path).unwrap();
        assert!(whole.rows.cut.iter().all(|r| r.made == r.capacity));
        assert!(compiled(&whole) == compiled(&all), "read with all its rows, the scene is not the one read as before");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
