//! Measure a row without stamping it. Evaluate the prototype in its original numbering,
//! with this record's inputs in place of the first one's. Only the scratch arrays change.
use super::*;
use crate::lazy::{IdCollector, LazyProto, LazyRuntime, LazySlot, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};
use crate::scene::{Animated, Behavior, Ctx, Instr, PropId, Scene};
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

pub(super) fn measure(scene: &Scene, rt: &mut LazyRuntime, props: &mut Props, facts: &[f32], texts: &[String],
                      letters: &mut crate::text::Texts, readers: &mut Readers) -> (bool, bool) {
    let mut scratch = None;
    let mut previous = None;
    let (mut changed, mut waiting) = (false, false);
    for (i, slot) in scene.lazy.slots.iter().enumerate() {
        if !slot.row || rt.slots[i].block.is_some() || slot.present.as_ref().is_some_and(|e| !e.is_true(Ctx { props, facts, seen: None })) { continue; }
        let p = &scene.lazy.protos[slot.proto as usize];
        let sites = scene.lazy.nested.get(&slot.proto).map_or(&[][..], Vec::as_slice);
        let plan = rt.plans.entry(slot.proto).or_insert_with(|| Plan::new(p, sites));
        let state = &mut rt.slots[i];
        let key = plan.key(slot, props, facts, texts) ^ u64::from(letters.scale().to_bits());
        if state.measured == Some(key) { continue; }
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
        let c = Ctx { props: ps, facts: fs, seen: None };
        let has_piece = sites.iter().any(|s| {
            let choices = scene.lazy.choices(s);
            s.when.is_true(c) && (choices.is_empty() || picked_choice(s, choices, c, ts).is_some())
        });
        changed |= state.has_piece != has_piece;
        state.has_piece = has_piece;
        if pending { waiting = true; continue; }
        for (id, v) in [slot.size_w, slot.size_h].into_iter().zip(size) {
            if props[id.0 as usize].x != v {
                props.set(id.0 as usize, v);
                readers.touch(id);
                changed = true;
            }
        }
        state.text_sizes.clear();
        for &j in &plan.texts {
            if let Instr::Text { measure: Some((w, h)), .. } = &p.instrs[j] {
                for &id in [w, h] {
                    if let Some(k) = (id.0 as usize).checked_sub(p.src_props) {
                        state.text_sizes.push((k, ps[id.0 as usize].x));
                    }
                }
            }
        }
        if !state.seen_record && size != before {
            rt.first_sizes.push((i, before, size));
        }
        state.seen_record = true;
        state.measured = Some(key);
        rt.total_measures += 1;
    }
    (changed, waiting)
}
