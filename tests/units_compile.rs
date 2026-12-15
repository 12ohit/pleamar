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

// ── Track E: a unit compiled alone is complete ──

/// Every id it uses is its own or named (`lazy::leaks` finds nothing), for every sample unit.
#[test]
fn every_unit_is_closed() {
    for f in ["box.plm", "card.plm", "badge.plm", "toggle.plm", "own.plm", "lib-prop.plm"] {
        let u = compiled(f);
        let numbers: Vec<u32> = u.ext_signals.iter().map(|(k, _)| *k).collect();
        let leaked = pleamar::lazy::leaks(&u.proto, u.own_texts.len(), u.own_images.len(), &numbers, u.shaders.len());
        assert!(leaked.is_empty(), "{f}: {leaked:?}");
        assert_eq!((u.proto.src_props, u.proto.src_facts), (0, 0), "{f}: its own ids start at 0");
    }
}

/// A proto that names something outside it by number is caught, and said.
#[test]
fn a_leak_is_said() {
    let mut u = compiled("card.plm");
    let gone = std::sync::Arc::make_mut(&mut u.proto).ext_props.pop().expect("it has a parameter").0;
    let numbers: Vec<u32> = u.ext_signals.iter().map(|(k, _)| *k).collect();
    let leaked = pleamar::lazy::leaks(&u.proto, u.own_texts.len(), u.own_images.len(), &numbers, u.shaders.len());
    assert!(leaked.contains(&format!("property {}", gone.0)), "{leaked:?}");
    let leaked = pleamar::lazy::leaks(&u.proto, 0, 0, &[], 0);
    assert!(leaked.iter().any(|l| l.starts_with("signal ")), "{leaked:?}");
}

/// Its own texts and images, a library `prop` with its spring, a burst's signal, and parameters of
/// every kind with constant defaults.
#[test]
fn what_a_unit_has_of_its_own() {
    let u = compiled("own.plm");
    dump(&u);
    // The imported library's text is its own; its image by path too, and the image parameter's default.
    assert_eq!(u.own_texts.len(), 1, "{:?}", u.own_texts);
    assert!(u.own_texts[0].0.ends_with("greeting") && u.own_texts[0].1 == "hello from words", "{:?}", u.own_texts);
    assert_eq!(u.own_images.len(), 1, "{:?}", u.own_images);
    match &u.own_images[0].1 {
        pleamar::scene::ImageSource::File(p) => assert!(p.ends_with("tests/units/logo.png"), "{p:?}"),
        other => panic!("{other:?}"),
    }
    // The library's `prop glow ~quick`: each instance's own, with its spring.
    assert!(u.proto.props.iter().any(|p| p.0.ends_with("glow")), "{:?}", u.proto.props);
    assert!(!names(&u.proto.ext_props).iter().any(|n| n.contains("glow")));
    // The parameters, by name, a colour with its alpha.
    let mut ext = names(&u.proto.ext_props);
    ext.sort();
    assert_eq!(ext, ["param.h", "param.tone.a", "param.tone.b", "param.tone.g", "param.tone.r", "param.w"]);
    assert_eq!(names(&u.proto.ext_texts), ["param.label"]);
    assert_eq!(names(&u.proto.ext_images), ["param.pic"]);
    // The event it emits and the one its particles burst on: one signal, by name.
    assert_eq!(names(&u.ext_signals), ["iface.pop"]);
    let p = |n: &str| u.iface.params.iter().find(|q| q.name == n).unwrap_or_else(|| panic!("no {n}"));
    assert_eq!((p("w").kind.as_str(), p("w").default), ("number", Some(64.0)));
    assert_eq!(p("h").default, Some(32.0));
    assert_eq!((p("tone").kind.as_str(), p("tone").color.map(|c| (c[0], c[3] > 0.49 && c[3] < 0.51))), ("color", Some((1.0, true))));
    assert_eq!(p("label").text.as_deref(), Some("hi"));
    assert_eq!(p("pic").kind, "image");
    assert!(p("pic").image.as_deref().is_some_and(|n| n.ends_with("logo")), "{:?}", p("pic"));
    assert_eq!(p("ease").kind, "spring");
    assert_eq!(u.iface.fact_values, [("open".to_owned(), 0.0)]);
}

