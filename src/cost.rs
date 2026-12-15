//! The cost meter: what each mounted unit costs the scene it is mounted in (`docs/design-units.md`,
//! section 11). A unit is anything a scene mounts (`mount … as NAME`, a value mount's candidates, an
//! include made a unit): its cost is counted by its name, all its instances together.
//!
//! - **To hold** (`Holds`): what one instance puts in the scene —instructions, properties and their
//!   springs, behaviors, rules, zones, facts— and roughly the bytes of it. `pleamar --check` says it
//!   for each unit a scene mounts, and for a unit checked alone.
//! - **To run** (`Meter`): nothing is measured unless someone asks (`cost` over the scene's socket,
//!   `pleamar --say SCENE cost 3s`). While it measures, the render notes whose rules and behaviors it
//!   works out (timed where a stretch of one unit's work starts and ends), whose springs it steps,
//!   whose instructions it puts together when it composes the drawing (the drawing's time shared by
//!   them), and which unit's motion, seen, kept the window going round (its wakeups). Asked again, it
//!   says each unit's averages since it started; nobody asking for a minute, it stops by itself.
//!   Off, the render pays one `Option` test at each place it would note something.

use crate::lazy::{LazyBranches, LazyProto, LazyRuntime};
use crate::scene::{Behavior, Scene};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the meter goes on after it was last asked, when nobody says `cost stop`: a program that
/// asked once and went away does not leave it measuring.
pub const IDLE_STOP: Duration = Duration::from_secs(60);

/// What one instance of a unit puts in the scene.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Holds {
    pub instructions: usize,
    pub properties: usize,
    /// Of the properties, those with a spring (not set at once).
    pub springs: usize,
    pub behaviors: usize,
    /// Of the behaviors, those that move by themselves every round they are seen (`blink`, `wave`,
    /// a spin, a gaze): a unit with one keeps its window going round while it is on screen.
    pub by_itself: usize,
    pub rules: usize,
    pub zones: usize,
    pub facts: usize,
}

impl Holds {
    /// What an instance of this prototype holds (all of it, also what it hides until shown).
    pub fn of(p: &LazyProto) -> Holds {
        let p = p.whole.as_deref().unwrap_or(p);
        Holds {
            instructions: p.instrs.len(),
            properties: p.props.len(),
            springs: p.props.iter().filter(|(_, _, s)| !s.is_instant()).count(),
            behaviors: p.behaviors.len(),
            by_itself: p.behaviors.iter().filter(|b| matches!(b, Behavior::Blink { .. } | Behavior::Wave { .. } | Behavior::Advance { .. } | Behavior::Gaze { .. })).count(),
            rules: p.rules.len(),
            zones: p.zones.len(),
            facts: p.facts.len(),
        }
    }

    /// Roughly what it takes in memory, in bytes: its entries in the scene's lists and in the render's
    /// (what an expression points to is not counted, so it is a floor).
    pub fn bytes(&self) -> usize {
        use std::mem::size_of;
        self.instructions * (size_of::<crate::scene::Instr>() + 16)
            + self.properties * (size_of::<(&str, f32, crate::scene::Spring)>() + size_of::<crate::scene::Animated>() + 8)
            + self.behaviors * (size_of::<Behavior>() + 16)
            + self.rules * (size_of::<crate::scene::Rule>() + 32)
            + self.zones * (size_of::<crate::scene::Zone>() + 32)
            + self.facts * (size_of::<(&str, f32)>() + 8)
    }

    /// `212 instructions, 40 properties (3 with a spring), …`, as `--check` says it.
    pub fn said(&self) -> String {
        let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        let mut s = format!("{}, {}", n(self.instructions, "instruction", "instructions"), n(self.properties, "property", "properties"));
        if self.springs > 0 {
            s += &format!(" ({} with a spring)", self.springs);
        }
        s += &format!(", {}", n(self.behaviors, "behavior", "behaviors"));
        if self.by_itself > 0 {
            s += &format!(" ({} moving by itself)", self.by_itself);
        }
        s += &format!(", {}, {}, {} · ~{} KB", n(self.rules, "rule", "rules"), n(self.zones, "zone", "zones"), n(self.facts, "fact", "facts"), self.bytes().div_ceil(1024));
        s
    }

