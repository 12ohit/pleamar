//! Canvas 2D, ResizeObserver, the libraries pleamar brings (Chart.js at its CDN addresses) and the bytecode cache of
//! scripts, through the DOM layer on its own (no view around it).

#[path = "html-js/harness.rs"]
#[allow(dead_code)]
mod harness;

use harness::Page;
use pleamar::html_js_testing::dom;
use std::path::Path;
use std::sync::Once;

/// The cache of bytecode of every test here lives in one folder of ours, never the person's.
fn cache_home() -> std::path::PathBuf {
    static ONCE: Once = Once::new();
    let d = std::env::temp_dir().join(format!("pleamar-canvas-tests-{}", std::process::id()));
    ONCE.call_once(|| {
        let _ = std::fs::remove_dir_all(&d);
        // SAFETY: set once before any test reads it (all of them call `page`, which goes through here first).
        unsafe { std::env::set_var("XDG_CACHE_HOME", &d) };
    });
    d
}

fn page(html: &str) -> Page {
    cache_home();
    let mut p = Page::new(html, Path::new("/tmp"), 200, 120, 1.0);
    let _ = p.run_scripts();
    p
}

fn px(p: &mut Page, x: u32, y: u32) -> [u8; 4] {
    let rgba = p.paint();
    let i = ((y * p.w * p.scale as u32 + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

const CANVAS: &str = "<html><body style='margin:0;background:#fff'><canvas id=c width=100 height=50 style='display:block'></canvas><script>var c=document.getElementById('c'),x=c.getContext('2d');</script></body></html>";

#[test]
fn a_context_draws_and_reads_back() {
    let mut p = page(CANVAS);
    assert_eq!(p.eval("x.fillStyle='#ff0000';x.fillRect(10,10,20,20);Array.from(x.getImageData(15,15,1,1).data).join()"), "255,0,0,255");
    assert_eq!(p.eval("Array.from(x.getImageData(0,0,1,1).data).join()"), "0,0,0,0", "untouched pixels are transparent");
    assert_eq!(p.eval("x.canvas === c && c.getContext('2d') === x"), "true");
    assert_eq!(p.eval("c.getContext('webgl')"), "null");
    assert!(p.errors().is_empty() || p.errors().iter().all(|e| e.contains("webgl")), "{:?}", p.errors());
}

#[test]
fn the_pixels_show_in_the_document_where_the_canvas_is() {
    let mut p = page(CANVAS);
    assert_eq!(px(&mut p, 15, 15), [255, 255, 255, 255], "nothing yet: the page's white");
    p.eval("x.fillStyle='#00ff00';x.fillRect(10,10,20,20)");
    assert_eq!(px(&mut p, 15, 15), [0, 255, 0, 255]);
    assert_eq!(px(&mut p, 40, 15), [255, 255, 255, 255], "beside the rect");
    assert_eq!(px(&mut p, 150, 15), [255, 255, 255, 255], "beside the canvas");
    p.eval("x.fillStyle='#0000ff';x.fillRect(10,10,20,20)");
    assert_eq!(px(&mut p, 15, 15), [0, 0, 255, 255], "drawn again: what is there changes");
    assert!(p.b.take_dirty(), "drawing marks the document changed, for the view to paint");
}

#[test]
fn a_canvas_is_cleared_when_it_is_resized() {
    let mut p = page(CANVAS);
    p.eval("x.fillStyle='#ff0000';x.fillRect(0,0,100,50);x.lineWidth=7");
    assert_eq!(p.eval("c.width=80;c.width+','+c.height+','+x.lineWidth"), "80,50,1");
    assert_eq!(p.eval("Array.from(x.getImageData(5,5,1,1).data).join()"), "0,0,0,0");
    let r = p.eval("var r=c.getBoundingClientRect();r.width+','+r.height");
    assert_eq!(r, "80,50", "and the layout follows");
    assert_eq!(p.eval("c.setAttribute('height','30');c.getBoundingClientRect().height"), "30");
}

#[test]
fn gradients_patterns_clips_transforms() {
    let mut p = page(CANVAS);
    // A horizontal gradient from black to white: the middle is grey.
    let r = p.eval("var g=x.createLinearGradient(0,0,100,0);g.addColorStop(0,'#000');g.addColorStop(1,'#fff');x.fillStyle=g;x.fillRect(0,0,100,50);Array.from(x.getImageData(50,10,1,1).data).join()");
    let v: Vec<i32> = r.split(',').map(|s| s.parse().unwrap()).collect();
    assert!((v[0] - 127).abs() <= 6 && v[0] == v[1] && v[1] == v[2] && v[3] == 255, "{r}");
    // Transform + clip + restore.
    p.eval("x.clearRect(0,0,100,50);x.save();x.translate(50,0);x.beginPath();x.rect(0,0,10,50);x.clip();x.fillStyle='#f00';x.fillRect(-50,0,200,50);x.restore();x.fillStyle='#00f';x.fillRect(0,0,5,5)");
    assert_eq!(p.eval("Array.from(x.getImageData(55,10,1,1).data).join()"), "255,0,0,255");
    assert_eq!(p.eval("Array.from(x.getImageData(70,10,1,1).data).join()"), "0,0,0,0", "outside the clip");
    assert_eq!(p.eval("Array.from(x.getImageData(2,2,1,1).data).join()"), "0,0,255,255", "after restore, no clip, no translate");
    // A pattern from another canvas.
    let r = p.eval("var t=document.createElement('canvas');t.width=2;t.height=2;var tx=t.getContext('2d');tx.fillStyle='#0f0';tx.fillRect(0,0,1,1);x.clearRect(0,0,100,50);x.fillStyle=x.createPattern(t,'repeat');x.fillRect(0,0,100,50);Array.from(x.getImageData(4,4,1,1).data).join()+'|'+Array.from(x.getImageData(5,4,1,1).data).join()");
    assert_eq!(r, "0,255,0,255|0,0,0,0");
}

#[test]
fn images_data_and_other_canvases_are_drawn() {
    let mut p = page(CANVAS);
    let r = p.eval("var d=x.createImageData(2,1);d.data.set([255,0,0,255, 0,0,255,128]);x.putImageData(d,10,10);Array.from(x.getImageData(10,10,2,1).data).join()");
    assert_eq!(r, "255,0,0,255,0,0,255,128");
    p.eval("var t=document.createElement('canvas');t.width=10;t.height=10;var tx=t.getContext('2d');tx.fillStyle='#ff00ff';tx.fillRect(0,0,10,10);x.clearRect(0,0,100,50);x.drawImage(t,20,20);x.drawImage(t,0,0,10,10,50,0,20,20);");
    assert_eq!(p.eval("Array.from(x.getImageData(25,25,1,1).data).join()"), "255,0,255,255");
    assert_eq!(p.eval("Array.from(x.getImageData(65,15,1,1).data).join()"), "255,0,255,255", "scaled up");
    assert_eq!(p.eval("Array.from(x.getImageData(45,15,1,1).data).join()"), "0,0,0,0");
    // The data URL of a canvas is a PNG of its pixels.
    let u = p.eval("c.toDataURL()");
    assert!(u.starts_with("data:image/png;base64,iVBOR"), "{u}");
    // Alpha: a half-transparent fill over a fill.
    p.eval("x.clearRect(0,0,100,50);x.fillStyle='#fff';x.fillRect(0,0,10,10);x.globalAlpha=0.5;x.fillStyle='#000';x.fillRect(0,0,10,10);");
    let v: Vec<i32> = p.eval("Array.from(x.getImageData(5,5,1,1).data).join()").split(',').map(|s| s.parse().unwrap()).collect();
    assert!((v[0] - 127).abs() <= 2 && v[3] == 255, "{v:?}");
    // The eraser: destination-out.
    p.eval("x.globalAlpha=1;x.globalCompositeOperation='destination-out';x.fillRect(0,0,5,10);x.globalCompositeOperation='source-over'");
    assert_eq!(p.eval("Array.from(x.getImageData(2,5,1,1).data).join()"), "0,0,0,0");
    assert_eq!(p.eval("Array.from(x.getImageData(7,5,1,1).data).join()").split(',').last(), Some("255"));
}

#[test]
fn text_is_measured_and_drawn_with_the_document_fonts() {
    let mut p = page(CANVAS);
    let w: f64 = p.eval("x.font='20px sans-serif';x.measureText('Hello').width").parse().unwrap();
    assert!(w > 30.0 && w < 80.0, "width {w}");
    let w2: f64 = p.eval("x.font='bold 40px sans-serif';x.measureText('Hello').width").parse().unwrap();
    assert!(w2 > w * 1.8, "{w2} vs {w}");
    p.eval("x.font='20px sans-serif';x.fillStyle='#000';x.textBaseline='top';x.fillText('Hello',2,2)");
    let ink = p.eval("var d=x.getImageData(0,0,100,30).data,n=0;for(var i=3;i<d.length;i+=4)if(d[i]>0)n++;n");
    assert!(ink.parse::<u32>().unwrap() > 100, "text left {ink} pixels");
    // Right aligned text ends at x.
    p.eval("x.clearRect(0,0,100,50);x.textAlign='right';x.fillText('Hello',90,2)");
    let last = p.eval("var d=x.getImageData(0,0,100,30).data,m=0;for(var i=0;i<d.length;i+=4)if(d[i+3]>0){var px=(i/4)%100;if(px>m)m=px}m");
    assert!(last.parse::<u32>().unwrap() <= 91, "right edge at {last}");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
}

#[test]
fn path2d_and_points_in_paths() {
    let mut p = page(CANVAS);
    let r = p.eval("var q=new Path2D('M10 10 L40 10 L40 40 L10 40 Z');x.fillStyle='#f00';x.fill(q);x.isPointInPath(q,20,20)+','+x.isPointInPath(q,60,20)+','+Array.from(x.getImageData(20,20,1,1).data).join()");
    assert_eq!(r, "true,false,255,0,0,255");
    let r = p.eval("x.beginPath();x.arc(70,25,10,0,Math.PI*2);x.isPointInPath(70,25)+','+x.isPointInPath(90,25)");
    assert_eq!(r, "true,false");
}

#[test]
fn a_resize_observer_hears_the_size_change() {
    let mut p = page("<html><body style='margin:0'><div id=w style='width:100px;height:40px'></div><script>var seen=[];new ResizeObserver(function(e){seen.push(Math.round(e[0].contentRect.width))}).observe(document.getElementById('w'))</script></body></html>");
    p.advance(50.0);
    assert_eq!(p.eval("seen.join()"), "100", "the first look");
    p.eval("document.getElementById('w').style.width='160px'");
    p.advance(50.0);
    assert_eq!(p.eval("seen.join()"), "100,160");
    p.advance(100.0);
    assert_eq!(p.eval("seen.join()"), "100,160", "and nothing again while it does not change");
}

const CHART_PAGE: &str = "<html><body style='margin:0;background:#fff'><div id=wrap style='width:180px;height:110px;position:relative'><canvas id=c></canvas></div><script src='https://cdn.jsdelivr.net/npm/chart.js@4.4.0/dist/chart.umd.js'></script><script>\
window.chart = new Chart(document.getElementById('c'), {type:'bar', data:{labels:['a','b','c'], datasets:[{label:'v', data:[3,7,5], backgroundColor:'#ef4444'}]}, options:{animation:false, maintainAspectRatio:false, plugins:{legend:{display:false}}, scales:{y:{beginAtZero:true}}}});</script></body></html>";

#[test]
fn chart_js_loads_from_its_cdn_address_with_no_network_and_draws() {
    let mut p = page(CHART_PAGE);
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert_eq!(p.eval("typeof Chart + ',' + Chart.version"), format!("function,{}", dom::CHART_VERSION));
    // The bars are red somewhere in the middle of the canvas, and the page around is white.
    let rgba = p.paint();
    let reds = rgba.chunks(4).filter(|c| c[0] > 200 && c[1] < 120 && c[2] < 120).count();
    assert!(reds > 500, "{reds} red pixels");
    // The canvas has the size of its container (responsive, through ResizeObserver).
    assert_eq!(p.eval("var r=document.getElementById('c').getBoundingClientRect();Math.round(r.width)+','+Math.round(r.height)"), "180,110");
}

#[test]
fn chart_js_follows_its_container_when_it_is_resized() {
    let mut p = page(CHART_PAGE);
    p.advance(100.0);
    assert_eq!(p.eval("Math.round(chart.width)"), "180");
    p.eval("document.getElementById('wrap').style.width='120px'");
    p.advance(300.0);
    assert_eq!(p.eval("Math.round(chart.width)"), "120", "{:?}", p.errors());
    assert_eq!(p.eval("document.getElementById('c').width"), "120");
}

#[test]
fn chart_js_hover_shows_its_tooltip() {
    let mut p = page(&CHART_PAGE.replace("legend:{display:false}", "legend:{display:false},tooltip:{enabled:true}"));
    let before = p.paint();
    // The middle bar: its centre as the chart knows it.
    let pt = p.eval("var m=chart.getDatasetMeta(0).data[1];var r=document.getElementById('c').getBoundingClientRect();(r.left+m.x)+','+(r.top+m.y+5)");
    let (x, y) = pt.split_once(',').unwrap();
    p.move_to(x.parse().unwrap(), y.parse().unwrap());
    p.advance(300.0);
    assert_eq!(p.eval("chart.tooltip.opacity > 0 ? 'shown' : 'hidden'"), "shown", "{:?}", p.errors());
    let after = p.paint();
    assert_ne!(before, after, "the tooltip is on the canvas");
}

#[test]
fn a_big_script_is_parsed_once_and_read_back_from_its_bytecode() {
    cache_home();
    // A script of the size of a library, different every run so the cache starts empty for it.
    let salt = std::process::id();
    let mut code = format!("var salt = {salt};\n");
    for i in 0..1500 {
        code.push_str(&format!("function f{i}(a, b) {{ var r = a * {i} + b; if (r > salt) {{ r = r - salt; }} return r; }}\n"));
    }
    code.push_str("window.total = f1(2, 3) + f1499(1, 1);\n");
    assert!(code.len() > 64 << 10);
    let dir = std::env::temp_dir().join(format!("pleamar-canvas-script-{salt}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("big.js"), &code).unwrap();
    let html = "<html><body><script src='big.js'></script></body></html>";
    let want = (2 * 1 + 3 + 1 * 1499 + 1).to_string();

    let mut first = Page::new(html, &dir, 100, 100, 1.0);
    first.run_scripts().unwrap();
    assert_eq!(first.eval("window.total"), want);
    assert_eq!(dom::last_cache_use(), dom::Cached::Made, "the first time it is parsed and kept");
    drop(first);

    let mut second = Page::new(html, &dir, 100, 100, 1.0);
    second.run_scripts().unwrap();
    assert_eq!(second.eval("window.total"), want);
    assert_eq!(dom::last_cache_use(), dom::Cached::Hit, "the second time nothing is parsed");

    // A damaged file is not used: the script is made again.
    let kept: Vec<_> = std::fs::read_dir(cache_home().join("pleamar").join("html-bytecode")).unwrap().flatten().collect();
    assert!(!kept.is_empty());
    for f in &kept {
        let mut b = std::fs::read(f.path()).unwrap();
        let n = b.len();
        b.truncate(n / 2);
        std::fs::write(f.path(), b).unwrap();
    }
    drop(second);
    let mut third = Page::new(html, &dir, 100, 100, 1.0);
    third.run_scripts().unwrap();
    assert_eq!(third.eval("window.total"), want);
    assert_eq!(dom::last_cache_use(), dom::Cached::Made);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mistake_in_a_cached_size_script_is_told_with_its_line() {
    cache_home();
    let mut code = String::new();
    for i in 0..1500 {
        code.push_str(&format!("function g{i}(a) {{ return a + {i}; }}\n"));
    }
    code.push_str("throw new Error('boom at the end');\n");
    let dir = std::env::temp_dir().join(format!("pleamar-canvas-throw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bad.js"), &code).unwrap();
    let mut p = Page::new("<html><body><script src='bad.js'></script></body></html>", &dir, 100, 100, 1.0);
    let r = p.run_scripts();
    assert!(p.errors().iter().any(|e| e.contains("boom at the end") && e.contains("bad.js")), "{:?} {:?} {:?}", p.errors(), r, p.log_lines());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_canvas_hears_the_pointer_like_any_element() {
    let mut p = page("<html><body style='margin:0'><canvas id=c width=100 height=50 style='display:block'></canvas><script>var c=document.getElementById('c'),x=c.getContext('2d'),ev=[];['mousemove','mousedown','mouseup','click','pointermove','pointerdown','pointerup'].forEach(function(t){c.addEventListener(t,function(e){ev.push(t+':'+e.clientX+','+e.clientY)})});</script></body></html>");
    p.click(30.0, 20.0);
    let seen = p.eval("ev.join(' ')");
    assert!(seen.contains("click:30,20"), "{seen}");
    assert!(seen.contains("mousedown:30,20") && seen.contains("pointermove:30,20"), "{seen}");
}
