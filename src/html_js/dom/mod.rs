//! PROVISIONAL: a small DOM layer, enough for `view` to be built and tried against (a counter, timers, `pleamar.emit`
//! / `on` / `state` / `theme`, an undo log for a cut task). The other builder's `dom` replaces this whole module, with
//! the same functions: see the interface in `html-js-proto/F1-view.md`.

use super::{DocHandle, FaultKind, HostHooks, JsFault, LogLevel, fault};
use blitz_dom::{Document, EventDriver, EventHandler, LocalName, NodeId, QualName, local_name, ns};
use blitz_traits::events::{DomEvent, DomEventData, EventState, UiEvent};
use rquickjs::{Ctx, Function, Object, Result as QResult};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

const LAYER: &str = include_str!("stub.js");

/// What the layer keeps between calls.
pub struct Bindings {
    doc: DocHandle,
    host: HostHooks,
    /// The event types some script listens to: Blitz's other events are not worth entering JavaScript for.
    listened: Rc<RefCell<HashSet<String>>>,
    /// What a task changed, to put back if it is cut.
    undo: Rc<RefCell<Vec<Undo>>>,
}

enum Undo {
    Text(NodeId, String),
    Attr(NodeId, String, Option<String>),
}

fn nid(x: f64) -> NodeId {
    NodeId::from_u64(x as u64)
}

fn attr_name(n: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(n))
}

pub fn install(ctx: &Ctx<'_>, doc: DocHandle, host: HostHooks) -> QResult<Bindings> {
    let listened = Rc::new(RefCell::new(HashSet::new()));
    let undo: Rc<RefCell<Vec<Undo>>> = Rc::new(RefCell::new(Vec::new()));
    let n = Object::new(ctx.clone())?;
    macro_rules! f {
        ($name:expr, $func:expr) => {
            n.set($name, Function::new(ctx.clone(), $func)?.with_name($name)?)?;
        };
    }
    let h = host.clone();
    f!("log", move |level: i32, text: String| (h.log)(match level { 2 => LogLevel::Error, 1 => LogLevel::Warn, _ => LogLevel::Log }, &text));
    let h = host.clone();
    f!("now", move || -> f64 { (h.now)() });
    let h = host.clone();
    f!("wake", move || (h.wake)());
    let h = host.clone();
    f!("emit", move |name: String, json: String| {
        if json.len() <= super::MOST_MESSAGE {
            (h.emit)(&name, serde_json::from_str(&json).unwrap_or(serde_json::Value::Null));
        } else {
            (h.log)(LogLevel::Error, &format!("pleamar.emit(\"{name}\"): the message is over {} bytes", super::MOST_MESSAGE));
        }
    });
    let h = host.clone();
    f!("stateGet", move || -> String { (h.state_get)().to_string() });
    let h = host.clone();
    f!("stateSet", move |json: String| (h.state_set)(serde_json::from_str(&json).unwrap_or(serde_json::Value::Null)));
    let h = host.clone();
    f!("theme", move || -> String { (h.theme)().to_string() });
    let l = listened.clone();
    f!("listen", move |t: String| {
        l.borrow_mut().insert(t);
    });
    let d = doc.clone();
    f!("byId", move |s: String| -> f64 { d.with(|d| d.get_element_by_id(&s).map_or(-1.0, |i| i.as_u64() as f64)) });
    let d = doc.clone();
    f!("body", move || -> f64 {
        d.with(|d| d.root_element().children.iter().copied().find(|c| d.get_node(*c).and_then(|n| n.element_data()).is_some_and(|e| e.name.local == local_name!("body"))).map_or(-1.0, |i| i.as_u64() as f64))
    });
    let d = doc.clone();
    f!("text", move |id: f64| -> String { d.with(|d| d.get_node(nid(id)).map(|n| n.text_content()).unwrap_or_default()) });
    let (d, u) = (doc.clone(), undo.clone());
    f!("setText", move |id: f64, s: String| {
        d.with(|d| {
            let i = nid(id);
            let Some(node) = d.get_node(i) else { return };
            u.borrow_mut().push(Undo::Text(i, node.text_content()));
            let mut m = d.mutate();
            if m.doc.get_node(i).is_some_and(|n| n.is_text_node()) {
                m.set_node_text(i, &s);
            } else {
                m.remove_and_drop_all_children(i);
                if !s.is_empty() {
                    let t = m.create_text_node(&s);
                    m.append_children(i, &[t]);
                }
            }
        })
    });
    let d = doc.clone();
    f!("getAttr", move |id: f64, name: String| -> Option<String> { d.with(|d| d.get_node(nid(id)).and_then(|n| n.element_data()).and_then(|e| e.attr(attr_name(&name).local).map(str::to_owned))) });
    let (d, u) = (doc.clone(), undo.clone());
    f!("setAttr", move |id: f64, name: String, v: String| {
        d.with(|d| {
            let i = nid(id);
            let Some(e) = d.get_node(i).and_then(|n| n.element_data()) else { return };
            u.borrow_mut().push(Undo::Attr(i, name.clone(), e.attr(attr_name(&name).local).map(str::to_owned)));
            d.mutate().set_attribute(i, attr_name(&name), &v);
        })
    });
    ctx.globals().set("__n", n)?;
    ctx.eval::<(), _>(LAYER)?;
    Ok(Bindings { doc, host, listened, undo })
}

