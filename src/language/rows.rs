//! The rows a `for` over a big model makes are the ones its list has reached (`docs/design-rows-made.md`).
//!
//! `model said max 160` with a `for m in said` that draws a chat: every row was read and kept,
//! 160 of them, while a chat shows forty. A scene read from a file now makes the first
//! `FIRST` rows of such a `for` (a model of more than `CUT_ABOVE` records), and says so in
//! `Scene::rows`. When the list goes past what was made (its `count`), the render asks for the
//! scene to be read again with more rows (`from_file::grow_rows`), and it is put in place as a
//! saved scene is: what has a name (properties, facts, texts, zones) carries on. Rows made are
//! never let go: a list that was long once is ready to be long again.
//!
//! The scene is read again when a list reaches seven eighths of its rows (`near_its_end`), not
//! when it goes past them, and by big steps (`grown`): a big scene takes seconds to read (ola's,
//! 1.3–6 s), and growing ahead its new rows are there before the list needs them. Meanwhile
//! nothing waits: what is said of the list goes in as it comes, the rows made take it at once,
//! and the records past them (whose facts and texts are already the model's) are drawn when the
//! scene with more arrives.
//!
//! A scene made with fewer rows is the same scene while its lists do not go past them: a row
//! past `count` is not there (`show`, its zones and its rules asleep), so it was only memory.
//! `PLEAMAR_ROWS=all` makes every row, as before (the same compiled scene: what
//! `examples/scene-fingerprint.rs` compares); `PLEAMAR_ROWS=N` makes N at first.
//!
//! A list inside a record (`list opts max 12` in `model said max 160`) is the same, once per
//! record: a `for o in m.opts` makes the first `INNER_FIRST` rows of it in every record, when
//! the model holds more than `CUT_ABOVE` records of that list (160 × 12). Its rows are asked
//! for by the list in every record (`said.*.opts`), not record by record: a record's rows are
//! read once or twice and stamped onto the others (`stamp`), so every record makes as many.
//! When one record's list goes past them, every record's grows (`grown_inner`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Mutex;

/// Rows made at first, of a `for` over a model of more than `CUT_ABOVE` records.
pub const FIRST: usize = 48;
/// A model of this many records or fewer always has all its rows made: it is not worth a second reading.
pub const CUT_ABOVE: usize = 64;
/// Rows made at first of a list inside a record, in every record (when the model holds more than
/// `CUT_ABOVE` records of it): most records' lists are empty or short.
pub const INNER_FIRST: usize = 4;

/// What a reading of a scene may make, while it is read on this thread.
struct Limits {
    first: usize,
    /// Rows already asked for, by model (the most its list reached).
    wanted: HashMap<String, usize>,
}

thread_local! {
    static LIMITS: RefCell<Option<Limits>> = const { RefCell::new(None) };
    /// Whether a `for` of this reading made fewer rows than its model holds, or a page was left out.
    static CUT: Cell<bool> = const { Cell::new(false) };
    /// Whether a page was left out of this reading.
    static PAGES_OUT: Cell<bool> = const { Cell::new(false) };
    /// Whether a row's branch was left out of this reading.
    static BRANCHES_OUT: Cell<bool> = const { Cell::new(false) };
    /// The places of the branches left out by this reading, with the names written in them: what a
    /// mistake of a reading with them out may be about (`branch_sites_naming`).
    static LEFT_SITES: RefCell<HashMap<String, Vec<String>>> = RefCell::new(HashMap::new());
    /// Asked for every branch once (`BRANCH_ONCE`): the places of those made already.
    static ONCE_MADE: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
}

/// The rows asked for so far, by the scene's path: a scene read again (saved, or grown) makes
/// as many as the last one, so a list does not lose its rows with a save.
static WANTED: Mutex<Option<HashMap<String, HashMap<String, usize>>>> = Mutex::new(None);

thread_local! {
    /// What a reading on this thread is asked to make instead of `WANTED` (`as_if`): the scene's
    /// path and its rows and pages.
    static AS_IF: RefCell<Option<(String, HashMap<String, usize>)>> = const { RefCell::new(None) };
}

