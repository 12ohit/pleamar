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
use crate::units::{Param, Shared, SharedKind, UnitIface, UnitKey, UnitProto};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The names the host gives its scaffolding: no unit can see them (they are not its own).
const ROWS: &str = "unit__rows";
const ROW_VAR: &str = "unit__";
const PARAM: &str = "unit__p__";
/// A shared colour's four channels in the host written for a unit (`unit__s__card__r`…): the
/// colour itself is a `let` of its bare name over them.
const SHARED: &str = "unit__s__";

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
    /// `prop`/`pose` at the library's top: in a unit, each instance has its own.
    props: Vec<(String, usize, usize)>,
    /// `gesture`/`layer` at the library's top: the scene's own (one pose, one player).
    moving: Vec<(&'static str, String, usize, usize)>,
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
    declared_tree(path, &entries, k)
}

fn declared_tree(path: &Path, entries: &[tree::Entry], k: usize) -> Result<Declared, CompileError> {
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
            "gesture" => d.moving.push(("gesture", name, n.line, n.col)),
            "layer" => d.moving.push(("layer", name, n.line, n.col)),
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

/// A parameter's default, worked out when the unit is compiled.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(f32),
    Color([f32; 4]),
    Text(String),
    /// The name of an image (one of the library's).
    Image(String),
}

/// A default that is a constant (`= 620`, `= -4`, `= yes`, `= #9ed6bd80`, `= "hello"`,
/// `= room * 2 + 4` over earlier parameters' defaults, `= logo` an image of the library): its
/// value. `Err`: what it is not.
fn constant(tokens: &[Token], earlier: &[(String, Value)], images: &[String]) -> Result<Value, String> {
    struct P<'a> {
        t: &'a [Token],
        i: usize,
        earlier: &'a [(String, Value)],
        images: &'a [String],
    }
    impl P<'_> {
        fn sym(&mut self, s: &str) -> bool {
            if matches!(self.t.get(self.i).map(|t| &t.kind), Some(TokenKind::Sym(x)) if *x == s) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn sum(&mut self) -> Result<Value, String> {
            let mut a = self.product()?;
            loop {
                let op = if self.sym("+") { '+' } else if self.sym("-") { '-' } else { return Ok(a) };
                let b = self.product()?;
                a = arith(a, op, b)?;
            }
        }
        fn product(&mut self) -> Result<Value, String> {
            let mut a = self.unary()?;
            loop {
                let op = if self.sym("*") { '*' } else if self.sym("/") { '/' } else { return Ok(a) };
                let b = self.unary()?;
                a = arith(a, op, b)?;
            }
        }
        fn unary(&mut self) -> Result<Value, String> {
            if self.sym("-") {
                return arith(Value::Number(0.0), '-', self.unary()?);
            }
            if self.sym("(") {
                let v = self.sum()?;
                return if self.sym(")") { Ok(v) } else { Err("a `(` without its `)`".to_owned()) };
            }
            let Some(t) = self.t.get(self.i) else { return Err("nothing".to_owned()) };
            self.i += 1;
            Ok(match &t.kind {
                TokenKind::Num(n) | TokenKind::Angle(n) | TokenKind::Dur(n) => Value::Number(*n),
                TokenKind::Color(k) => Value::Color(*k),
                TokenKind::Str(s) => Value::Text(s.clone()),
                TokenKind::Id(w) if w == "yes" || w == "true" => Value::Number(1.0),
                TokenKind::Id(w) if w == "no" || w == "false" => Value::Number(0.0),
                TokenKind::Id(w) => match self.earlier.iter().find(|(n, _)| n == w) {
                    Some((_, v)) => v.clone(),
                    None if self.images.contains(w) => Value::Image(w.clone()),
                    None => return Err(format!("'{w}', which is not a parameter before it")),
                },
                TokenKind::Sym(x) => return Err(format!("`{x}`")),
                TokenKind::Line => return Err("the end of the line".to_owned()),
            })
        }
    }
    fn arith(a: Value, op: char, b: Value) -> Result<Value, String> {
        match (a, b) {
            (Value::Number(a), Value::Number(b)) => Ok(Value::Number(match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                _ => a / b,
            })),
            _ => Err(format!("`{op}` over something that is not a number")),
        }
    }
    let mut p = P { t: tokens, i: 0, earlier, images };
    let v = p.sum()?;
    if p.i < tokens.len() {
        return Err("more after it".to_owned());
    }
    Ok(v)
}

/// How a parameter is passed by the host written for the unit.
enum Passed {
    /// A number (or yes/no): one host property, `param.NAME`.
    Number,
    /// A colour: four host properties, `param.NAME.r`, `.g`, `.b`, `.a`.
    Color,
    /// A text: one host live text, `param.NAME` (in `ext_texts`).
    Text,
    /// An image: one host image, `param.NAME` (in `ext_images`).
    Image,
    /// A spring: not passed; the unit is compiled with its default.
    Spring,
}

impl Passed {
    fn word(&self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Color => "color",
            Self::Text => "text",
            Self::Image => "image",
            Self::Spring => "spring",
        }
    }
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
    let seen = "a unit sees its own file, what it imports, its parameters, its interface (text/fact/model/event), the global facts and what its host shares";
    let shared = match kind {
        "colour" => "colour",
        "text" => "text",
        "fact" => "number",
        _ => "",
    };
    let share = if shared.is_empty() {
        String::new()
    } else {
        format!("; or, if the host has it for every piece it mounts (a theme's colour, a size), share it: `{shared} {short}` in a shared file the host names with `share \"shared.plm\"` (and the unit with its own `share` to be checked alone)")
    };
    if kind == "colour" {
        format!("'{name}' is not something this unit can see: {seen}. Pass it as a colour parameter (`{component}({short}: color)`){share}")
    } else {
        format!("'{name}' is not something this unit can see: {seen}. Pass it as a parameter (`{component}({short}: …)`) or declare it (`{kind} {short}`){share}")
    }
}

/// The word written at `line`:`col` (1-based) of `source`, if a name starts there.
fn word_at(source: &str, line: usize, col: usize) -> Option<String> {
    let l = source.lines().nth(line.checked_sub(1)?)?;
    let rest: String = l.chars().skip(col.checked_sub(1)?).take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.').collect();
    (!rest.is_empty() && !rest.starts_with(|c: char| c.is_ascii_digit())).then_some(rest)
}

/// The `let` the line declares, if it is one.
fn let_on_line(source: &str, line: usize) -> Option<String> {
    let l = source.lines().nth(line.checked_sub(1)?)?.trim_start();
    let rest = l.strip_prefix("let ")?;
    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    (!name.is_empty()).then_some(name)
}

