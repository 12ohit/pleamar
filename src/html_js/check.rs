//! `pleamar --check-html FILE.html [--width N] [--seconds S] [--still OUT.png]`: a live document made and let run, with
//! no window and no scene, and what it did said: the mistakes of its scripts with their line, what it asked for and was
//! refused (the network, a file outside its folder), the cuts, the memory its engine holds, the size it came out and,
//! if asked, its picture. For whoever writes a document (an agent included) to know it works before showing it.

use super::LogLevel;
use super::live::{Awake, Cfg, Clock, EventKind, Geometry, Shared};
use super::Limits;
use blitz_dom::FontContext;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// `--check-html FILE` and what follows it: `--width N` (420), `--seconds S` (2), `--still OUT.png`.
pub fn check_cli(file: &str, rest: &[String]) -> i32 {
    let (mut width, mut seconds, mut still) = (420u32, 2.0f64, None);
    let mut it = rest.iter();
    while let Some(o) = it.next() {
        let mut v = || it.next().cloned().unwrap_or_default();
        match o.as_str() {
            "--width" => match v().parse::<u32>() {
                Ok(w) if (1..=8192).contains(&w) => width = w,
                _ => {
                    eprintln!("--width wants a number of pixels, from 1 to 8192");
                    return 2;
                }
            },
            "--seconds" => match v().parse::<f64>() {
                Ok(s) if s.is_finite() && (0.0..=600.0).contains(&s) => seconds = s,
                _ => {
                    eprintln!("--seconds wants a number of seconds, up to 600");
                    return 2;
                }
            },
            "--still" => still = Some(v()),
            other => {
                eprintln!("--check-html: I don't know «{other}» (--width N, --seconds S, --still OUT.png)");
                return 2;
            }
        }
    }
    check_file(file, width, seconds, still.as_deref())
}