#[test]
fn a_library_prop_and_pose_are_each_instances() {
    let u = compiled("lib-prop.plm");
    dump(&u);
    assert_eq!(names(&u.proto.ext_props), ["param.w"]);
    let lit = u.proto.props.iter().find(|p| p.0.ends_with("lit")).expect("lit is its own");
    assert!(lit.2.stiffness.is_finite(), "lit keeps its spring");
    assert!(u.proto.props.iter().any(|p| p.0.ends_with("tilt")), "tilt is its own");
}

#[test]
fn a_default_that_is_not_a_constant() {
    let e = units::compile_unit(&unit("bad-default.plm"), None).err().expect("it must not compile");
    eprintln!("{e}");
    assert!(e.contains("the default of 'w' of 'Bad' is not a constant") && e.contains("a number, yes/no, a colour"), "{e}");
    let e = units::compile_unit(&unit("bad-param.plm"), None).err().expect("it must not compile");
    eprintln!("{e}");
    assert!(e.contains("parameter 'r' of 'Bad' is record") && e.contains("pass the record's fields"), "{e}");
}

/// The plugin's face: its gesture and layer are the scene's own, said so; the rest of it (a pose,
/// a prop with its spring, an image by path, events) compiles alone once they are taken out.
#[test]
fn the_plugin_face() {
    let face = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plugins/face.plm");
    let e = units::compile_unit(&face, None).err().expect("a gesture cannot be part of a unit yet");
    eprintln!("{e}");
    assert!(e.contains("'nod' is a gesture of the library") && e.contains("face.plm:"), "{e}");
}

/// A host with two properties of its own the sites read (their size and their arguments).
fn host() -> pleamar::scene::Scene {
    let mut scene = units::read_scene(&unit("inline-empty.plm")).expect("the host");
    let (w, h) = (scene.props.len() as u32, scene.props.len() as u32 + 1);
    scene.props.push(("host_w", 64.0, pleamar::scene::Spring::INSTANT));
    scene.props.push(("host_h", 32.0, pleamar::scene::Spring::INSTANT));
    HOST_PROPS.with(|p| p.set((w, h)));
    scene
}

thread_local! {
    static HOST_PROPS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 1)) };
}

fn site(scene: &pleamar::scene::Scene, name: &str, params: &[(&str, u32)]) -> units::Site {
    use pleamar::scene::{Expr, PropId};
    units::Site {
        name: name.to_owned(),
        row: None,
        when: Expr::K(1.0),
        at_instr: scene.instrs.len(),
        at_behavior: scene.behaviors.len(),
        at_rule: scene.rules.len(),
        size_w: PropId(HOST_PROPS.with(|p| p.get().0)),
        size_h: PropId(HOST_PROPS.with(|p| p.get().1)),
        under: Vec::new(),
        visible: None,
        within: None,
        zblock: None,
        facts: Vec::new(),
        texts: Vec::new(),
        params: params.iter().map(|&(n, p)| (n.to_owned(), PropId(HOST_PROPS.with(|q| if p == 0 { q.get().0 } else { q.get().1 })))).collect(),
        images: Vec::new(),
        shared_props: Vec::new(),
        shared_facts: Vec::new(),
        shared_texts: Vec::new(),
        shared_images: Vec::new(),
        shared_signals: Vec::new(),
    }
}

