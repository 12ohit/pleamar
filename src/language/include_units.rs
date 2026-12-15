//! An `include` made a unit (track N of `docs/design-units.md`, section 8): the part's drawing and
//! rules compiled alone, kept by content, and mounted where the `include` stood, its names joining
//! the host's as if it were inlined.
//!
//! The route is a rewrite of the tree, before the compiler reads it (`apply`):
//! - The reader marks each include at the scene's level (`BEGIN` … `END`, around the part's statements).
//! - What a part declares (`prop`, `fact`, `text`, `model`, `event`, `image`, `let`) stays in the host
//!   as it is today: they are the host's names, and the host's code and logic read them.
//! - What it draws and its rules (everything the compiler reads in its drawing pass) is taken out and
//!   written as a library in memory (`build`): `library IncUnit { …interface… component Piece() { … } }`,
//!   with a `mount` in its place. The part's own `let`s are copied into the component (they are plain
//!   expressions), the models and events it reads are declared again in the library (its interface,
//!   mapped by bare name to the host's), and every other host name it mentions is shared with it
//!   (`units::Shared`: a prop is the host's own, a fact and a text too, a `let` a bound copy).
//! - The library is not a file: it is registered here under a hidden path beside the include
//!   (`virtual_path`), and read from here by the reader (`virtual_source`), so the unit's cache key,
//!   its compile and its imports are the ones of any unit.
//! - A part that cannot be a unit stays inline as it was, with one line `note · include FILE inlined: WHY`.
//!   And if a scene with units does not compile, it is read again with every include inline
//!   (`language::read_with_symbols`), so a mistake is told as it always was.
//!
//! `PLEAMAR_INCLUDE_UNITS=1` turns it on (`0` off again).

use super::tokens::{Token, TokenKind};
use super::tree::{Entry, Node};
use super::{inputs, tokens, tree, PER_FILE};
use crate::units::{Shared, SharedKind};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Where an include's statements start and end in the tree, until `apply` takes them in.
pub(crate) const BEGIN: &str = "include·unit";
pub(crate) const END: &str = "include·end";
/// The `as` name of the mount of an include: no instance prefix (its names are the host's).
pub(crate) const AS_PREFIX: &str = "inc·";

/// Whether includes may become units by default. Off: on ola's real scene, with its includes inside a
/// `group`, 8 of 16 become units and the scene now compiles with them, but the first cold read costs
/// 11.5 s against 4.4 s inline (the units that are then denied are compiled in the first reading) and a
/// few parts still cannot be units (`launcher`, `memory`, `agentpage`, `bview`; docs/design-units.md,
/// 8.3–8.4). `PLEAMAR_INCLUDE_UNITS=1` turns it on.
const DEFAULT: bool = false;

thread_local! {
    /// A reading that must keep every include inline (the second try after one with units failed).
    static OFF: Cell<bool> = const { Cell::new(false) };
    /// Includes made units by the reading that just ran on this thread (and the ones left inline).
    /// How deep in readings this thread is: a unit is compiled by a reading of its own, inside the host's.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    static MADE: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    /// The files of the includes made units by this reading: they are not the host's (`unitized`).
    static UNITIZED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Where each include made a unit stands in the host (the line of its mount), and its file.
    static MOUNT_AT: std::cell::RefCell<HashMap<usize, PathBuf>> = std::cell::RefCell::new(HashMap::new());
    /// Includes whose unit failed to compile or to mount in the last reading: inline in the next, and why.
    static DENIED: std::cell::RefCell<HashMap<PathBuf, String>> = std::cell::RefCell::new(HashMap::new());
}

/// The includes (their files) whose mount stands at one of `lines` of the host, as the errors say.
pub(crate) fn blame(errors: &[(usize, String)]) -> usize {
    let at = MOUNT_AT.with(|m| m.borrow().clone());
    let mut n = 0;
    for (line, message) in errors {
        if let Some(real) = at.get(line) {
            let why = message.trim_start_matches(super::compiler::MOUNTED_MARK).lines().next().unwrap_or("").chars().take(160).collect::<String>();
            DENIED.with(|d| d.borrow_mut().insert(real.clone(), format!("as a unit it did not compile: {why}")));
            n += 1;
        }
    }
    n
}

/// Starts a series of readings of one scene: nothing denied yet.
pub(crate) fn forget_denied() {
    MOUNT_AT.with(|m| m.borrow_mut().clear());
    DENIED.with(|d| d.borrow_mut().clear());
}

/// The files of the includes made units by the reading that just ran on this thread; reset.
pub(crate) fn unitized() -> Vec<PathBuf> {
    UNITIZED.with(|u| std::mem::take(&mut *u.borrow_mut()))
}

