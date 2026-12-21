//! The render requests a unit when a slot first picks it. Only the worker reads
//! files and compiles; its reply wakes the render even when the scene is idle.

use super::{DeferredUnit, UnitProto};
use crate::lazy::{LazyProto, LazyRuntime, LazySlot, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};
use crate::scene::{Behavior, Content, Expr, Instr, Scene, Style, ToRender, color};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::sync::{Arc, mpsc};

enum State {
    Idle,
    Loading(u64),
    Ready(Arc<UnitProto>),
    Failed(u32),
}

struct Request {
    ticket: u64,
    index: u32,
    source: DeferredUnit,
    /// The scene's translations (a unit is compiled with them, as the scene would).
    translations: Option<Arc<crate::scene::Translations>>,
}

type Loaded = (u64, u32, Result<Arc<UnitProto>, String>);

/// What a frame waits, in all, for the drawings first asked for in it. One kept on the disk is read
/// in a few milliseconds and is there in the same frame; one to compile comes frames later, and
/// its place is empty until then.
const FRAME_WAITS: Duration = Duration::from_millis(12);
/// A film has no hurry and its frames are the same each time: it waits for them.
const FILM_WAITS: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct Loader {
    jobs: Option<mpsc::Sender<Request>>,
    states: Vec<State>,
    next_ticket: u64,
    generation: Arc<AtomicU64>,
    loaded: Option<mpsc::Receiver<Loaded>>,
    /// What this frame may still wait for drawings asked for in it (`begin_frame`).
    patience: Duration,
    pub started_plugins: std::collections::HashSet<String>,
    /// The scene's translations, made once per scene (`reset`).
    translations: Option<Option<Arc<crate::scene::Translations>>>,
}

enum Poll {
    Pending,
    Ready(Arc<UnitProto>),
    Failed(u32),
}

impl Loader {
    pub fn reset(&mut self, sources: usize) {
        self.generation.store(self.next_ticket, Ordering::Relaxed);
        self.states.clear();
        self.states.resize_with(sources, || State::Idle);
        self.started_plugins.clear();
        self.translations = None;
    }

    /// A drawing already loaded before the scene came (`preload`): there in the frame that asks.
    pub fn prime(&mut self, index: u32, unit: Arc<UnitProto>) {
        if let Some(state) = self.states.get_mut(index as usize) {
            *state = State::Ready(unit);
        }
    }

    pub fn begin_frame(&mut self) {
        self.patience = if crate::platform::film::on() { FILM_WAITS } else { FRAME_WAITS };
    }

    /// The drawings that came (`ToRender::UnitsLoaded`).
    pub fn take(&mut self, scene: &mut Scene, rt: &mut LazyRuntime) {
        while let Some((ticket, index, result)) = self.loaded.as_ref().and_then(|l| l.try_recv().ok()) {
            self.finish(scene, rt, ticket, index, result);
        }
    }

    /// Waits for the one just asked for, as long as this frame can.
    fn wait_for(&mut self, index: u32, scene: &mut Scene, rt: &mut LazyRuntime) {
        let began = Instant::now();
        while matches!(self.states[index as usize], State::Loading(_)) {
            let left = self.patience.saturating_sub(began.elapsed());
            if left.is_zero() {
                break;
            }
            let Some(Ok((ticket, index, result))) = self.loaded.as_ref().map(|l| l.recv_timeout(left)) else { break };
            self.finish(scene, rt, ticket, index, result);
        }
        self.patience = self.patience.saturating_sub(began.elapsed());
    }

