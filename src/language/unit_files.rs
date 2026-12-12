//! The files a unit is made of, read the way a compilation reads them (`Reader`): the unit's own
//! file first, then every file it brings in —what it `import`s, transitively, and any `include`—,
//! each once, in the order read. Its key (`units::key_for`) is made of their bytes.

use super::{Reader, inputs};
use std::path::{Path, PathBuf};

/// Each file of the unit at `path` with its text, the unit's first; or why it cannot be read
/// (a file missing, or one that does not parse far enough to know what it imports).
pub(crate) fn unit_files(path: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut l = Reader::default();
    let main = inputs::canonical(path).unwrap_or_else(|_| path.to_owned());
    l.open_stack.push(main.clone());
    let read = (|| {
        let mut entries = l.open(path)?;
        l.files[0].0 = main.clone();
        l.resolve_includes(&main, &mut entries)?;
        let hoisted = std::mem::take(&mut l.hoisted);
        entries.splice(0..0, hoisted);
        let mut brought = Vec::new();
        l.resolve_imports(&main, entries, &mut brought)?;
        Ok(())
    })();
    match read {
        // `pleamar:ui` and the like come inside the program: their text is read from it (`open`).
        Ok(()) => Ok(l.files),
        Err(e) => {
            let e: super::CompileError = e;
            Err(e.with_source(&l.files))
        }
    }
}

/// The files a unit mounts inside itself (`mount "inner.plm" Card()` in its component), one level,
/// resolved from its folder: they are part of its key and of what is watched with it (7.2).
pub(crate) fn unit_mounts(path: &Path) -> Vec<PathBuf> {
    use super::tokens::TokenKind;
    use super::tree::Entry;
    let Ok(source) = inputs::read_to_string(path) else { return Vec::new() };
    let Ok(tokens) = super::tokens::tokenize(&source) else { return Vec::new() };
    let Ok(entries) = super::tree::parse(&tokens) else { return Vec::new() };
    let mut out = Vec::new();
    fn walk(path: &Path, entries: &[Entry], out: &mut Vec<PathBuf>) {
        for e in entries {
            let Entry::Node(n) = e else { continue };
            let is_mount = matches!(n.head.first().map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "mount");
            if is_mount
                && let Some(TokenKind::Str(p)) = n.head.get(1).map(|t| &t.kind)
            {
                let whole = match Path::new(p).is_relative() {
                    true => path.parent().unwrap_or(Path::new(".")).join(p),
                    false => PathBuf::from(p),
                };
                let whole = inputs::canonical(&whole).unwrap_or(whole);
                if !out.contains(&whole) {
                    out.push(whole);
                }
            }
            if let Some(b) = &n.body {
                walk(path, b, out);
            }
        }
    }
    walk(path, &entries, &mut out);
    out
}

/// A component a library offers: its name, and the first parameter a unit cannot take (its name
/// and kind, e.g. `r: record`), if any: such a component is a helper of the others, not a unit.
pub(crate) struct Offered {
    pub name: String,
    pub not_a_unit: Option<(String, String)>,
}

/// The components a library's text offers (`library X { component Piece(…) { … } }`), in the
/// order written, read without compiling it; empty when it is not a library or does not parse.
/// (`pleamar --check` of a unit checks each: `units::check`.)
pub(crate) fn components(source: &str) -> Vec<Offered> {
    use super::tokens::{Token, TokenKind};
    use super::tree::Entry;
    let word = |t: Option<&Token>| match t.map(|t| &t.kind) {
        Some(TokenKind::Id(w)) => Some(w.clone()),
        _ => None,
    };
    let sym = |t: Option<&Token>, s: &str| matches!(t.map(|t| &t.kind), Some(TokenKind::Sym(x)) if *x == s);
    let Ok(tokens) = super::tokens::tokenize(source) else { return Vec::new() };
    let Ok(entries) = super::tree::parse(&tokens) else { return Vec::new() };
    let lib = entries.iter().find_map(|e| match e {
        Entry::Node(n) if word(n.head.first()).as_deref() == Some("library") => Some(n),
        _ => None,
    });
    let Some(lib) = lib else { return Vec::new() };
    let mut out = Vec::new();
    for e in lib.body.as_deref().unwrap_or(&[]) {
        let Entry::Node(n) = e else { continue };
        if word(n.head.first()).as_deref() != Some("component") {
            continue;
        }
        let Some(name) = word(n.head.get(1)) else { continue };
        // Its parameters' kinds, at depth one of its parenthesis: `name: kind`.
        let mut not_a_unit = None;
        let (h, mut i, mut depth) = (&n.head, 2, 0);
        while i < h.len() {
            if sym(h.get(i), "(") {
                depth += 1;
            } else if sym(h.get(i), ")") {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            } else if depth == 1 && sym(h.get(i + 1), ":") && (sym(h.get(i - 1), "(") || sym(h.get(i - 1), ",")) {
                if let (Some(p), Some(k)) = (word(h.get(i)), word(h.get(i + 2))) {
                    if !matches!(k.as_str(), "number" | "bool" | "color" | "text") && not_a_unit.is_none() {
                        not_a_unit = Some((p, k));
                    }
                }
            }
            i += 1;
        }
        out.push(Offered { name, not_a_unit });
    }
    out
}
