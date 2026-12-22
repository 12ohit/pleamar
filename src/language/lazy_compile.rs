//! Compiler support for the branches of `for` rows stamped at run time (`crate::lazy`).
//!
//! A branch chosen by `Compiler::row_branch` (its `show:` reads only its record, …, §13 of
//! `docs/design-deferred-include.md`) is compiled ONCE into `Scene::lazy.protos`
//! and replaced in each row by a lightweight `LazySlot` (two bound size properties, two no-op
//! edge instructions, and one sentinel `Candidate` that harvests the row's finalized enclosing
//! transforms, visibility, and scroll container). Anything outside the prototype's supported
//! shape rolls back cleanly and falls back to normal compilation.

use super::*;
use crate::lazy::{IdCollector, LazyProto, LazySlot, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};

#[derive(Default)]
pub(super) struct LazyCompile<'a> {
    /// `(group_node_ptr, row_site)` → index in `Scene::lazy.protos`, or `u32::MAX` if refused.
    protos_by_key: HashMap<(usize, usize), u32>,
    /// True while compiling a prototype body (prevents nested lazy branches).
    pub in_proto: bool,
    /// `(slot_idx, within_zone_name)` resolved after zones are materialized.
    slot_within_names: Vec<(usize, Option<String>)>,
    /// `(slot_idx, rule_node_index)` translated to compiled rule indices after rules compile.
    slot_rule_nodes: Vec<(usize, usize)>,
    /// Identifiers mentioned in sibling `on`/`every` rules of enclosing containers in this row,
    /// so we refuse making a group lazy if an outside rule references a zone/prop inside it.
    outer_rule_words: Vec<HashSet<String>>,
    /// While a prototype is compiled: where its properties start, and the springs it gives to
    /// properties of its row declared before it (a named list's `.scroll`, declared early).
    pub proto_at_props: usize,
    /// While a prototype is compiled: where its instructions start, so a unit mounted inside it
    /// says where its own instructions go (`mount_statement`).
    pub proto_at_instrs: usize,
    pub springs: Vec<(PropId, Spring)>,
    /// What the tree says of the names of a row's branches (`branch_names`), made at the first one.
    pub outside: Option<super::branch_names::Outside<'a>>,
    /// By place (its node): the name something outside it reads, and what it is known by.
    pub named_outside: HashMap<usize, Option<(String, usize)>>,
    pub site_ids: HashMap<usize, String>,
    /// While a whole row is compiled as an instance's prototype (§14), and the heaviest branch inside it
    /// that would be made only where shown: such a row is not an instance yet (nested slots are not done).
    pub row_proto: bool,
    pub heavy_inside: usize,
    pub mount_texts: Vec<u32>,
    pub mount_images: Vec<u32>,
    nested: Vec<(usize, u32)>,
    signals: HashMap<u32, Vec<u32>>,
    pub late: Vec<Late<'a>>,
}

pub(super) struct Late<'a> {
    proto: usize,
    index: usize,
    pub node: &'a Node,
    pub scopes: Vec<Rc<Scope>>,
}