/// Held while a reading runs; `outermost` is whether it is the scene's own (not a unit's inside it).
pub(crate) struct Reading {
    pub outermost: bool,
}

impl Reading {
    pub(crate) fn begin() -> Reading {
        let d = DEPTH.with(|d| d.replace(d.get() + 1));
        Reading { outermost: d == 0 }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1));
    }
}

pub(crate) fn enabled() -> bool {
    !OFF.with(Cell::get) && std::env::var("PLEAMAR_INCLUDE_UNITS").map_or(DEFAULT, |v| v != "0" && v != "off")
}

/// Reads with every include inline while `f` runs.
pub(crate) fn inline_only<T>(f: impl FnOnce() -> T) -> T {
    let before = OFF.with(|o| o.replace(true));
    let r = f();
    OFF.with(|o| o.set(before));
    r
}

/// (made units, left inline) by the last `apply` on this thread; reset.
pub(crate) fn take_counts() -> (usize, usize) {
    UNITIZED.with(|u| u.borrow_mut().clear());
    MADE.with(|m| m.replace((0, 0)))
}

/// What the host's names are, as far as the includes need them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Prop,
    Fact,
    Text,
    Colour,
    Number,
    Model,
    Event,
    Image,
}

/// A unit made of an include: its library, and what it shares.
pub(crate) struct Spec {
    /// The include's own file (what a change in it recompiles).
    pub real: PathBuf,
    pub source: String,
    pub shared: Shared,
    /// The host's models and events its library declares again (by name, as written in the host), kept
    /// to write the library anew when the include's file changes (`rebuild`).
    host_decls: BTreeMap<String, String>,
    host_kinds: BTreeMap<String, Kind>,
    /// The springs the host gave its props (`~calm`, as written): a rule in the unit that writes
    /// such a prop goes with the same spring.
    host_springs: BTreeMap<String, String>,
    /// See `Built::host_part`.
    host_part: String,
    /// The host's components and figures as written, kept to write the library anew (`rebuild`).
    host_components: BTreeMap<String, String>,
    host_graphics: BTreeMap<String, String>,
}

static VIRTUAL: Mutex<Option<HashMap<PathBuf, Arc<Spec>>>> = Mutex::new(None);

/// The hidden path of the library written for the include at `real`.
pub(crate) fn virtual_path(real: &Path) -> PathBuf {
    let stem = real.file_name().unwrap_or_default().to_string_lossy();
    real.parent().unwrap_or(Path::new("/")).join(format!(".{stem}.include-unit.plm"))
}

pub(crate) fn spec(path: &Path) -> Option<Arc<Spec>> {
    VIRTUAL.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(path).cloned()
}

/// The spring (as written, `calm`) the host gave its prop `name`, for the unit at `path`.
pub(crate) fn host_spring(path: &Path, name: &str) -> Option<String> {
    spec(path)?.host_springs.get(name).cloned()
}

/// The text of the library registered at `path`, if it is one.
pub(crate) fn virtual_source(path: &Path) -> Option<String> {
    spec(path).map(|s| s.source.clone())
}

/// The include's own file when `path` is the library written for it.
pub(crate) fn real_of(path: &Path) -> Option<PathBuf> {
    spec(path).map(|s| s.real.clone())
}

fn register(at: PathBuf, spec: Spec) {
    VIRTUAL.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(at, Arc::new(spec));
}

fn word(t: Option<&Token>) -> Option<&str> {
    match t.map(|t| &t.kind) {
        Some(TokenKind::Id(w)) => Some(w.as_str()),
        _ => None,
    }
}

fn head_word(n: &Node) -> &str {
    word(n.head.first()).unwrap_or("")
}

fn is_assignment(n: &Node) -> bool {
    matches!(n.head.get(2).map(|x| &x.kind), Some(TokenKind::Sym("=")))
}

/// What a statement of a part is for the unit.
#[derive(Debug, PartialEq)]
enum Class {
    /// Stays in the host only: `prop`, `pose`, `fact`, `text NAME = …`.
    Host,
    /// Stays in the host, and the library declares it again: `model`, `event`, `image NAME = …`.
    HostAndLibrary,
    /// Stays in the host, and is copied into the component: `let`.
    HostAndComponent,
    /// Goes to the unit: what the drawing pass reads.
    Unit,
    Refused(String),
}

