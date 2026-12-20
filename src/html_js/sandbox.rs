//! What a live document may reach (docs/14-live-html.md, «What a document may read»).
//!
//! A document without `live` is read as it always was: any file this machine lets pleamar read. One that is `live`
//! has scripts, and a page that may read a picture of another folder may paint it on a canvas and read it back:
//! so its files are its folder (no `..`, no link that leaves it) and the libraries pleamar brings, nothing else.
//! The network is a permission, not a ban: a host that was granted is reachable, any other is refused and the
//! refusal is written down (`pleamar --check-html` lists them). The scene's `permissions { hosts: … }` is what
//! grants (`Sandbox::grant_host`, `*` for any host: a warning where the permissions are shown), and
//! `shell/net.rs` is what reaches them.

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use image::ImageEncoder as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The most a file a document names may weigh.
pub const MOST_FILE: u64 = 48 << 20;

/// The hosts a document may reach, and what it asked for and was refused: shared with the threads that talk to the
/// network, so each request is checked where it is made (and again at each redirect).
#[derive(Clone, Default)]
pub struct Hosts {
    /// The hosts the network may be reached at (`*` for any: with a warning on the permissions line). `name` alone is
    /// any port; `name:port` that port; `name:*` any.
    granted: Arc<Mutex<Vec<String>>>,
    /// What was asked for and refused, each said once.
    refused: Arc<Mutex<Vec<String>>>,
}

impl Hosts {
    pub fn grant(&self, host: &str) {
        let mut h = self.granted.lock().unwrap_or_else(|e| e.into_inner());
        if !h.iter().any(|x| x == host) {
            h.push(host.to_owned());
        }
    }

    pub fn list(&self) -> Vec<String> {
        self.granted.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn refuse(&self, what: String) {
        let mut r = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        if !r.contains(&what) && r.len() < 200 {
            r.push(what);
        }
    }

    /// May the document reach this address? The refusal says what to declare, and is written down.
    pub fn check(&self, url: &blitz_traits::net::Url) -> Result<(), String> {
        let host = url.host_str().unwrap_or("").trim_matches(['[', ']']).to_ascii_lowercase();
        let port = url.port_or_known_default().unwrap_or(0).to_string();
        let ok = self.granted.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| {
            if d == "*" {
                return true;
            }
            let (dh, dp) = crate::permissions::split_host(d);
            dh == host && dp.is_none_or(|p| p == "*" || p == port)
        });
        if ok {
            return Ok(());
        }
        let why = format!("{url}: the document has no permission to reach {host} (the scene declares it: permissions {{ hosts: \"{host}\" }}; `*` is any host, with a warning)");
        self.refuse(why.clone());
        Err(why)
    }
}

pub struct Sandbox {
    /// The document's own folder, with its links followed and its `..` taken out.
    root: PathBuf,
    /// The files it read (scripts, styles, fonts, pictures, anything `fetch` took from its folder): a change in any of
    /// them starts the view again, so the HTML, its CSS and its JS all reload when saved.
    read: Mutex<Vec<PathBuf>>,
    /// Whether the document may read the pictures of the desktop's windows (`thumbnails:3?12`, and the files
    /// `thumbnails` makes): only a `system` document the scene gave the `thumbnails` service.
    thumbnails: std::sync::atomic::AtomicBool,
    /// The libraries pleamar brings (Chart.js, D3…) and any the person put in the folder named by `PLEAMAR_HTML_LIBS`.
    libs: Vec<PathBuf>,
    hosts: Hosts,
}