    fn json(&self) -> String {
        format!(
            "{{\"instructions\":{},\"properties\":{},\"springs\":{},\"behaviors\":{},\"by_itself\":{},\"rules\":{},\"zones\":{},\"facts\":{},\"bytes\":{}}}",
            self.instructions, self.properties, self.springs, self.behaviors, self.by_itself, self.rules, self.zones, self.facts, self.bytes()
        )
    }
}

/// A path as it is said: relative to where the program runs, when it is under it.
fn shown(p: &std::path::Path) -> String {
    let here = std::env::current_dir().ok();
    let rel = here.as_deref().and_then(|h| p.strip_prefix(h).ok()).unwrap_or(p);
    rel.to_string_lossy().into_owned()
}

/// The file of a unit mounted in this scene, by its key (or the deferred source it comes from).
fn path_of(lazy: &LazyBranches, key: crate::units::UnitKey, deferred: Option<crate::units::mount::DeferredMount>) -> String {
    if let Some(d) = deferred.and_then(|d| lazy.deferred_units.get(d.source as usize)) {
        return shown(&d.path);
    }
    lazy.unit_sources.iter().find(|s| s.key == key).map_or_else(String::new, |s| shown(&s.path))
}

/// The proto of a unit mounted in this scene, if it is there (a deferred one is not until it is first shown).
fn proto_of(lazy: &LazyBranches, key: crate::units::UnitKey) -> Option<&LazyProto> {
    lazy.unit_proto(key).and_then(|i| lazy.protos.get(i as usize)).map(|p| &**p)
}

/// `pleamar --check`: a line for each unit the scene mounts, by name: what one instance holds and
/// where it can be (sites: one per mount, one per row for a mount inside a list's rows).
pub fn check_lines(lazy: &LazyBranches) -> Vec<String> {
    struct Seen {
        path: String,
        key: crate::units::UnitKey,
        sites: usize,
        in_rows: bool,
    }
    let mut by: Vec<(String, Seen)> = Vec::new();
    let mut note = |name: &str, key, deferred, sites: usize, in_rows: bool| match by.iter_mut().find(|(n, _)| n == name) {
        Some((_, s)) => {
            s.sites += sites;
            s.in_rows |= in_rows;
        }
        None => by.push((name.to_owned(), Seen { path: path_of(lazy, key, deferred), key, sites, in_rows })),
    };
    // The sites of the scene, and those inside a prototype (a list's row, a unit mounting another):
    // as many as the slots of that prototype.
    let rows_of = |proto: u32| lazy.slots.iter().filter(|s| s.proto == proto).count().max(1);
    let base = lazy.slots.iter().map(|s| (s, 1usize, s.row || s.instance.as_ref().is_some_and(|i| i.row.is_some())));
    let nested = lazy.nested.iter().flat_map(|(p, sites)| sites.iter().map(move |s| (s, rows_of(*p), true)));
    for (slot, n, in_rows) in base.chain(nested) {
        let choices = lazy.choices(slot);
        if !choices.is_empty() {
            for c in choices {
                note(&c.name, c.unit, c.deferred, n, in_rows || c.row.is_some());
            }
        } else if let Some(i) = &slot.instance {
            note(&i.name, i.unit, slot.deferred, n, in_rows);
        }
    }
    by.sort_by(|a, b| a.0.cmp(&b.0));
    by.into_iter()
        .map(|(name, s)| {
            let place = if s.path.is_empty() { String::new() } else { format!(" ({})", s.path) };
            let holds = proto_of(lazy, s.key).map_or_else(|| "not compiled yet (compiled when first shown)".to_owned(), |p| Holds::of(p).said() + " each");
            let sites = format!("{} site{}{}", s.sites, if s.sites == 1 { "" } else { "s" }, if s.in_rows { " in rows" } else { "" });
            format!("cost   · {name}{place}: {holds} · {sites}")
        })
        .collect()
}

/// What was seen of one unit while measuring.
#[derive(Default)]
struct Unit {
    name: String,
    path: String,
    holds: Holds,
    /// Instances attached now, and the most at once.
    now: u32,
    most: u32,
    /// How long it was on (some instance attached), on the render's clock.
    on: Duration,
    on_since: Option<Instant>,
    /// Its rules and behaviors, timed; its share of the springs' step and of the drawing.
    logic_ns: u64,
    springs_ns: f64,
    drawing_ns: f64,
    /// The most of those in one round.
    max_ns: f64,
    round_ns: f64,
    rules: u64,
    behaviors: u64,
    steps: u64,
    drawn: u64,
    /// Rounds it did something in; rounds its motion, seen, kept the window going.
    worked: u64,
    awake: u64,
}

