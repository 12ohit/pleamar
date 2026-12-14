//! Measure a row without stamping it. Evaluate the prototype in its original numbering,
//! with this record's inputs in place of the first one's. Only the scratch arrays change.
use super::*;
use crate::lazy::{IdCollector, LazyProto, LazyRuntime, LazySlot, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};
use crate::scene::{Animated, Behavior, Ctx, Instr, PropId, Scene, Spring};
use std::hash::{Hash, Hasher};

#[derive(Default)]
pub(crate) struct Plan {
    binds: Vec<usize>,
    texts: Vec<usize>,
    props: Vec<u32>,
    facts: Vec<u32>,
    words: Vec<u32>,
}

impl Plan {
    fn new(p: &LazyProto, sites: &[LazySlot]) -> Self {
        let mut ids = IdCollector::default();
        let mut plan = Plan::default();
        ids.props.extend([SIZE_W_PLACEHOLDER.0, SIZE_H_PLACEHOLDER.0]);
        for s in sites {
            ids.expr(&s.when);
            ids.opt(&s.selector);
            if let Some(t) = s.text_selector { ids.texts.insert(t.0); }
        }
        // Follow only the inputs of the two lengths. In particular a spinning icon,
        // a hover and the clock do not make a whole conversation measure again.
        loop {
            let before = ids.props.len();
            plan.binds.clear();
            plan.texts.clear();
            for (i, b) in p.behaviors.iter().enumerate().rev() {
                let read = match b {
                    Behavior::Bind { prop, .. } | Behavior::Follow { prop, .. } => ids.props.contains(&prop.0),
                    Behavior::Places { at, .. } => at.iter().any(|a| ids.props.contains(&a.0)),
                    _ => false,
                };
                if read {
                    plan.binds.push(i);
                    ids.behavior(b);
                }
            }
            for (i, instr) in p.instrs.iter().enumerate() {
                if let Instr::Text { content, style, width, measure: Some((w, h)), .. } = instr
                    && (ids.props.contains(&w.0) || ids.props.contains(&h.0))
                {
                    plan.texts.push(i);
                    ids.content(content);
                    ids.opt_kid(width);
                    ids.opt(&style.size);
                    ids.opt(&style.lines_of);
                    ids.opt(&style.weight_of);
                    if let Some(t) = style.family_from { ids.texts.insert(t.0); }
                    for m in &style.marks { ids.expr(&m.from); ids.expr(&m.to); }
                }
            }
            if before == ids.props.len() { break; }
        }
        plan.binds.reverse();
        plan.props = ids.props.into_iter().filter(|&i| (i as usize) < p.src_props).collect();
        plan.facts = ids.facts.into_iter().filter(|&i| (i as usize) < p.src_facts).collect();
        plan.words = ids.texts.into_iter().collect();
        plan
    }

    fn key(&self, slot: &LazySlot, props: &[Animated], facts: &[f32], words: &[String]) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for &i in &self.props { h.write_u32(props[mapped(&slot.row_props, i)].x.to_bits()); }
        for &i in &self.facts { h.write_u32(facts[mapped(&slot.row_facts, i)].to_bits()); }
        for &i in &self.words { words.get(mapped(&slot.row_texts, i)).hash(&mut h); }
        h.finish()
    }

    fn settle(&self, p: &LazyProto, props: &mut [Animated], facts: &[f32]) -> [f32; 2] {
        let mut size = [0.0; 2];
        for _ in 0..6 {
            let mut changed = false;
            for &i in &self.binds {
                match &p.behaviors[i] {
                    Behavior::Bind { prop, to } | Behavior::Follow { prop, to } => {
                        let v = to.eval(Ctx { props, facts, seen: None });
                        match *prop {
                            SIZE_W_PLACEHOLDER => size[0] = v,
                            SIZE_H_PLACEHOLDER => size[1] = v,
                            PropId(k) => {
                                let a = &mut props[k as usize];
                                changed |= a.x != v;
                                a.set(v);
                            }
                        }
                    }
                    Behavior::Places { places, lengths, start, at } => {
                        crate::scene::run_places(places, lengths, start, at, props, facts, |_| {});
                        for id in at {
                            let a = &mut props[id.0 as usize];
                            changed |= a.x != a.target;
                            a.settle();
                        }
                    }
                    _ => {}
                }
            }
            if !changed { break; }
        }
        size
    }
}

