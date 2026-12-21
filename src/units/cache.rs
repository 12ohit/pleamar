//! Compiled units kept by their content (section 5 of `docs/design-units.md`).
//!
//! A unit's key (`UnitKey`) is made of: this format (`FORMAT`), the engine's build
//! (`scene_cache::build_id`), the bytes of the unit's file and of every file it brings in
//! (`language::unit_files`: its imports, transitively, read as a compilation reads them), and the
//! component's name. Nothing else: not its path, not the host, not the folder it is run from, not
//! the time. The same unit mounted by two hosts, two themes or two rows is one entry.
//!
//! Where: in memory, one `Arc` per key (the same key loaded twice gives the same `Arc`; when a
//! unit's file changes, the old one is let go here, and lives on only where it is held); on disk,
//! in `units/` under the scene cache folder (`scene_cache::dir`), one file per key, written with
//! `scene_disk::to_bytes` beside its place and renamed into it, so two processes storing the same
//! unit leave one whole file. `PLEAMAR_SCENE_CACHE=off` keeps none on disk. The cap is the scenes'
//! (`PLEAMAR_SCENE_CACHE_MB`, 1024): scenes and units together; past it, the units read longest ago
//! go. An entry that does not read whole, or is not this program's or this key's, is removed and
//! the unit compiled again: never an error for whoever loads it.

use super::{UnitKey, UnitProto};
use crate::scene_cache::{build_id, quick_hash};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The units' own format: a change in how units are compiled or written makes every key another.
pub const FORMAT: u32 = 6;
const MAGIC: &[u8; 8] = b"PLMUNIT\0";
/// Magic, format, build, key, the body's length, its checksum.
const HEADER: usize = 8 + 4 + 8 + 16 + 8 + 8;
const EXT: &str = "unit";

/// Whether to say what the cache does (`PLEAMAR_SCENE_CACHE_LOG`, as the scenes').
fn log() -> bool {
    static L: OnceLock<bool> = OnceLock::new();
    *L.get_or_init(|| std::env::var_os("PLEAMAR_SCENE_CACHE_LOG").is_some())
}