const WORKED: u8 = 1;
const AWAKE: u8 = 2;

/// The meter, while someone measures (`Option<Meter>` in the render: `None` costs nothing).
pub struct Meter {
    /// On the render's clock: when it started, and when it was last asked.
    from: Instant,
    pub asked: Instant,
    /// What the owners below were worked out for: the scene's sizes and the runtime's generation.
    made_for: [usize; 6],
    units: Vec<Unit>,
    by_name: HashMap<String, u16>,
    /// The unit (its place in `units`, plus one; 0 the host) each rule, behavior, property and
    /// instruction of the scene belongs to.
    rules: Vec<u16>,
    behaviors: Vec<u16>,
    props: Vec<u16>,
    pub instrs: Arc<Vec<u16>>,
    /// The stretch of work being timed: whose, and since when.
    span: u16,
    span_t: Option<Instant>,
    round_t: Option<Instant>,
    touched: Vec<u8>,
    rounds: u64,
    frames: u64,
    round_ns: u64,
}

impl Meter {
    pub fn new() -> Meter {
        let now = crate::clock::now();
        Meter {
            from: now,
            asked: now,
            made_for: [usize::MAX; 6],
            units: Vec::new(),
            by_name: HashMap::new(),
            rules: Vec::new(),
            behaviors: Vec::new(),
            props: Vec::new(),
            instrs: Arc::new(Vec::new()),
            span: 0,
            span_t: None,
            round_t: None,
            touched: Vec::new(),
            rounds: 0,
            frames: 0,
            round_ns: 0,
        }
    }

    /// Whether nobody has asked for so long that it should stop.
    pub fn forgotten(&self) -> bool {
        crate::clock::since(self.asked) > IDLE_STOP
    }

    /// How many owners there are (the host and each unit): the length a count by owner needs.
    pub fn owners(&self) -> usize {
        self.units.len() + 1
    }

    /// A round begins: whose is what, worked out again when an instance came or went (or the scene changed).
    pub fn round(&mut self, scene: &Scene, rt: &LazyRuntime, props: usize) {
        self.round_t = Some(Instant::now());
        let made_for = [scene.rules.len(), scene.behaviors.len(), props, scene.instrs.len(), rt.generation as usize, rt.slots.len()];
        if made_for != self.made_for {
            self.made_for = made_for;
            self.owners_again(scene, rt, props);
        }
    }

    fn owners_again(&mut self, scene: &Scene, rt: &LazyRuntime, props: usize) {
        let lazy = &scene.lazy;
        let mut rules = std::mem::take(&mut self.rules);
        let mut behaviors = std::mem::take(&mut self.behaviors);
        let mut owned_props = std::mem::take(&mut self.props);
        let mut instrs = Arc::try_unwrap(std::mem::take(&mut self.instrs)).unwrap_or_default();
        for (v, n) in [(&mut rules, scene.rules.len()), (&mut behaviors, scene.behaviors.len()), (&mut owned_props, props), (&mut instrs, scene.instrs.len())] {
            v.clear();
            v.resize(n, 0);
        }
        for u in &mut self.units {
            u.now = 0;
        }
        for (i, st) in rt.slots.iter().enumerate() {
            let Some(block) = &st.block else { continue };
            let Some((name, key, deferred)) = unit_of(lazy, rt, i) else { continue };
            let owner = match self.by_name.get(&name) {
                Some(&o) => o,
                None => {
                    if self.units.len() >= u16::MAX as usize - 1 {
                        continue;
                    }
                    let holds = st.proto.and_then(|p| lazy.protos.get(p as usize)).map(|p| Holds::of(p)).unwrap_or_default();
                    self.units.push(Unit { name: name.clone(), path: path_of(lazy, key, deferred), holds, ..Unit::default() });
                    self.touched.push(0);
                    let o = self.units.len() as u16;
                    self.by_name.insert(name, o);
                    o
                }
            };
            // (A part of an instance, shown later, counts as more of the same instance.)
            if !lazy.slots.get(i).is_some_and(|s| s.part) {
                self.units[owner as usize - 1].now += 1;
            }
            for (v, r) in [(&mut rules, &block.rules), (&mut behaviors, &block.behaviors), (&mut owned_props, &block.props), (&mut instrs, &block.instrs)] {
                let end = r.end.min(v.len());
                if r.start < end {
                    v[r.start..end].fill(owner);
                }
            }
        }
        let now = crate::clock::now();
        for u in &mut self.units {
            u.most = u.most.max(u.now);
            match (u.now > 0, u.on_since) {
                (true, None) => u.on_since = Some(now),
                (false, Some(t)) => {
                    u.on += now.saturating_duration_since(t);
                    u.on_since = None;
                }
                _ => {}
            }
        }
        self.rules = rules;
        self.behaviors = behaviors;
        self.props = owned_props;
        self.instrs = Arc::new(instrs);
    }

