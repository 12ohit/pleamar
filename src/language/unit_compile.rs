//! A unit compiled alone (`docs/design-units.md`, track A): a `library` file's exported component
//! made into a row-less `crate::lazy::LazyProto` whose outside is named, not numbered.
//!
//! The route: a small host is written in memory beside the unit. It imports the library and draws
//! the component as the one branch of a one-record `for` (`UnitHost`), with each parameter passed a
//! host property (or text) of its own, so the compiler's own machinery for row branches
//! (`lazy_compile`) makes the prototype exactly as it would for the component drawn in a row. Then
//! everything the prototype reads outside itself is named by what it is to the unit: a global by
//! its name, an interface declaration as `iface.NAME`, a parameter as `param.NAME`. Anything else is
//! a name the unit may not see (section 2 of the design).

use super::compiler::{UnitHost, UNIT_HOST};
use super::tokens::{Token, TokenKind};
use super::{inputs, tree, CompileError, PER_FILE};
use crate::lazy::{IdCollector, SIZE_H_PLACEHOLDER, SIZE_W_PLACEHOLDER};
use crate::scene::*;
use crate::units::{Param, UnitIface, UnitKey, UnitProto};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The names the host gives its scaffolding: no unit can see them (they are not its own).
const ROWS: &str = "unit__rows";
const ROW_VAR: &str = "unit__";
const PARAM: &str = "unit__p__";

/// The row variable and the model the host written for a unit draws it in (`units::instance_marks`).
pub(crate) fn row_names() -> (&'static str, &'static str) {
    (ROW_VAR, ROWS)
}

/// The facts every scene has (`compiler::ALWAYS`).
pub(crate) fn always_facts() -> &'static [&'static str] {
    super::compiler::always_facts()
}

/// What a library file declares at its top, by kind, in the order written.
#[derive(Default, Debug)]
struct Declared {
    texts: Vec<String>,
    facts: Vec<String>,
    models: Vec<String>,
    events: Vec<String>,
    images: Vec<String>,
    /// `prop`/`pose` at the library's top: one for every instance, which a unit cannot have yet.
    props: Vec<(String, usize, usize)>,
    /// Components: name, parameters (name, type, default as written), line, col.
    components: Vec<(String, Vec<(String, Option<String>, Option<Vec<Token>>)>, usize, usize)>,
    library_at: (usize, usize),
    /// `library Card`: its declarations live in the scene as `Card.NAME`.
    library: String,
}

fn word(t: Option<&Token>) -> Option<&str> {
    match t.map(|t| &t.kind) {
        Some(TokenKind::Id(w)) => Some(w.as_str()),
        _ => None,
    }
}

