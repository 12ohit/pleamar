//! Track B: a unit mounted at run time (section 4 of `docs/design-units.md`).
//!
//! A unit's `UnitProto` is added to a scene once (by its `UnitKey`) and each place it is mounted
//! is a `LazySlot` over it whose `instance` says so: the same run time as a row's branch
//! (`render::sync_lazy_branches`, `lazy::stamp_instance`, `LazyRuntime::alloc_block`), made in
//! about a millisecond when its `when` turns true and let go after the grace when it stops.
//!
//! What a unit reads from outside is in its proto's `ext_*`, by name: `param.NAME` (always a
//! property: the hidden host property of that argument at this site), `iface.NAME` (a fact, text
//! or image of its interface at this site) and any other name, a global the host has by that name.
//! `add_instance` turns those names into this instance's host ids (`LazySlot::row_*`).

use super::{UnitIface, UnitKey, UnitProto};
use crate::lazy::{IdCollector, InstanceOf, LazySlot, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};
use crate::scene::*;
use std::collections::{HashMap, HashSet};

/// Where and how one instance of a unit is mounted in a host: what `emit_lazy_slot` fixes for a
/// row's branch (the splice points, the measured size, what is around it) and what the unit's
/// interface and parameters are at this site. Names in `facts`, `texts`, `params` and `images` are
/// bare (`title` for the proto's `iface.title`, `room` for `param.room`).
#[derive(Clone, Debug)]
pub struct Site {
    /// Its name in the host (`mount … as p7`), or a fresh one per site: what the logs say.
    pub name: String,
    /// The host row it is in, when the mount is inside a `for` (one instance per row).
    pub row: Option<usize>,
    /// When it is mounted (`while`, and its row's presence inside a `for`), over host ids.
    pub when: Expr,
    /// Base instruction, behavior and rule indices to splice it BEFORE (as `LazySlot`'s).
    pub at_instr: usize,
    pub at_behavior: usize,
    pub at_rule: usize,
    /// Host properties bound to its measured width and height.
    pub size_w: PropId,
    pub size_h: PropId,
    /// The enclosing transforms, visibility, scrolling container and `z:` block at the site.
    pub under: Vec<Transform>,
    pub visible: Option<Expr>,
    pub within: Option<ZoneId>,
    pub zblock: Option<u32>,
    /// The unit's interface at this site: host facts and texts for its `iface.NAME`.
    pub facts: Vec<(String, FactId)>,
    pub texts: Vec<(String, TextId)>,
    /// Host properties for its `param.NAME` (the hidden properties bound to the arguments).
    pub params: Vec<(String, PropId)>,
    /// Host images for its `iface.NAME` images (or any image name it reads).
    pub images: Vec<(String, ImageId)>,
}

impl Site {
    /// The place of a slot compiled today (a row's branch: `emit_lazy_slot`), with no interface
    /// given yet.
    pub fn of_slot(slot: &LazySlot, name: String) -> Site {
        Site {
            name,
            row: Some(slot.row_k),
            when: slot.when.clone(),
            at_instr: slot.at_instr,
            at_behavior: slot.at_behavior,
            at_rule: slot.at_rule,
            size_w: slot.size_w,
            size_h: slot.size_h,
            under: slot.under.clone(),
            visible: slot.visible.clone(),
            within: slot.within,
            zblock: slot.zblock,
            facts: Vec::new(),
            texts: Vec::new(),
            params: Vec::new(),
            images: Vec::new(),
        }
    }
}

