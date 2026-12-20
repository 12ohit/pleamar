//! What a live document may reach (docs/14-live-html.md, «What a document may read»).
//!
//! A document without `live` is read as it always was: any file this machine lets pleamar read. One that is `live`
//! has scripts, and a page that may read a picture of another folder may paint it on a canvas and read it back:
//! so its files are its folder (no `..`, no link that leaves it) and the libraries pleamar brings, nothing else.
//! The network is a permission, not a ban: a host that was granted is reachable, any other is refused and the
//! refusal is written down (`pleamar --check-html` lists them). F1 grants none: the place where a grant comes in
//! is `Sandbox::grant_host`, and the scene's `permissions { hosts: … }` is what will call it.

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The most a file a document names may weigh.
pub const MOST_FILE: u64 = 48 << 20;

pub struct Sandbox {
    /// The document's own folder, with its links followed and its `..` taken out.
    root: PathBuf,
    /// The libraries pleamar brings (Chart.js, D3…) and any the person put in the folder named by `PLEAMAR_HTML_LIBS`.
    libs: Vec<PathBuf>,
    /// The hosts the network may be reached at (`*` for any: with a warning on the permissions line).
    hosts: Mutex<Vec<String>>,
    /// What was asked for and refused, each said once.
    refused: Mutex<Vec<String>>,
}

impl Sandbox {
    pub fn new(root: &Path) -> Arc<Sandbox> {
        Arc::new(Sandbox { root: std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned()), libs: included_libraries(), hosts: Mutex::new(Vec::new()), refused: Mutex::new(Vec::new()) })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The point where the network is granted: a host (or `*`) the document may reach from now on.
    pub fn grant_host(&self, host: &str) {
        let mut h = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if !h.iter().any(|x| x == host) {
            h.push(host.to_owned());
        }
    }

    fn granted(&self, host: &str) -> bool {
        self.hosts.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|h| h == "*" || h == host)
    }

    fn refuse(&self, what: String) {
        let mut r = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        if !r.contains(&what) && r.len() < 200 {
            r.push(what);
        }
    }

    /// What the document asked for and was refused.
    pub fn refused(&self) -> Vec<String> {
        self.refused.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The real file behind `path` if a live document may read it: inside its folder or a library.
    pub fn allow_file(&self, path: &Path) -> Result<PathBuf, String> {
        let real = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if real.starts_with(&self.root) || self.libs.iter().any(|l| real.starts_with(l)) {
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
                let host = url.host_str().unwrap_or("").to_owned();
                if sandbox.granted(&host) {
                    handler.error(url.to_string(), format!("{host} is granted, but this build of pleamar has no network client yet"));
                } else {
                    sandbox.refuse(format!("{url}: the document has no permission to reach {host} (a host is granted in the scene's permissions: `hosts`)"));
                    handler.error(url.to_string(), format!("no permission to reach {host}"));
                }
            }
            other => {
                sandbox.refuse(format!("{url}: «{other}» addresses are not served"));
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
