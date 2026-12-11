//! Units compiled alone (`docs/design-units.md`, track A): `units::compile_unit` over the sample
//! units of `tests/units/`, their interface and counts, the names of what they read from outside,
//! the visibility errors, and `pleamar --check` of a unit.

use pleamar::units::{self, UnitProto};
use std::path::{Path, PathBuf};

fn unit(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/units").join(name)
}

fn compiled(name: &str) -> UnitProto {
    units::compile_unit(&unit(name), None).unwrap_or_else(|e| panic!("{name} does not compile as a unit:\n{e}"))
}

fn names<T>(v: &[(T, String)]) -> Vec<&str> {
    v.iter().map(|(_, n)| n.as_str()).collect()
}

fn dump(u: &UnitProto) {
    let p = &u.proto;
    eprintln!(
        "{} · {} instrs, {} props, {} behaviors, {} rules, {} zones · ext props {:?}, facts {:?}, texts {:?}, images {:?}, signals {:?}",
        u.iface.component,
        p.instrs.len(),
        p.props.len(),
        p.behaviors.len(),
        p.rules.len(),
        p.zones.len(),
        names(&p.ext_props),
        names(&p.ext_facts),
        names(&p.ext_texts),
        names(&p.ext_images),
        names(&u.ext_signals)
    );
}

#[test]
fn a_box_with_a_parameter() {
    let u = compiled("box.plm");
    dump(&u);
    assert_eq!(u.iface.component, "Piece");
    assert_eq!(u.iface.params.len(), 1);
    assert_eq!(u.iface.params[0].name, "room");
    assert_eq!(u.iface.params[0].default, Some(40.0));
    assert!(u.iface.texts.is_empty() && u.iface.facts.is_empty() && u.iface.models.is_empty() && u.iface.events.is_empty());
    assert!(u.iface.imports.is_empty() && u.iface.logic.is_none());
    assert_eq!(u.key, units::UnitKey([0, 0]));
    // Row-less.
    let (var, model, k, keyed, count) = UnitProto::neutral_row();
    assert_eq!((&u.proto.row_var, &u.proto.row_model, u.proto.row_k, u.proto.row_keyed, u.proto.row_count), (&var, &model, k, keyed, count));
    // The parameter is the only thing it reads from outside, by name.
    assert_eq!(names(&u.proto.ext_props), ["param.room"]);
    assert!(u.proto.ext_facts.is_empty() && u.proto.ext_texts.is_empty() && u.proto.ext_images.is_empty());
    assert!(u.proto.instrs.len() > 0);
    assert!(u.proto.zones.is_empty() && u.proto.rules.is_empty());
}

#[test]
fn a_text_a_fact_and_an_event() {
    let u = compiled("card.plm");
    dump(&u);
    assert_eq!(u.iface.component, "Card");
    assert_eq!(u.iface.texts, ["title"]);
    assert_eq!(u.iface.facts, ["count"]);
    assert_eq!(u.iface.models, ["items"]);
    assert_eq!(u.iface.events, ["tell"]);
    assert_eq!(u.iface.params.iter().map(|p| (p.name.as_str(), p.default)).collect::<Vec<_>>(), [("width", Some(200.0))]);
    // Its interface, by name, per instance.
    assert_eq!(names(&u.proto.ext_texts), ["iface.title"]);
    assert_eq!(names(&u.proto.ext_facts), ["iface.count"]);
    assert_eq!(names(&u.ext_signals), ["iface.tell"]);
    assert!(names(&u.proto.ext_props).contains(&"param.width"));
    assert_eq!(u.proto.zones.len(), 1, "its zone");
    assert_eq!(u.proto.rules.len(), 1, "its rule");
}

#[test]
fn importing_a_helper_library() {
    let u = compiled("badge.plm");
    dump(&u);
    assert_eq!(u.iface.component, "Badge");
    assert_eq!(u.iface.imports, [std::fs::canonicalize(unit("helper.plm")).unwrap()]);
    assert_eq!(names(&u.proto.ext_props), ["param.n"]);
    assert!(u.proto.ext_facts.is_empty() && u.proto.ext_texts.is_empty());
    // Its own box and the helper's two dots.
    assert!(u.proto.instrs.len() >= 3, "{} instructions", u.proto.instrs.len());
}

#[test]
fn a_rule_and_a_spring() {
    let u = compiled("toggle.plm");
    dump(&u);
    assert_eq!(u.iface.component, "Toggle");
    assert_eq!(names(&u.proto.ext_props), ["param.w"]);
    assert_eq!(u.proto.rules.len(), 1);
    assert_eq!(u.proto.zones.len(), 1);
    // `prop on ~lively` is the instance's own.
    assert!(u.proto.props.iter().any(|p| p.0.starts_with("on")), "{:?}", u.proto.props);
}

