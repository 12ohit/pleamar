//! Measure a row without stamping it. Evaluate the prototype in its original numbering,
//! with this record's inputs in place of the first one's. Only the scratch arrays change.
//!
//! A row whose piece is far is not attached to learn its height: the last size an instance of
//! that piece measured is used instead (`LazyRuntime::last_sizes`, or the one the unit's own
//! `size:` gives). Rows are measured nearest to what the list shows first, from the end while it
//! is stuck there, so the texts the first frame needs are the ones shaped first.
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
        fn mapped(ids: &[(u32, u32)], i: u32) -> usize {
            ids.binary_search_by_key(&i, |a| a.0).map_or(i, |k| ids[k].1) as usize
        }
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
fn proto_size_hint(p: &LazyProto, site: &LazySlot, props: &[Animated], facts: &[f32]) -> Option<[f32; 2]> {
    let mut ps: Vec<Animated> = p.props.iter().map(|&(_, v, s)| Animated::at(v, s)).collect();
    for &(a, b) in &site.row_props {
        if let (Some(x), Some(v)) = (ps.get_mut(a as usize), props.get(b as usize)) {
            *x = v.clone();
        }
    }
    let mut fs: Vec<f32> = p.facts.iter().map(|&(_, v)| v).collect();
    for &(a, b) in &site.row_facts {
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

/// Measures the rows shown: the first frame (`cover`) covers what the list shows whatever the time
/// it takes (from the end while it is stuck there), nearest first. What is in sight is waited for
/// (its size must be exact in the paint); the rest is measured with the last size known and its
/// text asked for in the background, never waited for. Returns whether a size changed, whether a
/// text of what is in sight is still being shaped, and whether rows are left for another frame.
pub(super) fn measure(scene: &Scene, rt: &mut LazyRuntime, props: &mut Props, facts: &[f32], texts: &[String],
                      letters: &mut crate::text::Texts, readers: &mut Readers) -> (bool, bool, bool) {
    let c = Ctx { props, facts, seen: None };
    let mut order: Vec<(f32, usize)> = Vec::new();
    for (i, slot) in scene.lazy.slots.iter().enumerate() {
        if !slot.row || rt.slots[i].block.is_some() { continue; }
        if slot.present.as_ref().is_some_and(|e| !e.is_true(c)) { continue; }
        order.push((slot.row_at.as_ref().map_or(i as f32, |e| e.eval(c)), i));
    }
    if order.is_empty() {
        return (false, false, false);
    }
    // Which lists are stuck at their end now: their rows are measured from the end, which is
    // what the first frame shows; the rest, nearest to the scroll first.
    let mut stuck = std::collections::HashSet::new();
    for b in &scene.behaviors {
        if let Behavior::Stick { scroll, pinned, .. } = b
            && facts.get(pinned.0 as usize).is_some_and(|v| *v > 0.5)
        {
            stuck.insert(scroll.0);
        }
    }
    for (key, i) in &mut order {
        *key = match scene.lazy.slots[*i].row_scroll {
            Some(s) if stuck.contains(&s.0) => -*key,
            Some(s) => (*key - props[s.0 as usize].x).abs(),
            None => *key,
        };
    }
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total = order.len();
    let mut scratch = None;
    let mut previous = None;
    let (mut changed, mut waiting, mut done) = (false, false, 0);
    for (n, &(_, i)) in order.iter().enumerate() {
        let slot = &scene.lazy.slots[i];
        let p = &scene.lazy.protos[slot.proto as usize];
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = rt.plans.entry(slot.proto).or_insert_with(|| Plan::new(p, sites));
        let scope = &mut rt.slots[i];
        let key = plan.key(slot, props, facts, texts) ^ u64::from(letters.scale().to_bits());
        if scope.measured == Some(key) { done = n + 1; continue; }
        if previous != Some(slot.proto) {
            previous = Some(slot.proto);
            scratch = Some((props.get(..p.src_props).unwrap().to_vec(), facts[..p.src_facts].to_vec(), texts.to_vec()));
        }
        let (ps, fs, ts) = scratch.as_mut().unwrap();
        ps.truncate(p.src_props);
        ps.extend(p.props.iter().map(|&(_, v, s)| Animated::at(v, s)));
        fs.truncate(p.src_facts);
        fs.extend(p.facts.iter().map(|&(_, v)| v));
        for &(a, b) in &slot.row_props { ps[a as usize] = props[b as usize].clone(); }
        for &(a, b) in &slot.row_facts { fs[a as usize] = facts[b as usize]; }
        for &(a, b) in &slot.row_texts { ts[a as usize].clone_from(&texts[b as usize]); }
        // A piece this row shows, but whose row is far: its size as last measured (or the one its
        // own `size:` gives), so the row's height is the one it will have without stamping a piece
        // only to learn it.
        for site in sites {
            let c = Ctx { props: ps, facts: fs, seen: None };
            let choices = scene.lazy.choices(site);
            let on = site.when.is_true(c) && (choices.is_empty() || picked_choice(site, choices, c, ts).is_some());
            let known = on.then(|| {
                rt.last_sizes.get(&site.proto).copied().or_else(|| {
                    scene.lazy.protos.get(site.proto as usize).and_then(|q| proto_size_hint(q, site, &ps[..p.src_props.min(ps.len())], fs))
                })
            }).flatten();
            let size = known.unwrap_or([0.0; 2]);
            for (id, v) in [(site.size_w, size[0]), (site.size_h, size[1])] {
                if let Some(a) = ps.get_mut(id.0 as usize) {
                    *a = Animated::at(v, Spring::INSTANT);
                }
            }
        }
        let mut size = plan.settle(p, ps, fs);
        let before = size;
        let mut pending = false;
        for _ in 0..4 {
            let mut again = false;
            for &j in &plan.texts {
                let instr = &p.instrs[j];
                let Instr::Text { measure: Some((w, h)), .. } = instr else { continue };
                let k = crate::gpu::measured_key(instr, Ctx { props: ps, facts: fs, seen: None }, ts);
                if let Some((x, y)) = letters.measure(k) {
                    for (id, v) in [(*w, x), (*h, y)] {
                        let a = &mut ps[id.0 as usize];
                        again |= a.x != v;
                        a.set(v);
                    }
                } else { pending = true; }
            }
            if !again { break; }
            size = plan.settle(p, ps, fs);
        }
        done = n + 1;
        if pending { waiting = true; continue; }
        for (id, v) in [slot.size_w, slot.size_h].into_iter().zip(size) {
            if props[id.0 as usize].x != v {
                props.set(id.0 as usize, v);
                readers.touch(id);
                changed = true;
            }
        }
        scope.text_sizes.clear();
        for &j in &plan.texts {
            if let Instr::Text { measure: Some((w, h)), .. } = &p.instrs[j] {
                for &id in [w, h] {
                    if let Some(k) = (id.0 as usize).checked_sub(p.src_props) {
                        scope.text_sizes.push((k, ps[id.0 as usize].x));
                    }
                }
            }
        }
        if !scope.seen_record && size != before {
            rt.first_sizes.push((i, before, size));
        }
        scope.seen_record = true;
        scope.measured = Some(key);
        rt.total_measures += 1;
    }
    (changed, waiting, done < total)
}