fn classify(e: &Entry) -> Class {
    let Entry::Node(n) = e else { return Class::Refused("it has loose properties at its top".into()) };
    let w = head_word(n);
    match w {
        "prop" | "pose" | "fact" => Class::Host,
        "text" | "image" if is_assignment(n) => {
            if w == "text" {
                Class::Host
            } else {
                Class::HostAndLibrary
            }
        }
        "model" | "event" => Class::HostAndLibrary,
        "let" => Class::HostAndComponent,
        _ => match super::compiler::pass_of_entry(e) {
            2 => {
                if matches!(w, "include" | "mount" | "share" | "import" | "uses") {
                    Class::Refused(format!("it says `{w}`"))
                } else {
                    Class::Unit
                }
            }
            _ => Class::Refused(format!("it declares `{w}` at the scene's level")),
        },
    }
}

/// Every component call in a statement (`Card(…)`, `ui.Button(…)`): the unit carries their source.
fn called_components(n: &Node, out: &mut Vec<String>) {
    if let Some(first) = word(n.head.first()) {
        let last = first.rsplit('.').next().unwrap_or(first);
        if last.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && matches!(n.head.get(1).map(|t| &t.kind), Some(TokenKind::Sym("(")) | None) {
            out.push(first.to_owned());
        }
    }
    for e in n.body.as_deref().unwrap_or(&[]) {
        if let Entry::Node(x) = e {
            called_components(x, out);
        }
    }
}

/// First and last line (1-based, in the file) of the statement that starts at `line:col`.
fn lines_of(tokens: &[Token], line: usize, col: usize) -> Option<(usize, usize)> {
    let i = tokens.iter().position(|t| t.line == line && t.col == col)?;
    let mut depth = 0i32;
    for t in &tokens[i..] {
        match &t.kind {
            TokenKind::Sym("{") => depth += 1,
            TokenKind::Sym("}") => {
                depth -= 1;
                if depth <= 0 {
                    return Some((line, t.line));
                }
            }
            TokenKind::Line if depth == 0 => return Some((line, t.line)),
            _ => {}
        }
    }
    None
}

fn slice(text: &str, from: usize, to: usize) -> String {
    text.lines().skip(from - 1).take(to + 1 - from).collect::<Vec<_>>().join("\n")
}

/// The names a statement mentions: every word with its dotted beginnings (`items.3.v` is `items`,
/// `items.3`, `items.3.v`), and the names inside a text's `{…}`.
fn mentions(e: &Entry, out: &mut BTreeSet<String>) {
    walk_words(e, &mut |w| {
        out.insert(w);
    });
}

/// How many times each name is mentioned in a statement (as `mentions` sees them).
fn mention_counts(e: &Entry, out: &mut HashMap<String, usize>) {
    walk_words(e, &mut |w| *out.entry(w).or_default() += 1);
}

fn walk_words(e: &Entry, out: &mut dyn FnMut(String)) {
    fn words(t: &Token, out: &mut dyn FnMut(String)) {
        let mut add = |w: &str| {
            let mut upto = 0;
            for part in w.split('.') {
                upto += part.len();
                out(w[..upto].to_owned());
                upto += 1;
            }
        };
        match &t.kind {
            TokenKind::Id(w) => add(w),
            TokenKind::Str(s) => {
                let mut rest = s.as_str();
                while let Some(k) = rest.find('{') {
                    rest = &rest[k + 1..];
                    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.').collect();
                    if !name.is_empty() {
                        add(&name);
                    }
                }
            }
            _ => {}
        }
    }
    match e {
        Entry::Prop { value, .. } => value.iter().for_each(|t| words(t, out)),
        Entry::Node(n) => {
            n.head.iter().for_each(|t| words(t, out));
            n.body.as_deref().unwrap_or(&[]).iter().for_each(|b| walk_words(b, out));
        }
    }
}

/// The names a statement declares inside it (a zone, a named stack, a `let` in a group): the unit's own
/// once it is one, so nothing outside it may read them.
fn declared_inside(e: &Entry, out: &mut BTreeSet<String>) {
    let Entry::Node(n) = e else { return };
    let named = match head_word(n) {
        "let" | "column" | "row" | "group" | "stack" | "scroll" | "list" | "grid" => word(n.head.get(1)),
        "zone" => n.head.iter().skip(1).rev().find_map(|t| match &t.kind {
            TokenKind::Id(w) => Some(w.as_str()),
            _ => None,
        }),
        _ => None,
    };
    if let Some(w) = named.filter(|w| *w != "in") {
        out.insert(w.to_owned());
    }
    for b in n.body.as_deref().unwrap_or(&[]) {
        declared_inside(b, out);
    }
}