impl Sandbox {
    pub fn new(root: &Path) -> Arc<Sandbox> {
        Arc::new(Sandbox { root: std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned()), read: Mutex::new(Vec::new()), thumbnails: std::sync::atomic::AtomicBool::new(false), libs: included_libraries(), hosts: Hosts::default() })
    }

    /// The network's side of the sandbox, for the threads that reach it.
    pub fn hosts(&self) -> Hosts {
        self.hosts.clone()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The point where the network is granted: a host (or `*`) the document may reach from now on.
    pub fn grant_host(&self, host: &str) {
        self.hosts.grant(host);
    }

    fn refuse(&self, what: String) {
        self.hosts.refuse(what);
    }

    /// What the document asked for and was refused.
    pub fn refused(&self) -> Vec<String> {
        self.hosts.refused.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The files the document read, once each.
    pub fn read_files(&self) -> Vec<PathBuf> {
        self.read.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Lets the document read the pictures of the desktop's windows (it may use the `thumbnails` service).
    pub fn allow_thumbnails(&self, yes: bool) {
        self.thumbnails.store(yes, std::sync::atomic::Ordering::Relaxed);
    }

    fn thumbnails_allowed(&self) -> bool {
        self.thumbnails.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The real file behind `path` if a live document may read it: inside its folder or a library, or (if it was
    /// given the `thumbnails` service) in the folder the pictures of windows are written to.
    pub fn allow_file(&self, path: &Path) -> Result<PathBuf, String> {
        let real = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let thumbs = self.thumbnails_allowed() && thumbnail_folder().is_some_and(|d| real.starts_with(d));
        if real.starts_with(&self.root) || self.libs.iter().any(|l| real.starts_with(l)) || thumbs {
            let mut r = self.read.lock().unwrap_or_else(|e| e.into_inner());
            if !thumbs && !r.contains(&real) && r.len() < 400 {
                r.push(real.clone());
            }
            Ok(real)
        } else {
            let why = format!("{}: outside the folder of the document ({}): a live document reads only its own folder and the libraries included", path.display(), self.root.display());
            self.refuse(why.clone());
            Err(why)
        }
    }

    /// A path a script names (`<script src>`), relative to the document's folder, to the file it is if it may be read.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, String> {
        let path = rel.strip_prefix("file://").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(rel));
        let full = if path.is_relative() { self.root.join(path) } else { path };
        self.allow_file(&full)
    }

    /// The bytes of a file the page reads by `fetch` (its folder and the libraries): the same limits as a script.
    pub fn read_bytes(&self, rel: &str) -> Result<Vec<u8>, String> {
        let real = self.resolve(rel)?;
        let meta = std::fs::metadata(&real).map_err(|e| format!("{rel}: {e}"))?;
        if !meta.is_file() || meta.len() > MOST_FILE {
            return Err(format!("{rel}: not a file, or too big"));
        }
        std::fs::read(&real).map_err(|e| format!("{rel}: {e}"))
    }

    /// The text of a file a script names.
    pub fn read_text(&self, rel: &str) -> Result<String, String> {
        let real = self.resolve(rel)?;
        let meta = std::fs::metadata(&real).map_err(|e| format!("{rel}: {e}"))?;
        if !meta.is_file() || meta.len() > MOST_FILE {
            return Err(format!("{rel}: not a file, or too big"));
        }
        std::fs::read(&real).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{rel}: {e}"))
    }
}

/// Where the pictures of the desktop's windows are written (`platform/thumbnails.rs`).
fn thumbnail_folder() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| std::env::temp_dir().into())).join("pleamar").join("thumbnails");
    std::fs::canonicalize(root).ok()
}

/// A window's last frame, kept in memory (`thumbnails:3`), as a PNG for a picture of the document. A frame that lives
/// on the card (the compositor gave it there) cannot be read from here: `thumbnails.want` makes files instead.
#[cfg(target_os = "linux")]
fn thumbnail_png(url: &blitz_traits::net::Url) -> Result<Vec<u8>, String> {
    let name = format!("thumbnails:{}", url.path());
    let frame = crate::platform::thumbnail_frame(&name).ok_or_else(|| format!("{name}: there is no such window picture (ask for it with sys.call(\"thumbnails.live\", id) or \"thumbnails.want\")"))?;
    if frame.card.is_some() || frame.pixels.is_empty() {
        return Err(format!("{name}: this frame is kept on the card, not in memory: ask for it with thumbnails.want, which makes a file"));
    }
    let (w, h) = (frame.width, frame.height);
    // Blue, green, red, alpha, premultiplied → straight RGBA.
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for px in frame.pixels.chunks_exact(4) {
        let a = if frame.opaque { 255 } else { px[3] as u32 };
        let un = |c: u8| if a == 0 || a == 255 { c } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
        rgba.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), a as u8]);
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(&rgba, w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The folders of libraries a live document may read besides its own: `html-libs` next to the scenes' libraries and
/// whatever `PLEAMAR_HTML_LIBS` names (a `:`-separated list, `;` on Windows).
fn included_libraries() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(v) = std::env::var_os("PLEAMAR_HTML_LIBS") {
        out.extend(std::env::split_paths(&v));
    }
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))) {
        out.push(dir.join("pleamar").join("html-libs"));
    }
    out.into_iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect()
}