    fn request(&mut self, index: u32, scene: &Scene, to_render: &mpsc::Sender<ToRender>) -> Poll {
        let sources = &scene.lazy.deferred_units;
        let state = &mut self.states[index as usize];
        match state {
            State::Loading(_) => return Poll::Pending,
            State::Ready(unit) => return Poll::Ready(unit.clone()),
            State::Failed(proto) => return Poll::Failed(*proto),
            State::Idle => {}
        }
        let source = sources[index as usize].clone();
        let translations = self.translations.get_or_insert_with(|| (!scene.translations.is_empty()).then(|| Arc::new(scene.translations.clone()))).clone();
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        *state = State::Loading(ticket);
        if self.jobs.is_none() {
            let (send, receive) = mpsc::channel::<Request>();
            let (loaded_send, loaded_receive) = mpsc::channel::<Loaded>();
            self.loaded = Some(loaded_receive);
            let to_render = to_render.clone();
            let generation = self.generation.clone();
            let opened = std::thread::Builder::new().name("unit loader".into()).spawn(move || {
                while let Ok(Request { ticket, index, source, translations }) = receive.recv() {
                    if ticket < generation.load(Ordering::Relaxed) {
                        continue;
                    }
                    let started = std::time::Instant::now();
                    let loaded = super::with_host_translations(translations, || load(&source));
                    if let Ok((_, came)) = &loaded {
                        println!("units  · {}: {:?} in {:.2} ms", source.path.display(), came, started.elapsed().as_secs_f64() * 1000.0);
                    }
                    if loaded_send.send((ticket, index, loaded.map(|(unit, _)| unit))).is_err() || to_render.send(ToRender::UnitsLoaded).is_err() {
                        break;
                    }
                }
            });
            if opened.is_ok() {
                self.jobs = Some(send);
            }
        }
        let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(Request { ticket, index, source, translations: translations.clone() }).is_ok());
        if !sent {
            // No thread to be had: read here, and taken as one that came.
            let (send, receive) = mpsc::channel::<Loaded>();
            let _ = send.send((ticket, index, super::with_host_translations(translations, || load(&sources[index as usize])).map(|(unit, _)| unit)));
            self.loaded = Some(receive);
            self.jobs = None;
            let _ = to_render.send(ToRender::UnitsLoaded);
        }
        Poll::Pending
    }

    fn finish(&mut self, scene: &mut Scene, rt: &mut LazyRuntime, ticket: u64, index: u32, result: Result<Arc<UnitProto>, String>) {
        if !matches!(self.states.get(index as usize), Some(State::Loading(t)) if *t == ticket) {
            return;
        }
        let state = match result {
            Ok(unit) => State::Ready(unit),
            Err(error) => State::Failed(unit_error(scene, rt, index, &error)),
        };
        // (The slots waiting for it are looked at again as it is, `LazyRuntime::look_again`; and this may
        // be in the middle of a look, which goes on to the rest.)
        self.states[index as usize] = state;
    }

    /// The slot with the selected drawing and its name maps. None means the worker
    /// will wake the render when the drawing is available.
    pub fn resolve(
        &mut self,
        scene: &mut Scene,
        rt: &mut LazyRuntime,
        slot_idx: usize,
        choice: Option<usize>,
        to_render: &mpsc::Sender<ToRender>,
        start_plugins: &mut Vec<String>,
    ) -> Option<LazySlot> {
        let slot = &scene.lazy.slots[slot_idx];
        let candidate = choice.and_then(|i| scene.lazy.choices(slot).get(i));
        let mut selected = candidate.map_or_else(|| slot.clone(), |c| slot.for_choice(c));
        if let Some(c) = candidate && slot.choice_set.is_some() {
            selected.instance.as_mut().unwrap().row = c.row.map(|_| slot.row_k);
        }
        let Some(mount) = selected.deferred else { return Some(selected) };
        let unit = if selected.proto == u32::MAX {
            let mut poll = self.request(mount.source, scene, to_render);
            if matches!(poll, Poll::Pending) && !self.patience.is_zero() {
                self.wait_for(mount.source, scene, rt);
                poll = self.request(mount.source, scene, to_render);
            }
            match poll {
                Poll::Pending => return None,
                Poll::Failed(proto) => {
                    selected.proto = proto;
                    return Some(selected);
                }
                Poll::Ready(unit) => unit,
            }
        } else {
            // A resolved site already has its maps and has started this plugin name.
            return Some(selected);
        };
        let mut bindings = scene.lazy.deferred_bindings[mount.bindings as usize].clone();
        rt.relocate_bindings(scene, slot_idx, &mut bindings);
        let p = match super::mount::prepare_deferred(scene, &unit, &selected, bindings) {
            Ok(p) => p,
            Err(error) => {
                let proto = unit_error(scene, rt, mount.source, &error);
                self.states[mount.source as usize] = State::Failed(proto);
                selected.proto = proto;
                return Some(selected);
            }
        };
        rt.free_lists.resize_with(scene.lazy.protos.len(), Vec::new);
        scene.lazy.deferred_touched = true;
        let source = &scene.lazy.deferred_units[mount.source as usize];
        crate::scenes::from_file::unit_loaded(source, &unit);
        let instance = selected.instance.as_mut().unwrap();
        instance.unit = unit.key;
        for (suffix, script) in &source.logic {
            let plugin = format!("{}{suffix}", instance.name);
            if scene.plugins.iter().any(|p| p.name == plugin && &p.logic == script && p.deferred)
                && self.started_plugins.insert(plugin.clone())
            {
                start_plugins.push(plugin);
            }
        }
        selected.proto = p.proto;
        selected.row_facts = p.row_facts;
        selected.row_texts = p.row_texts;
        selected.row_props = p.row_props;
        selected.row_images = p.row_images;
        selected.row_signals = p.row_signals;

        let slot = &mut scene.lazy.slots[slot_idx];
        if let Some(set) = slot.choice_set.take() {
            slot.choices.clone_from(&scene.lazy.choice_sets[set as usize]);
            for c in &mut slot.choices {
                c.row = c.row.map(|_| slot.row_k);
            }
        }
        if let Some(c) = choice.and_then(|k| slot.choices.get_mut(k)) {
            c.proto = p.proto;
            c.unit = unit.key;
            c.row_facts.clone_from(&selected.row_facts);
            c.row_texts.clone_from(&selected.row_texts);
            c.row_props.clone_from(&selected.row_props);
            c.row_images.clone_from(&selected.row_images);
            c.row_signals.clone_from(&selected.row_signals);
        } else {
            *slot = selected.clone();
        }
        Some(selected)
    }

    pub fn refresh(&mut self, index: usize) -> Option<u32> {
        match std::mem::replace(&mut self.states[index], State::Idle) {
            State::Failed(proto) => Some(proto),
            _ => None,
        }
    }

    pub fn swap(&mut self, old: super::UnitKey, new: &Arc<UnitProto>) {
        for state in &mut self.states {
            if let State::Ready(unit) = state && unit.key == old {
                *unit = new.clone();
            }
        }
    }
}