/// Mounted twice: what it has of its own goes into the scene once, each instance gets its own
/// interface fact, text and event, and hundreds of instances are cheap (the host's names are
/// found once per scene).
#[test]
fn mounting_adds_its_own_once() {
    let mut u = compiled("own.plm");
    u.key = units::UnitKey([7, 7]);
    let mut scene = host();
    let (texts, images, signals, facts) = (scene.texts.len(), scene.images.len(), scene.signals.len(), scene.facts.len());
    let params = [("w", 0), ("h", 1), ("tone.r", 0), ("tone.g", 0), ("tone.b", 0), ("tone.a", 1)];
    let a = { let s = site(&scene, "a", &params); units::add_instance(&mut scene, &u, s) }.expect("a");
    let b = { let s = site(&scene, "b", &params); units::add_instance(&mut scene, &u, s) }.expect("b");
    // Its own text and image once; the text parameter `label` per instance (with its default).
    assert_eq!(scene.texts.len(), texts + 1 + 2, "{:?}", &scene.texts[texts..]);
    assert_eq!(scene.texts[texts].1, "hello from words");
    assert!(scene.texts[texts + 1..].iter().all(|t| t.1 == "hi"));
    assert_eq!(scene.images.len(), images + 1);
    // `pop` per instance, reaching the logic; no fact made (the proto does not read `open`).
    let made: Vec<&str> = scene.signals[signals..].iter().map(|s| s.0).collect();
    assert_eq!(made, ["a.pop", "b.pop"]);
    assert_eq!(scene.facts.len(), facts);
    let (sa, sb) = (&scene.lazy.slots[a], &scene.lazy.slots[b]);
    assert_eq!(sa.proto, sb.proto, "one proto");
    assert_eq!(sa.row_images.iter().find(|m| m.0 == 0).map(|m| m.1), Some(images as u32), "its own image");
    assert_ne!(sa.row_signals, sb.row_signals);
    assert_eq!(sa.row_texts[0], (0, texts as u32), "its own text");
    // Hundreds more.
    let t = std::time::Instant::now();
    for k in 0..300 {
        { let s = site(&scene, &format!("n{k}"), &params); units::add_instance(&mut scene, &u, s) }.expect("one more");
    }
    eprintln!("300 instances added in {:?}", t.elapsed());
    assert_eq!(scene.images.len(), images + 1);
    assert_eq!(scene.lazy.slots.len(), 302);
    // A parameter not given: said, and nothing changed.
    let before = (scene.texts.len(), scene.lazy.slots.len());
    let e = { let s = site(&scene, "c", &params[..1]); units::add_instance(&mut scene, &u, s) }.err().expect("h is missing");
    assert!(e.contains("'param.h' (a property)"), "{e}");
    assert_eq!((scene.texts.len(), scene.lazy.slots.len()), before);
}

/// An instance stamped (as the run time does when it is attached): its own text and image are the
/// ones the scene was given for the unit, its event and its particles' burst the instance's signal,
/// its parameters the site's properties, its library `prop` a property of its own block.
#[test]
fn an_instance_stamped_reads_its_own() {
    use pleamar::scene::{Content, Effect, Instr, Trigger};
    let mut u = compiled("own.plm");
    u.key = units::UnitKey([8, 8]);
    let mut scene = host();
    let (texts, images, signals) = (scene.texts.len() as u32, scene.images.len() as u32, scene.signals.len() as u32);
    let params = [("w", 0), ("h", 1), ("tone.r", 0), ("tone.g", 0), ("tone.b", 0), ("tone.a", 1)];
    let k = { let s = site(&scene, "a", &params); units::add_instance(&mut scene, &u, s) }.expect("a");
    let slot = scene.lazy.slots[k].clone();
    let proto = scene.lazy.protos[slot.proto as usize].clone();
    let at = |n: usize| n..n;
    let block = pleamar::lazy::SlotBlock {
        instrs: scene.instrs.len()..scene.instrs.len() + proto.instrs.len(),
        props: scene.props.len()..scene.props.len() + proto.props.len(),
        behaviors: scene.behaviors.len()..scene.behaviors.len() + proto.behaviors.len(),
        zones: scene.zones.len()..scene.zones.len() + proto.zones.len(),
        rules: at(scene.rules.len()),
        zblocks: at(scene.zblocks.len()),
        zone_springs: at(scene.zone_springs.len()),
        facts: at(scene.facts.len()),
        zparent_base: 1,
        copies_base: 0,
    };
    let s = pleamar::lazy::stamp_instance(&proto, &slot, &block);
    let live: Vec<u32> = s.instrs.iter().filter_map(|i| match i {
        Instr::Text { content, .. } => match &**content {
            Content::Live(t) => Some(t.0),
            _ => None,
        },
        _ => None,
    }).collect();
    assert!(live.contains(&texts), "its own text (Words' greeting) is the scene's {texts}: {live:?}");
    assert!(live.contains(&(texts + 1)), "its text parameter is the one made for it: {live:?}");
    let drawn: Vec<u32> = s.instrs.iter().filter_map(|i| if let Instr::Image { image, .. } = i { Some(image.0) } else { None }).collect();
    assert_eq!(drawn, [images, images], "its own image, twice (by name and as `pic`'s default)");
    let burst: Vec<u32> = s.instrs.iter().filter_map(|i| if let Instr::Particles(p) = i { p.burst.map(|b| b.0) } else { None }).collect();
    assert_eq!(burst, [signals], "the burst is the instance's `a.pop`");
    let emitted: Vec<u32> = s.rules.iter().flat_map(|r| r.effects.iter()).filter_map(|e| if let Effect::Signal(x, _) = e { Some(x.0) } else { None }).collect();
    assert_eq!(emitted, [signals]);
    assert!(s.rules.iter().all(|r| !matches!(r.when, Trigger::On(_))));
    // `glow`, the library's prop, is one of the block's.
    let animated: Vec<u32> = s.rules.iter().flat_map(|r| r.effects.iter()).filter_map(|e| if let Effect::Animate(t) = e { Some(t.prop.0) } else { None }).collect();
    assert!(!animated.is_empty() && animated.iter().all(|p| block.props.contains(&(*p as usize))), "{animated:?} in {:?}", block.props);
}