    /// Work from here on is that owner's: the stretch before is closed (and timed, if a unit's).
    #[inline]
    fn at(&mut self, owner: u16) {
        if owner == self.span {
            return;
        }
        let now = Instant::now();
        if self.span != 0 {
            if let Some(t) = self.span_t {
                let ns = now.saturating_duration_since(t).as_nanos() as u64;
                let u = &mut self.units[self.span as usize - 1];
                u.logic_ns += ns;
                u.round_ns += ns as f64;
            }
        }
        self.span = owner;
        self.span_t = Some(now);
    }

    /// A rule is looked at.
    #[inline]
    pub fn rule(&mut self, k: usize) {
        let o = self.rules.get(k).copied().unwrap_or(0);
        self.at(o);
        if o != 0 {
            self.units[o as usize - 1].rules += 1;
            self.touched[o as usize - 1] |= WORKED;
        }
    }

    /// A behavior (a bind, a follow, a blink…) is worked out.
    #[inline]
    pub fn behavior(&mut self, k: usize) {
        let o = self.behaviors.get(k).copied().unwrap_or(0);
        self.at(o);
        if o != 0 {
            self.units[o as usize - 1].behaviors += 1;
            self.touched[o as usize - 1] |= WORKED;
        }
    }

    /// The work being timed ends (the host's, as far as the meter is concerned).
    #[inline]
    pub fn pause(&mut self) {
        self.at(0);
    }

    /// The springs were stepped (`moving`, those that may move, before the step), in `ns`: shared by
    /// how many of them each unit has.
    pub fn springs(&mut self, moving: &[u32], ns: u64) {
        if moving.is_empty() {
            return;
        }
        let mut by = vec![0u32; self.owners()];
        for &k in moving {
            by[self.props.get(k as usize).copied().unwrap_or(0) as usize] += 1;
        }
        let share = ns as f64 / moving.len() as f64;
        for (o, &n) in by.iter().enumerate().skip(1).filter(|(_, n)| **n > 0) {
            let u = &mut self.units[o - 1];
            u.steps += n as u64;
            u.springs_ns += share * n as f64;
            u.round_ns += share * n as f64;
            self.touched[o - 1] |= WORKED;
        }
    }

    /// What moved there (a property), seen, keeps the window going round this round.
    #[inline]
    pub fn awake(&mut self, prop: usize) {
        let o = self.props.get(prop).copied().unwrap_or(0);
        if o != 0 {
            self.touched[o as usize - 1] |= AWAKE | WORKED;
        }
    }

    /// The drawing was put together in `ns`; `made` says how many instructions of each owner were
    /// worked on (not copied from the frame before): the time is shared by them. Emptied for the next.
    pub fn composed(&mut self, made: &mut Vec<u32>, ns: u64) {
        let total: u64 = made.iter().map(|&n| n as u64).sum();
        if total > 0 {
            for (o, &n) in made.iter().enumerate().skip(1).filter(|(_, n)| **n > 0) {
                let Some(u) = self.units.get_mut(o - 1) else { continue };
                let share = ns as f64 * n as f64 / total as f64;
                u.drawn += n as u64;
                u.drawing_ns += share;
                u.round_ns += share;
                self.touched[o - 1] |= WORKED;
            }
        }
        made.clear();
        made.resize(self.owners(), 0);
    }

    /// A round ends; `drew`: it made a frame.
    pub fn end_round(&mut self, drew: bool) {
        self.pause();
        self.rounds += 1;
        self.frames += drew as u64;
        if let Some(t) = self.round_t.take() {
            self.round_ns += t.elapsed().as_nanos() as u64;
        }
        for (u, t) in self.units.iter_mut().zip(self.touched.iter_mut()) {
            u.worked += (*t & WORKED != 0) as u64;
            u.awake += (*t & AWAKE != 0) as u64;
            u.max_ns = u.max_ns.max(u.round_ns);
            u.round_ns = 0.0;
            *t = 0;
        }
    }