/// Whether the value of a `let` is a colour, as far as it can be told by how it is written.
fn let_is_colour(n: &Node, known: &BTreeMap<String, Kind>) -> bool {
    let v = n.head.get(3..).unwrap_or(&[]);
    match v.first().map(|t| &t.kind) {
        Some(TokenKind::Color(_)) => true,
        Some(TokenKind::Id(w)) if matches!(w.as_str(), "rgb" | "rgba" | "hsl" | "hsv" | "oklch") => true,
        Some(TokenKind::Id(w)) if matches!(w.as_str(), "mix" | "if" | "pick") => v.iter().skip(2).take(8).any(|t| matches!(&t.kind, TokenKind::Color(_))) || v.iter().skip(2).take(4).any(|t| matches!(&t.kind, TokenKind::Id(x) if known.get(x) == Some(&Kind::Colour))),
        Some(TokenKind::Id(w)) if v.len() == 1 => known.get(w) == Some(&Kind::Colour),
        _ => false,
    }
}

/// What the host declares at its scene's level, by name.
struct Host {
    kinds: BTreeMap<String, Kind>,
    /// The host's models and events as written (to declare them again in a library).
    decls: BTreeMap<String, String>,
    springs: BTreeMap<String, String>,
    /// Names the scene declares more than once (a `let` taken again further on): a unit cannot tell which
    /// one it reads at its place, so what reads them stays inline.
    dups: BTreeSet<String>,
    /// The host's components as written: a part that calls one carries its source into the unit.
    components: BTreeMap<String, String>,
    /// The host's figures and images as written (a figure's path made whole): a part that draws one
    /// carries it, unless it is the part's own.
    graphics: BTreeMap<String, String>,
}

/// A figure's `file "…"` path made whole from the file that declares it, so the copy reads it
/// from anywhere.
fn whole_paths(text: &str, tokens: &[Token], line: usize, col: usize, dir: &Path) -> String {
    let Some(i) = tokens.iter().position(|t| t.line == line && t.col == col) else { return text.to_owned() };
    let mut out = text.to_owned();
    for (k, t) in tokens.iter().enumerate().skip(i) {
        if let TokenKind::Id(w) = &t.kind
            && w == "file"
            && let Some(TokenKind::Str(rel)) = tokens.get(k + 1).map(|x| &x.kind)
        {
            let whole = inputs::canonical(&dir.join(rel)).unwrap_or_else(|_| dir.join(rel));
            out = out.replace(&format!("\"{rel}\""), &format!("\"{}\"", whole.to_string_lossy()));
            break;
        }
    }
    out
}

