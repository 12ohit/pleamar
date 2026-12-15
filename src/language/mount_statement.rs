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
use crate::units::{DeferredUnit, UnitIface, KeyValue, Shared, SharedKind, Site, UnitProto};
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
        Some("as") => {
            let (component, _, when, name) = tail(h, 3, node, Some(defaults.0), false)?;
            (component, defaults.1.to_vec(), when, name)
        }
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
        let mut numbers = std::collections::HashSet::new();
        let mut texts = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for c in &candidates {
            let unique = match &c.key {
                KeyValue::Number(n) => numbers.insert(if *n == 0.0 { 0 } else { n.to_bits() }),
                KeyValue::Text(s) => texts.insert(s),
            };
            if !unique {
                return Err(CompileError::at(c.line, c.col, "two candidates have the same value: one value picks one unit"));
            }
            if !names.insert(&c.name) {
                return Err(CompileError::at(c.line, c.col, format!("two candidates are named '{}': one name is one unit's interface", c.name)));
            }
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
    unit: Result<Arc<MountUnit>, String>,
    decls: Vec<Node>,
}

struct MountUnit {
    iface: UnitIface,
    eager: Option<Arc<UnitProto>>,
    deferred: Option<DeferredUnit>,
}

type Key = (PathBuf, String);

thread_local! {
    static PRELOADED: RefCell<Option<Arc<HashMap<Key, Loaded>>>> = const { RefCell::new(None) };
    /// The files of the units the last compilation mounted: what the scene is made of too (watched,
    /// and part of the scene cache's check). Taken by `mounted_files`.
    static MOUNTED_FILES: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// The units mounted inside a unit being compiled, as sites of its own (`UnitProto::nested`).
    /// Taken by `unit_compile`.
    static INNER_UNITS: RefCell<Vec<(PathBuf, Arc<UnitProto>)>> = const { RefCell::new(Vec::new()) };
}

/// The units mounted inside the unit compiled last, as sites (`UnitProto::nested`): each once.
pub(crate) fn take_inner_units() -> Vec<(PathBuf, Arc<UnitProto>)> {
    INNER_UNITS.with(|d| std::mem::take(&mut *d.borrow_mut()))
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
    interface_decls(&entries)
}

fn library(entries: &[Entry]) -> Option<&Node> {
    entries.iter().find_map(|e| match e {
        Entry::Node(n) if word(n.head.first()) == Some("library") => Some(n),
        _ => None,
    })
}

