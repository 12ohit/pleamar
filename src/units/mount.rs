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

use super::UnitProto;
use crate::lazy::{InstanceOf, LazySlot};
use crate::scene::*;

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
    /// Track G: what its host shares (`share "…"`), for its `shared.NAME`, by bare name: a colour's
    /// channels (`card.r`, `.g`, `.b`, `.a`) and a number (`bw`) are hidden host properties bound to
    /// the host's own; a bool is the host's fact, a text the host's text.
    pub shared_props: Vec<(String, PropId)>,
    pub shared_facts: Vec<(String, FactId)>,
    pub shared_texts: Vec<(String, TextId)>,
    /// Added by track C: the host's images and events it shares (`image pic`, `event go`), by bare
    /// name. A model's records are in `shared_facts`/`shared_texts`/`shared_images` as
    /// `items.3.name`, `items.count`; a writable `fact`/`prop` is the host's own id. Each list is
    /// looked up by halves when it is sorted by name (as the compiler gives them).
    pub shared_images: Vec<(String, ImageId)>,
    pub shared_signals: Vec<(String, SignalId)>,
}

/// Host names resolved while the interface is declared, before the drawing is available.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Bindings {
    pub facts: Vec<(String, FactId)>,
    pub texts: Vec<(String, TextId)>,
    pub params: Vec<(String, PropId)>,
    pub images: Vec<(String, ImageId)>,
    pub signals: Vec<(String, SignalId)>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub struct DeferredMount {
    pub source: u32,
    pub bindings: u32,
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
            shared_props: Vec::new(),
            shared_facts: Vec::new(),
            shared_texts: Vec::new(),
            shared_images: Vec::new(),
            shared_signals: Vec::new(),
        }
    }
}

/// What the host shares under `bare` (`site.shared_*`): found by halves in a list sorted by name,
/// else by walking it.
fn shared_id<T: Copy>(list: &[(String, T)], bare: &str) -> Option<T> {
    match list.binary_search_by(|(n, _)| n.as_str().cmp(bare)) {
        Ok(k) => Some(list[k].1),
        Err(_) => list.iter().find(|(n, _)| n == bare).map(|&(_, id)| id),
    }
}

/// Adds `unit` to `scene` (once per `unit.key`: a second instance reuses its proto) and an
/// instance slot of it at `site`. Returns the slot's index in `scene.lazy.slots`.
///
/// The scene has to be as read (before it runs: nothing stamped in it yet). What the unit has of
/// its own (`UnitProto::own_texts`, `own_images`, `shaders`, `fonts`) is added to the scene with
/// its first instance. Every name the unit reads has to be found:
/// - `param.NAME` (`param.NAME.r`/`.g`/`.b`/`.a` for a colour): a property in `site.params`; a text
///   parameter, a text in `site.texts` under `NAME` (else the host's text `SITE.NAME`, else one made
///   with its default); an image parameter, `site.images` under `NAME` (else its default image);
/// - `iface.NAME`: `site.facts`/`site.texts` under `NAME`; else the host's fact or text named
///   `SITE.NAME` (`SITE`: `site.name`); else, for a text or fact the unit declares, one made so,
///   starting as declared (`UnitIface::text_values`, `fact_values`). An event `iface.NAME` is the
///   host's signal `SITE.NAME`, made when the host has none (it reaches the logic);
/// - `shared.NAME` (`shared.NAME.r`… for a colour): what the host shares, `site.shared_props`,
///   `shared_facts`, `shared_texts` under `NAME` (track G);
/// - an image of its own is drawn as `site.images` gives it under its name, if it does;
/// - any other name: the host's (its first fact, text, property or signal so named; a signal is
///   made when it has none).
/// Else an error that names each one missing, and the scene is not changed.
/// What one instance made in the scene: its proto, and the names it maps to the host's.
pub struct Prepared {
    pub proto: u32,
    pub row_facts: Vec<(u32, u32)>,
    pub row_texts: Vec<(u32, u32)>,
    pub row_props: Vec<(u32, u32)>,
    pub row_images: Vec<(u32, u32)>,
    pub row_signals: Vec<(u32, u32)>,
}