// ── Track G: what a host shares ──

fn scene_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(name)
}

/// A unit reading shared names compiles with the shared file's declarations: each is named
/// `shared.NAME` (a colour by its four channels), typed (a colour where a colour goes, a number in
/// its size, a yes/no in an `if`), and closed.
#[test]
fn shared_names_compile() {
    let shared = units::read_shared(&unit("shared.plm")).unwrap();
    assert_eq!(shared.names.iter().map(|(n, k)| format!("{} {n}", k.word())).collect::<Vec<_>>(), ["colour card", "colour ink", "number bw", "number bh", "bool dark"]);
    let u = units::compile_unit_shared(&unit("themed.plm"), None, Some(&shared)).unwrap_or_else(|e| panic!("{e}"));
    dump(&u);
    let props = names(&u.proto.ext_props);
    for n in ["shared.card.r", "shared.card.g", "shared.card.b", "shared.ink.r", "shared.bw", "shared.bh", "param.pad"] {
        assert!(props.contains(&n), "{n} not read: {props:?}");
    }
    assert_eq!(names(&u.proto.ext_facts), ["shared.dark"]);
    assert_eq!(u.iface.shared.len(), 5);
    let numbers: Vec<u32> = u.ext_signals.iter().map(|(k, _)| *k).collect();
    assert!(pleamar::lazy::leaks(&u.proto, u.own_texts.len(), u.own_images.len(), &numbers, u.shaders.len()).is_empty());
    // Alone, with its own `share "shared.plm"`: the same.
    let alone = units::compile_unit(&unit("themed.plm"), None).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(names(&alone.proto.ext_props), props);
    // Without any shared file, `card` is a name it cannot see.
    let lib = unit("host-colour.plm");
    let e = units::compile_unit(&lib, None).err().expect("host-colour.plm must not compile");
    assert!(e.contains("'card' is not something this unit can see"), "{e}");
    let with = units::compile_unit_shared(&lib, None, Some(&shared)).unwrap_or_else(|e| panic!("{e}"));
    assert!(names(&with.proto.ext_props).contains(&"shared.card.r"));
}

