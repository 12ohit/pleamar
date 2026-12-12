//! `mount "PATH" Component(name: expr, …) [while EXPR] [as NAME]` (track D of
//! `docs/design-units.md`, section 3): a unit compiled alone (`units::load`) mounted at the place
//! the statement is written, as an instance (`units::add_instance`) made when `while` holds.
//!
//! - The units are loaded before the scene is compiled (`Preload`, from `compile`): loading one
//!   compiles it with the compiler, which must not happen in the middle of another compilation.
//! - At the site the compiler does what it does for a row's branch made from a prototype
//!   (`emit_lazy_slot`): two size properties the layout reads, the splice point, and what is around
//!   it (transforms, visibility, list, `z:`), harvested as a row branch's is. The slot is a
//!   placeholder (`proto == PENDING`) until the rules are compiled; then `finish_mounts` makes it
//!   the unit's instance in place.
//! - Each argument is a hidden host property bound to its expression (three for a colour), or a
//!   text (its own, or a host text named). The unit's interface (`text`, `fact`, `model`, `event`
//!   at the top of its library) is declared in the host under the instance's name (`as NAME`, or
//!   `mountK` per site): `NAME.title`, `NAME.count`, `NAME.items…`, `NAME.tell`, per row inside a
//!   `for` as any name declared there.

use super::*;
use crate::units::{KeyValue, Shared, SharedKind, Site, UnitProto};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A slot that is a mount's placeholder until `finish_mounts`.
pub(super) const PENDING: u32 = u32::MAX;

/// One candidate of a value mount: `21: "../pieces/beat/beat.plm" Piece(room: w) as piece21`.
#[derive(Clone, Debug)]
pub(super) struct Candidate<'t> {
    pub key: KeyValue,
    pub path: String,
    pub component: String,
    /// `(name, its tokens, line, col)`.
    pub args: Vec<(String, &'t [Token], usize, usize)>,
    pub name: String,
    pub line: usize,
    pub col: usize,
}

/// A mount chosen by a value (`docs/design-units.md`, section 8): `mount EXPR of { KEY: "…" as NAME
/// … } Component(ARGS) while EXPR`.
#[derive(Clone, Debug)]
pub(super) struct ValueMount<'t> {
    pub selector: &'t [Token],
    pub candidates: Vec<Candidate<'t>>,
}

/// What a `mount` writes, read from its head.
struct Written<'t> {
    path: String,
    component: String,
    /// `(name, its tokens, line, col)`.
    args: Vec<(String, &'t [Token], usize, usize)>,
    when: Option<&'t [Token]>,
    name: Option<String>,
    /// `Some`: a mount chosen by a value, with its candidate list; `path` is then empty.
    value: Option<ValueMount<'t>>,
}

fn word(t: Option<&Token>) -> Option<&str> {
    match t.map(|t| &t.kind) {
        Some(TokenKind::Id(w)) => Some(w.as_str()),
        _ => None,
    }
}

fn is_mount(n: &Node) -> bool {
    word(n.head.first()) == Some("mount")
}

fn is_value_mount(n: &Node) -> bool {
    is_mount(n) && n.head.iter().any(|t| word(Some(t)) == Some("of"))
}

const SAY: &str = "a mount is written `mount \"piece.plm\" Piece(room: w - 32) while open as p7` (`while` and `as` may go), or `mount value of { 1: \"a.plm\" as a } Piece() while open`";

/// Reads a component, its arguments, `while` and `as` from `from` on (a mount's head after the file,
/// or after the candidate list of a value mount). `None` component when a value mount gives none
/// (each candidate has its own).
fn tail<'t>(h: &'t [Token], from: usize, n: &Node, component: Option<&str>, has_token: bool) -> R<(String, Vec<(String, &'t [Token], usize, usize)>, Option<&'t [Token]>, Option<String>)> {
    let at = |k: usize| h.get(k).map_or((n.line, n.col), |t| (t.line, t.col));
    let bad = |k: usize, m: &str| {
        let (l, c) = at(k);
        Err(CompileError::at(l, c, format!("{m}: {SAY}")))
    };
    let component = match component {
        Some(c) => c.to_owned(),
        None => match word(h.get(from)) {
            Some(c) => c.to_owned(),
            None => return bad(from, "after the file goes the component it mounts"),
        },
    };
    let mut k = if has_token { from + 1 } else { from };
    let mut args = Vec::new();
    if matches!(h.get(k).map(|t| &t.kind), Some(TokenKind::Sym("("))) {
        k += 1;
        loop {
            if matches!(h.get(k).map(|t| &t.kind), Some(TokenKind::Sym(")"))) {
                k += 1;
                break;
            }
            let Some(name) = word(h.get(k)) else { return bad(k, "an argument is `name: value`") };
            let (l, c) = at(k);
            if !matches!(h.get(k + 1).map(|t| &t.kind), Some(TokenKind::Sym(":"))) {
                return bad(k + 1, "an argument is `name: value`");
            }
            let from = k + 2;
            let mut depth = 0i32;
            let mut end = from;
            while let Some(t) = h.get(end) {
                match &t.kind {
                    TokenKind::Sym("(" | "[") => depth += 1,
                    TokenKind::Sym(")" | "]") if depth == 0 => break,
                    TokenKind::Sym(")" | "]") => depth -= 1,
                    TokenKind::Sym(",") if depth == 0 => break,
                    _ => {}
                }
                end += 1;
            }
            if end == from || end >= h.len() {
                return bad(end.min(h.len()), "an argument has a value, and the list ends with `)`");
            }
            if args.iter().any(|(a, ..): &(String, &[Token], usize, usize)| a == name) {
                return Err(CompileError::at(l, c, format!("'{name}' is given twice")));
            }
            args.push((name.to_owned(), &h[from..end], l, c));
            k = end;
            if matches!(h.get(k).map(|t| &t.kind), Some(TokenKind::Sym(","))) {
                k += 1;
            }
        }
    }
    let mut end = h.len();
    let mut name = None;
    if end >= k + 2 && word(h.get(end - 2)) == Some("as") {
        let Some(w) = word(h.get(end - 1)) else { return bad(end - 1, "after `as` goes a name") };
        if w.contains('.') {
            return bad(end - 1, "the name after `as` is one word");
        }
        name = Some(w.to_owned());
        end -= 2;
    }
    let mut when = None;
    if k < end {
        if word(h.get(k)) != Some("while") || k + 1 >= end {
            return bad(k, "after the component go `while` and a condition, or `as` and a name");
        }
        when = Some(&h[k + 1..end]);
    }
    Ok((component, args, when, name))
}

/// A candidate's own line: `KEY: "path" [Component [(args)]] as NAME`.
fn candidate<'t>(n: &'t Node, node: &'t Node, defaults: (&str, &[(String, &'t [Token], usize, usize)])) -> R<Candidate<'t>> {
    let h = &node.head;
    let at = |k: usize| h.get(k).map_or((node.line, node.col), |t| (t.line, t.col));
    let bad = |k: usize, m: &str| {
        let (l, c) = at(k);
        Err(CompileError::at(l, c, format!("{m}: {SAY}")))
    };
    let key = match h.first().map(|t| &t.kind) {
        Some(TokenKind::Num(v)) => KeyValue::Number(*v),
        Some(TokenKind::Str(v)) => KeyValue::Text(v.clone()),
        _ => return bad(0, "a candidate is `21: \"piece.plm\" as piece21` (a number or words in quotes, then `:`)"),
    };
    if !matches!(h.get(1).map(|t| &t.kind), Some(TokenKind::Sym(":"))) {
        return bad(1, "a candidate is `21: \"piece.plm\" as piece21` (a number or words in quotes, then `:`)");
    }
    let Some(TokenKind::Str(path)) = h.get(2).map(|t| &t.kind) else { return bad(2, "after `KEY:` goes the unit's file, in quotes") };
    let (component, args, when, name) = match word(h.get(3)) {
        // A candidate with no component of its own: `21: "a.plm" as a`, the mount's component and
        // arguments are its own.
        Some("as") => tail(h, 3, node, Some(defaults.0), false)?,
        Some(_) => tail(h, 3, node, None, true)?,
        None => (defaults.0.to_owned(), defaults.1.to_vec(), None, None),
    };
    if component.is_empty() {
        return bad(3, "this candidate names no component and the mount gives none");
    }
    if when.is_some() {
        return bad(3, "a candidate does not say `while`: the mount's `while` is for every candidate");
    }
    let Some(name) = name else {
        return Err(CompileError::at(node.line, node.col, format!("a candidate names its interface (`… as piece21`): each is the unit's name in the host: {SAY}")));
    };
    let _ = n;
    Ok(Candidate { key, path: path.clone(), component, args, name, line: node.line, col: node.col })
}

