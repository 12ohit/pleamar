//! What a live document may do beyond its own page: the system (`pleamar.sys`, `pleamar.run`, `pleamar.spawn`: `sys.rs`),
//! the network it was granted (`fetch`, XHR, WebSocket, EventSource: `net.rs`) and, for a document that is a whole
//! shell, its manifest (`manifest.rs`: the `<meta>` tags that say where it goes and what it asks for).
//!
//! The page's side is `shell.js`, written over the natives installed here. Everything that waits goes on a thread and
//! comes back as a message for the view's thread (`Msg::Deliver("@sys", …)`), so the view never waits for the system.

pub mod manifest;
pub mod net;
pub mod sys;

use crate::html_js::sandbox::Sandbox;
use crate::scene::Permissions;
use rquickjs::{Ctx, Function, Object};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use sys::{How, Post, SysRt, Wanted};

/// What a view of a document is given of the scene: who it is, and what it may touch.
#[derive(Clone, Default, Debug)]
pub struct Grant {
    /// The scene's name, as the platform knows it (the owner of its files, the one `say` answers to).
    pub owner: String,
    /// What the scene's `permissions { }` said, after `--no-permissions` took them away if it was asked to.
    pub permissions: Permissions,
    /// Whether the image says `system`: only then does the page have the scene's services and programs.
    pub system: bool,
    /// The name of the image and, with `screens: each`, which monitor's copy this is.
    pub view: String,
    pub copy: u32,
    /// The monitor of this copy, if the scene said (`pleamar.screen.name`).
    pub screen_name: String,
}

static OWNER: Mutex<String> = Mutex::new(String::new());

/// The name the scene goes by (`--answer-as`, or its file's): what the platform's per-scene files and `say` are keyed by.
pub fn set_owner(name: &str) {
    *OWNER.lock().unwrap_or_else(|e| e.into_inner()) = name.to_owned();
}

impl Grant {
    /// What the scene gives the image `opts`: its permissions (all taken away by `--no-permissions`).
    pub fn of(opts: &crate::scene::HtmlOpts, copy: u32) -> Grant {
        Grant {
            owner: OWNER.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            permissions: crate::permissions::granted(opts.permissions.clone()),
            system: opts.system,
            view: opts.name.clone(),
            copy,
            screen_name: String::new(),
        }
    }
}

/// Kept as long as the page lives: what it started goes when it does.
pub struct Guard {
    sys: Rc<SysRt>,
    sockets: Rc<RefCell<HashMap<u32, Sender<net::WsOut>>>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.sys.end_all();
        self.sockets.borrow_mut().clear();
    }
}

