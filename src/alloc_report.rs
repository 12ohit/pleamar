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
pub(crate) use mimalloc::MiMalloc as Heap;
#[cfg(not(feature = "mimalloc"))]
#[allow(unused_imports)]
pub(crate) use std::alloc::System as Heap;

#[cfg(all(feature = "mimalloc", not(feature = "alloc-report")))]
#[global_allocator]
static HEAP: Heap = Heap;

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
    }
}

/// «memory · WHEN: N MB live in the heap» (with the feature), and the parts given.
pub fn say(when: &str, parts: &[(&str, usize)]) {
    if !on() {
        return;
    }
    let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
    let live = live().map_or(String::new(), |b| format!(": {:.1} MB live in the heap", mb(b)));
    println!("memory · {when}{live}");
    let total: usize = parts.iter().map(|p| p.1).sum();
    for (name, bytes) in parts.iter().filter(|p| p.1 > 0) {
        println!("memory ·   {name}: {:.2} MB", mb(*bytes));
    }
    if !parts.is_empty() {
        println!("memory ·   (those: {:.1} MB)", mb(total));
    }
}

/// The heap a vector holds (its capacity, not what is in it).
pub fn vec<T>(v: &[T], capacity: usize) -> usize {
    let _ = v;
    capacity * std::mem::size_of::<T>()
}