/// What the readings of the scene at `path` are asked to make (`WANTED`, or `as_if` on this thread),
/// looked at or changed by `f`.
fn asked_for<R>(path: &str, f: impl FnOnce(&mut HashMap<String, usize>) -> R) -> R {
    let mut f = Some(f);
    let r = AS_IF.with(|a| match a.borrow_mut().as_mut() {
        Some((p, m)) if p == path => Some((f.take().unwrap())(m)),
        _ => None,
    });
    match r {
        Some(r) => r,
        None => {
            let mut w = WANTED.lock().unwrap();
            let m = w.get_or_insert_with(HashMap::new).entry(path.to_owned()).or_default();
            if let_go_branches() {
                load_sites(path, m);
            }
            (f.take().unwrap())(m)
        }
    }
}

/// What the scene at `path` is asked to make now (its rows and pages), to read it as if asked for
/// something else (`as_if`).
pub fn asked_now(path: &str) -> HashMap<String, usize> {
    asked_for(path, |w| w.clone())
}

/// `read`, on this thread, as if the scene at `path` were asked to make `wanted` (a reading ahead,
/// `from_file::read_ahead`): what it asks for meanwhile does not change what the window's are.
pub fn as_if<T>(path: &str, wanted: HashMap<String, usize>, read: impl FnOnce() -> T) -> T {
    AS_IF.with(|a| *a.borrow_mut() = Some((path.to_owned(), wanted)));
    let r = read();
    AS_IF.with(|a| *a.borrow_mut() = None);
    r
}

/// Whether a reading on this thread is asked for something else (`as_if`): it has to stay on it.
pub fn as_if_here() -> bool {
    AS_IF.with(|a| a.borrow().is_some())
}

/// The same with page `def` made too.
pub fn with_page(mut wanted: HashMap<String, usize>, def: usize) -> HashMap<String, usize> {
    wanted.insert(page_key(def), 1);
    wanted
}

/// `PLEAMAR_ROWS`: `all`, every row (None); a number, as many at first; otherwise `FIRST`.
fn first() -> Option<usize> {
    match std::env::var("PLEAMAR_ROWS") {
        Ok(v) if v.trim() == "all" => None,
        Ok(v) => Some(v.trim().parse::<usize>().ok().filter(|n| *n > 0).unwrap_or(FIRST)),
        Err(_) => Some(FIRST),
    }
}

/// Reads with rows made as they are needed: `read` is a reading of the scene at `path`.
/// The second value says whether some `for` made fewer rows than its model holds.
pub fn reading<T>(path: &str, read: impl FnOnce() -> T) -> (T, bool) {
    let Some(first) = first() else { return (read(), false) };
    let wanted = asked_for(path, |w| w.clone());
    if wanted.contains_key(ALL) {
        return (read(), false);
    }
    LIMITS.with(|l| *l.borrow_mut() = Some(Limits { first, wanted }));
    CUT.with(|c| c.set(false));
    PAGES_OUT.with(|c| c.set(false));
    BRANCHES_OUT.with(|c| c.set(false));
    ONCE_MADE.with(|o| o.borrow_mut().clear());
    LEFT_SITES.with(|o| o.borrow_mut().clear());
    let r = read();
    LIMITS.with(|l| *l.borrow_mut() = None);
    (r, CUT.with(Cell::get))
}

/// `f` as a reading of its own, outside the one going on on this thread (a unit compiled alone
/// while its host is read): no rows cut, no pages or branches left out, nothing of the host's
/// reading seen or changed; the host's reading as it was afterwards.
pub(crate) fn outside<T>(f: impl FnOnce() -> T) -> T {
    let limits = LIMITS.with(|l| l.borrow_mut().take());
    let cut = CUT.with(|c| c.replace(false));
    let pages = PAGES_OUT.with(|c| c.replace(false));
    let branches = BRANCHES_OUT.with(|c| c.replace(false));
    let left = LEFT_SITES.with(|o| std::mem::take(&mut *o.borrow_mut()));
    let once = ONCE_MADE.with(|o| std::mem::take(&mut *o.borrow_mut()));
    let as_if = AS_IF.with(|a| a.borrow_mut().take());
    let r = f();
    LIMITS.with(|l| *l.borrow_mut() = limits);
    CUT.with(|c| c.set(cut));
    PAGES_OUT.with(|c| c.set(pages));
    BRANCHES_OUT.with(|c| c.set(branches));
    LEFT_SITES.with(|o| *o.borrow_mut() = left);
    ONCE_MADE.with(|o| *o.borrow_mut() = once);
    AS_IF.with(|a| *a.borrow_mut() = as_if);
    r
}

