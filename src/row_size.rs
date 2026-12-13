//! Measure a row without stamping it. Evaluate the prototype in its original numbering,
//! with this record's inputs in place of the first one's. Only the scratch arrays change.
//!
//! A row whose piece is far is not attached to learn its height: the size that row measured for
//! that site and candidate when it was last seen is used (`LazyRuntime::site_sizes`), then the last
//! size any instance of the candidate measured (`last_sizes`), then the size the unit's own `size:`
//! gives (`proto_size_hint`). What is in sight (and a screen around) is measured exact before the
//! paint; the rest is measured with those sizes over the next frames, about 3 ms each, nearest to
//! what each list shows first (from the end while it is stuck there).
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
fn proto_size_hint(p: &LazyProto, row_props: &[(u32, u32)], row_facts: &[(u32, u32)], props: &[Animated], facts: &[f32]) -> Option<[f32; 2]> {
    let mut ps: Vec<Animated> = p.props.iter().map(|&(_, v, s)| Animated::at(v, s)).collect();
    for &(a, b) in row_props {
        if let (Some(x), Some(v)) = (ps.get_mut(a as usize), props.get(b as usize)) {
            *x = v.clone();
        }
    }
    let mut fs: Vec<f32> = p.facts.iter().map(|&(_, v)| v).collect();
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

/// Whether anything a row's size reads may have changed: the font scale, a record that appeared or
/// went, a row never measured, or a row list that moved. At rest this is all it does: idle frames
/// measure nothing (`PLEAMAR_LAZY_ROWS=0` costs the same).
pub(super) fn needed(scene: &Scene, rt: &mut LazyRuntime, props: &Props, facts: &[f32], texts: &[String], letters: &crate::text::Texts) -> bool {
    if rt.measure_scale != Some(letters.scale().to_bits()) {
        return true;
    }
    let c = Ctx { props, facts, seen: None };
    for (i, slot) in scene.lazy.slots.iter().enumerate() {
        if !slot.row || rt.slots[i].block.is_some() {
            continue;
        }
        let present = !slot.present.as_ref().is_some_and(|e| !e.is_true(c));
        if present != rt.slots[i].present_seen {
            return true;
        }
        if !present {
            continue;
        }
        if let Some(s) = slot.row_scroll
            && rt.scroll_seen.get(&s.0).copied() != Some(props[s.0 as usize].x)
        {
            return true;
        }
        // Its record's size inputs, as they are now: a key that changed is measured again.
        let p = &scene.lazy.protos[slot.proto as usize];
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = rt.plans.entry(slot.proto).or_insert_with(|| Plan::new(p, sites));
        let key = plan.key(slot, props, facts, texts) ^ u64::from(letters.scale().to_bits());
        if rt.slots[i].measured != Some(key) {
            return true;
        }
    }
    false
}

/// Measures the rows the frame needs. What is in sight (and a screen around), and the first frame
/// of a list (from the end while it is stuck there, until its view is covered), are measured exact
/// and waited for; any other present row takes the size it last measured (or the candidate's last,
/// or its `size:`), and is measured again later, within `deadline`. Returns whether a size
/// changed, whether a text of what is in sight is still being shaped, and whether rows are left.
pub(super) fn measure(scene: &Scene, rt: &mut LazyRuntime, props: &mut Props, facts: &[f32], texts: &[String],
                      letters: &mut crate::text::Texts, readers: &mut Readers, deadline: std::time::Instant) -> (bool, bool, bool) {
    rt.measure_scale = Some(letters.scale().to_bits());
    let c = Ctx { props, facts, seen: None };
    let mut order: Vec<(f32, usize)> = Vec::new();
    for (i, slot) in scene.lazy.slots.iter().enumerate() {
        if !slot.row || rt.slots[i].block.is_some() {
            continue;
        }
        let present = !slot.present.as_ref().is_some_and(|e| !e.is_true(c));
        if !present {
            rt.slots[i].present_seen = false;
            continue;
        }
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
    // What each list shows, to know when its first frame has been covered.
    let mut need: std::collections::HashMap<Option<u32>, f32> = std::collections::HashMap::new();
    let mut covered: std::collections::HashMap<Option<u32>, f32> = std::collections::HashMap::new();
    {
        let c = Ctx { props, facts, seen: None };
        for (_, i) in &order {
            let slot = &scene.lazy.slots[*i];
            let k = slot.row_scroll.map(|s| s.0);
            need.entry(k).or_insert_with(|| slot.row_seen.as_ref().map_or(0.0, |e| e.eval(c).max(0.0)));
            covered.entry(k).or_insert(0.0);
        }
    }

    let mut scratch = None;
    let mut previous = None;
    let (mut changed, mut waiting, mut measured, mut done, mut more) = (false, false, false, 0, false);
    for (n, &(_, i)) in order.iter().enumerate() {
        let slot = &scene.lazy.slots[i];
        let k = slot.row_scroll.map(|s| s.0);
        let list_covered = k.is_none_or(|k| rt.covered_scrolls.contains(&k));
        let uncovered = !list_covered && need.get(&k).is_some_and(|v| covered.get(&k).copied().unwrap_or(0.0) < *v);
        let just_present = !rt.slots[i].present_seen;
        let _ = (uncovered, list_covered, just_present);
        let full = true;
        measured = true;
        let p = &scene.lazy.protos[slot.proto as usize];
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = rt.plans.entry(slot.proto).or_insert_with(|| Plan::new(p, sites));
        let key = plan.key(slot, props, facts, texts) ^ u64::from(letters.scale().to_bits());
        let key = key ^ 0; // (the row's key, as `SlotState::measured` keeps it)
        if rt.slots[i].measured == Some(key) && !just_present { done = n + 1; continue; }
        rt.slots[i].present_seen = true;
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
        // A piece this row shows but whose row is far: the size this row measured for that site
        // and candidate when it was last seen, then that candidate's last size, then the size its
        // own `size:` gives. A piece is stamped only when its row is near.
        let mut unknown_piece = false;
        for (ordinal, site) in sites.iter().enumerate() {
            let c = Ctx { props: ps, facts: fs, seen: None };
            let choices = scene.lazy.choices(site);
            let choice = if choices.is_empty() { None } else { picked_choice(site, choices, c, ts) };
            let on = site.when.is_true(c) && (choices.is_empty() || choice.is_some());
            let (cand, rp, rf) = match choice.and_then(|ix| choices.get(ix)) {
                Some(ch) => (ch.proto, &ch.row_props[..], &ch.row_facts[..]),
                None => (site.proto, &site.row_props[..], &site.row_facts[..]),
            };
            let known = on.then(|| {
                rt.site_sizes
                    .get(&LazyRuntime::site_key(key, ordinal as u32, cand))
                    .copied()
                    .or_else(|| rt.last_sizes.get(&cand).copied())
                    .or_else(|| scene.lazy.protos.get(cand as usize).and_then(|q| proto_size_hint(q, rp, rf, &ps[..p.src_props.min(ps.len())], fs)))
            }).flatten();
            unknown_piece |= on && known.is_none_or(|x| x[1].abs() < 0.5);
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
        if pending && full { waiting = true; continue; }
        for (id, v) in [slot.size_w, slot.size_h].into_iter().zip(size) {
            if props[id.0 as usize].x != v {
                props.set(id.0 as usize, v);
                readers.touch(id);
                changed = true;
            }
        }
        if full {
            if !list_covered {
                // A piece never measured is about what is shown until one is: one screen, not its
                // unknown height.
                let add = if unknown_piece { need.get(&k).copied().unwrap_or(0.0) } else { size[1].max(0.0) };
                *covered.entry(k).or_insert(0.0) += add;
            }
            let scope = &mut rt.slots[i];
            scope.text_sizes.clear();
            for &j in &plan.texts {
                if let Instr::Text { measure: Some((w, h)), .. } = &p.instrs[j] {
                    for &id in [w, h] {
                        if let Some(t) = (id.0 as usize).checked_sub(p.src_props) {
                            scope.text_sizes.push((t, ps[id.0 as usize].x));
                        }
                    }
                }
            }
            if !scope.seen_record && size != before {
                rt.first_sizes.push((i, before, size));
            }
            scope.seen_record = true;
            scope.measured = if pending { None } else { Some(key) };
        } else {
            // Its texts are ready: the size is exact too, and it may be attached when it is near.
            rt.slots[i].measured = if pending { None } else { Some(key) };
            more = true;
        }
        rt.total_measures += 1;
    }
    for (k, v) in &need {
        if covered.get(k).copied().unwrap_or(0.0) >= *v || !more {
            if let Some(k) = k {
                rt.covered_scrolls.insert(*k);
            }
        }
    }
    for (_, i) in &order {
        if let Some(s) = scene.lazy.slots[*i].row_scroll {
            rt.scroll_seen.insert(s.0, props[s.0 as usize].x);
        }
    }
    (changed, waiting, done < total || more)
}
