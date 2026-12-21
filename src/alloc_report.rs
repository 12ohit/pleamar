//! What a scene holds in memory, by part (`PLEAMAR_MEMORY=1`, pleamar#153).
//!
//! With the `alloc-report` feature (off by default: it counts every allocation),
//! the bytes live in Rust's heap are counted, and said at a few moments: the scene
//! read, the first frame, and the scene at rest a few seconds later. Without the
//! feature only the render's own parts are said, by their sizes. What the card's
//! driver, fontconfig or the Luau VM's C side take is not in either.

/// The allocator underneath: mimalloc with the `mimalloc` feature (on by default), which gives
/// back what a reloaded scene let go of; the system's without it.
#[cfg(feature = "mimalloc")]
pub(crate) use scene_heaps::Heap;
#[cfg(not(feature = "mimalloc"))]
#[allow(unused_imports)]
pub(crate) use std::alloc::System as Heap;

#[cfg(all(feature = "mimalloc", not(feature = "alloc-report")))]
#[global_allocator]
static HEAP: Heap = Heap;

/// A heap of a scene's own: what a reading allocates on the scenes thread (the scene, and the
/// compiler's temporaries) goes to pages of their own, that nothing else shares. Read in the one
/// heap, a new scene's blocks were put in the holes of the pages of the scene on screen, the
/// render's and everything else's; when the old scene was let go, those pages stayed, pinned by
/// the new one's blocks: ola's window held ~200 MB more after a save than at rest, with the same
/// bytes live. In a heap of its own, a scene let go takes its pages with it (`Arena::delete`
/// after it: what is still live there, a name interned while reading, goes to the main heap).
/// `PLEAMAR_SCENE_HEAPS=off`: every reading in the one heap, as before.
#[cfg(feature = "mimalloc")]
mod scene_heaps {
    // Linked for its C library, called directly here.
    extern crate mimalloc as _;
    use std::alloc::{GlobalAlloc, Layout};
    use std::cell::Cell;
    use std::ffi::c_void;

    unsafe extern "C" {
        fn mi_malloc_aligned(size: usize, align: usize) -> *mut c_void;
        fn mi_zalloc_aligned(size: usize, align: usize) -> *mut c_void;
        fn mi_realloc_aligned(p: *mut c_void, size: usize, align: usize) -> *mut c_void;
        fn mi_free(p: *mut c_void);
        fn mi_heap_new() -> *mut c_void;
        fn mi_heap_delete(heap: *mut c_void);
        fn mi_heap_malloc_aligned(heap: *mut c_void, size: usize, align: usize) -> *mut c_void;
        fn mi_heap_zalloc_aligned(heap: *mut c_void, size: usize, align: usize) -> *mut c_void;
        fn mi_heap_realloc_aligned(heap: *mut c_void, p: *mut c_void, size: usize, align: usize) -> *mut c_void;
        fn mi_heap_visit_blocks(heap: *mut c_void, visit_blocks: bool, visitor: Visitor, arg: *mut c_void) -> bool;
        fn mi_collect(force: bool);
    }

    /// Gives back to the system what this thread's heap has free (pages, and the segments they leave empty).
    pub fn collect_thread() {
        // SAFETY: mimalloc's own, any thread, any time.
        unsafe { mi_collect(true) }
    }

    type Visitor = extern "C" fn(heap: *const c_void, area: *const Area, block: *mut c_void, block_size: usize, arg: *mut c_void) -> bool;

    /// A page of a heap: the start of mimalloc's `mi_heap_area_t` (the same in its v2 and v3).
    #[repr(C)]
    pub struct Area {
        blocks: *mut c_void,
        reserved: usize,
        pub committed: usize,
        pub used: usize,
        block_size: usize,
        pub full_block_size: usize,
    }

    /// `f`, with each page of a heap (null: the main one). Does not stop other threads: asked
    /// while nothing is being allocated in it or freed from it, or only to measure.
    pub fn each_page(heap: *mut c_void, f: &mut dyn FnMut(&Area)) {
        extern "C" fn visit(_: *const c_void, area: *const Area, block: *mut c_void, _: usize, f: *mut c_void) -> bool {
            if block.is_null() {
                // SAFETY: given by mimalloc, and `f` is the one below.
                unsafe { (*(f as *mut &mut dyn FnMut(&Area)))(&*area) };
            }
            true
        }
        let mut f = f;
        // SAFETY: the main heap or one of ours not deleted yet, visited by pages only.
        unsafe { mi_heap_visit_blocks(heap, false, visit, (&raw mut f).cast()) };
    }