/// Whether the last reading on this thread left a page out.
pub fn left_pages_out() -> bool {
    PAGES_OUT.with(Cell::get)
}

/// The rows asked for so far of model `model` of the scene at `path` (0: none).
pub fn wanted(path: &str, model: &str) -> usize {
    asked_for(path, |w| w.get(model).or_else(|| w.get(ALL)).copied().unwrap_or(0))
}

/// What the readings of the scene at `path` are asked to make now, in words: two readings
/// with the same words, of the same files, make the same rows.
pub fn asked(path: &str) -> String {
    let mut w: Vec<(String, usize)> = asked_for(path, |m| m.iter().map(|(k, v)| (k.clone(), *v)).collect());
    w.sort();
    // With the switch and the weight that decide which branches of a row are left out (§13).
    let branches = if let_go_branches() { format!(" branches from {}{}", branch_min(), if stamp_branches() { " stamped" } else { "" }) } else { String::new() };
    format!("{:?}{branches} {w:?}", first())
}

/// The scene at `path` reads only with all its rows (something names a row past the first
/// ones): from now on, its readings make them all.
pub fn all(path: &str) {
    want(path, ALL, usize::MAX);
}

/// The name under which `all` is kept: no model is called so.
const ALL: &str = "*";

/// Asks for at least `rows` of model `model` in the next readings of the scene at `path`.
pub fn want(path: &str, model: &str, rows: usize) {
    asked_for(path, |w| {
        let e = w.entry(model.to_owned()).or_insert(0);
        *e = (*e).max(rows);
    });
}

/// `PLEAMAR_LET_GO`: `off` keeps every row made and every page once made (as before); `rows` lets
/// go of rows only, `pages` of pages only. Unset: both.
fn let_go(what: &str) -> bool {
    match std::env::var("PLEAMAR_LET_GO") {
        Ok(v) => {
            let v = v.trim();
            !(v == "off" || v == "0" || v == "no") && (v.is_empty() || v == "on" || v == "all" || v.split(',').any(|w| w.trim() == what))
        }
        Err(_) => true,
    }
}

/// Whether rows made are let go when a list has stayed well under them (`shrunk`).
pub fn let_go_rows() -> bool {
    let_go("rows")
}

/// Whether a page (`include … while`) whose condition does not hold is left out of the reading.
pub fn let_go_pages() -> bool {
    let_go("pages")
}

/// How long a list stays well under its rows before they are let go: `PLEAMAR_LET_GO_ROWS_SECS` (60).
pub fn rows_wait() -> f32 {
    std::env::var("PLEAMAR_LET_GO_ROWS_SECS").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| *s >= 0.0).unwrap_or(60.0)
}

/// Asks for exactly `rows` of `model` (fewer than before: rows let go). At `floor` or under, what
/// is asked for is forgotten: a reading makes its first ones.
pub fn unwant(path: &str, model: &str, rows: usize, floor: usize) {
    asked_for(path, |m| {
        if rows <= floor {
            m.remove(model);
        } else {
            m.insert(model.to_owned(), rows);
        }
    });
}

/// The rows a model's own list needs when it has stayed with `count` records, far under its `made`
/// (under a third of them): the first ones, doubled while the count is near their end —what growing
/// would have made for it—. None: keep them. Under a third, and to where the count is not near their
/// end, so that a list let go does not grow again at once (made 160, at most 53 → 48 or 96).
pub fn shrunk(made: usize, count: usize, capacity: usize) -> Option<usize> {
    if made <= FIRST || count * 3 >= made {
        return None;
    }
    let mut rows = FIRST;
    while near_its_end(rows, count) {
        rows *= 2;
    }
    let rows = rows.min(capacity);
    (rows < made).then_some(rows)
}

/// The same for a list inside a record, by the longest of them: when none fills half its rows,
/// back to what the longest has (never under `INNER_FIRST`).
pub fn shrunk_inner(made: usize, longest: usize) -> Option<usize> {
    if made <= INNER_FIRST || longest * 2 > made {
        return None;
    }
    let rows = INNER_FIRST.max(longest);
    (rows < made).then_some(rows)
}

/// What a page made is asked for by, among the rows (`page:3`: the fourth `include … while` of
/// the scene's files). `page:*`: every page is made (the scene does not read with one left out).
fn page_key(def: usize) -> String {
    format!("{PAGE}{def}")
}
const PAGE: &str = "page:";
const EVERY_PAGE: &str = "page:*";