/// The models a file's `for`s walk with a `key` (`for r in rows key r.id` → `("rows", "id")`), by the
/// names written: a unit declares them keyed (`UnitHost::model_keys`), and so does its host's interface.
pub(crate) fn keyed_fors(entries: &[Entry]) -> Vec<(String, String)> {
    fn walk(entries: &[Entry], out: &mut Vec<(String, String)>) {
        for e in entries {
            let Entry::Node(n) = e else { continue };
            let h = &n.head;
            if word(h.first()) == Some("for") && word(h.get(2)) == Some("in")
                && let (Some(var), Some(model)) = (word(h.get(1)), word(h.get(3)))
                && let Some(k) = h.iter().position(|t| word(Some(t)) == Some("key"))
                && let Some(field) = word(h.get(k + 1)).and_then(|f| f.strip_prefix(&format!("{var}.")))
                && !out.iter().any(|(m, _)| m == model)
            {
                out.push((model.to_owned(), field.to_owned()));
            }
            if let Some(b) = &n.body {
                walk(b, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(entries, &mut out);
    out
}

/// A library's interface declarations, a model its `for`s walk with a key written with it (`key id`).
fn interface_decls(entries: &[Entry]) -> Vec<Node> {
    let keys = keyed_fors(entries);
    interface_nodes(entries)
        .map(|n| {
            let mut n = n.clone();
            if word(n.head.first()) == Some("model")
                && !n.head.iter().any(|t| word(Some(t)) == Some("key"))
                && let Some((_, f)) = keys.iter().find(|(m, _)| Some(m.as_str()) == word(n.head.get(1)))
            {
                let (line, col) = n.head.last().map_or((n.line, n.col), |t| (t.line, t.col));
                n.head.push(Token { kind: TokenKind::Id("key".into()), line, col });
                n.head.push(Token { kind: TokenKind::Id(f.clone()), line, col });
            }
            n
        })
        .collect()
}

fn interface_nodes(entries: &[Entry]) -> impl Iterator<Item = &Node> {
    library(entries).and_then(|n| n.body.as_deref()).unwrap_or_default().iter().filter_map(|e| match e {
        Entry::Node(n) if matches!(word(n.head.first()), Some("text" | "fact" | "model" | "event"))
            && word(n.head.get(1)).is_some() => Some(n),
        _ => None,
    })
}

fn permissions(entries: &[Entry]) -> R<Permissions> {
    let mut result = Permissions::default();
    for entry in library(entries).and_then(|n| n.body.as_deref()).unwrap_or_default() {
        if let Entry::Node(n) = entry && word(n.head.first()) == Some("permissions") {
            apply_permissions(&mut result, read_permissions(n)?, n);
        }
    }
    Ok(result)
}

pub(crate) fn deferred_source(path: &Path, component: &str, shared: Option<PathBuf>) -> DeferredUnit {
    read_interface(path, component, shared).0
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound(deserialize = "'de: 'static"))]
struct CachedInterface {
    source: DeferredUnit,
    iface: UnitIface,
    decls: Vec<Node>,
    noted: super::super::inputs::Noted,
}

/// Use a separate format version because these are syntax and paths without engine-specific ids.
const INTERFACE_FORMAT: u64 = 2;

fn read_interface(path: &Path, component: &str, shared: Option<PathBuf>) -> (DeferredUnit, UnitIface, Vec<Node>) {
    use super::super::inputs;
    let entry = crate::scene_cache::dir().map(|dir| {
        let context = format!("{path:?} {component:?} {shared:?} {:?}", super::super::libs::command_line_dirs());
        let hash = crate::scene_cache::quick_hash(INTERFACE_FORMAT, context.as_bytes());
        dir.join("units").join(format!("{hash:016x}.iface"))
    });
    if let Some(entry) = &entry
        && let Ok(bytes) = std::fs::read(entry)
        && let Some((header, body)) = bytes.split_at_checked(16)
        && header[..8] == INTERFACE_FORMAT.to_le_bytes()
        && header[8..] == crate::scene_cache::quick_hash(0, body).to_le_bytes()
        && let Ok(cached) = crate::scene_disk::from_bytes::<CachedInterface>(body)
        && cached.source.path == path && cached.source.component == component && cached.source.shared == shared
        && cached.noted.same_now()
    {
        inputs::note_inputs(cached.noted.inputs);
        return (cached.source, cached.iface, cached.decls);
    }
    let ((source, iface, decls), noted) = inputs::noting(|| parse_interface(path, component, shared));
    if source.error.is_none()
        && let Some(entry) = entry
        && let Some(dir) = entry.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let cached = CachedInterface { source: source.clone(), iface: iface.clone(), decls: decls.clone(), noted: noted.clone() };
        if let Ok(body) = crate::scene_disk::to_bytes(&cached) {
            use std::io::Write;
            static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let serial = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let tmp = entry.with_extension(format!("iface-{}-{serial}.part", std::process::id()));
            if let Ok(mut file) = std::fs::OpenOptions::new().create_new(true).write(true).open(&tmp) {
                let written = file.write_all(&INTERFACE_FORMAT.to_le_bytes())
                    .and_then(|_| file.write_all(&crate::scene_cache::quick_hash(0, &body).to_le_bytes()))
                    .and_then(|_| file.write_all(&body));
                drop(file);
                if written.is_err() || std::fs::rename(&tmp, &entry).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                } else if serial % 64 == 0 {
                    crate::units::cache::UnitCache::global().evict(dir, &entry);
                }
            }
        }
    }
    inputs::note_inputs(noted.inputs);
    (source, iface, decls)
}

/// A parse-only interface. The declarations are emitted by the host's normal passes, so typed
/// facts, model fields and initial values are available before the unit has a drawing.
fn parse_interface(path: &Path, component: &str, shared: Option<PathBuf>) -> (DeferredUnit, UnitIface, Vec<Node>) {
    use super::super::{inputs, tokens, tree, unit_compile, unit_files};

    let mut source = DeferredUnit {
        path: path.to_owned(), component: component.to_owned(), shared,
        files: vec![path.to_owned()], logic: Vec::new(), interface: 0, error: None,
    };
    let mut iface = UnitIface { component: component.to_owned(), ..Default::default() };
    let mut decls = Vec::new();
    let mut imported_decls = Vec::new();
    let read = (|| {
        let written = inputs::read_to_string(path).map_err(|e| format!("{}:1:1: cannot read the unit: {e}", path.display()))?;
        let parse = |file: &Path, text: &str| {
            let at = |e: CompileError| e.with_source(&[(file.to_owned(), text.to_owned())]);
            let tokens = tokens::tokenize(text).map_err(at)?;
            tree::parse(&tokens).map_err(at)
        };
        let shell = component_shell(&written);
        let tokens = tokens::tokenize(&shell).map_err(|e| e.with_source(&[(path.to_owned(), written.clone())]))?;
        let entries = super::super::check_version(tree::parse(&tokens).map_err(|e| e.with_source(&[(path.to_owned(), written.clone())]))?)
            .map_err(|e| e.with_source(&[(path.to_owned(), written.clone())]))?;
        decls.extend(interface_decls(&entries));
        nested_interface_in(path, &entries, &mut decls, 0);
        let logic = path.with_extension("luau");
        source.files.push(logic.clone());
        iface.logic = inputs::is_file(&logic).then_some(logic);
        iface.permissions = permissions(&entries).map_err(|e| e.with_source(&[(path.to_owned(), written.clone())]))?;
        iface.params = unit_compile::interface_params(path, &entries, &written, component)?;
        for node in &decls {
            let n = word(node.head.get(1)).unwrap_or_default().to_owned();
            match word(node.head.first()) {
                Some("text") => iface.texts.push(n),
                Some("fact") => iface.facts.push(n),
                Some("model") => iface.models.push(n),
                Some("event") => iface.events.push(n),
                _ => {}
            }
        }
        for nested in unit_files::mounts_in(path, &entries) {
            source.files.push(nested.clone());
            if let Ok(files) = unit_files::unit_files(&nested) {
                source.files.extend(files.into_iter().map(|(p, _)| p));
            }
        }
        let modules = if written.contains("import") || written.contains("include") {
            unit_files::interface_files(path, written, entries)?
        } else {
            Vec::new()
        };
        for (file, text) in modules.into_iter().skip(1) {
            if file.to_string_lossy().starts_with("pleamar:") {
                continue;
            }
            source.files.push(file.clone());
            let logic = file.with_extension("luau");
            source.files.push(logic.clone());
            if inputs::is_file(&logic) {
                let entries = parse(&file, &text)?;
                let name = library(&entries).and_then(|n| word(n.head.get(1))).unwrap_or_default();
                let permissions = permissions(&entries).map_err(|e| e.with_source(&[(file.clone(), text.clone())]))?;
                iface.imported_logics.push(crate::units::ImportedLogic {
                    library: name.to_owned(), logic, permissions, ..Default::default()
                });
                imported_decls.push((name.to_owned(), interface_decls(&entries)));
            }
        }
        Ok(())
    })();
    source.error = read.err();
    source.logic.extend(iface.logic.iter().map(|p| (String::new(), p.clone())));
    source.logic.extend(iface.imported_logics.iter().map(|l| (format!("__{}", l.library), l.logic.clone())));
    source.files.retain(|p| !p.to_string_lossy().starts_with("pleamar:"));
    source.files.sort();
    source.files.dedup();
    for d in decls.iter_mut().chain(imported_decls.iter_mut().flat_map(|(_, d)| d)) {
        relocate(d, 1, 1);
    }
    // Compare the declarations the host consumes, including types and defaults inside model blocks.
    // Its paths from the unit's folder: a scene kept apart from its folder (`scene_cache`) and read
    // in another has the same interface there.
    let mut fingerprint = format!("{iface:?}{decls:?}{imported_decls:?}");
    if let Some(dir) = path.parent().map(|d| d.to_string_lossy().into_owned()).filter(|d| d.len() > 1) {
        fingerprint = fingerprint.replace(&dir, "<unit>");
    }
    source.interface = crate::scene_cache::quick_hash(0, fingerprint.as_bytes());
    for (name, nodes) in imported_decls {
        // Imported logic has a separate plugin prefix (NAME__LIB), like the eager mount.
        for mut d in nodes {
            let bare = word(d.head.get(1)).unwrap_or_default();
            d.head[1].kind = TokenKind::Id(format!("·{name}.{bare}"));
            decls.push(d);
        }
    }
    (source, iface, decls)
}

/// Skip drawing bodies while looking for an interface. Nested mounts and includes
/// still need the ordinary tree to discover the interfaces and files they bring.
fn component_shell(source: &str) -> std::borrow::Cow<'_, str> {
    if source.contains("mount") || source.contains("include") || !source.contains("component") {
        return source.into();
    }
    let bytes = source.as_bytes();
    let mut shell = Vec::new();
    let (mut depth, mut at, mut copied) = (0usize, 0usize, 0usize);
    let mut component = false;
    let mut in_drawing = false;
    let mut head = true;
    while let Some(&c) = bytes.get(at) {
        match c {
            b'"' => {
                // Same escape and newline rules as the tokenizer.
                at += 1;
                while let Some(&ch) = bytes.get(at) {
                    if ch == b'\n' || ch == b'"' {
                        break;
                    }
                    at += if ch == b'\\' && matches!(bytes.get(at + 1), Some(b'"' | b'\\')) { 2 } else { 1 };
                }
                if bytes.get(at) != Some(&b'"') {
                    continue;
                }
                head = false;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while bytes.get(at).is_some_and(|c| *c != b'\n') {
                    at += 1;
                }
                continue;
            }
            b'{' => {
                depth += 1;
                if depth == 2 && component {
                    shell.extend_from_slice(&bytes[copied..=at]);
                    in_drawing = true;
                }
                component = false;
                head = true;
            }
            b'}' => {
                if depth == 2 && in_drawing {
                    copied = at;
                    in_drawing = false;
                }
                depth = depth.saturating_sub(1);
                head = true;
            }
            b'\n' => {
                if in_drawing {
                    shell.push(b'\n');
                }
                head = true;
            }
            b';' => head = true,
            c if !c.is_ascii_whitespace() => {
                if depth == 1 && head && bytes[at..].starts_with(b"component")
                    && bytes.get(at + "component".len()).is_some_and(u8::is_ascii_whitespace)
                {
                    component = true;
                }
                head = false;
            }
            _ => {}
        }
        at += 1;
    }
    if in_drawing {
        // The worker will diagnose the unclosed drawing. Keep declarations
        // above it readable so the host can still open.
        shell.extend_from_slice(b"\n}\n}\n");
    } else {
        if copied == 0 {
            return source.into();
        }
        shell.extend_from_slice(&bytes[copied..]);
        if depth == 1 {
            shell.extend_from_slice(b"\n}\n");
        }
    }
    String::from_utf8(shell).expect("component boundaries are ASCII").into()
}