/// What `preload` may add to the time a scene read again takes to be on screen.
const PRELOAD_FOR: Duration = Duration::from_millis(600);

/// The drawings of `scene`'s units among those `shown` (the ones the scene on screen has loaded),
/// loaded here, on the thread that read the scene: by its place in `deferred_units`. Loaded after
/// the scene arrived, as they are asked for, they came one by one over many frames, and what they
/// draw was missing until then. In the order they were first shown —what is in sight before what is
/// opened later—, and no longer than `PRELOAD_FOR`: the scene on screen goes on until this one is
/// sent, and the rest are read as they are asked for. One that does not load is left to be asked
/// for too, which says why.
pub(crate) fn preload(scene: &Scene, shown: &[super::UnitSource]) -> Vec<(u32, Arc<UnitProto>)> {
    let translations = (!scene.translations.is_empty()).then(|| Arc::new(scene.translations.clone()));
    let began = Instant::now();
    let mut out = Vec::new();
    for s in shown {
        if began.elapsed() >= PRELOAD_FOR {
            break;
        }
        let same = |d: &DeferredUnit| s.path == d.path && s.component == d.component && s.shared == d.shared;
        for (k, source) in scene.lazy.deferred_units.iter().enumerate().filter(|(_, d)| same(d)) {
            if let Ok((unit, _)) = super::with_host_translations(translations.clone(), || load(source)) {
                out.push((k as u32, unit));
            }
        }
    }
    out
}

fn load(source: &DeferredUnit) -> Result<(Arc<UnitProto>, super::cache::Came), String> {
    if let Some(error) = &source.error {
        return Err(error.clone());
    }
    let shared = source.shared.as_deref().map(super::read_shared).transpose()?;
    super::cache::UnitCache::global().load_shared(&source.path, Some(&source.component), shared.as_ref())
}

fn unit_error(scene: &mut Scene, rt: &mut LazyRuntime, source: u32, message: &str) -> u32 {
    let unit = &scene.lazy.deferred_units[source as usize];
    eprintln!("units  · {} ({}):\n{message}", unit.path.display(), unit.component);
    let summary = message.lines().next().unwrap_or(message);
    let detail = unit.path.file_name().and_then(|n| n.to_str()).and_then(|n| summary.find(n)).map_or(summary, |at| &summary[at..]);
    let proto = LazyProto {
        instrs: vec![Instr::Text {
            content: Box::new(Content::Literal(detail.to_owned())),
            at: Box::new((4.0.into(), 15.0.into())),
            anchor: (0.0, 0.5),
            width: Some(290.0.into()),
            style: Style::new(12.0, color(0.99, 0.41, 0.33)).lines(1).into(),
            alpha: 1.0.into(),
            measure: None,
        }],
        behaviors: vec![
            Behavior::Bind { prop: SIZE_W_PLACEHOLDER, to: Expr::K(300.0) },
            Behavior::Bind { prop: SIZE_H_PLACEHOLDER, to: Expr::K(30.0) },
        ],
        ..Default::default()
    };
    let index = scene.lazy.push_proto(std::sync::Arc::new(proto));
    scene.lazy.deferred_touched = true;
    rt.free_lists.resize_with(scene.lazy.protos.len(), Vec::new);
    index
}