/// Reads what a library file declares. `k`: its number among the files (for its lines).
fn declared(path: &Path, source: &str, k: usize) -> Result<Declared, CompileError> {
    let here = |mut f: CompileError| {
        f.line += k * PER_FILE;
        f
    };
    let mut tokens = super::tokens::tokenize(source).map_err(here)?;
    for t in &mut tokens {
        t.line += k * PER_FILE;
    }
    let entries = super::check_version(tree::parse(&tokens).map_err(|f| if f.line < PER_FILE { here(f) } else { f })?)?;
    let mut d = Declared::default();
    let is = |e: &tree::Entry, w: &str| matches!(e, tree::Entry::Node(x) if word(x.head.first()) == Some(w));
    let Some(tree::Entry::Node(lib)) = entries.iter().find(|e| is(e, "library")) else {
        let (l, c) = entries.iter().find_map(|e| if let tree::Entry::Node(x) = e { (!is(e, "import")).then_some((x.line, x.col)) } else { None }).unwrap_or((k * PER_FILE + 1, 1));
        return Err(CompileError::at(l, c, format!("'{}' is not a library: a unit is a file `library Name {{ … }}` with the component it offers (`component Piece(…) {{ … }}`)", path.file_name().unwrap_or_default().to_string_lossy())));
    };
    d.library_at = (lib.line, lib.col);
    d.library = word(lib.head.get(1)).unwrap_or_default().to_owned();
    for e in lib.body.as_deref().unwrap_or(&[]) {
        let tree::Entry::Node(n) = e else { continue };
        let Some(kind) = word(n.head.first()) else { continue };
        let Some(name) = word(n.head.get(1)).map(str::to_owned) else { continue };
        match kind {
            "text" if matches!(n.head.get(2).map(|t| &t.kind), Some(TokenKind::Sym("="))) => d.texts.push(name),
            "text" => d.texts.push(name),
            "fact" => d.facts.push(name),
            "model" => d.models.push(name),
            "event" => d.events.push(name),
            "image" => d.images.push(name),
            "prop" | "pose" => d.props.push((name, n.line, n.col)),
            "component" => {
                let mut params = Vec::new();
                let h = &n.head;
                let mut i = 2;
                if matches!(h.get(i).map(|t| &t.kind), Some(TokenKind::Sym("("))) {
                    i += 1;
                    while i < h.len() {
                        let Some(p) = word(h.get(i)).map(str::to_owned) else { break };
                        i += 1;
                        let mut kind = None;
                        if matches!(h.get(i).map(|t| &t.kind), Some(TokenKind::Sym(":"))) {
                            kind = word(h.get(i + 1)).map(str::to_owned);
                            i += 2;
                        }
                        let mut fallback = None;
                        if matches!(h.get(i).map(|t| &t.kind), Some(TokenKind::Sym("="))) {
                            i += 1;
                            let (from, mut depth) = (i, 0);
                            while let Some(t) = h.get(i) {
                                match &t.kind {
                                    TokenKind::Sym("(") => depth += 1,
                                    TokenKind::Sym(")") if depth == 0 => break,
                                    TokenKind::Sym(")") => depth -= 1,
                                    TokenKind::Sym(",") if depth == 0 => break,
                                    _ => {}
                                }
                                i += 1;
                            }
                            fallback = Some(h[from..i].to_vec());
                        }
                        params.push((p, kind, fallback));
                        if !matches!(h.get(i).map(|t| &t.kind), Some(TokenKind::Sym(","))) {
                            break;
                        }
                        i += 1;
                    }
                }
                d.components.push((name, params, n.line, n.col));
            }
            _ => {}
        }
    }
    Ok(d)
}

/// A default written as a plain number (`= 620`, `= -4`, `= 20%`): its value.
fn number_of(tokens: &[Token]) -> Option<f32> {
    match tokens.iter().map(|t| &t.kind).collect::<Vec<_>>().as_slice() {
        [TokenKind::Num(n)] => Some(*n),
        [TokenKind::Sym("-"), TokenKind::Num(n)] => Some(-*n),
        [TokenKind::Id(w)] if w == "yes" || w == "true" => Some(1.0),
        [TokenKind::Id(w)] if w == "no" || w == "false" => Some(0.0),
        _ => None,
    }
}

/// How a parameter is passed by the host written for the unit.
enum Passed {
    /// A number (or yes/no): one host property, `param.NAME`.
    Number(f32),
    /// A colour: three host properties, `param.NAME.r`, `.g`, `.b`.
    Color,
    /// A text: one host live text, `param.NAME` (in `ext_texts`).
    Text,
}

fn formatted(errors: &[CompileError], files: &[(PathBuf, String)]) -> String {
    let text: Vec<String> = errors.iter().map(|f| f.with_source(files)).collect();
    text.join("\n\n")
}

/// The message of section 2 of the design, for a name the unit read and may not see. `kind`: what
/// it would be declared as (`fact`, `text`, `event`, `model`, `image`).
fn unseen(name: &str, component: &str, kind: &str) -> String {
    // (A dotted name, `panel.width`, is passed or declared under a plain one.)
    let short = name.replace('.', "_");
    format!(
        "'{name}' is not something this unit can see: a unit sees its own file, what it imports, its parameters, its interface (text/fact/model/event) and the global facts. Pass it as a parameter (`{component}({short}: …)`) or declare it (`{kind} {short}`)"
    )
}

