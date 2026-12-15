//! Units: a `library` file compiled on its own, kept compiled by its own content, and mounted
//! into a running scene where and while it is seen. See `docs/design-units.md`.
//!
//! F0 (2026-12-11): the shared types and signatures the three F1 tracks build on.
//! - Track A (compile) fills `compile_unit` (in `crate::language::unit_compile`).
//! - Track B (mount at run time) generalizes `crate::lazy` slots; it adds nothing here unless needed.
//! - Track C (cache) fills `key_for` and `load` (in `units::cache`).
//! A track may ADD fields or functions to these types; it must not rename or remove any.
#![allow(dead_code)]

pub mod cache;
/// Track F: `pleamar --check` of a unit through the cache (`check::check`).
pub mod check;

use crate::lazy::LazyProto;

/// Track B: mounting a unit's instance at run time (`add_instance`, `Site`).
pub(crate) mod deferred;
pub mod mount;
pub use mount::{add_instance, add_value_instance, prepare, KeyValue, Site, ValueChoice};
/// Track H (F2): hot reload of one unit in a running scene (`reload::plan`, `reload::swap_in`).
pub mod reload;
use crate::scene::FactId;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Names every unit may read besides its own file, imports, parameters and interface: the
/// compiler's always-there names (`compiler::ALWAYS`: screen.*, monitor.*, pointer.*, …), the
/// clock words (`time`, `hour`, `minute`, …), `ticks`, and any name starting with one of
/// `GLOBAL_PREFIXES`. Track A turns this into the exact check (`is_global`).
pub const GLOBAL_PREFIXES: &[&str] = &["input.", "theme.", "screen.", "monitor.", "pointer.", "clock."];

/// The key of a compiled unit: see section 5 of the design (FORMAT, engine build, the unit's bytes,
/// every imported file's bytes, the component's name). Nothing of the host.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UnitKey(pub [u64; 2]);

/// A parameter of the mounted component (`Piece(room: number = 620)`): mapped per instance into
/// the proto's `ext_props` entry named `param.NAME`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Param {
    pub name: String,
    pub default: Option<f32>,
    /// Added by track E: what it is (`number`, `color`, `text`, `image`, `spring`; `number` for
    /// a yes/no and one without a type) and its default when it is not a number: a colour's
    /// channels and alpha (0 to 1), a text's words, an image's name among the unit's own images
    /// (`UnitProto::own_images`; a default given as a path is one named `param.NAME`).
    /// A colour is mapped as `param.NAME.r`, `.g`, `.b`, `.a`; a text as `param.NAME` in `ext_texts`;
    /// an image as `param.NAME` in `ext_images`. A spring is fixed when the unit is compiled (its
    /// default): it is not mapped.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub color: Option<[f32; 4]>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
}

/// What a unit offers and asks: section 2 of the design.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct UnitIface {
    /// The exported component that is mounted.
    pub component: String,
    pub params: Vec<Param>,
    /// Interface declarations at the top of the library, by name (each is `iface.NAME` in the proto).
    pub texts: Vec<String>,
    pub facts: Vec<String>,
    pub models: Vec<String>,
    pub events: Vec<String>,
    /// Its logic beside it (`NAME.luau`), if any: a mount runs it once per `as NAME` (a plugin of the
    /// host named NAME: `scene.plugins`, see `docs/design-units.md` 7.1).
    pub logic: Option<PathBuf>,
    /// Added by track K: what its library asks for in `permissions { … }`, for that logic (approved
    /// as the library's plugin is: by its `.luau` file).
    #[serde(default)]
    pub permissions: crate::scene::Permissions,
    /// Every file it imports, transitively (absolute), in the order read: part of its key.
    pub imports: Vec<PathBuf>,
    /// Added by track E: the value each interface text and fact starts with (as declared), for the
    /// host to make them per site (`add_instance` makes `SITE.NAME` with it when the site gives none).
    #[serde(default)]
    pub text_values: Vec<(String, String)>,
    #[serde(default)]
    pub fact_values: Vec<(String, f32)>,
    /// Added by track G: the shared names it was compiled with (its host's shared file, or its own
    /// `share` when checked alone), whether it reads them or not. What it reads of them is in its
    /// proto's `ext_*` as `shared.NAME` (a colour: `shared.NAME.r`/`.g`/`.b`/`.a`).
    #[serde(default)]
    pub shared: Vec<(String, SharedKind)>,
    /// Added for 7.2: the logics of the libraries this unit imports (a `.luau` beside each), run
    /// when it is mounted, one plugin per mount name and library. Same approval as imported.
    #[serde(default)]
    pub imported_logics: Vec<ImportedLogic>,
}

