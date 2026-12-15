//! Compiled scenes kept on disk: a scene read before, whose files say the same, is read back from
//! its bytes (`scene_disk`) instead of compiled again —a big scene takes seconds to compile, and
//! a fraction of that to read back—. The window's start, a reload, a theme swapped, `--check`
//! and the films all read through here (`scenes::from_file::read_noted`).
//!
//! Where: `$XDG_CACHE_HOME/pleamar/scenes` (`~/.cache/pleamar/scenes`), or the folder
//! `PLEAMAR_SCENE_CACHE` names; `PLEAMAR_SCENE_CACHE=off` (or `0`) keeps none. At most
//! `PLEAMAR_SCENE_CACHE_MB` megabytes (1024): past that, the ones read longest ago go.
//!
//! When a kept one is used: its file is found by a key made of everything a compilation reads
//! that is not a file —this program (a hash of its own bytes), the scene's path and the folder it
//! is run from, the rows its lists are asked to make (`language::rows`), the `--lib` folders and
//! every variable the compiler looks at (`ENV`)—. Then every input the compilation took from the
//! disk (`language::inputs`: each file read by a hash of its bytes, each place looked at, each path
//! made whole, each font by its length and date) has to say the same now. A key keeps several
//! versions (`VERSIONS`): the same paths saying other things, as two themes put in place in turn. Anything else, a file
//! that does not read whole, whose header, program, key or checksum are not this one's, and it is
//! compiled as always (and written again). A file is written beside its place and renamed into it:
//! two processes writing the same scene leave one whole file, never half of each.
//!
//! **Where the scene is: its folder is not in the key.** The same design checked in a draft folder,
//! filmed in a temporary one and read by the window in its own is one entry. The scene's folder
//! (the one its file is in: as the path says it, made absolute, and made whole, links followed) is
//! written in the kept scene as a mark wherever a text names it (`scene_disk::apart`: every path
//! the compilation made, what it noted, the files to watch, what it said), and read back as the
//! folder it is read in now. So the key holds the scene's path *from its folder* (`ola.plm`; a path
//! given relative to where pleamar runs stays as it was given, and is read from there), and whether
//! the folder is the same made whole; and the inputs are checked where they are now: a file inside
//! the folder at its place in the new one, with what it said. A file outside the folder stays as
//! it was: reached by an absolute path (a font of the system, a library of `PLEAMAR_LIB_PATH`) it
//! is the same file; reached from inside (`../lib/x.plm`), the path the compilation made whole is
//! noted from inside (`Input::Resolved` of `FOLDER/../lib/x.plm`), and in another folder it leads
//! elsewhere: not this entry. Kept by its folder as before (the path and where pleamar runs, in the
//! key) is a scene whose bytes still name its folder after the marks (`/a/app2` beside `/a/app`, a
//! name not written as text): its folder could be in it some way the marks do not see. A scene
//! with a text that already holds a mark is not kept at all. `PLEAMAR_READ_FROM` changes nothing
//! here: what is read from FROM is noted, made and kept as if at AT, the folder the path says.

use crate::language::inputs::{Noted, Origin};
use crate::render::Prepared;
use crate::scene::Scene;
use std::path::{Path, PathBuf};

/// What a file holds after its header and `Meta`: the scene, and what the render works out of it
/// (`render::prepare_readers`), worked out once when it was compiled.
type Body = (Scene, Option<Prepared>);

/// The format's version: a change in how scenes are written makes every kept one another key.
const FORMAT: u32 = 12;
const MAGIC: &[u8; 8] = b"PLMSCENE";

/// The variables a compilation reads (the language's, the libraries' search path, the system's
/// language for `translations`, the folder a video's still is kept in, the rows a list makes).
const ENV: &[&str] = &[
    "PLEAMAR_LIVE_VALUES",
    "PLEAMAR_STAMP",
    "PLEAMAR_ROWS",
    "PLEAMAR_ROWS_LIGHT",
    "PLEAMAR_LAZY_ROWS",
    "PLEAMAR_LET_GO",
    "PLEAMAR_LIB_PATH",
    "PLEAMAR_INCLUDE_UNITS",
    "PLEAMAR_ROWS_OF",
    "PLEAMAR_BRANCHES",
    "PLEAMAR_LAZY_ROWS_INNER",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "XDG_CACHE_HOME",
    "HOME",
    "LC_ALL",
    "LC_MESSAGES",
    "LANG",
];

