//! The journal of one task: what is needed to put the DOM back if the task is cut (`abort_task`).
//!
//! Only reversible operations are done while a task is open: nodes are detached, never dropped, so every
//! change has an inverse. Nodes a task created are left alone on undo (nobody references them, and the
//! JS wrapper that finds them unreachable frees them).

use super::Shared;
use blitz_dom::{BaseDocument, NodeId, QualName};
use rquickjs::Ctx;

pub(crate) enum Undo {
    /// Put `node` back where it was: under `parent` before `before` (`before: None`: last), or detached.
    Place { node: NodeId, parent: Option<NodeId>, before: Option<NodeId> },
    /// Put an attribute back (`None`: it did not exist).
    Attr { node: NodeId, name: QualName, old: Option<String> },
    /// Put the data of a text node back.
    Text { node: NodeId, old: String },
}

#[derive(Default)]
pub(crate) struct Journal {
    pub open: bool,
    ops: Vec<Undo>,
    /// Nodes detached during the task that nobody may hold: dropped when it ends well.
    pub pending_drop: Vec<NodeId>,
}

impl Journal {
    pub fn clear(&mut self) {
        self.ops.clear();
    }
    /// Forget the operations, keep what is waiting to be dropped.
    pub fn ops_clear(&mut self) {
        self.ops.clear();
    }
    pub fn push(&mut self, u: Undo) {
        if self.open {
            self.ops.push(u);
        }
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// Where `node` is now (to journal a move or a removal before doing it).
pub(crate) fn place_of(d: &BaseDocument, node: NodeId) -> Undo {
    let n = d.get_node(node);
    let parent = n.and_then(|n| n.parent);
    let before = parent.and_then(|p| {
        let p = d.get_node(p)?;
        let i = p.children.iter().position(|c| *c == node)?;
        p.children.get(i + 1).copied()
    });
    Undo::Place { node, parent, before }
}

pub(crate) fn undo(sh: &Shared, ctx: &Ctx<'_>) {
    let ops: Vec<Undo> = {
        let mut j = sh.journal.borrow_mut();
        j.open = false;
        j.pending_drop.clear();
        std::mem::take(&mut j.ops)
    };
    if ops.is_empty() {
        return;
    }
    let mut touched: Vec<f64> = Vec::new();
    {
        let mut d = sh.doc.borrow_mut();
        for op in ops.into_iter().rev() {
            match op {
                Undo::Place { node, parent, before } => {
                    if d.get_node(node).is_none() {
                        continue;
                    }
                    let mut m = d.mutate();
                    match (parent, before) {
                        (Some(p), Some(b)) if m.parent_id(b) == Some(p) => m.insert_nodes_before(b, &[node]),
                        (Some(p), _) => m.append_children(p, &[node]),
                        (None, _) => m.remove_node(node),
                    }
                    drop(m);
                    touched.push(node.as_u64() as f64);
                }
                Undo::Attr { node, name, old } => {
                    if d.get_node(node).is_none() {
                        continue;
                    }
                    let mut m = d.mutate();
                    match old {
                        Some(v) => m.set_attribute(node, name, &v),
                        None => m.clear_attribute(node, name),
                    }
                }
                Undo::Text { node, old } => {
                    if d.get_node(node).is_none() {
                        continue;
                    }
                    d.mutate().set_node_text(node, &old);
                }
            }
        }
    }
    // The wrappers of the nodes that moved may be in the wrong table (strong for the connected, weak for the rest).
    if !touched.is_empty() {
        let ids: Vec<f64> = {
            let d = sh.doc.borrow();
            let w = sh.wrapped.borrow();
            let mut seen = std::collections::HashSet::new();
            let mut out = Vec::new();
            for t in touched {
                let mut stack = vec![NodeId::from_u64(t as u64)];
                while let Some(n) = stack.pop() {
                    if w.contains(&n) && seen.insert(n) {
                        out.push(n.as_u64() as f64);
                    }
                    if let Some(node) = d.get_node(n) {
                        stack.extend(node.children.iter().copied());
                    }
                }
            }
            out
        };
        let _ = super::call_api(ctx, sh, "reclass", (ids,));
    }
}