/// The interface declarations of the units mounted inside `path`, named `NAME.x`.
fn nested_interface(path: &Path, out: &mut Vec<Node>, depth: usize) {
    if depth >= 2 {
        return;
    }
    let Ok(source) = super::super::inputs::read_to_string(path) else { return };
    let Ok(tokens) = super::super::tokens::tokenize(&source) else { return };
    let Ok(entries) = super::super::tree::parse(&tokens) else { return };
    nested_interface_in(path, &entries, out, depth);
}

fn nested_interface_in(path: &Path, entries: &[Entry], out: &mut Vec<Node>, depth: usize) {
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
    walk(path, entries, out, depth);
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

/// The `translations` blocks of a scene's body (its own and its libraries'), as the compiler reads
/// them (`read_translations`): each language once, in the order first met. One it cannot read is
/// left to the compiler to say.
pub(crate) fn translations_in(tree: &[Entry]) -> crate::scene::Translations {
    let body = tree.iter().find_map(|e| match e {
        Entry::Node(n) if matches!(n.head.first().map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "scene") => n.body.as_deref(),
        _ => None,
    });
    let mut out: crate::scene::Translations = Vec::new();
    for e in body.unwrap_or(tree) {
        let Entry::Node(n) = e else { continue };
        let (Some(TokenKind::Id(w)), Some(TokenKind::Id(code))) = (n.head.first().map(|t| &t.kind), n.head.get(1).map(|t| &t.kind)) else { continue };
        if w != "translations" || code == "en" {
            continue;
        }
        let k = match out.iter().position(|(c, _)| c == code) {
            Some(k) => k,
            None => {
                out.push((code.clone(), Default::default()));
                out.len() - 1
            }
        };
        for p in n.body.as_deref().unwrap_or(&[]) {
            if let Entry::Node(m) = p
                && let [a, b, c] = m.head.as_slice()
                && let (TokenKind::Str(a), TokenKind::Sym("="), TokenKind::Str(c)) = (&a.kind, &b.kind, &c.kind)
            {
                out[k].1.insert(a.clone(), c.clone());
            }
        }
    }
    out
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
    // The scene's translations reach the units it mounts (a unit's own inner ones, the outer scene's).
    let translations = if inside_unit { crate::units::host_translations() } else { Some(Arc::new(translations_in(tree))) };
    crate::units::with_host_translations(translations, || for (_, key) in found {
        if map.contains_key(&key) {
            continue;
        }
        // The library written for an include (`include_units`): compiled with the names it reads.
        let virt = super::super::include_units::spec(&key.0);
        let eager = inside_unit || virt.is_some() || crate::units::CHECK_MOUNTS.load(std::sync::atomic::Ordering::Relaxed);
        if !eager {
            let (deferred, iface, decls) = read_interface(&key.0, &key.1, shared_at.clone());
            files.extend(deferred.files.iter().cloned());
            let unit = Ok(Arc::new(MountUnit { iface, deferred: Some(deferred), eager: None }));
            map.insert(key, Loaded { unit, decls });
            continue;
        }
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
        let unit = unit.map(|eager| Arc::new(MountUnit { iface: eager.iface.clone(), eager: Some(eager), deferred: None }));
        map.insert(key, Loaded { unit, decls });
    });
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
    unit: Arc<MountUnit>,
    bound: Bound,
    row: Option<usize>,
    line: usize,
    col: usize,
    source: Key,
    include_shared: Option<SharedHost>,
}

struct Bound {
    name: String,
    bindings: crate::units::mount::Bindings,
    signals: Vec<(u32, u32)>,
}

pub(super) struct Choice {
    key: KeyValue,
    unit: Arc<MountUnit>,
    bound: Bound,
    row: Option<usize>,
    source: Key,
}

/// What a mount leaves to `finish_mounts`: one instance (`One`) or one slot whose unit a value picks
/// (`Value`).
pub(super) enum Waiting {
    One(Pending),
    Value {
        slot: usize,
        selector: Option<Expr>,
        text_selector: Option<TextId>,
        choices: Option<Vec<Choice>>,
        choice_set: Option<(usize, usize)>,
        line: usize,
        col: usize,
    },
}

#[derive(Default)]
pub(super) struct Mounts<'a> {
    written: HashMap<*const Node, Rc<Written<'a>>>,
    pub(super) pending: Vec<Waiting>,
    pub(super) row_events: HashMap<(usize, usize, u32), SignalId>,
    /// Sites read so far: the hidden name of one without `as` (`mount3`).
    sites: usize,
    /// The names given with `as`, each declared once before the scene's body is read
    /// (`declare_mount_interfaces`): the unit it is the interface of.
    named: HashMap<String, Key>,
    /// What the scene shares with the units it mounts (`share "…"`), once its line is read.
    shared: Option<SharedHost>,
    /// A `share` line was read, whether it could be made or not (its error is said there).
    share_said: bool,
    deferred_sources: HashMap<Key, u32>,
    deferred_bindings: HashMap<crate::units::mount::Bindings, u32>,
    deferred_plugins: std::collections::HashSet<String>,
    seen_choice_sets: std::collections::HashSet<(usize, usize)>,
    choice_sets: HashMap<(usize, usize), u32>,


}