/// Whether this reading may leave pages out (`page_left_out`): read from a file, asked to, and not
/// a scene that reads only with all of them.
pub(crate) fn pages_can_go() -> bool {
    let_go_pages() && LIMITS.with(|l| l.borrow().as_ref().is_some_and(|l| !l.wanted.contains_key(EVERY_PAGE)))
}

/// Whether this reading leaves out page `def` (its condition did not hold when it was asked):
/// only its boundary is read (`docs/design-deferred-include.md` §3).
pub(crate) fn page_left_out(def: usize) -> bool {
    let out = pages_can_go() && LIMITS.with(|l| l.borrow().as_ref().is_some_and(|l| !l.wanted.contains_key(&page_key(def))));
    if out {
        CUT.with(|c| c.set(true));
        PAGES_OUT.with(|c| c.set(true));
    }
    out
}

/// Whether the next readings of the scene at `path` make page `def`.
pub fn page_wanted(path: &str, def: usize) -> bool {
    asked_for(path, |w| w.contains_key(&page_key(def)) || w.contains_key(EVERY_PAGE))
}

/// The next readings of the scene at `path` make page `def` (`made`), or leave it out.
pub fn want_page(path: &str, def: usize, made: bool) {
    asked_for(path, |m| {
        if made {
            m.insert(page_key(def), 1);
        } else {
            m.remove(&page_key(def));
        }
    });
}

/// The scene at `path` does not read with its pages left out: from now on, it makes them all.
pub fn every_page(path: &str) {
    want(path, EVERY_PAGE, 1);
}

// ── a row's branch, made in the rows whose record shows it (`docs/design-deferred-include.md` §13) ──

const BRANCH: &str = "branch:";
/// Every branch is made in every row (the scene does not read with one left out).
const EVERY_BRANCH: &str = "branch:*";
/// Every branch made once, in the first row it is read in: what `--check` reads to see each one.
const BRANCH_ONCE: &str = "branch:once";

/// What a row's branch is asked for by: its list, its row (copy) and where it is written.
pub fn branch_key(model: &str, k: usize, site: &str) -> String {
    format!("{BRANCH}{model}:{k}:{site}")
}

/// Whether a reading leaves out the branches of a row whose condition did not hold: `PLEAMAR_BRANCHES=off`
/// (or `PLEAMAR_LET_GO=off`) makes them all, in every row, as before.
pub fn let_go_branches() -> bool {
    let off = |v: &str| matches!(v.trim(), "off" | "0" | "no");
    !std::env::var("PLEAMAR_BRANCHES").is_ok_and(|v| off(&v)) && !std::env::var("PLEAMAR_LET_GO").is_ok_and(|v| off(&v))
}

/// How long a branch made stays after its condition stopped holding: `PLEAMAR_LET_GO_BRANCH_SECS` (30).
pub fn branch_keep() -> f32 {
    std::env::var("PLEAMAR_LET_GO_BRANCH_SECS").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| *s >= 0.0).unwrap_or(30.0)
}

/// The least a branch has to weigh (`Compiler::weight`, about its instructions) to be made only where
/// it shows: `PLEAMAR_BRANCH_MIN` (200). A small one is made in every row, as before: reading the scene
/// again for it would cost more than it holds.
pub fn branch_min() -> usize {
    std::env::var("PLEAMAR_BRANCH_MIN").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(200)
}

/// The least a branch that cannot be stamped has to weigh to be made only where it shows, by reading
/// the scene again: `PLEAMAR_BRANCH_REREAD_MIN` (4000). A lighter one is made in every row, as before.
pub fn branch_reread_min() -> usize {
    std::env::var("PLEAMAR_BRANCH_REREAD_MIN").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(4000)
}

/// Whether this reading may leave a row's branch out: read from a file, asked to, and not a scene
/// that reads only with every branch.
pub(crate) fn branches_can_go() -> bool {
    let_go_branches() && LIMITS.with(|l| l.borrow().as_ref().is_some_and(|l| !l.wanted.contains_key(EVERY_BRANCH)))
}

/// Whether this reading leaves out the branch `key` (written at `site`): not asked for. Asked for every
/// branch once (`--check`), the first row that reads it makes it.
pub(crate) fn branch_left_out(key: &str, site: &str) -> bool {
    if !branches_can_go() {
        return false;
    }
    let (asked, once) = LIMITS.with(|l| l.borrow().as_ref().map_or((true, false), |l| (l.wanted.contains_key(key), l.wanted.contains_key(BRANCH_ONCE))));
    if asked || (once && ONCE_MADE.with(|o| o.borrow_mut().insert(site.to_owned()))) {
        return false;
    }
    CUT.with(|c| c.set(true));
    BRANCHES_OUT.with(|c| c.set(true));
    true
}