/// The cap of the scene cache, in bytes (`PLEAMAR_SCENE_CACHE_MB`, 1024 MB).
fn cap_from_env() -> u64 {
    std::env::var("PLEAMAR_SCENE_CACHE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1024) * 1024 * 1024
}

/// The key of a unit made of `files` (its own first, then what it brings in, as
/// `language::unit_files` reads them), mounting `component`. `None` if this program's build cannot
/// be known (its own file unreadable): then nothing is kept.
pub fn key_of(files: &[(PathBuf, String)], component: Option<&str>) -> Option<UnitKey> {
    let b = build_id()?;
    let mut words: Vec<u8> = Vec::with_capacity(files.iter().map(|f| f.1.len() + 8).sum::<usize>() + 64);
    words.extend_from_slice(b"units\0");
    words.extend_from_slice(&FORMAT.to_le_bytes());
    words.extend_from_slice(&(files.len() as u64).to_le_bytes());
    for (_, text) in files {
        words.extend_from_slice(&(text.len() as u64).to_le_bytes());
        words.extend_from_slice(text.as_bytes());
    }
    match component {
        Some(c) => {
            words.push(1);
            words.extend_from_slice(&(c.len() as u64).to_le_bytes());
            words.extend_from_slice(c.as_bytes());
        }
        None => words.push(0),
    }
    Some(UnitKey([quick_hash(b, &words), quick_hash(b ^ 0x5555_5555_5555_5555, &words)]))
}

/// The key of the unit at `path` as its files say now; `None` when one cannot be read.
pub fn key_for(path: &Path, component: Option<&str>) -> Option<UnitKey> {
    key_of(&with_mounts(path, crate::language::unit_files::unit_files(path).ok()?), component)
}

/// The unit's files with those of the units it mounts inside itself (7.2): a change in an inner
/// unit is the outer one compiled again (the inner's prototype is spliced into it).
fn with_mounts(path: &Path, mut files: Vec<(PathBuf, String)>) -> Vec<(PathBuf, String)> {
    for m in crate::language::unit_files::unit_mounts(path) {
        if files.iter().any(|(p, _)| *p == m) {
            continue;
        }
        if let Ok(mf) = crate::language::unit_files::unit_files(&m) {
            for (p, t) in mf {
                if !files.iter().any(|(q, _)| *q == p) {
                    files.push((p, t));
                }
            }
        }
    }
    files
}

/// Track G: the key of the unit at `path` compiled with the shared file `shared`; `key_for` when
/// there is none. Track C: only the shared names the unit's files mention are part of it
/// (`shared_read_by`), so a name added to or changed in the shared file that the unit never
/// mentions leaves its key (and its entry) as it was.
pub fn key_for_shared(path: &Path, component: Option<&str>, shared: Option<&super::Shared>) -> Option<UnitKey> {
    keyed_shared(path, component, shared).map(|(k, _)| k)
}

/// The key, and the shared names the unit is compiled with: those of `shared` its files mention.
fn keyed_shared(path: &Path, component: Option<&str>, shared: Option<&super::Shared>) -> Option<(UnitKey, Option<super::Shared>)> {
    keyed_with(path, component, shared).map(|(k, s, _)| (k, s))
}

/// `keyed_shared`, and the host's translations the unit is compiled with (`units::translations_read_by`).
fn keyed_with(path: &Path, component: Option<&str>, shared: Option<&super::Shared>) -> Option<(UnitKey, Option<super::Shared>, Option<crate::scene::Translations>)> {
    let files = crate::language::unit_files::unit_files(path).ok()?;
    let mut files = with_mounts(path, files);
    let only = shared.map(|s| shared_read_by(&files, s));
    let translations = super::host_translations().and_then(|t| super::translations_read_by(&files, &t));
    if let Some(s) = &only {
        files.push((s.path.clone(), format!("\0shared\0{}", s.text)));
    }
    if let Some(t) = &translations {
        files.push((PathBuf::new(), super::translations_text(t)));
    }
    Some((key_of(&files, component)?, only, translations))
}

/// What of `shared` the unit made of `files` mentions: every word written in them (names and each
/// part of a dotted name, in code, in texts' `{…}`, in comments too: a word too many only costs a
/// cache entry, never a wrong one). A unit cannot read a shared name without writing it, so what it
/// is compiled with is the same with or without the names it never writes.
pub fn shared_read_by(files: &[(PathBuf, String)], shared: &super::Shared) -> super::Shared {
    let wanted: std::collections::HashSet<&str> = shared.names.iter().map(|(n, _)| n.as_str()).collect();
    let mut read = std::collections::HashSet::new();
    for (_, text) in files {
        for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')) {
            if wanted.contains(w) {
                read.insert(w.to_owned());
            }
        }
    }
    shared.only(&read)
}

fn key_name(key: UnitKey) -> String {
    format!("{:016x}{:016x}", key.0[0], key.0[1])
}

/// Where a loaded unit came from (`UnitCache::load_said`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// Already loaded by this process.
    Memory,
    /// Read from its entry on disk.
    Disk,
    /// Compiled now (and kept, when it has a key and the cache is on disk).
    Compiled,
}

/// Where compiled units are kept, and the ones already in memory.
pub struct UnitCache {
    /// The scene cache folder (units go in its `units/`), or None: nothing on disk.
    scenes: Option<PathBuf>,
    /// Bytes scenes and units may take together.
    cap: u64,
    mem: Mutex<Mem>,
}

#[derive(Default)]
struct Mem {
    by_key: HashMap<UnitKey, Arc<UnitProto>>,
    /// The key each unit (its path, its component) had when it was loaded last.
    latest: HashMap<(PathBuf, Option<String>), UnitKey>,
    /// The whole key (with its assets) last loaded for the key of its `.plm` files.
    by_files: HashMap<UnitKey, UnitKey>,
    /// The last one let go of each unit (its path, its component): what a scene running with it
    /// was made with, for hot reload to compare (`by_key`). One per unit.
    gone: HashMap<(PathBuf, Option<String>), Arc<UnitProto>>,
}

impl Mem {
    /// `who` is `key` now: what it was is let go here (kept in `gone` until the next change).
    fn note_latest(&mut self, who: (PathBuf, Option<String>), key: UnitKey) {
        if let Some(old) = self.latest.insert(who.clone(), key)
            && old != key
            && !self.latest.values().any(|k| *k == old)
            && let Some(u) = self.by_key.remove(&old)
        {
            self.gone.insert(who, u);
        }
    }
}

impl UnitCache {
    /// A cache over the scene cache folder `scenes` (`None`: memory only), at most `cap` bytes
    /// of scenes and units together.
    pub fn new(scenes: Option<PathBuf>, cap: u64) -> UnitCache {
        UnitCache { scenes, cap, mem: Mutex::new(Mem::default()) }
    }