    /// What was measured since it started: a line for the window and one for each unit, the dearest
    /// first; or the same as one JSON object.
    pub fn report(&self, json: bool) -> String {
        let now = crate::clock::now();
        let secs = now.saturating_duration_since(self.from).as_secs_f64().max(1e-3);
        let rounds = self.rounds.max(1) as f64;
        let ms = |ns: f64| ns / 1e6;
        struct Row<'a> {
            u: &'a Unit,
            on: f64,
            total_ns: f64,
        }
        let mut rows: Vec<Row> = self
            .units
            .iter()
            .map(|u| Row { u, on: (u.on + u.on_since.map_or(Duration::ZERO, |t| now.saturating_duration_since(t))).as_secs_f64(), total_ns: u.logic_ns as f64 + u.springs_ns + u.drawing_ns })
            .collect();
        rows.sort_by(|a, b| b.total_ns.total_cmp(&a.total_ns).then_with(|| a.u.name.cmp(&b.u.name)));
        if json {
            let units: Vec<String> = rows
                .iter()
                .map(|r| {
                    let u = r.u;
                    format!(
                        "{{\"name\":{},\"path\":{},\"instances\":{},\"most\":{},\"on_s\":{:.2},\"ms_frame\":{:.4},\"ms_working\":{:.4},\"ms_max\":{:.4},\"ms_second\":{:.4},\"ms_logic\":{:.4},\"ms_springs\":{:.4},\"ms_drawing\":{:.4},\"awake_per_s\":{:.2},\"worked_per_s\":{:.2},\"rules\":{},\"behaviors\":{},\"spring_steps\":{},\"drawn\":{},\"holds\":{}}}",
                        json_text(&u.name),
                        json_text(&u.path),
                        u.now,
                        u.most,
                        r.on,
                        ms(r.total_ns) / rounds,
                        ms(r.total_ns) / u.worked.max(1) as f64,
                        ms(u.max_ns),
                        ms(r.total_ns) / secs,
                        ms(u.logic_ns as f64) / rounds,
                        ms(u.springs_ns) / rounds,
                        ms(u.drawing_ns) / rounds,
                        u.awake as f64 / secs,
                        u.worked as f64 / secs,
                        u.rules,
                        u.behaviors,
                        u.steps,
                        u.drawn,
                        u.holds.json()
                    )
                })
                .collect();
            return format!(
                "{{\"seconds\":{secs:.2},\"rounds\":{},\"frames\":{},\"ms_round\":{:.4},\"units\":[{}]}}\n",
                self.rounds,
                self.frames,
                ms(self.round_ns as f64) / rounds,
                units.join(",")
            );
        }
        let mut out = format!(
            "cost · {secs:.1} s measured · {} rounds ({:.1} a second), {} drew a frame · a round {:.2} ms\n",
            self.rounds,
            self.rounds as f64 / secs,
            self.frames,
            ms(self.round_ns as f64) / rounds
        );
        if rows.is_empty() {
            out += "cost · no unit was mounted meanwhile\n";
        }
        for r in &rows {
            let u = r.u;
            out += &format!(
                "{}{} · {} instance{} now ({} at most), on {:.1} s · {:.3} ms a round (rules and behaviors {:.3}, springs {:.3}, drawing {:.3}), {:.3} in the rounds it works, {:.3} at most · kept the window going {:.1} rounds a second · each holds {}\n",
                u.name,
                if u.path.is_empty() { String::new() } else { format!(" ({})", u.path) },
                u.now,
                if u.now == 1 { "" } else { "s" },
                u.most,
                r.on,
                ms(r.total_ns) / rounds,
                ms(u.logic_ns as f64) / rounds,
                ms(u.springs_ns) / rounds,
                ms(u.drawing_ns) / rounds,
                ms(r.total_ns) / u.worked.max(1) as f64,
                ms(u.max_ns),
                u.awake as f64 / secs,
                u.holds.said()
            );
        }
        out
    }
}

impl Default for Meter {
    fn default() -> Self {
        Meter::new()
    }
}

