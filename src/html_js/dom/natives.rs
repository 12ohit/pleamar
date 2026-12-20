//! The primitives `__n.*` the JS layer calls: each one is a call to Blitz's `DocumentMutator` or one of its
//! queries. Nodes cross as `f64` (the 64 bits of a versioned `NodeId` fit in a double up to 2^53, and an id
//! of a node that was dropped no longer resolves: a stale wrapper does nothing, it never touches another node).
//! `-1` is «no node».

use super::journal::{Undo, place_of};
use super::{JsFault, LogLevel, Shared};
use blitz_dom::node::NodeData;
use blitz_dom::{BaseDocument, LocalName, Namespace, NodeId, QualName, local_name, ns};
use blitz_traits::events::{DomEvent, DomEventData, EventDispatchSource};
use blitz_traits::time::Timestamp;
use rquickjs::{CatchResultExt, Ctx, Exception, Function, Object};
use std::rc::Rc;
use std::time::Duration;

fn nid(x: f64) -> NodeId {
    NodeId::from_u64(x as u64)
}
fn fid(n: NodeId) -> f64 {
    n.as_u64() as f64
}
fn opt(n: Option<NodeId>) -> f64 {
    n.map(fid).unwrap_or(-1.0)
}
/// The id as a live node of the document, or `None` (negative, dropped).
fn live(d: &BaseDocument, id: f64) -> Option<NodeId> {
    if id < 0.0 {
        return None;
    }
    let n = nid(id);
    d.get_node(n).map(|_| n)
}
fn in_doc(d: &BaseDocument, n: NodeId) -> bool {
    d.get_node(n).is_some_and(|n| n.flags.is_in_document())
}

pub(super) fn qual(ns_uri: &str, tag: &str) -> QualName {
    let ns = match ns_uri {
        "" | "html" | "http://www.w3.org/1999/xhtml" => ns!(html),
        "svg" | "http://www.w3.org/2000/svg" => ns!(svg),
        "mathml" | "http://www.w3.org/1998/Math/MathML" => ns!(mathml),
        other => Namespace::from(other),
    };
    QualName::new(None, ns, LocalName::from(tag))
}

/// An attribute name: in an HTML element it is lower case, in SVG it keeps its case (`viewBox`).
fn attr_qual(d: &BaseDocument, id: NodeId, name: &str) -> QualName {
    let html = d.get_node(id).and_then(|n| n.element_data()).is_some_and(|e| e.name.ns == ns!(html));
    let name = if html { name.to_ascii_lowercase() } else { name.to_string() };
    QualName::new(None, ns!(), LocalName::from(name.as_str()))
}

/// The declarations of a `style` attribute text, `(name, value)` in order (`;` inside parentheses or quotes
/// does not split: `url(data:…;base64,…)`).
fn split_decls(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    let mut push = |piece: &str| {
        if let Some((n, v)) = piece.split_once(':') {
            let (n, v) = (n.trim(), v.trim());
            if !n.is_empty() && !v.is_empty() {
                out.push((n.to_string(), v.to_string()));
            }
        }
    };
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ';') if depth <= 0 => {
                push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    push(&text[start..]);
    out
}

fn join_decls(d: &[(String, String)]) -> String {
    d.iter().map(|(n, v)| format!("{n}: {v};")).collect::<Vec<_>>().join(" ")
}

fn get_attr(d: &BaseDocument, id: NodeId, name: &str) -> Option<String> {
    let q = attr_qual(d, id, name);
    let e = d.get_node(id)?.element_data()?;
    e.attrs().iter().find(|a| a.name.local == q.local).map(|a| a.value.to_string())
}

/// The ids of `root` and everything under it.
fn subtree(d: &BaseDocument, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        out.push(n);
        if let Some(node) = d.get_node(n) {
            for c in node.children.iter().rev() {
                stack.push(*c);
            }
        }
    }
    out
}

fn is_inclusive_ancestor(d: &BaseDocument, anc: NodeId, mut n: NodeId) -> bool {
    loop {
        if n == anc {
            return true;
        }
        match d.get_node(n).and_then(|x| x.parent) {
            Some(p) => n = p,
            None => return false,
        }
    }
}

fn top_of(d: &BaseDocument, mut n: NodeId) -> NodeId {
    while let Some(p) = d.get_node(n).and_then(|x| x.parent) {
        n = p;
    }
    n
}

impl Shared {
    fn touch(&self) {
        self.dirty.set(true);
    }

    /// A read of the layout: brings it up to date first (what `getBoundingClientRect` does in a browser).
    fn relayout(&self, d: &mut BaseDocument) {
        if self.dirty.get() {
            self.layout_reads.set(self.layout_reads.get() + 1);
        }
        d.resolve_at_frame_time();
    }

    fn journal_place(&self, d: &BaseDocument, node: NodeId) {
        let mut j = self.journal.borrow_mut();
        if j.is_open() {
            j.push(place_of(d, node));
        }
    }

    fn journal_attr(&self, d: &BaseDocument, node: NodeId, name: &str) {
        let mut j = self.journal.borrow_mut();
        if j.is_open() {
            let q = attr_qual(d, node, name);
            let old = get_attr(d, node, name);
            j.push(Undo::Attr { node, name: q, old });
        }
    }