    /// As the scenes' cache is: `PLEAMAR_SCENE_CACHE`, `XDG_CACHE_HOME`, `PLEAMAR_SCENE_CACHE_MB`.
    pub fn from_env() -> UnitCache {
        UnitCache::new(crate::scene_cache::dir().map(Path::to_owned), cap_from_env())
    }

    /// The one the program uses (`units::load`).
    pub fn global() -> &'static UnitCache {
        static G: OnceLock<UnitCache> = OnceLock::new();
        G.get_or_init(UnitCache::from_env)
    }

    /// The folder of the kept units, if they are kept on disk.
    pub fn dir(&self) -> Option<PathBuf> {
        self.scenes.as_ref().map(|s| s.join("units"))
    }

    /// The file a unit of `key` is kept in (whether it is there or not).
    pub fn file_for(&self, key: UnitKey) -> Option<PathBuf> {
        self.dir().map(|d| d.join(format!("{}.{EXT}", key_name(key))))
    }

    /// The compiled unit at `path`: from memory, else from disk, else `compile`d (and kept).
    /// A unit whose files cannot be read now has no key: it is compiled, not kept (the compiler
    /// says what is wrong).
    pub fn load_with(&self, path: &Path, component: Option<&str>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<Arc<UnitProto>, String> {
        self.load_said(path, component, compile).map(|(u, _)| u)
    }

    /// `load_with`, saying where the unit came from (`pleamar --check` of a unit says it).
    ///
    /// Its key (`UnitProto::key`) is the key of its `.plm` files (`key_for`, the one it is kept
    /// under on disk) with the bytes of what it carries (`UnitProto::assets`: images, shaders,
    /// fonts): one kept whose assets say something else now is compiled again.
    pub fn load_said(&self, path: &Path, component: Option<&str>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<(Arc<UnitProto>, Came), String> {
        self.load_keyed(path, component, key_for(path, component), compile)
    }

    /// Track G: the unit compiled with the names its host shares (`shared`; `None`: the unit's own
    /// `share "…"`, if it says one). Its key has the shared file's bytes.
    pub fn load_shared(&self, path: &Path, component: Option<&str>, shared: Option<&super::Shared>) -> Result<(Arc<UnitProto>, Came), String> {
        let own = match shared {
            Some(_) => None,
            None => super::own_shared(path).transpose()?,
        };
        let shared = shared.or(own.as_ref());
        match keyed_with(path, component, shared) {
            Some((key, only, tr)) => self.load_keyed(path, component, Some(key), |p, c| super::compiling_with_translations(tr, || super::compile_unit_shared(p, c, only.as_ref()))),
            None => {
                let tr = super::host_translations().map(|t| (*t).clone());
                self.load_keyed(path, component, None, |p, c| super::compiling_with_translations(tr, || super::compile_unit_shared(p, c, shared)))
            }
        }
    }

    fn load_keyed(&self, path: &Path, component: Option<&str>, key: Option<UnitKey>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<(Arc<UnitProto>, Came), String> {
        let Some(base) = key else {
            let _purging = crate::alloc_report::PurgeAtOnce::new();
            return compile(path, component).map(|mut u| {
                fill_assets(&mut u);
                (Arc::new(u), Came::Compiled)
            });
        };
        let who = (std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()), component.map(str::to_owned));
        {
            let mut mem = self.mem.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&key) = mem.by_files.get(&base)
                && let Some(u) = mem.by_key.get(&key).cloned()
                && assets_fresh(&u)
            {
                mem.note_latest(who, key);
                return Ok((u, Came::Memory));
            }
        }
        let (unit, came) = match self.read(base).filter(assets_fresh) {
            Some(u) => (u, Came::Disk),
            None => {
                let t0 = std::time::Instant::now();
                let _purging = crate::alloc_report::PurgeAtOnce::new();
                let mut u = compile(path, component)?;
                fill_assets(&mut u);
                u.files_key = Some(base);
                u.key = with_assets(base, &u.assets);
                if log() {
                    println!("units  · {}: compiled in {:.0} ms", path.display(), t0.elapsed().as_secs_f64() * 1e3);
                }
                self.write(&u, path);
                (u, Came::Compiled)
            }
        };
        let key = unit.key;
        unit.cut();
        let mut mem = self.mem.lock().unwrap_or_else(PoisonError::into_inner);
        mem.by_files.insert(base, key);
        mem.note_latest(who, key);
        let u = match mem.by_key.get(&key) {
            Some(u) => u.clone(),
            None => {
                let u = Arc::new(unit);
                mem.by_key.insert(key, u.clone());
                u
            }
        };
        Ok((u, came))
    }

    /// A unit loaded before by its whole key (`UnitProto::key`), if this process still holds it or
    /// it is kept on disk: what a scene running with it was made with (the unit's files may say
    /// something else now). Hot reload compares the old with the new (`units::reload`).
    pub fn by_key(&self, key: UnitKey) -> Option<Arc<UnitProto>> {
        {
            let mem = self.mem.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(u) = mem.by_key.get(&key).or_else(|| mem.gone.values().find(|u| u.key == key)) {
                return Some(u.clone());
            }
        }
        // On disk it is kept under the key of its files: any entry whose whole key is this one.
        let dir = self.dir()?;
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(&format!(".{EXT}")) else { continue };
            if stem.len() != 32 {
                continue;
            }
            let (Ok(a), Ok(b)) = (u64::from_str_radix(&stem[..16], 16), u64::from_str_radix(&stem[16..], 16)) else { continue };
            if let Some(u) = self.read(UnitKey([a, b])).filter(|u| u.key == key) {
                return Some(Arc::new(u));
            }
        }
        None
    }

    /// The unit of `key` kept on disk, if there is a whole one. One that is not is removed.
    fn read(&self, key: UnitKey) -> Option<UnitProto> {
        let file = self.file_for(key)?;
        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                // There and unreadable: it goes (if it can), and the unit is compiled again.
                if log() {
                    println!("units  · {}: let go ({e})", file.display());
                }
                let _ = std::fs::remove_file(&file);
                return None;
            }
        };
        match parse(&bytes, key) {
            Ok(u) => {
                // Read: it is the newest (the oldest go first).
                if let Ok(f) = std::fs::File::options().write(true).open(&file) {
                    let _ = f.set_modified(std::time::SystemTime::now());
                }
                if log() {
                    println!("units  · read from {} ({} bytes)", file.display(), bytes.len());
                }
                Some(u)
            }
            Err(why) => {
                if log() {
                    println!("units  · {}: let go ({why})", file.display());
                }
                let _ = std::fs::remove_file(&file);
                None
            }
        }
    }

    /// Keeps `unit` on disk (under the key of its files): written beside its place and renamed
    /// into it. Then the cap.
    fn write(&self, unit: &UnitProto, path: &Path) {
        let key = unit.files_key.unwrap_or(unit.key);
        let (Some(dir), Some(file)) = (self.dir(), self.file_for(key)) else { return };
        let body = match crate::scene_disk::to_bytes(unit) {
            Ok(b) => b,
            Err(e) => {
                if log() {
                    println!("units  · {}: not kept ({e})", path.display());
                }
                return;
            }
        };
        let mut bytes = Vec::with_capacity(HEADER + body.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&FORMAT.to_le_bytes());
        bytes.extend_from_slice(&build_id().unwrap_or(0).to_le_bytes());
        bytes.extend_from_slice(&key.0[0].to_le_bytes());
        bytes.extend_from_slice(&key.0[1].to_le_bytes());
        bytes.extend_from_slice(&(body.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&quick_hash(key.0[0], &body).to_le_bytes());
        bytes.extend_from_slice(&body);
        drop(body);
        let part = dir.join(format!(".{}.{}.{:?}.part", key_name(key), std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
        let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&part, &bytes)).and_then(|_| std::fs::rename(&part, &file));
        match written {
            Ok(()) => {
                if log() {
                    println!("units  · {}: kept in {} ({} bytes)", path.display(), file.display(), bytes.len());
                }
                self.evict(&dir, &file);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                if log() {
                    println!("units  · {}: could not be kept: {e}", path.display());
                }
            }
        }
    }

    /// Past the cap (scenes and units together), the units read longest ago go (never `keep`,
    /// the one just written); so do parts left by a process that ended while writing one, an
    /// hour later. Scenes are the scene cache's to let go.
    pub(crate) fn evict(&self, dir: &Path, keep: &Path) {
        let now = std::time::SystemTime::now();
        let mut units: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            let at = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".part") {
                if now.duration_since(at).is_ok_and(|d| d.as_secs() > 3600) {
                    let _ = std::fs::remove_file(e.path());
                }
            } else if name.ends_with(&format!(".{EXT}")) || name.ends_with(".iface") {
                units.push((at, m.len(), e.path()));
            }
        }
        let scenes: u64 = self
            .scenes
            .as_deref()
            .and_then(|s| std::fs::read_dir(s).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".scene"))
            .filter_map(|e| e.metadata().ok().map(|m| m.len()))
            .sum();
        let mut total = scenes + units.iter().map(|u| u.1).sum::<u64>();
        units.sort();
        for (_, len, p) in units {
            if total <= self.cap {
                break;
            }
            if p != keep && std::fs::remove_file(&p).is_ok() {
                if log() {
                    println!("units  · {}: let go (the cache is full)", p.display());
                }
                total -= len;
            }
        }
    }
}

