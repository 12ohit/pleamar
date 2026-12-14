//! Measuring only: where a round goes while rows come in (`PLEAMAR_BENCH_ROUNDS`, said on its
//! line), and what a row that comes in is made of (`PLEAMAR_ROW_KINDS`). Without them, nothing.
use crate::lazy::SlotBlock;
use crate::scene::{Ctx, Instr, Scene};
use std::cell::RefCell;
use std::sync::LazyLock;
use std::time::Instant;

pub(crate) const LETTERS: usize = 0;
pub(crate) const SECOND_LOOK: usize = 1;
pub(crate) const MEASURE: usize = 2;
pub(crate) const SETTLE: usize = 3;
pub(crate) const SYNC_FIRST: usize = 4;
pub(crate) const SYNC_LATE: usize = 5;
pub(crate) const RESOLVE: usize = 6;
pub(crate) const STAMP: usize = 7;
pub(crate) const READS: usize = 8;
pub(crate) const VECTORS: usize = 9;
pub(crate) const WRITE: usize = 10;
pub(crate) const INDEXES: usize = 11;
pub(crate) const STATE: usize = 12;
pub(crate) const AFTER: usize = 13;
pub(crate) const ORDERS: usize = 14;
pub(crate) const SHAPE: usize = 15;
pub(crate) const PASSES: usize = 16;
pub(crate) const ATTACHES: usize = 17;
/// Those of them that were in sight already: the ones a frame had to wait for.
pub(crate) const IN_SIGHT: usize = 18;
const N: usize = 19;
const NAMES: [&str; N] = ["letters-wait", "second-look", "measure-rows", "settle-lists", "sync-first", "sync-late", "a:resolve", "a:stamp", "a:reads", "a:vectors", "a:write-scene", "a:indexes", "a:state+binds", "a:rest", "rebuild-orders", "shape-texts", "passes", "attaches", "in-sight"];

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("PLEAMAR_BENCH_ROUNDS").is_some());
static KINDS: LazyLock<bool> = LazyLock::new(|| std::env::var_os("PLEAMAR_ROW_KINDS").is_some());
thread_local! { static SUMS: RefCell<([f64; N], [u32; N])> = const { RefCell::new(([0.0; N], [0; N])) }; }

/// Counts from here until it is dropped.
pub(crate) struct Lap(usize, Option<Instant>);

pub(crate) fn lap(of: usize) -> Lap {
    Lap(of, ON.then(Instant::now))
}

impl Drop for Lap {
    fn drop(&mut self) {
        if let Some(t) = self.1 {
            add(self.0, t.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

pub(crate) fn add(of: usize, ms: f64) {
    if *ON {
        SUMS.with_borrow_mut(|s| {
            s.0[of] += ms;
            s.1[of] += 1;
        });
    }
}

/// What was added since the last time: `name ms/times`.
pub(crate) fn take() -> String {
    SUMS.with_borrow_mut(|s| {
        let said = (0..N).filter(|&i| s.1[i] > 0).map(|i| format!("{} {:.2}/{}", NAMES[i], s.0[i], s.1[i])).collect::<Vec<_>>().join(" ");
        *s = ([0.0; N], [0; N]);
        said
    })
}

pub(crate) fn kinds() -> bool {
    *KINDS
}

fn names_in(e: &str, scene: &Scene) -> String {
    let mut out = String::new(); let mut rest = e;
    while let Some(i) = rest.find(|ch: char| ch.is_ascii_digit()) {
        out.push_str(&rest[..i]); rest = &rest[i..];
        let n = rest.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(rest.len());
        let id: usize = rest[..n].parse().unwrap_or(usize::MAX);
        if out.ends_with("FactId(") { out.push_str(scene.facts.get(id).map_or("?", |f| f.0)); } else if out.ends_with("PropId(") { out.push_str(scene.props.get(id).map_or("?", |f| f.0)); } else { out.push_str(&rest[..n]); }
        rest = &rest[n..];
    }
    out.push_str(rest); out
}

/// Measurement only: what a block that comes in is made of, and how much of it paints now.
pub(crate) fn row_kinds(scene: &Scene, block: &SlotBlock, c: Ctx, slot: usize) {
    let mut kinds: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
    let mut stack: Vec<bool> = vec![true];
    let (mut hidden_groups, mut hidden_instrs, mut texts_empty) = (0, 0, 0);
    for x in &scene.instrs[block.instrs.clone()] {
        let on = *stack.last().unwrap_or(&true);
        if !on { hidden_instrs += 1; }
        let shown = match x {
            Instr::Opacity(Some(e)) | Instr::Fade(e) => { let y = on && e.eval(c) > 0.003; if on && !y { hidden_groups += 1; } stack.push(y); y }
            Instr::Opacity(None) => { stack.pop(); on }
            Instr::Effect(_) => { stack.push(on); on }
            Instr::Fill { alpha, .. } | Instr::Solid { alpha, .. } => on && alpha.eval(c) > 0.003,
            Instr::Text { alpha, .. } => { let y = on && alpha.eval(c) > 0.003; if !y { texts_empty += 1; } y }
            Instr::Image { alpha, .. } => on && alpha.eval(c) > 0.003,
            _ => on,
        };
        let name = format!("{x:?}"); let name = name.split(|ch: char| !ch.is_alphanumeric()).next().unwrap_or("?").to_owned();
        let k = kinds.entry(name).or_default(); k.0 += 1; k.1 += shown as u32;
    }
    println!("kinds · slot {slot} · {} instrs · inside hidden groups {hidden_instrs} (of {hidden_groups} groups) · texts not shown {texts_empty} · {}", block.instrs.len(), kinds.iter().map(|(k, (n, s))| format!("{k} {s}/{n}")).collect::<Vec<_>>().join(" "));
    if block.instrs.len() > 4000 && block.instrs.len() < 6000 {
        static EVER: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
        let mut ever = EVER.lock().unwrap(); ever.resize(block.instrs.len(), 0);
        // (group that hides first: where, how long, its condition)
        let mut open: Vec<(usize, bool, String)> = Vec::new(); let mut said = Vec::new();
        for (k, x) in scene.instrs[block.instrs.clone()].iter().enumerate() {
            let on = open.last().is_none_or(|o| o.1);
            match x {
                Instr::Opacity(Some(e)) | Instr::Fade(e) => { let y = on && e.eval(c) > 0.001; open.push((k, y, if on && !y { names_in(&format!("{e:?}"), scene) } else { String::new() })); if y { ever[k] += 1; } }
                Instr::Effect(_) => open.push((k, on, String::new())),
                Instr::Opacity(None) => if let Some((from, y, what)) = open.pop() { if !y && !what.is_empty() { said.push((k - from, from, what)); } },
                _ => if on { ever[k] += 1; }
            }
        }
        said.sort_by(|a, b| b.0.cmp(&a.0));
        println!("kinds · ever shown so far: {} of {} instrs", ever.iter().filter(|n| **n > 0).count(), ever.len());
        if slot % 10 == 0 { for (n, from, what) in said.iter().take(40) { println!("kinds · hides {n} at {from}: {}", what.chars().take(420).collect::<String>()); } }
    }
    let mut b: std::collections::BTreeMap<String, u32> = Default::default();
    for x in &scene.behaviors[block.behaviors.clone()] { let n = format!("{x:?}"); *b.entry(n.split(|ch: char| !ch.is_alphanumeric()).next().unwrap_or("?").to_owned()).or_default() += 1; }
    println!("kinds · slot {slot} · behaviors {b:?} · rules {} · zones {} · props {} · facts {}", block.rules.len(), block.zones.len(), block.props.len(), block.facts.len());
}