/// What is asked for to make the branches written at `site` in every row: something outside them
/// names what is inside (`from_file::read_file`).
fn site_key(site: &str) -> String {
    format!("branch-site:{site}")
}

/// Whether the branches written at `site` are made in every row of the scene being read.
pub(crate) fn branch_site_kept(site: &str) -> bool {
    LIMITS.with(|l| l.borrow().as_ref().is_some_and(|l| l.wanted.contains_key(&site_key(site))))
}

/// A branch written at `site` left out, with the names written in it.
pub(crate) fn note_left_site(site: &str, names: impl FnOnce() -> Vec<String>) {
    LEFT_SITES.with(|o| {
        let mut o = o.borrow_mut();
        if !o.contains_key(site) {
            o.insert(site.to_owned(), names());
        }
    });
}

/// A branch written at `site` stamped at run time (`crate::lazy`): not in the scene as read either, so
/// a name of it read from outside does not read, and is made in every row as one left out is.
pub(crate) fn note_stamped_site(site: &str, names: impl FnOnce() -> Vec<String>) {
    BRANCHES_OUT.with(|c| c.set(true));
    note_left_site(site, names);
}

/// Whether the branches of a row chosen to be made only where shown are stamped at run time from a
/// prototype compiled once (`crate::lazy`, the default), or every one of them is made by reading the
/// scene again (`PLEAMAR_BRANCHES=reread`, the road before it, kept to compare).
pub fn stamp_branches() -> bool {
    #[cfg(test)]
    if REREAD_HERE.with(std::cell::Cell::get) {
        return false;
    }
    let_go_branches() && !std::env::var("PLEAMAR_BRANCHES").is_ok_and(|v| v.trim() == "reread")
}

#[cfg(test)]
thread_local! {
    /// A test of the road that reads the scene again sets it for its own thread (`PLEAMAR_BRANCHES=reread`
    /// would reach the tests running beside it).
    pub(crate) static REREAD_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The places of the branches the last reading on this thread left out whose names `name` is
/// (`of_d_appr.height`: `of_d_appr`).
pub fn branch_sites_naming(name: &str) -> Vec<String> {
    let base = name.split(['.', '#']).next().unwrap_or(name);
    LEFT_SITES.with(|o| o.borrow().iter().filter(|(_, n)| n.iter().any(|x| x == base)).map(|(s, _)| s.clone()).collect())
}

/// The scene at `path` reads only with the branches written at `site` made in every row: from now on,
/// and in the next windows too (kept beside the disk cache: finding it again costs a reading that fails).
pub fn keep_branch_site(path: &str, site: &str) {
    want(path, &site_key(site), 1);
    if let Some(f) = sites_file(path) {
        use std::io::Write;
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new(".")));
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            let _ = writeln!(out, "{site}");
        }
    }
}

/// Where the places of a scene's branches named from outside them are kept (`keep_branch_site`).
fn sites_file(path: &str) -> Option<std::path::PathBuf> {
    // (A unit test keeps them in memory only: nothing of it is written in the person's cache.)
    if cfg!(test) {
        return None;
    }
    let dir = crate::scene_cache::dir()?;
    Some(dir.join(format!("{:016x}.branch-sites", crate::scene_cache::quick_hash(0x5173, path.as_bytes()))))
}

/// The places kept by an earlier window, put in what the scene at `path` is asked for (`m`), once in
/// this one (before anything is asked of it: a reading, a key of the disk cache).
fn load_sites(path: &str, m: &mut HashMap<String, usize>) {
    static LOADED: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);
    if !LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Default::default).insert(path.to_owned()) {
        return;
    }
    let Some(text) = sites_file(path).and_then(|f| std::fs::read_to_string(f).ok()) else { return };
    for site in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        m.insert(site_key(site), 1);
    }
}

/// Whether the last reading on this thread left a row's branch out.
pub fn left_branches_out() -> bool {
    BRANCHES_OUT.with(Cell::get)
}

/// Whether the next readings of the scene at `path` make the branch `key`.
pub fn branch_wanted(path: &str, key: &str) -> bool {
    asked_for(path, |w| w.contains_key(key) || w.contains_key(EVERY_BRANCH))
}