/// Adds `unit` to `scene` (once per `unit.key`: a second instance reuses its proto) and an
/// instance slot of it at `site`. Returns the slot's index in `scene.lazy.slots`.
///
/// The scene has to be as read (before it runs: nothing stamped in it yet). Every name the unit
/// reads has to be found: `param.*` in `site.params`, `iface.*` in `site.facts`/`texts`/`images`,
/// any other in the host by that name (its first fact, text or property so named); else an error
/// that names each one missing, and the scene is not changed.
pub fn add_instance(scene: &mut Scene, unit: &UnitProto, site: Site) -> Result<usize, String> {
    let l = &scene.lazy;
    if !l.slots.is_empty() {
        let read = (scene.instrs.len(), scene.props.len(), scene.behaviors.len(), scene.zones.len(), scene.rules.len(), scene.facts.len());
        if read != (l.base_instrs, l.base_props, l.base_behaviors, l.base_zones, l.base_rules, l.base_facts) {
            return Err(format!("unit {}: an instance is added to a scene as read, not to one running (something is stamped in it)", site.name));
        }
    }
    let (instrs, behaviors, rules) = if l.slots.is_empty() { (scene.instrs.len(), scene.behaviors.len(), scene.rules.len()) } else { (l.base_instrs, l.base_behaviors, l.base_rules) };
    if site.at_instr > instrs || site.at_behavior > behaviors || site.at_rule > rules {
        return Err(format!("unit {}: its site is past the scene ({}/{instrs} instructions, {}/{behaviors} behaviors, {}/{rules} rules)", site.name, site.at_instr, site.at_behavior, site.at_rule));
    }
    if site.size_w.0 as usize >= scene.props.len() || site.size_h.0 as usize >= scene.props.len() {
        return Err(format!("unit {}: its size properties are not in the scene", site.name));
    }
    if site.within.is_some_and(|z| z.0 as usize >= scene.zones.len()) || site.zblock.is_some_and(|z| z as usize >= scene.zblocks.len()) {
        return Err(format!("unit {}: the list or `z:` block around it is not in the scene", site.name));
    }

    let p = &unit.proto;
    let mut missing: Vec<String> = Vec::new();
    // The host's globals asked for, found in one pass over each of its lists.
    let globals = |names: &mut dyn Iterator<Item = &str>| -> HashSet<String> { names.filter(|n| !n.starts_with("iface.") && !n.starts_with("param.")).map(str::to_owned).collect() };
    let first_of = |want: HashSet<String>, have: &mut dyn Iterator<Item = &str>| -> HashMap<String, u32> {
        let mut found = HashMap::new();
        if want.is_empty() {
            return found;
        }
        for (k, n) in have.enumerate() {
            if want.contains(n) && !found.contains_key(n) {
                found.insert(n.to_owned(), k as u32);
            }
        }
        found
    };
    let host_facts = first_of(globals(&mut p.ext_facts.iter().map(|(_, n)| n.as_str())), &mut scene.facts.iter().map(|f| f.0));
    let host_texts = first_of(globals(&mut p.ext_texts.iter().map(|(_, n)| n.as_str())), &mut scene.texts.iter().map(|t| t.0));
    let host_props = first_of(globals(&mut p.ext_props.iter().map(|(_, n)| n.as_str())), &mut scene.props.iter().map(|t| t.0));
    let given = |list: &[(String, u32)], bare: &str| list.iter().find(|(n, _)| n == bare).map(|&(_, id)| id);

    let site_facts: Vec<(String, u32)> = site.facts.iter().map(|(n, f)| (n.clone(), f.0)).collect();
    let site_texts: Vec<(String, u32)> = site.texts.iter().map(|(n, t)| (n.clone(), t.0)).collect();
    let site_params: Vec<(String, u32)> = site.params.iter().map(|(n, q)| (n.clone(), q.0)).collect();
    let site_images: Vec<(String, u32)> = site.images.iter().map(|(n, i)| (n.clone(), i.0)).collect();

    let mut row_facts = Vec::with_capacity(p.ext_facts.len());
    for (id, name) in &p.ext_facts {
        let to = match (name.strip_prefix("iface."), name.strip_prefix("param.")) {
            (Some(bare), _) => given(&site_facts, bare),
            (_, Some(_)) => None,
            _ => host_facts.get(name).copied(),
        };
        match to {
            Some(t) => row_facts.push((id.0, t)),
            None => missing.push(format!("'{name}' (a fact)")),
        }
    }
    let mut row_texts = Vec::with_capacity(p.ext_texts.len());
    for (id, name) in &p.ext_texts {
        let to = match (name.strip_prefix("iface."), name.strip_prefix("param.")) {
            (Some(bare), _) => given(&site_texts, bare),
            (_, Some(_)) => None,
            _ => host_texts.get(name).copied(),
        };
        match to {
            Some(t) => row_texts.push((id.0, t)),
            None => missing.push(format!("'{name}' (a text)")),
        }
    }
    let mut row_props = Vec::with_capacity(p.ext_props.len());
    for (id, name) in &p.ext_props {
        let to = match (name.strip_prefix("param."), name.strip_prefix("iface.")) {
            (Some(bare), _) => given(&site_params, bare),
            (_, Some(_)) => None,
            _ => host_props.get(name).copied(),
        };
        match to {
            Some(t) => row_props.push((id.0, t)),
            None => missing.push(format!("'{name}' (a property)")),
        }
    }
    let mut row_images = Vec::with_capacity(p.ext_images.len());
    for (id, name) in &p.ext_images {
        let bare = name.strip_prefix("iface.").unwrap_or(name);
        match given(&site_images, bare) {
            Some(t) => row_images.push((id.0, t)),
            None => missing.push(format!("'{name}' (an image)")),
        }
    }
    if let Some(bad) = row_facts.iter().find(|&&(_, t)| t as usize >= scene.facts.len()) {
        missing.push(format!("fact {} given is not in the scene", bad.1));
    }
    if let Some(bad) = row_props.iter().find(|&&(_, t)| t as usize >= scene.props.len()) {
        missing.push(format!("property {} given is not in the scene", bad.1));
    }
    if let Some(bad) = row_texts.iter().find(|&&(_, t)| t as usize >= scene.texts.len()) {
        missing.push(format!("text {} given is not in the scene", bad.1));
    }
    if !missing.is_empty() {
        return Err(format!("unit {} ({}): {}", site.name, unit.iface.component, missing.join(", ")));
    }
    for m in [&mut row_facts, &mut row_texts, &mut row_props, &mut row_images] {
        m.sort_by_key(|&(a, _)| a);
    }

    // As read: the run time's tail starts here (a scene with no branch of a row had none).
    let l = &mut scene.lazy;
    if l.slots.is_empty() {
        l.base_instrs = scene.instrs.len();
        l.base_props = scene.props.len();
        l.base_behaviors = scene.behaviors.len();
        l.base_zones = scene.zones.len();
        l.base_rules = scene.rules.len();
        l.base_zblocks = scene.zblocks.len();
        l.base_zone_springs = scene.zone_springs.len();
        l.base_facts = scene.facts.len();
        let past_parents = scene.zblocks.iter().map(|z| z.parent + 1).max().unwrap_or(0);
        l.next_zparent = l.next_zparent.max(past_parents);
    }
    let proto = match l.unit_proto(unit.key) {
        Some(k) => k,
        None => {
            let k = l.protos.len() as u32;
            l.protos.push(unit.proto.clone());
            l.units.push((unit.key, k));
            k
        }
    };
    let slot = LazySlot {
        proto,
        row_k: site.row.unwrap_or(unit.proto.row_k),
        when: site.when,
        at_instr: site.at_instr,
        at_behavior: site.at_behavior,
        at_rule: site.at_rule,
        size_w: site.size_w,
        size_h: site.size_h,
        under: site.under,
        visible: site.visible,
        within: site.within,
        zblock: site.zblock,
        row_facts,
        row_texts,
        row_props,
        row_images,
        instance: Some(Box::new(InstanceOf { unit: unit.key, name: site.name, row: site.row })),
    };
    l.slots.push(slot);
    Ok(l.slots.len() - 1)
}