/// Whether the file declares `name` as a colour: `let name = #…` (or `rgb(…)`, `mix(#…`), or a
/// `name: color` parameter.
fn declares_colour(source: &str, name: &str) -> bool {
    source.lines().any(|l| {
        let t = l.trim_start();
        let lets = t.strip_prefix("let ").and_then(|r| r.strip_prefix(name)).and_then(|r| r.trim_start().strip_prefix('=')).map(str::trim_start);
        lets.is_some_and(|v| v.starts_with('#') || v.starts_with("rgb(") || v.starts_with("mix(#"))
            || t.contains(&format!("({name}: color")) || t.contains(&format!(", {name}: color"))
    })
}

/// Whether the file declares `name` (a `let`, `prop`, `fact`, `text` or a parameter).
fn declared_in(source: &str, name: &str) -> bool {
    source.lines().any(|l| {
        let t = l.trim_start();
        ["let ", "prop ", "pose ", "fact ", "text "].iter().any(|k| t.strip_prefix(k).and_then(|r| r.strip_prefix(name)).is_some_and(|r| r.starts_with([' ', '=']) || r.is_empty()))
            || t.contains(&format!("({name}:")) || t.contains(&format!(", {name}:"))
    })
}

/// Whether `name` is read where a colour goes: after `color:`, or beside a colour written
/// (`mix(name, #fff, …)`, `if(c, name, #000)`).
fn used_as_colour(source: &str, name: &str) -> bool {
    let Ok(tokens) = super::tokens::tokenize(source) else { return false };
    let is_colour = |t: Option<&Token>| matches!(t.map(|t| &t.kind), Some(TokenKind::Color(_)));
    (0..tokens.len()).any(|i| {
        if !matches!(&tokens[i].kind, TokenKind::Id(w) if w == name) {
            return false;
        }
        let at = |k: isize| usize::try_from(i as isize + k).ok().and_then(|k| tokens.get(k));
        let after_color = matches!(at(-1).map(|t| &t.kind), Some(TokenKind::Sym(":"))) && matches!(at(-2).map(|t| &t.kind), Some(TokenKind::Id(w)) if w == "color" || w == "colour");
        after_color || is_colour(at(2)) || is_colour(at(-2))
    })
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

thread_local! {
    /// The units being compiled, outermost first: a unit that mounts another (`docs/design-units.md`
    /// 7.2) and how deep the nesting goes (two levels).
    static UNIT_STACK: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn unit_stack_depth() -> usize {
    UNIT_STACK.with(|s| s.borrow().len())
}

pub(crate) fn unit_stack_has(path: &Path) -> bool {
    UNIT_STACK.with(|s| s.borrow().iter().any(|p| p == path))
}

pub(crate) fn unit_stack() -> Vec<String> {
    UNIT_STACK.with(|s| s.borrow().iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect())
}

/// Puts the unit being compiled back off the stack when its reading ends.
struct StackGuard;
impl Drop for StackGuard {
    fn drop(&mut self) {
        UNIT_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// Restores the host's state when the reading ends, however it ends (a unit it mounts sets its own).
struct HostGuard(Option<UnitHost>);
impl Drop for HostGuard {
    fn drop(&mut self) {
        let before = self.0.take();
        UNIT_HOST.with(|u| *u.borrow_mut() = before);
    }
}

/// Read the exported signature and defaults without compiling the component.
fn signature(
    mine: &Declared,
    component: Option<&str>,
    at: impl Fn(usize, usize, String) -> String,
) -> Result<(String, usize, usize, Vec<(String, Passed)>, Vec<Option<Value>>), String> {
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
    let (comp, params, comp_line, comp_col) = chosen;
    // Each parameter: how the host passes it, and its default.
    let mut passed = Vec::new();
    let mut values: Vec<(String, Value)> = Vec::new();
    let mut defaults: Vec<Option<Value>> = Vec::new();
    for (name, kind, fallback) in params {
        let p = match kind.as_deref() {
            None | Some("number") | Some("bool") => Passed::Number,
            Some("color") => Passed::Color,
            Some("text") => Passed::Text,
            Some("image") => Passed::Image,
            Some("spring") => Passed::Spring,
            Some(other) => {
                let instead = match other {
                    "event" => "declare the event in the library (`event NAME ->`): it is its interface, mapped per instance",
                    "record" => "pass the record's fields one by one (numbers, texts), or declare a `model` in the library",
                    "gesture" => "gestures are the scene's own: a unit cannot play one",
                    _ => "what else it needs comes through its interface (`text`, `fact`, `model`, `event` declared in the library)",
                };
                return Err(at(*comp_line, *comp_col, format!("parameter '{name}' of '{comp}' is {other}: a unit's parameters are numbers, yes/no, colours, texts, images or springs; {instead}")));
            }
        };
        let default = match fallback {
            // A spring's default is read by the compiler (`~quick`): it is not passed.
            None | Some(_) if matches!(p, Passed::Spring) => None,
            None => None,
            Some(tokens) => Some(constant(tokens, &values, &mine.images).map_err(|why| {
                at(*comp_line, *comp_col, format!("the default of '{name}' of '{comp}' is not a constant ({why} is not): a unit is compiled alone, so a default is a number, yes/no, a colour (`#9ed6bd`, `#9ed6bd80`), a text (`\"…\"`), an image of the library, or `+ - * / ( )` over numbers and the parameters before it"))
            })?),
        };
        let fits = match (&p, &default) {
            (_, None) | (Passed::Spring, _) => true,
            (Passed::Number, Some(Value::Number(_))) | (Passed::Color, Some(Value::Color(_))) | (Passed::Text, Some(Value::Text(_))) => true,
            (Passed::Image, Some(Value::Image(_) | Value::Text(_))) => true,
            _ => false,
        };
        if !fits {
            return Err(at(*comp_line, *comp_col, format!("the default of '{name}' of '{comp}' is not {}", match p {
                Passed::Number => "a number",
                Passed::Color => "a colour",
                Passed::Text => "a text",
                Passed::Image => "an image of the library or a path (`\"pic.png\"`)",
                Passed::Spring => "a spring",
            })));
        }
        if matches!(p, Passed::Spring) && fallback.is_none() {
            return Err(at(*comp_line, *comp_col, format!("parameter '{name}' of '{comp}' is a spring without a default: a unit is compiled once, and its springs with it; give it one (`{name}: spring = quick`) and it is that spring in every instance")));
        }
        if let Some(v) = &default {
            values.push((name.clone(), v.clone()));
        }
        defaults.push(if matches!(p, Passed::Spring) { None } else { default });
        passed.push((name.clone(), p));
    }

    Ok((comp.clone(), *comp_line, *comp_col, passed, defaults))
}

pub(crate) fn interface_params(path: &Path, entries: &[tree::Entry], source: &str, component: &str) -> Result<Vec<Param>, String> {
    let at = |l, c, m| CompileError::at(l, c, m).with_source(&[(path.to_owned(), source.to_owned())]);
    let mine = declared_tree(path, entries, 0).map_err(|e| at(e.line, e.col, e.message))?;
    let (_, _, _, passed, defaults) = signature(&mine, Some(component), at)?;
    Ok(passed.into_iter().zip(defaults).map(|((name, kind), value)| {
        let mut p = Param { name, kind: kind.word().into(), ..Default::default() };
        match value {
            Some(Value::Number(v)) => p.default = Some(v),
            Some(Value::Color(v)) => p.color = Some(v),
            Some(Value::Text(v)) if matches!(kind, Passed::Image) => p.image = Some(v),
            Some(Value::Text(v)) => p.text = Some(v),
            Some(Value::Image(v)) => p.image = Some(v),
            None => {}
        }
        p
    }).collect())
}

pub(crate) fn compile_unit(path: &Path, component: Option<&str>, shared: Option<&Shared>) -> Result<UnitProto, String> {
    // Alone: not inside the reading of the host that mounts it (its rows cut, pages left out).
    super::rows::outside(|| compile_unit_alone(path, component, shared))
}

fn compile_unit_alone(path: &Path, component: Option<&str>, shared: Option<&Shared>) -> Result<UnitProto, String> {
    // The library written for an include is not a file (`include_units`).
    let written = super::include_units::virtual_source(path);
    let whole = match &written {
        Some(_) => path.to_owned(),
        None => inputs::canonical(path).map_err(|e| format!("{}: cannot read it: {e}", path.display()))?,
    };
    UNIT_STACK.with(|s| s.borrow_mut().push(whole.clone()));
    let _stack = StackGuard;
    // The names its host shares; alone, the ones its own `share "…"` names.
    let own_shared = match (shared, &written) {
        (Some(_), _) | (_, Some(_)) => None,
        (None, None) => crate::units::own_shared(&whole).transpose()?,
    };
    let shared = shared.or(own_shared.as_ref());
    let source = match written {
        Some(t) => t,
        None => inputs::read_to_string(&whole).map_err(|e| format!("{}: cannot read it: {e}", path.display()))?,
    };
    let alone = [(path.to_owned(), source.clone())];
    let mine = declared(&whole, &source, 0).map_err(|f| f.with_source(&alone))?;
    let at = |l: usize, c: usize, m: String| CompileError::at(l, c, m).with_source(&alone);
    let (comp, comp_line, comp_col, passed, defaults) = signature(&mine, component, &at)?;
    if let Some((what, name, l, c)) = mine.moving.first() {
        return Err(at(*l, *c, format!("'{name}' is a {what} of the library: gestures and layers are the scene's own (one pose, one player of gestures), and a unit cannot carry them yet. Move what it does into `{comp}` (rules, `prop`s with springs), or keep this library imported by the scene")));
    }

    // The host, written beside the unit (its relative paths are the unit's).
    let dir = whole.parent().unwrap_or(Path::new("/")).to_owned();
    let stem = whole.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let host = dir.join(format!(".{stem}.unit-host.plm"));
    let mut lines: Vec<String> = vec![format!("import \"{stem}\""), "scene UnitHost {".into(), "    surface { size: 1000, 1000 }".into(), format!("    model {ROWS} max 1 {{ on: number }}")];
    let mut args = Vec::new();
    for (name, p) in &passed {
        match p {
            Passed::Number => {
                lines.push(format!("    prop {PARAM}{name} = 0"));
                args.push(format!("{name}: {PARAM}{name}"));
            }
            Passed::Color => {
                for c in ["r", "g", "b", "a"] {
                    lines.push(format!("    prop {PARAM}{name}__{c} = 0"));
                }
                args.push(format!("{name}: rgb({PARAM}{name}__r, {PARAM}{name}__g, {PARAM}{name}__b, {PARAM}{name}__a)"));
            }
            Passed::Text => {
                lines.push(format!("    text {PARAM}{name} = \"\""));
                args.push(format!("{name}: {PARAM}{name}"));
            }
            Passed::Image => {
                lines.push(format!("    image {PARAM}{name} = icon \"unit-parameter\", 64, 64"));
                args.push(format!("{name}: {PARAM}{name}"));
            }
            Passed::Spring => {}
        }
    }
    // The shared names, as the host has them for the unit: by their bare names (a name the unit
    // declares itself is its own).
    let mut shared_names: Vec<(String, SharedKind)> = Vec::new();
    for (name, kind) in shared.map(|s| s.names.as_slice()).unwrap_or(&[]) {
        let own = mine.texts.contains(name) || mine.facts.contains(name) || mine.models.contains(name) || mine.events.contains(name) || mine.images.contains(name) || mine.props.iter().any(|p| &p.0 == name);
        if own || passed.iter().any(|(p, _)| p == name) {
            continue;
        }
        shared_names.push((name.clone(), *kind));
        match kind {
            SharedKind::Colour => {
                for c in ["r", "g", "b", "a"] {
                    lines.push(format!("    prop {SHARED}{name}__{c} = 0"));
                }
                lines.push(format!("    let {name} = rgb({SHARED}{name}__r, {SHARED}{name}__g, {SHARED}{name}__b, {SHARED}{name}__a)"));
            }
            SharedKind::Number => match super::include_units::host_spring(path, name) {
                Some(spring) => lines.push(format!("    prop {name} = 0 ~{spring}")),
                None => lines.push(format!("    prop {name} = 0")),
            },
            SharedKind::Bool | SharedKind::Fact => lines.push(format!("    fact {name} = 0")),
            SharedKind::Text => lines.push(format!("    text {name} = \"\"")),
            SharedKind::Image => lines.push(format!("    image {name} = icon \"unit-shared\", 64, 64")),
            // As the shared file writes them: a prop with its spring, an event with its values, a
            // model whole.
            SharedKind::Prop | SharedKind::Event | SharedKind::Model => {
                let d = shared.and_then(|s| s.decl(name)).map(str::to_owned).unwrap_or_else(|| format!("{} {name}", kind.word()));
                for l in d.lines() {
                    lines.push(format!("    {l}"));
                }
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

    let _guard = HostGuard(UNIT_HOST.with(|u| u.borrow_mut().take()));
    UNIT_HOST.with(|u| *u.borrow_mut() = Some(UnitHost { line: call_line, on_fact: format!("{ROWS}.0.on"), shared: shared.cloned(), ..Default::default() }));
    let host_s = host.to_string_lossy().into_owned();
    let read = super::read_with(&host_s, vec![(host.clone(), host_source)]);
    let state = UNIT_HOST.with(|u| u.borrow_mut().take()).unwrap_or_default();
    let (scene, files) = match read {
        Ok(r) => r,
        Err((mut errors, files)) => {
            let mut failed_lets: Vec<String> = Vec::new();
            let mut kept = Vec::new();
            for mut f in std::mem::take(&mut errors) {
                // Where the unit is used in the host written for it: that file is not the unit's.
                if let Some(k) = f.message.find(" (inside '").filter(|&k| f.message[k..].contains(".unit-host.plm")) {
                    f.message.truncate(k);
                }
                let text = files.get(f.line / PER_FILE).map_or("", |x| x.1.as_str());
                let here = word_at(text, f.line % PER_FILE, f.col);
                if f.line / PER_FILE == 0 {
                    // The host's own line: what the unit is, said where its component is (the unit is file 1).
                    f.message = format!("'{comp}' cannot be mounted as a unit: {}", f.message);
                    f.line = comp_line + PER_FILE;
                    f.col = comp_col;
                } else if let Some((name, kind)) = unknown_name(&f.message) {
                    let name = name.to_owned();
                    if let Some(l) = let_on_line(text, f.line % PER_FILE) {
                        failed_lets.push(l);
                    }
                    f.message = if declares_colour(text, &name) {
                        format!("'{name}' is a colour, read here where a number goes: in a `mix`, an `if` or a `pick` the first choice says whether it chooses colours or numbers (`mix(#a, #b, how much)`, `if(condition, #a, #b)`)")
                    } else if used_as_colour(text, &name) {
                        unseen(&name, &comp, "colour")
                    } else {
                        unseen(&name, &comp, kind)
                    };
                } else if f.message.starts_with("expected a colour here") {
                    match here {
                        // A `let` that could not be read before: its error is the one to say.
                        Some(w) if failed_lets.contains(&w) => continue,
                        Some(w) if declares_colour(text, &w) => {}
                        Some(w) if declared_in(text, &w) => f.message = format!("'{w}' is not a colour: {}", f.message),
                        Some(w) if w != "mix" && w != "if" && w != "pick" && w != "rgb" => f.message = unseen(&w, &comp, "colour"),
                        _ => {}
                    }
                }
                kept.push(f);
            }
            return Err(formatted(&kept, &files));
        }
    };
    let comp_at = |m: String| at(comp_line, comp_col, m);
    if scene.lazy.protos.len() != 1 {
        let why = state.refused.unwrap_or_else(|| "it is not drawn where a unit is mounted".to_owned());
        return Err(comp_at(format!("'{comp}' cannot be compiled as a unit: {why}")));
    }
    let proto = scene.lazy.protos[0].clone();
    // The units mounted inside this one (7.2), spliced into its prototype below.
    let inner = super::compiler::mount_statement::take_inner_drafts();

    // What each file of the unit declares: its own (file 1) and its imports' (2…). The host is file 0.
    // By the names they have in the scene (`NAME` or `Library.NAME`):
    // - its own file's texts, facts, events and models are its interface, mounted as `iface.NAME`;
    //   its imports' events and models too, as `iface.Library.NAME` (a model is a prefix:
    //   `items.0.name`, `items.count`);
    // - its imports' texts are its own (one per scene), their facts and every file's `prop`/`pose`
    //   each instance's own; every file's images its own (one per scene; a site may give another).
    let unit_files: Vec<PathBuf> = files.iter().skip(1).cloned().collect();
    let mut known: Vec<(String, String, bool)> = Vec::new();
    let (mut lib_props, mut import_facts, mut import_texts, mut images) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut text_values = Vec::new();
    let mut fact_values = Vec::new();
    let mut imported_logics: Vec<crate::units::ImportedLogic> = Vec::new();
    for (k, f) in unit_files.iter().enumerate() {
        let text = if k == 0 { source.clone() } else { inputs::read_to_string(f).unwrap_or_default() };
        let Ok(d) = declared(f, &text, k + 1) else { continue };
        if k > 0 {
            if let Some((what, name, _, _)) = d.moving.first() {
                return Err(comp_at(format!("'{name}' is a {what} of the library {} it imports: gestures and layers are the scene's own (one pose, one player of gestures), and a unit cannot carry them yet", f.display())));
            }
        }
        let lib = d.library.clone();
        let both = |n: &str| [n.to_owned(), format!("{lib}.{n}")];
        let mounted = |n: &str| if k == 0 { format!("iface.{n}") } else { format!("iface.{lib}.{n}") };
        for (n, _, _) in &d.props {
            lib_props.extend(both(n));
        }
        for n in &d.images {
            images.extend(both(n));
        }
        if k == 0 {
            for n in d.texts.iter().chain(&d.facts) {
                for x in both(n) {
                    known.push((x, mounted(n), false));
                }
            }
            for n in &d.texts {
                let v = both(n).iter().find_map(|x| scene.texts.iter().find(|t| t.0 == x.as_str()).map(|t| t.1.clone())).unwrap_or_default();
                text_values.push((n.clone(), v));
            }
            for n in &d.facts {
                let v = both(n).iter().find_map(|x| scene.facts.iter().find(|t| t.0 == x.as_str()).map(|t| t.1)).unwrap_or_default();
                fact_values.push((n.clone(), v));
            }
        } else {
            for n in &d.texts {
                import_texts.extend(both(n));
            }
            for n in &d.facts {
                import_facts.extend(both(n));
            }
            // A library it imports with a `.luau` beside it: its logic runs when the unit is
            // mounted, as it does when a scene imports it (7.2).
            let logic = f.with_extension("luau");
            if inputs::is_file(&logic) {
                let perms = scene.plugins.iter().find(|p| p.logic == logic || inputs::canonical(&p.logic).is_ok_and(|c| c == logic)).map(|p| p.permissions.clone()).unwrap_or_default();
                let text_values = d.texts.iter().map(|n| {
                    let v = both(n).iter().find_map(|x| scene.texts.iter().find(|t| t.0 == x.as_str()).map(|t| t.1.clone())).unwrap_or_default();
                    (n.clone(), v)
                }).collect();
                let fact_values = d.facts.iter().map(|n| {
                    let v = both(n).iter().find_map(|x| scene.facts.iter().find(|t| t.0 == x.as_str()).map(|t| t.1)).unwrap_or_default();
                    (n.clone(), v)
                }).collect();
                imported_logics.push(crate::units::ImportedLogic { library: lib.clone(), logic, permissions: perms, texts: d.texts.clone(), facts: d.facts.clone(), models: d.models.clone(), events: d.events.clone(), text_values, fact_values });
            }
        }
        for n in &d.events {
            for x in both(n) {
                known.push((x, mounted(n), false));
            }
        }
        for n in &d.models {
            for x in both(n) {
                known.push((x, mounted(n), true));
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
    for &(p, _) in &proto.springs {
        ids.props.insert(p.0);
    }
    for &(_, p) in &proto.prop_aliases {
        ids.props.insert(p.0);
    }
    let image_name = |i: u32| state.images.iter().find(|(_, k)| *k == i).map(|(n, _)| n.clone()).unwrap_or_default();
    // An image that shows what a text says reads that text.
    for &i in &ids.images.clone() {
        if let Some((ImageSource::Live(t), _)) = scene.images.get(i as usize) {
            ids.texts.insert(t.0);
        }
    }
    let own_props = proto.src_props..proto.src_props + proto.props.len();
    let own_facts = proto.src_facts..proto.src_facts + proto.facts.len();

    let param_name = |n: &str| -> Option<String> {
        let rest = n.strip_prefix(PARAM)?;
        Some(match rest.rsplit_once("__") {
            Some((p, c)) if ["r", "g", "b", "a"].contains(&c) => format!("param.{p}.{c}"),
            _ => format!("param.{rest}"),
        })
    };
    let shared_name = |n: &str| -> Option<String> {
        if let Some(rest) = n.strip_prefix(SHARED) {
            let (p, c) = rest.rsplit_once("__")?;
            return Some(format!("shared.{p}.{c}"));
        }
        // A model's records and counts (`items.3.name`, `items.count`) are its name's.
        let model = |x: &str| n.len() > x.len() && n.starts_with(x) && n[x.len()..].starts_with('.');
        shared_names.iter().any(|(x, k)| (x == n && *k != SharedKind::Colour) || (*k == SharedKind::Model && model(x))).then(|| format!("shared.{n}"))
    };
    let bad = std::cell::RefCell::new(None::<String>);
    let name_of = |n: &str| -> Option<String> {
        if let Some(p) = param_name(n) {
            return Some(p);
        }
        if let Some(p) = shared_name(n) {
            return Some(p);
        }
        if let Some(i) = iface_of(n) {
            return Some(i);
        }
        for d in &inner {
            let own = format!("{}.", d.name);
            if n.starts_with(own.as_str()) {
                return Some(format!("iface.{n}"));
            }
            let inside = format!(".{}.", d.name);
            if let Some(k) = n.find(&inside) {
                return Some(format!("iface.{}", &n[k + 1..]));
            }
        }
        if is_global(n) {
            return Some(n.to_owned());
        }
        bad.borrow_mut().get_or_insert_with(|| n.to_owned());
        None
    };
    let sorted = |set: &std::collections::HashSet<u32>| set.iter().copied().collect::<BTreeSet<u32>>();

    // Properties: its own first (`0..`), then the libraries' (each instance's own), then the outside.
    let mut r = crate::lazy::Renumber::default();
    let mut new_props = Vec::new();
    let mut outside_props = Vec::new();
    for p in sorted(&ids.props) {
        let id = PropId(p);
        if id == SIZE_W_PLACEHOLDER || id == SIZE_H_PLACEHOLDER || own_props.contains(&(p as usize)) {
            continue;
        }
        let Some(&(n, v, spring)) = scene.props.get(p as usize) else {
            bad.borrow_mut().get_or_insert_with(|| format!("property {p}"));
            continue;
        };
        if lib_props.contains(n) {
            r.props.push((p, (proto.props.len() + new_props.len()) as u32));
            new_props.push((n, v, spring));
        } else if let Some(named) = name_of(n) {
            outside_props.push((p, named));
        }
    }
    let props_local = proto.props.len() + new_props.len();
    let mut ext_props = Vec::new();
    for (k, (p, named)) in outside_props.into_iter().enumerate() {
        let to = (props_local + k) as u32;
        r.props.push((p, to));
        ext_props.push((PropId(to), named));
    }
    // Facts: its own, then its imports' (each instance's own), then the outside.
    let mut new_facts = Vec::new();
    let mut outside_facts = Vec::new();
    for f in sorted(&ids.facts) {
        if own_facts.contains(&(f as usize)) {
            continue;
        }
        let Some(&(n, v)) = scene.facts.get(f as usize) else {
            bad.borrow_mut().get_or_insert_with(|| format!("fact {f}"));
            continue;
        };
        if import_facts.contains(n) {
            r.facts.push((f, (proto.facts.len() + new_facts.len()) as u32));
            new_facts.push((n, v));
        } else if let Some(named) = name_of(n) {
            outside_facts.push((f, named));
        }
    }
    let facts_local = proto.facts.len() + new_facts.len();
    let mut ext_facts = Vec::new();
    for (k, (f, named)) in outside_facts.into_iter().enumerate() {
        let to = (facts_local + k) as u32;
        r.facts.push((f, to));
        ext_facts.push((FactId(to), named));
    }
    // Texts: its imports' (its own, `0..`), then the outside.
    let mut own_texts = Vec::new();
    let mut outside_texts = Vec::new();
    for t in sorted(&ids.texts) {
        let Some((n, v)) = scene.texts.get(t as usize) else {
            bad.borrow_mut().get_or_insert_with(|| format!("text {t}"));
            continue;
        };
        if import_texts.contains(*n) {
            r.texts.push((t, own_texts.len() as u32));
            own_texts.push((n.to_string(), v.clone()));
        } else if let Some(named) = name_of(n) {
            outside_texts.push((t, named));
        }
    }
    let mut ext_texts = Vec::new();
    for (k, (t, named)) in outside_texts.into_iter().enumerate() {
        let to = (own_texts.len() + k) as u32;
        r.texts.push((t, to));
        ext_texts.push((TextId(to), named));
    }
    // Images: the libraries' (its own, `0..`, and an image parameter's default path), then the outside.
    let mut own_images: Vec<(String, ImageSource, (u32, u32))> = Vec::new();
    let mut outside_images = Vec::new();
    for i in sorted(&ids.images) {
        let n = image_name(i);
        match scene.images.get(i as usize) {
            Some((source, size)) if images.contains(&n) => {
                r.images.push((i, own_images.len() as u32));
                own_images.push((n, source.clone(), *size));
            }
            _ => {
                if let Some(named) = name_of(&n) {
                    outside_images.push((i, named));
                }
            }
        }
    }
    let mut params_out = Vec::new();
    for ((name, p), default) in passed.iter().zip(defaults) {
        let mut q = Param { name: name.clone(), ..Default::default() };
        q.kind = p.word().to_owned();
        match default {
            Some(Value::Number(v)) => q.default = Some(v),
            Some(Value::Color(k)) => q.color = Some(k),
            Some(Value::Text(t)) if matches!(p, Passed::Image) => {
                // A path, from the unit's folder: an image of its own, `param.NAME`.
                let own = format!("param.{name}");
                own_images.push((own.clone(), ImageSource::File(dir.join(&t)), (64, 64)));
                q.image = Some(own);
            }
            Some(Value::Text(t)) => q.text = Some(t),
            Some(Value::Image(n)) => {
                // One of the library's images: its own, whether it draws it itself or not.
                let at = state.images.iter().find(|(x, _)| *x == n || x.ends_with(&format!(".{n}"))).map(|(_, k)| *k);
                if let Some(k) = at {
                    let full = image_name(k);
                    if !own_images.iter().any(|(x, _, _)| *x == full) {
                        if let Some((source, size)) = scene.images.get(k as usize) {
                            own_images.push((full.clone(), source.clone(), *size));
                        }
                    }
                    q.image = Some(full);
                }
            }
            None => {}
        }
        params_out.push(q);
    }
    let mut ext_images = Vec::new();
    for (k, (i, named)) in outside_images.into_iter().enumerate() {
        let to = (own_images.len() + k) as u32;
        r.images.push((i, to));
        ext_images.push((ImageId(to), named));
    }
    // An image that shows a text: that text as the unit has it.
    for (_, source, _) in &mut own_images {
        if let ImageSource::Live(t) = source {
            if let Some(&(_, to)) = r.texts.iter().find(|(from, _)| *from == t.0) {
                *t = TextId(to);
            }
        }
    }
    // Signals: every one by its name (`iface.NAME`, or a global), numbered in order. A signal of its
    // own that carries an instance's marks (`lcq#unit__0#Piece1`: an `input`'s `submit`, raised inside
    // the unit) is the host's under a name of its own, so it is closed and two units do not share it.
    let unit_tag: String = whole.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let (signals, shaders) = crate::lazy::signals_and_shaders(&proto);
    let mut ext_signals = Vec::new();
    for s in signals {
        let n = scene.signals.get(s as usize).map_or("", |x| x.0);
        let named = name_of(n).or_else(|| {
            let base = n.split('#').next().unwrap_or(n);
            (!base.is_empty()).then(|| format!("unit.{unit_tag}.{base}"))
        });
        if let Some(named) = named {
            r.signals.push((s, ext_signals.len() as u32));
            ext_signals.push((ext_signals.len() as u32, named));
        }
    }
    // Shaders: its own, `0..`.
    let mut own_shaders = Vec::new();
    for s in shaders {
        match scene.shaders.get(s as usize) {
            Some(x) => {
                r.shaders.push((s, own_shaders.len() as u32));
                own_shaders.push(x.clone());
            }
            None => {
                bad.borrow_mut().get_or_insert_with(|| format!("shader {s}"));
            }
        }
    }
    if let Some(n) = bad.into_inner() {
        // Where it is read in the unit, if it can be found written there.
        let (l, c) = written_at(&source, &n).map_or((comp_line, comp_col), |(l, c)| (l, c));
        return Err(at(l, c, unseen(&n, &comp, "fact")));
    }

    // What of the libraries' each instance has of its own has to be moved by the instance only: a
    // binding, a rule or a layer outside the component would not reach it.
    let mut outside = IdCollector::default();
    for b in &scene.behaviors {
        outside.behavior(b);
    }
    for rule in &scene.rules {
        outside.rule(rule);
    }
    let moved = r.props.iter().filter(|&&(_, to)| (to as usize) >= proto.props.len() && (to as usize) < props_local).find(|(from, _)| outside.props.contains(from)).map(|&(from, _)| scene.props[from as usize].0);
    let moved = moved.or_else(|| r.facts.iter().filter(|&&(_, to)| (to as usize) >= proto.facts.len() && (to as usize) < facts_local).find(|(from, _)| outside.facts.contains(from)).map(|&(from, _)| scene.facts[from as usize].0));
    if let Some(n) = moved {
        return Err(comp_at(format!("'{n}' of the library is each instance's own in a unit, and something of the library outside `{comp}` (a binding, a rule) moves it: that cannot be part of a unit yet; move it inside `{comp}`")));
    }

    r.props_at = 0;
    r.facts_at = 0;
    let mut proto = crate::lazy::renumbered(&proto, &r);
    proto.props.extend(new_props);
    proto.facts.extend(new_facts);
    // A spring it gives a library's `prop` is that property's own now.
    let mut springs = Vec::new();
    for (p, s) in std::mem::take(&mut proto.springs) {
        match proto.props.get_mut(p.0 as usize) {
            Some(q) => q.2 = s,
            None => springs.push((p, s)),
        }
    }
    if !springs.is_empty() {
        return Err(comp_at(format!("'{comp}' cannot be compiled as a unit: it gives springs to what is around it")));
    }

    let (row_var, row_model, row_k, row_keyed, row_count) = UnitProto::neutral_row();
    proto.row_var = row_var;
    proto.row_model = row_model;
    proto.row_k = row_k;
    proto.row_keyed = row_keyed;
    proto.row_count = row_count;
    // The units mounted inside this one: their prototypes spliced where each was written.
    for (k, d) in inner.iter().enumerate() {
        splice_inner(&mut proto, &mut ext_props, &mut ext_facts, &mut ext_texts, &mut ext_images, &mut ext_signals, &mut own_texts, &mut own_images, &mut own_shaders, d, k)
            .map_err(|why| comp_at(format!("'{}' cannot be mounted inside '{}': {why}", d.unit.iface.component, comp)))?;
    }
    proto.ext_props = ext_props;
    proto.ext_facts = ext_facts;
    proto.ext_texts = ext_texts;
    proto.ext_images = ext_images;

    // Closed: nothing named by a number of the compile it was made in (`lazy::leaks`).
    let numbers: Vec<u32> = ext_signals.iter().map(|(k, _)| *k).collect();
    let leaked = crate::lazy::leaks(&proto, own_texts.len(), own_images.len(), &numbers, own_shaders.len());
    if !leaked.is_empty() {
        return Err(comp_at(format!("'{comp}' cannot be compiled as a unit: what it is made of names outside it by number ({}); this is a fault of pleamar, not of the unit", leaked.join(", "))));
    }

    let logic = whole.with_extension("luau");
    let mut iface = UnitIface {
        component: comp,
        params: params_out,
        texts: mine.texts,
        facts: mine.facts,
        models: mine.models,
        events: mine.events,
        permissions: scene.plugins.iter().find(|p| p.logic == logic || inputs::canonical(&p.logic).is_ok_and(|c| c == logic)).map(|p| p.permissions.clone()).unwrap_or_default(),
        logic: inputs::is_file(&logic).then_some(logic),
        imports: unit_files.iter().skip(1).filter(|f| !f.to_string_lossy().starts_with("pleamar:")).cloned().collect(),
        text_values,
        fact_values,
        shared: shared.map(|s| s.names.clone()).unwrap_or_default(),
        imported_logics,
    };
    // What a nested unit offers is the outer one's too, under its name (`NAME.x`).
    let mut fonts = scene.fonts.clone();
    for d in &inner {
        let n = &d.name;
        let i = &d.unit.iface;
        for t in &i.texts {
            iface.texts.push(format!("{n}.{t}"));
        }
        for f in &i.facts {
            iface.facts.push(format!("{n}.{f}"));
        }
        for m in &i.models {
            iface.models.push(format!("{n}.{m}"));
        }
        for e in &i.events {
            iface.events.push(format!("{n}.{e}"));
        }
        for (t, v) in &i.text_values {
            iface.text_values.push((format!("{n}.{t}"), v.clone()));
        }
        for (f, v) in &i.fact_values {
            iface.fact_values.push((format!("{n}.{f}"), *v));
        }
        iface.imports.push(d.path.clone());
        iface.imports.extend(i.imports.iter().cloned());
        for f in &d.unit.fonts {
            if !fonts.contains(f) {
                fonts.push(f.clone());
            }
        }
    }
    iface.imports.sort();
    iface.imports.dedup();
    Ok(UnitProto { key: UnitKey([0, 0]), iface, proto: std::sync::Arc::new(proto), ext_signals, own_texts, own_images, shaders: own_shaders, fonts, assets: scene.attachments.iter().map(|f| (f.clone(), 0)).collect(), files_key: None, cut: Default::default() })
}

/// Shifts the zones a trigger names by `base` (an inner unit's zones, appended after the outer's).
fn shift_trigger_zones(t: &mut Trigger, base: u32) {
    let z = |z: &mut ZoneId| z.0 += base;
    match t {
        Trigger::Enter(a) | Trigger::Leave(a) | Trigger::Press(a) | Trigger::Double(a) | Trigger::Grab(a)
        | Trigger::Release(a) | Trigger::Wheel(a) | Trigger::Pinch(a) | Trigger::Drag(a) | Trigger::Throw(a)
        | Trigger::Receive(a) | Trigger::Carry(a) => z(a),
        Trigger::PressWith(a, _) => z(a),
        Trigger::Hold { zone, .. } => z(zone),
        Trigger::Above { zone, also, .. } | Trigger::Away { zone, also, .. } => {
            z(zone);
            for a in also {
                z(a);
            }
        }
        Trigger::Key(_) | Trigger::KeyUp(_) | Trigger::Submit(_) | Trigger::Idle { .. } | Trigger::Every { .. }
        | Trigger::Change(_) | Trigger::Still { .. } | Trigger::On(_) | Trigger::FocusGained | Trigger::FocusLost => {}
    }
}

fn shift_effect_zones(e: &mut Effect, base: u32) {
    if let Effect::Ripple(z) = e {
        z.0 += base;
    }
}

/// Splices the prototype of a unit mounted inside a unit (`docs/design-units.md` 7.2) into the
/// outer one at the place the mount was written, giving it the outer prototype's measured-size
/// properties and appending what it has of its own. Its interface (`iface.x`) becomes the outer
/// one's `iface.NAME.x`.
#[allow(clippy::too_many_arguments)]
fn splice_inner(
    proto: &mut crate::lazy::LazyProto,
    ext_props: &mut Vec<(PropId, String)>,
    ext_facts: &mut Vec<(FactId, String)>,
    ext_texts: &mut Vec<(TextId, String)>,
    ext_images: &mut Vec<(ImageId, String)>,
    ext_signals: &mut Vec<(u32, String)>,
    own_texts: &mut Vec<(String, String)>,
    own_images: &mut Vec<(String, ImageSource, (u32, u32))>,
    shaders: &mut Vec<crate::shaders::UserShader>,
    d: &super::compiler::mount_statement::InnerDraft,
    k: usize,
) -> Result<(), String> {
    let inner = &d.unit;
    let ip = &d.unit.proto;
    let name = &d.name;
    // Room for the inner unit's own names among the outer one's: its external names move past them
    // (the own ones are `0..len`, the outside ones after, as a closed unit has them).
    let n_props = ip.props.len();
    let n_facts = ip.facts.len();
    let n_texts = inner.own_texts.len();
    let n_images = inner.own_images.len();
    let n_shaders = inner.shaders.len();
    let n_signals = inner.ext_signals.len();
    let mut ro = crate::lazy::Renumber::default();
    for (id, _) in ext_props.iter() {
        ro.props.push((id.0, id.0 + n_props as u32));
    }
    for (id, _) in ext_facts.iter() {
        ro.facts.push((id.0, id.0 + n_facts as u32));
    }
    for (id, _) in ext_texts.iter() {
        ro.texts.push((id.0, id.0 + n_texts as u32));
    }
    for (id, _) in ext_images.iter() {
        ro.images.push((id.0, id.0 + n_images as u32));
    }
    for (id, _) in ext_signals.iter() {
        ro.signals.push((*id, *id + n_signals as u32));
    }
    for i in 0..shaders.len() as u32 {
        ro.shaders.push((i, i + n_shaders as u32));
    }
    if !ro.props.is_empty() || !ro.facts.is_empty() || !ro.texts.is_empty() || !ro.images.is_empty() || !ro.signals.is_empty() || !ro.shaders.is_empty() {
        let (src_props, src_facts) = (proto.src_props, proto.src_facts);
        let mut shifted = crate::lazy::renumbered(proto, &ro);
        shifted.src_props = src_props;
        shifted.src_facts = src_facts;
        *proto = shifted;
        for (id, _) in ext_props.iter_mut() {
            id.0 += n_props as u32;
        }
        for (id, _) in ext_facts.iter_mut() {
            id.0 += n_facts as u32;
        }
        for (id, _) in ext_texts.iter_mut() {
            id.0 += n_texts as u32;
        }
        for (id, _) in ext_images.iter_mut() {
            id.0 += n_images as u32;
        }
        for (id, _) in ext_signals.iter_mut() {
            *id += n_signals as u32;
        }
        for (_, source, _) in own_images.iter_mut() {
            if let ImageSource::Live(t) = source {
                if let Some(&(_, to)) = ro.texts.iter().find(|(a, _)| *a == t.0) {
                    *t = TextId(to);
                }
            }
        }
    }
    let (base_props, base_facts, base_texts, base_images, base_shaders, base_signals, base_zones) = (
        proto.props.len(),
        proto.facts.len(),
        own_texts.len(),
        own_images.len(),
        shaders.len(),
        ext_signals.len(),
        proto.zones.len(),
    );
    let ext_props_at = base_props + n_props + ext_props.len();
    let ext_facts_at = base_facts + n_facts + ext_facts.len();
    let ext_texts_at = base_texts + n_texts + ext_texts.len();
    let ext_images_at = base_images + n_images + ext_images.len();
    let ext_signals_at = base_signals + n_signals + ext_signals.len();
    let map_name = |n: &str| -> String {
        match n.strip_prefix("iface.") {
            Some(bare) => format!("iface.{name}.{bare}"),
            None => n.to_owned(),
        }
    };
    let mut r = crate::lazy::Renumber {
        props_at: base_props,
        facts_at: base_facts,
        size_w: Some(d.size_w),
        size_h: Some(d.size_h),
        ..Default::default()
    };
    for (i, (id, _)) in ip.ext_props.iter().enumerate() {
        r.props.push((id.0, (ext_props_at + i) as u32));
    }
    for (i, (id, _)) in ip.ext_facts.iter().enumerate() {
        r.facts.push((id.0, (ext_facts_at + i) as u32));
    }
    for t in 0..inner.own_texts.len() as u32 {
        r.texts.push((t, base_texts as u32 + t));
    }
    for (i, (id, _)) in ip.ext_texts.iter().enumerate() {
        r.texts.push((id.0, (ext_texts_at + i) as u32));
    }
    for i in 0..inner.own_images.len() as u32 {
        r.images.push((i, base_images as u32 + i));
    }
    for (i, (id, _)) in ip.ext_images.iter().enumerate() {
        r.images.push((id.0, (ext_images_at + i) as u32));
    }
    for (i, (sid, _)) in inner.ext_signals.iter().enumerate() {
        r.signals.push((*sid, (ext_signals_at + i) as u32));
    }
    for i in 0..inner.shaders.len() as u32 {
        r.shaders.push((i, base_shaders as u32 + i));
    }
    let mut t = crate::lazy::renumbered(ip, &r);
    // Its own texts and images, shifted; an image that shows a text reads it where it now is.
    let text_at = |t: u32| r.texts.iter().find(|(a, _)| *a == t).map_or(t, |&(_, b)| b);
    own_images.extend(inner.own_images.iter().map(|(n, source, size)| {
        let source = match source {
            ImageSource::Live(t) => ImageSource::Live(TextId(text_at(t.0))),
            other => other.clone(),
        };
        (n.clone(), source, *size)
    }));
    own_texts.extend(inner.own_texts.iter().cloned());
    shaders.extend(inner.shaders.iter().cloned());
    for (i, (id, n)) in ip.ext_props.iter().enumerate() {
        ext_props.push((PropId((ext_props_at + i) as u32), map_name(n)));
        let _ = id;
    }
    for (i, (id, n)) in ip.ext_facts.iter().enumerate() {
        ext_facts.push((FactId((ext_facts_at + i) as u32), map_name(n)));
        let _ = id;
    }
    for (i, (id, n)) in ip.ext_texts.iter().enumerate() {
        ext_texts.push((TextId((ext_texts_at + i) as u32), map_name(n)));
        let _ = id;
    }
    for (i, (id, n)) in ip.ext_images.iter().enumerate() {
        ext_images.push((ImageId((ext_images_at + i) as u32), map_name(n)));
        let _ = id;
    }
    for (i, (id, n)) in inner.ext_signals.iter().enumerate() {
        ext_signals.push(((ext_signals_at + i) as u32, map_name(n)));
        let _ = id;
    }
    // Its zones, after the outer's, with its instructions at the mount's place.
    let at = d.at_instr.min(proto.instrs.len());
    let n_instrs = t.instrs.len();
    for z in &mut proto.zones {
        if z.at >= at {
            z.at += n_instrs;
        }
    }
    for zb in &mut proto.zblocks {
        if zb.range.start >= at {
            zb.range.start += n_instrs;
        }
        if zb.range.end >= at {
            zb.range.end += n_instrs;
        }
    }
    for z in &mut t.zones {
        z.id = crate::scene::intern(&format!("·in{k}·{}", z.id));
        if let Some(w) = &mut z.within {
            w.0 += base_zones as u32;
        }
        z.at += at;
        z.zblock = None;
    }
    for c in &mut t.counters {
        c.0 = format!("·in{k}·{}", c.0);
    }
    for rule in &mut t.rules {
        shift_trigger_zones(&mut rule.when, base_zones as u32);
        for e in &mut rule.effects {
            shift_effect_zones(e, base_zones as u32);
        }
    }
    for (z, h, p) in &mut t.zone_springs {
        z.0 += base_zones as u32;
        let _ = (h, p);
    }
    proto.instrs.splice(at..at, t.instrs);
    proto.props.extend(t.props);
    proto.facts.extend(t.facts);
    proto.behaviors.extend(t.behaviors);
    proto.zones.extend(t.zones);
    proto.rules.extend(t.rules);
    proto.zblocks.extend(t.zblocks);
    proto.zone_springs.extend(t.zone_springs);
    proto.prop_aliases.extend(t.prop_aliases);
    proto.counters.extend(t.counters);
    proto.springs.extend(t.springs);
    proto.copies_span += t.copies_span;
    proto.zparent_span += t.zparent_span;
    Ok(())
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
        match compile_unit(file, Some(c), None) {
            Ok(u) => {
                let i = &u.iface;
                let params: Vec<String> = i.params.iter().map(|p| match p.default {
                    Some(d) => format!("{} = {d}", p.name),
                    None => p.name.clone(),
                }).collect();
                let list = |v: &[String]| if v.is_empty() { "-".to_owned() } else { v.join(", ") };
                println!("unit   · {}({}) · texts {} · facts {} · models {} · events {}", i.component, params.join(", "), list(&i.texts), list(&i.facts), list(&i.models), list(&i.events));
                if let Some(l) = &i.logic {
                    println!("unit   · {}: its logic is {} (run once for each name it is mounted as)", i.component, l.display());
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
