//! Run one corpus case through the DOM layer: `html-js-dom <case-dir> <out-dir> [w h]`.
//! Reads `index.html` and `steps.json` of the case, runs the scripts and the steps, and writes
//! `shot.png`, `probe.txt` and `logs.txt` into the out folder.

#[path = "../src/html_js/dom/mod.rs"]
#[allow(dead_code)]
mod dom;
#[path = "../tests/html-js/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: html-js-dom <case-dir> <out-dir> [width height]");
        std::process::exit(2);
    }
    let dir = PathBuf::from(&a[1]).canonicalize().expect("case dir");
    let out = PathBuf::from(&a[2]);
    std::fs::create_dir_all(&out).unwrap();
    let w: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(480);
    let h: u32 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(360);
    let (html, base) = harness::load(&dir, "index.html");
    let steps: Vec<serde_json::Value> = std::fs::read_to_string(dir.join("steps.json"))
        .map(|s| serde_json::from_str(&s).expect("steps.json"))
        .unwrap_or_default();
    let mut page = harness::Page::new(&html, &base, w, h, 1.0);
    let mut notes = Vec::new();
    if let Err(e) = page.run_scripts() {
        notes.push(format!("scripts: {e}"));
    }
    page.advance(50.0);
    notes.extend(page.run_steps(&steps));
    page.advance(100.0);
    let probe = page.probe();
    std::fs::write(out.join("probe.txt"), &probe).unwrap();
    page.save_png(&out.join("shot.png"));
    let mut logs = page.log_lines();
    logs.extend(notes);
    std::fs::write(out.join("logs.txt"), logs.join("\n")).unwrap();
}