    thread_local! {
        // No destructor and a constant start: read from inside the allocator, it never allocates.
        static CURRENT: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    }

    /// mimalloc, in this thread's heap of a scene when there is one (`within`).
    pub struct Heap;

    // SAFETY: mimalloc's functions, as `mimalloc::MiMalloc` calls them; a block of any heap is
    // freed by `mi_free`, whichever thread or heap.
    unsafe impl GlobalAlloc for Heap {
        #[inline]
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let h = CURRENT.with(Cell::get);
            unsafe {
                if h.is_null() {
                    mi_malloc_aligned(layout.size(), layout.align()) as *mut u8
                } else {
                    mi_heap_malloc_aligned(h, layout.size(), layout.align()) as *mut u8
                }
            }
        }
        #[inline]
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let h = CURRENT.with(Cell::get);
            unsafe {
                if h.is_null() {
                    mi_zalloc_aligned(layout.size(), layout.align()) as *mut u8
                } else {
                    mi_heap_zalloc_aligned(h, layout.size(), layout.align()) as *mut u8
                }
            }
        }
        #[inline]
        unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
            unsafe { mi_free(ptr as *mut c_void) }
        }
        #[inline]
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let h = CURRENT.with(Cell::get);
            unsafe {
                if h.is_null() {
                    mi_realloc_aligned(ptr as *mut c_void, new_size, layout.align()) as *mut u8
                } else {
                    mi_heap_realloc_aligned(h, ptr as *mut c_void, new_size, layout.align()) as *mut u8
                }
            }
        }
    }

    /// A heap of a scene's own.
    pub struct Arena(*mut c_void);
    // SAFETY: a mimalloc heap may be used from any thread; it is only allocated in by the
    // thread `within` runs on, and deleted once.
    unsafe impl Send for Arena {}

    impl Arena {
        pub fn new() -> Option<Arena> {
            static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *OFF.get_or_init(|| std::env::var("PLEAMAR_SCENE_HEAPS").is_ok_and(|v| v.trim() == "off" || v.trim() == "0")) {
                return None;
            }
            // SAFETY: mimalloc's own.
            let h = unsafe { mi_heap_new() };
            (!h.is_null()).then_some(Arena(h))
        }

        /// `f`, with what this thread allocates in this heap.
        pub fn within<R>(&self, f: impl FnOnce() -> R) -> R {
            struct Back(*mut c_void);
            impl Drop for Back {
                fn drop(&mut self) {
                    CURRENT.with(|c| c.set(self.0));
                }
            }
            let _back = Back(CURRENT.with(|c| c.replace(self.0)));
            f()
        }

        /// What its pages take, in bytes: what letting go of all it holds gives back. Asked
        /// while nothing is being allocated in it or freed from it.
        pub fn bytes(&self) -> Option<usize> {
            let mut sum = 0;
            each_page(self.0, &mut |page| sum += page.committed);
            Some(sum)
        }

        /// The heap goes; its pages with blocks still live go to the main heap.
        pub fn delete(self) {
            // SAFETY: made by `mi_heap_new`, deleted once (`self` is taken).
            unsafe { mi_heap_delete(self.0) }
        }
    }
}

#[cfg(feature = "mimalloc")]
pub use scene_heaps::Arena;

/// What the thread has freed and mimalloc still holds, given back to the system (a live view that goes quiet).
#[cfg(feature = "mimalloc")]
pub(crate) fn give_back() {
    scene_heaps::collect_thread();
}
#[cfg(not(feature = "mimalloc"))]
pub(crate) fn give_back() {}

/// Without mimalloc: no heap of a scene's own.
#[cfg(not(feature = "mimalloc"))]
pub struct Arena;
#[cfg(not(feature = "mimalloc"))]
impl Arena {
    pub fn new() -> Option<Arena> {
        None
    }
    pub fn within<R>(&self, f: impl FnOnce() -> R) -> R {
        f()
    }
    pub fn bytes(&self) -> Option<usize> {
        None
    }
    pub fn delete(self) {}
}