impl<'a> Compiler<'a> {
    /// Records identifiers mentioned in sibling `on`/`every` rules of `entries` while inside a
    /// `for` row, so `try_lazy_group` can safely fall back if a rule crosses the branch boundary.
    pub(super) fn push_outer_rule_words(&mut self, entries: &[&'a Entry]) -> bool {
        if !crate::lazy::enabled() || self.pass != 2 || self.lazy.in_proto || !self.scopes.iter().any(|s| s.row_of.is_some()) {
            return false;
        }
        let mut words = HashSet::default();
        for e in entries {
            let Entry::Node(n) = e else { continue };
            let Some(TokenKind::Id(w)) = n.head.first().map(|t| &t.kind) else { continue };
            if w != "on" && w != "every" {
                continue;
            }
            collect_rule_ids(n, &mut words);
        }
        self.lazy.outer_rule_words.push(words);
        true
    }

    pub(super) fn pop_outer_rule_words(&mut self, pushed: bool) {
        if pushed {
            self.lazy.outer_rule_words.pop();
        }
    }

    fn outer_rule_mentions(&self, bare_name: &str) -> bool {
        self.lazy.outer_rule_words.iter().any(|s| s.contains(bare_name))
    }

    /// A row's branch chosen by `row_branch` (`docs/design-deferred-include.md` §13): compiled once
    /// into a relocatable prototype (`crate::lazy`), for every row of its `for`, and what the slot of
    /// a row is attached by (its `show:` times its row's presence). `None`: it cannot be stamped yet,
    /// and it stays on the road of reading the scene again (`rows::branch_left_out`).
    pub(super) fn branch_proto(&mut self, child: &'a Node, show: &Expr) -> Option<(u32, Expr)> {
        let row_idx = self.scopes.iter().rposition(|s| s.row_of.is_some())?;
        let row = self.scopes[row_idx].row_of.clone()?;
        let telling = row.k == 0 && (std::env::var_os("PLEAMAR_BRANCH_LOG").is_some() || std::env::var_os("PLEAMAR_LAZY_ROWS_LOG").is_some());
        let files = self.files;
        let unit = unit_marker(child.line);
        let refused = |why: &str| {
            if telling {
                eprintln!("stamp  · {}: read again ({why})", crate::language::location(files, child.line));
            }
            // A unit compiled alone says why its component could not be made a prototype.
            if unit {
                UNIT_HOST.with(|u| {
                    if let Some(u) = u.borrow_mut().as_mut() {
                        u.refused.get_or_insert_with(|| why.to_owned());
                    }
                });
            }
        };
        if !crate::lazy::enabled() && !unit {
            return None;
        }
        let why = if self.symbols {
            Some("reading symbols")
        } else if self.lazy.in_proto {
            Some("inside another stamped branch")
        } else if !self.open_pages.is_empty() {
            Some("inside a page")
        } else if self.zblock.is_some() {
            Some("inside a group with z:")
        } else if self.effects_depth > 0 {
            Some("inside effects")
        } else if self.scopes.iter().filter(|s| s.row_of.is_some()).count() > 1 {
            Some("its row is a row of a list inside another list's row")
        } else {
            None
        };
        if let Some(why) = why {
            if self.lazy.row_proto && row.k == 0 {
                self.e.lazy.row_notes.insert(format!("{} at {}: {why}", row.model, crate::language::location(files, child.line)));
            }
            refused(why);
            return None;
        }
        // Attached while its `show:` and its row's presence hold: what reads only facts.
        let mut when = show.clone().clamp(0.0, 1.0);
        for s in &self.scopes[..=row_idx] {
            if let Some(v) = &s.visible {
                when = v.clone() * when;
            }
        }
        let (mut w_ps, mut w_fs) = (Vec::new(), Vec::new());
        when.inputs(&mut w_ps, &mut w_fs);
        if !w_ps.is_empty() || !when.only_inputs() {
            if self.lazy.row_proto && row.k == 0 {
                self.e.lazy.row_notes.insert(format!("{} at {}: its presence reads properties", row.model, crate::language::location(files, child.line)));
            }
            refused("its row's presence reads properties");
            return None;
        }
        let key = (child as *const Node as usize, row.site);
        match self.lazy.protos_by_key.get(&key).copied() {
            Some(u32::MAX) => None,
            Some(idx) => Some((idx, when)),
            None => match self.compile_lazy_proto(child, &row, row_idx) {
                Ok(idx) => {
                    if telling {
                        let p = &self.e.lazy.protos[idx as usize];
                        eprintln!("stamp  · {}: stamped ({} instructions, {} properties, {} zones, {} rules)", crate::language::location(files, child.line), p.instrs.len(), p.props.len(), p.zones.len(), p.rules.len());
                    }
                    self.lazy.protos_by_key.insert(key, idx);
                    Some((idx, when))
                }
                Err(why) => {
                    if self.lazy.row_proto {
                        self.e.lazy.row_notes.insert(format!("{} at {}: {why}", row.model, crate::language::location(files, child.line)));
                    }
                    refused(&why);
                    self.lazy.protos_by_key.insert(key, u32::MAX);
                    None
                }
            },
        }
    }

    /// The slot of a row for the branch stamped from `proto_idx`: two properties its layout reads for
    /// its size (0 until an instance is attached), two instructions that mark where it goes in the
    /// walking order, and a zone-less candidate that learns what is around it (transforms, presence,
    /// the list it scrolls in) when the zones are made.
    pub(super) fn emit_lazy_slot(&mut self, child: &'a Node, proto_idx: u32, when: Expr) -> usize {
        // (Its rows bring their `z:` groups to this level when they are made, pleamar#200.)
        self.z_levels_grow.insert(*self.zparents.last().unwrap_or(&0));
        let row_k = self.scopes.iter().rev().find_map(|s| s.row_of.as_ref()).map_or(0, |r| r.k);
        self.copies += 1;
        let size_w = self.e.prop_with(interned(&self.counted("·lbw")), 0.0, Spring::INSTANT);
        self.copies += 1;
        let size_h = self.e.prop_with(interned(&self.counted("·lbh")), 0.0, Spring::INSTANT);
        let edge_open = self.e.instrs.len();
        self.e.paint(Instr::Transform(Some(Transform::at((0.0.into(), 0.0.into())))));
        let at_instr = self.e.instrs.len();
        self.e.paint(Instr::Transform(None));
        let at_behavior = self.e.behaviors.len();
        let at_rule_node = self.rules.len();

        let slot_idx = self.e.lazy.slots.len();
        self.candidates.push(Candidate {
            line: child.line,
            name: format!("·lbslot{slot_idx}"),
            at: edge_open,
            zblock: self.zblock,
            shape: Shape::rect((0.0.into(), 0.0.into()), (0.0.into(), 0.0.into()), 0.0.into()),
            active: None,
            visible: None,
            under: self.under.clone(),
            forced: false,
            cursor: Cursor::Normal,
            cursor_when: None,
            carries: None,
            carry_icon: None,
            label: None,
            reach: Reach::Any,
            within: None,
            told: None,
            handle: None,
            yields: None,
        });
        self.e.lazy.slots.push(LazySlot {
            proto: proto_idx,
            row_k,
            when,
            at_instr,
            at_behavior,
            at_rule: 0,
            size_w,
            size_h,
            under: Vec::new(),
            visible: None,
            within: None,
            zblock: None,
            row_facts: Vec::new(),
            row_texts: Vec::new(),
            row_props: Vec::new(),
            row_images: Vec::new(),
            row_signals: Vec::new(),
            instance: None,
            selector: None,
            text_selector: None,
            choices: Vec::new(),
            choice_set: None,
            deferred: None,
            part: false,
            row: false,
            present: None,
            row_scroll: None,
            row_at: None,
            row_in_view: None,
            row_seen: None,
        });
        self.lazy.slot_rule_nodes.push((slot_idx, at_rule_node));
        self.last_size = Some((size_w.e(), size_h.e()));
        slot_idx
    }

    /// Compiles the branch `n` once in isolation, as the layout around it reads a child (any
    /// statement: a `column`, a `group`, a component), materializes its own zones/scrolls/rules,
    /// validates prototype restrictions, extracts a `LazyProto`, and rolls back all compiler state.
    fn compile_lazy_proto(&mut self, n: &'a Node, row: &stamp::RowOf, row_idx: usize) -> Result<u32, String> {
        // Only scopes strictly outside the row are forbidden to write; the row's own scope is
        // snapshotted and restored in rollback so declarations inside the prototype inherit the
        // row's exact suffix (`#m0`) without leaking into the rest of the row.
        let saved_scopes_all = self.scopes.clone();
        let outer_ptrs: Vec<*const Scope> = self.scopes[..row_idx].iter().map(Rc::as_ptr).collect();
        let cap_guard = stamp::ProtoCapture::begin(outer_ptrs, row.clone());

        let at_signals = self.e.signals.len();
        let at_protos = self.e.lazy.protos.len();
        let at_slots = self.e.lazy.slots.len();
        let at_pending = self.mounts.pending.len();
        self.lazy.mount_texts.clear();
        self.lazy.mount_images.clear();
        let at_instrs = self.e.instrs.len();
        let at_props = self.e.props.len();
        let at_behaviors = self.e.behaviors.len();
        let at_zblocks = self.e.zblocks.len();
        let at_facts = self.e.facts.len();
        let at_texts = self.e.texts.len();
        let at_images = self.e.images.len();
        let at_prop_aliases = self.e.prop_aliases.len();
        let at_types = self.e.types.len();
        let at_zones = self.e.zones.len();
        let at_zone_springs_e = self.e.zone_springs.len();
        let at_rules_e = self.e.rules.len();
        let at_candidates = self.candidates.len();
        let at_rules = self.rules.len();
        let at_scrolls = self.scrolls.len();
        let at_zone_springs = self.zone_springs.len();
        let at_copies = self.copies;
        let at_next_zparent = self.next_zparent;
        let at_under_len = self.under.len();
        let at_errors = self.errors.len();
        let at_rows_cut = self.e.rows.cut.len();
        let at_inner_cut = self.inner_cut.len();
        let at_others = self.starts_others();
        let saved_last_size = self.last_size.clone();
        let saved_in_slot = self.in_slot;

        self.lazy.in_proto = true;
        self.lazy.proto_at_props = at_props;
        self.lazy.proto_at_instrs = at_instrs;
        self.lazy.springs.clear();
        // As the layout reads its child (`stack`): in a slot of it, its size what it says.
        self.in_slot = true;
        self.last_size = None;
        let mut no_clips = 0;
        let body_res = self.statement(n, &mut no_clips);
        self.in_slot = false;
        self.lazy.in_proto = false;

        let cap = cap_guard.finish();
        let proto_size = self.last_size.take();
        // The rules of the row written in it read the row's scope as it is now, with the names
        // declared after them (what `close_scope` does for a row's rules when the row ends).
        let now = self.scopes.clone();
        let marks = |v: &[Rc<Scope>]| v.iter().map(|e| e.suffix.clone()).collect::<Vec<_>>();
        let ours = marks(&now);
        for r in &mut self.rules[at_rules..] {
            if r.1.len() == now.len() && marks(&r.1) == ours {
                r.1 = now.clone();
            }
        }

        // Check restrictions before materializing.
        let mut fail: Option<String> = None;
        let heavy = std::mem::take(&mut self.lazy.heavy_inside);
        if self.lazy.row_proto && heavy > 0 && heavy >= crate::lazy::row_inner_max() {
            fail = Some(format!("its branches without slots weigh {heavy} together"));
        } else if let Err(e) = &body_res {
            fail = Some(format!("compile error: {}", e.message));
        } else if self.errors.len() > at_errors {
            fail = Some(format!("compile error inside branch: {}", self.errors[at_errors].message.lines().next().unwrap_or("")));
        } else if let Some(why) = &cap.refused {
            fail = Some(why.clone());
        } else if self.e.texts.len() > at_texts || self.e.images.len() > at_images || self.e.types.len() > at_types {
            fail = Some("declares texts, images or types inside branch".to_owned());
        } else if self.e.rows.cut.len() > at_rows_cut || self.inner_cut.len() > at_inner_cut {
            fail = Some("contains a row-cut inner list".to_owned());
        } else if self.starts_others().iter().zip(&at_others).enumerate().any(|(k, (a, b))| a != b && !(self.lazy.row_proto && k == 8) && !OTHERS_NOTED.contains(&k)) {
            const NAMES: [&str; 59] = [
                "brought", "scenes", "libraries", "zones", "sources", "hints", "zone_springs", "fonts", "signals", "layers", "gestures", "pose", "postures", "rules",
                "surfaces", "attachments", "shaders", "blur_values", "popups", "models", "translations", "text_versions", "plugins", "services", "spans",
                "copy_rules", "pages", "twin_of", "pending_surfaces", "pending_levels", "pending_reserves", "pending_zooms", "pending_margins",
                "pending_keyboards", "pending_rates", "pending_anchors", "pending_screens", "hint_at", "errors", "declared", "used", "open_pages",
                "page_defs", "translations(c)", "instance_children", "groups", "zparents", "under", "scopes", "unrequested", "hiding_noted",
                "extra_noted", "twice_noted", "untranslated", "scene_let_lines", "page_reach", "leftover", "leftover_said", "generated",
            ];
            let now = self.starts_others();
            let grew: Vec<&str> = now.iter().zip(&at_others).enumerate().filter(|(k, (a, b))| a != b && !OTHERS_NOTED.contains(k)).map(|(k, _)| NAMES.get(k).copied().unwrap_or("?")).collect();
            fail = Some(format!("makes what a branch cannot carry yet: {}", grew.join(", ")));
        } else if self.e.instrs[at_instrs..].iter().any(|i| matches!(i, Instr::Window { .. } | Instr::Terminal(_))) {
            fail = Some("contains a window or terminal".to_owned());
        } else if proto_size.is_none() {
            fail = Some("branch has no known size".to_owned());
        } else if self.under.len() != at_under_len {
            fail = Some("unbalanced transforms".to_owned());
        }

        // Check no outer rule mentions any zone or prop declared inside this prototype.
        if fail.is_none() {
            for c in &self.candidates[at_candidates..] {
                let bare = c.name.split('#').next().unwrap_or(&c.name);
                if self.outer_rule_mentions(bare) {
                    fail = Some(format!("outer rule references zone '{bare}'"));
                    break;
                }
            }
        }
        if fail.is_none() {
            for (name, _, _) in &self.e.props[at_props..] {
                let bare = name.split('#').next().unwrap_or(name);
                if !bare.starts_with('\u{b7}') && self.outer_rule_mentions(bare) {
                    fail = Some(format!("outer rule references property '{bare}'"));
                    break;
                }
            }
        }

        let rollback = |o: &mut Self, temp_zone_keys: &[String], success: bool| {
            if !success {
                o.e.signals.truncate(at_signals);
                o.signals.0.retain(|_, s| (s.0 as usize) < at_signals);
                o.mounts.row_events.retain(|_, s| (s.0 as usize) < at_signals);
                o.e.lazy.public_events.retain(|&s, _| (s as usize) < at_signals);
                o.e.lazy.protos.truncate(at_protos);
                o.e.lazy.slots.truncate(at_slots);
                o.mounts.pending.truncate(at_pending);
                o.lazy.slot_rule_nodes.retain(|&(i, _)| i < at_slots);
            }
            for k in temp_zone_keys {
                o.zones.remove(k);
            }
            o.zones_twice.retain(|z, _| (*z as usize) < at_zones);
            o.e.instrs.truncate(at_instrs);
            o.e.props.truncate(at_props);
            o.e.behaviors.truncate(at_behaviors);
            o.e.zblocks.truncate(at_zblocks);
            o.e.facts.truncate(at_facts);
            o.e.texts.truncate(at_texts);
            o.e.images.truncate(at_images);
            o.e.prop_aliases.truncate(at_prop_aliases);
            o.e.types.truncate(at_types);
            o.e.zones.truncate(at_zones);
            o.e.zone_springs.truncate(at_zone_springs_e);
            o.e.rules.truncate(at_rules_e);
            o.e.rows.cut.truncate(at_rows_cut);
            o.inner_cut.truncate(at_inner_cut);
            o.candidates.truncate(at_candidates);
            o.rules.truncate(at_rules);
            o.scrolls.truncate(at_scrolls);
            o.zone_springs.truncate(at_zone_springs);
            o.errors.truncate(at_errors);
            o.props.0.retain(|_, p| (p.0 as usize) < at_props);
            o.facts.0.retain(|_, f| (f.0 as usize) < at_facts);
            // The images the prototype declared are gone from `e.images`: their names (and the site that says "read
            // again, same image") must go too, or the row read again is handed an id that is no image.
            o.images.0.retain(|_, i| (i.0 as usize) < at_images);
            o.image_sites.0.retain(|_, (_, i)| (i.0 as usize) < at_images);
            o.measurements.0.retain(|_, (a, _)| (a.0 as usize) < at_props);
            o.twins.0.retain(|_, p| (p.0 as usize) < at_props);
            for list in o.let_props.0.values_mut() {
                list.retain(|(_, p)| (p.0 as usize) < at_props);
            }
            for (m, k) in &cap.writes {
                match *m {
                    12 => { o.lets.remove(k.as_str()); }
                    13 => { o.let_lines.remove(k.as_str()); }
                    14 => { o.loose_lets.remove(k.as_str()); }
                    15 => { o.colors.remove(k.as_str()); }
                    16 => { o.springs.remove(k.as_str()); }
                    19 => { o.prop_sites.remove(k.as_str()); }
                    22 => { o.elements.remove(k.as_str()); }
                    23 => { o.folds.remove(k.as_str()); }
                    27 => { o.color_alpha.remove(k.as_str()); }
                    41 => { o.row_scrolls.0.remove(k.as_str()); }
                    43 => { o.zone_springs_named.0.remove(k.as_str()); }
                    _ => {}
                }
            }
            o.scopes = saved_scopes_all.clone();
            o.copies = at_copies;
            o.next_zparent = at_next_zparent;
            o.last_size = saved_last_size.clone();
            o.in_slot = saved_in_slot;
        };

        if let Some(why) = fail {
            rollback(self, &[], false);
            return Err(why);
        }

        // Materialize prototype's own zones, zone_springs, scrolls, and rules.
        let mut named = std::collections::HashSet::new();
        let proto_rule_nodes: Vec<(&'a Node, Vec<Rc<Scope>>)> = self.rules.drain(at_rules..).collect();
        let saved_scopes = std::mem::take(&mut self.scopes);
        self.unwatched.set(true);
        for (rn, rscopes) in &proto_rule_nodes {
            self.scopes = rscopes.clone();
            let feedback = rn.body.as_deref().unwrap_or(&[]).iter().filter_map(|e| match e {
                Entry::Node(x) if matches!(x.head.first().map(|t| &t.kind), Some(TokenKind::Id(s)) if s == "ripple") => x.head.get(1),
                _ => None,
            });
            for f in rn.head.iter().chain(feedback) {
                if let TokenKind::Id(s) = &f.kind {
                    PEEKED.with(|m| m.set((f.line, f.col)));
                    let g = self.global(s);
                    if let Some(m) = self.screen_mark() {
                        named.insert(format!("{g}{m}"));
                    }
                    named.insert(g);
                }
            }
        }
        self.unwatched.set(false);
        self.scopes = saved_scopes;

        let mut proto_zones: Vec<Zone> = Vec::new();
        let mut proto_zone_map: HashMap<String, ZoneId> = HashMap::default();
        let mut temp_zone_keys: Vec<String> = Vec::new();
        let proto_candidates: Vec<Candidate> = self.candidates.drain(at_candidates..).collect();
        for k in proto_candidates {
            if let Some(i) = k.name.strip_prefix("·lbslot").and_then(|n| n.parse::<usize>().ok()) {
                let slot = &mut self.e.lazy.slots[i];
                slot.under = k.under.into_iter().skip(at_under_len).collect();
                slot.visible = k.visible;
                slot.zblock = k.zblock.map(|b| b - at_zblocks as u32);
                slot.within = k.within.as_ref().and_then(|w| proto_zone_map.get(w).copied());
                slot.at_instr -= at_instrs;
                slot.at_behavior -= at_behaviors;
                continue;
            }
            if !(k.forced || k.active.is_some() || named.contains(&k.name)) {
                continue;
            }
            if k.at < at_instrs || self.zones.contains_key(&k.name) {
                rollback(self, &temp_zone_keys, false);
                return Err("zone position or name conflict".to_owned());
            }
            let local_z = ZoneId(proto_zones.len() as u32);
            let local_under = if k.under.len() >= at_under_len { k.under[at_under_len..].to_vec() } else { Vec::new() };
            let active = match (k.active, k.visible) {
                (Some(a), Some(v)) => a * v,
                (a, v) => a.or(v).unwrap_or(Expr::K(1.0)),
            };
            let within = match k.within {
                Some(w) => match proto_zone_map.get(&w).copied() {
                    Some(z) => Some(z),
                    None => {
                        rollback(self, &temp_zone_keys, false);
                        return Err(format!("zone references external scroll container '{w}'"));
                    }
                },
                None => None,
            };
            let zblock = match k.zblock {
                Some(b) if (b as usize) >= at_zblocks => Some(b - at_zblocks as u32),
                Some(_) => {
                    rollback(self, &temp_zone_keys, false);
                    return Err("zone belongs to external zblock".to_owned());
                }
                None => None,
            };
            proto_zones.push(Zone {
                id: interned(&k.name),
                shape: k.shape,
                active,
                cursor: k.cursor,
                under: std::sync::Arc::new(local_under),
                at: k.at - at_instrs,
                zblock,
                label: k.label.map(Box::new),
                reach: k.reach,
                scrolls: None,
                sideways: false,
                within,
                line: k.line,
                rare: ZoneRare { cursor_when: k.cursor_when, carries: k.carries, carry_icon: k.carry_icon, told: k.told, handle: k.handle, yields: k.yields }.kept(),
            });
            proto_zone_map.insert(k.name.clone(), local_z);
            self.zones.insert(k.name.clone(), ZoneId((at_zones + local_z.0 as usize) as u32));
            temp_zone_keys.push(k.name);
        }

        // Prototype's zone springs.
        let mut proto_zone_springs: Vec<(ZoneId, PropId, PropId)> = Vec::new();
        for (name, hover, pressed) in self.zone_springs.drain(at_zone_springs..) {
            if let Some(&z) = proto_zone_map.get(&name) {
                proto_zone_springs.push((z, hover, pressed));
            }
        }

        // Prototype's scrolls (inner scrollable lists inside the branch).
        let wheel = self.facts["wheel"].e();
        let (dx, dy) = (self.facts["drag.dx"].e(), self.facts["drag.dy"].e());
        let proto_scrolls: Vec<stamp::Scroll> = self.scrolls.drain(at_scrolls..).collect();
        let mut scroll_rules: Vec<Rule> = Vec::new();
        for (name, prop, until, step, spring, grab, pinned, inertia) in proto_scrolls {
            let Some(&local_z) = proto_zone_map.get(&name) else { continue };
            let sideways = self.row_scrolls.contains(&name);
            proto_zones[local_z.0 as usize].scrolls = Some(prop);
            proto_zones[local_z.0 as usize].sideways = sideways;
            let at_end = |to: &Expr| to.clone().gt(until.clone() - Expr::K(2.0));
            let a = (prop.e() - wheel.clone() * step).max(Expr::K(0.0)).min(until.clone());
            let mut on_wheel = vec![Effect::Animate(Transition { prop, to: a.clone(), spring, delay: Duration::ZERO })];
            if let Some(f) = pinned {
                on_wheel.push(Effect::Fact(f, at_end(&a)));
            }
            scroll_rules.push(Rule { when: Trigger::Wheel(local_z), guard: None, effects: on_wheel });
            let amount = if sideways { dx.clone() } else { dy.clone() };
            let mut on_grab = vec![Effect::Fact(grab, prop.e())];
            if inertia {
                on_grab.push(Effect::Halt { prop, until: until.clone(), pinned });
            }
            scroll_rules.push(Rule { when: Trigger::Grab(local_z), guard: None, effects: on_grab });
            let a = (grab.e() - amount).max(Expr::K(0.0)).min(until.clone());
            let mut on_drag = vec![Effect::Animate(Transition { prop, to: a.clone(), spring: Spring::QUICK, delay: Duration::ZERO })];
            if let Some(f) = pinned {
                on_drag.push(Effect::Fact(f, at_end(&a)));
            }
            scroll_rules.push(Rule { when: Trigger::Drag(local_z), guard: None, effects: on_drag });
            if inertia {
                scroll_rules.push(Rule { when: Trigger::Throw(local_z), guard: None, effects: vec![Effect::Fling { prop, row: sideways, until: until.clone(), pinned }] });
            }
            if let Some(f) = pinned {
                let shown = proto_zones[local_z.0 as usize].active.clone();
                self.e.behaviors.push(Behavior::Stick { scroll: prop, until: until.clone().into(), pinned: f, shown: shown.into() });
                scroll_rules.push(Rule { when: Trigger::Change(until.clone()), guard: Some(f.e().gt(Expr::K(0.5))), effects: vec![Effect::Animate(Transition { prop, to: until.clone(), spring, delay: Duration::ZERO })] });
            }
        }

        // Compile prototype's rules now.
        let saved_scopes = std::mem::take(&mut self.scopes);
        let mut rule_err: Option<String> = None;
        let mut late = Vec::new();
        let mut starts = Vec::new();
        for (rn, rscopes) in proto_rule_nodes {
            starts.push(scroll_rules.len() + self.e.rules.len() - at_rules_e);
            self.scopes = rscopes;
            let mut c = Cur::new(&rn.head, rn.line, rn.col);
            let word = c.id("on or every").unwrap_or_default();
            let before = self.e.rules.len();
            self.lazy.in_proto = true;
            let result = self.rule(rn, &word, &mut c);
            self.lazy.in_proto = false;
            if let Err(f) = result {
                if self.lazy.row_proto {
                    self.e.rules.truncate(before);
                    late.push(Late {
                        proto: self.e.lazy.protos.len(),
                        index: *starts.last().unwrap(),
                        node: rn,
                        scopes: self.scopes.clone(),
                    });
                    continue;
                }
                rule_err = Some(f.message);
                break;
            }
        }
        self.scopes = saved_scopes;
        if let Some(why) = rule_err {
            rollback(self, &temp_zone_keys, false);
            return Err(format!("rule compile error: {why}"));
        }
        starts.push(scroll_rules.len() + self.e.rules.len() - at_rules_e);
        let mut proto_rules: Vec<Rule> = self.e.rules.drain(at_rules_e..).collect();
        for r in &mut proto_rules {
            if let Err(why) = remap_rule_zones(r, at_zones, self.lazy.row_proto) {
                rollback(self, &temp_zone_keys, false);
                return Err(why);
            }
        }
        // Scroll rules go first, matching `materialize_zones` running before user rules.
        scroll_rules.extend(proto_rules);
        let proto_rules = scroll_rules;

        // Drain prototype items from `self.e`.
        let proto_instrs: Vec<Instr> = self.e.instrs.drain(at_instrs..).collect();
        let proto_props: Vec<(&'static str, f32, Spring)> = self.e.props.drain(at_props..).collect();
        let mut proto_behaviors: Vec<Behavior> = self.e.behaviors.drain(at_behaviors..).collect();
        let mut proto_zblocks: Vec<ZBlock> = self.e.zblocks.drain(at_zblocks..).collect();
        for zb in &mut proto_zblocks {
            zb.range = zb.range.start.saturating_sub(at_instrs)..zb.range.end.saturating_sub(at_instrs);
        }
        let proto_facts: Vec<(&'static str, f32)> = self.e.facts.drain(at_facts..).collect();
        let proto_prop_aliases: Vec<(&'static str, PropId)> = self.e.prop_aliases.drain(at_prop_aliases..).collect();
        let (sw, sh) = proto_size.unwrap();
        proto_behaviors.push(Behavior::Bind { prop: SIZE_W_PLACEHOLDER, to: sw });
        proto_behaviors.push(Behavior::Bind { prop: SIZE_H_PLACEHOLDER, to: sh });

        // Discover row-dependent external (base) IDs referenced by this prototype.
        let mut ids = IdCollector::default();
        self.lazy.slot_rule_nodes.retain(|&(i, node)| {
            if i < at_slots { return true; }
            self.e.lazy.slots[i].at_rule = starts[node - at_rules];
            false
        });
        ids.texts.extend(self.lazy.mount_texts.drain(..));
        ids.images.extend(self.lazy.mount_images.drain(..));
        for (i, slot) in self.e.lazy.slots.iter().enumerate().skip(at_slots) {
            self.lazy.nested.push((i, self.e.lazy.protos.len() as u32));
            if let Some(inner) = self.e.lazy.protos.get(slot.proto as usize) {
                ids.props.extend(inner.ext_props.iter().map(|(i, _)| i.0));
                ids.facts.extend(inner.ext_facts.iter().map(|(i, _)| i.0));
                ids.texts.extend(inner.ext_texts.iter().map(|(i, _)| i.0));
                ids.images.extend(inner.ext_images.iter().map(|(i, _)| i.0));
            }
            ids.expr(&slot.when);
            ids.opt(&slot.selector);
            ids.opt(&slot.visible);
            if let Some(t) = slot.text_selector { ids.texts.insert(t.0); }
            for t in &slot.under { ids.transform(t); }
        }
        for i in &proto_instrs { ids.instr(i); }
        for b in &proto_behaviors { ids.behavior(b); }
        for z in &proto_zones { ids.zone(z); }
        for r in &proto_rules { ids.rule(r); }
        for zb in &proto_zblocks { ids.expr(&zb.z); }
        for &(_, h, p) in &proto_zone_springs {
            ids.props.insert(h.0);
            ids.props.insert(p.0);
        }
        let test_marks = [
            format!("#{}{}", row.var, row.k),
            format!("{}.{}", row.model, row.k),
            format!("#{}{}", row.var, row.k + 1),
            format!("{}.{}", row.model, row.k + 1),
        ];
        let empty_counters: HashMap<String, (String, usize)> = HashMap::default();
        let row_dependent = |name: &str| stamp::carry_name(name, &test_marks, &empty_counters, 0, 0) != name;

        let mut ext_facts: Vec<(FactId, String)> = ids
            .facts
            .iter()
            .copied()
            .filter(|&f| (f as usize) < at_facts)
            .filter_map(|f| {
                let name = self.e.facts.get(f as usize)?.0;
                row_dependent(name).then(|| (FactId(f), name.to_owned()))
            })
            .collect();
        ext_facts.sort_by_key(|(f, _)| f.0);

        let mut ext_texts: Vec<(TextId, String)> = ids
            .texts
            .iter()
            .copied()
            .filter_map(|t| {
                let name = self.e.texts.get(t as usize)?.0;
                row_dependent(name).then(|| (TextId(t), name.to_owned()))
            })
            .collect();
        ext_texts.sort_by_key(|(t, _)| t.0);

        let mut ext_props: Vec<(PropId, String)> = ids
            .props
            .iter()
            .copied()
            .filter(|&p| (p as usize) < at_props && PropId(p) != SIZE_W_PLACEHOLDER && PropId(p) != SIZE_H_PLACEHOLDER)
            .filter_map(|p| {
                let name = self.e.props.get(p as usize)?.0;
                row_dependent(name).then(|| (PropId(p), name.to_owned()))
            })
            .collect();
        ext_props.sort_by_key(|(p, _)| p.0);

        let image_names: HashMap<u32, String> = self.images.iter().map(|(n, i)| (i.0, n.clone())).collect();
        let mut ext_images: Vec<(ImageId, String)> = ids
            .images
            .iter()
            .copied()
            .filter_map(|i| {
                let name = image_names.get(&i)?;
                row_dependent(name).then(|| (ImageId(i), name.clone()))
            })
            .collect();
        ext_images.sort_by_key(|(i, _)| i.0);

        let copies_span = self.copies.saturating_sub(at_copies);
        let zparent_span = self.next_zparent.saturating_sub(at_next_zparent);

        // Clean up compiler tables and restore state to before prototype compilation.
        rollback(self, &temp_zone_keys, true);

        let proto = LazyProto {
            row_var: row.var.clone(),
            row_model: row.model.clone(),
            row_k: row.k,
            row_keyed: row.keyed,
            row_count: row.count,
            src_props: at_props,
            src_instrs: at_instrs,
            src_behaviors: at_behaviors,
            src_zblocks: at_zblocks,
            src_facts: at_facts,
            src_zparent: at_next_zparent,
            src_copies: at_copies,
            copies_span,
            zparent_span,
            instrs: proto_instrs,
            props: proto_props,
            behaviors: proto_behaviors,
            zones: proto_zones,
            rules: proto_rules,
            zblocks: proto_zblocks,
            zone_springs: proto_zone_springs,
            facts: proto_facts,
            prop_aliases: proto_prop_aliases,
            counters: cap.counters,
            springs: std::mem::take(&mut self.lazy.springs),
            ext_facts,
            ext_texts,
            ext_props,
            ext_images,
            ..Default::default()
        };
        let idx = self.e.lazy.protos.len() as u32;
        if self.e.signals.len() > at_signals {
            self.lazy.signals.insert(idx, (at_signals as u32..self.e.signals.len() as u32).collect());
        }
        self.lazy.late.extend(late);
        self.e.lazy.protos.push(std::sync::Arc::new(proto));
        Ok(idx)
    }

    /// Called at the start of `materialize_zones` (before draining `self.candidates`): harvests
    /// each slot's finalized enclosing transforms, visibility, `z:` block, and scroll container name.
    /// Matches sentinel candidates by name (`·lbslot{N}`) so earlier `candidates.insert(...)`
    /// calls from enclosing named stacks never shift the lookup.
    pub(super) fn harvest_lazy_slots_before_zones(&mut self) {
        if self.e.lazy.slots.is_empty() {
            return;
        }
        for c in &self.candidates {
            let Some(slot_idx) = c.name.strip_prefix("·lbslot").and_then(|s| s.parse::<usize>().ok()) else {
                continue;
            };
            if let Some(slot) = self.e.lazy.slots.get_mut(slot_idx) {
                slot.under = c.under.clone();
                slot.visible = c.visible.clone();
                slot.zblock = c.zblock;
                self.lazy.slot_within_names.push((slot_idx, c.within.clone()));
            }
        }
    }

    /// Called at the end of `materialize_zones` (now `self.zones` is populated): resolves each
    /// slot's enclosing scroll container zone (`within`).
    pub(super) fn finish_lazy_slots_after_zones(&mut self) {
        for (slot_idx, within_name) in std::mem::take(&mut self.lazy.slot_within_names) {
            if let Some(name) = within_name {
                self.e.lazy.slots[slot_idx].within = self.zones.get(&name).copied();
            }
        }
    }

    /// A rule the row could not read yet gets the same names as a host rule.
    /// Put its local names after the finished scene while reading it, then translate
    /// those numbers back. A later host declaration may have reused a local number.
    pub(super) fn finish_row_rules(&mut self) {
        let saved = std::mem::take(&mut self.scopes);
        for late in std::mem::take(&mut self.lazy.late).into_iter().rev() {
            self.scopes = late.scopes;
            let p = &self.e.lazy.protos[late.proto];
            let (np, nf, nz) = (self.e.props.len(), self.e.facts.len(), self.e.zones.len());
            let mut ids = crate::lazy::Renumber::default();
            for (i, &(name, ..)) in p.props.iter().enumerate() {
                self.props.insert(name.to_owned(), PropId((np + i) as u32));
                ids.props.push(((np + i) as u32, (p.src_props + i) as u32));
            }
            for (i, &(name, _)) in p.facts.iter().enumerate() {
                self.facts.insert(name.to_owned(), FactId((nf + i) as u32));
                ids.facts.push(((nf + i) as u32, (p.src_facts + i) as u32));
            }
            for (i, z) in p.zones.iter().enumerate() {
                self.zones.insert(z.id.to_owned(), ZoneId((nz + i) as u32));
            }
            for i in p.src_props..(p.src_props + p.props.len()).min(np) {
                ids.props.push((i as u32, crate::lazy::HOST_ID | i as u32));
            }
            for i in p.src_facts..(p.src_facts + p.facts.len()).min(nf) {
                ids.facts.push((i as u32, crate::lazy::HOST_ID | i as u32));
            }
            self.e.props.extend_from_slice(&p.props);
            self.e.facts.extend_from_slice(&p.facts);
            let before = self.e.rules.len();
            let n = late.node;
            let mut c = Cur::new(&n.head, n.line, n.col);
            let word = c.id("on or every").unwrap_or_default();
            if let Err(f) = self.rule(n, &word, &mut c) { self.push_error(f); }
            self.e.props.truncate(np);
            self.e.facts.truncate(nf);
            self.props.0.retain(|_, id| (id.0 as usize) < np);
            self.facts.0.retain(|_, id| (id.0 as usize) < nf);
            self.zones.0.retain(|_, id| (id.0 as usize) < nz);
            let part = LazyProto { rules: self.e.rules.split_off(before), ..Default::default() };
            let mut rules = crate::lazy::renumbered(&part, &ids).rules;
            let p = std::sync::Arc::make_mut(&mut self.e.lazy.protos[late.proto]);
            let mut used = IdCollector::default();
            for r in &mut rules {
                remap_rule_zones(r, nz, true).unwrap();
                used.rule(r);
            }
            let prefix = format!("{}.{}.", p.row_model, p.row_k);
            for f in used.facts {
                if let Some(&(name, _)) = self.e.facts.get(f as usize)
                    && name.starts_with(&prefix) && !p.ext_facts.iter().any(|(id, _)| id.0 == f) {
                    p.ext_facts.push((FactId(f), name.to_owned()));
                }
            }
            p.rules.splice(late.index..late.index, rules);
        }
        self.scopes = saved;
    }

    /// Called after rules compile: translates each slot's `at_rule`, pre-resolves each slot's
    /// row-dependent external IDs (`row_facts`, `row_texts`, `row_props`, `row_images`), and
    /// records base scene sizes.
    pub(super) fn finish_lazy_slots_after_rules(&mut self, starts_at: &[usize]) {
        // A unit compiled alone keeps the images' names: its prototype names what it reads from outside.
        UNIT_HOST.with(|u| {
            if let Some(u) = u.borrow_mut().as_mut() {
                u.images = self.images.iter().map(|(n, i)| (n.clone(), i.0)).collect();
            }
        });
        if self.e.lazy.is_empty() {
            return;
        }
        for (slot_idx, node_idx) in std::mem::take(&mut self.lazy.slot_rule_nodes) {
            let at = node_idx.min(starts_at.len().saturating_sub(1));
            self.e.lazy.slots[slot_idx].at_rule = starts_at[at];
        }
        let empty_counters: HashMap<String, (String, usize)> = HashMap::default();
        for slot in &mut self.e.lazy.slots {
            // A unit's mount: made its instance below (`finish_mounts`).
            if slot.proto == super::mount_statement::PENDING {
                continue;
            }
            let proto = &self.e.lazy.protos[slot.proto as usize];
            let marks = [
                format!("#{}{}", proto.row_var, proto.row_k),
                format!("{}.{}", proto.row_model, proto.row_k),
                format!("#{}{}", proto.row_var, slot.row_k),
                format!("{}.{}", proto.row_model, slot.row_k),
            ];
            if slot.row_k != proto.row_k && let Some(ids) = self.lazy.signals.get(&slot.proto) {
                for &id in ids {
                    let (name, outgoing) = self.e.signals[id as usize];
                    let carried = stamp::carry_name(name, &marks, &empty_counters, 0, 0);
                    if name == carried { continue; }
                    let local = self.e.signals.len() as u32;
                    self.e.signals.push((interned(&carried), outgoing));
                    if let Some(&public) = self.e.lazy.public_events.get(&id) {
                        self.e.lazy.public_events.insert(local, public);
                    }
                    slot.row_signals.push((id, local));
                }
            }
            for (fid, name) in &proto.ext_facts {
                let carried = stamp::carry_name(name, &marks, &empty_counters, 0, 0);
                if let Some(&target) = self.facts.get(&carried) {
                    slot.row_facts.push((fid.0, target.0));
                }
            }
            for (tid, name) in &proto.ext_texts {
                let carried = stamp::carry_name(name, &marks, &empty_counters, 0, 0);
                if let Some(&target) = self.texts.get(&carried) {
                    slot.row_texts.push((tid.0, target.0));
                }
            }
            for (pid, name) in &proto.ext_props {
                let carried = stamp::carry_name(name, &marks, &empty_counters, 0, 0);
                if let Some(&target) = self.props.get(&carried) {
                    slot.row_props.push((pid.0, target.0));
                }
            }
            for (iid, name) in &proto.ext_images {
                let carried = stamp::carry_name(name, &marks, &empty_counters, 0, 0);
                if let Some(&target) = self.images.get(&carried) {
                    slot.row_images.push((iid.0, target.0));
                }
            }
            slot.row_facts.sort_by_key(|&(a, _)| a);
            slot.row_texts.sort_by_key(|&(a, _)| a);
            slot.row_props.sort_by_key(|&(a, _)| a);
            slot.row_images.sort_by_key(|&(a, _)| a);
        }
        self.e.lazy.base_instrs = self.e.instrs.len();
        self.e.lazy.base_behaviors = self.e.behaviors.len();
        self.e.lazy.base_rules = self.e.rules.len();
        self.e.lazy.base_zones = self.e.zones.len();
        self.e.lazy.base_zblocks = self.e.zblocks.len();
        self.e.lazy.base_props = self.e.props.len();
        self.e.lazy.base_facts = self.e.facts.len();
        self.e.lazy.base_zone_springs = self.e.zone_springs.len();
        self.e.lazy.next_zparent = self.next_zparent;
        self.finish_mounts();
        // The mount pass needs stable site indices. Only now separate the templates.
        let l = &mut self.e.lazy;
        let mut nested = self.lazy.nested.drain(..).peekable();
        for (i, slot) in std::mem::take(&mut l.slots).into_iter().enumerate() {
            if let Some((_, proto)) = nested.next_if(|&(k, _)| k == i) {
                l.nested.entry(proto).or_default().push(slot);
            } else {
                l.slots.push(slot);
            }
        }
        l.base_slots = l.slots.len();
    }
}

impl<'a> Compiler<'a> {
    /// Rows as instances (§14 of `docs/design-deferred-include.md`): a row's rules are compiled with its
    /// prototype, when the row is read, so an event declared further down (in a group drawn later, as
    /// ola's `chat/memmenus.plm` declares what its chat's rows emit) is not known yet. Before the drawing
    /// pass, the events written in plain groups (not in a component, a `for`/`repeat` or a page) are
    /// declared: the same signal, with what it carries, that their own declaration finds later.
    pub(super) fn declare_events_early(&mut self, entries: &'a [Entry]) {
        let mut pages: Vec<bool> = Vec::new();
        for e in entries {
            let Entry::Node(n) = e else { continue };
            let Some(TokenKind::Id(w)) = n.head.first().map(|t| &t.kind) else { continue };
            match w.as_str() {
                "include" if n.head.len() == 1 => {
                    pages.pop();
                }
                "include" => pages.push(matches!(n.head.get(2).map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "while")),
                _ if pages.iter().any(|p| *p) => {}
                "event" => {
                    let Some(TokenKind::Id(name)) = n.head.get(1).map(|t| &t.kind) else { continue };
                    if name.contains(['$', '.']) || self.signals.contains_key(name.as_str()) {
                        continue;
                    }
                    let mut fields: Vec<&'static str> = Vec::new();
                    let mut k = 2;
                    if matches!(n.head.get(k).map(|t| &t.kind), Some(TokenKind::Sym("("))) {
                        k += 1;
                        while let Some(t) = n.head.get(k) {
                            k += 1;
                            match &t.kind {
                                TokenKind::Id(f) => fields.push(interned(f)),
                                TokenKind::Sym(")") => break,
                                _ => {}
                            }
                        }
                    }
                    let outgoing = matches!(n.head.get(k).map(|t| &t.kind), Some(TokenKind::Sym("->")));
                    if !fields.is_empty() {
                        self.event_fields.insert(name.clone(), fields);
                    }
                    let s = if outgoing { self.e.outgoing_signal(interned(name)) } else { self.e.signal(interned(name)) };
                    self.signals.insert(name.clone(), s);
                }
                "for" | "repeat" | "component" | "scene" => {}
                _ if is_definition(n) => {}
                _ => {
                    if let Some(body) = n.body.as_deref() {
                        self.declare_events_early(body);
                    }
                }
            }
        }
    }
}

/// Of what `starts_others` counts, what only notes something said or seen (a text not translated, a
/// name used or declared, a note said once): it may grow while a branch is compiled, and stays. And
/// the rules a layout makes as it is read (a list's window over its model): they are the branch's,
/// taken with its other rules.
const OTHERS_NOTED: [usize; 7] = [13, 39, 40, 50, 51, 52, 53];

fn collect_rule_ids(n: &Node, out: &mut HashSet<String>) {
    for t in &n.head {
        if let TokenKind::Id(s) = &t.kind {
            out.insert(s.split('.').next().unwrap_or(s).to_owned());
        }
    }
    if let Some(body) = &n.body {
        for e in body {
            match e {
                Entry::Prop { name, value, .. } => {
                    out.insert(name.split('.').next().unwrap_or(name).to_owned());
                    for t in value {
                        if let TokenKind::Id(s) = &t.kind {
                            out.insert(s.split('.').next().unwrap_or(s).to_owned());
                        }
                    }
                }
                Entry::Node(x) => collect_rule_ids(x, out),
            }
        }
    }
}

fn remap_rule_zones(r: &mut Rule, at_zones: usize, host: bool) -> Result<(), String> {
    let shift = |z: &mut ZoneId| -> Result<(), String> {
        if (z.0 as usize) < at_zones {
            if host { z.0 |= crate::lazy::HOST_ID; return Ok(()); }
            return Err("rule references a zone outside the lazy branch".to_owned());
        }
        z.0 -= at_zones as u32;
        Ok(())
    };
    match &mut r.when {
        Trigger::Enter(z)
        | Trigger::Leave(z)
        | Trigger::Press(z)
        | Trigger::Double(z)
        | Trigger::Grab(z)
        | Trigger::PressWith(z, _)
        | Trigger::Release(z)
        | Trigger::Wheel(z)
        | Trigger::Pinch(z)
        | Trigger::Drag(z)
        | Trigger::Throw(z)
        | Trigger::Hold { zone: z, .. }
        | Trigger::Receive(z)
        | Trigger::Carry(z) => shift(z)?,
        Trigger::Above { zone, also, .. } | Trigger::Away { zone, also, .. } => {
            shift(zone)?;
            for z in also {
                shift(z)?;
            }
        }
        _ => {}
    }
    for e in &mut r.effects {
        if let Effect::Ripple(z) = e {
            shift(z)?;
        }
    }
    Ok(())
}