/// The logic of a library a unit imports (`docs/design-units.md` 7.2): it runs when the unit is
/// mounted, as it does when a scene imports the library, under `NAME__LIB` (once per mount name).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct ImportedLogic {
    /// The library's own name (`library Beat`).
    pub library: String,
    pub logic: PathBuf,
    pub permissions: crate::scene::Permissions,
    /// What it declares (`text`, `fact`, `model`, `event`), and what its texts and facts start with.
    pub texts: Vec<String>,
    pub facts: Vec<String>,
    pub models: Vec<String>,
    pub events: Vec<String>,
    pub text_values: Vec<(String, String)>,
    pub fact_values: Vec<(String, f32)>,
}

/// Track G: the type of a name a host shares with the units it mounts (`shared { colour card … }`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedKind {
    /// Four properties in the unit, `shared.NAME.r`/`.g`/`.b`/`.a`; the host's colour `let`.
    Colour,
    /// A property, `shared.NAME`; the host's `let`, `prop` or `fact` of that name.
    Number,
    /// A fact, `shared.NAME`; the host's `fact` (or a `let` that is one).
    Bool,
    /// A text, `shared.NAME`; the host's `text`.
    Text,
    /// Added by track C (theme-arch): an image, `shared.NAME` in `ext_images`; the host's `image`
    /// (one of a file, an icon, or live: `image pic = from path`).
    Image,
    /// A fact the unit may set, `shared.NAME`; the host's own `fact` (a number).
    Fact,
    /// A property the unit may move, `shared.NAME`; the host's own `prop`/`pose`. A rule of the
    /// unit moves it with the spring the shared file gives (`prop slide ~calm`).
    Prop,
    /// An event, `shared.NAME` in `UnitProto::ext_signals`; the host's `event`: the unit emits it
    /// and hears it.
    Event,
    /// A model, `shared.NAME.K.FIELD` and `shared.NAME.count`/`.total`; the host's `model` of the
    /// same rows and fields: the unit reads it in a `for` and the logic fills it as ever.
    Model,
}

impl SharedKind {
    pub fn word(self) -> &'static str {
        match self {
            SharedKind::Colour => "colour",
            SharedKind::Number => "number",
            SharedKind::Bool => "bool",
            SharedKind::Text => "text",
            SharedKind::Image => "image",
            SharedKind::Fact => "fact",
            SharedKind::Prop => "prop",
            SharedKind::Event => "event",
            SharedKind::Model => "model",
        }
    }
}

/// Track G: a shared file read (`language::shared_file::read`): its names and types, and its bytes
/// (part of the key of every unit compiled with it).
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub path: PathBuf,
    pub text: String,
    pub names: Vec<(String, SharedKind)>,
    /// Added by track C: what a unit is compiled with for a name beyond its kind, as written in
    /// the shared file: an event's values (`event moved(x, y)`), a prop's spring (`prop slide =
    /// 0 ~calm`), a model whole (`model items max 8 { name: text }`).
    pub decls: Vec<(String, String)>,
}