#[cfg(feature = "alloc-report")]
mod counting {
    use super::Heap;
    use std::alloc::{GlobalAlloc, Layout};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    pub struct Counting(pub AtomicUsize);

    /// The most bytes live at once since `peak_reset`.
    pub static PEAK: AtomicUsize = AtomicUsize::new(0);

    fn grew(now: usize) {
        PEAK.fetch_max(now, Relaxed);
    }

    /// What the blocks live take in the heap, its size classes rounded up (mimalloc).
    pub static USABLE: AtomicUsize = AtomicUsize::new(0);

    /// Blocks live by the size asked, up to 1 KB (the last counts all bigger ones).
    pub static BY_SIZE: [AtomicUsize; 1025] = [const { AtomicUsize::new(0) }; 1025];
    /// Bytes asked and bytes the heap gave (usable) of blocks over 1 KB.
    pub static BIG: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    fn big(size: usize, usable: usize, add: bool) {
        if size > 1024 {
            if add {
                BIG[0].fetch_add(size, Relaxed);
                BIG[1].fetch_add(usable, Relaxed);
            } else {
                BIG[0].fetch_sub(size, Relaxed);
                BIG[1].fetch_sub(usable, Relaxed);
            }
        }
    }

    fn usable(p: *mut u8) -> usize {
        #[cfg(feature = "mimalloc")]
        {
            unsafe extern "C" {
                fn mi_usable_size(p: *const u8) -> usize;
            }
            // SAFETY: a block of mimalloc's, live.
            unsafe { mi_usable_size(p) }
        }
        #[cfg(not(feature = "mimalloc"))]
        {
            let _ = p;
            0
        }
    }

    // Only atomics here: allocating, locking or printing would recurse.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { Heap.alloc(layout) };
            if !p.is_null() {
                grew(self.0.fetch_add(layout.size(), Relaxed) + layout.size());
                USABLE.fetch_add(usable(p), Relaxed);
                big(layout.size(), usable(p), true);
                BY_SIZE[layout.size().min(1024)].fetch_add(1, Relaxed);
            }
            p
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { Heap.alloc_zeroed(layout) };
            if !p.is_null() {
                grew(self.0.fetch_add(layout.size(), Relaxed) + layout.size());
                USABLE.fetch_add(usable(p), Relaxed);
                big(layout.size(), usable(p), true);
                BY_SIZE[layout.size().min(1024)].fetch_add(1, Relaxed);
            }
            p
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            self.0.fetch_sub(layout.size(), Relaxed);
            USABLE.fetch_sub(usable(ptr), Relaxed);
            big(layout.size(), usable(ptr), false);
            BY_SIZE[layout.size().min(1024)].fetch_sub(1, Relaxed);
            unsafe { Heap.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let was = usable(ptr);
            let p = unsafe { Heap.realloc(ptr, layout, size) };
            if !p.is_null() {
                USABLE.fetch_sub(was, Relaxed);
                USABLE.fetch_add(usable(p), Relaxed);
                big(layout.size(), was, false);
                big(size, usable(p), true);
                BY_SIZE[layout.size().min(1024)].fetch_sub(1, Relaxed);
                BY_SIZE[size.min(1024)].fetch_add(1, Relaxed);
                if size >= layout.size() {
                    grew(self.0.fetch_add(size - layout.size(), Relaxed) + size - layout.size());
                } else {
                    self.0.fetch_sub(layout.size() - size, Relaxed);
                }
            }
            p
        }
    }

    #[global_allocator]
    pub static LIVE: Counting = Counting(AtomicUsize::new(0));
}

/// Whether it is asked for.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PLEAMAR_MEMORY").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Bytes live in Rust's heap now (with the feature; none without it).
pub fn live() -> Option<usize> {
    #[cfg(feature = "alloc-report")]
    return Some(counting::LIVE.0.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(not(feature = "alloc-report"))]
    None
}

/// What the live blocks take with their size classes rounded up (with the feature and mimalloc).
pub fn usable() -> Option<usize> {
    #[cfg(feature = "alloc-report")]
    return Some(counting::USABLE.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(not(feature = "alloc-report"))]
    None
}

