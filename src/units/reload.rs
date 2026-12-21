//! Track H (F2 of `docs/design-units.md`): hot reload of one unit in a running scene.
//!
//! When the files that changed are only a unit's (its `.plm`, what it imports), the scene is not
//! read again: the unit is loaded again (`units::load`: compiled, or found by its key), and in the
//! running scene its proto is replaced by the new one and each of its instances detached and
//! attached again from it in the same frame (`swap_in`, then `render::sync_lazy_branches`). The
//! host is not touched: its facts, texts, properties and rules stay as they are.
//!
//! - Two threads: the scene's watcher decides (`plan`, with what it knows of the scene on screen,
//!   `Mounted`), the render swaps (`swap_in`) and says whether it could.
//! - What the host compiled for the mount has to fit the new unit: the same interface (parameters,
//!   texts, facts, models, events, their starting values) and the same things of its own the host
//!   holds for it (texts, images, shaders, fonts). Every name the new unit reads has to be one the
//!   instance already maps, or a global the host has. Else the whole scene is read again, as before.
//! - A unit that does not compile now: the one running stays, and the error is shown as a scene's.
//! - A file it carries that is not a `.plm` (an image, a shader): the whole scene is read again
//!   (its pictures are made again with it), and the unit is compiled again (its key has the bytes).
//! - An instance's own properties and facts start from the values they had, by name, where the new
//!   one has the name (`LazyRuntime::carry`); its interface is the host's and stays.

use super::{UnitProto, UnitSource};
use crate::lazy::{LazyRuntime, LazySlot};
use crate::scene::Scene;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the scene's watcher knows of the units of the scene on screen.
#[derive(Clone, Debug, Default)]
pub struct Mounted {
    pub host_files: Vec<PathBuf>,
    pub sources: Vec<UnitSource>,
    pub deferred: Vec<super::DeferredUnit>,
    /// The scene's translations: a unit is compiled again with them, as the scene compiled it.
    pub translations: Option<Arc<crate::scene::Translations>>,
}

impl Mounted {
    pub fn of(e: &Scene) -> Mounted {
        let translations = (!e.translations.is_empty() && !(e.lazy.unit_sources.is_empty() && e.lazy.deferred_units.is_empty())).then(|| Arc::new(e.translations.clone()));
        Mounted { host_files: e.lazy.host_files.clone(), sources: e.lazy.unit_sources.clone(), deferred: e.lazy.deferred_units.clone(), translations }
    }
}

/// One unit to swap: what the scene runs with, and what it is now.
#[derive(Clone, Debug)]
pub struct Swap {
    pub old: Arc<UnitProto>,
    pub new: Arc<UnitProto>,
    pub path: PathBuf,
}