impl Shared {
    /// Only the names in `read` (track C): what a unit that mentions those words is compiled with,
    /// and keyed by (`cache::key_for_shared`). `text` is then these names and declarations alone, so
    /// a name added to or changed in the shared file that the unit does not mention leaves its key.
    pub fn only(&self, read: &std::collections::HashSet<String>) -> Shared {
        // By name: the order the file lists them in is not part of what the unit is compiled with.
        let mut names: Vec<(String, SharedKind)> = self.names.iter().filter(|(n, _)| read.contains(n)).cloned().collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        let decls: Vec<(String, String)> = self.decls.iter().filter(|(n, _)| read.contains(n)).cloned().collect();
        let mut text = String::new();
        for (n, k) in &names {
            text.push_str(k.word());
            text.push(' ');
            text.push_str(n);
            if let Some((_, d)) = decls.iter().find(|(x, _)| x == n) {
                text.push_str(" = ");
                text.push_str(d);
            }
            text.push('\n');
        }
        Shared { path: self.path.clone(), text, names, decls }
    }

    /// The declaration written for `name`, if the shared file gives one.
    pub fn decl(&self, name: &str) -> Option<&str> {
        self.decls.iter().find(|(n, _)| n == name).map(|(_, d)| d.as_str())
    }
}

/// Track G: reads a shared file. Errors are ready to show.
pub fn read_shared(path: &Path) -> Result<Shared, String> {
    crate::language::shared_file::read(path)
}

/// Added by track H: a unit a scene mounts, where it comes from (`LazyBranches::unit_sources`):
/// what hot reload looks at when a file changes (`reload::plan`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct UnitSource {
    /// The key it was mounted with (its `UnitProto::key`).
    pub key: UnitKey,
    /// Its file (canonical) and the component mounted.
    pub path: PathBuf,
    pub component: String,
    /// The file its host shares (`share "…"`), if any: it was compiled with it, and so is it again
    /// when hot reload compiles it anew (without it, a unit reading `shared.x` does not compile).
    #[serde(default)]
    pub shared: Option<PathBuf>,
}

/// The source and interface fingerprint of a mount whose drawing is compiled on demand.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct DeferredUnit {
    pub path: PathBuf,
    pub component: String,
    pub shared: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Suffix and script path of each plugin belonging to the mount's name.
    pub logic: Vec<(String, PathBuf)>,
    pub interface: u64,
    pub error: Option<String>,
}