/// The size a unit's prototype gives by its own `size:` at its written values, with the site's
/// arguments, before any instance is stamped: for a content-driven height it is 0 (nothing laid out).
fn proto_size_hint(p: &LazyProto, row_props: &[(u32, u32)], row_facts: &[(u32, u32)], props: &[Animated], facts: &[f32]) -> Option<[f32; 2]> {
    // Its own come after those it was read with: the row's, for a branch of it.
    let mut ps: Vec<Animated> = props.iter().take(p.src_props).cloned().collect();
    ps.resize_with(p.src_props, || Animated::at(0.0, Spring::INSTANT));
    ps.extend(p.props.iter().map(|&(_, v, s)| Animated::at(v, s)));
    for &(a, b) in row_props {
        if let (Some(x), Some(v)) = (ps.get_mut(a as usize), props.get(b as usize)) {
            *x = v.clone();
        }
    }
    let mut fs: Vec<f32> = facts.iter().take(p.src_facts).copied().collect();
    fs.resize(p.src_facts, 0.0);
    fs.extend(p.facts.iter().map(|&(_, v)| v));
    for &(a, b) in row_facts {
        if let (Some(x), Some(v)) = (fs.get_mut(a as usize), facts.get(b as usize)) {
            *x = *v;
        }
    }
    let mut size = [0.0f32; 2];
    let mut found = false;
    for b in &p.behaviors {
        if let Behavior::Bind { prop, to } = b {
            match *prop {
                SIZE_W_PLACEHOLDER => {
                    size[0] = to.eval(Ctx { props: &ps, facts: &fs, seen: None });
                    found = true;
                }
                SIZE_H_PLACEHOLDER => {
                    size[1] = to.eval(Ctx { props: &ps, facts: &fs, seen: None });
                    found = true;
                }
                _ => {}
            }
        }
    }
    found.then_some(size)
}

/// What one go at measuring did.
#[derive(Default)]
pub(super) struct Done {
    /// A height changed.
    pub resized: bool,
    /// A row out of sight changed its height: its list must not travel for it.
    pub rest_resized: bool,
    /// A text of a row that is needed now is still being shaped: try again once it is here.
    pub waiting: bool,
    /// Rows out of sight are left for the next rounds.
    pub left: bool,
}

/// `PLEAMAR_LAZY_ROWS_SLOWLY`: in a film too, what is out of sight is measured over the rounds (tests).
pub(super) static SLOWLY: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("PLEAMAR_LAZY_ROWS_SLOWLY").is_some());

/// What a round may take to measure rows that are out of sight.
const REST: Duration = Duration::from_millis(3);
/// The texts of rows out of sight being shaped at once: the ones in sight wait behind them.
const REST_SHAPING: usize = 8;
/// And while the wheel turns, only to ask for the texts of those this many screens around.
const AHEAD: Duration = Duration::from_millis(1);
const AHEAD_SCREENS: f32 = 4.0;

