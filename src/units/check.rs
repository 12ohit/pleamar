//! `pleamar --check FILE` of a unit, through the units' cache (section 5 of
//! `docs/design-units.md`): each component of the library loaded as `units::load` loads it —from
//! this process, from its entry on disk, or compiled now and kept—, its interface and counts said
//! as `units::check` says them, then how long it took and where it came from:
//!
//! ```text
//! unit   · Piece(room = 620) · texts title · facts - · models items · events open
//! timing · unit Piece: compiled in 812 ms, kept
//! pieces/x/x.plm: ok · unit Piece · 212 instructions, 40 properties, 3 rules, 5 zones · compiled in 812 ms
//! ```
//!
//! A component with a parameter no unit can take (`r: record`) is a helper: said, and checked
//! inside the components that draw it.
//!
//! A second check of the unchanged unit reads it back (`from the cache in 9 ms`); a change in the
//! unit or in any file it imports gives another key, so it is compiled again. An error is not kept:
//! it is said each time (with how long it took).

use super::cache::{Came, UnitCache};
use std::path::Path;
use std::time::Instant;

/// How long, said short: `812 ms`, `9.4 ms`.
fn ms(d: std::time::Duration) -> String {
    let m = d.as_secs_f64() * 1e3;
    if m < 10.0 { format!("{m:.1} ms") } else { format!("{m:.0} ms") }
}

/// `pleamar --check FILE` of a unit (`units::is_unit_file`): the exit code.
pub fn check(path: &str) -> i32 {
    check_in(UnitCache::global(), path)
}

/// Track G: `pleamar --check FILE --share SHARED`: checked with the names a host shares (`None`:
/// the unit's own `share "…"`, if it says one).
pub fn check_shared(path: &str, share: Option<&str>) -> i32 {
    check_shared_in(UnitCache::global(), path, share)
}

/// `check` over `cache` (a test's own).
pub fn check_in(cache: &UnitCache, path: &str) -> i32 {
    check_shared_in(cache, path, None)
}

/// `check_shared` over `cache`.
pub fn check_shared_in(cache: &UnitCache, path: &str, share: Option<&str>) -> i32 {
    let file = Path::new(path);
    let shared = match share.map(|s| super::read_shared(Path::new(s))) {
        Some(Ok(s)) => Some(s),
        Some(Err(m)) => {
            eprintln!("{m}");
            return 1;
        }
        None => None,
    };
    let Ok(source) = crate::language::inputs::read_to_string(file) else {
        eprintln!("{path}: cannot read it");
        return 1;
    };
    let offered = crate::language::unit_files::components(&source);
    let kept = cache.dir().is_some();
    let mut errors = 0;
    let mut said = Vec::new();
    // A component with a parameter no unit can take (`r: record`) is a helper of the others: it is
    // checked inside the ones that draw it, not alone. (Unless it is all the library offers: then
    // compiling it says why it cannot be a unit.)
    let units = offered.iter().filter(|o| o.not_a_unit.is_none()).count();
    let mut components = Vec::new();
    for o in &offered {
        match &o.not_a_unit {
            Some((p, k)) if units > 0 => println!("unit   · {}: a helper, not a unit (its parameter '{p}' is {k}): checked where it is drawn", o.name),
            _ => components.push(o.name.clone()),
        }
    }
    for c in &components {
        let t0 = Instant::now();
        let loaded = cache.load_shared(file, Some(c), shared.as_ref());
        let took = t0.elapsed();
        match loaded {
            Ok((u, came)) => {
                let i = &u.iface;
                let params: Vec<String> = i
                    .params
                    .iter()
                    .map(|p| match p.default {
                        Some(d) => format!("{} = {d}", p.name),
                        None => p.name.clone(),
                    })
                    .collect();
                let list = |v: &[String]| if v.is_empty() { "-".to_owned() } else { v.join(", ") };
                println!("unit   · {}({}) · texts {} · facts {} · models {} · events {}", i.component, params.join(", "), list(&i.texts), list(&i.facts), list(&i.models), list(&i.events));
                if let Some(l) = &i.logic {
                    println!("unit   · {}: its logic is {} (run once for each name it is mounted as)", i.component, l.display());
                }
                for f in &i.imports {
                    println!("unit   · {}: imports {}", i.component, f.display());
                }
                if !i.shared.is_empty() {
                    // The shared file's names, in its order (the unit is compiled with the ones it mentions).
                    let own = if shared.is_none() { super::own_shared(file).and_then(Result::ok) } else { None };
                    let offered = shared.as_ref().or(own.as_ref()).map_or(&i.shared, |s| &s.names);
                    let read: Vec<&str> = offered.iter().map(|(n, _)| n.as_str()).filter(|n| reads_shared(&u, n)).collect();
                    println!("unit   · {}: shared names {} · reads {}", i.component, offered.len(), if read.is_empty() { "none".to_owned() } else { read.join(", ") });
                }
                let how = match came {
                    Came::Compiled => format!("compiled in {}", ms(took)),
                    Came::Disk | Came::Memory => format!("from the cache in {}", ms(took)),
                };
                let where_ = match (came, kept) {
                    (Came::Compiled, true) => match cache.file_for(u.key).filter(|f| f.is_file()) {
                        Some(f) => format!(", kept in {}", f.display()),
                        None => ", not kept".to_owned(),
                    },
                    (Came::Compiled, false) => ", not kept (no cache on disk)".to_owned(),
                    _ => String::new(),
                };
                println!("timing · unit {}: {how}{where_}", i.component);
                let p = &u.proto;
                // What an instance of it holds where it is mounted (`crate::cost`).
                println!("cost   · {}: {} each", i.component, crate::cost::Holds::of(p).said());
                said.push(format!("unit {} · {} instructions, {} properties, {} rules, {} zones · {how}", i.component, p.instrs.len(), p.props.len(), p.rules.len(), p.zones.len()));
            }
            Err(m) => {
                eprintln!("{m}");
                eprintln!("unit   · {c}: not compiled ({})", ms(took));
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

/// Whether the unit reads the shared name `name` (`shared.NAME` or a colour's `shared.NAME.r`…).
fn reads_shared(u: &super::UnitProto, name: &str) -> bool {
    let whole = format!("shared.{name}");
    let p = &u.proto;
    let names = p.ext_props.iter().map(|x| &x.1).chain(p.ext_facts.iter().map(|x| &x.1)).chain(p.ext_texts.iter().map(|x| &x.1));
    names.chain(p.ext_images.iter().map(|x| &x.1)).chain(u.ext_signals.iter().map(|x| &x.1)).any(|x| *x == whole || x.strip_prefix(whole.as_str()).is_some_and(|r| r.starts_with('.')))
}