fn scan_host(body: &[Entry], files: &[(PathBuf, String)]) -> Host {
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut decls = BTreeMap::new();
    let mut springs = BTreeMap::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut cache: HashMap<usize, Vec<Token>> = HashMap::new();
    // What a group of the scene declares is the scene's too (a component's or a row's is not).
    fn flatten<'a>(body: &'a [Entry], out: &mut Vec<&'a Entry>) {
        for e in body {
            out.push(e);
            if let Entry::Node(n) = e
                && !matches!(head_word(n), "component" | "for" | "library" | "part" | "mount")
                && let Some(inner) = n.body.as_deref()
            {
                flatten(inner, out);
            }
        }
    }
    let mut flat = Vec::new();
    flatten(body, &mut flat);
    // Lets can read lets: two rounds settle the colours that name colours.
    for round in 0..2 {
        for &e in &flat {
            let Entry::Node(n) = e else { continue };
            let Some(name) = word(n.head.get(1)) else { continue };
            let kind = match head_word(n) {
                "prop" | "pose" => Kind::Prop,
                "fact" => Kind::Fact,
                "text" if is_assignment(n) => Kind::Text,
                "image" | "figure" if is_assignment(n) => Kind::Image,
                "model" => Kind::Model,
                "event" => Kind::Event,
                "let" => {
                    if let_is_colour(n, &kinds) {
                        Kind::Colour
                    } else {
                        Kind::Number
                    }
                }
                _ => continue,
            };
            kinds.insert(name.to_owned(), kind);
            if round == 0 {
                *counts.entry(name.to_owned()).or_default() += 1;
            }
            if round == 0 && kind == Kind::Prop && head_word(n) == "prop" {
                let k = n.line / PER_FILE;
                if let Some((_, text)) = files.get(k) {
                    let tokens = cache.entry(k).or_insert_with(|| tokens::tokenize(text).unwrap_or_default());
                    if let Some((a, b)) = lines_of(tokens, n.line % PER_FILE, n.col) {
                        let line = slice(text, a, b);
                        let line = line.lines().next().unwrap_or_default();
                        let line = line.split("//").next().unwrap_or_default();
                        if let Some((_, spring)) = line.split_once('~') {
                            springs.insert(name.to_owned(), spring.trim().to_owned());
                        }
                    }
                }
            }
            if round == 0 && matches!(kind, Kind::Model | Kind::Event) {
                let k = n.line / PER_FILE;
                if let Some((_, text)) = files.get(k) {
                    let tokens = cache.entry(k).or_insert_with(|| tokens::tokenize(text).unwrap_or_default());
                    if let Some((a, b)) = lines_of(tokens, n.line % PER_FILE, n.col) {
                        decls.insert(name.to_owned(), slice(text, a, b));
                    }
                }
            }
        }
    }
    let dups = counts.into_iter().filter(|(_, n)| *n > 1).map(|(w, _)| w).collect();
    // The components and the figures of the scene, as written: what a part calls or draws of them is
    // carried into its unit (a call to a component is only its source; a figure comes from a file).
    let mut components = BTreeMap::new();
    let mut graphics = BTreeMap::new();
    for &e in &flat {
        let Entry::Node(n) = e else { continue };
        let which = head_word(n);
        let name = word(n.head.get(1)).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let copying = which == "component" || (matches!(which, "figure" | "image") && is_assignment(n));
        if !copying {
            continue;
        }
        let k = n.line / PER_FILE;
        let Some((path, text)) = files.get(k) else { continue };
        let tokens = cache.entry(k).or_insert_with(|| tokens::tokenize(text).unwrap_or_default());
        let Some((a, b)) = lines_of(tokens, n.line % PER_FILE, n.col) else { continue };
        let mut chunk = slice(text, a, b);
        if which != "component" {
            // An image of a live text (`image pic = from path`, a stream of the host's) cannot be
            // carried: a shared text is declared after the import, and its declaration reads it first.
            if tokens.iter().any(|t| t.line >= n.line && t.line <= n.line - n.line % PER_FILE + b && matches!(&t.kind, TokenKind::Id(w) if w == "from")) {
                continue;
            }
            let dir = path.parent().unwrap_or(Path::new("/")).to_owned();
            let local: Vec<Token> = tokens.iter().map(|t| Token { line: t.line.saturating_sub(k * PER_FILE), ..t.clone() }).collect();
            chunk = whole_paths(&chunk, &local, n.line % PER_FILE, n.col, &dir);
        }
        if which == "component" {
            components.insert(name.to_owned(), chunk);
        } else {
            graphics.insert(name.to_owned(), chunk);
        }
    }
    Host { kinds, decls, springs, dups, components, graphics }
}

/// The library written for a part's text, and what it shares with the host (`names`).
struct Built {
    source: String,
    names: Vec<(String, SharedKind)>,
    decls: BTreeMap<String, String>,
    kinds: BTreeMap<String, Kind>,
    /// What stays in the host (its declarations and `let`s), without comments: if it changes, the
    /// host must be read again.
    host_part: String,
}