impl Guard {
    /// What the page asked of the system (a check records it instead of doing it).
    pub fn wanted(&self) -> Vec<String> {
        self.sys.wanted.list.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

const SHELL_JS: &str = include_str!("shell.js");

/// Gives the page `pleamar.sys`, `pleamar.run`, `pleamar.spawn`, `fetch`, `XMLHttpRequest`, `WebSocket` and
/// `EventSource`, over the grant the scene gave it. Called once the DOM layer is in.
#[allow(clippy::too_many_arguments)]
pub fn install<'js>(ctx: &Ctx<'js>, grant: Grant, sandbox: &Arc<Sandbox>, folder: &Path, post: Post, dry: bool, wanted: Wanted) -> rquickjs::Result<Guard> {
    let rt = Rc::new(SysRt::new(grant.clone(), folder.to_owned(), post.clone(), dry, wanted));
    let sockets: Rc<RefCell<HashMap<u32, Sender<net::WsOut>>>> = Default::default();
    let hosts = sandbox.hosts();
    let aborts: Arc<Mutex<HashSet<u32>>> = Default::default();
    let s = Object::new(ctx.clone())?;
    macro_rules! f {
        ($name:expr, $func:expr) => {
            s.set($name, Function::new(ctx.clone(), $func)?.with_name($name)?)?;
        };
    }
    let list = |text: &str| -> Vec<serde_json::Value> { serde_json::from_str::<Vec<serde_json::Value>>(text).unwrap_or_default() };
    let words = |text: &str| -> Vec<String> { serde_json::from_str::<Vec<String>>(text).unwrap_or_default() };

    // ---- the system ----
    let r = rt.clone();
    f!("sysWatch", move |name: String| -> String {
        match r.watch(&name) {
            Ok(found) => serde_json::json!({ "ok": found }).to_string(),
            Err(e) => serde_json::json!({ "error": e }).to_string(),
        }
    });
    let r = rt.clone();
    f!("sysCall", move |name: String, args: String| -> Option<String> { r.call(&name, &list(&args)).err() });
    let r = rt.clone();
    f!("sysAsk", move |name: String, args: String, id: u32| -> Option<String> { r.ask(&name, &list(&args), id).err() });
    let r = rt.clone();
    f!("sysRun", move |command: String, args: String, how: String, id: u32| -> Option<String> {
        let how = How::from_json(&serde_json::from_str(&how).unwrap_or_default());
        r.run(&command, words(&args), how, id).err()
    });
    let r = rt.clone();
    f!("sysSpawn", move |command: String, args: String, how: String| -> String {
        let how = How::from_json(&serde_json::from_str(&how).unwrap_or_default());
        match r.spawn(&command, words(&args), how) {
            Ok(id) => serde_json::json!({ "id": id }).to_string(),
            Err(e) => serde_json::json!({ "error": e }).to_string(),
        }
    });
    let r = rt.clone();
    f!("sysKill", move |id: u32, how: Option<String>| -> Option<String> { r.kill(id, how.as_deref()).err() });
    let r = rt.clone();
    f!("sysWrite", move |id: u32, text: Option<String>| -> bool { r.write(id, text.as_deref()) });

    // ---- the network ----
    // `netFetch(request, id, stream)`: the head, the body in pieces and the end come back as `fh`, `fc`, `fe`.
    let (h, p, a, sb, fo) = (hosts.clone(), post.clone(), aborts.clone(), sandbox.clone(), folder.to_owned());
    f!("netFetch", move |request: String, id: u32| -> Option<String> {
        let v: serde_json::Value = serde_json::from_str(&request).ok()?;
        let url = v["url"].as_str().unwrap_or("").to_owned();
        let method = v["method"].as_str().unwrap_or("GET").to_owned();
        let headers: Vec<(String, String)> = v["headers"].as_array().map(|l| l.iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_owned(), p.get(1)?.as_str()?.to_owned()))).collect()).unwrap_or_default();
        let body = match (v["body"]["text"].as_str(), v["body"]["b64"].as_str()) {
            (Some(t), _) => t.as_bytes().to_vec(),
            (_, Some(b)) => net::b64_decode(b),
            _ => Vec::new(),
        };
        let (post, hosts, aborts, sandbox, folder) = (p.clone(), h.clone(), a.clone(), sb.clone(), fo.clone());
        // What is local (the document's folder, a `data:`) is read here, the rest by the network.
        let local = !(url.starts_with("http://") || url.starts_with("https://"));
        if !local {
            let parsed = match blitz_traits::net::Url::parse(&url) {
                Ok(u) => u,
                Err(e) => return Some(format!("{url}: {e}")),
            };
            if let Err(e) = hosts.check(&parsed) {
                return Some(e);
            }
        }
        std::thread::Builder::new()
            .name("pleamar-fetch".into())
            .spawn(move || {
                let say = |v: serde_json::Value| post(v);
                if local {
                    let result = if let Some(rest) = url.strip_prefix("data:") {
                        data_url::DataUrl::process(&format!("data:{rest}")).ok().and_then(|d| d.decode_to_vec().ok()).map(|(b, _)| b).ok_or_else(|| "a data: address that is not one".to_owned())
                    } else {
                        let rel = url.strip_prefix("file://").unwrap_or(&url).to_owned();
                        let _ = &folder;
                        sandbox.read_bytes(&rel)
                    };
                    match result {
                        Ok(bytes) => {
                            say(serde_json::json!({ "k": "fh", "id": id, "status": 200, "statusText": "OK", "url": url, "headers": [] }));
                            for c in bytes.chunks(sys::MOST_OUT / 4 * 3) {
                                say(serde_json::json!({ "k": "fc", "id": id, "b64": net::b64_encode(c) }));
                            }
                            say(serde_json::json!({ "k": "fe", "id": id }));
                        }
                        Err(e) => say(serde_json::json!({ "k": "fe", "id": id, "e": e })),
                    }
                    return;
                }
                let req = net::Req { method, url, headers, body };
                let outcome = net::fetch(
                    &hosts,
                    &req,
                    |head| say(serde_json::json!({ "k": "fh", "id": id, "status": head.status, "statusText": head.reason, "url": head.url, "headers": head.headers })),
                    |chunk| {
                        if aborts.lock().unwrap_or_else(|e| e.into_inner()).contains(&id) {
                            return false;
                        }
                        for piece in chunk.chunks(sys::MOST_OUT / 4 * 3) {
                            say(serde_json::json!({ "k": "fc", "id": id, "b64": net::b64_encode(piece) }));
                        }
                        true
                    },
                );
                aborts.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                match outcome {
                    Ok(_) => say(serde_json::json!({ "k": "fe", "id": id })),
                    Err(e) => say(serde_json::json!({ "k": "fe", "id": id, "e": e })),
                }
            })
            .err()
            .map(|e| e.to_string())
    });
    let a = aborts.clone();
    f!("netAbort", move |id: u32| {
        a.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
    });
    let (h, p, so) = (hosts.clone(), post.clone(), sockets.clone());
    f!("wsOpen", move |url: String, protocols: String, id: u32| -> Option<String> {
        match net::websocket(h.clone(), &url, words(&protocols), id, p.clone()) {
            Ok(tx) => {
                so.borrow_mut().insert(id, tx);
                None
            }
            Err(e) => Some(e),
        }
    });
    let so = sockets.clone();
    f!("wsSend", move |id: u32, kind: String, data: String| -> bool {
        let Some(tx) = so.borrow().get(&id).cloned() else { return false };
        tx.send(if kind == "b64" { net::WsOut::Binary(net::b64_decode(&data)) } else { net::WsOut::Text(data) }).is_ok()
    });
    let so = sockets.clone();
    f!("wsClose", move |id: u32, code: u32, reason: String| {
        if let Some(tx) = so.borrow_mut().remove(&id) {
            let _ = tx.send(net::WsOut::Close(code as u16, reason));
        }
    });
    let g = grant.clone();
    f!("hosts", move || -> String { serde_json::json!(g.permissions.hosts).to_string() });
    let g = grant.clone();
    f!("screen", move || -> String {
        serde_json::json!({ "index": g.copy, "name": g.screen_name }).to_string()
    });
    let g = grant;
    f!("info", move || -> String { serde_json::json!({ "system": g.system, "owner": g.owner, "view": g.view }).to_string() });

    let install: Function = ctx.eval(SHELL_JS)?;
    install.call::<_, ()>((s,))?;
    Ok(Guard { sys: rt, sockets })
}

#[cfg(test)]
mod tests;