/// A kept unit's bytes, back, if they are a whole one of this program and `key`.
fn parse(bytes: &[u8], key: UnitKey) -> Result<UnitProto, String> {
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Err("not a unit".into());
    }
    let u64_at = |k: usize| u64::from_le_bytes(bytes[k..k + 8].try_into().unwrap());
    if u32::from_le_bytes(bytes[8..12].try_into().unwrap()) != FORMAT || Some(u64_at(12)) != build_id() || u64_at(20) != key.0[0] || u64_at(28) != key.0[1] {
        return Err("another program or key".into());
    }
    let (len, sum) = (u64_at(36), u64_at(44));
    let body = &bytes[HEADER..];
    if body.len() as u64 != len {
        return Err("cut short".into());
    }
    if quick_hash(key.0[0], body) != sum {
        return Err("its checksum is not right".into());
    }
    let u: UnitProto = crate::scene_disk::from_bytes(body).map_err(|e| e.0)?;
    if u.files_key.unwrap_or(u.key) != key || with_assets(key, &u.assets) != u.key {
        return Err("another key inside".into());
    }
    Ok(u)
}

/// The key of a unit whose `.plm` files make `base` and that carries `assets`: `base` itself when
/// it carries none.
pub fn with_assets(base: UnitKey, assets: &[(PathBuf, u64)]) -> UnitKey {
    if assets.is_empty() {
        return base;
    }
    let mut words = Vec::with_capacity(16 + assets.len() * 8);
    words.extend_from_slice(&base.0[0].to_le_bytes());
    words.extend_from_slice(&base.0[1].to_le_bytes());
    for (_, h) in assets {
        words.extend_from_slice(&h.to_le_bytes());
    }
    UnitKey([quick_hash(base.0[0] ^ 0xA55E_75, &words), quick_hash(base.0[1] ^ 0x0A55_E750, &words)])
}