/// The full CLI check visits every mounted body, even if its condition never holds.
pub(crate) static CHECK_MOUNTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A compiled unit: a row-less `LazyProto` plus its interface.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct UnitProto {
    pub key: UnitKey,
    pub iface: UnitIface,
    /// Shared with the scenes that mount it (`LazyBranches::protos`).
    #[serde(with = "crate::scene_disk::shared")]
    pub proto: std::sync::Arc<LazyProto>,
    /// Added by track A: the events the proto's rules hear or emit (`Trigger::On`, `Effect::Signal`,
    /// `Effect::SignalWith`), as `(SignalId in the proto, name)`: the `LazyProto` has no list for
    /// them, and a unit's events are its interface (`iface.NAME`) or global (`demo`).
    #[serde(default)]
    pub ext_signals: Vec<(u32, String)>,
    /// Added by track E: what the unit has of its own that the host scene has to hold for it, added
    /// once per scene (`add_instance`), whatever the instances. Its proto is closed
    /// (`crate::lazy::leaks`): text `k < own_texts.len()` is `own_texts[k]`, image `k <
    /// own_images.len()` is `own_images[k]`, shader `k` is `shaders[k]`, signal `k` is the k-th of
    /// `ext_signals`; any other text or image id is in its `ext_*`, by name.
    /// - texts of the files it imports: `(name, value)`;
    /// - images it declares (its file's and its imports', by path, relative to the file that says
    ///   it) and an image parameter's default path: `(name, source, size)`; a site that gives an
    ///   image by that name (`Site::images`) is drawn instead;
    /// - shaders and fonts it brings (`shader x = file …`, `font file …`).
    #[serde(default)]
    pub own_texts: Vec<(String, String)>,
    #[serde(default)]
    pub own_images: Vec<(String, crate::scene::ImageSource, (u32, u32))>,
    #[serde(default)]
    pub shaders: Vec<crate::shaders::UserShader>,
    #[serde(default)]
    pub fonts: Vec<PathBuf>,
    /// Added by track H: the files it carries besides its `.plm` files —its images, shaders, fonts
    /// and other attachments (`Scene::attachments` of its compile)—, each with the hash of its bytes
    /// when it was compiled (`cache::asset_hash`). Part of its key: a unit whose `logo.png` changed
    /// is compiled again (`cache::UnitCache::load_said`).
    #[serde(default)]
    pub assets: Vec<(PathBuf, u64)>,
    /// Added by track H: the key of its `.plm` files alone (`key_for`), under which it is kept on
    /// disk; `key` is this one with `assets` (the same when it carries none).
    #[serde(default)]
    pub files_key: Option<UnitKey>,
    /// The units it mounts itself (`docs/design-units.md` 7.2), each compiled alone, and where:
    /// a site per `mount` written in it (in its own `for`, one per row), over its own numbers as
    /// its proto's (`row_*` map an inner unit's names to its own ids or its `ext_*`, `proto` and a
    /// candidate's `proto` are places in `inner`; an inner unit's own text or image is
    /// `INNER_OWN | inner << 16 | k`). Made at run time when an instance is attached
    /// (`LazyRuntime::make_sites`), as the sites of a row made an instance are.
    #[serde(default)]
    pub nested: Vec<crate::lazy::LazySlot>,
    #[serde(default)]
    pub inner: Vec<UnitProto>,
    /// `proto` without what it hides (`crate::lazy::cut`), worked out once, where the unit is
    /// loaded; not kept on disk.
    #[serde(skip)]
    pub cut: std::sync::OnceLock<std::sync::Arc<LazyProto>>,
}

/// An inner unit's own text or image in a unit's `nested` sites (`UnitProto::nested`).
pub const INNER_OWN: u32 = 1 << 30;

impl UnitProto {
    pub fn cut(&self) -> &std::sync::Arc<LazyProto> {
        // (One with sites inside is not cut: they are placed in the whole one.)
        self.cut.get_or_init(|| if self.nested.is_empty() { crate::lazy::cut::cut_unit(&self.proto) } else { self.proto.clone() })
    }

    /// The prototype a scene mounts: the unit's own, shared; a copy only to number its shaders as
    /// the scene has them. `cut`: whether the scene's are.
    pub fn numbered(&self, shaders: Vec<(u32, u32)>, cut: bool) -> std::sync::Arc<LazyProto> {
        if shaders.is_empty() {
            return if cut { self.cut() } else { &self.proto }.clone();
        }
        let p = &self.proto;
        let p = std::sync::Arc::new(crate::lazy::renumbered(p, &crate::lazy::Renumber { props_at: p.src_props, facts_at: p.src_facts, shaders, ..Default::default() }));
        if cut && self.nested.is_empty() { crate::lazy::cut::cut_unit(&p) } else { p }
    }

    /// The values a unit's `LazyProto` has in its `row_*` fields: it belongs to no row.
    /// (`row_var`, `row_model`, `row_k`, `row_keyed`, `row_count`)
    pub fn neutral_row() -> (String, String, usize, bool, Option<FactId>) {
        (String::new(), String::new(), 0, false, None)
    }
}

/// Track A: compile `path` alone as a unit. `component`: the exported component to mount, or
/// `None` for the library's only exported one (an error if there are several).
/// Errors are ready to show (`file:line:col: …`, as the compiler's).
pub fn compile_unit(path: &Path, component: Option<&str>) -> Result<UnitProto, String> {
    crate::language::unit_compile::compile_unit(path, component, None)
}

/// Added by track G: `compile_unit` with the names a host shares (`shared`); with `None`, the
/// unit's own `share "…"` if it says one (a unit checked alone), else none.
pub fn compile_unit_shared(path: &Path, component: Option<&str>, shared: Option<&Shared>) -> Result<UnitProto, String> {
    crate::language::unit_compile::compile_unit(path, component, shared)
}

