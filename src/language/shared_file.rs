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

const SAY: &str = "a shared file is `shared { colour card, ink · number bw, bh · bool dark · text who · image pic · fact open · prop slide ~calm · event go · model items max 8 { name: text } }`, one type per line";

/// Tokens written again as words (a spring, an event's values): names, numbers, durations, symbols.
fn spelled(tokens: &[Token]) -> String {
    let mut out = String::new();
    for t in tokens {
        let w = match &t.kind {
            TokenKind::Id(w) => w.clone(),
            TokenKind::Num(v) => format!("{v}"),
            TokenKind::Dur(v) => format!("{}ms", v * 1000.0),
            TokenKind::Sym(s) => (*s).to_owned(),
            _ => String::new(),
        };
        if matches!(t.kind, TokenKind::Id(_) | TokenKind::Num(_) | TokenKind::Dur(_)) && out.ends_with(|c: char| c.is_alphanumeric()) {
            out.push(' ');
        }
        out.push_str(&w);
        if matches!(t.kind, TokenKind::Sym(",")) {
            out.push(' ');
        }
    }
    out
}

/// The text of the statement that starts at `line:col` (1-based, columns in characters), to its
/// closing brace: a model as the shared file writes it.
fn whole_node(text: &str, tokens: &[Token], line: usize, col: usize) -> Option<String> {
    let i = tokens.iter().position(|t| t.line == line && t.col == col)?;
    let mut depth = 0i32;
    let end = tokens[i..].iter().find(|t| match t.kind {
        TokenKind::Sym("{") => {
            depth += 1;
            false
        }
        TokenKind::Sym("}") => {
            depth -= 1;
            depth == 0
        }
        _ => false,
    })?;
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for l in line..=end.line {
        let chars: Vec<char> = lines.get(l - 1)?.chars().collect();
        let from = if l == line { col - 1 } else { 0 };
        let to = if l == end.line { end.col } else { chars.len() };
        let piece: String = chars.get(from..to.min(chars.len()))?.iter().collect();
        // (A comment at a line's end would swallow what is joined after it.)
        let piece = match piece.find("//") {
            Some(k) if !piece[..k].contains('"') => piece[..k].to_owned(),
            _ => piece,
        };
        out.push_str(piece.trim_end());
        out.push(if l == end.line { ' ' } else { '\n' });
    }
    Some(out.trim_end().to_owned())
}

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
    let mut decls: Vec<(String, String)> = Vec::new();
    for e in top.body.as_deref().unwrap_or(&[]) {
        let (l, c) = match e {
            tree::Entry::Node(n) => (n.line, n.col),
            tree::Entry::Prop { line, col, .. } => (*line, *col),
        };
        let tree::Entry::Node(n) = e else { return Err(at(l, c, "each line is a type and names")) };
        let kind = match word(n.head.first()) {
            Some("colour" | "color") => SharedKind::Colour,
            Some("number") => SharedKind::Number,
            Some("bool") => SharedKind::Bool,
            Some("text") => SharedKind::Text,
            Some("image") => SharedKind::Image,
            Some("fact") => SharedKind::Fact,
            Some("prop") => SharedKind::Prop,
            Some("event") => SharedKind::Event,
            Some("model") => SharedKind::Model,
            _ => return Err(at(l, c, "each line starts with its type: `colour`, `number`, `bool`, `text`, `image`, `fact`, `prop`, `event` or `model`")),
        };
        if n.body.is_some() != (kind == SharedKind::Model) {
            return Err(at(l, c, if kind == SharedKind::Model { "a shared model says its fields, as the scene's does: `model items max 8 { name: text }`" } else { "a shared name has no braces" }));
        }
        let mut add = |name: &str, tl: usize, tc: usize, decl: Option<String>| -> Result<(), String> {
            if name.contains('.') || name.contains('$') {
                return Err(at(tl, tc, "a shared name is one word"));
            }
            if names.iter().any(|(x, _)| x == name) {
                return Err(CompileError::at(tl, tc, format!("'{name}' is shared twice")).with_source(&files));
            }
            names.push((name.to_owned(), kind));
            if let Some(d) = decl {
                decls.push((name.to_owned(), d));
            }
            Ok(())
        };
        // A model: one, written whole as the scene writes it (its rows and fields are part of what
        // the unit is compiled with).
        if kind == SharedKind::Model {
            let t = n.head.get(1);
            let (tl, tc) = t.map_or((l, c), |t| (t.line, t.col));
            let Some(name) = word(t) else { return Err(at(tl, tc, "a name goes here")) };
            match n.head.get(2..).unwrap_or(&[]) {
                [] => {}
                [m, k] if word(Some(m)) == Some("max") && matches!(k.kind, TokenKind::Num(_)) => {}
                [x, ..] => return Err(at(x.line, x.col, "a shared model is `model NAME max N { fields }`, one per line")),
            }
            let written = whole_node(&text, &tokens, n.line, n.col).ok_or_else(|| at(l, c, "this model's braces do not close"))?;
            add(name, tl, tc, Some(written))?;
            continue;
        }
        // A prop's spring, after its names (`prop slide, tone ~calm`): theirs in the unit.
        let mut head: &[Token] = &n.head;
        let mut spring = None;
        if kind == SharedKind::Prop {
            if let Some(k) = head.iter().position(|t| t.kind == TokenKind::Sym("~")) {
                if k + 1 == head.len() {
                    return Err(at(head[k].line, head[k].col, "after `~` goes the spring (`~calm`, `~300ms`)"));
                }
                spring = Some(spelled(&head[k..]));
                head = &head[..k];
            }
        }
        // The host's own `event go ->` may be written so: what goes to the logic is the host's.
        if kind == SharedKind::Event && head.last().is_some_and(|t| t.kind == TokenKind::Sym("->")) {
            head = &head[..head.len() - 1];
        }
        let mut k = 1;
        loop {
            let t = head.get(k);
            let (tl, tc) = t.map_or((l, c), |t| (t.line, t.col));
            let Some(name) = word(t) else { return Err(at(tl, tc, "a name goes here")) };
            k += 1;
            let decl = match kind {
                SharedKind::Prop => Some(format!("prop {name} = 0{}", spring.as_ref().map_or(String::new(), |s| format!(" {s}")))),
                // `event moved(x, y)`: what it carries.
                SharedKind::Event if head.get(k).is_some_and(|t| t.kind == TokenKind::Sym("(")) => {
                    let close = head[k..].iter().position(|t| t.kind == TokenKind::Sym(")")).map(|p| k + p).ok_or_else(|| at(tl, tc, "the values an event carries close with `)`"))?;
                    let d = format!("event {name}{}", spelled(&head[k..=close]));
                    k = close + 1;
                    Some(d)
                }
                SharedKind::Event => Some(format!("event {name}")),
                _ => None,
            };
            add(name, tl, tc, decl)?;
            match head.get(k).map(|t| &t.kind) {
                None => break,
                Some(TokenKind::Sym(",")) => k += 1,
                Some(_) => {
                    let t = &head[k];
                    return Err(at(t.line, t.col, "names are separated by commas"));
                }
            }
        }
    }
    Ok(Shared { path: whole, text, names, decls })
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