fn written<'t>(n: &'t Node) -> R<Written<'t>> {
    let h = &n.head;
    let at = |k: usize| h.get(k).map_or((n.line, n.col), |t| (t.line, t.col));
    let bad = |k: usize, m: &str| {
        let (l, c) = at(k);
        Err(CompileError::at(l, c, format!("{m}: {SAY}")))
    };
    // A mount chosen by a value: `mount EXPR of { … } Component(ARGS) while …`.
    if let Some(of) = h.iter().position(|t| word(Some(t)) == Some("of")) {
        if of == 1 {
            return bad(0, "before `of` goes the value that picks the candidate");
        }
        let Some(body) = n.body.as_deref() else { return bad(1, "after `of` go the candidates, between braces: `of { 21: \"a.plm\" as a }`") };
        // A value mount may have no component of its own: every candidate names its own.
        let (component, args, when, name) = match word(h.get(of + 1)) {
            Some("while" | "as") => tail(h, of + 1, n, Some(""), false)?,
            Some(_) => tail(h, of + 1, n, None, true)?,
            None => (String::new(), Vec::new(), None, None),
        };
        let mut candidates = Vec::new();
        for e in body {
            let e = match e {
                Entry::Node(x) => x,
                Entry::Prop { line, col, .. } => return Err(CompileError::at(*line, *col, format!("a candidate is `21: \"piece.plm\" as piece21`, not a property: {SAY}"))),
            };
            candidates.push(candidate(n, e, (&component, &args))?);
        }
        if candidates.is_empty() {
            return Err(CompileError::at(n.line, n.col, format!("a mount chosen by a value lists at least one candidate: {SAY}")));
        }
        let mut seen = Vec::new();
        for c in &candidates {
            if seen.iter().any(|k: &KeyValue| *k == c.key) {
                return Err(CompileError::at(c.line, c.col, "two candidates have the same value: one value picks one unit"));
            }
            if candidates.iter().filter(|o| o.name == c.name).count() > 1 {
                return Err(CompileError::at(c.line, c.col, format!("two candidates are named '{}': one name is one unit's interface", c.name)));
            }
            seen.push(c.key.clone());
        }
        return Ok(Written { path: String::new(), component, args, when, name, value: Some(ValueMount { selector: &h[1..of], candidates }) });
    }
    if n.body.is_some() {
        return bad(0, "a mount has no braces");
    }
    let Some(TokenKind::Str(path)) = h.get(1).map(|t| &t.kind) else { return bad(1, "after `mount` goes the unit's file, in quotes") };
    let (component, args, when, name) = tail(h, 2, n, None, true)?;
    Ok(Written { path: path.clone(), component, args, when, name, value: None })
}

/// The unit's file a mount names, relative to the file that writes it.
fn unit_path(dirs: &[PathBuf], n: &Node, path: &str) -> PathBuf {
    let written = Path::new(path);
    let whole = match dirs.get(n.line / super::super::PER_FILE) {
        Some(d) if written.is_relative() => d.join(written),
        _ => written.to_owned(),
    };
    super::super::inputs::canonical(&whole).unwrap_or(whole)
}

/// A unit loaded for the compilation: the compiled unit (or why not), and its library's
/// interface declarations as written (declared again in the host under each instance's name).
pub(super) struct Loaded {
    unit: Result<Arc<UnitProto>, String>,
    decls: Vec<Node>,
}

type Key = (PathBuf, String);

thread_local! {
    static PRELOADED: RefCell<Option<Arc<HashMap<Key, Loaded>>>> = const { RefCell::new(None) };
    /// The files of the units the last compilation mounted: what the scene is made of too (watched,
    /// and part of the scene cache's check). Taken by `mounted_files`.
    static MOUNTED_FILES: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// The units mounted inside a unit being compiled (`docs/design-units.md` 7.2): their protos are
    /// spliced into the outer one where the mount is written. Taken by `unit_compile`.
    static INNER_DRAFTS: RefCell<Vec<InnerDraft>> = const { RefCell::new(Vec::new()) };
}

/// A unit mounted inside a unit (`docs/design-units.md` 7.2): where its own instructions go in the
/// outer prototype, and the properties that hold its measured size there.
pub(crate) struct InnerDraft {
    pub(crate) unit: Arc<UnitProto>,
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    /// Instruction index and property ids of the outer prototype, before its renumbering.
    pub(crate) at_instr: usize,
    pub(crate) size_w: u32,
    pub(crate) size_h: u32,
    pub(crate) line: usize,
    pub(crate) col: usize,
}