/// Added by track G: the shared file a unit says itself (`share "…"` in its library), resolved
/// from its folder and read; `None` when it says none; an error when it cannot be read.
pub fn own_shared(path: &Path) -> Option<Result<Shared, String>> {
    let source = crate::language::inputs::read_to_string(path).ok()?;
    let (written, line, col) = crate::language::shared_file::said_by_library(&source)?;
    let at = path.parent().unwrap_or(Path::new(".")).join(&written);
    Some(read_shared(&at).map_err(|e| format!("{}:{line}:{col}: the unit's `share \"{written}\"`: {e}", path.display())))
}

/// Added by track A: whether a unit may read `name` without it being its own, imported, a
/// parameter or its interface: `compiler::ALWAYS`, `time`, `ticks`, `demo`, live values' facts, and
/// any name starting with one of `GLOBAL_PREFIXES` (the clock words are `clock.*`).
pub fn is_global(name: &str) -> bool {
    crate::language::unit_compile::is_global(name)
}

/// Added by track A: whether the file at `path` is a unit (a `library` with at least one
/// component), read without compiling it. `pleamar --check` checks such a file as a unit.
pub fn is_unit_file(path: &Path) -> bool {
    crate::language::unit_compile::is_unit_file(path)
}

/// Added by track A: `pleamar --check FILE` of a unit: every component of the file compiled alone,
/// its interface and counts printed, then `FILE: ok · …`; errors on stderr. The exit code.
pub fn check(path: &str) -> i32 {
    crate::language::unit_compile::check(path)
}

/// Added by track A: a scene file read whole, as the compiler makes it (no cache, nothing left
/// out): to compare a unit with its component unfolded inline (`tests/units_compile.rs`).
pub fn read_scene(path: &Path) -> Result<crate::scene::Scene, String> {
    crate::language::read_file(&path.to_string_lossy()).map(|(s, _)| s)
}

/// Added by track D: the marks a unit's names are carried with in one instance (`lazy::ProtoReloc`):
/// from the row its component was compiled in alone (`#unit__0`, `unit__rows.0`) to the instance's
/// own (`#@NAME`, or `#@NAME@ROW` inside a host's row), so two instances never share a name.
pub fn instance_marks(i: &crate::lazy::InstanceOf) -> [String; 4] {
    let (var, rows) = crate::language::unit_compile::row_names();
    let own = match i.row {
        Some(r) => format!("@{}@{r}", i.name),
        None => format!("@{}", i.name),
    };
    [format!("#{var}0"), format!("{rows}.0"), format!("#{own}"), format!("{own}.0")]
}

/// Track C: the key of a unit as it is on disk now (reads the unit and its imports).
/// `None` when a file cannot be read. (Track H: this is the key of its `.plm` files, under which it
/// is kept; a loaded unit's `UnitProto::key` adds the bytes of what it carries, `assets`.)
pub fn key_for(path: &Path, component: Option<&str>) -> Option<UnitKey> {
    cache::key_for(path, component)
}

/// Track C: the compiled unit, from the cache when its key matches, else compiled (`compile_unit`)
/// and stored. Shared: the same key loaded twice gives the same `Arc`.
pub fn load(path: &Path, component: Option<&str>) -> Result<Arc<UnitProto>, String> {
    load_shared(path, component, None)
}

/// Added by track G: `load` with the names a host shares (`None`: the unit's own `share`, if any).
/// The key has the shared file's bytes (only them: never the host's values).
pub fn load_shared(path: &Path, component: Option<&str>, shared: Option<&Shared>) -> Result<Arc<UnitProto>, String> {
    cache::UnitCache::global().load_shared(path, component, shared).map(|(u, _)| u)
}