/// Writes the library for the part in `text` against what the host declares.
fn build(text: &str, host: &Host) -> Result<Built, String> {
    let toks = tokens::tokenize(text).map_err(|f| f.message)?;
    let entries = tree::parse(&toks).map_err(|f| f.message)?;
    let [Entry::Node(part)] = entries.as_slice() else { return Err("it is not one `part`".into()) };
    if head_word(part) != "part" {
        return Err("it is not a part".into());
    }
    let body = part.body.as_deref().unwrap_or(&[]);
    // Where the part ends: the last `}` of the file, alone on its line.
    let last_close = toks.iter().rev().find(|t| matches!(t.kind, TokenKind::Sym("}"))).map(|t| t.line).ok_or("it has no closing brace")?;
    if toks.iter().any(|t| t.line == last_close && !matches!(t.kind, TokenKind::Sym("}") | TokenKind::Line)) {
        return Err("the part's last brace is not alone on its line".into());
    }
    let start_of = |e: &Entry| match e {
        Entry::Node(n) => n.line,
        Entry::Prop { line, .. } => *line,
    };
    let mut seen_lines = BTreeSet::new();
    for e in body {
        if !seen_lines.insert(start_of(e)) {
            return Err("two statements are written on one line".into());
        }
    }
    let mut library: Vec<String> = Vec::new();
    let mut component: Vec<String> = Vec::new();
    let mut own_lets: BTreeSet<String> = BTreeSet::new();
    let mut own_decls: BTreeMap<String, String> = BTreeMap::new();
    let mut own_kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut unit_entries: Vec<&Entry> = Vec::new();
    let mut host_part = String::new();
    for (i, e) in body.iter().enumerate() {
        let class = classify(e);
        if let Class::Refused(why) = class {
            return Err(why);
        }
        let Entry::Node(n) = e else { continue };
        let end = body.get(i + 1).map_or(last_close, start_of) - 1;
        let (a, _) = lines_of(&toks, n.line, n.col).ok_or("a statement could not be placed")?;
        let chunk = slice(text, a, end.max(a));
        let name = word(n.head.get(1)).unwrap_or_default().to_owned();
        if class != Class::Unit {
            for l in chunk.lines().filter(|l| !l.trim_start().starts_with("//")) {
                host_part.push_str(l);
                host_part.push('\n');
            }
        }
        match class {
            Class::Host => {
                if let Some(k) = match head_word(n) {
                    "prop" | "pose" => Some(Kind::Prop),
                    "fact" => Some(Kind::Fact),
                    _ => Some(Kind::Text),
                } {
                    own_kinds.insert(name, k);
                }
            }
            Class::HostAndLibrary => {
                if head_word(n) == "image" {
                    library.push(chunk);
                } else {
                    let kind = if head_word(n) == "model" { Kind::Model } else { Kind::Event };
                    own_kinds.insert(name.clone(), kind);
                    own_decls.insert(name, chunk);
                }
            }
            Class::HostAndComponent => {
                own_lets.insert(name);
                component.push(chunk);
                unit_entries.push(e);
            }
            Class::Unit => {
                component.push(chunk);
                unit_entries.push(e);
            }
            Class::Refused(_) => {}
        }
    }
    if !body.iter().any(|e| classify(e) == Class::Unit) {
        return Err("it draws nothing and has no rules".into());
    }
    // Which names of the host it reads.
    let mut said = BTreeSet::new();
    for e in &unit_entries {
        mentions(e, &mut said);
    }
    // A component of the host's it calls (`launcher` calls `WsIcon`): its source comes into the
    // library, and with it whatever components and names it reads, until nothing is missing.
    let mut component_src: Vec<String> = Vec::new();
    let mut pulled: BTreeSet<String> = BTreeSet::new();
    let mut pending: Vec<String> = Vec::new();
    for e in &unit_entries {
        if let Entry::Node(n) = e {
            called_components(n, &mut pending);
        }
    }
    while let Some(c) = pending.pop() {
        if !pulled.insert(c.clone()) {
            continue;
        }
        let src = host.components.get(&c).ok_or_else(|| format!("it calls the component {c}, which the scene does not declare"))?;
        let toks = tokens::tokenize(src).map_err(|f| f.message)?;
        let entries = tree::parse(&toks).map_err(|f| f.message)?;
        if let Some(Entry::Node(node)) = entries.first() {
            // What the component's own body reads (not its name or its parameters).
            let mut mine = BTreeSet::new();
            for b in node.body.as_deref().unwrap_or(&[]) {
                mentions(b, &mut mine);
            }
            let mut locals = BTreeSet::new();
            declared_inside(&Entry::Node(node.clone()), &mut locals);
            for l in locals {
                mine.remove(&l);
            }
            said.extend(mine);
            called_components(node, &mut pending);
        }
        component_src.push(src.clone());
    }
    // A figure or an image it draws of the host's (`image bvpic = from bv_path`): carried, and what
    // that declaration reads is said too (it may name a text or a colour of the host's).
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    loop {
        let mut more = Vec::new();
        for name in &said {
            if own_kinds.contains_key(name) || drawn.contains(name) {
                continue;
            }
            if host.kinds.get(name) == Some(&Kind::Image)
                && let Some(d) = host.graphics.get(name)
            {
                more.push((name.clone(), d.clone()));
            }
        }
        if more.is_empty() {
            break;
        }
        for (name, d) in more {
            drawn.insert(name);
            if let Ok(toks) = tokens::tokenize(&d)
                && let Ok(entries) = tree::parse(&toks)
            {
                for e in &entries {
                    mentions(e, &mut said);
                }
            }
        }
    }
    let mut names: Vec<(String, SharedKind)> = Vec::new();
    let mut decls: BTreeMap<String, String> = BTreeMap::new();
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    for name in &said {
        if own_lets.contains(name) {
            continue;
        }
        let kind = own_kinds.get(name).or_else(|| host.kinds.get(name)).copied();
        let Some(kind) = kind else { continue };
        if host.dups.contains(name) && !own_kinds.contains_key(name) {
            return Err(format!("it reads '{name}', which the scene declares more than once"));
        }
        kinds.insert(name.clone(), kind);
        match kind {
            Kind::Prop | Kind::Number => names.push((name.clone(), SharedKind::Number)),
            Kind::Fact => names.push((name.clone(), SharedKind::Bool)),
            Kind::Text => names.push((name.clone(), SharedKind::Text)),
            Kind::Colour => names.push((name.clone(), SharedKind::Colour)),
            Kind::Model | Kind::Event => {
                let decl = own_decls.get(name).or_else(|| host.decls.get(name)).ok_or_else(|| format!("'{name}' is declared where it cannot be copied"))?;
                decls.insert(name.clone(), decl.clone());
            }
            Kind::Image => {
                if !own_kinds.contains_key(name) && !drawn.contains(name) {
                    return Err(format!("it reads the host's image '{name}'"));
                }
            }
        }
    }
    // A model's fields are declared with it, and an event too: nothing else of theirs is needed.
    for d in decls.values() {
        library.push(d.clone());
    }
    // The figures and images of the host's it draws, then the components it calls.
    for name in &drawn {
        if let Some(d) = host.graphics.get(name) {
            library.push(d.clone());
        }
    }
    for c in &component_src {
        library.push(c.clone());
    }
    let mut source = String::from("library IncUnit {\n");
    for l in &library {
        source.push_str(l);
        source.push('\n');
    }
    source.push_str("    component Piece() {\n");
    for c in &component {
        source.push_str(c);
        source.push('\n');
    }
    source.push_str("    }\n}\n");
    names.sort_by(|a, b| a.0.cmp(&b.0));
    names.dedup_by(|a, b| a.0 == b.0);
    Ok(Built { source, names, decls, kinds, host_part })
}