// ── Until the compiler mounts units (`mount`, after F1): rows' branches made into units ──

/// The branch prototype `k` of `scene` (compiled today for a row) as a unit: its row taken away
/// (`UnitProto::neutral_row`) and everything it reads from outside named as a unit's is: what its
/// row gave (`ext_*` today) as `iface.NAME` (`param.NAME` for a property), and the rest by its
/// host name when that name is the host's first so named (else `iface.@f7`-like, given per site).
/// For tests of the run time (`PLEAMAR_UNITS_TRY=rows`, `tests/units_runtime.rs`).
pub fn unit_of_row_proto(scene: &Scene, k: usize) -> UnitProto {
    let mut proto = scene.lazy.protos[k].clone();
    let mut ids = IdCollector::default();
    for i in &proto.instrs {
        ids.instr(i);
    }
    for b in &proto.behaviors {
        ids.behavior(b);
    }
    for z in &proto.zones {
        ids.zone(z);
    }
    for r in &proto.rules {
        ids.rule(r);
    }
    for zb in &proto.zblocks {
        ids.expr(&zb.z);
    }
    for &(_, h, q) in &proto.zone_springs {
        ids.props.insert(h.0);
        ids.props.insert(q.0);
    }
    for &(q, _) in &proto.springs {
        ids.props.insert(q.0);
    }
    let first = |names: &mut dyn Iterator<Item = &str>| {
        let mut m: HashMap<String, u32> = HashMap::new();
        for (i, n) in names.enumerate() {
            m.entry(n.to_owned()).or_insert(i as u32);
        }
        m
    };
    let (facts_first, texts_first, props_first) =
        (first(&mut scene.facts.iter().map(|f| f.0)), first(&mut scene.texts.iter().map(|t| t.0)), first(&mut scene.props.iter().map(|q| q.0)));

    let row_name = |ext: &[(u32, String)], id: u32| ext.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone());
    let fext: Vec<(u32, String)> = proto.ext_facts.iter().map(|(i, n)| (i.0, n.clone())).collect();
    let text: Vec<(u32, String)> = proto.ext_texts.iter().map(|(i, n)| (i.0, n.clone())).collect();
    let pext: Vec<(u32, String)> = proto.ext_props.iter().map(|(i, n)| (i.0, n.clone())).collect();
    let iext: Vec<(u32, String)> = proto.ext_images.iter().map(|(i, n)| (i.0, n.clone())).collect();

    let local_facts = proto.src_facts as u32..(proto.src_facts + proto.facts.len()) as u32;
    let local_props = proto.src_props as u32..(proto.src_props + proto.props.len()) as u32;
    let sorted = |set: &HashSet<u32>| {
        let mut v: Vec<u32> = set.iter().copied().collect();
        v.sort_unstable();
        v
    };
    let mut ext_facts = Vec::new();
    for f in sorted(&ids.facts) {
        if local_facts.contains(&f) {
            continue;
        }
        let name = match row_name(&fext, f) {
            Some(n) => format!("iface.{n}"),
            None => match scene.facts.get(f as usize) {
                Some((n, _)) if facts_first.get(*n) == Some(&f) && !n.is_empty() => (*n).to_owned(),
                _ => format!("iface.@f{f}"),
            },
        };
        ext_facts.push((FactId(f), name));
    }
    let mut ext_texts = Vec::new();
    for t in sorted(&ids.texts) {
        let name = match row_name(&text, t) {
            Some(n) => format!("iface.{n}"),
            None => match scene.texts.get(t as usize) {
                Some((n, _)) if texts_first.get(*n) == Some(&t) && !n.is_empty() => (*n).to_owned(),
                _ => format!("iface.@t{t}"),
            },
        };
        ext_texts.push((TextId(t), name));
    }
    let mut ext_props = Vec::new();
    for q in sorted(&ids.props) {
        if local_props.contains(&q) || PropId(q) == SIZE_W_PLACEHOLDER || PropId(q) == SIZE_H_PLACEHOLDER {
            continue;
        }
        let name = match row_name(&pext, q) {
            Some(n) => format!("param.{n}"),
            None => match scene.props.get(q as usize) {
                Some((n, _, _)) if props_first.get(*n) == Some(&q) && !n.is_empty() => (*n).to_owned(),
                _ => format!("param.@p{q}"),
            },
        };
        ext_props.push((PropId(q), name));
    }
    let mut ext_images = Vec::new();
    for i in sorted(&ids.images) {
        let name = match row_name(&iext, i) {
            Some(n) => format!("iface.{n}"),
            None => format!("iface.@i{i}"),
        };
        ext_images.push((ImageId(i), name));
    }

    let (row_var, row_model, row_k, row_keyed, row_count) = UnitProto::neutral_row();
    let template_k = proto.row_k;
    proto.row_var = row_var;
    proto.row_model = row_model;
    proto.row_k = row_k;
    proto.row_keyed = row_keyed;
    proto.row_count = row_count;
    let iface = UnitIface {
        component: format!("row branch {k} (row {template_k})"),
        facts: ext_facts.iter().filter_map(|(_, n)| n.strip_prefix("iface.").map(str::to_owned)).collect(),
        texts: ext_texts.iter().filter_map(|(_, n)| n.strip_prefix("iface.").map(str::to_owned)).collect(),
        params: ext_props.iter().filter_map(|(_, n)| n.strip_prefix("param.")).map(|n| super::Param { name: n.to_owned(), default: None }).collect(),
        ..UnitIface::default()
    };
    proto.ext_facts = ext_facts;
    proto.ext_texts = ext_texts;
    proto.ext_props = ext_props;
    proto.ext_images = ext_images;
    UnitProto { key: UnitKey([0x756e_6974_7320_7472, k as u64]), iface, proto, ext_signals: Vec::new() }
}