/// Runs the check; returns the exit code (0 if the document is clean).
pub fn check_file(file: &str, width: u32, seconds: f64, still: Option<&str>) -> i32 {
    let path = std::path::absolute(file).unwrap_or_else(|_| file.into());
    if !path.is_file() {
        eprintln!("check-html · {file}: no such file");
        return 2;
    }
    let dir = path.parent().map(std::path::Path::to_owned).unwrap_or_default();
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    // A page with pleamar's <meta> tags is a shell (`pleamar --html`): it is checked as it would run, a `system` view
    // with the permissions its tags ask for. What it asks of the system is listed, and none of it is done.
    let shell = super::shell::manifest::read(file).ok().filter(|m| m.declared);
    let grant = match &shell {
        Some(m) => super::shell::Grant { owner: m.name.clone(), permissions: m.permissions.clone(), system: true, view: "ui".into(), copy: 0, screen_name: String::new() },
        None => super::shell::Grant::default(),
    };
    let system = shell.is_some();
    super::dom::mem_mark("check start");
    let fonts = crate::html_fonts::shared();
    super::dom::mem_mark("FontContext::default");
    let cfg = Cfg { name: name.clone(), text: path.to_string_lossy().into_owned(), dir, clear: shell.as_ref().is_some_and(|m| m.transparent), system, fonts, limits: Limits::for_view(system), grant, dry: true };
    // The time of the check is its own: a second of the document's life is as many steps as a second has frames.
    let now = Rc::new(Cell::new(0.0f64));
    let clock: Clock = {
        let n = now.clone();
        Rc::new(move || n.get())
    };
    let sh: Arc<Shared> = Shared::new(&name, Box::new(|| {}));
    let geom = Geometry { width: width.max(1), height: 0, scale: 1.0 };
    println!("check-html · {}", path.display());
    let mut a = match Awake::boot(&cfg, &sh, geom, clock, false) {
        Ok(a) => a,
        Err(why) => {
            eprintln!("check-html · the document could not be made: {why}");
            return 1;
        }
    };
    // `PLEAMAR_HTML_MEM_VIEWS=N`: N more views of the same document, made and kept (to measure what one more costs).
    let mut more = Vec::new();
    for i in 0..std::env::var("PLEAMAR_HTML_MEM_VIEWS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0) {
        let sh2: Arc<Shared> = Shared::new(&format!("{name}{i}"), Box::new(|| {}));
        let c2 = { let n = now.clone(); Rc::new(move || n.get()) as Clock };
        if let Ok(b) = Awake::boot(&cfg, &sh2, geom, c2, false) {
            more.push((b, sh2));
        }
    }
    // What comes back from the system and the network (off this thread, in real time) is delivered between steps; a
    // step waits its own length for it, so a page that fetches has the second it was given to get its answer.
    let (tx, rx) = std::sync::mpsc::channel::<super::live::Msg>();
    *sh.inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    let step = 1000.0 / 60.0;
    let mut t = 0.0;
    while t < seconds.max(0.0) * 1000.0 && !a.is_stopped() {
        t += step;
        now.set(t);
        a.settle();
        while let Ok(m) = rx.recv_timeout(std::time::Duration::from_micros((step * 1000.0) as u64)) {
            if let super::live::Msg::Deliver(name, v) = m {
                a.deliver(&name, v);
                a.settle();
            }
        }
    }
    let (stats, logs, events, stopped, refused) = {
        let o = sh.out.lock().unwrap_or_else(|e| e.into_inner());
        (o.stats.clone(), o.logs.clone(), o.events.clone(), o.stopped.clone(), a.sandbox.refused())
    };
    // The same fault is told by the machinery and by the page's own handler: once.
    let mut errors: Vec<&String> = logs.iter().filter(|l| l.0 == LogLevel::Error).map(|l| &l.1).collect();
    errors.dedup();
    let warnings: Vec<&String> = logs.iter().filter(|l| l.0 == LogLevel::Warn).map(|l| &l.1).collect();
    println!("  size       {} × {} px at {} wide ({} paints, the last in {:.1} ms)", stats.width, stats.height, width, stats.paints, stats.last_paint_ms);
    println!("  engine     {:.2} MB held of {} MB it may use; {} cuts; first picture in {:.0} ms", a.memory() as f64 / 1048576.0, cfg.limits.memory >> 20, stats.cuts, stats.boot_ms);
    for e in events.iter().filter(|e| e.kind == EventKind::Script) {
        println!("  emitted    {} {}", e.name, e.data);
    }
    for w in &warnings {
        println!("  warning    {w}");
    }
    for e in &errors {
        println!("  error      {e}");
    }
    if let Some(m) = &shell {
        for n in &m.notes {
            println!("  warning    {n}");
        }
        println!("  asks       {}", crate::permissions::describe(&m.permissions));
        for w in sh.wanted.list.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            println!("  system     {w}");
        }
    }
    for r in &refused {
        println!("  refused    {r}");
    }
    if let Some(why) = &stopped {
        println!("  stopped    {why}");
    }
    if let Some(out) = still {
        match write_still(&sh, out) {
            Ok(()) => println!("  picture    {out}"),
            Err(e) => eprintln!("check-html · the picture could not be written: {e}"),
        }
    }
    let problems = errors.len() + refused.len() + stopped.is_some() as usize + (stats.cuts > 0) as usize;
    if problems == 0 {
        println!("{}: ok", path.display());
        0
    } else {
        eprintln!("{} problem{}", problems, if problems == 1 { "" } else { "s" });
        1
    }
}

/// The last picture the view painted, as a PNG (straight colours: what is painted is premultiplied).
fn write_still(sh: &Arc<Shared>, out: &str) -> Result<(), String> {
    let o = sh.out.lock().unwrap_or_else(|e| e.into_inner());
    let p = o.painted.as_ref().ok_or("it painted nothing")?;
    let (w, h) = (p.view.width, p.view.height);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for (_, _, px) in &p.pixels {
        rgba.extend_from_slice(px);
    }
    for c in rgba.chunks_exact_mut(4) {
        let a = c[3] as u32;
        if a > 0 && a < 255 {
            for v in &mut c[..3] {
                *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    image::save_buffer(out, &rgba, w, h, image::ColorType::Rgba8).map_err(|e| e.to_string())
}