/// The host's side of `share "…"`: a hidden value per shared name, bound to the host's own.
pub(super) struct SharedHost {
    path: PathBuf,
    line: usize,
    props: Vec<(String, PropId)>,
    facts: Vec<(String, FactId)>,
    texts: Vec<(String, TextId)>,
    /// Track C: its images and events; a model's records are among the facts, texts and images.
    images: Vec<(String, ImageId)>,
    signals: Vec<(String, SignalId)>,
}

/// A shared model's declaration (`model items max 8 { name: text · v: number }`): its rows, and
/// each field's name with whether it is a text (or an image) or a fact (`None`: a list inside).
fn shared_model(decl: &str) -> Option<(usize, Vec<(String, Option<bool>)>)> {
    let tokens = super::super::tokens::tokenize(decl).ok()?;
    let entries = super::super::tree::parse(&tokens).ok()?;
    let Some(Entry::Node(m)) = entries.first() else { return None };
    let rows = match m.head.get(3).map(|t| &t.kind) {
        Some(TokenKind::Num(v)) => *v as usize,
        _ => 16,
    };
    let fields = m.body.as_deref().unwrap_or(&[]).iter().filter_map(|e| match e {
        Entry::Prop { name, value, .. } => Some((name.clone(), Some(matches!(value.first().map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "text" || w == "image")))),
        Entry::Node(x) => word(x.head.get(1)).map(|w| (w.to_owned(), None)),
    }).collect();
    Some((rows, fields))
}

/// An event's values as written in a declaration (`event moved(x, y)`).
fn shared_event_fields(decl: &str) -> Vec<String> {
    let Some(open) = decl.find('(') else { return Vec::new() };
    decl[open + 1..].trim_end().trim_end_matches(')').split(',').map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect()
}

/// A unit's error said where it is, then where it is mounted (`CompileError::with_source`).
pub(crate) const MOUNTED_MARK: &str = "\u{1}mounted\u{1}";

