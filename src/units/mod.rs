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
pub mod mount;
pub use mount::{add_instance, Site};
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
}

/// What a unit offers and asks: section 2 of the design.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct UnitIface {
    /// The exported component that is mounted.
    pub component: String,
    pub params: Vec<Param>,
    /// Interface declarations at the top of the library, by name (each is `iface.NAME` in the proto).
    pub texts: Vec<String>,
    pub facts: Vec<String>,
    pub models: Vec<String>,
    pub events: Vec<String>,
    /// Its logic beside it (`NAME.luau`), if any: run per instance in F2, not in F1.
    pub logic: Option<PathBuf>,
    /// Every file it imports, transitively (absolute), in the order read: part of its key.
    pub imports: Vec<PathBuf>,
}

/// A compiled unit: a row-less `LazyProto` plus its interface.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct UnitProto {
    pub key: UnitKey,
    pub iface: UnitIface,
    pub proto: LazyProto,
    /// Added by track A: the events the proto's rules hear or emit (`Trigger::On`, `Effect::Signal`,
    /// `Effect::SignalWith`), as `(SignalId in the proto, name)`: the `LazyProto` has no list for
    /// them, and a unit's events are its interface (`iface.NAME`) or global (`demo`).
    #[serde(default)]
    pub ext_signals: Vec<(u32, String)>,
}

impl UnitProto {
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
    crate::language::unit_compile::compile_unit(path, component)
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
/// `None` when a file cannot be read.
pub fn key_for(path: &Path, component: Option<&str>) -> Option<UnitKey> {
    cache::key_for(path, component)
}

/// Track C: the compiled unit, from the cache when its key matches, else compiled (`compile_unit`)
/// and stored. Shared: the same key loaded twice gives the same `Arc`.
pub fn load(path: &Path, component: Option<&str>) -> Result<Arc<UnitProto>, String> {
    load_with(path, component, compile_unit)
}

/// `load`, compiling with `compile` on a miss (added by track C: for tests, and for whoever
/// compiles a unit another way). The program's cache (`cache::UnitCache::global`).
pub fn load_with(path: &Path, component: Option<&str>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<Arc<UnitProto>, String> {
    cache::UnitCache::global().load_with(path, component, compile)
}