/// A quick hash of bytes, four words at a time (a file's checksum, the program's own bytes).
pub fn quick_hash(seed: u64, bytes: &[u8]) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut lanes = [seed ^ K, seed.rotate_left(17) ^ 0xC2B2_AE3D_27D4_EB4F, seed.rotate_left(31) ^ 0x1656_67B1_9E37_79F9, seed.rotate_left(47) ^ 0x27D4_EB2F_1656_67C5];
    let mut chunks = bytes.chunks_exact(32);
    for c in &mut chunks {
        for (i, lane) in lanes.iter_mut().enumerate() {
            let w = u64::from_le_bytes(c[i * 8..i * 8 + 8].try_into().unwrap());
            *lane = (*lane ^ w).wrapping_mul(K).rotate_left(29);
        }
    }
    let mut h = (bytes.len() as u64).wrapping_mul(K);
    for l in lanes {
        h = (h ^ l).wrapping_mul(0xFF51_AFD7_ED55_8CCD).rotate_left(27);
    }
    for (i, b) in chunks.remainder().iter().enumerate() {
        h = (h ^ ((*b as u64) << ((i % 8) * 8))).wrapping_mul(K).rotate_left(23);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    h ^ (h >> 29)
}

/// Whether scenes are kept on the disk.
pub fn on() -> bool {
    dir().is_some()
}

/// The folder, or None if turned off (or there is no cache folder).
pub fn dir() -> Option<&'static Path> {
    static D: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    D.get_or_init(|| match std::env::var_os("PLEAMAR_SCENE_CACHE") {
        Some(v) if ["off", "0", "no", "false"].contains(&v.to_string_lossy().trim()) => None,
        Some(v) if Path::new(&v).is_absolute() => Some(PathBuf::from(v)),
        _ => std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
            .map(|c| c.join("pleamar").join("scenes")),
    })
    .as_deref()
}

fn cap_bytes() -> u64 {
    std::env::var("PLEAMAR_SCENE_CACHE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1024) * 1024 * 1024
}

/// This program, by a hash of its own bytes: another build (or another version) never reads what
/// this one wrote. Read once, a few MB at a time.
pub fn build_id() -> Option<u64> {
    static B: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *B.get_or_init(|| {
        use std::io::Read;
        let me = std::env::current_exe().ok()?;
        let mut f = std::fs::File::open(&me).ok()?;
        let mut buf = vec![0u8; 4 << 20];
        let mut h = quick_hash(FORMAT as u64, env!("CARGO_PKG_VERSION").as_bytes());
        loop {
            let n = f.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            h = quick_hash(h, &buf[..n]);
        }
        Some(h)
    })
}

/// Starts working out `build_id` on a thread of its own: a scene read soon after finds it done.
pub fn warm_up() {
    if dir().is_some() {
        let _ = std::thread::Builder::new().name("scene cache".into()).spawn(|| {
            let _ = build_id();
        });
    }
}

/// The folder a scene at `path` is in, as the path says it (made absolute) and made whole: what a
/// kept scene is written apart from (`scene_disk::apart`). Empty for one at the top (`/x.plm`).
fn folders(path: &str) -> Vec<String> {
    let p = Path::new(path);
    let abs = if p.is_absolute() { p.to_owned() } else { std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_owned()) };
    let Some(dir) = abs.parent().filter(|d| d.is_absolute() && d.parent().is_some()) else { return Vec::new() };
    let whole = crate::language::inputs::made_whole(dir).unwrap_or_else(|_| dir.to_owned());
    [dir.to_owned(), whole].iter().map(|d| d.to_string_lossy().trim_end_matches(['/', '\\']).to_owned()).collect()
}