/// The next readings of the scene at `path` make the branch `key` (`made`), or leave it out.
pub fn want_branch(path: &str, key: &str, made: bool) {
    asked_for(path, |m| {
        if made {
            m.insert(key.to_owned(), 1);
        } else {
            m.remove(key);
        }
    });
}

/// The branches asked for that are none of `known` (their row was let go, or the scene changed):
/// forgotten, so that they do not make another reading's key.
pub fn forget_branches_but(path: &str, known: &dyn Fn(&str) -> bool) {
    asked_for(path, |m| m.retain(|k, _| !k.starts_with(BRANCH) || k == EVERY_BRANCH || k == BRANCH_ONCE || known(k)));
}

/// The scene at `path` does not read with its rows' branches left out: from now on, it makes them all.
pub fn every_branch(path: &str) {
    want(path, EVERY_BRANCH, 1);
}

/// What `--check` reads besides the scene: every page made, and every row's branch once, so that a
/// mistake in one that is not made at first is said.
pub fn everything_once(path: &str) -> HashMap<String, usize> {
    let mut w = asked_now(path);
    w.insert(EVERY_PAGE.to_owned(), 1);
    w.insert(BRANCH_ONCE.to_owned(), 1);
    w
}

/// Whether a list of `capacity` records was grown to all of them in this reading (asked for, as
/// they were reached): it is still noted in `Scene::rows`, so that its rows can be let go.
pub(crate) fn grown_whole(asked: &str, capacity: usize) -> bool {
    let_go_rows() && LIMITS.with(|l| l.borrow().as_ref().is_some_and(|l| l.wanted.get(asked).is_some_and(|w| *w >= capacity)))
}

/// Whether a list is made whole from the start: its rows past the first ones, `weight` statements
/// each, come to `LIGHT` or less. ola's list of models (128 rows of eight) was read again with the
/// whole scene each time it was opened, and once more a minute after it was closed: seconds of a
/// core to save 560 instructions of 130 000. `PLEAMAR_ROWS_LIGHT=0`: none is.
pub(crate) fn light(capacity: usize, weight: usize) -> bool {
    #[cfg(test)] // (the tests' lists are light, and tell of lists that grow)
    if !LIGHT_ON.with(Cell::get) {
        return false;
    }
    if !LIMITS.with(|l| l.borrow().is_some()) || std::env::var_os("PLEAMAR_ROWS").is_some() || std::env::var_os("PLEAMAR_ROWS_OF").is_some() {
        return false;
    }
    let most = std::env::var("PLEAMAR_ROWS_LIGHT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(LIGHT);
    capacity.saturating_sub(FIRST).saturating_mul(weight) <= most
}

#[cfg(test)]
thread_local! {
    pub(crate) static LIGHT_ON: Cell<bool> = const { Cell::new(false) };
}

/// See `light`: about one drawing in a hundred of a big scene's.
const LIGHT: usize = 1200;

/// How many rows a `for` over `model`, of `capacity` records, makes in this reading.
pub(crate) fn rows_for(model: &str, capacity: usize) -> usize {
    if capacity <= CUT_ABOVE {
        return capacity;
    }
    let mut made = LIMITS.with(|l| l.borrow().as_ref().map(|l| capacity.min(l.first.max(l.wanted.get(model).copied().unwrap_or(0)))));
    // `PLEAMAR_ROWS_OF=said:1`: that model alone makes that many at first (to weigh one list's rows).
    if let Ok(v) = std::env::var("PLEAMAR_ROWS_OF") {
        if let Some((m, n)) = v.split_once(':') {
            if m.trim() == model {
                made = n.trim().parse::<usize>().ok().map(|n| n.min(capacity));
            }
        }
    }
    match made {
        Some(n) if n < capacity => {
            CUT.with(|c| c.set(true));
            n
        }
        _ => capacity,
    }
}

/// How many rows a `for` over a list inside a record makes in this reading: `shape` is that
/// list in every record (`said.*.opts`, see `shape`), `capacity` its `max`, and `across` how
/// many records of it the model holds (160 × 12).
pub(crate) fn inner_rows_for(shape: &str, capacity: usize, across: usize) -> usize {
    if across <= CUT_ABOVE || capacity <= INNER_FIRST {
        return capacity;
    }
    let made = LIMITS.with(|l| l.borrow().as_ref().map(|l| capacity.min(INNER_FIRST.max(l.wanted.get(shape).copied().unwrap_or(0)))));
    match made {
        Some(n) if n < capacity => {
            CUT.with(|c| c.set(true));
            n
        }
        _ => capacity,
    }
}

/// A list inside a record, named for every record: `said.3.opts` is `said.*.opts`, and
/// `menu.2.children.0.children` is `menu.*.children.*.children`. None: a model's own list.
pub fn shape(list: &str) -> Option<String> {
    let parts: Vec<&str> = list.split('.').map(|p| if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) { "*" } else { p }).collect();
    parts.contains(&"*").then(|| parts.join("."))
}