/// Measures the rows that are not stamped and whose size is not known for what their record says
/// now. At rest there is none, and a round only compares each row's key.
///
/// What is needed now is exact before it is drawn: the rows near the view, and, for a list never
/// placed, as many as fill it from where it starts (its end, while it sticks there). In a list that
/// holds what is seen where it is (`keep:`, or `stick:` at its end) the others are placed with a
/// guess, the mean of those measured, and measured over the next rounds (`rest`), a few
/// milliseconds each, nearest first: opening a conversation does not wait for all of it. A list
/// without either would move under the eyes, so all its rows are measured at once; so are they
/// with `whole` (a film does not depend on how fast the machine is). While the wheel turns
/// (`turning`) those out of sight wait, with their texts asked for.
#[allow(clippy::too_many_arguments)]
pub(super) fn measure(scene: &Scene, rt: &mut LazyRuntime, props: &mut Props, facts: &mut Facts, texts: &mut Said,
                      letters: &mut crate::text::Texts, readers: &mut Readers, rest: bool, turning: bool, whole: bool) -> Done {
    let mut out = Done::default();
    if !scene.lazy.slots.iter().any(|s| s.row) {
        return out;
    }
    let scale = letters.scale().to_bits();
    rt.measure_scale = Some(scale);
    // Every one had its size and nothing their sizes read was written since: there it ends, without
    // reading the words of a hundred and fifty records, which standing still was 40 % of ola's CPU.
    let as_now = (rt.generation, texts.said, scale);
    if rest {
        let LazyRuntime { rows_read, rows_written, .. } = rt;
        let mut moved = false;
        for k in 0..2 {
            if k == 0 { props.take_written(LOOK_ROWS, rows_written); } else { facts.take_written(FLOOK_ROWS, rows_written); }
            moved |= rows_read.as_ref().is_none_or(|r| {
                let bits = if k == 0 { &r.0 } else { &r.1 };
                rows_written.iter().any(|&i| bits.get(i as usize >> 6).is_some_and(|w| w & (1 << (i & 63)) != 0))
            });
        }
        if !moved && rt.rows_sized == Some(as_now) {
            return out;
        }
        rt.rows_sized = None;
    }
    let facts: &[f32] = facts;
    let texts: &mut [String] = &mut texts.all;
    let c = Ctx { props, facts, seen: None };
    struct Row { slot: usize, key: u64, list: Option<u32>, near: bool, far: f32, guess: bool }
    let mut rows: Vec<Row> = Vec::new();
    for (i, slot) in scene.lazy.slots.iter().enumerate() {
        if !slot.row || rt.slots[i].block.is_some() {
            continue;
        }
        // (What it measured stays: the record that comes back says the same, and any other, its key.)
        if slot.present.as_ref().is_some_and(|e| !e.is_true(c)) {
            continue;
        }
        let near = slot.when.is_true(c);
        if !rest && !near {
            continue;
        }
        let p = scene.lazy.whole(slot.proto);
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let key = rt.plans.entry(slot.proto).or_insert_with(|| Plan::new(p, sites)).key(slot, props, facts, texts) ^ u64::from(scale);
        if rt.slots[i].measured == Some(key) {
            continue;
        }
        let list = slot.row_scroll.map(|s| s.0);
        let at_end = list.is_some_and(|s| rt.stick_scrolls.get(&s).is_some_and(|f| facts[f.0 as usize] > 0.5));
        let holds = at_end || list.is_some_and(|s| rt.keep_scrolls.contains(&s));
        let placed = list.is_none_or(|s| rt.placed_lists.contains(&s));
        // Not placed yet, the rows come in the order of their records.
        let far = match (placed, &slot.row_at, slot.row_scroll) {
            (true, Some(at), Some(s)) => (at.eval(c) - props[s.0 as usize].x).abs(),
            _ if at_end => -(i as f32),
            _ => i as f32,
        };
        rows.push(Row { slot: i, key, list, near: near && placed, far, guess: holds && !whole });
    }
    if rows.is_empty() {
        if rest {
            rt.rows_sized = Some(as_now);
            if rt.rows_read.is_none() {
                rt.rows_read = Some(rows_read(scene, &mut rt.plans));
            }
        }
        return out;
    }
    // The pieces stamped now say how tall their kind is.
    for (slot, st) in scene.lazy.slots.iter().zip(&rt.slots) {
        if let (Some(_), Some(_), Some(proto), false) = (st.parent, &st.block, st.proto, slot.part) {
            rt.last_sizes.insert(proto, [props[slot.size_w.0 as usize].x, props[slot.size_h.0 as usize].x]);
        }
    }
    rows.sort_by(|a, b| b.near.cmp(&a.near).then(a.far.total_cmp(&b.far)));
    // What each list still has to fill before its first frame: what it shows and a screen around.
    let mut fill: std::collections::HashMap<u32, f32> = Default::default();
    for r in &rows {
        if let Some(l) = r.list && !rt.placed_lists.contains(&l) {
            fill.entry(l).or_insert_with(|| scene.lazy.slots[r.slot].row_seen.as_ref().map_or(0.0, |e| e.eval(c).max(1.0) * 2.0));
        }
    }
    // The mean of the rows measured, by prototype: the guess for the others.
    let mut mean: std::collections::HashMap<u32, (f32, f32, f32)> = Default::default();
    for (slot, st) in scene.lazy.slots.iter().zip(&rt.slots) {
        if slot.row && st.measured.is_some() {
            if let Some(f) = slot.row_scroll.and_then(|s| fill.get_mut(&s.0)) {
                *f -= props[slot.size_h.0 as usize].x;
            }
            let m = mean.entry(slot.proto).or_default();
            *m = (m.0 + 1.0, props[slot.size_w.0 as usize].x, m.2 + props[slot.size_h.0 as usize].x);
        }
    }

    letters.need_anew();
    // (A round that brought rows, or that measures those in sight, has enough with that.)
    let mut calm = !rest || std::mem::replace(&mut rt.rows_calm, rt.generation) == rt.generation;
    let started = std::time::Instant::now();
    let mut scratch: Option<(u32, Vec<Animated>, Vec<f32>)> = None;
    let mut shaping = 0;
    let mut guessed = Vec::new();
    for r in &rows {
        let slot = &scene.lazy.slots[r.slot];
        let filling = r.list.is_some_and(|l| fill.get(&l).is_some_and(|f| *f > 0.0));
        let now = r.near || filling || !r.guess;
        // While the wheel turns, the texts of the rows it is coming to are asked for, once, and
        // their heights are left for when it is their turn: by then nobody waits for the workshop.
        calm &= !now;
        let ahead = turning && rest && calm && rt.slots[r.slot].asked != Some(r.key)
            && slot.row_seen.as_ref().is_some_and(|e| r.far < AHEAD_SCREENS * e.eval(Ctx { props, facts, seen: None }));
        if !now && (out.waiting || !rest || (turning && !ahead) || shaping >= REST_SHAPING || started.elapsed() >= if ahead { AHEAD } else { REST }) {
            out.left = true;
            if !rt.slots[r.slot].sized { guessed.push(r.slot); }
            continue;
        }
        let p = scene.lazy.whole(slot.proto);
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = &rt.plans[&slot.proto];
        if scratch.as_ref().is_none_or(|s| s.0 != slot.proto) {
            scratch = Some((slot.proto, props.get(..p.src_props).unwrap().to_vec(), facts[..p.src_facts].to_vec()));
        }
        let (_, ps, fs) = scratch.as_mut().unwrap();
        ps.truncate(p.src_props);
        ps.extend(p.props.iter().map(|&(_, v, s)| Animated::at(v, s)));
        fs.truncate(p.src_facts);
        fs.extend(p.facts.iter().map(|&(_, v)| v));
        for &(a, b) in &slot.row_props { ps[a as usize] = props[b as usize].clone(); }
        for &(a, b) in &slot.row_facts { fs[a as usize] = facts[b as usize]; }
        // Its record's words, where the prototype reads the first one's; put back below.
        for &(a, b) in &slot.row_texts { texts.swap(a as usize, b as usize); }
        for (ordinal, site) in sites.iter().enumerate() {
            let size = site_size(scene, rt, r.slot, site, ordinal as u32, ps, fs, texts);
            for (id, v) in [(site.size_w, size[0]), (site.size_h, size[1])] {
                if let Some(a) = ps.get_mut(id.0 as usize) {
                    *a = Animated::at(v, Spring::INSTANT);
                }
            }
        }
        let mut size = plan.settle(p, ps, fs);
        let mut pending = false;
        for _ in 0..4 {
            let mut again = false;
            pending = false;
            for &j in &plan.texts {
                let instr = &p.instrs[j];
                let Instr::Text { measure: Some((w, h)), .. } = instr else { continue };
                let k = crate::gpu::measured_key(instr, Ctx { props: ps, facts: fs, seen: None }, texts);
                if let Some((x, y)) = letters.measure(k, now) {
                    for (id, v) in [(*w, x), (*h, y)] {
                        let a = &mut ps[id.0 as usize];
                        again |= a.x != v;
                        a.set(v);
                    }
                } else {
                    pending = true;
                }
            }
            if !again { break; }
            size = plan.settle(p, ps, fs);
        }
        for &(a, b) in slot.row_texts.iter().rev() { texts.swap(a as usize, b as usize); }
        rt.total_measures += 1;
        if ahead {
            rt.slots[r.slot].asked = Some(r.key);
            out.left = true;
            shaping += usize::from(pending);
            if !rt.slots[r.slot].sized { guessed.push(r.slot); }
            continue;
        }
        if pending {
            if now { out.waiting = true; } else { out.left = true; shaping += 1; }
            if !rt.slots[r.slot].sized { guessed.push(r.slot); }
            // (What it fills of the first screen is not known yet: a line or two, at the least.)
            if let Some(f) = r.list.and_then(|l| fill.get_mut(&l)) { *f -= size[1].max(40.0); }
            continue;
        }
        if let Some(f) = r.list.and_then(|l| fill.get_mut(&l)) {
            *f -= size[1].max(0.0);
        }
        let m = mean.entry(slot.proto).or_default();
        *m = (m.0 + 1.0, size[0], m.2 + size[1]);
        if set_size(slot, size, props, readers) {
            out.resized = true;
            out.rest_resized |= !now;
        }
        let st = &mut rt.slots[r.slot];
        st.text_sizes.clear();
        for &j in &plan.texts {
            if let Instr::Text { measure: Some((w, h)), .. } = &p.instrs[j] {
                for &id in [w, h] {
                    if let Some(t) = (id.0 as usize).checked_sub(p.src_props) {
                        st.text_sizes.push((t, ps[id.0 as usize].x));
                    }
                }
            }
        }
        st.sized = true;
        st.measured = Some(r.key);
    }
    if out.waiting {
        return out;
    }
    rt.placed_lists.extend(fill.into_keys());
    for i in guessed {
        let slot = &scene.lazy.slots[i];
        let Some(&(n, w, h)) = mean.get(&slot.proto) else { continue };
        out.resized |= set_size(slot, [w, (h / n).round()], props, readers);
        rt.slots[i].sized = true;
    }
    out
}