/// Runs the document's `<script>`s, in order, as they are on the page; the first that fails is the fault.
pub fn run_scripts(ctx: &Ctx<'_>, b: &Bindings) -> Result<(), JsFault> {
    let mut scripts: Vec<(String, Option<String>, String)> = Vec::new();
    b.doc.with(|d| {
        d.visit(|_, node| {
            let Some(e) = node.element_data() else { return };
            if e.name.local != local_name!("script") {
                return;
            }
            if let Some(ty) = e.attr(local_name!("type")) {
                if !(ty.is_empty() || ty.contains("javascript")) {
                    return;
                }
            }
            match e.attr(local_name!("src")) {
                Some(src) => scripts.push((src.to_owned(), Some(src.to_owned()), String::new())),
                None => scripts.push((format!("inline#{}", scripts.len()), None, node.text_content())),
            }
        })
    });
    let mut first: Option<JsFault> = None;
    for (name, src, code) in scripts {
        let code = match src {
            Some(path) => match (b.host.read_text)(&path) {
                Ok(c) => c,
                Err(e) => {
                    first.get_or_insert(JsFault::new(FaultKind::Error, format!("{path}: {e}")));
                    continue;
                }
            },
            None => code,
        };
        let mut o = rquickjs::context::EvalOptions::default();
        o.strict = false;
        o.filename = Some(name.clone());
        if let Err(e) = ctx.eval_with_options::<(), _>(code, o) {
            let f = fault(ctx, e, &name);
            // A cut is the engine's, not the script's: it ends the load.
            if f.kind != FaultKind::Error {
                return Err(f);
            }
            (b.host.log)(LogLevel::Error, &f.describe());
            first.get_or_insert(f);
        }
    }
    match first {
        Some(f) => Err(f),
        None => Ok(()),
    }
}

struct Handler<'a, 'js> {
    ctx: &'a Ctx<'js>,
    listened: Rc<RefCell<HashSet<String>>>,
    host: &'a HostHooks,
}

impl EventHandler for Handler<'_, '_> {
    fn handle_event(&mut self, chain: &[blitz_dom::NodeId], event: &mut DomEvent, _doc: &mut dyn Document, state: &mut EventState) {
        let name = event.name();
        if !self.listened.borrow().contains(name) {
            return;
        }
        let ids: Vec<f64> = chain.iter().map(|c| c.as_u64() as f64).collect();
        let go = || -> QResult<i32> {
            let p = Object::new(self.ctx.clone())?;
            if let DomEventData::Click(e) | DomEventData::PointerDown(e) | DomEventData::PointerUp(e) | DomEventData::MouseDown(e) | DomEventData::MouseUp(e) = &event.data {
                p.set("clientX", e.coords.client_x as f64)?;
                p.set("clientY", e.coords.client_y as f64)?;
                p.set("button", e.button as i32)?;
            }
            let f: Function = self.ctx.globals().get("__dispatch")?;
            f.call((name, ids.clone(), p))
        };
        match go() {
            Ok(flags) => {
                if flags & 1 != 0 {
                    state.prevent_default();
                }
                if flags & 2 != 0 {
                    state.stop_propagation();
                }
            }
            Err(e) => {
                let f = fault(self.ctx, e, "event");
                (self.host.log)(LogLevel::Error, &format!("{name}: {}", f.describe()));
            }
        }
    }
}

/// An event of the user, into the document: Blitz works out where it went and what it does, and a script that
/// listens to its type hears it.
pub fn dispatch(ctx: &Ctx<'_>, b: &Bindings, ev: UiEvent) -> Result<(), JsFault> {
    let mut doc = b.doc.document();
    let handler = Handler { ctx, listened: b.listened.clone(), host: &b.host };
    EventDriver::new(&mut doc, handler).handle_ui_event(ev);
    // A cut is not told through the handler (it only logs): ask the engine whether the interrupt is what is left.
    Ok(())
}

/// Timers and animation frames due at `now_ms` (the view's clock) run; says when to look again, if ever.
pub fn run_due(ctx: &Ctx<'_>, _b: &Bindings, now_ms: f64) -> Result<Option<f64>, JsFault> {
    let f: Function = ctx.globals().get("__run_due")?;
    match f.call::<_, f64>((now_ms,)) {
        Ok(next) if next >= 0.0 => Ok(Some(next)),
        Ok(_) => Ok(None),
        Err(e) => Err(fault(ctx, e, "timer")),
    }
}

/// A task begins: what it changes is written down, to be put back if it is cut.
pub fn begin_task(b: &Bindings) {
    b.undo.borrow_mut().clear();
}

/// The task ended well: what it did stays.
pub fn commit_task(b: &Bindings) {
    b.undo.borrow_mut().clear();
}

/// The task was cut: what it changed is put back, last first.
pub fn abort_task(b: &Bindings) {
    let log: Vec<Undo> = std::mem::take(&mut *b.undo.borrow_mut());
    b.doc.with(|d| {
        for u in log.into_iter().rev() {
            match u {
                Undo::Text(i, text) => {
                    let mut m = d.mutate();
                    m.remove_and_drop_all_children(i);
                    if !text.is_empty() {
                        let t = m.create_text_node(&text);
                        m.append_children(i, &[t]);
                    }
                }
                Undo::Attr(i, name, old) => match old {
                    Some(v) => d.mutate().set_attribute(i, attr_name(&name), &v),
                    None => d.mutate().clear_attribute(i, attr_name(&name)),
                },
            }
        }
    });
}

/// A message of the scene (`html.post`) for `pleamar.on(name, …)`.
pub fn deliver(ctx: &Ctx<'_>, _b: &Bindings, name: &str, msg: serde_json::Value) {
    if let Ok(f) = ctx.globals().get::<_, Function>("__deliver") {
        let _ = f.call::<_, ()>((name, msg.to_string()));
    }
}