/// The site of a row's branch slot of `scene`, for the unit `unit_of_row_proto` made of its proto:
/// its row's ids for what the row gave, the host's own for the rest given per site.
pub fn site_of_row_slot(scene: &Scene, unit: &UnitProto, slot: &LazySlot, name: String) -> Site {
    let mut site = Site::of_slot(slot, name);
    let row = &scene.lazy.protos[slot.proto as usize];
    let carried = |map: &[(u32, u32)], id: u32| map.binary_search_by_key(&id, |&(a, _)| a).map_or(id, |i| map[i].1);
    for (id, name) in &unit.proto.ext_facts {
        if let Some(bare) = name.strip_prefix("iface.") {
            let row_dep = row.ext_facts.iter().any(|(f, _)| f == id);
            site.facts.push((bare.to_owned(), FactId(if row_dep { carried(&slot.row_facts, id.0) } else { id.0 })));
        }
    }
    for (id, name) in &unit.proto.ext_texts {
        if let Some(bare) = name.strip_prefix("iface.") {
            let row_dep = row.ext_texts.iter().any(|(t, _)| t == id);
            site.texts.push((bare.to_owned(), TextId(if row_dep { carried(&slot.row_texts, id.0) } else { id.0 })));
        }
    }
    for (id, name) in &unit.proto.ext_props {
        if let Some(bare) = name.strip_prefix("param.") {
            let row_dep = row.ext_props.iter().any(|(q, _)| q == id);
            site.params.push((bare.to_owned(), PropId(if row_dep { carried(&slot.row_props, id.0) } else { id.0 })));
        }
    }
    for (id, name) in &unit.proto.ext_images {
        let bare = name.strip_prefix("iface.").unwrap_or(name);
        let row_dep = row.ext_images.iter().any(|(i, _)| i == id);
        site.images.push((bare.to_owned(), ImageId(if row_dep { carried(&slot.row_images, id.0) } else { id.0 })));
    }
    site
}