#[test]
fn reading_a_let_of_the_host_is_an_error() {
    let e = units::compile_unit(&unit("reads-host-let.plm"), None).err().expect("it must not compile");
    eprintln!("{e}");
    assert!(e.contains("'sidebar_w' is not something this unit can see"), "{e}");
    assert!(e.contains("reads-host-let.plm:4:"), "{e}");
    assert!(e.contains("Pass it as a parameter (`Wide(sidebar_w: …)`) or declare it (`fact sidebar_w`)"), "{e}");
}

#[test]
fn reading_an_unknown_name_is_an_error() {
    let e = units::compile_unit(&unit("reads-unknown.plm"), None).err().expect("it must not compile");
    eprintln!("{e}");
    assert!(e.contains("is not something this unit can see"), "{e}");
    assert!(e.contains("panel"), "{e}");
    assert!(e.contains("reads-unknown.plm:5:"), "{e}");
}

#[test]
fn two_components_and_none_named() {
    let e = units::compile_unit(&unit("two.plm"), None).err().expect("it must not compile");
    eprintln!("{e}");
    assert!(e.contains("several components (First, Second)"), "{e}");
    let u = units::compile_unit(&unit("two.plm"), Some("Second")).expect("Second, named, compiles");
    assert_eq!(u.iface.component, "Second");
    let e = units::compile_unit(&unit("two.plm"), Some("Third")).err().expect("no Third");
    assert!(e.contains("no component 'Third'"), "{e}");
}

#[test]
fn what_is_global() {
    for g in ["screen.width", "pointer.x", "time", "ticks", "theme.ink", "input.idle", "clock.hour", "key.ctrl", "wheel"] {
        assert!(units::is_global(g), "{g}");
    }
    for n in ["sidebar_w", "panel.width", "count", "param.room"] {
        assert!(!units::is_global(n), "{n}");
    }
}

/// The proto is what the component unfolded inline makes (the design's yardstick for a mounted
/// instance): the host with it, less the host without it, is the proto, but for the two edge
/// instructions the column puts around a child and the two size bindings the proto adds.
#[test]
fn the_proto_is_the_component_unfolded() {
    let u = compiled("toggle.plm");
    let read = |f: &str| units::read_scene(&unit(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
    let (with, without) = (read("inline-toggle.plm"), read("inline-empty.plm"));
    let p = &u.proto;
    eprintln!(
        "inline: {} instrs, {} props, {} behaviors, {} rules, {} zones · proto: {} instrs, {} props, {} behaviors, {} rules, {} zones",
        with.instrs.len() - without.instrs.len(),
        with.props.len() - without.props.len(),
        with.behaviors.len() - without.behaviors.len(),
        with.rules.len() - without.rules.len(),
        with.zones.len() - without.zones.len(),
        p.instrs.len(),
        p.props.len(),
        p.behaviors.len(),
        p.rules.len(),
        p.zones.len()
    );
    assert_eq!(with.instrs.len() - without.instrs.len(), p.instrs.len() + 2, "instructions");
    assert_eq!(with.props.len() - without.props.len(), p.props.len(), "properties");
    assert_eq!(with.behaviors.len() - without.behaviors.len(), p.behaviors.len() - 2, "behaviors");
    assert_eq!(with.rules.len() - without.rules.len(), p.rules.len(), "rules");
    assert_eq!(with.zones.len() - without.zones.len(), p.zones.len(), "zones");
    assert_eq!(with.zone_springs.len() - without.zone_springs.len(), p.zone_springs.len(), "zone springs");
}

fn check(f: &str) -> (bool, String, String) {
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-compile-{}", std::process::id()));
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pleamar"));
    for gone in ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "PLEAMAR_SOCKETS", "PLEAMAR_TIMING"] {
        c.env_remove(gone);
    }
    c.env("XDG_CACHE_HOME", &cache).env("PLEAMAR_SCENE_CACHE", "off").env("PLEAMAR_NO_SKILL_REFRESH", "1");
    let done = c.arg("--check").arg(unit(f)).output().expect("pleamar --check runs");
    (done.status.success(), String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned())
}

#[test]
fn check_says_a_unit() {
    let (ok, out, err) = check("card.plm");
    eprintln!("{out}{err}");
    assert!(ok, "{out}{err}");
    assert!(out.contains("unit   · Card(width = 200) · texts title · facts count · models items · events tell"), "{out}");
    assert!(out.contains(": ok · unit Card · "), "{out}");
    let (ok, out, err) = check("reads-host-let.plm");
    assert!(!ok, "{out}");
    assert!(err.contains("'sidebar_w' is not something this unit can see"), "{err}");
    // A scene is checked as always.
    let (ok, out, err) = check("inline-toggle.plm");
    assert!(ok && out.contains(": ok · ") && out.contains("properties"), "{out}{err}");
}