/// Serves a live document's pictures, styles and fonts: its `data:` addresses, the files its sandbox allows, and the
/// hosts that were granted (none yet).
pub struct Provider(pub Arc<Sandbox>);

impl NetProvider for Provider {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        let sandbox = &self.0;
        match url.scheme() {
            "data" => match data_url::DataUrl::process(url.as_str()).ok().and_then(|d| d.decode_to_vec().ok()) {
                Some((bytes, _)) => handler.bytes(url.to_string(), Bytes::from(bytes)),
                None => handler.error(url.to_string(), "a data: address that is not one".into()),
            },
            "file" => {
                let read = url.to_file_path().map_err(|_| "not a path of this machine".to_owned()).and_then(|p| sandbox.allow_file(&p)).and_then(|p| match std::fs::metadata(&p) {
                    Ok(m) if m.is_file() && m.len() <= MOST_FILE => std::fs::read(&p).map_err(|e| e.to_string()),
                    _ => Err("that file is not here".to_owned()),
                });
                match read {
                    Ok(b) => handler.bytes(url.to_string(), Bytes::from(b)),
                    Err(why) => handler.error(url.to_string(), why),
                }
            }
            "http" | "https" => {
                if let Err(why) = sandbox.hosts.check(&url) {
                    handler.error(url.to_string(), why);
                    return;
                }
                // A picture, a style or a font by the network: on a thread of its own, as the view's does not wait.
                let hosts = sandbox.hosts();
                let req = super::shell::net::Req { method: "GET".into(), url: url.to_string(), headers: Vec::new(), body: Vec::new() };
                std::thread::spawn(move || match super::shell::net::fetch_all(&hosts, &req) {
                    Ok((head, body)) if (200..300).contains(&head.status) => handler.bytes(head.url, Bytes::from(body)),
                    Ok((head, _)) => handler.error(req.url, format!("{} {}", head.status, head.reason)),
                    Err(e) => handler.error(req.url, e),
                });
            }
            // The picture of a window, from memory: `<img src="thumbnails:3?12">` (a new number after the `?` is a new picture).
            "thumbnails" if sandbox.thumbnails_allowed() => {
                #[cfg(target_os = "linux")]
                match thumbnail_png(&url) {
                    Ok(png) => handler.bytes(url.to_string(), Bytes::from(png)),
                    Err(why) => handler.error(url.to_string(), why),
                }
                #[cfg(not(target_os = "linux"))]
                handler.error(url.to_string(), "the pictures of windows are made on Linux".into());
            }
            other => {
                sandbox.refuse(format!("{url}: «{other}» addresses are not served{}", if other == "thumbnails" { " (the document needs `system` and the `thumbnails` service in the scene's permissions)" } else { "" }));
                handler.error(url.to_string(), format!("«{other}» addresses are not served"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pleamar-sandbox-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("site")).unwrap();
        d
    }

    #[test]
    fn a_file_beside_the_document_is_read_and_one_above_it_is_not() {
        let d = folder("dotdot");
        std::fs::write(d.join("site/a.js"), "1").unwrap();
        std::fs::write(d.join("secret.txt"), "no").unwrap();
        let s = Sandbox::new(&d.join("site"));
        assert_eq!(s.read_text("a.js").unwrap(), "1");
        assert!(s.read_text("../secret.txt").is_err(), "`..` leaves the folder");
        assert!(s.read_text(&d.join("secret.txt").to_string_lossy()).is_err(), "an absolute path outside it too");
        assert_eq!(s.refused().len(), 2, "both are listed");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_that_leaves_the_folder_is_refused() {
        let d = folder("link");
        std::fs::write(d.join("secret.txt"), "no").unwrap();
        std::os::unix::fs::symlink(d.join("secret.txt"), d.join("site/link.txt")).unwrap();
        let s = Sandbox::new(&d.join("site"));
        assert!(s.read_text("link.txt").is_err(), "the real file is outside");
        let _ = std::fs::remove_dir_all(&d);
    }
}