/// `load`, compiling with `compile` on a miss (added by track C: for tests, and for whoever
/// compiles a unit another way). The program's cache (`cache::UnitCache::global`).
pub fn load_with(path: &Path, component: Option<&str>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<Arc<UnitProto>, String> {
    cache::UnitCache::global().load_with(path, component, compile)
}

// ── the host's translations (track J) ───────────────────────────

thread_local! {
    /// The translations of the host whose units are being loaded (`with_host_translations`).
    static HOST_TRANSLATIONS: std::cell::RefCell<Option<Arc<crate::scene::Translations>>> = const { std::cell::RefCell::new(None) };
    /// The part of them the unit compiled now is compiled with (`cache::load_shared` sets it, the
    /// unit's compile takes it).
    static UNIT_TRANSLATIONS: std::cell::RefCell<Option<crate::scene::Translations>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` (loading units) for a host with `translations`: each unit loaded in it is compiled with
/// those of the host's texts it writes, and its `locale` is the host's (design-units.md, 7.4).
pub fn with_host_translations<T>(translations: Option<Arc<crate::scene::Translations>>, f: impl FnOnce() -> T) -> T {
    struct Back(Option<Arc<crate::scene::Translations>>);
    impl Drop for Back {
        fn drop(&mut self) {
            let b = self.0.take();
            HOST_TRANSLATIONS.with(|t| *t.borrow_mut() = b);
        }
    }
    let _back = Back(HOST_TRANSLATIONS.with(|t| std::mem::replace(&mut *t.borrow_mut(), translations.filter(|t| !t.is_empty()))));
    f()
}

pub(crate) fn host_translations() -> Option<Arc<crate::scene::Translations>> {
    HOST_TRANSLATIONS.with(|t| t.borrow().clone())
}

/// Runs `compile` with `translations` for the unit it compiles (taken by its compile, so the units
/// it mounts inside do not see them).
pub(crate) fn compiling_with_translations<T>(translations: Option<crate::scene::Translations>, compile: impl FnOnce() -> T) -> T {
    let before = UNIT_TRANSLATIONS.with(|t| std::mem::replace(&mut *t.borrow_mut(), translations));
    let r = compile();
    UNIT_TRANSLATIONS.with(|t| *t.borrow_mut() = before);
    r
}

pub(crate) fn take_unit_translations() -> Option<crate::scene::Translations> {
    UNIT_TRANSLATIONS.with(|t| t.borrow_mut().take())
}

/// What of the host's `all` a unit made of `files` is compiled with: every language, in the host's
/// order (its `locale` is the host's, value for value), each with the texts its files write (as
/// written, or with `\"` and `\\`: a text too many costs only a cache entry). `None` when it writes
/// none of them and never names `locale`: then it is compiled as it would be alone.
pub fn translations_read_by(files: &[(PathBuf, String)], all: &crate::scene::Translations) -> Option<crate::scene::Translations> {
    let writes = |s: &str| {
        let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
        files.iter().any(|(_, t)| t.contains(s) || t.contains(&escaped))
    };
    let mut any = false;
    let out: crate::scene::Translations = all
        .iter()
        .map(|(code, table)| {
            let mine: std::collections::HashMap<String, String> = table.iter().filter(|(a, _)| writes(a)).map(|(a, b)| (a.clone(), b.clone())).collect();
            any |= !mine.is_empty();
            (code.clone(), mine)
        })
        .collect();
    let names_locale = files.iter().any(|(_, t)| t.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).any(|w| w == "locale"));
    (any || names_locale).then_some(out)
}

/// `translations` as text, the same for the same tables: what a unit's key has of them.
pub(crate) fn translations_text(translations: &crate::scene::Translations) -> String {
    let mut text = String::from("\0translations\0");
    for (code, table) in translations {
        text.push_str(code);
        text.push('\n');
        let mut pairs: Vec<_> = table.iter().collect();
        pairs.sort();
        for (a, b) in pairs {
            text.push_str(&format!("{a:?} = {b:?}\n"));
        }
    }
    text
}
