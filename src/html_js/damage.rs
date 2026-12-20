//! What changed on a live document between two paints, so that only that is painted and uploaded.
//!
//! Blitz keeps no paint damage: the restyle damage it has lives on the nodes only until the layout is resolved and
//! says nothing of pixels. So the view looks at the document itself. After each paint it keeps a [`Snapshot`]: for
//! each node, where its box is (device pixels, from the top left of the document), a signature of what it is
//! (tag, attributes, state bits, text) and which computed style it has (kept alive, so that the same pointer is the
//! same style). The next paint is told what to repaint by comparing the new snapshot with the one kept: a node that
//! came, went, moved, was resized or has other content or style contributes its old and its new box.
//!
//! The rule is *never wrong, sometimes wide*: whatever this cannot be sure of (a transform, a filter, a canvas, a
//! sheet that changed, the scroll of the page, a selection) makes the answer [`Damage::Full`], which is the paint
//! the view always did. What bleeds past a box (a shadow, an outline, the overhang of a glyph) is not in the box but
//! in `bleed`, a margin the region is painted with (and not uploaded with).

use blitz_dom::node::SpecialElementData;
use blitz_dom::{BaseDocument, Node, NodeData, NodeId};
use std::any::Any;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// A rectangle in device pixels, from the top left corner of the document: `[x0, y0, x1, y1]`.
pub type Rect = [f32; 4];

/// What the next paint has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Damage {
    /// Everything (the first paint, a page that moves, something that cannot be told).
    Full,
    /// Nothing changed that shows.
    Nothing,
    /// These regions, whole device pixels, before the margin of `bleed`.
    Rects(Vec<Rect>),
}

/// A computed style kept alive (so that its address is its identity), and what tells whether another is the same
/// in everything that is painted.
struct Hold {
    any: Box<dyn Any>,
    same: Box<dyn Fn(&dyn Any) -> bool>,
}

/// Holds `a`; `same` says whether two styles of its kind are equal in everything.
fn hold<A: Clone + 'static>(a: A, same: impl Fn(&A, &A) -> bool + 'static) -> Hold {
    let mine = a.clone();
    Hold { any: Box::new(a), same: Box::new(move |o: &dyn Any| o.downcast_ref::<A>().is_some_and(|b| same(&mine, b))) }
}

struct Item {
    sig: u64,
    rect: Rect,
    /// The address of the computed style, and a hold on it so that nobody else gets the address.
    style: usize,
    hold: Option<Hold>,
    /// Never trusted: its box is repainted at each paint (an image that arrives, a field being typed in).
    volatile: bool,
}

/// What the document looked like at a paint.
pub struct Snapshot {
    items: HashMap<NodeId, Item>,
    scroll: (u64, u64),
    /// What is document-wide and not on a node: the selection.
    doc_sig: u64,
    scale_bits: u32,
    /// What each style (by address) does past its box, worked out once.
    styles: HashMap<usize, (f32, bool)>,
    /// What the style sheets say, all of them: a sheet that changes may change anything.
    sheets: u64,
    /// Something is here that is painted from outside the tree (a canvas, a widget): no partial paint.
    blocked: Option<&'static str>,
    /// The widest thing that is painted past its box, in device pixels.
    pub bleed: f32,
}

struct Hasher64(u64);

impl Hasher for Hasher64 {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
}

fn hasher() -> Hasher64 {
    Hasher64(0xcbf2_9ce4_8422_2325)
}

/// How far glyphs and their decorations may reach past the box of the text, in CSS pixels.
const GLYPH_BLEED: f32 = 4.0;