/// One candidate of a value mount (`docs/design-units.md`, section 8): the value that picks it and
/// where it is mounted.
#[derive(Clone, Debug)]
pub struct ValueChoice {
    pub key: KeyValue,
    pub unit: std::sync::Arc<UnitProto>,
    pub site: Site,
}

/// The key of a value mount's candidate: a number or a text.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub enum KeyValue {
    Number(f32),
    Text(String),
}

/// An image of a unit that shows a text of its interface or a parameter: every mount of the unit has
/// one of its own (`own_images_for`). Numbers are the unit's own, but `own`, the scene's.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountImage {
    pub image: u32,
    pub text: u32,
    /// The scene's image for it, made once per unit: what a mount maps it to unless the host gave another.
    pub own: u32,
}

/// Notes the images of `unit` (added to the scene at `own_image_at`) that each mount of its proto
/// `proto` has to have its own of.
pub(crate) fn note_mount_images(scene: &mut Scene, unit: &UnitProto, proto: u32, own_image_at: u32) {
    let per_mount = |t: TextId| {
        let name = unit.proto.ext_texts.iter().find(|(x, _)| *x == t).map(|(_, n)| n.as_str());
        name.is_some_and(|n| n.starts_with("iface.") || n.starts_with("param."))
    };
    let reads: Vec<MountImage> = unit
        .own_images
        .iter()
        .enumerate()
        .filter_map(|(k, (_, source, _))| match source {
            ImageSource::Live(t) | ImageSource::Html(t, _, _) if t.0 as usize >= unit.own_texts.len() && per_mount(*t) => {
                Some(MountImage { image: k as u32, text: t.0, own: own_image_at + k as u32 })
            }
            _ => None,
        })
        .collect();
    if !reads.is_empty() {
        scene.lazy.mount_images.insert(proto, reads);
    }
}

/// Gives one mount (`tag`: `mount_tag` of its site's name) its own images of those `reads`: each
/// shows the text this mount maps it to (`row_texts`). An html image is named `Lib.doc@tag`, so that its
/// view, its `pleamar.state` and what it says are this mount's (`html.post("Lib.doc", …)` still reaches
/// them all); any other image (a canvas, `from some_text`) is shared by the mounts that show the same
/// text. An image the host gave the mount is left as it is.
pub(crate) fn own_images_for(scene: &mut Scene, reads: &[MountImage], tag: &str, row_texts: &[(u32, u32)], row_images: &mut [(u32, u32)]) {
    for r in reads {
        let Ok(t) = row_texts.binary_search_by_key(&r.text, |&(a, _)| a) else { continue };
        let mine = TextId(row_texts[t].1);
        let Ok(i) = row_images.binary_search_by_key(&r.image, |&(a, _)| a) else { continue };
        let now = row_images[i].1;
        if now != r.own && !scene.lazy.mount_made.contains(&now) {
            continue;
        }
        let Some((source, size)) = scene.images.get(now as usize) else { continue };
        let size = *size;
        let wanted = match source {
            ImageSource::Live(_) => ImageSource::Live(mine),
            ImageSource::Html(_, dir, opts) => {
                let name = format!("{}@{tag}", base_image_name(&opts.name));
                ImageSource::Html(mine, dir.clone(), HtmlOpts { name, ..opts.clone() })
            }
            _ => continue,
        };
        let same = |source: &ImageSource| match (source, &wanted) {
            (ImageSource::Live(a), ImageSource::Live(b)) => a == b,
            (ImageSource::Html(a, ad, ao), ImageSource::Html(b, bd, bo)) => a == b && ad == bd && ao == bo,
            _ => false,
        };
        if same(source) {
            continue;
        }
        let shows = |(s, z): &(ImageSource, (u32, u32))| *z == size && same(s);
        let at = match scene.images.iter().position(shows) {
            Some(at) => at,
            None => {
                scene.images.push((wanted.clone(), size));
                scene.lazy.mount_made.insert(scene.images.len() as u32 - 1);
                scene.images.len() - 1
            }
        };
        row_images[i].1 = at as u32;
    }
}