/// The units mounted inside the unit compiled last.
pub(crate) fn take_inner_drafts() -> Vec<InnerDraft> {
    INNER_DRAFTS.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

/// The files the units mounted by the compilation that just ended are made of.
pub(crate) fn mounted_files() -> Vec<PathBuf> {
    MOUNTED_FILES.with(|m| std::mem::take(&mut *m.borrow_mut()))
}

/// The units a tree mounts, loaded for its compilation (and let go when this is dropped).
pub(super) struct Preload(Option<Arc<HashMap<Key, Loaded>>>);

impl Drop for Preload {
    fn drop(&mut self) {
        let before = self.0.take();
        PRELOADED.with(|p| *p.borrow_mut() = before);
    }
}

/// Every interface declaration at the top of a library file: `text`, `fact`, `model`, `event`.
fn interface_of(path: &Path) -> Vec<Node> {
    let mut out = top_interface(path);
    // A unit mounted inside it (7.2): its interface is `NAME.x` in this one.
    nested_interface(path, &mut out, 0);
    out
}

fn top_interface(path: &Path) -> Vec<Node> {
    let Ok(source) = super::super::inputs::read_to_string(path) else { return Vec::new() };
    let Ok(tokens) = super::super::tokens::tokenize(&source) else { return Vec::new() };
    let Ok(entries) = super::super::tree::parse(&tokens) else { return Vec::new() };
    let mut out = Vec::new();
    for e in &entries {
        let Entry::Node(lib) = e else { continue };
        if word(lib.head.first()) != Some("library") {
            continue;
        }
        for d in lib.body.as_deref().unwrap_or(&[]) {
            if let Entry::Node(d) = d {
                if matches!(word(d.head.first()), Some("text" | "fact" | "model" | "event")) && word(d.head.get(1)).is_some() {
                    out.push(d.clone());
                }
            }
        }
    }
    out
}

/// The name a library file gives itself (`library Panel`): what its declarations are prefixed with
/// inside a unit compiled alone.
pub(crate) fn library_name(path: &Path) -> Option<String> {
    let source = super::super::inputs::read_to_string(path).ok()?;
    let tokens = super::super::tokens::tokenize(&source).ok()?;
    let entries = super::super::tree::parse(&tokens).ok()?;
    for e in &entries {
        if let Entry::Node(n) = e {
            if word(n.head.first()) == Some("library") {
                return word(n.head.get(1)).map(str::to_owned);
            }
        }
    }
    None
}

/// The interface declarations of the units mounted inside `path`, named `NAME.x`.
fn nested_interface(path: &Path, out: &mut Vec<Node>, depth: usize) {
    if depth >= 2 {
        return;
    }
    let Ok(source) = super::super::inputs::read_to_string(path) else { return };
    let Ok(tokens) = super::super::tokens::tokenize(&source) else { return };
    let Ok(entries) = super::super::tree::parse(&tokens) else { return };
    fn walk(path: &Path, entries: &[Entry], out: &mut Vec<Node>, depth: usize) {
        for e in entries {
            let Entry::Node(n) = e else { continue };
            if is_mount(n) {
                if let Ok(w) = written(n) {
                    if let Some(name) = &w.name {
                        let written = Path::new(&w.path);
                        let whole = match written.is_relative() {
                            true => path.parent().unwrap_or(Path::new(".")).join(written),
                            false => written.to_owned(),
                        };
                        let whole = super::super::inputs::canonical(&whole).unwrap_or(whole);
                        let mut decls = top_interface(&whole);
                        nested_interface(&whole, &mut decls, depth + 1);
                        for d in &mut decls {
                            let bare = word(d.head.get(1)).unwrap_or_default().to_owned();
                            d.head[1].kind = TokenKind::Id(format!("{name}.{bare}"));
                        }
                        out.extend(decls);
                    }
                }
            }
            if let Some(b) = &n.body {
                walk(path, b, out, depth);
            }
        }
    }
    walk(path, &entries, out, depth);
}

fn is_share(n: &Node) -> bool {
    word(n.head.first()) == Some("share")
}

/// The file the first `share "…"` of a tree names, resolved from the file that says it.
fn shared_path(tree: &[Entry], dirs: &[PathBuf]) -> Option<PathBuf> {
    for e in tree {
        let Entry::Node(n) = e else { continue };
        if is_share(n) {
            if let Some(TokenKind::Str(p)) = n.head.get(1).map(|t| &t.kind) {
                return Some(unit_path(dirs, n, p));
            }
        }
        if let Some(found) = n.body.as_deref().and_then(|b| shared_path(b, dirs)) {
            return Some(found);
        }
    }
    None
}

pub(super) fn preload(tree: &[Entry], dirs: &[PathBuf]) -> Preload {
    // What the host shares with every unit it mounts (`share "…"`): they are compiled with it.
    let shared_at = shared_path(tree, dirs);
    if let Some(p) = &shared_at {
        MOUNTED_FILES.with(|m| {
            let mut m = m.borrow_mut();
            if !m.contains(p) {
                m.push(p.clone());
            }
        });
    }
    let shared: Option<Shared> = shared_at.as_deref().and_then(|p| crate::units::read_shared(p).ok());
    let mut found: Vec<(&Node, Key)> = Vec::new();
    fn walk<'t>(entries: &'t [Entry], dirs: &[PathBuf], out: &mut Vec<(&'t Node, Key)>) {
        for e in entries {
            let Entry::Node(n) = e else { continue };
            if is_mount(n) {
                if let Ok(w) = written(n) {
                    match &w.value {
                        Some(v) => {
                            for c in &v.candidates {
                                out.push((n, (unit_path(dirs, n, &c.path), c.component.clone())));
                            }
                        }
                        None => out.push((n, (unit_path(dirs, n, &w.path), w.component.clone()))),
                    }
                }
            }
            if let Some(b) = &n.body {
                walk(b, dirs, out);
            }
        }
    }
    walk(tree, dirs, &mut found);
    if found.is_empty() {
        let before = PRELOADED.with(|p| p.borrow_mut().take());
        return Preload(before);
    }
    // A unit compiled alone that mounts another: the inner one is loaded first (its own key), and
    // its proto is spliced into the outer one where the mount is written (7.2).
    let inside_unit = UNIT_HOST.with(|u| u.borrow().is_some());
    let shared = shared.or_else(|| UNIT_HOST.with(|u| u.borrow().as_ref().and_then(|u| u.shared.clone())));
    let mut map: HashMap<Key, Loaded> = HashMap::default();
    let mut files = Vec::new();
    for (_, key) in found {
        if map.contains_key(&key) {
            continue;
        }
        // The library written for an include (`include_units`): compiled with the names it reads.
        let virt = super::super::include_units::spec(&key.0);
        let unit = if inside_unit {
            if super::super::unit_compile::unit_stack_has(&key.0) {
                Err(format!("a unit cannot mount itself: {}", super::super::unit_compile::unit_stack().join(" → ") + " → " + &key.0.file_name().unwrap_or_default().to_string_lossy()))
            } else if super::super::unit_compile::unit_stack_depth() >= 2 {
                Err("a unit mounts a unit that mounts another: two levels of nesting are enough".to_owned())
            } else {
                crate::units::load_shared(&key.0, Some(&key.1), shared.as_ref())
            }
        } else if let Some(v) = &virt {
            crate::units::load_shared(&key.0, Some(&key.1), Some(&v.shared))
        } else {
            crate::units::load_shared(&key.0, Some(&key.1), shared.as_ref())
        };
        if let Ok(f) = super::super::unit_files::unit_files(&key.0) {
            files.extend(f.into_iter().map(|(p, _)| p).filter(|p| !p.to_string_lossy().starts_with("pleamar:") && super::super::include_units::spec(p).is_none()));
        }
        if let Some(v) = &virt {
            files.push(v.real.clone());
        }
        // What it carries (images, shaders, fonts) is watched too (track H).
        if let Ok(u) = &unit {
            files.extend(u.assets.iter().map(|(p, _)| p.clone()));
            // A unit mounting another (7.2): what the inner one is made of is watched too.
            files.extend(u.iface.imports.iter().cloned());
        }
        let decls = interface_of(&key.0);
        map.insert(key, Loaded { unit, decls });
    }
    MOUNTED_FILES.with(|m| {
        let mut m = m.borrow_mut();
        for f in files {
            if !m.contains(&f) {
                m.push(f);
            }
        }
    });
    let before = PRELOADED.with(|p| p.borrow_mut().replace(Arc::new(map)));
    Preload(before)
}

/// What a mount leaves to be done once the rules are compiled (`finish_mounts`).
pub(super) struct Pending {
    slot: usize,
    unit: Arc<UnitProto>,
    name: String,
    row: Option<usize>,
    facts: Vec<(String, FactId)>,
    texts: Vec<(String, TextId)>,
    images: Vec<(String, ImageId)>,
    params: Vec<(String, PropId)>,
    signals: Vec<(u32, u32)>,
    line: usize,
    col: usize,
    /// Where the unit comes from (track H: `LazyBranches::unit_sources`).
    source: Key,
    /// An include made a unit: the host names it reads (`include_units`), each given to it.
    include_shared: Option<SharedHost>,
}

/// One candidate's side of a mount, after `bind`: what it maps at this site.
struct Bound {
    name: String,
    facts: Vec<(String, FactId)>,
    texts: Vec<(String, TextId)>,
    images: Vec<(String, ImageId)>,
    params: Vec<(String, PropId)>,
    signals: Vec<(u32, u32)>,
}

/// What a mount chose holds before `finish_mounts` makes its one slot (`docs/design-units.md` 8).
pub(super) struct Choice {
    pub key: KeyValue,
    pub unit: Arc<UnitProto>,
    pub name: String,
    pub row: Option<usize>,
    pub facts: Vec<(String, FactId)>,
    pub texts: Vec<(String, TextId)>,
    pub images: Vec<(String, ImageId)>,
    pub params: Vec<(String, PropId)>,
    pub signals: Vec<(u32, u32)>,
    pub source: Key,
}

/// What a mount leaves to `finish_mounts`: one instance (`One`) or one slot whose unit a value picks
/// (`Value`).
pub(super) enum Waiting {
    One(Pending),
    Value {
        slot: usize,
        selector: Option<Expr>,
        text_selector: Option<TextId>,
        choices: Vec<Choice>,
        line: usize,
        col: usize,
    },
}

#[derive(Default)]
pub(super) struct Mounts {
    pending: Vec<Waiting>,
    /// Sites read so far: the hidden name of one without `as` (`mount3`).
    sites: usize,
    /// The names given with `as`, each declared once before the scene's body is read
    /// (`declare_mount_interfaces`): the unit it is the interface of.
    named: HashMap<String, Key>,
    /// What the scene shares with the units it mounts (`share "…"`), once its line is read.
    shared: Option<SharedHost>,
    /// A `share` line was read, whether it could be made or not (its error is said there).
    share_said: bool,
}

/// The host's side of `share "…"`: a hidden value per shared name, bound to the host's own.
pub(super) struct SharedHost {
    path: PathBuf,
    line: usize,
    props: Vec<(String, PropId)>,
    facts: Vec<(String, FactId)>,
    texts: Vec<(String, TextId)>,
}

/// A unit's error said where it is, then where it is mounted (`CompileError::with_source`).
pub(crate) const MOUNTED_MARK: &str = "\u{1}mounted\u{1}";

impl<'a> Compiler<'a> {
    pub(super) fn mount(&mut self, n: &'a Node) -> R<()> {
        let w = written(n)?;
        if w.value.is_some() {
            return self.mount_value(n, &w);
        }
        // A unit mounting another (7.2) has said what it cannot carry yet before either pass reads it.
        if UNIT_HOST.with(|u| u.borrow().is_some()) {
            if w.name.is_none() {
                return Err(CompileError::at(n.line, n.col, "a unit mounting another names it (`mount … as NAME`), so its interface is `NAME.x` and it can be swapped alone"));
            }
            if !w.args.is_empty() {
                return Err(CompileError::at(n.line, n.col, "a unit mounted inside a unit takes no parameters yet: its arguments would read the outer instance's own properties"));
            }
            if w.when.is_some() {
                return Err(CompileError::at(n.line, n.col, "a unit mounted inside a unit cannot say `while` yet: it is there while the outer instance is"));
            }
        }
        // Inside a unit being compiled: the inner unit is spliced into the outer one where the mount
        // is written (7.2). Inside any other prototype a mount is not made, as before.
        if self.lazy.in_proto {
            if UNIT_HOST.with(|u| u.borrow().is_some()) {
                return self.mount_inner(n, &w);
            }
            stamp::refuse("it mounts a unit");
            self.last_size = Some((Expr::K(0.0), Expr::K(0.0)));
            return Ok(());
        }
        // A row that mounts a unit is read, not stamped from another row: each has its own instance.
        stamp::refuse("it mounts a unit");
        let key = (unit_path(self.dirs, n, &w.path), w.component.clone());
        let found = PRELOADED.with(|p| p.borrow().clone());
        let Some(loaded) = found.as_ref().and_then(|m| m.get(&key)) else {
            return Err(CompileError::at(n.line, n.col, format!("'{}' was not loaded to be mounted", key.0.display())));
        };
        let unit = match &loaded.unit {
            Ok(u) => u.clone(),
            Err(e) => return Err(CompileError::at(n.line, n.col, format!("{MOUNTED_MARK}{e}"))),
        };
        // An include made a unit (`include_units`): its names are the host's, with no prefix.
        let transparent = w.name.as_deref().is_some_and(|x| x.starts_with(super::super::include_units::AS_PREFIX));
        let include_shared = match (transparent, super::super::include_units::spec(&key.0)) {
            (true, Some(v)) => Some(self.build_shared(n, &v.shared, true)?),
            (true, None) => return Err(CompileError::at(n.line, n.col, "an include's unit is not there to be mounted")),
            _ => None,
        };
        let name = match &w.name {
            Some(x) => x.clone(),
            None => format!("mount{}", self.mounts.sites),
        };
        self.mounts.sites += 1;
        let (when, row) = self.mount_condition(n, w.when)?;
        let b = self.bind(n, &w.args, name, &key, &unit, true)?;
        let slot = self.emit_lazy_slot(n, PENDING, when);
        self.mounts.pending.push(Waiting::One(Pending {
            slot,
            unit,
            name: b.name,
            row,
            facts: b.facts,
            texts: b.texts,
            images: b.images,
            params: b.params,
            signals: b.signals,
            line: n.line,
            col: n.col,
            source: key,
            include_shared,
        }));
        Ok(())
    }

    /// `mount EXPR of { KEY: "…" as NAME … } Component(ARGS) while EXPR` (section 8): one slot whose
    /// unit the value picks per instance, out of candidates that are each compiled alone.
    fn mount_value(&mut self, n: &'a Node, w: &Written<'a>) -> R<()> {
        let value = w.value.as_ref().expect("mount_value is called for a value mount");
        if UNIT_HOST.with(|u| u.borrow().is_some()) {
            return Err(CompileError::at(n.line, n.col, "a unit mounting another cannot be a mount chosen by a value: mount one of its candidates there"));
        }
        if self.lazy.in_proto {
            stamp::refuse("it mounts a unit");
            self.last_size = Some((Expr::K(0.0), Expr::K(0.0)));
            return Ok(());
        }
        stamp::refuse("it mounts a unit");
        let (when, row) = self.mount_condition(n, w.when)?;
        let (selector, text_selector) = self.selector(value.selector, n)?;
        let found = PRELOADED.with(|p| p.borrow().clone());
        let mut choices = Vec::with_capacity(value.candidates.len());
        for c in &value.candidates {
            let key = (unit_path(self.dirs, n, &c.path), c.component.clone());
            let Some(loaded) = found.as_ref().and_then(|m| m.get(&key)) else {
                return Err(CompileError::at(c.line, c.col, format!("'{}' was not loaded to be mounted", key.0.display())));
            };
            let unit = match &loaded.unit {
                Ok(u) => u.clone(),
                // The unit's own error, said for that candidate: it starts with the unit's file.
                Err(e) => return Err(CompileError::at(c.line, c.col, format!("{e}"))),
            };
            let b = self.bind(n, &c.args, c.name.clone(), &key, &unit, false)?;
            choices.push(Choice { key: c.key.clone(), unit, name: b.name, row, facts: b.facts, texts: b.texts, images: b.images, params: b.params, signals: b.signals, source: key });
        }
        let slot = self.emit_lazy_slot(n, PENDING, when);
        self.mounts.pending.push(Waiting::Value { slot, selector, text_selector, choices, line: n.line, col: n.col });
        Ok(())
    }

    /// The value that picks a candidate: a number expression, or a text (a name of the host's, or
    /// words in quotes).
    fn selector(&mut self, tokens: &'a [Token], n: &'a Node) -> R<(Option<Expr>, Option<TextId>)> {
        let at = tokens.first().map_or((n.line, n.col), |t| (t.line, t.col));
        match tokens {
            [Token { kind: TokenKind::Str(s), .. }] if !s.contains('{') => {
                self.copies += 1;
                let t = self.e.live_text(interned(&self.counted("·msel")), s);
                Ok((None, Some(t)))
            }
            [Token { kind: TokenKind::Id(x), .. }] if self.texts.contains_key(&self.global(x)) => Ok((None, Some(self.texts[&self.global(x)]))),
            _ => {
                let mut cur = Cur::new(tokens, at.0, at.1);
                let e = self.expr(&mut cur)?;
                cur.expect_end()?;
                Ok((Some(e), None))
            }
        }
    }

    /// The `while` of a mount (or of a value mount) and its row: what a site is shown while, and
    /// the row it is in (section 3; `inside` below is the pages and panels around it).
    fn mount_condition(&mut self, n: &'a Node, when_tokens: Option<&'a [Token]>) -> R<(Expr, Option<usize>)> {
        let mut when = match when_tokens {
            Some(tokens) => {
                let (l, c) = tokens.first().map_or((n.line, n.col), |t| (t.line, t.col));
                let mut cur = Cur::new(tokens, l, c);
                let e = self.expr(&mut cur)?;
                cur.expect_end()?;
                e.clamp(0.0, 1.0)
            }
            None => Expr::K(1.0),
        };
        let row_idx = self.scopes.iter().rposition(|s| s.row_of.is_some());
        if let Some(r) = row_idx {
            for s in &self.scopes[..=r] {
                if let Some(v) = &s.visible {
                    when = v.clone() * when;
                }
            }
        }
        // And what it is inside of (`show: tab == 0`, a panel shown while it opens): a unit in a
        // hidden page or tab is not made, nor running, while it is hidden. Added after the check
        // of the `while` below, which is the writer's and reads facts only.
        let mut inside: Option<Expr> = None;
        for s in &self.scopes[row_idx.map_or(0, |r| r + 1)..] {
            if let Some(v) = &s.visible {
                inside = Some(match inside {
                    Some(i) => v.clone() * i,
                    None => v.clone(),
                });
            }
        }
        // And the pages it is in (`include "…" while …`): a page's content is not left out of the
        // reading when pages are only put to sleep (`PLEAMAR_LET_GO=rows`), and the unit in a closed
        // page must not be made, nor attached, until the page opens (and is let go, with the usual
        // grace, after it closes). Their condition is the page's, read where its `include` is.
        for open in &self.open_pages {
            let page = self.e.pages[open.k].when.clone();
            inside = Some(match inside {
                Some(i) => page * i,
                None => page,
            });
        }
        let (mut w_ps, mut w_fs) = (Vec::new(), Vec::new());
        when.inputs(&mut w_ps, &mut w_fs);
        if !w_ps.is_empty() || !when.only_inputs() {
            let (l, c) = when_tokens.and_then(|t| t.first()).map_or((n.line, n.col), |t| (t.line, t.col));
            return Err(CompileError::at(l, c, "a mount's `while` reads facts (and its row's record), not properties: it says when the unit is made"));
        }
        let row = row_idx.and_then(|r| self.scopes[r].row_of.as_ref().map(|r| r.k));
        if let Some(i) = inside {
            when = (i.clamp(0.0, 1.0) * when).clamp(0.0, 1.0);
        }
        Ok((when, row))
    }

    /// One candidate's side of a mount: its arguments, the interface names it maps at this site and
    /// its events. `declare` says whether its interface is declared here (a plain mount that is not
    /// named once above) or was declared already (a value candidate, one interface per `as NAME`).
    fn bind(&mut self, n: &'a Node, args: &[(String, &'a [Token], usize, usize)], name: String, key: &Key, unit: &Arc<UnitProto>, declare: bool) -> R<Bound> {
        let iface = &unit.iface;
        let p = &unit.proto;
        let transparent = name.starts_with(super::super::include_units::AS_PREFIX);
        let reads = |list: &[(u32, String)], n: &str| list.iter().any(|(_, x)| x == n);
        let ext_props: Vec<(u32, String)> = p.ext_props.iter().map(|(i, x)| (i.0, x.clone())).collect();
        let ext_texts: Vec<(u32, String)> = p.ext_texts.iter().map(|(i, x)| (i.0, x.clone())).collect();
        let mut params: Vec<(String, PropId)> = Vec::new();
        let mut texts: Vec<(String, TextId)> = Vec::new();
        for (arg, tokens, l, c) in args {
            if !iface.params.iter().any(|q| &q.name == arg) {
                let has: Vec<&str> = iface.params.iter().map(|q| q.name.as_str()).collect();
                let hint = closest_match(arg, iface.params.iter().map(|q| &q.name)).map_or(String::new(), |m| format!(" Did you mean '{m}'?"));
                return Err(CompileError::at(*l, *c, format!(
                    "'{}' has no parameter '{arg}': it has {}.{hint}",
                    iface.component,
                    if has.is_empty() { "none".to_owned() } else { has.join(", ") }
                )));
            }
            let at = tokens.first().map_or((*l, *c), |t| (t.line, t.col));
            if reads(&ext_texts, &format!("param.{arg}")) {
                let t = match tokens {
                    [Token { kind: TokenKind::Str(s), .. }] if !s.contains('{') => {
                        self.copies += 1;
                        self.e.live_text(interned(&self.counted("·mtext")), s)
                    }
                    [Token { kind: TokenKind::Id(x), .. }] if self.texts.contains_key(&self.global(x)) => self.texts[&self.global(x)],
                    _ => return Err(CompileError::at(at.0, at.1, format!("'{arg}' is a text: give it words in quotes (with no `{{…}}`), or the name of a text"))),
                };
                texts.push((arg.clone(), t));
                continue;
            }
            let mut cur = Cur::new(tokens, at.0, at.1);
            let colour = ["r", "g", "b"].iter().any(|k| reads(&ext_props, &format!("param.{arg}.{k}")));
            if colour {
                let rgb = self.ecolor(&mut cur)?;
                cur.expect_end()?;
                for (k, e) in ["r", "g", "b"].iter().zip(rgb) {
                    let q = self.bound_arg(e);
                    params.push((format!("{arg}.{k}"), q));
                }
            } else {
                let e = self.expr(&mut cur)?;
                cur.expect_end()?;
                let q = self.bound_arg(e);
                params.push((arg.clone(), q));
            }
        }
        // Parameters not given: their default, if they have one; else they are asked for.
        for q in &iface.params {
            if args.iter().any(|(a, ..)| a == &q.name) {
                continue;
            }
            let read_number = reads(&ext_props, &format!("param.{}", q.name));
            let read_other = reads(&ext_texts, &format!("param.{}", q.name)) || ["r", "g", "b"].iter().any(|k| reads(&ext_props, &format!("param.{}.{k}", q.name)));
            match q.default {
                Some(v) if read_number => {
                    self.copies += 1;
                    let id = self.e.prop_with(interned(&self.counted("·marg")), v, Spring::INSTANT);
                    params.push((q.name.clone(), id));
                }
                _ if !read_number && !read_other => {}
                _ => {
                    return Err(CompileError::at(n.line, n.col, format!(
                        "'{}' needs '{}': give it (`{}({}: …)`){}",
                        iface.component,
                        q.name,
                        iface.component,
                        q.name,
                        if read_other { "; a text or a colour has no default a mounted unit can take yet" } else { "" }
                    )));
                }
            }
        }

        // Its interface: one named with `as` was declared once before the body
        // (`declare_mount_interfaces`); a plain mount without one declares it here.
        let declared = match self.mounts.named.get(&name) {
            Some(k) if k == key => true,
            Some(k) => {
                return Err(CompileError::at(n.line, n.col, format!("'{name}' is already the name of a mount of '{}' ({}): one name is one unit's interface", k.1, k.0.display())));
            }
            None => false,
        };
        if declare {
            let loaded = PRELOADED.with(|p| p.borrow().clone());
            let decls = loaded.as_ref().and_then(|m| m.get(key)).map(|l| l.decls.clone()).unwrap_or_default();
            for d in decls.iter().filter(|d| !declared || is_event(d)) {
                let mut node = d.clone();
                let bare = word(node.head.get(1)).unwrap_or_default().to_owned();
                if declared && !self.in_row() && self.signals.contains_key(&self.global(&format!("{name}.{bare}"))) {
                    continue;
                }
                node.head[1].kind = TokenKind::Id(format!("{name}.{bare}"));
                relocate(&mut node, n.line, n.col);
                let node: &'a Node = self.generated.alloc(node);
                let mut no_clips = 0;
                let class = std::mem::take(&mut self.current_class);
                let r = self.statement(node, &mut no_clips);
                self.current_class = class;
                r.map_err(|f| CompileError::at(n.line, n.col, format!("the interface of '{}' cannot be declared here as '{name}': {}", iface.component, f.message)))?;
            }
        }
        let iname = if transparent { String::new() } else { name.clone() };
        let mut facts = Vec::new();
        for (_, x) in &p.ext_facts {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&f) = self.facts.get(&self.iface_host(&iname, bare)) {
                    facts.push((bare.to_owned(), f));
                }
            }
        }
        for (_, x) in &p.ext_texts {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&t) = self.texts.get(&self.iface_host(&iname, bare)) {
                    texts.push((bare.to_owned(), t));
                }
            }
        }
        // Its interface's pictures (a model's `image` fields): the host's of its name.
        let mut images = Vec::new();
        for (_, x) in &p.ext_images {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&i) = self.images.get(&self.iface_host(&iname, bare)) {
                    images.push((bare.to_owned(), i));
                }
            }
        }
        // Its events: its interface's under its name; any other, the host's of that name.
        let mut signals = Vec::new();
        for (s, x) in &unit.ext_signals {
            let host = match x.strip_prefix("iface.") {
                Some(bare) => self.signals.get(&self.iface_host(&iname, bare)).copied(),
                None => Some(match self.signals.get(x) {
                    Some(&h) => h,
                    None => {
                        let h = self.e.signal(interned(x));
                        self.signals.insert(x.clone(), h);
                        h
                    }
                }),
            };
            match host {
                Some(h) => signals.push((*s, h.0)),
                None => return Err(CompileError::at(n.line, n.col, format!("the event '{x}' of '{}' has no place in the host", iface.component))),
            }
        }
        signals.sort_unstable();
        Ok(Bound { name, facts, texts, images, params, signals })
    }

    /// A mount inside a unit being compiled (`docs/design-units.md` 7.2): the inner unit's proto is
    /// spliced into the outer one where this is written (`unit_compile`), its interface declared
    /// under its name (`NAME.x`). It keeps where its instructions go and the properties that hold
    /// its size in the outer prototype.
    fn mount_inner(&mut self, n: &'a Node, w: &Written<'a>) -> R<()> {
        let Some(name) = &w.name else {
            return Err(CompileError::at(n.line, n.col, "a unit mounting another names it (`mount … as NAME`), so its interface is `NAME.x` and it can be swapped alone"));
        };
        if !w.args.is_empty() {
            return Err(CompileError::at(n.line, n.col, "a unit mounted inside a unit takes no parameters yet: its arguments would read the outer instance's own properties"));
        }
        if w.when.is_some() {
            return Err(CompileError::at(n.line, n.col, "a unit mounted inside a unit cannot say `while` yet: it is there while the outer instance is"));
        }
        // (The unit's component is itself drawn as a row of the host written for it: that one is
        // not the inner unit's.)
        let host_row = super::super::unit_compile::row_names().1;
        if self.scopes.iter().filter_map(|s| s.row_of.as_ref()).any(|r| r.model != host_row) {
            return Err(CompileError::at(n.line, n.col, "a unit mounted inside another cannot be inside a `for` of the inner one yet"));
        }
        let key = (unit_path(self.dirs, n, &w.path), w.component.clone());
        let found = PRELOADED.with(|p| p.borrow().clone());
        let Some(loaded) = found.as_ref().and_then(|m| m.get(&key)) else {
            return Err(CompileError::at(n.line, n.col, format!("'{}' was not loaded to be mounted", key.0.display())));
        };
        let unit = match &loaded.unit {
            Ok(u) => u.clone(),
            Err(e) => return Err(CompileError::at(n.line, n.col, format!("{MOUNTED_MARK}{e}"))),
        };
        if unit.proto.ext_props.iter().any(|(_, x)| x.starts_with("param.")) {
            return Err(CompileError::at(n.line, n.col, format!("'{}' reads a parameter, and a unit mounted inside a unit cannot give it one yet", unit.iface.component)));
        }
        if !unit.proto.zblocks.is_empty() {
            return Err(CompileError::at(n.line, n.col, format!("'{}' has a `z:` group, and a unit mounted inside a unit cannot carry one yet", unit.iface.component)));
        }
        // Two properties in the outer prototype for the inner unit's measured size.
        self.copies += 1;
        let size_w = self.e.prop_with(interned(&self.counted("·mibw")), 0.0, Spring::INSTANT);
        self.copies += 1;
        let size_h = self.e.prop_with(interned(&self.counted("·mibh")), 0.0, Spring::INSTANT);
        let at_instr = self.e.instrs.len() - self.lazy.proto_at_instrs;
        INNER_DRAFTS.with(|d| d.borrow_mut().push(InnerDraft {
            unit,
            path: key.0,
            name: name.clone(),
            at_instr,
            size_w: (size_w.0 as usize - self.lazy.proto_at_props) as u32,
            size_h: (size_h.0 as usize - self.lazy.proto_at_props) as u32,
            line: n.line,
            col: n.col,
        }));
        self.last_size = Some((size_w.e(), size_h.e()));
        Ok(())
    }

    /// The logics of the libraries the unit imports (7.2): each as a plugin of its own, `NAME__LIB`,
    /// run once per mount name, with its library's declarations as its boundary. Approved as an
    /// imported library's is (by its `.luau` file).
    fn mount_imported_logics(&mut self, iface: &crate::units::UnitIface, name: &str, line: usize, col: usize) {
        for l in &iface.imported_logics {
            let plugin = format!("{name}__{}", l.library);
            if self.e.plugins.iter().any(|p| p.name == plugin) {
                continue;
            }
            let at = (line, col);
            for t in &l.texts {
                let v = l.text_values.iter().find(|(n, _)| n == t).map(|(_, v)| v.clone()).unwrap_or_default();
                let head = vec![
                    Token { kind: TokenKind::Id("text".to_owned()), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Id(format!("{plugin}.{t}")), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Sym("="), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Str(v), line: at.0, col: at.1 },
                ];
                self.declare_synth(head, at);
            }
            for f in &l.facts {
                let v = l.fact_values.iter().find(|(n, _)| n == f).map(|(_, v)| *v).unwrap_or_default();
                let head = vec![
                    Token { kind: TokenKind::Id("fact".to_owned()), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Id(format!("{plugin}.{f}")), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Sym("="), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Num(v), line: at.0, col: at.1 },
                ];
                self.declare_synth(head, at);
            }
            for e in &l.events {
                let head = vec![
                    Token { kind: TokenKind::Id("event".to_owned()), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Id(format!("{plugin}.{e}")), line: at.0, col: at.1 },
                    Token { kind: TokenKind::Sym("->"), line: at.0, col: at.1 },
                ];
                self.declare_synth(head, at);
            }
            self.e.plugins.push(crate::scene::Plugin { name: plugin, logic: l.logic.clone(), permissions: l.permissions.clone(), brought: false, mounted: true });
        }
    }

    fn declare_synth(&mut self, head: Vec<Token>, at: (usize, usize)) {
        let node: &'a Node = self.generated.alloc(Node { head, body: None, line: at.0, col: at.1 });
        let mut no_clips = 0;
        let class = std::mem::take(&mut self.current_class);
        let _ = self.statement(node, &mut no_clips);
        self.current_class = class;
    }

    /// A mount's `while`, for the layout it is a child of: there (taking room, with its gap) only
    /// while it holds, as a child with `show:`.
    pub(super) fn mount_while(&self, n: &Node) -> R<Option<Expr>> {
        if !is_mount(n) {
            return Ok(None);
        }
        let Some(tokens) = written(n)?.when else { return Ok(None) };
        let (l, c) = tokens.first().map_or((n.line, n.col), |t| (t.line, t.col));
        let mut cur = Cur::new(tokens, l, c);
        let e = self.expr(&mut cur)?;
        cur.expect_end()?;
        Ok(Some(e))
    }

    /// The host's name of the instance `name`'s interface name `bare` (`count`, `items.3.v`): as
    /// declared here, in a row with its row's mark (`Pc.items#r0.3.v`).
    fn iface_host(&self, name: &str, bare: &str) -> String {
        let whole = if name.is_empty() { bare.to_owned() } else { format!("{name}.{bare}") };
        let known = |g: &str| self.facts.contains_key(g) || self.texts.contains_key(g) || self.signals.contains_key(g) || self.images.contains_key(g);
        let g = self.global(&whole);
        if known(&g) {
            return g;
        }
        // A model's record: the model as declared, then the rest.
        let mut until = whole.len();
        while let Some(k) = whole[..until].rfind('.') {
            until = k;
            if until <= name.len() {
                break;
            }
            let base = self.global(&whole[..until]);
            let g = format!("{base}{}", &whole[until..]);
            if known(&g) {
                return g;
            }
        }
        g
    }

    /// Before the scene's body is read: the interface of every mount named with `as`, declared once
    /// in the host as `NAME.title`, `NAME.count`…: the mounts that say the same name (also every
    /// row of a `for`) are one interface, and it can be read above the mount.
    pub(super) fn declare_mount_interfaces(&mut self, body: &'a [Entry]) {
        let found = PRELOADED.with(|p| p.borrow().clone());
        let Some(found) = found else { return };
        // `(the mount, its name, its key, whether it is a candidate of a value mount)`. A candidate
        // has its event declared once here too: one interface per `as NAME`, every row's instance
        // reaching the same `NAME.event` (section 8).
        let mut sites: Vec<(&'a Node, String, Key, bool)> = Vec::new();
        fn walk<'t>(entries: &'t [Entry], dirs: &[PathBuf], out: &mut Vec<(&'t Node, String, Key, bool)>) {
            for e in entries {
                let Entry::Node(n) = e else { continue };
                if is_mount(n) {
                    if let Ok(w) = written(n) {
                        match &w.value {
                            Some(v) => {
                                for c in &v.candidates {
                                    out.push((n, c.name.clone(), (unit_path(dirs, n, &c.path), c.component.clone()), true));
                                }
                            }
                            None => {
                                if let Some(name) = &w.name {
                                    out.push((n, name.clone(), (unit_path(dirs, n, &w.path), w.component.clone()), false));
                                }
                            }
                        }
                    }
                }
                // A value mount's body is its candidate list, not a place where mounts are written.
                if !is_value_mount(n) {
                    if let Some(b) = &n.body {
                        walk(b, dirs, out);
                    }
                }
            }
        }
        walk(body, self.dirs, &mut sites);
        for (n, name, key, value) in sites {
            if let Some(had) = self.mounts.named.get(&name) {
                if *had != key {
                    self.push_error(CompileError::at(n.line, n.col, format!("'{name}' is already the name of a mount of '{}' ({}): one name is one unit's interface", had.1, had.0.display())));
                }
                continue;
            }
            let Some(loaded) = found.get(&key) else { continue };
            self.mounts.named.insert(name.clone(), key.clone());
            let component = key.1.clone();
            let unit = UNIT_HOST.with(|u| u.borrow().is_some());
            for d in loaded.decls.iter().filter(|d| value || !is_event(d) || unit) {
                let mut node = d.clone();
                let bare = word(node.head.get(1)).unwrap_or_default().to_owned();
                node.head[1].kind = TokenKind::Id(format!("{name}.{bare}"));
                relocate(&mut node, n.line, n.col);
                let node: &'a Node = self.generated.alloc(node);
                let mut no_clips = 0;
                let class = std::mem::take(&mut self.current_class);
                let r = self.statement(node, &mut no_clips);
                self.current_class = class;
                if let Err(f) = r {
                    self.push_error(CompileError::at(n.line, n.col, format!("the interface of '{component}' cannot be declared here as '{name}': {}", f.message)));
                }
            }
        }
    }

    /// `share "shared.plm"`: the names the file lists, each bound to the scene's own of that name
    /// (a colour: its four channels; a number: a hidden property; a bool: the fact; a text: the
    /// text), given to every unit the scene mounts (`finish_mounts`).
    pub(super) fn share(&mut self, n: &'a Node) -> R<()> {
        const SAY: &str = "a scene shares with the units it mounts as `share \"shared.plm\"` (the file lists the names: `shared { colour card · number bw · bool dark }`)";
        let Some(TokenKind::Str(written)) = n.head.get(1).map(|t| &t.kind) else {
            return Err(CompileError::at(n.line, n.col, format!("after `share` goes the shared file, in quotes: {SAY}")));
        };
        if n.head.len() != 2 || n.body.is_some() {
            return Err(CompileError::at(n.line, n.col, format!("`share` takes one file and nothing else: {SAY}")));
        }
        if !self.scopes.iter().all(|e| e.suffix.starts_with("#screen")) {
            return Err(CompileError::at(n.line, n.col, "`share` is said at the scene's level, not inside a component, a `for` or a `repeat`"));
        }
        let path = unit_path(self.dirs, n, written);
        self.mounts.share_said = true;
        if let Some(sh) = &self.mounts.shared {
            if sh.path == path {
                return Ok(());
            }
            let before = self.files.get(sh.line / super::super::PER_FILE).map_or(String::new(), |f| format!("{f}:{}", sh.line % super::super::PER_FILE));
            return Err(CompileError::at(n.line, n.col, format!("this scene already shares '{}' ({before}): a scene shares one file", sh.path.display())));
        }
        let shared = crate::units::read_shared(&path).map_err(|e| CompileError::at(n.line, n.col, format!("'{written}' cannot be shared: {e}")))?;
        let host = self.build_shared(n, &shared, false)?;
        self.mounts.shared = Some(host);
        Ok(())
    }

    /// The host's side of a shared file: each name it lists bound to the scene's own. `direct`: a name
    /// that is a `prop` of the scene is given as it is, not through a copy bound to it (an include made
    /// a unit writes the props it reads, and the host's code reads what it writes).
    fn build_shared(&mut self, n: &'a Node, shared: &Shared, direct: bool) -> R<SharedHost> {
        let mut host = SharedHost { path: shared.path.clone(), line: n.line, props: Vec::new(), facts: Vec::new(), texts: Vec::new() };
        let at = |m: String| CompileError::at(n.line, n.col, m);
        for (name, kind) in &shared.names {
            let token = [Token { kind: TokenKind::Id(name.clone()), line: n.line, col: n.col }];
            let is_colour = self.colors.contains_key(&self.colored(name)) || self.scopes.iter().any(|e| e.colors.contains_key(name));
            let g = self.global(name);
            let what = || {
                if is_colour {
                    "a colour"
                } else if self.texts.contains_key(&g) {
                    "a text"
                } else if self.facts.contains_key(&g) {
                    "a fact"
                } else {
                    "a number"
                }
            };
            let file = shared.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match kind {
                SharedKind::Colour => {
                    if !is_colour {
                        let has = Cur::new(&token, n.line, n.col);
                        let known = self.expr(&mut { has }).is_ok() || self.texts.contains_key(&g);
                        return Err(at(if known {
                            format!("'{name}' is a colour in {file}, and here it is {}: share it as what it is, or make the scene's '{name}' a colour (`let {name} = #…`)", what())
                        } else {
                            format!("'{name}' is shared ({file}) as a colour, and this scene has none called so: give it one (`let {name} = #…`)")
                        }));
                    }
                    let mut cur = Cur::new(&token, n.line, n.col);
                    let rgb = self.ecolor(&mut cur)?;
                    let alpha = self.take_alpha();
                    for (c, e) in ["r", "g", "b", "a"].iter().zip(rgb.into_iter().chain([alpha])) {
                        let q = self.bound_arg(e);
                        host.props.push((format!("{name}.{c}"), q));
                    }
                }
                SharedKind::Number => {
                    if is_colour || self.texts.contains_key(&g) {
                        return Err(at(format!("'{name}' is a number in {file}, and here it is {}: share it as what it is", what())));
                    }
                    if direct {
                        if let Some(&p) = self.props.get(&g) {
                            host.props.push((name.clone(), p));
                            continue;
                        }
                    }
                    let mut cur = Cur::new(&token, n.line, n.col);
                    let e = self.expr(&mut cur).map_err(|_| at(format!("'{name}' is shared ({file}) as a number, and this scene has none called so: give it one (a `let`, `prop` or `fact {name}`)")))?;
                    let q = self.bound_arg(e);
                    host.props.push((name.clone(), q));
                }
                SharedKind::Bool => {
                    let f = match self.facts.get(&g) {
                        Some(&f) => f,
                        None => {
                            let mut cur = Cur::new(&token, n.line, n.col);
                            match self.expr(&mut cur) {
                                Ok(Expr::H(f)) => f,
                                Ok(_) => return Err(at(format!("'{name}' is a yes/no in {file}: the scene shares it from a `fact {name}`, and here it is {}", what()))),
                                Err(_) => return Err(at(format!("'{name}' is shared ({file}) as a yes/no, and this scene has none called so: give it one (`fact {name} = 0`)"))),
                            }
                        }
                    };
                    host.facts.push((name.clone(), f));
                }
                SharedKind::Text => match self.texts.get(&g) {
                    Some(&t) => host.texts.push((name.clone(), t)),
                    None => {
                        let known = is_colour || self.facts.contains_key(&g) || self.expr(&mut Cur::new(&token, n.line, n.col)).is_ok();
                        return Err(at(if known {
                            format!("'{name}' is a text in {file}, and here it is {}: share it as what it is", what())
                        } else {
                            format!("'{name}' is shared ({file}) as a text, and this scene has none called so: give it one (`text {name} = \"…\"`)")
                        }));
                    }
                },
            }
        }
        Ok(host)
    }

    /// A hidden property of the host, bound to an argument's expression.
    fn bound_arg(&mut self, e: Expr) -> PropId {
        self.copies += 1;
        let q = self.e.prop_with(interned(&self.counted("·marg")), e.constant().unwrap_or(0.0), Spring::INSTANT);
        if e.constant().is_none() {
            self.e.behaviors.push(Behavior::Bind { prop: q, to: e });
        }
        q
    }

    /// Once the rules are compiled and the scene's sizes noted (`finish_lazy_slots_after_rules`):
    /// each mount's placeholder made the unit's instance, in its place.
    pub(super) fn finish_mounts(&mut self) {
        for w in std::mem::take(&mut self.mounts.pending) {
            match w {
                Waiting::One(m) => {
                    let placeholder = &self.e.lazy.slots[m.slot];
                    let mut site = Site::of_slot(placeholder, m.name.clone());
                    site.row = m.row;
                    site.facts = m.facts;
                    site.texts = m.texts;
                    site.images = m.images;
                    site.params = m.params;
                    if !self.shared_for(&mut site, &m.unit, m.include_shared.as_ref(), m.line, m.col) {
                        continue;
                    }
                    match crate::units::add_instance(&mut self.e, &m.unit, site) {
                        Ok(_) => {
                            let mut made = self.e.lazy.slots.pop().unwrap();
                            made.row_signals = m.signals.clone();
                            self.e.lazy.slots[m.slot] = made;
                            self.note_unit(&m.unit, &m.name, &m.source, m.line, m.col);
                        }
                        Err(e) => self.push_error(CompileError::at(m.line, m.col, format!("'{}' cannot be mounted here: {e}", m.unit.iface.component))),
                    }
                }
                Waiting::Value { slot, selector, text_selector, choices, line, col } => {
                    let placeholder = self.e.lazy.slots[slot].clone();
                    let mut made = Vec::with_capacity(choices.len());
                    let mut notes = Vec::with_capacity(choices.len());
                    for c in choices {
                        let mut site = Site::of_slot(&placeholder, c.name.clone());
                        site.row = c.row;
                        site.facts = c.facts;
                        site.texts = c.texts;
                        site.images = c.images;
                        site.params = c.params;
                        if !self.shared_for(&mut site, &c.unit, None, line, col) {
                            continue;
                        }
                        notes.push((c.unit.clone(), c.name.clone(), c.source.clone(), c.signals.clone()));
                        made.push(crate::units::ValueChoice { key: c.key, unit: c.unit, site });
                    }
                    if made.is_empty() {
                        continue;
                    }
                    match crate::units::add_value_instance(&mut self.e, slot, selector.clone(), text_selector, made) {
                        Ok(()) => {
                            // Each candidate's own events are in its `SlotChoice`
                            // (`row_signals`), and its logic is one per `as NAME`.
                            for (unit, name, source, _signals) in notes {
                                self.note_unit(&unit, &name, &source, line, col);
                            }
                        }
                        Err(e) => self.push_error(CompileError::at(line, col, format!("this mount chosen by a value cannot be made: {e}"))),
                    }
                }
            }
        }
    }

    /// What the host shares, if the unit reads any of it: gives it to `site`, or says why not.
    fn shared_for(&mut self, site: &mut Site, unit: &UnitProto, include_shared: Option<&SharedHost>, line: usize, col: usize) -> bool {
        let p = &unit.proto;
        let reads_shared = p.ext_props.iter().map(|x| &x.1).chain(p.ext_facts.iter().map(|x| &x.1)).chain(p.ext_texts.iter().map(|x| &x.1)).find(|x| x.starts_with("shared."));
        let Some(x) = reads_shared else { return true };
        let bare = x["shared.".len()..].split('.').next().unwrap_or_default();
        match include_shared.or(self.mounts.shared.as_ref()) {
            Some(sh) => {
                site.shared_props = sh.props.clone();
                site.shared_facts = sh.facts.clone();
                site.shared_texts = sh.texts.clone();
                true
            }
            None if self.mounts.share_said => false,
            None => {
                self.push_error(CompileError::at(line, col, format!("'{}' reads '{bare}', a name its host shares, and this scene shares nothing: say `share \"…\"` at the top of the scene, with a shared file that has '{bare}'", unit.iface.component)));
                false
            }
        }
    }

    /// Notes that a unit is mounted by the scene (hot reload) and its logic, one per `as NAME`.
    fn note_unit(&mut self, unit: &Arc<UnitProto>, name: &str, source: &Key, line: usize, col: usize) {
        let source = crate::units::UnitSource { key: unit.key, path: source.0.clone(), component: source.1.clone(), shared: self.mounts.shared.as_ref().map(|sh| sh.path.clone()) };
        if !self.e.lazy.unit_sources.contains(&source) {
            self.e.lazy.unit_sources.push(source);
        }
        if let Some(logic) = &unit.iface.logic {
            if !self.e.plugins.iter().any(|p| p.name == name) {
                self.e.plugins.push(crate::scene::Plugin { name: name.to_owned(), logic: logic.clone(), permissions: unit.iface.permissions.clone(), brought: false, mounted: true });
            }
        }
        self.mount_imported_logics(&unit.iface, name, line, col);
    }
}

/// Whether an interface declaration is an `event` (declared per instance, at its mount).
fn is_event(d: &Node) -> bool {
    matches!(d.head.first().map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "event")
}

/// A unit's declaration declared in the host: said at the mount.
fn relocate(n: &mut Node, line: usize, col: usize) {
    n.line = line;
    n.col = col;
    for t in &mut n.head {
        t.line = line;
        t.col = col;
    }
    for e in n.body.iter_mut().flatten() {
        match e {
            Entry::Node(x) => relocate(x, line, col),
            Entry::Prop { value, line: l, col: c, .. } => {
                *l = line;
                *c = col;
                for t in value {
                    t.line = line;
                    t.col = col;
                }
            }
        }
    }
}
