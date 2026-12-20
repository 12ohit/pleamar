//! The DOM layer of `html_js/dom`, on its own: a Blitz document + QuickJS, no view around it.

#[path = "../src/html_js/dom/mod.rs"]
#[allow(dead_code)]
mod dom;
#[path = "html-js/harness.rs"]
#[allow(dead_code)]
mod harness;

use harness::Page;
use std::path::Path;

fn page(html: &str) -> Page {
    let mut p = Page::new(html, Path::new("/tmp"), 400, 300, 1.0);
    let _ = p.run_scripts();
    p
}

#[test]
fn boots_and_reads_the_document() {
    let mut p = page("<html><body><p id=a class='x y'>hi <b>there</b></p><script>window.r = document.getElementById('a').textContent;</script></body></html>");
    assert_eq!(p.eval("r"), "hi there");
    assert_eq!(p.eval("document.getElementById('a').className"), "x y");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
}

#[test]
fn tree_building_and_queries() {
    let mut p = page("<html><body><ul id=l><li class=a>1</li><li class=b>2</li></ul></body></html>");
    assert_eq!(p.eval("var l=document.getElementById('l');var li=document.createElement('li');li.textContent='3';l.appendChild(li);l.children.length"), "3");
    assert_eq!(p.eval("document.querySelectorAll('li').length"), "3");
    assert_eq!(p.eval("l.querySelector('.b').previousElementSibling.textContent"), "1");
    assert_eq!(p.eval("l.insertBefore(li, l.firstChild); l.firstElementChild.textContent"), "3");
    assert_eq!(p.eval("li.remove(); l.children.length"), "2");
    assert_eq!(p.eval("l.innerHTML = '<li>x</li><li>y</li>'; l.children.length + l.lastChild.textContent"), "2y");
    assert_eq!(p.eval("l.outerHTML"), "<ul id=\"l\"><li>x</li><li>y</li></ul>");
    assert_eq!(p.eval("var c=l.cloneNode(true); c.children.length + ':' + (c.parentNode===null)"), "2:true");
    assert_eq!(p.eval("l.firstChild.matches('ul > li') + ',' + l.firstChild.closest('ul').id"), "true,l");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
}

#[test]
fn attributes_classes_dataset_style() {
    let mut p = page("<html><body><div id=a data-foo-bar=1 style='color:red'></div></body></html>");
    assert_eq!(p.eval("var a=document.getElementById('a');a.dataset.fooBar"), "1");
    assert_eq!(p.eval("a.dataset.newKey='z';a.getAttribute('data-new-key')"), "z");
    assert_eq!(p.eval("a.classList.add('x','y');a.classList.toggle('x');a.className"), "y");
    assert_eq!(p.eval("a.style.width='10px';a.style.backgroundColor='blue';a.getAttribute('style')"), "color: red; width: 10px; background-color: blue;");
    assert_eq!(p.eval("getComputedStyle(a).color"), "rgb(255, 0, 0)");
    assert_eq!(p.eval("a.setAttribute('title','t');a.hasAttribute('title') + a.title"), "truet");
    assert_eq!(p.eval("a.removeAttribute('title');a.hasAttribute('title')"), "false");
}

#[test]
fn layout_reads() {
    let mut p = page("<html><body style='margin:0'><div id=a style='width:120px;height:40px;margin-left:10px'></div></body></html>");
    assert_eq!(p.eval("var r=document.getElementById('a').getBoundingClientRect();[r.left,r.top,r.width,r.height].join()"), "10,0,120,40");
    assert_eq!(p.eval("var a=document.getElementById('a');a.offsetWidth+','+a.offsetHeight"), "120,40");
    assert_eq!(p.eval("a.style.height='80px';a.offsetHeight"), "80");
}

#[test]
fn events_capture_bubble_stop_prevent() {
    let mut p = page("<html><body style='margin:0'><div id=o style='width:200px;height:100px'><button id=i style='width:100px;height:40px'>b</button></div><a id=lnk href='#x'>l</a></body></html>");
    p.eval("var log=[];var o=document.getElementById('o'),i=document.getElementById('i');o.addEventListener('click',function(){log.push('o-cap')},true);o.addEventListener('click',function(){log.push('o-bub')});i.addEventListener('click',function(e){log.push('i:'+e.target.id+':'+e.currentTarget.id)});document.addEventListener('click',function(){log.push('doc')})");
    p.click_sel("#i");
    assert_eq!(p.eval("log.join()"), "o-cap,i:i:i,o-bub,doc");
    p.eval("log.length=0;i.addEventListener('click',function(e){e.stopPropagation()})");
    p.click_sel("#i");
    assert_eq!(p.eval("log.join()"), "o-cap,i:i:i");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
}

#[test]
fn timers_order_and_clear() {
    let mut p = page("<html><body></body></html>");
    p.eval("var log=[];setTimeout(function(){log.push('b')},20);setTimeout(function(){log.push('a')},10);var h=setTimeout(function(){log.push('x')},15);clearTimeout(h);var n=0;var iv=setInterval(function(){n++;if(n==3)clearInterval(iv)},10);Promise.resolve().then(function(){log.push('p')});queueMicrotask(function(){log.push('q')});requestAnimationFrame(function(t){log.push('raf')})");
    assert_eq!(p.eval("log.join()"), "p,q");
    p.advance(100.0);
    assert_eq!(p.eval("log.join()+'|'+n"), "p,q,a,raf,b|3");
    assert_eq!(p.b.next_wake(), None);
}