/// Live blocks by the size asked (up to 1 KB) with what the heap's size class adds to each:
/// (size, blocks, bytes added). With the feature and mimalloc; empty without.
pub fn by_size() -> Vec<(usize, usize, usize)> {
    #[cfg(all(feature = "alloc-report", feature = "mimalloc"))]
    {
        unsafe extern "C" {
            fn mi_good_size(size: usize) -> usize;
        }
        return (1..1024)
            .filter_map(|n| {
                let c = counting::BY_SIZE[n].load(std::sync::atomic::Ordering::Relaxed);
                // SAFETY: only works out a size.
                (c > 0).then(|| (n, c, c * (unsafe { mi_good_size(n) } - n)))
            })
            .collect();
    }
    #[allow(unreachable_code)]
    Vec::new()
}

/// Blocks over 1 KB: bytes asked, bytes given (with the feature).
pub fn big() -> Option<(usize, usize)> {
    #[cfg(feature = "alloc-report")]
    return Some((counting::BIG[0].load(std::sync::atomic::Ordering::Relaxed), counting::BIG[1].load(std::sync::atomic::Ordering::Relaxed)));
    #[cfg(not(feature = "alloc-report"))]
    None
}

/// The most bytes live at once since the last `peak_take` (with the feature).
pub fn peak() -> Option<usize> {
    #[cfg(feature = "alloc-report")]
    return Some(counting::PEAK.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(not(feature = "alloc-report"))]
    None
}

/// The most bytes live at once since the last call (with the feature), and it starts again from now.
pub fn peak_take() -> Option<usize> {
    #[cfg(feature = "alloc-report")]
    return Some(counting::PEAK.swap(counting::LIVE.0.load(std::sync::atomic::Ordering::Relaxed), std::sync::atomic::Ordering::Relaxed));
    #[cfg(not(feature = "alloc-report"))]
    None
}

/// Memory given back to the system once a window goes quiet. mimalloc keeps what is freed for
/// a while and gives it back only when something allocates again: a window that stops after a
/// busy stretch (a start, a scroll, a reading) kept tens of MB it was not using. The render
/// tells it what happens (`frame`, `input`, `freed`), waits for `deadline` as one more
/// appointment of its rest, and calls `run` when it comes and after painting.
///
/// Owed after the person does something, after something starts moving and at the start; due
/// after `PLEAMAR_IDLE_PURGE` milliseconds (1500; `off` or `0`: never) with no input and nothing
/// moving. A frame on its own (a clock's tick, a caret's blink) is not moving: a bar that shows
/// the seconds is quiet between them. What never stops moving (a spinner, a figure that
/// breathes) does not put it off for ever: it is given back `ANYWAY` after it was owed, once,
/// and the motion going on does not owe it again. Never twice within `APART`.
pub struct IdlePurge {
    quiet: Option<std::time::Duration>,
    last_frame: Option<std::time::Instant>,
    /// The last frame that was part of something moving.
    moved: std::time::Instant,
    /// The last thing the person did.
    acted: std::time::Instant,
    /// Since when it is owed: the last thing that owed it.
    armed: std::time::Instant,
    owed: bool,
    done: Option<std::time::Instant>,
}

/// Frames closer than this to each other are something moving.
const MOVING: std::time::Duration = std::time::Duration::from_millis(400);
/// What has not stopped moving after this long is not waited for.
const ANYWAY: std::time::Duration = std::time::Duration::from_secs(5);
/// The least between two.
const APART: std::time::Duration = std::time::Duration::from_secs(10);

impl IdlePurge {
    /// Owed from the start: starting allocates far more than the window then holds.
    pub fn new(now: std::time::Instant) -> IdlePurge {
        let asked = std::env::var("PLEAMAR_IDLE_PURGE").ok();
        let quiet = match asked.as_deref().map(str::trim) {
            Some("off" | "0") => None,
            v => Some(std::time::Duration::from_millis(v.and_then(|v| v.parse().ok()).unwrap_or(1500))),
        };
        IdlePurge { quiet, last_frame: None, moved: now, acted: now, armed: now, owed: true, done: None }
    }