impl<'a> Compiler<'a> {
    fn written_mount(&mut self, n: &'a Node) -> R<Rc<Written<'a>>> {
        let key = n as *const Node;
        if let Some(parsed) = self.mounts.written.get(&key) {
            return Ok(parsed.clone());
        }
        let parsed = Rc::new(written(n)?);
        self.mounts.written.insert(key, parsed.clone());
        Ok(parsed)
    }

    pub(super) fn mount(&mut self, n: &'a Node) -> R<()> {
        let w = self.written_mount(n)?;
        if w.value.is_some() {
            return self.mount_value(n, &w);
        }
        // A unit mounting another (7.2) names it: its interface is `NAME.x` in the outer one.
        let in_unit = UNIT_HOST.with(|u| u.borrow().is_some());
        if in_unit && w.name.is_none() {
            return Err(CompileError::at(n.line, n.col, "a unit mounting another names it (`mount … as NAME`), so its interface is `NAME.x` and it can be swapped alone"));
        }
        // Inside a unit being compiled the mount is a site of the unit's own (`UnitProto::nested`),
        // made when an instance of it is. Inside any other prototype a mount is not made, as before.
        if self.lazy.in_proto && !self.lazy.row_proto && !in_unit {
            stamp::refuse("it mounts a unit");
            self.last_size = Some((Expr::K(0.0), Expr::K(0.0)));
            return Ok(());
        }
        // A row that mounts a unit is read, not stamped from another row: each has its own instance.
        if !self.lazy.row_proto && !(in_unit && self.lazy.in_proto) { stamp::refuse("it mounts a unit"); }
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
        let (when, row) = self.mount_condition(n, w.when, &w.args)?;
        let row = row.filter(|_| !self.in_unit_host_row());
        let b = self.bind(n, &w.args, name, &key, &unit, true)?;
        let slot = self.emit_lazy_slot(n, PENDING, when);
        self.mounts.pending.push(Waiting::One(Pending {
            slot,
            unit,
            bound: b,
            row,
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
        let in_unit = UNIT_HOST.with(|u| u.borrow().is_some());
        if self.lazy.in_proto && !self.lazy.row_proto && !in_unit {
            stamp::refuse("it mounts a unit");
            self.last_size = Some((Expr::K(0.0), Expr::K(0.0)));
            return Ok(());
        }
        if !self.lazy.row_proto && !(in_unit && self.lazy.in_proto) { stamp::refuse("it mounts a unit"); }
        let (when, row) = self.mount_condition(n, w.when, &w.args)?;
        let row = row.filter(|_| !self.in_unit_host_row());
        let (selector, text_selector) = self.selector(value.selector, n)?;
        let found = PRELOADED.with(|p| p.borrow().clone());
        // A value mount with no row-specific arguments uses the same candidate table in
        // every row. Each row still owns its selector, geometry and selected instance.
        let choice_set = (!self.in_row() && !crate::units::CHECK_MOUNTS.load(std::sync::atomic::Ordering::Relaxed)
            && value.candidates.iter().all(|c| c.args.is_empty())).then_some((n.line, n.col));
        if let Some(at) = choice_set && !self.mounts.seen_choice_sets.insert(at) {
            let slot = self.emit_lazy_slot(n, PENDING, when);
            self.mounts.pending.push(Waiting::Value { slot, selector, text_selector, choices: None, choice_set, line: n.line, col: n.col });
            return Ok(());
        }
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
            choices.push(Choice { key: c.key.clone(), unit, bound: b, row, source: key });
        }
        let slot = self.emit_lazy_slot(n, PENDING, when);
        // The row collects the selector's inputs before mounts are finished.
        self.e.lazy.slots[slot].selector = selector.clone();
        self.e.lazy.slots[slot].text_selector = text_selector;
        self.mounts.pending.push(Waiting::Value { slot, selector, text_selector, choices: Some(choices), choice_set, line: n.line, col: n.col });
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
    /// A mount's `while`, read in the host. A word of it the host does not know that is one of the
    /// mount's arguments is that argument's expression: `mount "c.plm" Card(n: m.count) while n > 0`.
    fn mount_while_expr(&mut self, n: &'a Node, tokens: &[Token], args: &[(String, &'a [Token], usize, usize)]) -> R<Expr> {
        let (l, c) = tokens.first().map_or((n.line, n.col), |t| (t.line, t.col));
        let read = |o: &mut Self, tokens: &[Token]| -> R<Expr> {
            let mut cur = Cur::new(tokens, l, c);
            let e = o.expr(&mut cur)?;
            cur.expect_end()?;
            Ok(e)
        };
        let first = read(self, tokens);
        let named = |t: &Token| matches!(&t.kind, TokenKind::Id(w) if args.iter().any(|a| a.0 == *w));
        if first.is_ok() || !tokens.iter().any(named) {
            return first;
        }
        let mut given = Vec::with_capacity(tokens.len() + 8);
        for t in tokens {
            match args.iter().find(|a| matches!(&t.kind, TokenKind::Id(w) if a.0 == *w)) {
                Some(a) => {
                    given.push(Token { kind: TokenKind::Sym("("), line: t.line, col: t.col });
                    given.extend(a.1.iter().cloned());
                    given.push(Token { kind: TokenKind::Sym(")"), line: t.line, col: t.col });
                }
                None => given.push(t.clone()),
            }
        }
        read(self, &given).or(first)
    }

    fn mount_condition(&mut self, n: &'a Node, when_tokens: Option<&'a [Token]>, args: &[(String, &'a [Token], usize, usize)]) -> R<(Expr, Option<usize>)> {
        let mut when = match when_tokens {
            Some(tokens) => self.mount_while_expr(n, tokens, args)?.clamp(0.0, 1.0),
            None => Expr::K(1.0),
        };
        let row_idx = self.scopes.iter().rposition(|s| s.row_of.is_some());
        // Inside a unit being compiled, the record of the row written for it (`unit__rows`) is the
        // outer instance's presence: its sites are made with the instance, so it is not theirs to read.
        let host_row: Vec<FactId> = match UNIT_HOST.with(|u| u.borrow().is_some()) {
            true => {
                let rows = format!("{}.", super::super::unit_compile::row_names().1);
                self.facts.iter().filter(|(k, _)| k.starts_with(&rows)).map(|(_, f)| *f).collect()
            }
            false => Vec::new(),
        };
        let theirs = |v: &Expr| host_row.is_empty() || !v.reads(|f| host_row.contains(&f));
        if let Some(r) = row_idx {
            for s in &self.scopes[..=r] {
                if let Some(v) = s.visible.as_ref().filter(|v| theirs(v)) {
                    when = v.clone() * when;
                }
            }
        }
        // And what it is inside of (`show: tab == 0`, a panel shown while it opens): a unit in a
        // hidden page or tab is not made, nor running, while it is hidden. Added after the check
        // of the `while` below, which is the writer's and reads facts only.
        let mut inside: Option<Expr> = None;
        for s in &self.scopes[row_idx.map_or(0, |r| r + 1)..] {
            if let Some(v) = s.visible.as_ref().filter(|v| theirs(v)) {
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
    fn bind(&mut self, n: &'a Node, args: &[(String, &'a [Token], usize, usize)], name: String, key: &Key, unit: &MountUnit, declare: bool) -> R<Bound> {
        let iface = &unit.iface;
        let eager = unit.eager.as_deref();
        let transparent = name.starts_with(super::super::include_units::AS_PREFIX);
        let reads = |list: &[(u32, String)], n: &str| list.iter().any(|(_, x)| x == n);
        let ext_props: Vec<(u32, String)> = eager.into_iter().flat_map(|u| &u.proto.ext_props).map(|(i, x)| (i.0, x.clone())).collect();
        let ext_texts: Vec<(u32, String)> = eager.into_iter().flat_map(|u| &u.proto.ext_texts).map(|(i, x)| (i.0, x.clone())).collect();
        let mut params: Vec<(String, PropId)> = Vec::new();
        let mut texts: Vec<(String, TextId)> = Vec::new();
        let mut images = Vec::new();
        for (arg, tokens, l, c) in args {
            let Some(param) = iface.params.iter().find(|q| &q.name == arg) else {
                if unit.deferred.as_ref().is_some_and(|s| s.error.is_some()) {
                    continue;
                }
                let has: Vec<&str> = iface.params.iter().map(|q| q.name.as_str()).collect();
                let hint = closest_match(arg, iface.params.iter().map(|q| &q.name)).map_or(String::new(), |m| format!(" Did you mean '{m}'?"));
                return Err(CompileError::at(*l, *c, format!(
                    "'{}' has no parameter '{arg}': it has {}.{hint}",
                    iface.component,
                    if has.is_empty() { "none".to_owned() } else { has.join(", ") }
                )));
            };
            let at = tokens.first().map_or((*l, *c), |t| (t.line, t.col));
            if param.kind == "image" {
                let [Token { kind: TokenKind::Id(x), .. }] = tokens else {
                    return Err(CompileError::at(at.0, at.1, format!("'{arg}' needs the name of an image")));
                };
                let Some(&image) = self.images.get(&self.global(x)) else {
                    return Err(CompileError::at(at.0, at.1, format!("there is nothing called '{x}' (an image)")));
                };
                images.push((arg.clone(), image));
                continue;
            }
            if param.kind == "text" {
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
            let colour = param.kind == "color";
            if colour {
                let rgb = self.ecolor(&mut cur)?;
                cur.expect_end()?;
                let alpha = self.last_alpha.borrow().clone();
                for (k, e) in ["r", "g", "b", "a"].into_iter().zip(rgb.into_iter().chain([alpha])) {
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
            if q.color.is_some() || q.text.is_some() {
                if let Some(value) = q.color {
                    for (channel, v) in ["r", "g", "b", "a"].into_iter().zip(value) {
                        let id = self.bound_arg(Expr::K(v));
                        params.push((format!("{}.{channel}", q.name), id));
                    }
                }
                if let Some(v) = &q.text {
                    self.copies += 1;
                    let id = self.e.live_text(interned(&self.counted("·mtext")), v);
                    texts.push((q.name.clone(), id));
                }
                continue;
            }
            let read_number = (eager.is_none() && q.kind == "number" && q.default.is_some()) || reads(&ext_props, &format!("param.{}", q.name));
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
                        if read_other { "; alternatively, give it a default in the component declaration" } else { "" }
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
                if declared && !self.in_row() && self.signals.contains_key(&self.global(&interface_name(&name, &bare))) {
                    continue;
                }
                node.head[1].kind = TokenKind::Id(interface_name(&name, &bare));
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
        let mut named_signals = Vec::new();
        if eager.is_none() {
            for bare in &iface.facts {
                if let Some(&id) = self.facts.get(&self.iface_host(&iname, bare)) {
                    facts.push((bare.clone(), id));
                }
            }
            for bare in &iface.texts {
                if let Some(&id) = self.texts.get(&self.iface_host(&iname, bare)) {
                    texts.push((bare.clone(), id));
                }
            }
            for bare in &iface.events {
                if let Some(&id) = self.signals.get(&self.iface_host(&iname, bare)) {
                    named_signals.push((bare.clone(), id));
                }
            }
            for model in &iface.models {
                let prefix = format!("{model}.");
                let host = format!("{}.", self.global(&format!("{iname}.{model}")));
                for (n, &id) in self.facts.iter() {
                    if let Some(field) = n.strip_prefix(&host) {
                        facts.push((format!("{prefix}{field}"), id));
                    }
                }
                for (n, &id) in self.texts.iter() {
                    if let Some(field) = n.strip_prefix(&host) {
                        texts.push((format!("{prefix}{field}"), id));
                    }
                }
                for (n, &id) in self.images.iter() {
                    if let Some(field) = n.strip_prefix(&host) {
                        images.push((format!("{prefix}{field}"), id));
                    }
                }
            }
            facts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            texts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            images.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        }
        for (_, x) in eager.into_iter().flat_map(|u| &u.proto.ext_facts) {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&f) = self.facts.get(&self.iface_host(&iname, bare)) {
                    facts.push((bare.to_owned(), f));
                }
            }
        }
        for (_, x) in eager.into_iter().flat_map(|u| &u.proto.ext_texts) {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&t) = self.texts.get(&self.iface_host(&iname, bare)) {
                    texts.push((bare.to_owned(), t));
                }
            }
        }
        // Its interface's pictures (a model's `image` fields): the host's of its name.
        for (_, x) in eager.into_iter().flat_map(|u| &u.proto.ext_images) {
            if let Some(bare) = x.strip_prefix("iface.") {
                if let Some(&i) = self.images.get(&self.iface_host(&iname, bare)) {
                    images.push((bare.to_owned(), i));
                }
            }
        }
        // Its events: its interface's under its name; any other, the host's of that name.
        let mut signals = Vec::new();
        for (s, x) in eager.into_iter().flat_map(|u| &u.ext_signals) {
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
        // A value mount has one public interface, but a handler inside its row
        // hears only that copy. The public event still reaches the host and logic.
        if !declare && let Some(row) = self.scopes.iter().rev().find_map(|s| s.row_of.as_ref()) {
            for (_, id) in &mut named_signals {
                let key = (row.site, row.k, id.0);
                let name = self.e.signals[id.0 as usize].0;
                let local = *self.mounts.row_events.entry(key).or_insert_with(|| {
                    let local = self.e.signal(interned(&format!("{name}#{}{}", row.var, row.k)));
                    self.e.lazy.public_events.insert(local.0, *id);
                    local
                });
                *id = local;
            }
        }
        if self.lazy.row_proto || (self.lazy.in_proto && UNIT_HOST.with(|u| u.borrow().is_some())) {
            self.lazy.mount_texts.extend(texts.iter().map(|(_, t)| t.0));
            self.lazy.mount_images.extend(images.iter().map(|(_, i)| i.0));
        }
        Ok(Bound { name, bindings: crate::units::mount::Bindings { facts, texts, images, params, signals: named_signals }, signals })
    }

    /// Whether the innermost row around here is the one the host written for a unit draws its
    /// component in (`unit_compile`): a mount there is in no row of the unit's own.
    fn in_unit_host_row(&self) -> bool {
        UNIT_HOST.with(|u| u.borrow().is_some()) && self.scopes.iter().rev().find_map(|s| s.row_of.as_ref()).is_some_and(|r| r.model == super::super::unit_compile::row_names().1)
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
            self.e.plugins.push(crate::scene::Plugin { name: plugin, logic: l.logic.clone(), permissions: l.permissions.clone(), brought: false, mounted: true, deferred: false });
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
    pub(super) fn mount_while(&mut self, n: &'a Node) -> R<Option<Expr>> {
        if !is_mount(n) {
            return Ok(None);
        }
        let w = self.written_mount(n)?;
        let Some(tokens) = w.when else { return Ok(None) };
        self.mount_while_expr(n, tokens, &w.args).map(Some)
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
                node.head[1].kind = TokenKind::Id(interface_name(&name, &bare));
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
        let mut host = SharedHost { path: shared.path.clone(), line: n.line, props: Vec::new(), facts: Vec::new(), texts: Vec::new(), images: Vec::new(), signals: Vec::new() };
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
                SharedKind::Image => match self.images.get(&g) {
                    Some(&i) => host.images.push((name.clone(), i)),
                    None => return Err(at(format!("'{name}' is shared ({file}) as an image, and this scene has none called so: give it one (`image {name} = file \"…\"`, or `= from path` for one a text says)"))),
                },
                SharedKind::Fact => match self.facts.get(&g) {
                    Some(&f) => host.facts.push((name.clone(), f)),
                    None => return Err(at(format!("'{name}' is shared ({file}) as a fact the units may set, and this scene has no `fact {name}`{}", if self.props.contains_key(&g) || is_colour { format!(": here it is {}", what()) } else { String::new() }))),
                },
                SharedKind::Prop => match self.props.get(&g) {
                    Some(&p) => host.props.push((name.clone(), p)),
                    None => return Err(at(format!("'{name}' is shared ({file}) as a property the units may move, and this scene has no `prop {name}` (a `let` is worked out, not moved: share it as a `number`)"))),
                },
                SharedKind::Event => {
                    let Some(&s) = self.signals.get(&g) else {
                        return Err(at(format!("'{name}' is shared ({file}) as an event, and this scene has none called so: give it one (`event {name}`)")));
                    };
                    let said = shared_event_fields(shared.decl(name).unwrap_or(""));
                    let has: Vec<String> = self.event_fields.get(&g).map(|f| f.iter().map(|x| x.to_string()).collect()).unwrap_or_default();
                    if said != has {
                        return Err(at(format!("'{name}' carries ({}) in this scene, and {file} says ({}): the same values, in the same order", has.join(", "), said.join(", "))));
                    }
                    host.signals.push((name.clone(), s));
                }
                SharedKind::Model => {
                    let Some(&rows) = self.models.get(&g) else {
                        return Err(at(format!("'{name}' is shared ({file}) as a model, and this scene has none called so: give it one, as the shared file writes it")));
                    };
                    let (want, fields) = shared_model(shared.decl(name).unwrap_or("")).unwrap_or_default();
                    if want != rows {
                        return Err(at(format!("'{name}' has {rows} rows in this scene, and {want} in {file}: the same `max` in both")));
                    }
                    for (f, text) in &fields {
                        let whole = format!("{g}.0.{f}");
                        let fits = match text {
                            Some(true) => self.texts.contains_key(&whole),
                            Some(false) => self.facts.contains_key(&whole),
                            None => self.facts.contains_key(&format!("{whole}.count")),
                        };
                        if !fits {
                            return Err(at(format!("'{name}' of {file} has the field '{f}' (a {}), and this scene's model has no such field: the same fields in both", match text { Some(true) => "text", Some(false) => "number", None => "list" })));
                        }
                    }
                    // Every record's field and the counts, under the shared name.
                    let prefix = format!("{g}.");
                    let under = |n: &str| n.strip_prefix(prefix.as_str()).map(|rest| format!("{name}.{rest}"));
                    host.facts.extend(self.facts.iter().filter_map(|(n, &id)| under(n).map(|x| (x, id))));
                    host.texts.extend(self.texts.iter().filter_map(|(n, &id)| under(n).map(|x| (x, id))));
                    host.images.extend(self.images.iter().filter_map(|(n, &id)| under(n).map(|x| (x, id))));
                }
            }
        }
        // Sorted by name: an instance looks each one up by halves (`units::mount::shared_id`).
        host.props.sort_by(|a, b| a.0.cmp(&b.0));
        host.facts.sort_by(|a, b| a.0.cmp(&b.0));
        host.texts.sort_by(|a, b| a.0.cmp(&b.0));
        host.images.sort_by(|a, b| a.0.cmp(&b.0));
        host.signals.sort_by(|a, b| a.0.cmp(&b.0));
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
        if let Some(shared) = &self.mounts.shared {
            self.e.lazy.deferred_shared = crate::units::mount::Bindings {
                facts: shared.facts.clone(), texts: shared.texts.clone(), params: shared.props.clone(),
                images: shared.images.clone(), signals: shared.signals.clone(),
            };
        }
        // `time`, the scene's clock, is made only when the scene names it: a unit (or a library it
        // imports) may read it where the file that mounts it does not, as a unit's face that sways.
        let reads_time = |u: &UnitProto| u.proto.ext_props.iter().any(|(_, n)| n == "time");
        let wants_time = self.mounts.pending.iter().any(|w| match w {
            Waiting::One(m) => m.unit.eager.as_deref().is_some_and(reads_time),
            Waiting::Value { choices, .. } => choices.iter().flatten().any(|c| c.unit.eager.as_deref().is_some_and(reads_time)),
        });
        if wants_time && !self.props.contains_key("time") {
            // Made after the scene was read: what the scene is "as read" grows with it, so the units'
            // instances still go into a scene as read.
            let l = &self.e.lazy;
            let as_read = (self.e.props.len(), self.e.behaviors.len()) == (l.base_props, l.base_behaviors);
            self.time_prop();
            if as_read {
                self.e.lazy.base_props = self.e.props.len();
                self.e.lazy.base_behaviors = self.e.behaviors.len();
            }
        }
        for waiting in std::mem::take(&mut self.mounts.pending) {
            match waiting {
                Waiting::One(m) => {
                    let name = m.bound.name.clone();
                    if let Some(unit) = &m.unit.eager {
                        let signals = m.bound.signals.clone();
                        let mut site = m.bound.site(&self.e.lazy.slots[m.slot], m.row);
                        if !self.shared_for(&mut site, unit, m.include_shared.as_ref(), m.line, m.col) {
                            continue;
                        }
                        match crate::units::add_instance(&mut self.e, unit, site) {
                            Ok(_) => {
                                let mut made = self.e.lazy.slots.pop().unwrap();
                                made.row_signals = signals;
                                self.e.lazy.slots[m.slot] = made;
                                self.note_unit(unit, &name, &m.source, m.line, m.col);
                            }
                            Err(e) => self.push_error(CompileError::at(m.line, m.col, format!("'{}' cannot be mounted here: {e}", unit.iface.component))),
                        }
                    } else {
                        let deferred = self.defer_mount(&m.unit, &m.source, &name, m.bound.bindings);
                        let slot = &mut self.e.lazy.slots[m.slot];
                        slot.instance = Some(Box::new(crate::lazy::InstanceOf { unit: crate::units::UnitKey([0; 2]), name, row: m.row }));
                        slot.deferred = Some(deferred);
                    }
                }
                Waiting::Value { slot, selector, text_selector, choices, choice_set, line, col } => {
                    let Some(choices) = choices else {
                        let slot = &mut self.e.lazy.slots[slot];
                        slot.selector = selector;
                        slot.text_selector = text_selector;
                        slot.choice_set = choice_set.and_then(|at| self.mounts.choice_sets.get(&at).copied());
                        continue;
                    };
                    if choices.first().is_some_and(|c| c.unit.deferred.is_some()) {
                        let choices = choices.into_iter().map(|c| {
                            let name = c.bound.name;
                            let deferred = self.defer_mount(&c.unit, &c.source, &name, c.bound.bindings);
                            crate::lazy::SlotChoice {
                                key: c.key, name, row: c.row, deferred: Some(deferred),
                                unit: crate::units::UnitKey([0; 2]), proto: PENDING,
                                row_facts: Vec::new(), row_texts: Vec::new(), row_props: Vec::new(),
                                row_images: Vec::new(), row_signals: Vec::new(),
                            }
                        }).collect();
                        let slot = &mut self.e.lazy.slots[slot];
                        slot.selector = selector;
                        slot.text_selector = text_selector;
                        if let Some(at) = choice_set {
                            let set = self.e.lazy.choice_sets.len() as u32;
                            self.e.lazy.choice_sets.push(choices);
                            self.mounts.choice_sets.insert(at, set);
                            slot.choice_set = Some(set);
                        } else {
                            slot.choices = choices;
                        }
                    } else {
                        let mut made = Vec::with_capacity(choices.len());
                        for c in choices {
                            let unit = c.unit.eager.as_ref().expect("full check loads all candidates");
                            let mut site = c.bound.site(&self.e.lazy.slots[slot], c.row);
                            if self.shared_for(&mut site, unit, None, line, col) {
                                self.note_unit(unit, &site.name, &c.source, line, col);
                                made.push(crate::units::ValueChoice { key: c.key, unit: unit.clone(), site });
                            }
                        }
                        if !made.is_empty()
                            && let Err(e) = crate::units::add_value_instance(&mut self.e, slot, selector, text_selector, made)
                        {
                            self.push_error(CompileError::at(line, col, format!("this mount chosen by a value cannot be made: {e}")));
                        }
                    }
                }
            }
        }
    }

    fn defer_mount(&mut self, unit: &MountUnit, key: &Key, name: &str, bindings: crate::units::mount::Bindings) -> crate::units::mount::DeferredMount {
        let source = if let Some(&i) = self.mounts.deferred_sources.get(key) {
            i
        } else {
            let i = self.e.lazy.deferred_units.len() as u32;
            self.e.lazy.deferred_units.push(unit.deferred.as_ref().unwrap().clone());
            self.mounts.deferred_sources.insert(key.clone(), i);
            i
        };
        let bindings = if let Some(&i) = self.mounts.deferred_bindings.get(&bindings) {
            i
        } else {
            let i = self.e.lazy.deferred_bindings.len() as u32;
            self.e.lazy.deferred_bindings.push(bindings.clone());
            self.mounts.deferred_bindings.insert(bindings, i);
            i
        };
        if (unit.iface.logic.is_some() || !unit.iface.imported_logics.is_empty())
            && self.mounts.deferred_plugins.insert(name.to_owned())
        {
            for (name, logic, permissions) in unit.iface.logic.iter().map(|logic| (name.to_owned(), logic, &unit.iface.permissions))
                .chain(unit.iface.imported_logics.iter().map(|l| (format!("{name}__{}", l.library), &l.logic, &l.permissions)))
            {
                if !self.e.plugins.iter().any(|p| p.name == name) {
                    self.e.plugins.push(Plugin { name, logic: logic.clone(), permissions: permissions.clone(), brought: false, mounted: true, deferred: true });
                }
            }
        }
        crate::units::mount::DeferredMount { source, bindings }
    }

    /// What the host shares, if the unit reads any of it: gives it to `site`, or says why not.
    fn shared_for(&mut self, site: &mut Site, unit: &UnitProto, include_shared: Option<&SharedHost>, line: usize, col: usize) -> bool {
        let p = &unit.proto;
        let ext = p.ext_props.iter().map(|x| &x.1).chain(p.ext_facts.iter().map(|x| &x.1)).chain(p.ext_texts.iter().map(|x| &x.1));
        let reads_shared = ext.chain(p.ext_images.iter().map(|x| &x.1)).chain(unit.ext_signals.iter().map(|x| &x.1)).find(|x| x.starts_with("shared."));
        let Some(x) = reads_shared else { return true };
        let bare = x["shared.".len()..].split('.').next().unwrap_or_default().to_owned();
        let reads = crate::units::mount::shared_read(unit);
        match include_shared.or(self.mounts.shared.as_ref()) {
            Some(sh) => {
                // Only what it reads: a shared model is many names, and a row has an instance each.
                use crate::units::mount::only_read;
                site.shared_props = only_read(&sh.props, &reads);
                site.shared_facts = only_read(&sh.facts, &reads);
                site.shared_texts = only_read(&sh.texts, &reads);
                site.shared_images = only_read(&sh.images, &reads);
                site.shared_signals = only_read(&sh.signals, &reads);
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
        if UNIT_HOST.with(|u| u.borrow().is_some()) {
            INNER_UNITS.with(|d| {
                let mut d = d.borrow_mut();
                if !d.iter().any(|(_, u)| u.key == unit.key) {
                    d.push((source.0.clone(), unit.clone()));
                }
            });
        }
        let source = crate::units::UnitSource { key: unit.key, path: source.0.clone(), component: source.1.clone(), shared: self.mounts.shared.as_ref().map(|sh| sh.path.clone()) };
        if !self.e.lazy.unit_sources.contains(&source) {
            self.e.lazy.unit_sources.push(source);
        }
        if let Some(logic) = &unit.iface.logic {
            if !self.e.plugins.iter().any(|p| p.name == name) {
                self.e.plugins.push(crate::scene::Plugin { name: name.to_owned(), logic: logic.clone(), permissions: unit.iface.permissions.clone(), brought: false, mounted: true, deferred: false });
            }
        }
        self.mount_imported_logics(&unit.iface, name, line, col);
    }
}

impl Bound {
    fn site(self, slot: &crate::lazy::LazySlot, row: Option<usize>) -> Site {
        let mut site = Site::of_slot(slot, self.name);
        site.row = row;
        site.facts = self.bindings.facts;
        site.texts = self.bindings.texts;
        site.params = self.bindings.params;
        site.images = self.bindings.images;
        site
    }
}

fn interface_name(mount: &str, bare: &str) -> String {
    if let Some(bare) = bare.strip_prefix('·') {
        format!("{mount}__{bare}")
    } else {
        format!("{mount}.{bare}")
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