/// What the sizes of the rows read (`Plan::key`), and whether each is there: see `LazyRuntime::rows_read`.
fn rows_read(scene: &Scene, plans: &mut std::collections::HashMap<u32, Plan>) -> (Vec<u64>, Vec<u64>) {
    let mut bits = (Vec::new(), Vec::new());
    let mut set = |facts: bool, i: usize| {
        let b: &mut Vec<u64> = if facts { &mut bits.1 } else { &mut bits.0 };
        if b.len() <= i >> 6 {
            b.resize((i >> 6) + 1, 0);
        }
        b[i >> 6] |= 1 << (i & 63);
    };
    for slot in scene.lazy.slots.iter().filter(|s| s.row) {
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = plans.entry(slot.proto).or_insert_with(|| Plan::new(scene.lazy.whole(slot.proto), sites));
        let mut there = IdCollector::default();
        there.opt(&slot.present);
        for i in plan.props.iter().map(|&i| mapped(&slot.row_props, i)).chain(there.props.iter().map(|&i| i as usize)) {
            set(false, i);
        }
        for i in plan.facts.iter().map(|&i| mapped(&slot.row_facts, i)).chain(there.facts.iter().map(|&i| i as usize)) {
            set(true, i);
        }
    }
    bits
}

/// A prototype's number, as this row has it.
fn mapped(ids: &[(u32, u32)], i: u32) -> usize {
    ids.binary_search_by_key(&i, |a| a.0).map_or(i, |k| ids[k].1) as usize
}