fn shared_text(names: &[(String, SharedKind)]) -> String {
    names.iter().map(|(n, k)| format!("{} {n}", k.word())).collect::<Vec<_>>().join("\n")
}

/// The library written again for the include at `real` after its file changed, against the names the
/// first one was written with (what it reads that was not among them is not seen: the unit then does
/// not compile, and the whole scene is read again).
pub(crate) fn rebuild(at: &Path) -> Result<(), String> {
    let old = spec(at).ok_or("not an include unit")?;
    let text = inputs::read_to_string(&old.real).map_err(|e| format!("{}: {e}", old.real.display()))?;
    let host = Host { kinds: old.host_kinds.clone(), decls: old.host_decls.clone(), springs: old.host_springs.clone(), dups: BTreeSet::new(), components: old.host_components.clone(), graphics: old.host_graphics.clone() };
    let built = build(&text, &host).map_err(|why| format!("{}: it cannot be a unit now: {why}", old.real.display()))?;
    if built.host_part != old.host_part {
        return Err(format!("{}: what it declares for the host (props, facts, texts, models, events, lets) changed", old.real.display()));
    }
    let shared = Shared { path: at.to_owned(), text: shared_text(&built.names), names: built.names, decls: Vec::new() };
    register(at.to_owned(), Spec { real: old.real.clone(), source: built.source, shared, host_decls: built.decls.into_iter().chain(old.host_decls.clone()).collect(), host_kinds: old.host_kinds.clone(), host_springs: old.host_springs.clone(), host_part: old.host_part.clone(), host_components: old.host_components.clone(), host_graphics: old.host_graphics.clone() });
    Ok(())
}

fn is_marker(e: &Entry, which: &str) -> bool {
    matches!(e, Entry::Node(n) if head_word(n) == which)
}

fn note(file: &str, why: &str) {
    eprintln!("note · include {file} inlined: {why}");
}

/// Turns the marked includes of the scene into mounts of units, or leaves them inline.
pub(crate) fn apply(entries: &mut Vec<Entry>, files: &[(PathBuf, String)]) {
    for e in entries.iter_mut() {
        let Entry::Node(scene) = e else { continue };
        if head_word(scene) != "scene" {
            continue;
        }
        let Some(body) = scene.body.as_mut() else { continue };
        if !has_marker(body) {
            continue;
        }
        MOUNT_AT.with(|m| m.borrow_mut().clear());
        let host = scan_host(body, files);
        let mut total = HashMap::new();
        body.iter().for_each(|e| mention_counts(e, &mut total));
        let mut k = 0usize;
        apply_body(body, files, &host, &total, &mut k);
    }
}

/// Whether an include in this body (or in the groups of it) is marked.
fn has_marker(body: &[Entry]) -> bool {
    body.iter().any(|e| is_marker(e, BEGIN) || matches!(e, Entry::Node(n) if head_word(n) == "group" && n.body.as_deref().is_some_and(has_marker)))
}