/// The name a "there is no … called 'x'" error of the compiler is about, and what it would be
/// declared as.
fn unknown_name(message: &str) -> Option<(&str, &'static str)> {
    let rest = message.strip_prefix("there is ")?;
    let (what, rest) = rest.split_once(" called '")?;
    let kind = match what {
        "nothing" | "no fact" | "no property" | "no measure" => "fact",
        "no text" => "text",
        "no event" => "event",
        "no model" => "model",
        "no image" => "image",
        _ => return None,
    };
    rest.split_once('\'').map(|(n, _)| (n, kind))
}

/// Whether `name` is one every unit may read (`units::is_global`).
pub(crate) fn is_global(name: &str) -> bool {
    always_facts().contains(&name)
        || matches!(name, "time" | "ticks" | "demo")
        || name.starts_with(super::compiler::LIVE_PREFIX)
        || crate::units::GLOBAL_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Clears the host's state when the reading ends, however it ends.
struct HostGuard;
impl Drop for HostGuard {
    fn drop(&mut self) {
        UNIT_HOST.with(|u| u.borrow_mut().take());
    }
}

pub(crate) fn compile_unit(path: &Path, component: Option<&str>) -> Result<UnitProto, String> {
    let whole = inputs::canonical(path).map_err(|e| format!("{}: cannot read it: {e}", path.display()))?;
    let source = inputs::read_to_string(&whole).map_err(|e| format!("{}: cannot read it: {e}", path.display()))?;
    let alone = [(path.to_owned(), source.clone())];
    let mine = declared(&whole, &source, 0).map_err(|f| f.with_source(&alone))?;
    let at = |l: usize, c: usize, m: String| CompileError::at(l, c, m).with_source(&alone);
    let names = || mine.components.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(", ");
    let chosen = match component {
        Some(want) => mine.components.iter().find(|c| c.0 == want).ok_or_else(|| {
            at(mine.library_at.0, mine.library_at.1, format!("this library has no component '{want}' to mount: it has {}", if mine.components.is_empty() { "none".to_owned() } else { names() }))
        })?,
        None => match mine.components.as_slice() {
            [one] => one,
            [] => return Err(at(mine.library_at.0, mine.library_at.1, "this library has no component: a unit is the component it offers (`component Piece(…) { … }`)".to_owned())),
            _ => return Err(at(mine.library_at.0, mine.library_at.1, format!("this library has several components ({}): say which one is mounted", names()))),
        },
    };
    let (comp, params, comp_line, comp_col) = chosen.clone();
    if let Some((name, l, c)) = mine.props.first() {
        return Err(at(*l, *c, format!("'{name}' is a property of the whole library, one for every instance of the unit: declare it inside `{comp}` (each instance has its own), or make it a `fact` of its interface")));
    }

    // Each parameter: how the host passes it.
    let mut passed = Vec::new();
    for (name, kind, fallback) in &params {
        let p = match kind.as_deref() {
            None | Some("number") | Some("bool") => Passed::Number(fallback.as_deref().and_then(number_of).unwrap_or(0.0)),
            Some("color") => Passed::Color,
            Some("text") => Passed::Text,
            Some(other) => {
                return Err(at(comp_line, comp_col, format!("parameter '{name}' of '{comp}' is {other}: a unit's parameters are numbers, yes/no, colours or texts. What else it needs comes through its interface (`model`, `event`, `image` declared in the library)")));
            }
        };
        passed.push((name.clone(), p));
    }

    // The host, written beside the unit (its relative paths are the unit's).
    let dir = whole.parent().unwrap_or(Path::new("/")).to_owned();
    let stem = whole.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let host = dir.join(format!(".{stem}.unit-host.plm"));
    let mut lines: Vec<String> = vec![format!("import \"{stem}\""), "scene UnitHost {".into(), "    surface { size: 1000, 1000 }".into(), format!("    model {ROWS} max 1 {{ on: number }}")];
    let mut args = Vec::new();
    for (name, p) in &passed {
        match p {
            Passed::Number(v) => {
                lines.push(format!("    prop {PARAM}{name} = {v}"));
                args.push(format!("{name}: {PARAM}{name}"));
            }
            Passed::Color => {
                for c in ["r", "g", "b"] {
                    lines.push(format!("    prop {PARAM}{name}__{c} = 0"));
                }
                args.push(format!("{name}: rgb({PARAM}{name}__r, {PARAM}{name}__g, {PARAM}{name}__b)"));
            }
            Passed::Text => {
                lines.push(format!("    text {PARAM}{name} = \"\""));
                args.push(format!("{name}: {PARAM}{name}"));
            }
        }
    }
    lines.push("    column {".into());
    lines.push(format!("        for {ROW_VAR} in {ROWS} {{"));
    lines.push(format!("            {comp}({})", args.join(", ")));
    let call_line = lines.len();
    lines.push("        }".into());
    lines.push("    }".into());
    lines.push("}".into());
    let host_source = lines.join("\n") + "\n";

    let _guard = HostGuard;
    UNIT_HOST.with(|u| *u.borrow_mut() = Some(UnitHost { line: call_line, on_fact: format!("{ROWS}.0.on"), ..Default::default() }));
    let host_s = host.to_string_lossy().into_owned();
    let read = super::read_with(&host_s, vec![(host.clone(), host_source)]);
    let state = UNIT_HOST.with(|u| u.borrow_mut().take()).unwrap_or_default();
    let (mut scene, files) = match read {
        Ok(r) => r,
        Err((mut errors, files)) => {
            for f in &mut errors {
                if f.line / PER_FILE == 0 {
                    // The host's own line: what the unit is, said where its component is (the unit is file 1).
                    f.message = format!("'{comp}' cannot be mounted as a unit: {}", f.message);
                    f.line = comp_line + PER_FILE;
                    f.col = comp_col;
                } else if let Some((name, kind)) = unknown_name(&f.message) {
                    f.message = unseen(name, &comp, kind);
                }
            }
            return Err(formatted(&errors, &files));
        }
    };
    let comp_at = |m: String| at(comp_line, comp_col, m);
    if scene.lazy.protos.len() != 1 {
        let why = state.refused.unwrap_or_else(|| "it is not drawn where a unit is mounted".to_owned());
        return Err(comp_at(format!("'{comp}' cannot be compiled as a unit: {why}")));
    }
    let mut proto = scene.lazy.protos.pop().unwrap();
    if !proto.springs.is_empty() {
        return Err(comp_at(format!("'{comp}' cannot be compiled as a unit: it gives springs to what is around it")));
    }

    // What each file of the unit declares: its own (file 1) and its imports' (2…). The host is file 0.
    let unit_files: Vec<PathBuf> = files.iter().skip(1).cloned().collect();
    // Its interface and its imports' by the names they have in the scene (`NAME` or `Library.NAME`),
    // and the name each is mounted by: `iface.NAME` (its own) or `iface.Library.NAME` (an import's).
    // A model is a prefix: `items.0.name`, `items.count`.
    let mut known: Vec<(String, String, bool)> = Vec::new();
    for (k, f) in unit_files.iter().enumerate() {
        let text = if k == 0 { source.clone() } else { inputs::read_to_string(f).unwrap_or_default() };
        if let Ok(d) = declared(f, &text, k + 1) {
            if k > 0 {
                if let Some((name, _, _)) = d.props.first() {
                    return Err(comp_at(format!("'{name}' is a property of the whole library {}, one for every instance of the unit: it cannot be part of a unit yet", f.display())));
                }
            }
            let lib = d.library.clone();
            let mounted = |n: &str| if k == 0 { format!("iface.{n}") } else { format!("iface.{lib}.{n}") };
            for n in d.texts.iter().chain(&d.facts).chain(&d.events).chain(&d.images) {
                known.push((n.clone(), mounted(n), false));
                known.push((format!("{lib}.{n}"), mounted(n), false));
            }
            for n in &d.models {
                known.push((n.clone(), mounted(n), true));
                known.push((format!("{lib}.{n}"), mounted(n), true));
            }
        }
    }
    let iface_of = |n: &str| -> Option<String> {
        known.iter().find_map(|(scene_name, mounted, prefix)| {
            if n == scene_name {
                Some(mounted.clone())
            } else if *prefix && n.starts_with(scene_name.as_str()) && n[scene_name.len()..].starts_with('.') {
                Some(format!("{mounted}{}", &n[scene_name.len()..]))
            } else {
                None
            }
        })
    };

    // Everything it reads outside itself.
    let mut ids = IdCollector::default();
    for i in &proto.instrs {
        ids.instr(i);
    }
    for b in &proto.behaviors {
        ids.behavior(b);
    }
    for z in &proto.zones {
        ids.zone(z);
    }
    for r in &proto.rules {
        ids.rule(r);
    }
    for zb in &proto.zblocks {
        ids.expr(&zb.z);
    }
    for &(_, h, p) in &proto.zone_springs {
        ids.props.insert(h.0);
        ids.props.insert(p.0);
    }
    let own_props = proto.src_props..proto.src_props + proto.props.len();
    let own_facts = proto.src_facts..proto.src_facts + proto.facts.len();

    let param_name = |n: &str| -> Option<String> {
        let rest = n.strip_prefix(PARAM)?;
        Some(match rest.rsplit_once("__") {
            Some((p, c)) if ["r", "g", "b"].contains(&c) => format!("param.{p}.{c}"),
            _ => format!("param.{rest}"),
        })
    };
    let mut bad: Option<String> = None;
    let mut name_of = |n: &str| -> Option<String> {
        if let Some(p) = param_name(n) {
            return Some(p);
        }
        if let Some(i) = iface_of(n) {
            return Some(i);
        }
        if is_global(n) {
            return Some(n.to_owned());
        }
        bad.get_or_insert_with(|| n.to_owned());
        None
    };

    let mut ext_props = Vec::new();
    for p in ids.props.iter().copied().collect::<BTreeSet<_>>() {
        let id = PropId(p);
        if id == SIZE_W_PLACEHOLDER || id == SIZE_H_PLACEHOLDER || own_props.contains(&(p as usize)) {
            continue;
        }
        let n = scene.props.get(p as usize).map_or("", |x| x.0);
        if let Some(named) = name_of(n) {
            ext_props.push((id, named));
        }
    }
    let mut ext_facts = Vec::new();
    for f in ids.facts.iter().copied().collect::<BTreeSet<_>>() {
        if own_facts.contains(&(f as usize)) {
            continue;
        }
        let n = scene.facts.get(f as usize).map_or("", |x| x.0);
        if let Some(named) = name_of(n) {
            ext_facts.push((FactId(f), named));
        }
    }
    let mut ext_texts = Vec::new();
    for t in ids.texts.iter().copied().collect::<BTreeSet<_>>() {
        let n = scene.texts.get(t as usize).map_or("", |x| x.0);
        if let Some(named) = name_of(n) {
            ext_texts.push((TextId(t), named));
        }
    }
    let mut ext_images = Vec::new();
    for i in ids.images.iter().copied().collect::<BTreeSet<_>>() {
        let n = state.images.iter().find(|(_, k)| *k == i).map(|(n, _)| n.clone()).unwrap_or_default();
        if let Some(named) = name_of(&n) {
            ext_images.push((ImageId(i), named));
        }
    }
    let mut ext_signals = Vec::new();
    for s in signals_of(&proto.rules) {
        let n = scene.signals.get(s as usize).map_or("", |x| x.0);
        if let Some(named) = name_of(n) {
            ext_signals.push((s, named));
        }
    }
    drop(name_of);
    if let Some(n) = bad {
        // Where it is read in the unit, if it can be found written there.
        let (l, c) = written_at(&source, &n).map_or((comp_line, comp_col), |(l, c)| (l, c));
        return Err(at(l, c, unseen(&n, &comp, "fact")));
    }

    let (row_var, row_model, row_k, row_keyed, row_count) = UnitProto::neutral_row();
    proto.row_var = row_var;
    proto.row_model = row_model;
    proto.row_k = row_k;
    proto.row_keyed = row_keyed;
    proto.row_count = row_count;
    proto.ext_props = ext_props;
    proto.ext_facts = ext_facts;
    proto.ext_texts = ext_texts;
    proto.ext_images = ext_images;

    let logic = whole.with_extension("luau");
    let iface = UnitIface {
        component: comp,
        params: passed
            .iter()
            .zip(&params)
            .map(|((name, p), (_, _, fallback))| Param {
                name: name.clone(),
                default: match p {
                    Passed::Number(_) => fallback.as_deref().and_then(number_of),
                    _ => None,
                },
            })
            .collect(),
        texts: mine.texts,
        facts: mine.facts,
        models: mine.models,
        events: mine.events,
        logic: inputs::is_file(&logic).then_some(logic),
        imports: unit_files.iter().skip(1).filter(|f| !f.to_string_lossy().starts_with("pleamar:")).cloned().collect(),
    };
    Ok(UnitProto { key: UnitKey([0, 0]), iface, proto, ext_signals })
}

/// The signals a prototype's rules hear and emit.
fn signals_of(rules: &[Rule]) -> Vec<u32> {
    let mut out = BTreeSet::new();
    for r in rules {
        if let Trigger::On(s) = &r.when {
            out.insert(s.0);
        }
        for e in &r.effects {
            match e {
                Effect::Signal(s, _) | Effect::SignalWith(s, _) => {
                    out.insert(s.0);
                }
                _ => {}
            }
        }
    }
    out.into_iter().collect()
}

/// Where `name` is first written in `source` as a whole word: (line, col), 1-based.
fn written_at(source: &str, name: &str) -> Option<(usize, usize)> {
    for (k, line) in source.lines().enumerate() {
        let mut from = 0;
        while let Some(i) = line[from..].find(name) {
            let at = from + i;
            let before = line[..at].chars().last();
            let after = line[at + name.len()..].chars().next();
            let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
            if !part(before) && !part(after) {
                return Some((k + 1, at + 1));
            }
            from = at + name.len();
        }
    }
    None
}

/// Whether the file is a library with at least one component (`units::is_unit_file`).
pub(crate) fn is_unit_file(path: &Path) -> bool {
    let Ok(source) = inputs::read_to_string(path) else { return false };
    declared(path, &source, 0).is_ok_and(|d| !d.components.is_empty())
}

/// `pleamar --check FILE` of a unit (`units::check`): each component compiled alone, its interface and
/// counts said, and the usual `: ok ·` line. The exit code.
pub(crate) fn check(path: &str) -> i32 {
    let file = Path::new(path);
    let Ok(source) = inputs::read_to_string(file) else {
        eprintln!("{path}: cannot read it");
        return 1;
    };
    let components: Vec<String> = declared(file, &source, 0).map(|d| d.components.into_iter().map(|c| c.0).collect()).unwrap_or_default();
    let mut errors = 0;
    let mut said = Vec::new();
    for c in &components {
        match compile_unit(file, Some(c)) {
            Ok(u) => {
                let i = &u.iface;
                let params: Vec<String> = i.params.iter().map(|p| match p.default {
                    Some(d) => format!("{} = {d}", p.name),
                    None => p.name.clone(),
                }).collect();
                let list = |v: &[String]| if v.is_empty() { "-".to_owned() } else { v.join(", ") };
                println!("unit   · {}({}) · texts {} · facts {} · models {} · events {}", i.component, params.join(", "), list(&i.texts), list(&i.facts), list(&i.models), list(&i.events));
                if let Some(l) = &i.logic {
                    println!("unit   · {}: its logic is {} (run per instance from F2)", i.component, l.display());
                }
                for f in &i.imports {
                    println!("unit   · {}: imports {}", i.component, f.display());
                }
                let p = &u.proto;
                said.push(format!("unit {} · {} instructions, {} properties, {} rules, {} zones", i.component, p.instrs.len(), p.props.len(), p.rules.len(), p.zones.len()));
            }
            Err(m) => {
                eprintln!("{m}");
                errors += 1;
            }
        }
    }
    if errors > 0 {
        eprintln!("{}", if errors == 1 { "one error".to_owned() } else { format!("{errors} errors") });
        return 1;
    }
    println!("{path}: ok · {}", said.join(" · "));
    0
}
