//! The fonts of every html document of the process, static or live: looked for once, warmed off the frame thread, and
//! shared by the documents' threads.
//!
//! A `FontContext` made for each document (what `FontContext::default()` did) meant, for each live view: its own fontconfig
//! scan (the one process-wide copy the system's fonts live in is shared by clones, but the *answers* are not: which family
//! each generic name is, which font an emoji falls back to: a question to fontconfig each time), and its own mapping of
//! every font file it drew with (Blitz makes a cache of font data of its own for each document). Twenty live cards with an
//! emoji had twenty maps of the emoji font and twenty asks of fontconfig.
//!
//! Here there is one master context: the system's fonts looked for once, the answers for the generic families and the emoji
//! fallback learned by drawing a probe text, and its cache of font data shared (so a font file is mapped once, whoever draws
//! with it). Each document gets a clone: what it registers itself (an `@font-face`) stays its own, and nobody else's page
//! sees it.

use blitz_dom::FontContext;
use parley::fontique::{Collection, CollectionOptions, SourceCache};
use std::sync::{Mutex, OnceLock};

static MASTER: OnceLock<Mutex<FontContext>> = OnceLock::new();

/// What every document may draw: Latin text in the generic families and an emoji, so that the answers are in the clones.
const PROBE: &str = "Hamburgefonstiv 0123 \u{1F600} \u{2713}";

fn master() -> &'static Mutex<FontContext> {
    MASTER.get_or_init(|| {
        let mut fonts = FontContext::default();
        fonts.source_cache.make_shared();
        probe(&mut fonts);
        // What the probe read stays in the shared store only (weakly): the files are mapped again, once, by whoever draws.
        fonts.source_cache.prune(0, false);
        Mutex::new(fonts)
    })
}

/// Draws the probe text in each generic family, so that the master knows who they are and what an emoji falls back to.
fn probe(fonts: &mut FontContext) {
    use parley::style::{FontFamily, StyleProperty};
    let mut lcx: parley::LayoutContext<[u8; 4]> = parley::LayoutContext::new();
    for family in ["sans-serif", "serif", "monospace", "system-ui"] {
        let mut b = lcx.ranged_builder(fonts, PROBE, 1.0, true);
        b.push_default(StyleProperty::FontSize(14.0));
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(family.into())));
        let mut layout = b.build(PROBE);
        layout.break_all_lines(None);
    }
}

/// Starts looking for the fonts in the background (once), so that the first document finds them looked for.
pub(crate) fn warm() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("pleamar-fonts".into()).spawn(|| {
            let _ = master();
        });
    });
}

/// The fonts for a document: a clone of the master's. The first call waits until the master is made (the system's fonts are
/// looked for in it): call it from a thread that may wait, never from the frame thread.
pub(crate) fn shared() -> FontContext {
    master().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A context with no fonts at all, made in no time: what a `Cfg` holds until the thread of the view puts `shared()` in it.
pub(crate) fn placeholder() -> FontContext {
    FontContext { collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }), source_cache: SourceCache::default() }
}