/// A mount's name in its images': its site's, without the rows' marks (`outer@2.x` is `outer.x`). The
/// rows of one mount have one interface, so they read the same text and share its image; where their
/// texts do differ, so do their images (`own_images_for` looks for the text and the name).
pub(crate) fn mount_tag(name: &str) -> String {
    name.split('.').map(|part| part.split_once('@').map_or(part, |(n, _)| n)).collect::<Vec<_>>().join(".")
}

/// Adds one instance of `unit` at `site` without pushing a slot: its proto (added once per scene),
/// its own texts and images, and the names it maps. Used by `add_instance` (a plain mount) and by
/// `add_value_instance` (one slot over several candidates).
pub fn prepare(scene: &mut Scene, unit: &UnitProto, site: Site) -> Result<Prepared, String> {
    prepare_with(scene, unit, site, None)
}

pub(crate) fn prepare_with(scene: &mut Scene, unit: &UnitProto, site: Site, late_signals: Option<&[(String, SignalId)]>) -> Result<Prepared, String> {
    let l = &scene.lazy;
    if late_signals.is_none() && !l.slots.is_empty() {
        let read = (scene.instrs.len(), scene.props.len(), scene.behaviors.len(), scene.zones.len(), scene.rules.len(), scene.facts.len());
        if read != (l.base_instrs, l.base_props, l.base_behaviors, l.base_zones, l.base_rules, l.base_facts) {
            return Err(format!("unit {}: an instance is added to a scene as read, not to one running (something is stamped in it)", site.name));
        }
    }
    let (instrs, behaviors, rules) = if l.slots.is_empty() || late_signals.is_some() { (scene.instrs.len(), scene.behaviors.len(), scene.rules.len()) } else { (l.base_instrs, l.base_behaviors, l.base_rules) };
    // A site of a unit compiled alone (one it mounts itself) is numbered from the unit's prototype,
    // not from the host written for it: there is nothing of that host to check it against.
    let own = crate::language::unit_compile::compiling();
    if !own && (site.at_instr > instrs || site.at_behavior > behaviors || site.at_rule > rules) {
        return Err(format!("unit {}: its site is past the scene ({}/{instrs} instructions, {}/{behaviors} behaviors, {}/{rules} rules)", site.name, site.at_instr, site.at_behavior, site.at_rule));
    }
    if !own && (site.size_w.0 as usize >= scene.props.len() || site.size_h.0 as usize >= scene.props.len()) {
        return Err(format!("unit {}: its size properties are not in the scene", site.name));
    }
    if !own && (site.within.is_some_and(|z| z.0 as usize >= scene.zones.len()) || site.zblock.is_some_and(|z| z as usize >= scene.zblocks.len())) {
        return Err(format!("unit {}: the list or `z:` block around it is not in the scene", site.name));
    }

    // The host's names, found once per scene (and grown with it), not read again per instance.
    {
        let Scene { lazy, facts, texts, props, signals, .. } = &mut *scene;
        lazy.names.update(facts, texts, props, signals);
    }
    let names = &scene.lazy.names;
    let p = &unit.proto;
    let added = scene.lazy.unit_own.iter().find(|(k, _, _)| *k == unit.key).map(|&(_, t, i)| (t, i));
    // What this instance makes in the scene (made only when nothing is missing): its own texts and
    // images first when the unit is new here, then the texts, facts and signals of this site.
    let (own_text_at, own_image_at) = added.unwrap_or((scene.texts.len() as u32, scene.images.len() as u32));
    let mut new_texts: Vec<(String, String)> = Vec::new();
    let mut new_facts: Vec<(String, f32)> = Vec::new();
    let mut new_signals: Vec<String> = Vec::new();
    let text_at = scene.texts.len() as u32 + if added.is_none() { unit.own_texts.len() as u32 } else { 0 };
    let (fact_at, signal_at) = (scene.facts.len() as u32, scene.signals.len() as u32);
    let mut missing: Vec<String> = Vec::new();
    let given = |list: &[(String, u32)], bare: &str| list.iter().find(|(n, _)| n == bare).map(|&(_, id)| id);
    let at_site = |bare: &str| format!("{}.{bare}", site.name);

    let tag = mount_tag(&site.name);
    let site_facts: Vec<(String, u32)> = site.facts.iter().map(|(n, f)| (n.clone(), f.0)).collect();
    let site_texts: Vec<(String, u32)> = site.texts.iter().map(|(n, t)| (n.clone(), t.0)).collect();
    let site_params: Vec<(String, u32)> = site.params.iter().map(|(n, q)| (n.clone(), q.0)).collect();
    let site_images: Vec<(String, u32)> = site.images.iter().map(|(n, i)| (n.clone(), i.0)).collect();

    let mut row_facts = Vec::with_capacity(p.ext_facts.len());
    for (id, name) in &p.ext_facts {
        let to = match (name.strip_prefix("iface."), name.strip_prefix("param.")) {
            (Some(bare), _) => given(&site_facts, bare).or_else(|| names.facts.get(at_site(bare).as_str()).copied()).or_else(|| {
                let v = unit.iface.fact_values.iter().find(|(n, _)| n == bare).map(|(_, v)| *v).or_else(|| unit.iface.facts.iter().any(|n| n == bare).then_some(0.0))?;
                new_facts.push((at_site(bare), v));
                Some(fact_at + new_facts.len() as u32 - 1)
            }),
            (_, Some(_)) => None,
            _ => match name.strip_prefix("shared.") {
                Some(bare) => shared_id(&site.shared_facts, bare).map(|f| f.0),
                // A unit with translations of its own in a scene without any: the scene's `locale`
                // is made, at its first language (`en`).
                None if name == "locale" && !names.facts.contains_key("locale") => match new_facts.iter().position(|(n, _)| n == "locale") {
                    Some(k) => Some(fact_at + k as u32),
                    None => {
                        new_facts.push(("locale".to_owned(), 0.0));
                        Some(fact_at + new_facts.len() as u32 - 1)
                    }
                },
                None => names.facts.get(name.as_str()).copied(),
            },
        };
        match to {
            Some(t) => row_facts.push((id.0, t)),
            None => missing.push(format!("'{name}' (a fact)")),
        }
    }
    let mut row_texts = Vec::with_capacity(p.ext_texts.len() + unit.own_texts.len());
    for k in 0..unit.own_texts.len() as u32 {
        row_texts.push((k, own_text_at + k));
    }
    for (id, name) in &p.ext_texts {
        let made = |bare: &str, v: Option<String>, new_texts: &mut Vec<(String, String)>| -> Option<u32> {
            new_texts.push((at_site(bare), v?));
            Some(text_at + new_texts.len() as u32 - 1)
        };
        let to = match (name.strip_prefix("iface."), name.strip_prefix("param.")) {
            (Some(bare), _) => given(&site_texts, bare).or_else(|| names.texts.get(at_site(bare).as_str()).copied()).or_else(|| {
                let v = match bare.strip_prefix("·canvas.") {
                    // A canvas of the unit's is this mount's own: the one its logic (named as the
                    // site) draws on, `SITE.hero` (`logic_canvas`), not the library's.
                    Some(key) if unit.iface.texts.iter().any(|n| n == bare) => Some(format!("canvas:{}.{key}?0", site.name)),
                    _ => unit.iface.text_values.iter().find(|(n, _)| n == bare).map(|(_, v)| v.clone()).or_else(|| unit.iface.texts.iter().any(|n| n == bare).then(String::new)),
                };
                made(bare, v, &mut new_texts)
            }),
            (_, Some(bare)) => given(&site_texts, bare).or_else(|| names.texts.get(at_site(bare).as_str()).copied()).or_else(|| {
                let v = unit.iface.params.iter().find(|q| q.name == bare && q.kind == "text").map(|q| q.text.clone().unwrap_or_default());
                made(bare, v, &mut new_texts)
            }),
            _ => match name.strip_prefix("shared.") {
                Some(bare) => shared_id(&site.shared_texts, bare).map(|t| t.0),
                None => names.texts.get(name.as_str()).copied(),
            },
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
            _ => match name.strip_prefix("shared.") {
                Some(bare) => shared_id(&site.shared_props, bare).map(|q| q.0),
                None => names.props.get(name.as_str()).copied(),
            },
        };
        match to {
            Some(t) => row_props.push((id.0, t)),
            None => missing.push(format!("'{name}' (a property)")),
        }
    }
    let own_image = |name: &str| unit.own_images.iter().position(|(n, _, _)| n == name).map(|k| own_image_at + k as u32);
    let mut row_images = Vec::with_capacity(p.ext_images.len() + unit.own_images.len());
    for (k, (name, _, _)) in unit.own_images.iter().enumerate() {
        row_images.push((k as u32, given(&site_images, name).unwrap_or(own_image_at + k as u32)));
    }
    for (id, name) in &p.ext_images {
        let to = match name.strip_prefix("param.") {
            Some(bare) => given(&site_images, bare).or_else(|| unit.iface.params.iter().find(|q| q.name == bare).and_then(|q| q.image.as_deref()).and_then(own_image)),
            None => match name.strip_prefix("shared.") {
                Some(bare) => shared_id(&site.shared_images, bare).map(|i| i.0),
                None => {
                    let bare = name.strip_prefix("iface.").unwrap_or(name);
                    given(&site_images, bare)
                }
            },
        };
        match to {
            Some(t) => row_images.push((id.0, t)),
            None => missing.push(format!("'{name}' (an image)")),
        }
    }
    let mut row_signals = Vec::with_capacity(unit.ext_signals.len());
    for (id, name) in &unit.ext_signals {
        let host = match name.strip_prefix("iface.") {
            Some(bare) => at_site(bare),
            None => name.clone(),
        };
        let bound = name.strip_prefix("iface.").and_then(|bare| {
            late_signals?.iter().find(|(n, _)| n == bare).map(|(_, id)| &id.0)
        });
        // An event the host shares (`event go`): the host's own.
        let shared = name.strip_prefix("shared.").and_then(|bare| shared_id(&site.shared_signals, bare)).map(|s| s.0);
        if let Some(s) = shared {
            row_signals.push((*id, s));
            continue;
        }
        if name.starts_with("shared.") {
            missing.push(format!("'{name}' (an event)"));
            continue;
        }
        let to = match bound.or_else(|| names.signals.get(host.as_str())) {
            Some(&s) => s,
            None => match new_signals.iter().position(|n| *n == host) {
                Some(k) => signal_at + k as u32,
                None => {
                    new_signals.push(host);
                    signal_at + new_signals.len() as u32 - 1
                }
            },
        };
        row_signals.push((*id, to));
    }
    // (A unit's own site gives what its prototype holds: numbered from the prototype, see above.)
    if let Some(bad) = row_facts.iter().find(|&&(_, t)| !own && t >= fact_at + new_facts.len() as u32) {
        missing.push(format!("fact {} given is not in the scene", bad.1));
    }
    if let Some(bad) = row_props.iter().find(|&&(_, t)| !own && t as usize >= scene.props.len()) {
        missing.push(format!("property {} given is not in the scene", bad.1));
    }
    if let Some(bad) = row_texts.iter().find(|&&(_, t)| t >= text_at + new_texts.len() as u32) {
        missing.push(format!("text {} given is not in the scene", bad.1));
    }
    if !missing.is_empty() {
        return Err(format!("unit {} ({}): {}", site.name, unit.iface.component, missing.join(", ")));
    }
    for m in [&mut row_facts, &mut row_texts, &mut row_props, &mut row_images, &mut row_signals] {
        m.sort_by_key(|&(a, _)| a);
        m.dedup_by_key(|&mut (a, _)| a);
    }

    if late_signals.is_some() && !new_facts.is_empty() {
        return Err(format!("unit {}: its interface facts were not declared by the host ({})", site.name, new_facts.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")));
    }

    // What the unit has of its own, once per scene: its texts, images, fonts and shaders.
    let mut shader_map = Vec::new();
    if added.is_none() && (!unit.own_texts.is_empty() || !unit.own_images.is_empty() || !unit.shaders.is_empty() || !unit.fonts.is_empty()) {
        for (n, v) in &unit.own_texts {
            scene.texts.push((intern(n), v.clone()));
        }
        for (_, source, size) in &unit.own_images {
            let source = match source {
                // An image that shows a text: the text as the scene has it.
                ImageSource::Live(t) => ImageSource::Live(TextId(row_texts.binary_search_by_key(&t.0, |&(a, _)| a).map_or(t.0, |k| row_texts[k].1))),
                ImageSource::Html(t, dir, opts) => ImageSource::Html(TextId(row_texts.binary_search_by_key(&t.0, |&(a, _)| a).map_or(t.0, |k| row_texts[k].1)), dir.clone(), opts.clone()),
                other => other.clone(),
            };
            scene.images.push((source, *size));
        }
        for f in &unit.fonts {
            if !scene.fonts.contains(f) {
                scene.fonts.push(f.clone());
            }
        }
        for (k, s) in unit.shaders.iter().enumerate() {
            shader_map.push((k as u32, scene.shaders.len() as u32));
            scene.shaders.push(s.clone());
        }
        scene.lazy.unit_own.push((unit.key, own_text_at, own_image_at));
    }
    // What this site makes: its texts, facts and signals.
    for (n, v) in new_texts {
        scene.texts.push((intern(&n), v));
    }
    let l = &mut scene.lazy;
    let made_facts = new_facts.len();
    for (n, v) in new_facts {
        scene.facts.push((intern(&n), v));
    }
    if !l.slots.is_empty() {
        l.base_facts += made_facts;
    }
    for n in new_signals {
        scene.signals.push((intern(&n), true));
    }

    // As read: the run time's tail starts here (a scene with no branch of a row had none).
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
            let proto = unit.numbered(shader_map, l.cut);
            let k = l.push_proto(proto);
            l.units.push((unit.key, k));
            note_mount_images(scene, unit, k, own_image_at);
            nested_sites(scene, unit, k);
            k
        }
    };
    // Its own images, where they show a text of its interface or a parameter: the unit's are made
    // once per scene, with the first mount's texts, and every mount would show that one's. (Not while
    // a unit that mounts it is compiled: its prototype names the inner unit's own, and each of its
    // instances makes them when it is attached, `LazyRuntime::make_sites`.)
    if !own && let Some(reads) = scene.lazy.mount_images.get(&proto).cloned() {
        own_images_for(scene, &reads, &tag, &row_texts, &mut row_images);
    }
    Ok(Prepared { proto, row_facts, row_texts, row_props, row_images, row_signals })
}

