//! A shared file (track G of `docs/design-units.md`): the names a host offers every unit it mounts,
//! with their types and no values.
//!
//! ```plm
//! shared {
//!     colour card, ink, faint
//!     number bw, bh
//!     bool dark
//!     text who
//! }
//! ```
//!
//! The host says `share "shared.plm"` and must have each name (a `let`, `prop`, `fact`, `text` of a
//! fitting type); each unit it mounts reads them by their bare names. A unit is compiled with the
//! declarations only (`units::Shared`), and its cache key has the file's bytes.

use super::tokens::{Token, TokenKind};
use super::{inputs, tree, CompileError};
use crate::units::{Shared, SharedKind};
use std::path::Path;

fn word(t: Option<&Token>) -> Option<&str> {
    match t.map(|t| &t.kind) {
        Some(TokenKind::Id(w)) => Some(w.as_str()),
        _ => None,
    }
}

const SAY: &str = "a shared file is `shared { colour card, ink · number bw, bh · bool dark · text who }`, one type per line";

/// Reads the shared file at `path`. Errors are ready to show (`file:line:col: …`).
pub(crate) fn read(path: &Path) -> Result<Shared, String> {
    let whole = inputs::canonical(path).unwrap_or_else(|_| path.to_owned());
    let text = inputs::read_to_string(&whole).map_err(|e| format!("{}: cannot read this shared file: {e}", path.display()))?;
    let files = [(path.to_owned(), text.clone())];
    let fail = |f: CompileError| f.with_source(&files);
    let tokens = super::tokens::tokenize(&text).map_err(fail)?;
    let entries = tree::parse(&tokens).map_err(fail)?;
    let at = |l: usize, c: usize, m: &str| CompileError::at(l, c, format!("{m}: {SAY}")).with_source(&files);
    let mut nodes = entries.iter().filter_map(|e| match e {
        tree::Entry::Node(n) => Some(n),
        tree::Entry::Prop { .. } => None,
    });
    let Some(top) = nodes.next() else { return Err(at(1, 1, "this shared file is empty")) };
    if word(top.head.first()) != Some("shared") || top.head.len() != 1 || top.body.is_none() {
        return Err(at(top.line, top.col, "a shared file is one `shared { … }` block"));
    }
    if let Some(n) = nodes.next() {
        return Err(at(n.line, n.col, "after the `shared { … }` block there is nothing"));
    }
    let mut names: Vec<(String, SharedKind)> = Vec::new();
    for e in top.body.as_deref().unwrap_or(&[]) {
        let (l, c) = match e {
            tree::Entry::Node(n) => (n.line, n.col),
            tree::Entry::Prop { line, col, .. } => (*line, *col),
        };
        let tree::Entry::Node(n) = e else { return Err(at(l, c, "each line is a type and names")) };
        if n.body.is_some() {
            return Err(at(l, c, "a shared name has no braces"));
        }
        let kind = match word(n.head.first()) {
            Some("colour" | "color") => SharedKind::Colour,
            Some("number") => SharedKind::Number,
            Some("bool") => SharedKind::Bool,
            Some("text") => SharedKind::Text,
            _ => return Err(at(l, c, "each line starts with its type: `colour`, `number`, `bool` or `text`")),
        };
        let mut k = 1;
        loop {
            let t = n.head.get(k);
            let (tl, tc) = t.map_or((l, c), |t| (t.line, t.col));
            let Some(name) = word(t) else { return Err(at(tl, tc, "a name goes here")) };
            if name.contains('.') || name.contains('$') {
                return Err(at(tl, tc, "a shared name is one word"));
            }
            if names.iter().any(|(x, _)| x == name) {
                return Err(CompileError::at(tl, tc, format!("'{name}' is shared twice")).with_source(&files));
            }
            names.push((name.to_owned(), kind));
            k += 1;
            match n.head.get(k).map(|t| &t.kind) {
                None => break,
                Some(TokenKind::Sym(",")) => k += 1,
                Some(_) => {
                    let t = &n.head[k];
                    return Err(at(t.line, t.col, "names are separated by commas"));
                }
            }
        }
    }
    Ok(Shared { path: whole, text, names })
}

/// The `share "…"` a library's body says (a unit's fallback when it is checked alone), as written
/// and where: read without compiling it.
pub(crate) fn said_by_library(source: &str) -> Option<(String, usize, usize)> {
    let tokens = super::tokens::tokenize(source).ok()?;
    let entries = tree::parse(&tokens).ok()?;
    let lib = entries.iter().find_map(|e| match e {
        tree::Entry::Node(n) if word(n.head.first()) == Some("library") => Some(n),
        _ => None,
    })?;
    lib.body.as_deref().unwrap_or(&[]).iter().find_map(|e| match e {
        tree::Entry::Node(n) if word(n.head.first()) == Some("share") => match n.head.get(1).map(|t| &t.kind) {
            Some(TokenKind::Str(p)) => Some((p.clone(), n.line, n.col)),
            _ => None,
        },
        _ => None,
    })
}