    /// Does any wrapper the page holds point into this subtree?
    fn wrapped_in(&self, d: &BaseDocument, root: NodeId) -> bool {
        let w = self.wrapped.borrow();
        !w.is_empty() && subtree(d, root).iter().any(|n| w.contains(n))
    }

    /// A node that was detached and nobody holds goes away; one the page still references stays (its wrapper's
    /// finalizer drops it later). Inside a task nothing is dropped: the journal may need it back.
    fn drop_if_unused(&self, d: &mut BaseDocument, node: NodeId) {
        if self.journal.borrow().is_open() {
            self.journal.borrow_mut().pending_drop.push(node);
            return;
        }
        if d.get_node(node).is_some_and(|n| n.parent.is_none()) && !self.wrapped_in(d, node) {
            d.mutate().remove_and_drop_node(node);
        }
    }

    /// At the end of a task that went through: drop what it detached and nobody holds.
    pub(crate) fn settle_detached(&self) {
        let pending = std::mem::take(&mut self.journal.borrow_mut().pending_drop);
        if pending.is_empty() {
            return;
        }
        let mut d = self.doc.borrow_mut();
        for n in pending {
            if d.get_node(n).is_some_and(|x| x.parent.is_none()) && !self.wrapped_in(&d, n) {
                d.mutate().remove_and_drop_node(n);
            }
        }
    }

    /// Detach every child of `id` (journaled), dropping the ones nobody holds. Returns what the JS must
    /// demote: `[0, ids…]` of the wrapped nodes that were in the document, or empty.
    fn clear_children(&self, d: &mut BaseDocument, id: NodeId) -> Vec<f64> {
        let kids: Vec<NodeId> = d.get_node(id).map(|n| n.children.iter().copied().collect()).unwrap_or_default();
        let was = in_doc(d, id);
        let mut out = vec![0.0];
        for k in kids {
            if was {
                let w = self.wrapped.borrow();
                out.extend(subtree(d, k).into_iter().filter(|n| w.contains(n)).map(fid));
            }
            self.journal_place(d, k);
            d.mutate().remove_node(k);
            self.drop_if_unused(d, k);
        }
        if out.len() > 1 { out } else { Vec::new() }
    }
}

/// The nodes of a moved subtree the page holds a wrapper of, headed by 1 (they got connected) or 0 (they
/// did not): the JS moves their wrappers between its strong and weak tables. Empty: nothing changed.
fn connectivity(sh: &Shared, d: &BaseDocument, node: NodeId, was: bool) -> Vec<f64> {
    let now = in_doc(d, node);
    if now == was {
        return Vec::new();
    }
    let w = sh.wrapped.borrow();
    let mut v = vec![if now { 1.0 } else { 0.0 }];
    v.extend(subtree(d, node).into_iter().filter(|n| w.contains(n)).map(fid));
    v
}

fn throw_syntax<'js, T>(ctx: &Ctx<'js>, msg: String) -> rquickjs::Result<T> {
    Err(Exception::throw_syntax(ctx, &msg))
}

