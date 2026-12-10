//! What each part of a compiled scene holds in the heap: `scene-bytes SCENE`. Built with the
//! `alloc-report` feature (mimalloc, counted): the scene is read, then each of its lists is let
//! go one by one and the bytes that went with it are said. What is left is what reading it
//! keeps outside the scene (interned names, caches).
fn main() {
    let path = std::env::args().nth(1).expect("scene-bytes SCENE");
    let live = || pleamar::heap_live().expect("build with --features alloc-report") as f64 / (1024.0 * 1024.0);
    let before = live();
    pleamar::heap_peak_take();
    let t = std::time::Instant::now();
    let mut s = pleamar::read_scene(&path).unwrap_or_else(|e| panic!("{e}"));
    let read = t.elapsed();
    let after = live();
    let peak = pleamar::heap_peak_take().unwrap_or(0) as f64 / (1024.0 * 1024.0);
    let c = pleamar::scene_counts(&s);
    println!("{path}: {} props, {} instrs, {} rules, {} zones, {} facts, {} texts · read in {:.2}s", c.0, c.1, c.2, c.3, c.4, c.5, read.as_secs_f64());
    println!("live: {:.1} MB before, {:.1} MB after reading (+{:.1} MB), {:.1} MB at most while reading", before, after, after - before, peak);
    // What the process holds, by kind of mapping (Linux): the heap counted is not all of it.
    let rss = |when: &str| {
        let Ok(maps) = std::fs::read_to_string("/proc/self/smaps") else { return };
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        let mut name = String::new();
        for l in maps.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.first().is_some_and(|a| a.contains('-')) && f.len() >= 5 && f.get(3).is_some_and(|d| d.contains(':')) {
                name = f.get(5).map_or("[anon]".to_owned(), |n| if n.starts_with('/') { "files".to_owned() } else { n.to_string() });
            } else if f.first() == Some(&"Rss:") {
                *by.entry(name.clone()).or_default() += f[1].parse::<usize>().unwrap_or(0);
            }
        }
        println!("rss {when}: {}", by.iter().filter(|(_, v)| **v > 1024).map(|(k, v)| format!("{k} {} MB", v / 1024)).collect::<Vec<_>>().join(" · "));
    };
    println!("usable (size classes rounded up): {:.1} MB", pleamar::heap_usable().unwrap_or(0) as f64 / 1048576.0);
    let mut sizes = pleamar::heap_by_size();
    sizes.sort_by_key(|s| std::cmp::Reverse(s.1 * s.0));
    println!("most bytes by block size: {}", sizes.iter().take(14).map(|(n, c, w)| format!("{n} B ×{c} (+{:.1} MB)", *w as f64 / 1048576.0)).collect::<Vec<_>>().join(" · "));
    sizes.sort_by_key(|s| std::cmp::Reverse(s.2));
    println!("most rounding: {}", sizes.iter().take(10).map(|(n, c, w)| format!("{n} B ×{c} +{:.1} MB", *w as f64 / 1048576.0)).collect::<Vec<_>>().join(" · "));
    if let Some((a, g)) = pleamar::heap_big() {
        println!("blocks over 1 KB: {:.1} MB asked, {:.1} MB given", a as f64 / 1048576.0, g as f64 / 1048576.0);
    }
    rss("after reading");
    pleamar::heap_collect();
    rss("after collect");
    for (name, size) in pleamar::scene_type_sizes() {
        print!("{name} {size} · ");
    }
    println!();
    for (name, mb, buffer) in pleamar::scene_parts_bytes(&mut s) {
        println!("  {name:<16} {mb:8.2} MB  (its own buffer {buffer:7.2} MB)");
    }
    let (n, bytes, table) = pleamar::scene::interned_stats();
    println!("interned names: {n}, {:.1} MB of text, {:.1} MB of table", bytes as f64 / 1048576.0, table as f64 / 1048576.0);
    let rest = live();
    drop(s);
    println!("left after letting go of every part: {:.1} MB; after dropping the scene: {:.1} MB", rest - before, live() - before);
}