/// The sites of the units `unit` mounts itself (`UnitProto::nested`), put in the scene for its proto
/// `outer` (`LazyBranches::nested`): each inner unit added once per scene (its proto, its own texts,
/// images, fonts and shaders), the sites pointing at it. Made per instance when one is attached
/// (`LazyRuntime::make_sites`). For a proto added to a scene: as read, or swapped in, or loaded late.
pub(crate) fn nested_sites(scene: &mut Scene, unit: &UnitProto, outer: u32) {
    if unit.nested.is_empty() {
        return;
    }
    let placed: Vec<(u32, u32, u32)> = unit.inner.iter().map(|u| inner_unit(scene, u)).collect();
    let own = |b: u32, images: bool| -> u32 {
        if b & super::INNER_OWN == 0 {
            return b;
        }
        let (k, at) = (((b & !super::INNER_OWN) >> 16) as usize, b & 0xffff);
        placed.get(k).map_or(b, |p| if images { p.2 } else { p.1 } + at)
    };
    let sites = unit
        .nested
        .iter()
        .map(|t| {
            let mut s = t.clone();
            s.proto = placed.get(t.proto as usize).map_or(t.proto, |p| p.0);
            for (_, b) in &mut s.row_texts {
                *b = own(*b, false);
            }
            for (_, b) in &mut s.row_images {
                *b = own(*b, true);
            }
            for c in &mut s.choices {
                c.proto = placed.get(c.proto as usize).map_or(c.proto, |p| p.0);
                for (_, b) in &mut c.row_texts {
                    *b = own(*b, false);
                }
                for (_, b) in &mut c.row_images {
                    *b = own(*b, true);
                }
            }
            s
        })
        .collect();
    scene.lazy.nested.insert(outer, sites);
}