pub(crate) fn install<'js>(ctx: &Ctx<'js>, sh: &Rc<Shared>) -> rquickjs::Result<()> {
    let n = Object::new(ctx.clone())?;
    macro_rules! f {
        ($name:expr, $func:expr) => {
            n.set($name, Function::new(ctx.clone(), $func)?.with_name($name)?)?;
        };
    }
    macro_rules! s {
        () => {{
            let s = sh.clone();
            s
        }};
    }

    // ---- the host ----
    let s = s!();
    f!("log", move |lvl: String, msg: String| {
        let l = match lvl.as_str() {
            "error" => LogLevel::Error,
            "warn" => LogLevel::Warn,
            "info" => LogLevel::Info,
            "debug" => LogLevel::Debug,
            _ => LogLevel::Log,
        };
        s.log(l, &msg);
    });
    let s = s!();
    f!("reportError", move |msg: String, stack: Option<String>, line: Option<u32>| {
        let file = stack.as_deref().and_then(super::first_frame).map(|a| a.0).filter(|n| !n.is_empty() && n != "<eval>");
        s.errors.borrow_mut().push(JsFault { kind: super::FaultKind::Exception, message: msg.clone(), stack: stack.clone(), line, file });
        let text = match &stack {
            Some(st) if !st.is_empty() => format!("Uncaught {msg}\n{st}"),
            _ => format!("Uncaught {msg}"),
        };
        s.log(LogLevel::Error, &text);
    });
    let s = s!();
    f!("now", move || -> f64 { s.now.get() });
    let s = s!();
    f!("wall", move || -> f64 { s.epoch_ms.get() + s.now.get() });
    let s = s!();
    f!("locale", move || -> String { s.locale.borrow().clone() });
    let s = s!();
    f!("emit", move |name: String, json: String| {
        let v = serde_json::from_str(&json).unwrap_or(serde_json::Value::Null);
        (s.host.emit)(&name, v);
    });
    let s = s!();
    f!("stateGet", move || -> String { (s.host.state_get)().to_string() });
    let s = s!();
    f!("stateSet", move |json: String| {
        let v = serde_json::from_str(&json).unwrap_or(serde_json::Value::Null);
        (s.host.state_set)(v);
    });
    let s = s!();
    f!("theme", move || -> String { (s.host.theme)().to_string() });
    let s = s!();
    f!("viewport", move || -> Vec<f64> {
        let d = s.doc.borrow();
        let v = d.viewport();
        let scale = v.hidpi_scale as f64 * v.zoom as f64;
        let (w, h) = v.window_size;
        vec![w as f64 / scale, h as f64 / scale, v.hidpi_scale as f64, if v.color_scheme == blitz_traits::shell::ColorScheme::Dark { 1.0 } else { 0.0 }]
    });
    let s = s!();
    f!("docUrl", move || -> String { s.doc.borrow().url().to_string() });
    let s = s!();
    f!("observing", move |on: bool| {
        s.observing.set(on);
    });
    let s = s!();
    f!("listenAdd", move |t: String| {
        s.listened.borrow_mut().insert(t);
    });

    // ---- timers ----
    let s = s!();
    f!("timer", move |id: i32, ms: f64, repeat: bool| {
        s.timers.borrow_mut().add(id, s.now.get(), ms, repeat);
        s.wake();
    });
    let s = s!();
    f!("clearTimer", move |id: i32| {
        s.timers.borrow_mut().clear(id);
    });
    let s = s!();
    f!("rafRequest", move || {
        s.timers.borrow_mut().request_raf(s.now.get(), s.frame_ms.get());
        s.wake();
    });

    // ---- roots, queries ----
    let s = s!();
    f!("roots", move || -> Vec<f64> {
        let d = s.doc.borrow();
        let html = d.root_element().id;
        let (mut head, mut body) = (-1.0, -1.0);
        for &c in d.root_element().children.iter() {
            if let Some(e) = d.get_node(c).and_then(|n| n.element_data()) {
                if e.name.local == local_name!("head") {
                    head = fid(c);
                } else if e.name.local == local_name!("body") {
                    body = fid(c);
                }
            }
        }
        vec![fid(html), head, body, fid(d.root_node().id)]
    });
    let s = s!();
    f!("byId", move |id: String| -> f64 { opt(s.doc.borrow().get_element_by_id(&id)) });
    let s = s!();
    f!("qs", move |ctx: Ctx<'js>, root: f64, sel: String| -> rquickjs::Result<f64> {
        let d = s.doc.borrow();
        let r = match live(&d, root) {
            Some(r) => d.query_selector_in(r, &sel),
            None => d.query_selector(&sel),
        };
        match r {
            Ok(x) => Ok(opt(x)),
            Err(_) => throw_syntax(&ctx, format!("'{sel}' is not a valid selector")),
        }
    });
    let s = s!();
    f!("qsAll", move |ctx: Ctx<'js>, root: f64, sel: String| -> rquickjs::Result<Vec<f64>> {
        let d = s.doc.borrow();
        let r = match live(&d, root) {
            Some(r) => d.query_selector_all_in(r, &sel),
            None => d.query_selector_all(&sel),
        };
        match r {
            Ok(v) => Ok(v.into_iter().map(fid).collect()),
            Err(_) => throw_syntax(&ctx, format!("'{sel}' is not a valid selector")),
        }
    });
    let s = s!();
    f!("matches", move |ctx: Ctx<'js>, id: f64, sel: String| -> rquickjs::Result<bool> {
        let d = s.doc.borrow();
        let Some(i) = live(&d, id) else { return Ok(false) };
        match d.matches_selector(i, &sel) {
            Ok(b) => Ok(b),
            Err(_) => throw_syntax(&ctx, format!("'{sel}' is not a valid selector")),
        }
    });
    let s = s!();
    f!("closest", move |ctx: Ctx<'js>, id: f64, sel: String| -> rquickjs::Result<f64> {
        let d = s.doc.borrow();
        let Some(i) = live(&d, id) else { return Ok(-1.0) };
        match d.closest(i, &sel) {
            Ok(x) => Ok(opt(x)),
            Err(_) => throw_syntax(&ctx, format!("'{sel}' is not a valid selector")),
        }
    });
    let s = s!();
    f!("elementFromPoint", move |x: f64, y: f64| -> f64 {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        opt(d.element_from_point(x as f32, y as f32))
    });
    let s = s!();
    f!("elementsFromPoint", move |x: f64, y: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        d.elements_from_point(x as f32, y as f32).into_iter().map(fid).collect()
    });

    // ---- node info and creation ----
    let s = s!();
    // [nodeType, namespace, localName] and the page now holds a wrapper of it
    f!("info", move |id: f64| -> Vec<String> {
        let d = s.doc.borrow();
        let Some(i) = live(&d, id) else { return vec!["0".into()] };
        s.wrapped.borrow_mut().insert(i);
        match &d.get_node(i).unwrap().data {
            NodeData::Element(e) | NodeData::AnonymousBlock(e) => {
                let ns = if e.name.ns == ns!(html) {
                    "html".to_string()
                } else if e.name.ns == ns!(svg) {
                    "svg".to_string()
                } else if e.name.ns == ns!(mathml) {
                    "mathml".to_string()
                } else {
                    e.name.ns.to_string()
                };
                vec!["1".into(), ns, e.name.local.to_string()]
            }
            NodeData::Text(_) => vec!["3".into(), String::new(), "#text".into()],
            NodeData::Comment { .. } => vec!["8".into(), String::new(), "#comment".into()],
            NodeData::Document(_) => vec!["9".into(), String::new(), "#document".into()],
        }
    });
    let s = s!();
    f!("createEl", move |ns_uri: String, tag: String| -> f64 {
        let mut d = s.doc.borrow_mut();
        let q = qual(&ns_uri, &tag);
        s.touch();
        fid(d.mutate().create_element(q, Vec::new()))
    });
    let s = s!();
    f!("createText", move |t: String| -> f64 { fid(s.doc.borrow_mut().mutate().create_text_node(&t)) });
    let s = s!();
    f!("createComment", move |t: String| -> f64 { fid(s.doc.borrow_mut().mutate().create_comment_node(&t)) });

    // ---- tree ----
    // Return: empty when the node stayed where it was in terms of «in the document»; else [1|0, ids…] of its subtree.
    let s = s!();
    f!("append", move |ctx: Ctx<'js>, p: f64, c: f64| -> rquickjs::Result<Vec<f64>> {
        let mut d = s.doc.borrow_mut();
        let (Some(p), Some(c)) = (live(&d, p), live(&d, c)) else { return Ok(Vec::new()) };
        if is_inclusive_ancestor(&d, c, p) {
            return Err(Exception::throw_message(&ctx, "HierarchyRequestError: the new child contains the parent"));
        }
        let was = in_doc(&d, c);
        s.journal_place(&d, c);
        d.mutate().append_children(p, &[c]);
        s.touch();
        Ok(connectivity(&s, &d, c, was))
    });
    let s = s!();
    f!("insertBefore", move |ctx: Ctx<'js>, c: f64, r: f64| -> rquickjs::Result<Vec<f64>> {
        let mut d = s.doc.borrow_mut();
        let (Some(c), Some(r)) = (live(&d, c), live(&d, r)) else { return Ok(Vec::new()) };
        let Some(p) = d.get_node(r).and_then(|n| n.parent) else { return Ok(Vec::new()) };
        if c == r {
            return Ok(Vec::new());
        }
        if is_inclusive_ancestor(&d, c, p) {
            return Err(Exception::throw_message(&ctx, "HierarchyRequestError: the new child contains the parent"));
        }
        let was = in_doc(&d, c);
        s.journal_place(&d, c);
        d.mutate().insert_nodes_before(r, &[c]);
        s.touch();
        Ok(connectivity(&s, &d, c, was))
    });
    let s = s!();
    f!("remove", move |c: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        let Some(c) = live(&d, c) else { return Vec::new() };
        if d.get_node(c).is_some_and(|n| n.parent.is_none()) {
            return Vec::new();
        }
        let was = in_doc(&d, c);
        s.journal_place(&d, c);
        d.mutate().remove_node(c);
        s.touch();
        connectivity(&s, &d, c, was)
    });
    let s = s!();
    f!("clone", move |c: f64, deep: bool| -> f64 {
        let mut d = s.doc.borrow_mut();
        let Some(c) = live(&d, c) else { return -1.0 };
        let id = if deep {
            d.mutate().deep_clone_node(c)
        } else {
            let (name, attrs, text) = match d.get_node(c) {
                Some(n) => match &n.data {
                    NodeData::Element(e) | NodeData::AnonymousBlock(e) => (Some(e.name.clone()), e.attrs().to_vec(), None),
                    NodeData::Text(t) => (None, Vec::new(), Some(t.content.clone())),
                    _ => (None, Vec::new(), Some(String::new())),
                },
                None => return -1.0,
            };
            let mut m = d.mutate();
            match name {
                Some(q) => m.create_element(q, attrs),
                None => m.create_text_node(&text.unwrap_or_default()),
            }
        };
        fid(id)
    });
    let s = s!();
    f!("parent", move |id: f64| -> f64 {
        let d = s.doc.borrow();
        opt(live(&d, id).and_then(|i| d.get_node(i)).and_then(|n| n.parent))
    });
    let s = s!();
    f!("children", move |id: f64| -> Vec<f64> {
        let d = s.doc.borrow();
        live(&d, id).and_then(|i| d.get_node(i)).map(|n| n.children.iter().map(|c| fid(*c)).collect()).unwrap_or_default()
    });
    let s = s!();
    f!("elChildren", move |id: f64| -> Vec<f64> {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return Vec::new() };
        n.children.iter().filter(|c| d.get_node(**c).is_some_and(|c| c.is_element())).map(|c| fid(*c)).collect()
    });
    let s = s!();
    f!("elChildAt", move |id: f64, at: i32| -> f64 {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return -1.0 };
        opt(n.children.iter().filter(|c| d.get_node(**c).is_some_and(|c| c.is_element())).nth(at.max(0) as usize).copied())
    });
    let s = s!();
    f!("firstChild", move |id: f64| -> f64 {
        let d = s.doc.borrow();
        opt(live(&d, id).and_then(|i| d.get_node(i)).and_then(|n| n.children.first().copied()))
    });
    let s = s!();
    f!("lastChild", move |id: f64| -> f64 {
        let d = s.doc.borrow();
        opt(live(&d, id).and_then(|i| d.get_node(i)).and_then(|n| n.children.last().copied()))
    });
    let s = s!();
    f!("childCount", move |id: f64, only_elements: bool| -> i32 {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return 0 };
        if only_elements { n.children.iter().filter(|c| d.get_node(**c).is_some_and(|c| c.is_element())).count() as i32 } else { n.children.len() as i32 }
    });
    // next (dir = 1) or previous (dir = -1) sibling
    let s = s!();
    f!("sibling", move |id: f64, dir: i32| -> f64 {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return -1.0 };
        let Some(p) = n.parent.and_then(|p| d.get_node(p)) else { return -1.0 };
        let Some(pos) = p.children.iter().position(|c| *c == n.id) else { return -1.0 };
        let at = pos as i32 + dir;
        if at < 0 { -1.0 } else { opt(p.children.get(at as usize).copied()) }
    });
    let s = s!();
    f!("connected", move |id: f64| -> bool {
        let d = s.doc.borrow();
        live(&d, id).is_some_and(|i| in_doc(&d, i))
    });
    let s = s!();
    f!("compare", move |a: f64, b: f64| -> i32 {
        // document position of b relative to a (bit flags as DOM: 1 disconnected, 2 preceding, 4 following, 8 contains, 16 contained by)
        let d = s.doc.borrow();
        let (Some(a), Some(b)) = (live(&d, a), live(&d, b)) else { return 1 };
        if a == b {
            return 0;
        }
        if top_of(&d, a) != top_of(&d, b) {
            return 1 | 32 | 4;
        }
        if is_inclusive_ancestor(&d, a, b) {
            return 16 | 4;
        }
        if is_inclusive_ancestor(&d, b, a) {
            return 8 | 2;
        }
        let order = subtree(&d, top_of(&d, a));
        let (ia, ib) = (order.iter().position(|x| *x == a), order.iter().position(|x| *x == b));
        if ia < ib { 4 } else { 2 }
    });

    // ---- text and markup ----
    let s = s!();
    f!("text", move |id: f64| -> String {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return String::new() };
        match &n.data {
            NodeData::Comment { contents } => contents.clone(),
            _ => n.text_content(),
        }
    });
    let s = s!();
    f!("setText", move |id: f64, t: String| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return Vec::new() };
        s.touch();
        let mut demote = Vec::new();
        match d.get_node(i).map(|n| &n.data) {
            Some(NodeData::Text(td)) => {
                let old = td.content.clone();
                let mut j = s.journal.borrow_mut();
                j.push(Undo::Text { node: i, old });
                drop(j);
                d.mutate().set_node_text(i, &t);
            }
            Some(NodeData::Comment { .. }) => {}
            _ => {
                demote = s.clear_children(&mut d, i);
                if !t.is_empty() {
                    let mut m = d.mutate();
                    let tn = m.create_text_node(&t);
                    m.append_children(i, &[tn]);
                }
            }
        }
        demote
    });
    let s = s!();
    f!("setHtml", move |id: f64, html: String| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return Vec::new() };
        s.touch();
        let name = d.get_node(i).and_then(|n| n.element_data()).map(|e| e.name.clone());
        let Some(name) = name else { return Vec::new() };
        let demote = s.clear_children(&mut d, i);
        // Parse into a detached element of the same kind (so a `tr` parses cells), then move what came out.
        let tmp = {
            let mut m = d.mutate();
            let tmp = m.create_element(name, Vec::new());
            m.set_inner_html(tmp, &html);
            tmp
        };
        let kids: Vec<NodeId> = d.get_node(tmp).map(|n| n.children.iter().copied().collect()).unwrap_or_default();
        if !kids.is_empty() {
            d.mutate().append_children(i, &kids);
        }
        d.mutate().remove_and_drop_node(tmp);
        demote
    });
    let s = s!();
    f!("templateContents", move |id: f64| -> f64 {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return -1.0 };
        let c = d.mutate().template_contents(i);
        s.wrapped.borrow_mut().insert(c);
        fid(c)
    });
    let s = s!();
    f!("innerHtml", move |id: f64| -> String {
        let d = s.doc.borrow();
        let Some(n) = live(&d, id).and_then(|i| d.get_node(i)) else { return String::new() };
        n.children
            .iter()
            .filter_map(|c| d.get_node(*c))
            .map(|c| match &c.data {
                NodeData::Text(t) => escape_text(&t.content),
                NodeData::Comment { contents } => format!("<!--{contents}-->"),
                _ => c.outer_html(),
            })
            .collect()
    });
    let s = s!();
    f!("outerHtml", move |id: f64| -> String {
        let d = s.doc.borrow();
        live(&d, id).and_then(|i| d.get_node(i)).map(|n| n.outer_html()).unwrap_or_default()
    });

    // ---- attributes and style ----
    let s = s!();
    f!("getAttr", move |id: f64, name: String| -> Option<String> {
        let d = s.doc.borrow();
        get_attr(&d, live(&d, id)?, &name)
    });
    let s = s!();
    f!("setAttr", move |id: f64, name: String, v: String| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        s.journal_attr(&d, i, &name);
        let q = attr_qual(&d, i, &name);
        d.mutate().set_attribute(i, q, &v);
        s.touch();
    });
    let s = s!();
    f!("rmAttr", move |id: f64, name: String| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        s.journal_attr(&d, i, &name);
        let q = attr_qual(&d, i, &name);
        d.mutate().clear_attribute(i, q);
        s.touch();
    });
    let s = s!();
    f!("attrNames", move |id: f64| -> Vec<String> {
        let d = s.doc.borrow();
        live(&d, id)
            .and_then(|i| d.get_node(i))
            .and_then(|n| n.element_data())
            .map(|e| e.attrs().iter().map(|a| a.name.local.to_string()).collect())
            .unwrap_or_default()
    });
    let s = s!();
    f!("setStyle", move |id: f64, name: String, v: String| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        let old = get_attr(&d, i, "style").unwrap_or_default();
        let mut decls = split_decls(&old);
        decls.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
        decls.push((name.clone(), v));
        let text = join_decls(&decls);
        // A value the engine does not parse is dropped, like a browser does (the old text stays).
        if d.style_attr_get_property(&text, &name).is_empty() {
            return;
        }
        s.journal_attr(&d, i, "style");
        let q = attr_qual(&d, i, "style");
        d.mutate().set_attribute(i, q, &text);
        s.touch();
    });
    let s = s!();
    f!("rmStyle", move |id: f64, name: String| -> String {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return String::new() };
        let Some(old) = get_attr(&d, i, "style") else { return String::new() };
        let prev = d.style_attr_get_property(&old, &name);
        let mut decls = split_decls(&old);
        let n = decls.len();
        decls.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
        if decls.len() != n {
            s.journal_attr(&d, i, "style");
            let q = attr_qual(&d, i, "style");
            d.mutate().set_attribute(i, q, &join_decls(&decls));
            s.touch();
        }
        prev
    });
    let s = s!();
    f!("getStyle", move |id: f64, name: String| -> String {
        let d = s.doc.borrow();
        let Some(i) = live(&d, id) else { return String::new() };
        get_attr(&d, i, "style").map(|st| d.style_attr_get_property(&st, &name)).unwrap_or_default()
    });
    let s = s!();
    f!("styleText", move |id: f64| -> String {
        let d = s.doc.borrow();
        let Some(i) = live(&d, id) else { return String::new() };
        get_attr(&d, i, "style").map(|st| d.style_attr_serialize(&st)).unwrap_or_default()
    });
    let s = s!();
    f!("computed", move |id: f64, name: String| -> String {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        match live(&d, id) {
            Some(i) => d.resolved_style_value(i, &name),
            None => String::new(),
        }
    });

    // ---- layout ----
    let s = s!();
    f!("rect", move |id: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        match live(&d, id).and_then(|i| d.get_client_bounding_rect(i)) {
            Some(r) => vec![r.x, r.y, r.width, r.height],
            None => vec![0.0; 4],
        }
    });
    let s = s!();
    f!("rects", move |id: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        match live(&d, id) {
            Some(i) => d.node_client_rects(i).into_iter().flat_map(|r| [r.x, r.y, r.width, r.height]).collect(),
            None => Vec::new(),
        }
    });
    let s = s!();
    f!("offset", move |id: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        match live(&d, id).and_then(|i| d.offset_rect(i)) {
            Some(r) => vec![r.x, r.y, r.width, r.height],
            None => vec![0.0; 4],
        }
    });
    // [scrollTop, scrollLeft, scrollHeight, scrollWidth, clientWidth, clientHeight]
    let s = s!();
    f!("scrollInfo", move |id: f64| -> Vec<f64> {
        let mut d = s.doc.borrow_mut();
        s.relayout(&mut d);
        let Some(i) = live(&d, id) else { return vec![0.0; 6] };
        let root = d.root_element().id;
        let is_root = i == root || d.get_node(i).and_then(|n| n.element_data()).is_some_and(|e| e.name.local == local_name!("body"));
        let n = d.get_node(i).unwrap();
        if is_root {
            let v = d.viewport();
            let sc = (v.hidpi_scale * v.zoom) as f64;
            let (w, h) = (v.window_size.0 as f64 / sc, v.window_size.1 as f64 / sc);
            let vs = d.viewport_scroll();
            let rn = d.get_node(root).unwrap();
            return vec![vs.y, vs.x, (rn.scroll_height() as f64).max(h), (rn.scroll_width() as f64).max(w), w, h];
        }
        let o = n.scroll_offset();
        // Blitz's content size counts the border once more than CSSOM View's scrollHeight/Width do.
        let l = n.final_layout();
        let (cw, ch) = (n.client_width() as f64, n.client_height() as f64);
        let sh = (n.scroll_height() as f64 - (l.border.top + l.border.bottom) as f64).max(ch);
        let sw = (n.scroll_width() as f64 - (l.border.left + l.border.right) as f64).max(cw);
        vec![o.y, o.x, sh, sw, cw, ch]
    });
    let s = s!();
    f!("setScroll", move |id: f64, x: f64, y: f64| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        s.relayout(&mut d);
        let root = d.root_element().id;
        let is_root = i == root || d.get_node(i).and_then(|n| n.element_data()).is_some_and(|e| e.name.local == local_name!("body"));
        if is_root {
            d.set_viewport_scroll(blitz_dom::Point { x, y });
        } else {
            // Like a browser: never past the end of the content (or before its start).
            let (mx, my) = d
                .get_node(i)
                .map(|n| {
                    let l = n.final_layout();
                    let (cw, ch) = (n.client_width() as f64, n.client_height() as f64);
                    let sh = (n.scroll_height() as f64 - (l.border.top + l.border.bottom) as f64).max(ch);
                    let sw = (n.scroll_width() as f64 - (l.border.left + l.border.right) as f64).max(cw);
                    (sw - cw, sh - ch)
                })
                .unwrap_or((0.0, 0.0));
            let (x, y) = (if x.is_finite() { x.clamp(0.0, mx.max(0.0)) } else { 0.0 }, if y.is_finite() { y.clamp(0.0, my.max(0.0)) } else { 0.0 });
            d.scroll_to(i, x, y, blitz_dom::ScrollBehavior::Instant);
        }
        s.touch();
    });

    // ---- focus and form controls ----
    let s = s!();
    f!("focus", move |id: f64| -> bool {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return false };
        if !d.get_node(i).is_some_and(|n| n.is_focussable()) {
            return false;
        }
        let r = d.set_focus_to(i);
        s.touch();
        r
    });
    let s = s!();
    f!("blur", move |id: f64| {
        let mut d = s.doc.borrow_mut();
        if live(&d, id).is_some() && d.get_focussed_node_id() == live(&d, id) {
            d.clear_focus();
            s.touch();
        }
    });
    let s = s!();
    f!("activeElement", move || -> f64 {
        let d = s.doc.borrow();
        opt(d.get_focussed_node_id().filter(|n| d.get_node(*n).is_some()))
    });
    let s = s!();
    f!("getValue", move |id: f64| -> Option<String> {
        let d = s.doc.borrow();
        let n = d.get_node(live(&d, id)?)?;
        n.element_data()?.text_input_data().map(|t| t.editor.raw_text().to_string())
    });
    let s = s!();
    f!("setValue", move |id: f64, v: String| {
        // The `value` attribute is what makes Blitz refill the editor of a text field.
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        s.journal_attr(&d, i, "value");
        let q = attr_qual(&d, i, "value");
        d.mutate().set_attribute(i, q, &v);
        s.touch();
    });
    let s = s!();
    f!("getChecked", move |id: f64| -> Option<bool> {
        let d = s.doc.borrow();
        d.get_node(live(&d, id)?)?.element_data()?.checkbox_input_checked()
    });
    let s = s!();
    f!("setChecked", move |id: f64, on: bool| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        let q = attr_qual(&d, i, "checked");
        // Blitz reads the value of `checked` as the state (`"true"`/`"false"`) and keeps `:checked` in sync;
        // the checkedness is not journaled (like typed text and focus, an aborted task does not undo it).
        d.mutate().set_attribute(i, q, if on { "true" } else { "false" });
        s.touch();
    });
    // The default action of a click that no listener prevented (checkbox, label, details…): Blitz's own.
    let s = s!();
    f!("defaultClick", move |id: f64| {
        let mut d = s.doc.borrow_mut();
        let Some(i) = live(&d, id) else { return };
        let data = d.get_node(i).unwrap().synthetic_click_event_data(Default::default());
        let ts = Timestamp::from_duration(Duration::from_secs_f64(s.now.get().max(0.0) / 1000.0));
        let mut ev = DomEvent::new(i, DomEventData::Click(data), EventDispatchSource::Script, ts);
        d.handle_dom_event(&mut ev, false);
        s.touch();
    });
    // Inline handlers (`<button onclick="…">`) of a subtree: [id, attribute, code, …].
    let s = s!();
    f!("inlineHandlers", move |id: f64| -> Vec<String> {
        let d = s.doc.borrow();
        let mut out = Vec::new();
        let Some(root) = live(&d, id) else { return out };
        for n in subtree(&d, root) {
            if let Some(e) = d.get_node(n).and_then(|x| x.element_data()) {
                for a in e.attrs() {
                    let nm: &str = &a.name.local;
                    if nm.len() > 2 && nm.starts_with("on") && a.name.ns == ns!() {
                        out.push(fid(n).to_string());
                        out.push(nm.to_string());
                        out.push(a.value.to_string());
                    }
                }
            }
        }
        out
    });

    // ---- release of nodes nobody holds ----
    // The wrapper of a node was collected: if the node is detached and no wrapper is left in its tree, it goes.
    let s = s!();
    f!("release", move |id: f64| {
        let mut d = s.doc.borrow_mut();
        let i = nid(id);
        s.wrapped.borrow_mut().remove(&i);
        if d.get_node(i).is_none() {
            return;
        }
        let top = top_of(&d, i);
        if !in_doc(&d, top) && !s.wrapped_in(&d, top) && d.get_node(top).is_some_and(|n| n.parent.is_none()) && top != d.root_node().id {
            if s.journal.borrow().is_open() {
                s.journal.borrow_mut().pending_drop.push(top);
            } else {
                let ids = subtree(&d, top);
                d.mutate().remove_and_drop_node(top);
                let mut w = s.wrapped.borrow_mut();
                for n in ids {
                    w.remove(&n);
                }
            }
        }
    });
    super::canvas::install(ctx, sh, &n)?;
    ctx.globals().set("__n", n)?;
    Ok(())
}