fn apply_body(body: &mut Vec<Entry>, files: &[(PathBuf, String)], host: &Host, total: &HashMap<String, usize>, k: &mut usize) {
    // The groups of the scene first: what they hold is the same.
    for e in body.iter_mut() {
        if let Entry::Node(n) = e
            && head_word(n) == "group"
            && let Some(inner) = n.body.as_mut()
            && has_marker(inner)
        {
            apply_body(inner, files, host, total, k);
        }
    }
    if !body.iter().any(|e| is_marker(e, BEGIN)) {
        return;
    }
    let mut out: Vec<Entry> = Vec::with_capacity(body.len());
    let mut i = 0usize;
    let mut made = 0usize;
    let mut left = 0usize;
    let mut made_files: Vec<PathBuf> = Vec::new();
    let all = std::mem::take(body);
    while i < all.len() {
        if !is_marker(&all[i], BEGIN) {
            out.push(all[i].clone());
            i += 1;
            continue;
        }
        let Entry::Node(begin) = &all[i] else { unreachable!() };
        let Some(close) = (i + 1..all.len()).find(|&j| is_marker(&all[j], END)) else {
            i += 1;
            continue;
        };
        let region = &all[i + 1..close];
        let real = match begin.head.get(1).map(|t| &t.kind) {
            Some(TokenKind::Str(p)) => PathBuf::from(p),
            _ => PathBuf::new(),
        };
        let file = real.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let try_unit = || -> Result<(Vec<Entry>, Built), String> {
            // The text the reader spliced (an editor's unsaved one wins over the disk).
            let text = match files.iter().find(|(p, _)| *p == real) {
                Some((_, t)) => t.clone(),
                None => inputs::read_to_string(&real).map_err(|e| e.to_string())?,
            };
            let built = build(&text, host)?;
            // What the unit declares inside its groups is its own: if the host or another include reads it,
            // it stays inline.
            let mut inside = BTreeSet::new();
            let mut mine: HashMap<String, usize> = HashMap::new();
            for e in region {
                if classify(e) == Class::Unit {
                    declared_inside(e, &mut inside);
                }
                mention_counts(e, &mut mine);
            }
            if let Some(name) = inside.iter().find(|n| total.get(*n).copied().unwrap_or(0) > mine.get(*n).copied().unwrap_or(0)) {
                return Err(format!("what it declares inside, '{name}', is read outside it"));
            }
            // And what stays in the host (its `let`s) cannot read what went into the unit.
            for e in region.iter().filter(|e| classify(e) != Class::Unit) {
                let mut said = BTreeSet::new();
                mentions(e, &mut said);
                if let Some(name) = inside.iter().find(|n| said.contains(*n)) {
                    return Err(format!("what stays in the host reads '{name}', which it declares inside"));
                }
            }
            let kept: Vec<Entry> = region.iter().filter(|e| classify(e) != Class::Unit && !matches!(classify(e), Class::Refused(_))).cloned().collect();
            if kept.len() == region.len() {
                return Err("it draws nothing and has no rules".into());
            }
            Ok((kept, built))
        };
        let denied = DENIED.with(|d| d.borrow().get(&real).cloned());
        match denied.map_or_else(try_unit, Err) {
            Ok((kept, built)) => {
                made_files.push(real.clone());
                MOUNT_AT.with(|m| m.borrow_mut().insert(begin.line, real.clone()));
                let at = virtual_path(&real);
                let shared = Shared { path: at.clone(), text: shared_text(&built.names), names: built.names.clone(), decls: Vec::new() };
                let mount = Node {
                    head: vec![
                        Token { kind: TokenKind::Id("mount".into()), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Str(at.to_string_lossy().into_owned()), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Id("Piece".into()), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Sym("("), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Sym(")"), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Id("as".into()), line: begin.line, col: begin.col },
                        Token { kind: TokenKind::Id(format!("{AS_PREFIX}{}", *k)), line: begin.line, col: begin.col },
                    ],
                    body: None,
                    line: begin.line,
                    col: begin.col,
                };
                *k += 1;
                register(at, Spec { real: real.clone(), source: built.source, shared, host_decls: built.decls, host_kinds: built.kinds, host_springs: host.springs.clone(), host_part: built.host_part, host_components: host.components.clone(), host_graphics: host.graphics.clone() });
                out.extend(kept);
                out.push(Entry::Node(mount));
                made += 1;
            }
            Err(why) => {
                note(&file, &why);
                out.extend(region.iter().cloned());
                left += 1;
            }
        }
        i = close + 1;
    }
    *body = out;
    UNITIZED.with(|u| u.borrow_mut().extend(made_files));
    MADE.with(|m| {
        let (a, b) = m.get();
        m.set((a + made, b + left));
    });
}