/// The files a compiled unit carries besides its `.plm` files: its compile's attachments (shaders,
/// figures' files…), its images from files, its fonts. Each once.
fn asset_files(u: &UnitProto) -> Vec<PathBuf> {
    use crate::scene::ImageSource;
    let mut out: Vec<PathBuf> = Vec::new();
    let images = u.own_images.iter().filter_map(|(_, s, _)| match s {
        ImageSource::File(p) | ImageSource::Pixels(p) => Some(p.clone()),
        _ => None,
    });
    for f in u.assets.iter().map(|(p, _)| p.clone()).chain(images).chain(u.fonts.iter().cloned()) {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// `u.assets` made whole: every file it carries with the hash of its bytes now (0: unreadable).
fn fill_assets(u: &mut UnitProto) {
    u.assets = asset_files(u).into_iter().map(|f| {
        let h = asset_hash(&f).unwrap_or(0);
        (f, h)
    }).collect();
}

/// Whether what a kept unit carries says what it said when it was compiled.
fn assets_fresh(u: &UnitProto) -> bool {
    u.assets.iter().all(|(f, h)| asset_hash(f).unwrap_or(0) == *h)
}

/// The hash of a file's bytes, read again only when its date or its size changed (within this
/// process): asking it for an unchanged `logo.png` costs one `stat`.
pub fn asset_hash(path: &Path) -> Option<u64> {
    type Seen = HashMap<PathBuf, (std::time::SystemTime, u64, u64)>;
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    let m = std::fs::metadata(path).ok()?;
    let (at, len) = (m.modified().ok()?, m.len());
    let seen = SEEN.get_or_init(Default::default);
    if let Some(&(a, l, h)) = seen.lock().unwrap_or_else(PoisonError::into_inner).get(path)
        && a == at
        && l == len
    {
        return Some(h);
    }
    let bytes = std::fs::read(path).ok()?;
    let h = quick_hash(len ^ 0x1A55E7, &bytes);
    seen.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_owned(), (at, len, h));
    Some(h)
}
