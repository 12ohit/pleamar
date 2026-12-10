//! What each part of a compiled scene holds in the heap: `scene-bytes SCENE`. Built with the
//! `alloc-report` feature (mimalloc, counted): the scene is read, then each of its lists is let
//! go one by one and the bytes that went with it are said. What is left is what reading it
//! keeps outside the scene (interned names, caches).
fn main() {
    let path = std::env::args().nth(1).expect("scene-bytes SCENE");
    let live = || pleamar::heap_live().expect("build with --features alloc-report") as f64 / (1024.0 * 1024.0);
    let before = live();
    let t = std::time::Instant::now();
    let mut s = pleamar::read_scene(&path).unwrap_or_else(|e| panic!("{e}"));
    let read = t.elapsed();
    let after = live();
    let c = pleamar::scene_counts(&s);
    println!("{path}: {} props, {} instrs, {} rules, {} zones, {} facts, {} texts · read in {:.2}s", c.0, c.1, c.2, c.3, c.4, c.5, read.as_secs_f64());
    println!("live: {:.1} MB before, {:.1} MB after reading (+{:.1} MB)", before, after, after - before);
    for (name, size) in pleamar::scene_type_sizes() {
        print!("{name} {size} · ");
    }
    println!();
    for (name, mb, buffer) in pleamar::scene_parts_bytes(&mut s) {
        println!("  {name:<16} {mb:8.2} MB  (its own buffer {buffer:7.2} MB)");
    }
    let rest = live();
    drop(s);
    println!("left after letting go of every part: {:.1} MB; after dropping the scene: {:.1} MB", rest - before, live() - before);
}