/// The survey's error repros: what each says now.
#[test]
fn errors_about_colours() {
    let e = units::compile_unit(&unit("host-colour.plm"), None).err().expect("it must not compile");
    eprintln!("{e}\n");
    assert!(e.contains("'card' is not something this unit can see"), "{e}");
    assert!(e.contains("colour parameter (`Piece(card: color)`)") && e.contains("share"), "{e}");
    assert!(!e.contains("unit-host"), "names the hidden host file: {e}");
    let e = units::compile_unit(&unit("host-colour-in-let.plm"), None).err().expect("it must not compile");
    eprintln!("{e}\n");
    assert!(e.contains("'mint' is not something this unit can see"), "{e}");
    assert!(!e.contains("fact mint") && e.contains("`colour mint`"), "{e}");
    assert!(!e.contains("expected a colour") && !e.contains("unit-host"), "{e}");
    let e = units::compile_unit(&unit("own-colour-unseen.plm"), None).err().expect("it must not compile");
    eprintln!("{e}\n");
    assert!(e.contains("'accent' is a colour, read here where a number goes"), "{e}");
    assert!(!e.contains("not something this unit can see"), "{e}");
}

/// The key has the shared names the unit reads (track C): another shared file that only adds a name
/// it does not read, the same key; one that changes a name it reads, another.
#[test]
fn the_key_changes_with_the_shared_file() {
    let a = units::read_shared(&unit("shared.plm")).unwrap();
    let b = units::read_shared(&unit("shared-more.plm")).unwrap();
    let k = |s: Option<&units::Shared>| units::cache::key_for_shared(&unit("themed.plm"), Some("Piece"), s).expect("a key");
    assert_eq!(k(Some(&a)), k(Some(&a)));
    assert_eq!(k(Some(&a)), k(Some(&b)), "shared-more.plm only adds `text who`, which themed.plm does not read");
    assert_ne!(k(Some(&a)), k(None));
    // The same bytes at another path: the same key (only the bytes count).
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-shared-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("copy.plm"), &a.text).unwrap();
    let c = units::read_shared(&dir.join("copy.plm")).unwrap();
    assert_eq!(k(Some(&a)), k(Some(&c)));
    std::fs::write(dir.join("other.plm"), a.text.replace("number bw, bh", "number bw\n    prop bh")).unwrap();
    let d = units::read_shared(&dir.join("other.plm")).unwrap();
    assert_ne!(k(Some(&a)), k(Some(&d)), "`bh` is read, and now it is another kind");
    let _ = std::fs::remove_dir_all(&dir);
}

fn check_args(args: &[&Path]) -> (bool, String) {
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("units-compile-g-{}", std::process::id()));
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pleamar"));
    for gone in ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "PLEAMAR_SOCKETS", "PLEAMAR_TIMING"] {
        c.env_remove(gone);
    }
    c.env("XDG_CACHE_HOME", &cache).env("PLEAMAR_SCENE_CACHE", "off").env("PLEAMAR_NO_SKILL_REFRESH", "1");
    let done = c.arg("--check").args(args).output().expect("pleamar --check runs");
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

/// `--check` of a unit with `--share`, and of hosts that share well and badly.
#[test]
fn check_with_shared_names() {
    let (ok, said) = check_args(&[&unit("host-colour.plm"), Path::new("--share"), &unit("shared.plm")]);
    assert!(ok, "{said}");
    assert!(said.contains("shared names 5 · reads card"), "{said}");
    let (ok, said) = check_args(&[&unit("themed.plm")]);
    assert!(ok && said.contains("reads card, ink, bw, bh, dark"), "{said}");
    let (ok, said) = check_args(&[&scene_file("units_shared.plm")]);
    assert!(ok && said.contains(": ok ·"), "{said}");
    let (ok, said) = check_args(&[&scene_file("units_shared_missing.plm")]);
    assert!(!ok, "{said}");
    assert!(said.contains("units_shared_missing.plm:10:") && said.contains("'ink' is shared (shared.plm) as a colour, and this scene has none called so"), "{said}");
    let (ok, said) = check_args(&[&scene_file("units_shared_bad_type.plm")]);
    assert!(!ok, "{said}");
    assert!(said.contains("units_shared_bad_type.plm:11:") && said.contains("'bw' is a number in shared.plm, and here it is a colour"), "{said}");
    let (ok, said) = check_args(&[&scene_file("units_shared_none.plm")]);
    assert!(!ok, "{said}");
    // (The first it reads: the shared names it is compiled with are in the order of their names.)
    assert!(said.contains("reads 'bh', a name its host shares, and this scene shares nothing"), "{said}");
    let (ok, said) = check_args(&[&scene_file("units_mount_one_iface.plm")]);
    assert!(ok, "{said}");
}