/// `PLEAMAR_UNITS_TRY=rows`: every branch of a row stamped from a prototype is made an instance of
/// a unit instead (its prototype made a unit, `unit_of_row_proto`, mounted at each of its slots with
/// `add_instance`). What is drawn has to be the same: `tests/units_runtime.rs`. Returns how many.
pub fn rows_as_instances(scene: &mut Scene) -> Result<usize, String> {
    if scene.lazy.slots.is_empty() {
        return Ok(0);
    }
    let units: Vec<UnitProto> = (0..scene.lazy.protos.len()).map(|k| unit_of_row_proto(scene, k)).collect();
    let rows = std::mem::take(&mut scene.lazy.slots);
    let mut sites = Vec::with_capacity(rows.len());
    for (k, slot) in rows.iter().enumerate() {
        let unit = &units[slot.proto as usize];
        sites.push((slot.proto as usize, site_of_row_slot(scene, unit, slot, format!("u{}·{k}", slot.proto))));
    }
    let n = sites.len();
    for (p, site) in sites {
        if let Err(e) = add_instance(scene, &units[p], site) {
            // As it was: rows' branches.
            scene.lazy.slots = rows;
            scene.lazy.units.clear();
            scene.lazy.protos.truncate(units.len());
            return Err(e);
        }
    }
    Ok(n)
}

/// Whether `PLEAMAR_UNITS_TRY=rows` is set.
pub fn try_rows() -> bool {
    std::env::var("PLEAMAR_UNITS_TRY").is_ok_and(|v| v.trim() == "rows")
}