/// A unit mounted inside another, in `scene` once: its proto and where its own texts and images
/// start, `(proto, text_at, image_at)`.
fn inner_unit(scene: &mut Scene, unit: &UnitProto) -> (u32, u32, u32) {
    let own = scene.lazy.unit_own.iter().find(|(k, _, _)| *k == unit.key).map(|&(_, t, i)| (t, i));
    if let Some(k) = scene.lazy.unit_proto(unit.key) {
        let (t, i) = own.unwrap_or((scene.texts.len() as u32, scene.images.len() as u32));
        return (k, t, i);
    }
    let (text_at, image_at) = own.unwrap_or((scene.texts.len() as u32, scene.images.len() as u32));
    let mut shader_map = Vec::new();
    if own.is_none() && (!unit.own_texts.is_empty() || !unit.own_images.is_empty() || !unit.shaders.is_empty() || !unit.fonts.is_empty()) {
        for (n, v) in &unit.own_texts {
            scene.texts.push((intern(n), v.clone()));
        }
        for (_, source, size) in &unit.own_images {
            let source = match source {
                ImageSource::Live(t) if (t.0 as usize) < unit.own_texts.len() => ImageSource::Live(TextId(text_at + t.0)),
                ImageSource::Html(t, dir, opts) if (t.0 as usize) < unit.own_texts.len() => ImageSource::Html(TextId(text_at + t.0), dir.clone(), opts.clone()),
                other => other.clone(),
            };
            scene.images.push((source, *size));
        }
        for f in &unit.fonts {
            if !scene.fonts.contains(f) {
                scene.fonts.push(f.clone());
            }
        }
        for (k, sh) in unit.shaders.iter().enumerate() {
            shader_map.push((k as u32, scene.shaders.len() as u32));
            scene.shaders.push(sh.clone());
        }
        scene.lazy.unit_own.push((unit.key, text_at, image_at));
    }
    let l = &mut scene.lazy;
    let k = l.push_proto(unit.numbered(shader_map, l.cut));
    l.units.push((unit.key, k));
    note_mount_images(scene, unit, k, image_at);
    nested_sites(scene, unit, k);
    (k, text_at, image_at)
}