/// The key of a reading of `path` asked to make `rows`: everything it reads that is not a file.
/// `apart`: where the scene is said from its folder (`folders`), for one written apart from it;
/// else its path and the folder pleamar runs in, for one that names its folder (see the module).
fn key(path: &str, rows: &str, apart: bool, folders: &[String]) -> Option<[u64; 2]> {
    let mut words: Vec<u8> = Vec::new();
    use std::io::Write;
    let _ = write!(words, "{FORMAT}\n{rows}\n");
    let lib = crate::language::libs::command_line_dirs();
    if apart {
        // The path and the `--lib` folders with the scene's folder as a mark; whether it is the
        // same made whole (a link to it, or not).
        let (marked, _) = crate::scene_disk::apart(folders, || crate::scene_disk::to_bytes(&(path, &lib)));
        let _ = write!(words, "apart\n{}\n", folders.first() == folders.last());
        words.extend_from_slice(&marked.ok()?);
        words.push(b'\n');
    } else {
        let _ = write!(words, "{path}\n{:?}\nlib={lib:?}\n", std::env::current_dir().ok());
    }
    for v in ENV {
        let _ = write!(words, "{v}={:?}\n", std::env::var_os(v));
    }
    if crate::units::CHECK_MOUNTS.load(std::sync::atomic::Ordering::Relaxed) {
        words.extend_from_slice(b"check=all mounts\n");
    }
    let b = build_id()?;
    Some([quick_hash(b, &words), quick_hash(b ^ 0x5555_5555_5555_5555, &words)])
}

/// The keys a reading of `path` may be kept under: apart from its folder first, then by it.
fn keys(path: &str, rows: &str, folders: &[String]) -> Vec<[u64; 2]> {
    let apart = (!folders.is_empty()).then(|| key(path, rows, true, folders)).flatten();
    apart.into_iter().chain(key(path, rows, false, folders)).collect()
}

/// Whether `bytes` name one of `folders` as they are (after the marks: then it is kept by its folder).
fn names_a_folder(bytes: &[u8], folders: &[String]) -> bool {
    folders.iter().filter(|f| !f.is_empty()).any(|f| {
        let f = f.as_bytes();
        bytes.windows(f.len()).any(|w| w[0] == f[0] && w[f.len() - 1] == f[f.len() - 1] && w == f)
    })
}

fn key_name(key: [u64; 2]) -> String {
    format!("{:016x}{:016x}", key[0], key[1])
}

/// The file of one version of a scene's key: the same scene with its files saying other things
/// (a theme and another put in place at the same paths) is another version, kept beside it.
fn file_for(dir: &Path, key: [u64; 2], version: u64) -> PathBuf {
    dir.join(format!("{}-{version:016x}.scene", key_name(key)))
}

/// How many versions of one key are kept (the ones read longest ago go first).
const VERSIONS: usize = 6;

/// The versions kept of a key, newest (read or written last) first.
fn versions(dir: &Path, key: [u64; 2]) -> Vec<(std::time::SystemTime, PathBuf)> {
    let prefix = format!("{}-", key_name(key));
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".scene")))
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    v
}

/// What is kept beside the scene: what its reading took from the disk and said.
#[derive(serde::Serialize, serde::Deserialize)]
struct Meta {
    path: String,
    rows: String,
    noted: Noted,
    files: Vec<PathBuf>,
}

// The header: magic, format, build id, key, the meta's length and the scene's, a checksum of each.
const HEADER: usize = 8 + 4 + 8 + 16 + 8 + 8 + 8 + 8;

/// Whether to say what the cache does (`PLEAMAR_SCENE_CACHE_LOG`).
fn log() -> bool {
    static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *L.get_or_init(|| std::env::var_os("PLEAMAR_SCENE_CACHE_LOG").is_some())
}

/// What became of trying one version.
enum Tried {
    /// Its inputs say something else now: another version may be the one.
    Other(String),
    /// Not a whole file of this program and key: it goes.
    Broken(String),
    Hit(Box<Body>, Meta, usize, [std::time::Duration; 3]),
}