    /// A frame was painted.
    pub fn frame(&mut self, now: std::time::Instant) {
        if self.last_frame.replace(now).is_some_and(|at| now.saturating_duration_since(at) < MOVING) {
            // Something that starts to move, not something that goes on moving.
            if now.saturating_duration_since(self.moved) >= MOVING {
                self.armed = now;
                self.owed = true;
            }
            self.moved = now;
        }
    }

    /// The person did something.
    pub fn input(&mut self, now: std::time::Instant) {
        self.acted = now;
        self.armed = now;
        self.owed = true;
    }

    /// Something big was let go while quiet (a sheet's textures): owed again.
    pub fn freed(&mut self) {
        self.owed = true;
    }

    /// When it is due, if it is owed.
    pub fn deadline(&self) -> Option<std::time::Instant> {
        let quiet = self.quiet.filter(|_| self.owed)?;
        let still = self.acted.max(self.moved) + quiet;
        let at = still.min(self.armed + ANYWAY.max(quiet)).max(self.acted + quiet);
        Some(self.done.map_or(at, |d| at.max(d + APART)))
    }

    /// Gives it back if it is due by `now`; whether it did.
    pub fn run(&mut self, now: std::time::Instant) -> bool {
        if self.deadline().is_none_or(|at| at > now) {
            return false;
        }
        self.owed = false;
        self.done = Some(now);
        // Only when said: the system's clock is not everywhere there is a window.
        let started = on().then(std::time::Instant::now);
        let before = on().then(resident).flatten();
        // The heap's alone, not `collect`: a scene may be being read meanwhile, and huge pages
        // are its business (`huge_pages`).
        give_back();
        // What the C libraries (the card's driver among them) freed and glibc keeps.
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: glibc's own, any thread, any time.
        unsafe {
            libc::malloc_trim(0);
        }
        if let (Some(started), Some(before)) = (started, before) {
            println!("memory · given back at rest in {:.1} ms\nmemory ·   before: {before}", started.elapsed().as_secs_f64() * 1000.0);
            if let Some(after) = resident() {
                println!("memory ·   after:  {after}");
            }
        }
        true
    }
}

/// While this lives, and only with `PLEAMAR_PURGE_COMPILING=on`, what the heap frees goes back to
/// the system at once, not after mimalloc's wait (a second). For compiling: a reading's
/// temporaries are many times what it makes, and memory taken again within the wait stays
/// resident under the pages made in it, where no later collect reaches it. Off unless asked
/// for: in ola's window it saved up to some 40 MB at rest (measured once) and cost about 2 s
/// more of CPU each start (nearly three times the page faults). A delay said by the user
/// (`MIMALLOC_PURGE_DELAY=-1`: never) is left as said. Not to be held across `collect`, which
/// then would leave what was already waiting.
#[must_use]
pub struct PurgeAtOnce(bool);

impl PurgeAtOnce {
    pub fn new() -> PurgeAtOnce {
        static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        Self::asked(*ASKED.get_or_init(|| matches!(std::env::var("PLEAMAR_PURGE_COMPILING").as_deref().map(str::trim), Ok("on" | "1"))))
    }

    fn asked(on: bool) -> PurgeAtOnce {
        #[cfg(feature = "mimalloc")]
        if on {
            purge::hold();
        }
        PurgeAtOnce(on)
    }
}

impl Default for PurgeAtOnce {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PurgeAtOnce {
    fn drop(&mut self) {
        #[cfg(feature = "mimalloc")]
        if self.0 {
            purge::release();
        }
    }
}

#[cfg(feature = "mimalloc")]
mod purge {
    use std::ffi::{c_int, c_long};
    use std::sync::{Mutex, PoisonError};

    unsafe extern "C" {
        fn mi_option_get(option: c_int) -> c_long;
        fn mi_option_set(option: c_int, value: c_long);
    }
    /// `mi_option_purge_delay` in mimalloc's `mi_option_t` (the same in its v2 and v3).
    const DELAY: c_int = 15;

    /// How many hold it, and the delay to put back.
    static HELD: Mutex<(usize, c_long)> = Mutex::new((0, 0));