/// Complete the name maps of the selected site with a unit returned by the worker.
pub(crate) fn prepare_deferred(scene: &mut Scene, unit: &UnitProto, slot: &LazySlot, bindings: Bindings) -> Result<Prepared, String> {
    let instance = slot.instance.as_ref().expect("deferred mount has an instance");
    let mut site = Site::of_slot(slot, instance.name.clone());
    site.row = instance.row;
    site.facts = bindings.facts;
    site.texts = bindings.texts;
    site.params = bindings.params;
    site.images = bindings.images;
    // Only what the unit reads of what the host shares (a shared model is many names).
    let reads = shared_read(unit);
    let sh = &scene.lazy.deferred_shared;
    site.shared_props = only_read(&sh.params, &reads);
    site.shared_facts = only_read(&sh.facts, &reads);
    site.shared_texts = only_read(&sh.texts, &reads);
    site.shared_images = only_read(&sh.images, &reads);
    site.shared_signals = only_read(&sh.signals, &reads);
    prepare_with(scene, unit, site, Some(&bindings.signals))
}

/// The bare names of what `unit` reads of its host's shared names (`shared.NAME` in its `ext_*`).
pub fn shared_read(unit: &UnitProto) -> std::collections::HashSet<&str> {
    let p = &unit.proto;
    let names = p.ext_props.iter().map(|x| x.1.as_str()).chain(p.ext_facts.iter().map(|x| x.1.as_str())).chain(p.ext_texts.iter().map(|x| x.1.as_str()));
    let names = names.chain(p.ext_images.iter().map(|x| x.1.as_str())).chain(unit.ext_signals.iter().map(|x| x.1.as_str()));
    names.filter_map(|n| n.strip_prefix("shared.")).collect()
}