impl Snapshot {
    /// What `doc` looks like now. Its layout must be resolved.
    pub fn take(doc: &BaseDocument, scale: f32) -> Snapshot {
        let mut s = Snapshot {
            items: HashMap::new(),
            scroll: {
                let p = doc.viewport_scroll();
                (p.x.to_bits(), p.y.to_bits())
            },
            doc_sig: {
                let mut h = hasher();
                // (Who is hovered or focussed is on the nodes: their state bits and their styles say it.)
                doc.get_text_selection_ranges().hash(&mut h);
                h.finish()
            },
            scale_bits: scale.to_bits(),
            sheets: 0,
            styles: HashMap::new(),
            blocked: None,
            bleed: GLYPH_BLEED * scale,
        };
        let Some(root) = doc.try_root_element() else {
            s.blocked = Some("no root");
            return s;
        };
        let mut stack = vec![(root.id, 0usize)];
        while let Some((id, at)) = stack.pop() {
            let Some(node) = doc.get_node(id) else { continue };
            s.visit(node, scale, at);
            stack.extend(node.children.iter().copied().enumerate().map(|(i, c)| (c, i)));
            stack.extend(node.before().map(|b| (b, usize::MAX)));
            stack.extend(node.after().map(|a| (a, usize::MAX - 1)));
        }
        s
    }

    fn visit(&mut self, node: &Node, scale: f32, at: usize) {
        let mut h = hasher();
        // Where it is among its siblings: the order they are painted in.
        at.hash(&mut h);
        let mut volatile = false;
        let rect;
        match &node.data {
            NodeData::Text(t) => {
                0u8.hash(&mut h);
                t.content.hash(&mut h);
                // A text has no box: it is painted by the block that holds its lines.
                rect = text_box(node, scale);
            }
            NodeData::Element(e) | NodeData::AnonymousBlock(e) => {
                1u8.hash(&mut h);
                (&*e.name.local).hash(&mut h);
                for a in e.attrs.iter() {
                    (&*a.name.local).hash(&mut h);
                    a.value.hash(&mut h);
                }
                e.element_state.bits().hash(&mut h);
                e.background_images.iter().map(|b| b.is_some()).collect::<Vec<_>>().hash(&mut h);
                e.mask_images.iter().map(|b| b.is_some()).collect::<Vec<_>>().hash(&mut h);
                match &e.special_data {
                    SpecialElementData::None | SpecialElementData::Stylesheet(_) | SpecialElementData::TableRoot(_) => {}
                    SpecialElementData::CheckboxInput(on) => on.hash(&mut h),
                    SpecialElementData::Canvas(_) => self.blocked = Some("a canvas"),
                    SpecialElementData::CustomWidget(_) => self.blocked = Some("a widget"),
                    SpecialElementData::SubDocument(_) => self.blocked = Some("a sub-document"),
                    // An image that arrives, a field being typed in: whatever else there may be.
                    _ => volatile = true,
                }
                // A sheet of styles that changes changes everything below it.
                if matches!(e.special_data, SpecialElementData::Stylesheet(_)) {
                    let text = node.text_content();
                    text.hash(&mut h);
                    let mut sh = hasher();
                    (self.sheets, text).hash(&mut sh);
                    self.sheets = sh.finish();
                }
                if &*e.name.local == "svg" {
                    volatile = true;
                }
                rect = element_box(node, scale);
            }
            _ => return,
        }
        // What is painted from the style: the pointer is the style (it is held, so no other gets it).
        let (style, hold) = match node.primary_styles() {
            Some(st) => {
                let arc = (*st).clone();
                let addr = &*arc as *const _ as usize;
                // What a style does past its box or out of the flow is worked out once for each style (nodes share them).
                let (bleed, moved) = *self.styles.entry(addr).or_insert_with(|| {
                    let effects = st.get_effects();
                    let b = st.get_box();
                    let mut bleed = 0.0f32;
                    for sh in effects.box_shadow.0.iter() {
                        let (dx, dy) = (sh.base.horizontal.px().abs(), sh.base.vertical.px().abs());
                        bleed = bleed.max(dx.max(dy) + sh.base.blur.px() * 2.0 + sh.spread.px().max(0.0));
                    }
                    for sh in st.get_inherited_text().text_shadow.0.iter() {
                        bleed = bleed.max(sh.horizontal.px().abs().max(sh.vertical.px().abs()) + sh.blur.px() * 2.0);
                    }
                    let ow = st.get_outline().outline_width.0.to_f32_px();
                    if !st.get_outline().outline_style.none_or_hidden() && ow > 0.0 {
                        bleed = bleed.max(ow + st.get_outline().outline_offset.to_f32_px().max(0.0));
                    }
                    // What moves a box from where its layout says, or paints it through something else: not followed.
                    let moved = !b.transform.0.is_empty()
                        || !effects.filter.0.is_empty()
                        || !effects.backdrop_filter.0.is_empty()
                        || format!("{:?}", b.position).contains("Fixed")
                        || format!("{:?}", b.position).contains("Sticky")
                        || format!("{:?}", b.translate) != "None"
                        || format!("{:?}", b.rotate) != "None"
                        || format!("{:?}", b.scale) != "None";
                    (bleed, moved)
                });
                if bleed > 0.0 {
                    self.bleed = self.bleed.max(bleed * scale + 2.0);
                }
                if moved {
                    self.blocked = Some("a transform, a filter or a fixed box");
                }
                (
                    addr,
                    Some(hold(arc, |a, b| {
                        a.get_background() == b.get_background()
                            && a.get_border() == b.get_border()
                            && a.get_box() == b.get_box()
                            && a.get_column() == b.get_column()
                            && a.get_counters() == b.get_counters()
                            && a.get_effects() == b.get_effects()
                            && a.get_font() == b.get_font()
                            && a.get_inherited_box() == b.get_inherited_box()
                            && a.get_inherited_svg() == b.get_inherited_svg()
                            && a.get_inherited_table() == b.get_inherited_table()
                            && a.get_inherited_text() == b.get_inherited_text()
                            && a.get_inherited_ui() == b.get_inherited_ui()
                            && a.get_list() == b.get_list()
                            && a.get_margin() == b.get_margin()
                            && a.get_outline() == b.get_outline()
                            && a.get_padding() == b.get_padding()
                            && a.get_position() == b.get_position()
                            && a.get_svg() == b.get_svg()
                            && a.get_table() == b.get_table()
                            && a.get_text() == b.get_text()
                            && a.get_ui() == b.get_ui()
                    })),
                )
            }
            None => (0, None),
        };
        self.items.insert(node.id, Item { sig: h.finish(), rect, style, hold, volatile });
    }