    pub fn hold() {
        let mut h = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        if h.0 == 0 {
            // SAFETY: mimalloc's own, linked with it; an option of its, read and written whole.
            h.1 = unsafe { mi_option_get(DELAY) };
            if h.1 > 0 {
                // SAFETY: as above.
                unsafe { mi_option_set(DELAY, 0) };
            }
        }
        h.0 += 1;
    }

    pub fn release() {
        let mut h = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        h.0 -= 1;
        if h.0 == 0 && h.1 > 0 {
            // SAFETY: as above.
            unsafe { mi_option_set(DELAY, h.1) };
        }
    }

    #[cfg(test)]
    pub fn delay() -> c_long {
        // SAFETY: as above.
        unsafe { mi_option_get(DELAY) }
    }
}

/// `PLEAMAR_MEMORY_EVERY=s` (with `PLEAMAR_MEMORY`): where the memory is, said every so often,
/// at rest too: what changes long after the last frame (a view going to sleep) is seen.
pub struct Every(Option<(std::time::Duration, std::time::Instant)>);

impl Every {
    pub fn new(now: std::time::Instant) -> Every {
        let s = std::env::var("PLEAMAR_MEMORY_EVERY").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|s| *s > 0.0 && on());
        Every(s.map(std::time::Duration::from_secs_f64).map(|d| (d, now + d)))
    }

    /// When the next one is due.
    pub fn deadline(&self) -> Option<std::time::Instant> {
        self.0.map(|(_, at)| at)
    }

    /// Whether one is due by `now` (and the next is put down).
    pub fn due(&mut self, now: std::time::Instant) -> bool {
        match &mut self.0 {
            Some((every, at)) if *at <= now => {
                *at = now + *every;
                true
            }
            _ => false,
        }
    }
}

/// Gives the system back what the heap holds free: after a scene is compiled (its reading's
/// temporaries are many times the scene) and after one is let go. Without it, mimalloc keeps
/// pages that a few live blocks pin, and ola's window kept some 150 MB of them.
pub fn collect() {
    #[cfg(feature = "mimalloc")]
    {
        unsafe extern "C" {
            fn mi_collect(force: bool);
        }
        // SAFETY: mimalloc's own, linked with it; it only frees what is free.
        unsafe { mi_collect(true) };
        #[cfg(target_os = "linux")]
        huge_pages::at_rest();
    }
}

/// Transparent huge pages for the heap only while a scene is read (Linux, mimalloc). Where the
/// system makes them for everyone (`transparent_hugepage/enabled` at `always`, as some
/// distributions have it), the heap's arenas are filled 2 MB at a time, and the kernel's
/// `khugepaged` puts back together, as the window lives on, every 2 MB that a purge had freed in
/// parts: ola's window on the owner's design held 504 of its 887 MB of heap in huge pages. Without
/// them it settles some 65 MB lower, but a reading takes 6 % more CPU (the compiler's walks miss the
/// TLB more): so they are on while a scene is read (`reading`, before it) and off at rest
/// (`collect`, after it), see `docs/design-scene-parts.md` §8.7. Only the heap's own mappings
/// (`[anon:mimalloc]`) are told, not the process: `PR_SET_THP_DISABLE` would go on to every
/// program the window starts. `PLEAMAR_HUGE_PAGES`: `on` as the system has them, `off` never
/// while the window is at rest nor reading after the first; `reading` (the default) as said.
#[cfg(all(target_os = "linux", feature = "mimalloc"))]
mod huge_pages {
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

    #[derive(PartialEq, Clone, Copy)]
    enum Mode {
        On,
        Off,
        Reading,
    }

    fn mode() -> Mode {
        static M: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *M.get_or_init(|| {
            // Only where the system makes them by itself; told nothing, a mapping is as the system has it.
            if !std::fs::read_to_string("/sys/kernel/mm/transparent_hugepage/enabled").is_ok_and(|s| s.contains("[always]")) {
                return Mode::On;
            }
            match std::env::var("PLEAMAR_HUGE_PAGES").as_deref().map(str::trim) {
                Ok("on" | "1") => Mode::On,
                Ok("off" | "0") => Mode::Off,
                _ => Mode::Reading,
            }
        })
    }

    /// What the heap's mappings were told last: 0 nothing (as the system has it), 1 huge, 2 not.
    static TOLD: AtomicU8 = AtomicU8::new(0);