/// The entries of a shared list that `reads` names, in its order.
pub fn only_read<T: Copy>(list: &[(String, T)], reads: &std::collections::HashSet<&str>) -> Vec<(String, T)> {
    list.iter().filter(|(n, _)| reads.contains(n.as_str())).cloned().collect()
}

/// Adds `unit` to `scene` (once per `unit.key`: a second instance reuses its proto) and an
/// instance slot of it at `site`. Returns the slot's index in `scene.lazy.slots`.
pub fn add_instance(scene: &mut Scene, unit: &UnitProto, site: Site) -> Result<usize, String> {
    let when = site.when.clone();
    let (at_instr, at_behavior, at_rule) = (site.at_instr, site.at_behavior, site.at_rule);
    let (size_w, size_h) = (site.size_w, site.size_h);
    let (under, visible, within, zblock) = (site.under.clone(), site.visible.clone(), site.within, site.zblock);
    let (name, row) = (site.name.clone(), site.row);
    let p = prepare(scene, unit, site)?;
    let l = &mut scene.lazy;
    let slot = LazySlot {
        row: false, present: None, row_scroll: None, row_at: None, row_in_view: None, row_seen: None,
        proto: p.proto,
        row_k: row.unwrap_or(unit.proto.row_k),
        when,
        at_instr,
        at_behavior,
        at_rule,
        size_w,
        size_h,
        under,
        visible,
        within,
        zblock,
        row_facts: p.row_facts,
        row_texts: p.row_texts,
        row_props: p.row_props,
        row_images: p.row_images,
        row_signals: p.row_signals,
        instance: Some(Box::new(InstanceOf { unit: unit.key, name, row })),
        selector: None,
        text_selector: None,
        choices: Vec::new(),
        choice_set: None,
        deferred: None,
        part: false,
    };
    l.slots.push(slot);
    Ok(l.slots.len() - 1)
}