fn try_version(file: &Path, key: [u64; 2], path: &str, rows: &str, folders: &[String]) -> Tried {
    use std::io::Read;
    let t0 = std::time::Instant::now();
    let Ok(mut f) = std::fs::File::open(file) else { return Tried::Other("gone".into()) };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0) as usize;
    let mut head = [0u8; HEADER];
    if f.read_exact(&mut head).is_err() || &head[..8] != MAGIC {
        return Tried::Broken("not a scene".into());
    }
    let u64_at = |k: usize| u64::from_le_bytes(head[k..k + 8].try_into().unwrap());
    if u32::from_le_bytes(head[8..12].try_into().unwrap()) != FORMAT || Some(u64_at(12)) != build_id() || u64_at(20) != key[0] || u64_at(28) != key[1] {
        return Tried::Broken("another program or key".into());
    }
    let (meta_len, scene_len, meta_sum, scene_sum) = (u64_at(36) as usize, u64_at(44) as usize, u64_at(52), u64_at(60));
    if HEADER.checked_add(meta_len).and_then(|m| m.checked_add(scene_len)) != Some(size) {
        return Tried::Broken("cut short".into());
    }
    let mut meta = vec![0u8; meta_len];
    if f.read_exact(&mut meta).is_err() || quick_hash(key[0], &meta) != meta_sum {
        return Tried::Broken("its checksum is not right".into());
    }
    let meta: Meta = match crate::scene_disk::apart(folders, || crate::scene_disk::from_bytes(&meta)).0 {
        Ok(m) => m,
        Err(e) => return Tried::Broken(e.0),
    };
    if meta.path != path || meta.rows != rows {
        return Tried::Broken("another scene".into());
    }
    if let Some(i) = meta.noted.inputs.iter().find(|i| !i.same_now()) {
        return Tried::Other(format!("{i:?} is not what it was"));
    }
    let t_inputs = t0.elapsed();
    let mut body = vec![0u8; scene_len];
    if f.read_exact(&mut body).is_err() || quick_hash(key[0], &body) != scene_sum {
        return Tried::Broken("its checksum is not right".into());
    }
    let t_read = t0.elapsed();
    // (Profiling only: the scene read that many times more, and let go.)
    if let Some(n) = std::env::var("PLEAMAR_SCENE_CACHE_BENCH").ok().and_then(|v| v.parse::<usize>().ok()) {
        for _ in 0..n {
            let t = std::time::Instant::now();
            let (s, _): (Result<Body, _>, _) = crate::scene_disk::apart(folders, || crate::scene_disk::from_bytes(&body));
            let t1 = t.elapsed();
            drop(s);
            println!("cache  · bench: read in {:.0} ms, let go in {:.0} ms", t1.as_secs_f64() * 1e3, (t.elapsed() - t1).as_secs_f64() * 1e3);
        }
    }
    match crate::scene_disk::apart(folders, || crate::scene_disk::from_bytes::<Body>(&body)).0 {
        Ok(s) => Tried::Hit(Box::new(s), meta, size, [t_inputs, t_read - t_inputs, t0.elapsed() - t_read]),
        Err(e) => Tried::Broken(e.0),
    }
}

/// A scene of `path` kept on disk whose inputs say the same now, with the rows asked for now:
/// the scene (its `origin` set), and the files to watch. Says again what its reading said.
pub fn load(path: &str) -> Option<(Scene, Vec<PathBuf>)> {
    let dir = dir()?;
    let t0 = std::time::Instant::now();
    let rows = crate::language::rows::asked(path);
    let folders = folders(path);
    for (key, (_, file)) in keys(path, &rows, &folders).into_iter().flat_map(|k| versions(dir, k).into_iter().map(move |v| (k, v))) {
        match try_version(&file, key, path, &rows, &folders) {
            Tried::Other(why) => {
                if log() {
                    println!("cache  · {path}: not {}: {why}", file.display());
                }
            }
            Tried::Broken(why) => {
                if log() {
                    println!("cache  · {}: let go ({why})", file.display());
                }
                let _ = std::fs::remove_file(&file);
            }
            Tried::Hit(scene, meta, size, [t_inputs, t_file, t_scene]) => {
                // Read: it is the newest (the oldest go first when there are too many).
                if let Ok(f) = std::fs::File::options().write(true).open(&file) {
                    let _ = f.set_modified(std::time::SystemTime::now());
                }
                let Meta { noted, files, .. } = meta;
                noted.say_again();
                for m in &noted.said {
                    eprintln!("{m}");
                }
                if log() {
                    println!(
                        "cache  · {path}: read from {} ({:.1} MB) in {:.0} ms (header and its {} inputs {:.0} ms, the file {:.0} ms, the scene {:.0} ms)",
                        file.display(),
                        size as f64 / 1048576.0,
                        t0.elapsed().as_secs_f64() * 1e3,
                        noted.inputs.len(),
                        t_inputs.as_secs_f64() * 1e3,
                        t_file.as_secs_f64() * 1e3,
                        t_scene.as_secs_f64() * 1e3
                    );
                }
                *PACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = t0.elapsed().as_nanos() as f64 / size.max(1) as f64;
                let (mut scene, prepared) = *scene;
                scene.origin = Some(Box::new(Origin { path: path.to_owned(), rows, noted, files: files.clone(), prepared }));
                return Some((scene, files));
            }
        }
    }
    None
}