fn escape_text(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ---- entry points ----

/// Jobs (promises), the events the document queued, frame bookkeeping and the wake call: the tail of every task.
pub(crate) fn finish_task(ctx: &Ctx<'_>, sh: &Shared) -> Result<(), JsFault> {
    drain_jobs(ctx)?;
    super::events::flush(ctx, sh)?;
    drain_jobs(ctx)?;
    if sh.observing.get() {
        super::call_api(ctx, sh, "afterTask", ())?;
        drain_jobs(ctx)?;
    }
    if !sh.journal.borrow().is_open() {
        sh.settle_detached();
    }
    sh.flush_wake();
    Ok(())
}

fn drain_jobs(ctx: &Ctx<'_>) -> Result<(), JsFault> {
    // A job that throws goes on to the next (an unhandled rejection is the page's problem); a cut is a fault.
    for _ in 0..10_000 {
        match ctx.drain_jobs() {
            Ok(()) => return Ok(()),
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("interrupted") {
                    return Err(JsFault::new(super::FaultKind::Interrupted, msg));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn run_scripts(ctx: &Ctx<'_>, sh: &Shared) -> Result<(), JsFault> {
    // Blitz leaves the <script> elements inert: collect them in document order.
    let mut classic: Vec<(String, String)> = Vec::new();
    let mut deferred: Vec<(String, String)> = Vec::new();
    {
        let d = sh.doc.borrow();
        let mut n = 0;
        d.visit(|_, node| {
            let Some(e) = node.element_data() else { return };
            if e.name.local != local_name!("script") {
                return;
            }
            let ty = e.attr(local_name!("type")).unwrap_or("").trim().to_ascii_lowercase();
            let is_module = ty == "module";
            if !(ty.is_empty() || ty.contains("javascript") || ty == "text/ecmascript" || is_module) {
                return;
            }
            let this = n;
            n += 1;
            let (name, code) = match e.attr(local_name!("src")) {
                Some(src) => match read_src(sh, src) {
                    Ok(c) => (src.to_string(), c),
                    Err(m) => {
                        sh.log(LogLevel::Error, &format!("script {src}: {m}"));
                        return;
                    }
                },
                None => (format!("inline#{this}"), node.text_content()),
            };
            if is_module { deferred.push((name, code)) } else { classic.push((name, code)) }
        });
    }
    let _ = super::call_api(ctx, sh, "scan", ())?;
    for (name, code) in classic.into_iter().chain(deferred) {
        run_one(ctx, sh, &name, code)?;
    }
    finish_task(ctx, sh)?;
    super::call_api(ctx, sh, "loaded", ())?;
    finish_task(ctx, sh)
}

/// The text of a `<script src>`: only through the host's `read_text` (its sandbox: the document's folder and the
/// libraries), never with `std::fs` straight.
fn read_src(sh: &Shared, src: &str) -> Result<String, String> {
    // The libraries pleamar brings answer to the CDN addresses they are named by (libs.rs): no network, no permission.
    if let Some(lib) = super::libs::bundled(src) {
        return Ok(lib.to_owned());
    }
    if src.starts_with("data:") {
        return Err("data: scripts are not supported".into());
    }
    if let Some((scheme, _)) = src.split_once("://") {
        if scheme != "file" {
            return Err(format!("only files are served, not {scheme}"));
        }
    }
    (sh.host.read_text)(src.strip_prefix("file://").unwrap_or(src))
}

fn run_one(ctx: &Ctx<'_>, sh: &Shared, name: &str, code: String) -> Result<(), JsFault> {
    // Named, so the line of a mistake is told as `app.js:12` / `inline#0:3`; sloppy mode, like a classic script.
    // A script of a library's size goes through the bytecode cache (libs.rs); the others are evaluated from the text.
    let lib = super::libs::bundled(name).is_some();
    match super::libs::eval_script(ctx, name, &code, lib).catch(ctx) {
        Ok(()) => {}
        Err(e) => {
            let mut f = JsFault::from_caught(e);
            f.file.get_or_insert_with(|| name.to_owned());
            if f.kind.is_cut() {
                return Err(f);
            }
            sh.log(LogLevel::Error, &f.describe());
            sh.errors.borrow_mut().push(f);
        }
    }
    drain_jobs(ctx)
}

pub(crate) fn deliver(ctx: &Ctx<'_>, sh: &Shared, name: &str, msg: serde_json::Value) -> Result<(), JsFault> {
    super::call_api(ctx, sh, "deliver", (name, msg.to_string()))?;
    finish_task(ctx, sh)
}

pub(crate) fn eval(ctx: &Ctx<'_>, sh: &Shared, src: &str) -> Result<String, JsFault> {
    let r = ctx.eval::<rquickjs::Coerced<String>, _>(src).catch(ctx).map_err(JsFault::from_caught)?;
    finish_task(ctx, sh)?;
    Ok(r.0)
}