/// Makes the placeholder slot `slot_idx` (emitted by `emit_lazy_slot`) a value mount: one slot for
/// every instance of the row, whose unit is the candidate the selector picks. Each candidate's
/// proto is added to the scene (once per unit) and its names mapped per instance; the slot keeps
/// them per candidate (`LazySlot::choices`) and attaches the picked one at run time.
pub fn add_value_instance(
    scene: &mut Scene,
    slot_idx: usize,
    selector: Option<crate::scene::Expr>,
    text_selector: Option<crate::scene::TextId>,
    choices: Vec<ValueChoice>,
) -> Result<(), String> {
    let base = scene.lazy.slots[slot_idx].clone();
    let mut made: Vec<crate::lazy::SlotChoice> = Vec::with_capacity(choices.len());
    let mut first = None;
    for c in choices {
        let p = prepare(scene, &c.unit, c.site.clone())?;
        if first.is_none() {
            first = Some(p.proto);
        }
        made.push(crate::lazy::SlotChoice {
            key: c.key.clone(),
            unit: c.unit.key,
            name: c.site.name,
            row: c.site.row,
            proto: p.proto,
            row_facts: p.row_facts,
            row_texts: p.row_texts,
            row_props: p.row_props,
            row_images: p.row_images,
            row_signals: p.row_signals,
            deferred: None,
        });
    }
    let slot = LazySlot {
        row: false, present: None, row_scroll: None, row_at: None, row_in_view: None, row_seen: None,
        proto: first.unwrap_or(base.proto),
        row_k: base.row_k,
        when: base.when,
        at_instr: base.at_instr,
        at_behavior: base.at_behavior,
        at_rule: base.at_rule,
        size_w: base.size_w,
        size_h: base.size_h,
        under: base.under,
        visible: base.visible,
        within: base.within,
        zblock: base.zblock,
        row_facts: Vec::new(),
        row_texts: Vec::new(),
        row_props: Vec::new(),
        row_images: Vec::new(),
        row_signals: Vec::new(),
        instance: None,
        selector,
        text_selector,
        choices: made,
        choice_set: None,
        deferred: None,
        part: false,
    };
    scene.lazy.slots[slot_idx] = slot;
    Ok(())
}

#[cfg(test)]
mod mount_name_tests {
    use super::mount_tag;
    use crate::scene::{base_image_name, image_answers};

    #[test]
    fn a_mount_s_images_are_named_after_it_without_its_row() {
        assert_eq!(mount_tag("a"), "a");
        assert_eq!(mount_tag("outer@2.x"), "outer.x");
        assert_eq!(base_image_name("Page.doc@outer.x"), "Page.doc");
        assert_eq!(base_image_name("Page.doc"), "Page.doc");
        assert!(image_answers("Page.doc@a", "Page.doc") && image_answers("Page.doc@a", "Page.doc@a"));
        assert!(!image_answers("Page.doc@a", "Page.doc@b") && !image_answers("Page.doc", "Page.doc@a"));
    }
}