    fn tell(huge: bool) {
        let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return };
        let advice = if huge { libc::MADV_HUGEPAGE } else { libc::MADV_NOHUGEPAGE };
        for line in maps.lines().filter(|l| l.ends_with("[anon:mimalloc]")) {
            let Some((a, b)) = line.split_whitespace().next().and_then(|r| r.split_once('-')) else { continue };
            let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) else { continue };
            // SAFETY: an advice on mappings of this process, which changes no byte in them.
            unsafe { libc::madvise(a as *mut libc::c_void, b - a, advice) };
        }
        TOLD.store(if huge { 1 } else { 2 }, Relaxed);
    }

    /// A scene is about to be read: huge pages again, if they were taken away.
    pub fn reading() {
        if mode() == Mode::Reading && TOLD.load(Relaxed) == 2 {
            tell(true);
        }
    }

    /// At rest: no huge pages in the heap.
    pub fn at_rest() {
        if mode() != Mode::On {
            tell(false);
        }
    }
}

/// A scene is about to be read (see `huge_pages`).
pub fn reading() {
    #[cfg(all(target_os = "linux", feature = "mimalloc"))]
    huge_pages::reading();
}

/// «memory · WHEN: N MB live in the heap» (with the feature), and the parts given.
pub fn say(when: &str, parts: &[(&str, usize)]) {
    if !on() {
        return;
    }
    let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
    let live = live().map_or(String::new(), |b| format!(": {:.1} MB live in the heap", mb(b)));
    println!("memory · {when}{live}");
    if let Some(r) = resident() {
        println!("memory ·   {r}");
    }
    let total: usize = parts.iter().map(|p| p.1).sum();
    for (name, bytes) in parts.iter().filter(|p| p.1 > 0) {
        println!("memory ·   {name}: {:.2} MB", mb(*bytes));
    }
    if !parts.is_empty() {
        println!("memory ·   (those: {:.1} MB)", mb(total));
    }
}

/// Where the process's memory is, beside the live bytes: resident (all, and anonymous), what
/// mimalloc has from the system (committed, and the most it had), and glibc's malloc (what C
/// libraries take: in use, and free but kept). What is resident and neither live nor in glibc
/// is the heap's free pages kept, or the card's driver.
fn resident() -> Option<String> {
    let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
    let mut out = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse::<usize>().ok());
        if let (Some(rss), Some(anon)) = (kb("VmRSS:"), kb("RssAnon:")) {
            out.push(format!("resident {:.0} MB ({:.0} MB anonymous)", rss as f64 / 1024.0, anon as f64 / 1024.0));
        }
    }
    #[cfg(feature = "mimalloc")]
    {
        unsafe extern "C" {
            fn mi_process_info(elapsed: *mut usize, user: *mut usize, system: *mut usize, rss: *mut usize, peak_rss: *mut usize, commit: *mut usize, peak_commit: *mut usize, faults: *mut usize);
        }
        let mut v = [0usize; 8];
        // SAFETY: mimalloc's own; it writes the eight it is given.
        unsafe {
            let [a, b, c, d, e, f, g, h] = &mut v;
            mi_process_info(a, b, c, d, e, f, g, h);
        }
        out.push(format!("mimalloc committed {:.0} MB (at most {:.0} MB)", mb(v[5]), mb(v[6])));
    }
    #[cfg(feature = "mimalloc")]
    out.push(pages());
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: glibc's; it only reads its own counters.
        let m = unsafe { libc::mallinfo2() };
        out.push(format!("glibc malloc {:.0} MB in use, {:.0} MB free kept", mb(m.uordblks + m.hblkhd), mb(m.fordblks)));
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// The heap a vector holds (its capacity, not what is in it).
pub fn vec<T>(v: &[T], capacity: usize) -> usize {
    let _ = v;
    capacity * std::mem::size_of::<T>()
}