/// Whether a reading of `path` asked to make what `rows::asked` says now is kept on disk (some
/// version of it: whether its files still say the same is seen when it is read).
pub fn kept_on_disk(path: &str) -> bool {
    let Some(dir) = dir() else { return false };
    let folders = folders(path);
    keys(path, &crate::language::rows::asked(path), &folders).into_iter().any(|k| !versions(dir, k).is_empty())
}

/// What a byte of a scene's file took to become the scene, the last time one was read back, in
/// nanoseconds (0: none was yet).
static PACE: std::sync::Mutex<f64> = std::sync::Mutex::new(0.0);

/// How long the scene of this origin would take to come back from the disk, at the pace of the
/// last one read back: `None` if it is not there, or none was read yet to know.
pub fn would_take(o: &Origin) -> Option<std::time::Duration> {
    let pace = *PACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = dir()?;
    if pace == 0.0 {
        return None;
    }
    let folders = folders(&o.path);
    let meta = Meta { path: o.path.clone(), rows: o.rows.clone(), noted: o.noted.clone(), files: o.files.clone() };
    let meta = crate::scene_disk::apart(&folders, || crate::scene_disk::to_bytes(&meta)).0.ok()?;
    let size = keys(&o.path, &o.rows, &folders).into_iter().find_map(|key| std::fs::metadata(file_for(dir, key, quick_hash(key[1], &meta))).ok())?.len();
    Some(std::time::Duration::from_nanos((size as f64 * pace) as u64))
}