// ── Track J: an include in a unit, the host's language ──

/// An `include` inside a library's component (a unit's, or a library the scene imports) is its part,
/// put in place: it used to reach the compiler as a page mark and panic.
#[test]
fn an_include_inside_a_unit() {
    let u = compiled("inc_unit.plm");
    assert!(u.proto.instrs.iter().any(|i| matches!(i, pleamar::scene::Instr::Shape { .. } | pleamar::scene::Instr::Solid { .. })), "the part's box is in the unit");
    let (ok, out, err) = check("inc_host.plm");
    assert!(ok, "{out}{err}");
}

/// Mounted in a scene with translations, a unit is compiled with those of the texts it writes, its
/// `locale` the scene's; alone, as before (and keyed apart).
#[test]
fn a_unit_speaks_its_hosts_language() {
    use pleamar::scene::{Content, Instr};
    let translations = || {
        let mut es = std::collections::HashMap::new();
        es.insert("Skip".to_owned(), "Omitir".to_owned());
        es.insert("Only the host says this".to_owned(), "Solo la escena dice esto".to_owned());
        std::sync::Arc::new(vec![("es".to_owned(), es)])
    };
    let translated = |u: &UnitProto| {
        u.proto.instrs.iter().find_map(|i| match i {
            Instr::Text { content, .. } => match &**content {
                Content::Translated { versions, .. } => Some(versions.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>().join(" | ")),
                _ => None,
            },
            _ => None,
        })
    };
    let alone = units::load(&unit("tr_unit.plm"), Some("C")).expect("alone");
    assert_eq!(translated(&alone), None);
    let mounted = units::with_host_translations(Some(translations()), || units::load(&unit("tr_unit.plm"), Some("C"))).expect("with the host's");
    let versions = translated(&mounted).expect("its text is translated");
    assert!(versions.contains("Omitir") && !versions.contains("Solo"), "{versions}");
    assert!(names(&mounted.proto.ext_facts).contains(&"locale"), "{:?}", names(&mounted.proto.ext_facts));
    assert_ne!(alone.key, mounted.key, "a unit with the host's tables is another entry");
    let (ok, out, err) = check("tr_host.plm");
    assert!(ok, "{out}{err}");
    // With tables of its own (it imports the language files): translated too, by the scene's `locale`.
    let own = units::load(&unit("tr_own.plm"), Some("C")).expect("with its own tables");
    assert!(translated(&own).is_some_and(|v| v.contains("Omitir")));
    assert!(names(&own.proto.ext_facts).contains(&"locale"));
}

/// A mount's `while` may read the unit's arguments by their names (a word the host does not have).
#[test]
fn a_mounts_while_reads_its_arguments() {
    let (ok, out, err) = check("while_param_host.plm");
    assert!(ok, "{out}{err}");
}

/// A unit's `for … key …` over its own model: the model is made keyed (it used to be refused,
/// «it changes what was made before it»), alone and mounted.
#[test]
fn a_keyed_list_inside_a_unit() {
    let u = compiled("keyed_unit.plm");
    assert!(!u.proto.instrs.is_empty());
    let (ok, out, err) = check("keyed_host.plm");
    assert!(ok, "{out}{err}");
}

/// A box named in a `repeat` (`row mcb.$j`) is named by its number by the rules after it, in a
/// unit and in a component's copies.
#[test]
fn a_box_named_in_a_repeat_inside_a_unit() {
    compiled("rep_unit.plm");
    for host in ["rep_comp_host.plm", "rep_for_host.plm"] {
        let (ok, out, err) = check(host);
        assert!(ok, "{host}: {out}{err}");
    }
}