#[test]
fn abort_task_undoes_the_dom_and_commit_keeps_it() {
    let mut p = page("<html><body><div id=a class=k>t</div></body></html>");
    // committed
    p.eval("var a=document.getElementById('a');a.className='m';a.textContent='u';var n=document.createElement('p');a.appendChild(n);");
    assert_eq!(p.eval("a.className+a.textContent+a.children.length"), "mu1");
    // a task that is cut half way
    p.budget = std::time::Duration::from_millis(60);
    let r = p.task(|c, b| {
        let _ = (c, b);
        dom::eval(c, b, "a.className='boom';a.appendChild(document.createElement('i'));a.firstChild.nodeValue='zz';while(true){}")
    });
    assert!(matches!(r, Err(ref e) if e.kind == dom::FaultKind::Interrupted), "{r:?}");
    p.budget = std::time::Duration::from_millis(250);
    assert_eq!(p.eval("a.className+'|'+a.textContent+'|'+a.children.length"), "m|u|1");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
}

#[test]
fn forms_checkbox_and_submit() {
    let mut p = page("<html><body style='margin:0'><form id=f><input id=t name=t value=a><input id=c type=checkbox name=c><button id=s type=submit>go</button></form></body></html>");
    p.eval("var log=[];f.addEventListener('submit',function(e){e.preventDefault();log.push('submit:'+new FormData(f).get('t'))});c.addEventListener('change',function(){log.push('change:'+c.checked)})");
    p.click_sel("#c");
    assert_eq!(p.eval("c.checked"), "true");
    assert_eq!(p.eval("log.join()"), "change:true");
    p.click_sel("#s");
    assert_eq!(p.eval("log.join()"), "change:true,submit:a");
    p.click_sel("#t");
    p.type_text("bc");
    assert_eq!(p.eval("t.value"), "abc");
}

#[test]
fn pleamar_global_and_hooks() {
    let mut p = page("<html><body></body></html>");
    p.eval("pleamar.emit('hello',{n:1});pleamar.state.set({a:2})");
    assert_eq!(p.emitted.lock().unwrap().len(), 1);
    assert_eq!(p.emitted.lock().unwrap()[0].0, "hello");
    assert_eq!(p.eval("JSON.stringify(pleamar.state.get())"), "{\"a\":2}");
    p.eval("var got=[];pleamar.on('tick',function(m){got.push(m.v)})");
    p.task(|c, b| dom::deliver(c, b, "tick", serde_json::json!({"v": 7}))).unwrap();
    assert_eq!(p.eval("got.join()"), "7");
    assert_eq!(p.eval("pleamar.theme.scheme"), "light");
    p.eval("console.log('x', 1)");
    assert!(p.log_lines().iter().any(|l| l.contains("x 1")));
}

#[test]
fn polyfills_intl_url_text_clone() {
    let mut p = page("<html><body></body></html>");
    assert_eq!(p.eval("new Intl.NumberFormat('en-US').format(1234567.891)"), "1,234,567.891");
    assert_eq!(p.eval("new Intl.NumberFormat('de-DE').format(1234567.891)"), "1.234.567,891");
    assert_eq!(p.eval("new Intl.NumberFormat('en-US',{style:'currency',currency:'USD'}).format(1234.5)"), "$1,234.50");
    assert_eq!(p.eval("new Intl.PluralRules('en').select(1)+new Intl.PluralRules('en').select(3)"), "oneother");
    assert_eq!(p.eval("var u=new URL('/p?a=1&b=2#h','https://ex.com:8080/x');u.host+u.pathname+u.search+u.hash+u.searchParams.get('b')"), "ex.com:8080/p?a=1&b=2#h2");
    assert_eq!(p.eval("new TextDecoder().decode(new TextEncoder().encode('añb'))"), "añb");
    assert_eq!(p.eval("var o={a:[1,{b:2}],d:new Date(0)};var c=structuredClone(o);(c!==o)+','+(c.a[1].b)+','+(c.d instanceof Date)"), "true,2,true");
}

#[test]
fn removed_nodes_are_freed() {
    let mut p = page("<html><body><div id=a></div></body></html>");
    let before = p.doc.borrow().tree().len();
    p.eval("var a=document.getElementById('a');for(var i=0;i<300;i++){var d=document.createElement('div');d.appendChild(document.createElement('span'));a.appendChild(d);a.removeChild(d)}");
    p.eval("0");
    let _ = p.task(|c, b| dom::collect_garbage(c, b));
    let after = p.doc.borrow().tree().len();
    assert!(after <= before + 8, "{before} -> {after}: detached nodes should be dropped");
}

#[test]
fn date_follows_the_local_zone() {
    let mut p = page("<html><body></body></html>");
    // Local and UTC readings of one instant agree with getTimezoneOffset (whatever the zone is).
    assert_eq!(p.eval("var d=new Date(2024,6,1,12,30);(d.getTime()-Date.UTC(2024,6,1,12,30))/60000===d.getTimezoneOffset()"), "true");
    assert_eq!(p.eval("var d=new Date(2024,6,1,12,30);d.getHours()+':'+d.getMinutes()"), "12:30");
    // Run with TZ=Asia/Tokyo to check that the zone really is the machine's.
    if std::env::var("TZ").as_deref() == Ok("Asia/Tokyo") {
        assert_eq!(p.eval("new Date(2024,6,1).getTimezoneOffset()"), "-540");
    }
}

#[test]
fn named_access_to_ids_and_disabled_buttons() {
    let mut p = page("<html><body style='margin:0'><button id=b disabled style='width:80px;height:30px'>x</button><div id=out></div><script>var n=0;b.addEventListener('click',function(){n++});</script></body></html>");
    p.click_sel("#b");
    assert_eq!(p.eval("n"), "0");
    assert_eq!(p.eval("out.id"), "out");
    assert_eq!(p.eval("b.disabled=false;b.disabled"), "false");
    p.click_sel("#b");
    assert_eq!(p.eval("n"), "1");
}
