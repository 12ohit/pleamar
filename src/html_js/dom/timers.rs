//! Timers and animation frames on the host's clock. JS keeps the callbacks; this keeps *when*.

use super::{JsFault, Shared};
use rquickjs::Ctx;

#[derive(Default)]
pub(crate) struct Timers {
    items: Vec<Timer>,
    seq: u64,
    /// `requestAnimationFrame` was called and the round has not run yet.
    pub raf_pending: bool,
    /// The earliest time that round may run (one frame after the last).
    pub raf_due: f64,
    pub last_raf: f64,
    /// What `run_due` took out and has not finished: if the task is cut, the one-shots among them come back
    /// (an interval is already re-armed), so a cut loses no timer of the page.
    inflight: Vec<Timer>,
    raf_inflight: bool,
    /// Callbacks that ran to the end since the host last asked (`Bindings::take_ran`).
    pub ran: u32,
}

#[derive(Clone)]
struct Timer {
    id: i32,
    due: f64,
    repeat: Option<f64>,
    seq: u64,
}

impl Timers {
    pub fn add(&mut self, id: i32, now: f64, ms: f64, repeat: bool) {
        // Like a browser: no negative or NaN delay, and an interval is never faster than 1 ms.
        let ms = if ms.is_finite() && ms > 0.0 { ms } else { 0.0 };
        self.seq += 1;
        self.items.push(Timer { id, due: now + ms, repeat: repeat.then_some(ms.max(1.0)), seq: self.seq });
    }

    pub fn clear(&mut self, id: i32) {
        self.items.retain(|t| t.id != id);
    }

    pub fn request_raf(&mut self, now: f64, frame_ms: f64) {
        if !self.raf_pending {
            self.raf_pending = true;
            self.raf_due = (self.last_raf + frame_ms).max(now);
        }
    }

    pub fn next_wake(&self, _frame_ms: f64) -> Option<f64> {
        let t = self.items.iter().map(|t| t.due).fold(f64::INFINITY, f64::min);
        let r = if self.raf_pending { self.raf_due } else { f64::INFINITY };
        let m = t.min(r);
        m.is_finite().then_some(m)
    }

    /// The task was cut: what it had taken and not finished is due again at once (the view tries again soon, and
    /// stops after three cuts in a row). Intervals were re-armed before they ran and need nothing.
    pub fn requeue_cut(&mut self, now: f64) {
        for t in std::mem::take(&mut self.inflight) {
            if t.repeat.is_none() {
                self.items.push(t);
            }
        }
        if std::mem::take(&mut self.raf_inflight) {
            self.raf_pending = true;
            self.raf_due = now;
        }
    }
}

/// The sequence number the next timer will have: timers made after this are not part of the round that asked.
pub(crate) fn mark(sh: &Shared) -> u64 {
    sh.timers.borrow().seq
}

/// Run one callback due at `now` and no more: the earliest timer (those made after `mark` wait for the next round),
/// or the frame round if no timer is due. `Ok(true)` if one ran. The host gives each its own task, so a callback that
/// takes too long is cut alone (what the others did stays), and so is its undo.
pub(crate) fn run_one(ctx: &Ctx<'_>, sh: &Shared, now: f64, mark: u64) -> Result<bool, JsFault> {
    let id = {
        let mut t = sh.timers.borrow_mut();
        let next = t.items.iter().filter(|x| x.due <= now && x.seq <= mark).min_by(|a, b| a.due.partial_cmp(&b.due).unwrap().then(a.seq.cmp(&b.seq))).map(|x| x.id);
        if let Some(id) = next {
            // As in `run_due`: an interval is armed again before it runs, a one-shot is taken (and comes back if cut).
            let at = t.items.iter().position(|x| x.id == id).unwrap_or(0);
            let timer = t.items[at].clone();
            match timer.repeat {
                Some(r) => t.items[at].due = now + r,
                None => {
                    t.items.remove(at);
                }
            }
            t.inflight = vec![timer];
        }
        next
    };
    if let Some(id) = id {
        super::call_api(ctx, sh, "fireTimer", (id,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
        let mut t = sh.timers.borrow_mut();
        t.inflight.clear();
        t.ran += 1;
        drop(t);
        sh.flush_wake();
        return Ok(true);
    }
    let run_raf = {
        let mut t = sh.timers.borrow_mut();
        if t.raf_pending && now >= t.raf_due {
            t.raf_pending = false;
            t.last_raf = now;
            t.raf_inflight = true;
            true
        } else {
            false
        }
    };
    if run_raf {
        super::call_api(ctx, sh, "fireRaf", (now,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
        let mut t = sh.timers.borrow_mut();
        t.raf_inflight = false;
        t.ran += 1;
        drop(t);
        sh.flush_wake();
        return Ok(true);
    }
    sh.flush_wake();
    Ok(false)
}

/// Run what is due at `now`: every timer whose time came (the ones they create wait for the next call, so a
/// `setTimeout(f, 0)` chain cannot trap the thread here), then the frame round if its time came.
pub(crate) fn run_due(ctx: &Ctx<'_>, sh: &Shared, now: f64) -> Result<(), JsFault> {
    let due: Vec<i32> = {
        let mut t = sh.timers.borrow_mut();
        let mut ready: Vec<(f64, u64, i32)> = t.items.iter().filter(|x| x.due <= now).map(|x| (x.due, x.seq, x.id)).collect();
        ready.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
        // Re-arm the intervals now (the next shot counts from `now`, no catching up of missed ones); drop the one-shots.
        let ids: Vec<i32> = ready.iter().map(|r| r.2).collect();
        let mut keep = Vec::with_capacity(t.items.len());
        let mut taken: Vec<Timer> = Vec::new();
        for mut x in std::mem::take(&mut t.items) {
            if ids.contains(&x.id) {
                taken.push(x.clone());
                if let Some(r) = x.repeat {
                    x.due = now + r;
                    keep.push(x);
                }
            } else {
                keep.push(x);
            }
        }
        t.items = keep;
        // In the order they will run, so a cut puts back the one that was cut and the ones after it.
        taken.sort_by(|a, b| ids.iter().position(|i| *i == a.id).cmp(&ids.iter().position(|i| *i == b.id)));
        t.inflight = taken;
        ids
    };
    for id in due {
        super::call_api(ctx, sh, "fireTimer", (id,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
        let mut t = sh.timers.borrow_mut();
        t.inflight.retain(|t| t.id != id);
        t.ran += 1;
    }
    sh.timers.borrow_mut().inflight.clear();
    let run_raf = {
        let mut t = sh.timers.borrow_mut();
        if t.raf_pending && now >= t.raf_due {
            t.raf_pending = false;
            t.last_raf = now;
            t.raf_inflight = true;
            true
        } else {
            false
        }
    };
    if run_raf {
        super::call_api(ctx, sh, "fireRaf", (now,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
        let mut t = sh.timers.borrow_mut();
        t.raf_inflight = false;
        t.ran += 1;
    }
    sh.flush_wake();
    Ok(())
}
