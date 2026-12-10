//! Which branches of a row something outside them names (`docs/design-deferred-include.md` §13):
//! decided from the tree while it is compiled, so that a branch left out of the rows that do not
//! show it never makes a reading fail on a name of it (`of_d_appr.height` read by the row beside
//! it, `on press allowb` written beside the card that declares `allowb`).
//!
//! A name declared in the branch (a zone, a named layout, a `prop`, `fact`, `measure`, a text) is
//! named from outside when it is read somewhere not inside the branch, and the reader has no
//! declaration of that name nearer to it: going up from the reader, a node that
//! declares it (in what it holds) before the way reaches one that holds the branch. So two cards that
//! each declare their own `aw` or `openb` do not keep each other; a rule of the card's part written
//! beside the card's `column` that declares `keepb` does.

use super::{Entry, Node, TokenKind};
use std::collections::{HashMap, HashSet};

pub(super) struct Outside<'a> {
    /// Each node's parent (none for the scene's own statements).
    parent: HashMap<*const Node, &'a Node>,
    /// By the first part of a name (`keepb` of `keepb.hover`), the nodes that read it: in their
    /// head (past its first word), in a property's value, or in a text's `{…}`.
    refs: HashMap<String, Vec<&'a Node>>,
    /// Whether a node, or something it holds, declares a name.
    declares: HashMap<(*const Node, String), bool>,
}

/// The name a statement declares, if it declares one.
fn declared(n: &Node) -> Option<&str> {
    let w = |k: usize| match n.head.get(k).map(|t| &t.kind) {
        Some(TokenKind::Id(s)) => Some(s.as_str()),
        _ => None,
    };
    let name = match w(0)? {
        "zone" => w(2),
        // (Not a `let`: one with no row in it is the scene's, read before; nor an `input`, which
        // edits a text the scene declares. A name of theirs read outside does not keep the branch; if
        // it ever had to, the reading that fails says so, `from_file::read_file`.)
        "prop" | "fact" | "measure" | "row" | "column" | "grid" | "group" | "pose" => w(1),
        "text" if matches!(n.head.get(2).map(|t| &t.kind), Some(TokenKind::Sym("="))) => w(1),
        _ => None,
    }?;
    Some(base(name))
}

fn base(s: &str) -> &str {
    s.split('.').next().unwrap_or(s)
}

/// The names read in a text with `{…}`: each word not after a dot.
fn read_in_text(s: &str, out: &mut Vec<String>) {
    let mut depth = 0usize;
    let mut word = String::new();
    let mut after_dot = false;
    for ch in s.chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > 0 && (ch.is_alphanumeric() || ch == '_') && !(word.is_empty() && ch.is_ascii_digit()) {
            word.push(ch);
            continue;
        }
        if !word.is_empty() && !after_dot {
            out.push(std::mem::take(&mut word));
        }
        word.clear();
        after_dot = ch == '.';
    }
}

impl<'a> Outside<'a> {
    /// `foreign`: a file whose names are not the scene's (a library's, a scene brought in): what
    /// is read there does not count.
    pub(super) fn of(top: &'a [Entry], foreign: &dyn Fn(usize) -> bool) -> Self {
        let mut o = Outside { parent: HashMap::new(), refs: HashMap::new(), declares: HashMap::new() };
        let mut stack: Vec<(&'a Node, Option<&'a Node>)> = top.iter().filter_map(|e| if let Entry::Node(n) = e { Some((n, None)) } else { None }).collect();
        let mut words = Vec::new();
        while let Some((n, up)) = stack.pop() {
            if let Some(p) = up {
                o.parent.insert(n as *const Node, p);
            }
            words.clear();
            for t in n.head.iter().skip(1) {
                match &t.kind {
                    TokenKind::Id(s) => words.push(base(s).to_owned()),
                    TokenKind::Str(s) => read_in_text(s, &mut words),
                    _ => {}
                }
            }
            for e in n.body.as_deref().unwrap_or(&[]) {
                match e {
                    Entry::Prop { value, .. } => {
                        for t in value {
                            match &t.kind {
                                TokenKind::Id(s) => words.push(base(s).to_owned()),
                                TokenKind::Str(s) => read_in_text(s, &mut words),
                                _ => {}
                            }
                        }
                    }
                    Entry::Node(x) => stack.push((x, Some(n))),
                }
            }
            if foreign(n.line / super::super::PER_FILE) {
                words.clear();
            }
            words.sort_unstable();
            words.dedup();
            for w in words.drain(..) {
                o.refs.entry(w).or_default().push(n);
            }
        }
        o
    }

    fn declares(&mut self, n: &'a Node, w: &str) -> bool {
        let key = (n as *const Node, w.to_owned());
        if let Some(&d) = self.declares.get(&key) {
            return d;
        }
        let d = declared(n) == Some(w) || n.body.as_deref().unwrap_or(&[]).iter().any(|e| matches!(e, Entry::Node(x) if self.declares(x, w)));
        self.declares.insert(key, d);
        d
    }

    /// A name declared in the branch `site` that something outside it reads, if any, and the line
    /// where it is read.
    pub(super) fn named_from_outside(&mut self, site: &'a Node) -> Option<(String, usize)> {
        let mut names = HashSet::new();
        let mut stack = vec![site];
        while let Some(n) = stack.pop() {
            if let Some(w) = declared(n) {
                names.insert(w.to_owned());
            }
            stack.extend(n.body.as_deref().unwrap_or(&[]).iter().filter_map(|e| if let Entry::Node(x) = e { Some(x) } else { None }));
        }
        let up = |o: &Self, n: &'a Node| o.parent.get(&(n as *const Node)).copied();
        let mut holding = HashSet::new();
        let mut a = Some(site);
        while let Some(x) = a {
            holding.insert(x as *const Node);
            a = up(self, x);
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort();
        for w in names {
            let readers = self.refs.get(&w).cloned().unwrap_or_default();
            for r in readers {
                // Inside the branch: its own.
                let mut a = Some(r);
                let mut inside = false;
                while let Some(x) = a {
                    if std::ptr::eq(x, site) {
                        inside = true;
                        break;
                    }
                    a = up(self, x);
                }
                if inside {
                    continue;
                }
                // Up from the reader: a declaration of its own first, or what holds the branch.
                let mut a = Some(r);
                let mut covered = false;
                while let Some(x) = a {
                    if holding.contains(&(x as *const Node)) {
                        break;
                    }
                    if self.declares(x, &w) {
                        covered = true;
                        break;
                    }
                    a = up(self, x);
                }
                if !covered {
                    return Some((w, r.line));
                }
            }
        }
        None
    }
}