/// Whether a model's own list of `count` records, with `made` rows, asks for more already: it
/// reached seven eighths of them. Read again before it goes past them, the list never shows
/// fewer rows than it has while it grows a little at a time (a chat, a page loaded as it is
/// scrolled), and a big scene's reading again (seconds) is not waited for.
pub fn near_its_end(made: usize, count: usize) -> bool {
    count * 8 >= made * 7
}

/// How many rows to make when a list of `count` records reached seven eighths of `made`
/// (`near_its_end`): twice as many, again until `count` is far from their end, and the model's
/// `max` once that is two thirds of it or less (one reading more would not be worth it).
pub fn grown(made: usize, count: usize, capacity: usize) -> usize {
    let mut rows = made.max(1) * 2;
    while near_its_end(rows, count) {
        rows *= 2;
    }
    if rows * 3 >= capacity * 2 { capacity } else { rows.min(capacity) }
}

/// The same for a list inside a record, whose `max` is small: twice, or as many as it has.
pub fn grown_inner(made: usize, count: usize, capacity: usize) -> usize {
    (made * 2).max(count).min(capacity)
}

#[cfg(test)]
mod tests {
    #[test]
    fn rows_grow_with_room_and_never_past_the_model() {
        assert!(!super::near_its_end(48, 41) && super::near_its_end(48, 42) && !super::near_its_end(48, 40));
        assert_eq!(super::grown(48, 42, 160), 96);
        assert_eq!(super::grown(48, 49, 160), 96);
        // Two thirds of the model or more: all of it.
        assert_eq!(super::grown(96, 72, 160), 160);
        assert_eq!(super::grown(96, 150, 160), 160);
        assert_eq!(super::grown(48, 120, 600), 192);
        assert_eq!(super::grown(192, 150, 600), 384);
        assert_eq!(super::grown(384, 300, 600), 600);
    }

    #[test]
    fn rows_let_go_only_far_under_them_and_not_to_grow_again() {
        // Not under a third, or already the first ones: kept.
        assert_eq!(super::shrunk(48, 2, 160), None);
        assert_eq!(super::shrunk(160, 54, 160), None);
        assert_eq!(super::shrunk(160, 40, 160), Some(48));
        assert_eq!(super::shrunk(160, 50, 160), Some(96));
        assert_eq!(super::shrunk(96, 31, 160), Some(48));
        assert_eq!(super::shrunk(96, 33, 160), None);
        // What is let go does not grow again at once.
        for (made, count) in [(160, 40), (160, 53), (96, 31), (384, 100)] {
            let to = super::shrunk(made, count, 600).unwrap();
            assert!(!super::near_its_end(to, count), "{made} {count} -> {to}");
        }
        assert_eq!(super::shrunk_inner(12, 2), Some(4));
        assert_eq!(super::shrunk_inner(12, 5), Some(5));
        assert_eq!(super::shrunk_inner(12, 7), None);
        assert_eq!(super::shrunk_inner(4, 0), None);
    }

    #[test]
    fn a_list_in_a_record_is_named_for_every_record_and_grows_to_what_it_has() {
        assert_eq!(super::shape("said.3.opts").as_deref(), Some("said.*.opts"));
        assert_eq!(super::shape("menu.2.children.10.children").as_deref(), Some("menu.*.children.*.children"));
        assert_eq!(super::shape("said"), None);
        assert_eq!(super::grown_inner(4, 5, 12), 8);
        assert_eq!(super::grown_inner(4, 11, 12), 11);
        assert_eq!(super::grown_inner(8, 9, 12), 12);
        // Read with no limits (not from a file): every row.
        assert_eq!(super::inner_rows_for("said.*.opts", 12, 160 * 12), 12);
    }
}
