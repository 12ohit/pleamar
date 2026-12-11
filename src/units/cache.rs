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
pub const FORMAT: u32 = 1;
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
    key_of(&crate::language::unit_files::unit_files(path).ok()?, component)
}

/// Track G: the key of the unit at `path` compiled with the shared file `shared` (its bytes are
/// part of it, after the unit's files); `key_for` when there is none.
pub fn key_for_shared(path: &Path, component: Option<&str>, shared: Option<&super::Shared>) -> Option<UnitKey> {
    let mut files = crate::language::unit_files::unit_files(path).ok()?;
    if let Some(s) = shared {
        files.push((s.path.clone(), format!("\0shared\0{}", s.text)));
    }
    key_of(&files, component)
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
        self.load_keyed(path, component, key_for_shared(path, component, shared), |p, c| super::compile_unit_shared(p, c, shared))
    }

    fn load_keyed(&self, path: &Path, component: Option<&str>, key: Option<UnitKey>, compile: impl FnOnce(&Path, Option<&str>) -> Result<UnitProto, String>) -> Result<(Arc<UnitProto>, Came), String> {
        let Some(key) = key else {
            return compile(path, component).map(|u| (Arc::new(u), Came::Compiled));
        };
        let who = (std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()), component.map(str::to_owned));
        {
            let mut mem = self.mem.lock().unwrap_or_else(PoisonError::into_inner);
            // The unit changed since it was loaded last: what it was is let go here.
            if let Some(old) = mem.latest.insert(who.clone(), key)
                && old != key
                && !mem.latest.values().any(|k| *k == old)
            {
                mem.by_key.remove(&old);
            }
            if let Some(u) = mem.by_key.get(&key) {
                return Ok((u.clone(), Came::Memory));
            }
        }
        let (unit, came) = match self.read(key) {
            Some(u) => (u, Came::Disk),
            None => {
                let t0 = std::time::Instant::now();
                let mut u = compile(path, component)?;
                u.key = key;
                if log() {
                    println!("units  · {}: compiled in {:.0} ms", path.display(), t0.elapsed().as_secs_f64() * 1e3);
                }
                self.write(&u, path);
                (u, Came::Compiled)
            }
        };
        let mut mem = self.mem.lock().unwrap_or_else(PoisonError::into_inner);
        Ok((mem.by_key.entry(key).or_insert_with(|| Arc::new(unit)).clone(), came))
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

    /// Keeps `unit` on disk: written beside its place and renamed into it. Then the cap.
    fn write(&self, unit: &UnitProto, path: &Path) {
        let (Some(dir), Some(file)) = (self.dir(), self.file_for(unit.key)) else { return };
        let body = match crate::scene_disk::to_bytes(unit) {
            Ok(b) => b,
            Err(e) => {
                if log() {
                    println!("units  · {}: not kept ({e})", path.display());
                }
                return;
            }
        };
        let key = unit.key;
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
    fn evict(&self, dir: &Path, keep: &Path) {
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
            } else if name.ends_with(&format!(".{EXT}")) {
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
    if u.key != key {
        return Err("another key inside".into());
    }
    Ok(u)
}