fn set_size(slot: &LazySlot, size: [f32; 2], props: &mut Props, readers: &mut Readers) -> bool {
    let mut changed = false;
    for (id, v) in [slot.size_w, slot.size_h].into_iter().zip(size) {
        if props[id.0 as usize].x != v {
            props.set(id.0 as usize, v);
            readers.touch(id);
            changed = true;
        }
    }
    changed
}

/// The height of a piece no instance of which was ever seen and whose `size:` depends on what it
/// holds. Taken as nothing, a first screen of them would stamp rows that are far below it.
const UNKNOWN_PIECE: f32 = 160.0;

/// The size of a piece inside a row that is not stamped: what it had the last time this row was,
/// or else the last one any instance of that piece had, or what its own `size:` gives.
#[allow(clippy::too_many_arguments)]
fn site_size(scene: &Scene, rt: &LazyRuntime, row: usize, site: &LazySlot, ordinal: u32, ps: &[Animated], fs: &[f32], texts: &[String]) -> [f32; 2] {
    let c = Ctx { props: ps, facts: fs, seen: None };
    let choices = scene.lazy.choices(site);
    let choice = if choices.is_empty() { None } else { picked_choice(site, choices, c, texts) };
    if !site.when.is_true(c) || (choice.is_none() && !choices.is_empty()) {
        return [0.0; 2];
    }
    let (proto, row_props, row_facts) = match choice.and_then(|k| choices.get(k)) {
        Some(ch) => (ch.proto, &ch.row_props[..], &ch.row_facts[..]),
        None => (site.proto, &site.row_props[..], &site.row_facts[..]),
    };
    rt.slots[row].site_sizes.iter().find(|s| (s.0, s.1) == (ordinal, proto)).map(|s| s.2)
        .or_else(|| rt.last_sizes.get(&proto).copied())
        .or_else(|| scene.lazy.protos.get(proto as usize).and_then(|p| proto_size_hint(p.whole.as_deref().unwrap_or(p), row_props, row_facts, ps, fs)).filter(|s| s[1] >= 0.5))
        .unwrap_or([0.0, UNKNOWN_PIECE])
}