/// What mimalloc's pages hold (`PLEAMAR_MEMORY`): pages, bytes made ready in them (`committed`),
/// bytes of blocks in use, and the size classes that waste most (committed and not in use).
/// Visits the main heap's pages without stopping other threads: only to measure, at rest.
#[cfg(feature = "mimalloc")]
fn pages() -> String {
    #[derive(Default)]
    struct Sum {
        // by full block size: (pages, committed, used bytes, pages under a quarter used)
        by: std::collections::BTreeMap<usize, (usize, usize, usize, usize)>,
    }
    let mut s = Sum::default();
    scene_heaps::each_page(std::ptr::null_mut(), &mut |a| {
        let e = s.by.entry(a.full_block_size).or_default();
        let used = a.used * a.full_block_size;
        e.0 += 1;
        e.1 += a.committed;
        e.2 += used;
        if used * 4 < a.committed {
            e.3 += 1;
        }
    });
    let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
    let (p, c, u, q) = s.by.values().fold((0, 0, 0, 0), |t, e| (t.0 + e.0, t.1 + e.1, t.2 + e.2, t.3 + e.3));
    let mut worst: Vec<_> = s.by.iter().map(|(b, e)| (e.1 - e.2.min(e.1), *b, *e)).collect();
    worst.sort_by(|x, y| y.0.cmp(&x.0));
    let top: Vec<String> = worst.iter().take(12).map(|(w, b, e)| format!("{b} B: {} pages {:.1}/{:.1} MB used, {:.1} free, {} under 1/4", e.0, mb(e.2), mb(e.1), mb(*w), e.3)).collect();
    format!("mimalloc pages {p}: {:.0} MB ready, {:.0} MB in blocks used, {:.0} MB free in them ({q} pages under a quarter used)\nmemory ·     {}", mb(c), mb(u), mb(c.saturating_sub(u)), top.join("\nmemory ·     "))
}

#[cfg(test)]
mod idle_purge {
    use super::IdlePurge;
    use std::time::{Duration, Instant};

    const QUIET: Duration = Duration::from_millis(1500);

    #[test]
    fn owed_once_after_the_start_and_after_each_busy_stretch() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut p = IdlePurge::new(t);
        assert_eq!(p.deadline(), Some(t + QUIET));
        assert!(!p.run(ms(1000)));
        assert!(p.run(ms(1500)));
        assert_eq!(p.deadline(), None, "once");
        // Frames on their own (a clock that shows the seconds) are not something moving.
        for n in 3..8 {
            p.frame(ms(n * 1000));
        }
        assert_eq!(p.deadline(), None);
        // Something moving is, and the quiet counts from its last frame (no two within 10 s).
        for n in [20_000, 20_016, 20_032] {
            p.frame(ms(n));
        }
        assert_eq!(p.deadline(), Some(ms(20_032) + QUIET));
        p.input(ms(21_000));
        assert_eq!(p.deadline(), Some(ms(21_000) + QUIET));
        assert!(p.run(ms(22_500)));
        p.input(ms(23_000));
        assert_eq!(p.deadline(), Some(ms(32_500)), "not twice within 10 s");
        // What was let go while quiet is given back too.
        assert!(p.run(ms(40_000)));
        p.freed();
        assert!(p.run(ms(60_000)));
    }

    /// A figure that breathes for ever: given back once, 5 s after the person stopped.
    #[test]
    fn what_never_stops_moving_does_not_put_it_off() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut p = IdlePurge::new(t);
        let mut given = Vec::new();
        for n in (0..60_000).step_by(33) {
            p.frame(ms(n));
            if p.run(ms(n)) {
                given.push(n);
            }
        }
        assert_eq!(given.len(), 1, "{given:?}");
        assert!((5000..5100).contains(&given[0]), "{given:?}");
    }
}

#[cfg(all(test, feature = "mimalloc"))]
mod purge_at_once {
    use super::{PurgeAtOnce, purge};

    /// Nested and across threads, the delay comes back when the last one lets go; one not asked
    /// for changes nothing.
    #[test]
    fn at_once_while_held_and_as_before_after() {
        let before = purge::delay();
        let unasked = PurgeAtOnce::asked(false);
        assert_eq!(purge::delay(), before);
        drop(unasked);
        let outer = PurgeAtOnce::asked(true);
        assert_eq!(purge::delay(), 0);
        std::thread::spawn(|| drop(PurgeAtOnce::asked(true))).join().unwrap();
        assert_eq!(purge::delay(), 0, "still held");
        drop(outer);
        assert_eq!(purge::delay(), before, "as before");
    }
}