fn json_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// The unit an attached slot is an instance of: its name, key and deferred source. A part of an
/// instance (shown later) is its instance's; a list's row is no unit (`None`).
fn unit_of(lazy: &LazyBranches, rt: &LazyRuntime, mut i: usize) -> Option<(String, crate::units::UnitKey, Option<crate::units::mount::DeferredMount>)> {
    for _ in 0..8 {
        let slot = lazy.slots.get(i)?;
        let choices = lazy.choices(slot);
        if let Some(c) = rt.slots.get(i).and_then(|s| s.choice).and_then(|c| choices.get(c)) {
            return Some((c.name.clone(), c.unit, c.deferred));
        }
        if let Some(inst) = &slot.instance {
            return Some((inst.name.clone(), inst.unit, slot.deferred));
        }
        if !slot.part {
            return None;
        }
        i = rt.slots.get(i)?.parent?;
    }
    None
}

/// What the socket's `cost` asks (`lib.rs`): start (again) and say nothing yet, or say what it saw.
pub enum Ask {
    Start,
    Say { json: bool, stop: bool, to: std::sync::mpsc::Sender<String> },
}

/// `cost …` said to a scene: what to ask the render, and how long to measure first, if a time is said
/// (`cost 3s json`: start, wait three seconds, say it, stop).
pub fn read_command(words: &str) -> Result<(bool, bool, Option<Duration>), String> {
    let (mut json, mut stop, mut secs) = (false, false, None);
    for w in words.split_whitespace() {
        match w {
            "json" => json = true,
            "stop" => stop = true,
            w => match w.trim_end_matches('s').parse::<f32>() {
                Ok(s) if s > 0.0 && s <= 600.0 => secs = Some(Duration::from_secs_f32(s)),
                _ => return Err(format!("cost takes: nothing (start, or say what it saw since), a time to measure (`3s`), `json`, `stop`; not '{w}'")),
            },
        }
    }
    Ok((json, stop, secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_read() {
        assert_eq!(read_command("").unwrap(), (false, false, None));
        assert_eq!(read_command("3s json").unwrap(), (true, false, Some(Duration::from_secs(3))));
        assert_eq!(read_command("stop").unwrap(), (false, true, None));
        assert_eq!(read_command("0.5").unwrap().2, Some(Duration::from_millis(500)));
        assert!(read_command("soon").is_err());
        assert!(read_command("0s").is_err());
    }

    #[test]
    fn work_is_timed_by_whose_it_is_and_shared() {
        let mut m = Meter::new();
        m.units.push(Unit { name: "a".into(), ..Unit::default() });
        m.units.push(Unit { name: "b".into(), ..Unit::default() });
        m.touched = vec![0; 2];
        m.rules = vec![0, 1, 1, 2];
        m.behaviors = vec![2, 0];
        m.props = vec![0, 1, 2, 2];
        m.round_t = Some(Instant::now());
        for k in 0..4 {
            m.rule(k);
            std::thread::sleep(Duration::from_millis(2));
        }
        m.behavior(0);
        m.behavior(1);
        m.springs(&[1, 2, 3, 0], 4_000_000);
        m.awake(3);
        let mut made = vec![10, 30, 0];
        m.composed(&mut made, 8_000_000);
        assert_eq!(made, vec![0, 0, 0], "the counts are emptied for the next drawing");
        m.end_round(true);
        let (a, b) = (&m.units[0], &m.units[1]);
        assert_eq!((a.rules, b.rules, a.behaviors, b.behaviors), (2, 1, 0, 1));
        assert!(a.logic_ns >= 4_000_000, "two rules of a, each 2 ms: {}", a.logic_ns);
        assert!(b.logic_ns >= 2_000_000 && b.logic_ns < a.logic_ns, "{} {}", b.logic_ns, a.logic_ns);
        assert_eq!((a.springs_ns as u64, b.springs_ns as u64), (1_000_000, 2_000_000), "a quarter and a half of the step");
        assert_eq!(a.drawing_ns as u64, 6_000_000, "30 of the 40 instructions made");
        assert_eq!((a.awake, b.awake, a.worked, b.worked), (0, 1, 1, 1));
        let j = m.report(true);
        assert!(j.contains("\"name\":\"a\"") && j.contains("\"rounds\":1,\"frames\":1"), "{j}");
        let t = m.report(false);
        assert!(t.lines().nth(1).unwrap().starts_with("a "), "the dearest first: {t}");
    }
}