/// What a change of files is to the units of a scene.
#[derive(Debug)]
pub enum Plan {
    /// Not only units' files (or no unit): the scene is read again.
    NotUnits,
    /// Only units' files, but one of them does not fit what the host compiled: read again, why.
    Whole(String),
    /// A unit does not compile: the one running stays. The error, ready to show.
    Broken(String),
    /// Swap these (none: the units are as they were, nothing to do).
    Swap(Vec<Swap>, Vec<super::DeferredUnit>),
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

/// What to do with `changed` files of a scene that mounts `m`.
pub fn plan(m: &Mounted, changed: &[PathBuf]) -> Plan {
    if (m.sources.is_empty() && m.deferred.is_empty()) || changed.is_empty() {
        return Plan::NotUnits;
    }
    let cache = super::cache::UnitCache::global();
    // Each source's files as they are now, and what it carried when it was compiled.
    let mut olds: Vec<Option<Arc<UnitProto>>> = Vec::with_capacity(m.sources.len());
    let mut files: Vec<Vec<PathBuf>> = Vec::with_capacity(m.sources.len());
    for s in &m.sources {
        olds.push(cache.by_key(s.key));
        let mut f: Vec<PathBuf> = crate::language::unit_files::unit_files(&s.path).map(|v| v.into_iter().map(|(p, _)| canonical(&p)).collect()).unwrap_or_default();
        f.push(s.path.clone());
        if let Some(source) = m.deferred.iter().find(|d| d.path == s.path && d.component == s.component && d.shared == s.shared) {
            f.extend(source.files.iter().filter(|p| p.extension().is_none_or(|x| x != "luau")).cloned());
        }
        // The library written for an include is not a file: the include's own is the unit's.
        if let Some(real) = crate::language::include_units::real_of(&s.path) {
            f.push(canonical(&real));
        }
        files.push(f);
    }
    let mut touched: Vec<usize> = Vec::new();
    let mut carried_changed = false;
    let mut refresh = Vec::new();
    for c in changed {
        let c = canonical(c);
        if m.host_files.contains(&c) {
            return Plan::NotUnits;
        }
        let mut found = false;
        for (k, s) in m.sources.iter().enumerate() {
            let plm = files[k].contains(&c) || olds[k].as_ref().is_some_and(|o| o.iface.imports.iter().any(|i| canonical(i) == c));
            let asset = olds[k].as_ref().is_some_and(|o| o.assets.iter().any(|(a, _)| canonical(a) == c));
            if plm || asset {
                found = true;
                carried_changed |= asset && !plm;
                if !touched.contains(&k) {
                    touched.push(k);
                }
            }
            let _ = s;
        }
        for source in &m.deferred {
            if !source.files.contains(&c) {
                continue;
            }
            found = true;
            if refresh.iter().any(|f: &super::DeferredUnit| f.path == source.path && f.component == source.component) {
                continue;
            }
            let fresh = crate::language::deferred_source(&source.path, &source.component, source.shared.clone());
            if source.interface != fresh.interface {
                if let Some(error) = fresh.error {
                    // A broken drawing must keep the last good interface, including for a
                    // unit that has never been shown. Its first use will report the error.
                    if !m.sources.iter().any(|s| s.path == source.path && s.component == source.component) {
                        refresh.push(super::DeferredUnit { error: Some(error), ..source.clone() });
                        continue;
                    }
                    return Plan::Broken(error);
                }
                return Plan::Whole(format!("{}: its interface changed", source.path.display()));
            }
            if !m.sources.iter().any(|s| s.path == source.path && s.component == source.component) {
                refresh.push(fresh);
            }
        }
        if !found {
            return Plan::NotUnits;
        }
    }
    let mut swaps = Vec::new();
    for k in touched {
        let s = &m.sources[k];
        // An include made a unit: its library is written again from its file, against the names it was
        // written with; if what it declares for the host changed, the host is read again.
        let virt = crate::language::include_units::real_of(&s.path).is_some();
        if virt {
            if let Err(why) = crate::language::include_units::rebuild(&s.path) {
                return Plan::Whole(why);
            }
        }
        // Compiled as the host compiled it: with the file it shares, if it shares one.
        let shared = match (virt, s.shared.as_deref().map(super::read_shared).transpose()) {
            (true, _) => crate::language::include_units::spec(&s.path).map(|v| v.shared.clone()),
            (false, Ok(sh)) => sh,
            (false, Err(e)) => return Plan::Broken(e),
        };
        let new = match super::with_host_translations(m.translations.clone(), || super::load_shared(&s.path, Some(&s.component), shared.as_ref())) {
            Ok(u) => u,
            Err(e) => return Plan::Broken(e),
        };
        let Some(old) = olds[k].clone() else {
            return Plan::Whole(format!("{}: the unit the scene runs with is not known here", s.path.display()));
        };
        if new.key == old.key {
            continue;
        }
        if carried_changed {
            return Plan::Whole(format!("{}: a file it carries (an image, a shader, a font) changed", s.path.display()));
        }
        if let Err(why) = fits(&old, &new) {
            return Plan::Whole(format!("{}: {why}", s.path.display()));
        }
        swaps.push(Swap { old, new, path: s.path.clone() });
    }
    Plan::Swap(swaps, refresh)
}

/// Whether what the host compiled for `old` fits `new`: the same interface, the same things of
/// its own the host holds for it.
pub fn fits(old: &UnitProto, new: &UnitProto) -> Result<(), String> {
    let (a, b) = (&old.iface, &new.iface);
    if a.component != b.component {
        return Err("another component".into());
    }
    if a.logic != b.logic || a.permissions != b.permissions || a.imported_logics != b.imported_logics {
        return Err("its logic or what it asks for changed".into());
    }
    if a.params != b.params {
        return Err("its parameters changed".into());
    }
    if a.texts != b.texts || a.facts != b.facts || a.models != b.models || a.events != b.events {
        return Err("its interface (text, fact, model, event) changed".into());
    }
    if a.text_values != b.text_values || a.fact_values != b.fact_values {
        return Err("what its interface starts with changed".into());
    }
    if old.own_texts != new.own_texts {
        return Err("the texts it brings changed".into());
    }
    let dbg = |x: &dyn std::fmt::Debug| format!("{x:?}");
    if dbg(&old.own_images) != dbg(&new.own_images) {
        return Err("its images changed".into());
    }
    if old.shaders.len() != new.shaders.len() || old.shaders.iter().zip(&new.shaders).any(|(x, y)| x.code != y.code) {
        return Err("its shaders changed".into());
    }
    if old.fonts != new.fonts {
        return Err("its fonts changed".into());
    }
    Ok(())
}

/// `old`'s instances in `scene` made `new`'s: its proto added, each instance's maps made by name
/// from what it mapped, its slot pointed at the new proto and noted in `rt.swap_now` (detached and
/// attached again on the next `sync_lazy_branches`). Nothing changes when it says `Err`.
/// Returns how many instances it has.
pub fn swap_in(scene: &mut Scene, rt: &mut LazyRuntime, old: &UnitProto, new: &UnitProto) -> Result<usize, String> {
    fits(old, new)?;
    let l = &scene.lazy;
    let Some(old_idx) = l.unit_proto(old.key) else {
        return Err("the scene does not mount it".into());
    };
    // Its shaders, numbered as the scene has them (where the old one's were put).
    let mut shader_map = Vec::new();
    if !old.shaders.is_empty() {
        let n = old.shaders.len();
        let base = (0..=scene.shaders.len().saturating_sub(n)).find(|&b| scene.shaders[b..b + n].iter().zip(&old.shaders).all(|(x, y)| x.code == y.code));
        let Some(base) = base else { return Err("its shaders are not where the scene put them".into()) };
        shader_map = (0..n as u32).map(|k| (k, base as u32 + k)).collect();
    }
    {
        let Scene { lazy, facts, texts, props, signals, .. } = &mut *scene;
        lazy.names.update(facts, texts, props, signals);
    }
    let names = &scene.lazy.names;
    let new_idx = scene.lazy.protos.len();
    let mut made: Vec<(usize, LazySlot)> = Vec::new();
    for (k, slot) in scene.lazy.slots.iter().enumerate() {
        // (What the instance hides goes with it.)
        if slot.part {
            continue;
        }
        let plain = slot.instance.as_ref().is_some_and(|i| i.unit == old.key);
        let value = slot.choices.iter().any(|c| c.unit == old.key);
        if !plain && !value {
            continue;
        }
        let mut s = slot.clone();
        if plain {
            let m = remap(&old.proto, &new.proto, &slot.row_facts, &slot.row_texts, &slot.row_props, &slot.row_images, &slot.row_signals, old, new, names)?;
            s.row_facts = m.0;
            s.row_texts = m.1;
            s.row_props = m.2;
            s.row_images = m.3;
            s.row_signals = m.4;
            if let Some(i) = s.instance.as_mut() {
                i.unit = new.key;
            }
            s.proto = new_idx as u32;
        } else {
            for c in s.choices.iter_mut().filter(|c| c.unit == old.key) {
                let m = remap(&old.proto, &new.proto, &c.row_facts, &c.row_texts, &c.row_props, &c.row_images, &c.row_signals, old, new, names)?;
                c.row_facts = m.0;
                c.row_texts = m.1;
                c.row_props = m.2;
                c.row_images = m.3;
                c.row_signals = m.4;
                c.unit = new.key;
                c.proto = new_idx as u32;
            }
            if s.proto == old_idx {
                s.proto = new_idx as u32;
            }
        }
        made.push((k, s));
    }
    // Nothing missing: put in place.
    let l = &mut scene.lazy;
    let proto = new.numbered(shader_map, l.cut);
    l.push_proto(proto);
    // The images each mount has of its own stay as they were (`fits`: the same images).
    if let Some(reads) = l.mount_images.get(&old_idx).cloned() {
        l.mount_images.insert(new_idx as u32, reads);
    }
    // The units it mounts itself, and their sites (made again when its instances are).
    super::mount::nested_sites(scene, new, new_idx as u32);
    let l = &mut scene.lazy;
    rt.free_lists.resize_with(l.protos.len(), Vec::new);
    for u in l.units.iter_mut().filter(|(k, _)| *k == old.key) {
        *u = (new.key, new_idx as u32);
    }
    if let Some(&(_, t, i)) = l.unit_own.iter().find(|(k, _, _)| *k == old.key) {
        l.unit_own.push((new.key, t, i));
    }
    for s in l.unit_sources.iter_mut().filter(|s| s.key == old.key) {
        s.key = new.key;
    }
    let count = made.len();
    for (k, s) in made {
        l.slots[k] = s;
        if rt.slots.get(k).is_some_and(|st| st.proto == Some(old_idx) && st.block.is_some()) {
            rt.swap_now.push((k, old_idx as usize));
        }
    }
    Ok(count)
}

/// The names an instance maps, made again from `old`'s for `new`'s (one unit hot-swapped): every
/// `ext_*` of the new proto found by name in what the old one mapped, or in the host's names.
#[allow(clippy::type_complexity)]
fn remap(
    o: &crate::lazy::LazyProto,
    n: &crate::lazy::LazyProto,
    row_facts: &[(u32, u32)],
    row_texts: &[(u32, u32)],
    row_props: &[(u32, u32)],
    row_images: &[(u32, u32)],
    row_signals: &[(u32, u32)],
    old: &UnitProto,
    new: &UnitProto,
    names: &crate::lazy::NameIndex,
) -> Result<(Vec<(u32, u32)>, Vec<(u32, u32)>, Vec<(u32, u32)>, Vec<(u32, u32)>, Vec<(u32, u32)>), String> {
    let own_texts = old.own_texts.len() as u32;
    let own_images = old.own_images.len() as u32;
    let by_name = |ext: &[(u32, String)], rows: &[(u32, u32)]| -> HashMap<String, u32> {
        ext.iter().filter_map(|(id, name)| rows.binary_search_by_key(id, |&(a, _)| a).ok().map(|i| (name.clone(), rows[i].1))).collect()
    };
    let old_facts = by_name(&o.ext_facts.iter().map(|(i, s)| (i.0, s.clone())).collect::<Vec<_>>(), row_facts);
    let old_texts = by_name(&o.ext_texts.iter().map(|(i, s)| (i.0, s.clone())).collect::<Vec<_>>(), row_texts);
    let old_props = by_name(&o.ext_props.iter().map(|(i, s)| (i.0, s.clone())).collect::<Vec<_>>(), row_props);
    let old_images = by_name(&o.ext_images.iter().map(|(i, s)| (i.0, s.clone())).collect::<Vec<_>>(), row_images);
    let old_signals = by_name(&old.ext_signals, row_signals);
    let local = |name: &str| !name.starts_with("iface.") && !name.starts_with("param.");
    let mut missing = Vec::new();
    let mut out_facts = Vec::new();
    for (id, name) in &n.ext_facts {
        match old_facts.get(name).copied().or_else(|| if local(name) { names.facts.get(name.as_str()).copied() } else { None }) {
            Some(t) => out_facts.push((id.0, t)),
            None => missing.push(format!("'{name}' (a fact)")),
        }
    }
    // Its own texts and images are where the old one's are (the same: `fits`).
    let mut out_texts: Vec<(u32, u32)> = row_texts.iter().filter(|(a, _)| *a < own_texts).copied().collect();
    for (id, name) in &n.ext_texts {
        match old_texts.get(name).copied().or_else(|| if local(name) { names.texts.get(name.as_str()).copied() } else { None }) {
            Some(t) => out_texts.push((id.0, t)),
            None => missing.push(format!("'{name}' (a text)")),
        }
    }
    let mut out_props = Vec::new();
    for (id, name) in &n.ext_props {
        match old_props.get(name).copied().or_else(|| if local(name) { names.props.get(name.as_str()).copied() } else { None }) {
            Some(t) => out_props.push((id.0, t)),
            None => missing.push(format!("'{name}' (a property)")),
        }
    }
    let mut out_images: Vec<(u32, u32)> = row_images.iter().filter(|(a, _)| *a < own_images).copied().collect();
    for (id, name) in &n.ext_images {
        match old_images.get(name).copied() {
            Some(t) => out_images.push((id.0, t)),
            None => missing.push(format!("'{name}' (an image)")),
        }
    }
    let mut out_signals = Vec::new();
    for (id, name) in &new.ext_signals {
        match old_signals.get(name).copied().or_else(|| if local(name) { names.signals.get(name.as_str()).copied() } else { None }) {
            Some(t) => out_signals.push((*id, t)),
            None => missing.push(format!("'{name}' (an event)")),
        }
    }
    if !missing.is_empty() {
        return Err(format!("it reads what it did not before and the host has not: {}", missing.join(", ")));
    }
    for m in [&mut out_facts, &mut out_texts, &mut out_props, &mut out_images, &mut out_signals] {
        m.sort_by_key(|&(a, _)| a);
        m.dedup_by_key(|&mut (a, _)| a);
    }
    Ok((out_facts, out_texts, out_props, out_images, out_signals))
}

/// Whether two protos' blocks are the same size in every list: a block let go of one can be used
/// by the other.
pub fn same_blocks(a: &crate::lazy::LazyProto, b: &crate::lazy::LazyProto) -> bool {
    (a.instrs.len(), a.props.len(), a.behaviors.len(), a.zones.len(), a.rules.len(), a.zblocks.len(), a.zone_springs.len(), a.facts.len())
        == (b.instrs.len(), b.props.len(), b.behaviors.len(), b.zones.len(), b.rules.len(), b.zblocks.len(), b.zone_springs.len(), b.facts.len())
        && a.zparent_span == b.zparent_span
        && a.copies_span == b.copies_span
}