    /// What has to be painted again to go from `self` (the picture on the card) to `now`.
    pub fn damage(&self, now: &Snapshot) -> Damage {
        if self.scroll != now.scroll || self.doc_sig != now.doc_sig || self.sheets != now.sheets || self.scale_bits != now.scale_bits || self.blocked.is_some() || now.blocked.is_some() {
            return Damage::Full;
        }
        let mut rects: Vec<Rect> = Vec::new();
        // What came (a node made again by a script that wrote the same thing) is the same as what went when it is the
        // same in all that is painted: its signature, its box, its style (by value) and its place among its siblings.
        let bits = |r: Rect| [r[0].to_bits(), r[1].to_bits(), r[2].to_bits(), r[3].to_bits()];
        let mut gone: HashMap<(u64, [u32; 4]), Vec<&Item>> = HashMap::new();
        for (id, old) in &self.items {
            if !now.items.contains_key(id) && !old.volatile {
                gone.entry((old.sig, bits(old.rect))).or_default().push(old);
            }
        }
        for (id, new) in &now.items {
            match self.items.get(id) {
                Some(old) if old.sig == new.sig && old.style == new.style && old.rect == new.rect && !new.volatile => {}
                Some(old) => rects.push(union(old.rect, new.rect)),
                None => {
                    let twin = (!new.volatile)
                        .then(|| gone.get_mut(&(new.sig, bits(new.rect))))
                        .flatten()
                        .and_then(|list| list.iter().position(|o| match (&o.hold, &new.hold) {
                            (Some(a), Some(b)) => (a.same)(&*b.any),
                            // A text has no style of its own (its block's is compared).
                            (None, None) => true,
                            _ => false,
                        }).map(|i| list.swap_remove(i)));
                    if twin.is_none() {
                        rects.push(new.rect);
                    }
                }
            }
        }
        for old in gone.values().flatten() {
            rects.push(old.rect);
        }
        for (id, old) in &self.items {
            if !now.items.contains_key(id) && old.volatile {
                rects.push(old.rect);
            }
        }
        rects.retain(|r| r[2] > r[0] && r[3] > r[1]);
        if rects.is_empty() { Damage::Nothing } else { Damage::Rects(rects) }
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The box of an element, past its borders where its content overflows, in device pixels from the top left of the
/// document.
fn element_box(node: &Node, scale: f32) -> Rect {
    if node.is_non_atomic_inline() {
        return text_box(node, scale);
    }
    let at = node.absolute_position(0.0, 0.0);
    let l = node.final_layout();
    let (x, y) = (at.x * scale, at.y * scale);
    let mut r = [x, y, x + l.size.width * scale, y + l.size.height * scale];
    // What its content overflows (device pixels, from its own corner).
    let o = node.scrollable_overflow();
    if o.x1 > o.x0 && o.y1 > o.y0 {
        r = [r[0].min(x + o.x0 as f32), r[1].min(y + o.y0 as f32), r[2].max(x + o.x1 as f32), r[3].max(y + o.y1 as f32)];
    }
    r
}

/// A text is painted inside the block that holds its lines.
fn text_box(node: &Node, scale: f32) -> Rect {
    match node.inline_root_ancestor() {
        Some(root) => element_box_plain(root, scale),
        None => match node.parent.and_then(|p| Some(node.with(p))) {
            Some(p) => element_box_plain(p, scale),
            None => [0.0; 4],
        },
    }
}

fn element_box_plain(node: &Node, scale: f32) -> Rect {
    let at = node.absolute_position(0.0, 0.0);
    let l = node.final_layout();
    let (x, y) = (at.x * scale, at.y * scale);
    let mut r = [x, y, x + l.size.width * scale, y + l.size.height * scale];
    let o = node.scrollable_overflow();
    if o.x1 > o.x0 && o.y1 > o.y0 {
        r = [r[0].min(x + o.x0 as f32), r[1].min(y + o.y0 as f32), r[2].max(x + o.x1 as f32), r[3].max(y + o.y1 as f32)];
    }
    r
}

/// The regions to paint, as whole device pixels inside the document, with the margin of `bleed`: those that touch
/// are one, and more than `most` of them are one box around all.
pub fn regions(rects: &[Rect], bleed: f32, width: u32, height: u32, most: usize) -> Vec<[u32; 4]> {
    let (w, h) = (width as f32, height as f32);
    let mut out: Vec<Rect> = rects
        .iter()
        .map(|r| [(r[0] - bleed).floor().max(0.0), (r[1] - bleed).floor().max(0.0), (r[2] + bleed).ceil().min(w), (r[3] + bleed).ceil().min(h)])
        .filter(|r| r[2] > r[0] && r[3] > r[1])
        .collect();
    // Merge what touches or lies a hand away (a region is dearer than the pixels between two near ones).
    let near = 16.0;
    loop {
        let mut merged = false;
        'search: for i in 0..out.len() {
            for j in i + 1..out.len() {
                let (a, b) = (out[i], out[j]);
                if a[0] <= b[2] + near && b[0] <= a[2] + near && a[1] <= b[3] + near && b[1] <= a[3] + near {
                    out[i] = union(a, b);
                    out.swap_remove(j);
                    merged = true;
                    break 'search;
                }
            }
        }
        if !merged {
            break;
        }
    }
    while out.len() > most.max(1) {
        let last = out.pop().unwrap();
        out[0] = union(out[0], last);
    }
    out.into_iter().map(|r| [r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32]).collect()
}
