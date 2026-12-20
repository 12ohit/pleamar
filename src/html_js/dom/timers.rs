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
}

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

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && !self.raf_pending
    }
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
        for mut x in std::mem::take(&mut t.items) {
            if ids.contains(&x.id) {
                if let Some(r) = x.repeat {
                    x.due = now + r;
                    keep.push(x);
                }
            } else {
                keep.push(x);
            }
        }
        t.items = keep;
        ids
    };
    for id in due {
        super::call_api(ctx, sh, "fireTimer", (id,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
    }
    let run_raf = {
        let mut t = sh.timers.borrow_mut();
        if t.raf_pending && now >= t.raf_due {
            t.raf_pending = false;
            t.last_raf = now;
            true
        } else {
            false
        }
    };
    if run_raf {
        super::call_api(ctx, sh, "fireRaf", (now,)).map(|_| ())?;
        super::natives::finish_task(ctx, sh)?;
    }
    sh.flush_wake();
    Ok(())
}