/// Keeps a scene just compiled of `path`, asked to make `rows` (what `rows::asked` said before it
/// was read: one that asked for more while it was read is not kept), with what its reading noted.
/// The bytes are made here; the file is written on a thread of its own.
pub fn store(path: &str, rows_before: &str, scene: &Scene, prepared: Option<&Prepared>, noted: &Noted, files: &[PathBuf]) {
    let Some(dir) = dir() else { return };
    if crate::language::rows::asked(path) != rows_before {
        return;
    }
    let t0 = std::time::Instant::now();
    let folders = folders(path);
    let meta = Meta { path: path.to_owned(), rows: rows_before.to_owned(), noted: noted.clone(), files: files.to_vec() };
    let ((meta, body), unmarked) = crate::scene_disk::apart(&folders, || (crate::scene_disk::to_bytes(&meta), crate::scene_disk::to_bytes(&(scene, prepared))));
    let (meta, body) = match (meta, body) {
        (Ok(m), Ok(b)) if unmarked => (m, b),
        (Err(e), _) | (_, Err(e)) => {
            if log() {
                println!("cache  · {path}: not kept ({e})");
            }
            return;
        }
        _ => {
            if log() {
                println!("cache  · {path}: not kept (a text of it holds the mark its folder would be written as)");
            }
            return;
        }
    };
    // Apart from its folder, unless its bytes still name it.
    let apart = !folders.is_empty() && !names_a_folder(&meta, &folders) && !names_a_folder(&body, &folders);
    let Some(key) = key(path, rows_before, apart, &folders) else { return };
    let t_bytes = t0.elapsed();
    // `PLEAMAR_SCENE_CACHE_VERIFY`: the bytes read back and written again have to be the same
    // bytes (every field, every node shared as it was), or the scene is not kept.
    if std::env::var_os("PLEAMAR_SCENE_CACHE_VERIFY").is_some() {
        let again = crate::scene_disk::apart(&folders, || crate::scene_disk::from_bytes::<Body>(&body).and_then(|(s, p)| crate::scene_disk::to_bytes(&(&s, p.as_ref())))).0;
        match again {
            Ok(a) if a == body => println!("cache  · {path}: verified: read back, it writes the same {} bytes", a.len()),
            Ok(a) => {
                println!("cache  · {path}: NOT VERIFIED: read back, it writes {} bytes, not the same {} (first different at {:?})", a.len(), body.len(), a.iter().zip(&body).position(|(x, y)| x != y));
                return;
            }
            Err(e) => {
                println!("cache  · {path}: NOT VERIFIED: it does not read back ({e})");
                return;
            }
        }
    }
    let dir = dir.to_owned();
    let path = path.to_owned();
    let spawned = std::thread::Builder::new().name("scene cache".into()).spawn(move || {
        // The header, then the two parts as they are: copied into one buffer first, the scene's
        // bytes were in memory twice while it was written (a reload's highest moment).
        let mut head = Vec::with_capacity(HEADER);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&FORMAT.to_le_bytes());
        head.extend_from_slice(&build_id().unwrap_or(0).to_le_bytes());
        head.extend_from_slice(&key[0].to_le_bytes());
        head.extend_from_slice(&key[1].to_le_bytes());
        head.extend_from_slice(&(meta.len() as u64).to_le_bytes());
        head.extend_from_slice(&(body.len() as u64).to_le_bytes());
        head.extend_from_slice(&quick_hash(key[0], &meta).to_le_bytes());
        head.extend_from_slice(&quick_hash(key[0], &body).to_le_bytes());
        let size = head.len() + meta.len() + body.len();
        let version = quick_hash(key[1], &meta);
        let file = file_for(&dir, key, version);
        let part = dir.join(format!(".{}-{version:016x}.{}.{:?}.part", key_name(key), std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
        let written = std::fs::create_dir_all(&dir)
            .and_then(|_| {
                use std::io::Write;
                let mut f = std::fs::File::create(&part)?;
                f.write_all(&head)?;
                f.write_all(&meta)?;
                f.write_all(&body)
            })
            .and_then(|_| std::fs::rename(&part, &file));
        drop((meta, body));
        match written {
            Ok(()) => {
                if log() {
                    let by = if apart { "apart from its folder" } else { "by its folder" };
                    println!("cache  · {path}: kept in {} ({:.1} MB, {by}; made in {:.0} ms, written in {:.0} ms)", file.display(), size as f64 / 1048576.0, t_bytes.as_secs_f64() * 1e3, (t0.elapsed() - t_bytes).as_secs_f64() * 1e3);
                }
                for (_, old) in versions(&dir, key).into_iter().skip(VERSIONS) {
                    let _ = std::fs::remove_file(old);
                }
                evict(&dir, &file);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                if log() {
                    println!("cache  · {path}: could not be kept: {e}");
                }
            }
        }
    });
    if let Ok(h) = spawned {
        PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(h);
    }
}

/// The scenes being written.
static PENDING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(Vec::new());

/// Waits for the scenes being written: for whoever ends the process right after (`--check`).
pub fn flush() {
    let pending = std::mem::take(&mut *PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for h in pending {
        let _ = h.join();
    }
}

/// Past the cap, the scenes read longest ago go (never `keep`, the one just written); so do
/// parts left by a process that ended while writing one, an hour later.
fn evict(dir: &Path, keep: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut kept: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let now = std::time::SystemTime::now();
    for e in read.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        let at = m.modified().unwrap_or(std::time::UNIX_EPOCH);
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".part") {
            if now.duration_since(at).is_ok_and(|d| d.as_secs() > 3600) {
                let _ = std::fs::remove_file(&p);
            }
        } else if name.ends_with(".scene") {
            kept.push((at, m.len(), p));
        }
    }
    let mut total: u64 = kept.iter().map(|k| k.1).sum();
    let cap = cap_bytes();
    kept.sort();
    for (_, len, p) in kept {
        if total <= cap {
            break;
        }
        if p != keep && std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}
