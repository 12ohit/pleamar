//! What a reading of a scene took from the disk: every file it read, by what it said when it
//! was read, and every place it looked at to see whether something was there. A scene read
//! again whose inputs all say the same is the same scene (`scenes::from_file` keeps the last
//! ones and gives them back instead of compiling them again: a theme swapped back and forth).
//!
//! What each file *said when read* is noted, not what it says afterwards: a file written while
//! the scene was being read must not leave the old scene filed under the new words.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// One thing a reading took from the disk.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Input {
    /// A file read, and a hash of what it said (`None`: it could not be read).
    Read(PathBuf, Option<u64>),
    /// A place looked at: whether it was a file (or a folder, as asked) then.
    Looked(PathBuf, bool, bool),
    /// A path made whole (`canonicalize`): where it led (`None`: nowhere). A link pointed
    /// somewhere else leads the reading to other files.
    Resolved(PathBuf, Option<PathBuf>),
    /// A big file only opened (a font: its first bytes are looked at, the render reads the rest):
    /// its length and when it was written, which change when it is written again.
    Stat(PathBuf, Option<(u64, u128)>),
}

/// `PLEAMAR_READ_FROM=AT:FROM` (`;` on Windows): what is under the folder AT is read from FROM, and
/// noted, and kept on the disk, as read at AT. A program that is about to put a folder in another's
/// place has its scene compiled before (`--check AT/app.plm`): once there, the window reads it back.
fn read_from() -> Option<&'static Elsewhere> {
    static E: std::sync::OnceLock<Option<Elsewhere>> = std::sync::OnceLock::new();
    E.get_or_init(|| {
        let v = std::env::var_os("PLEAMAR_READ_FROM")?;
        let mut two = std::env::split_paths(&v);
        let (at, from) = (two.next()?, two.next()?);
        Some(Elsewhere { whole_at: at.canonicalize().unwrap_or_else(|_| at.clone()), whole_from: from.canonicalize().ok()?, at, from })
    })
    .as_ref()
}

struct Elsewhere {
    at: PathBuf,
    from: PathBuf,
    whole_at: PathBuf,
    whole_from: PathBuf,
}

impl Elsewhere {
    /// Where `p` is read.
    fn real(&self, p: &Path) -> Option<PathBuf> {
        p.strip_prefix(&self.at).or_else(|_| p.strip_prefix(&self.whole_at)).ok().map(|rest| self.from.join(rest))
    }

    /// `p`, made whole, as the one who reads it knows it.
    fn whole(&self, p: &Path) -> std::io::Result<PathBuf> {
        let r = self.real(p).unwrap_or_else(|| p.to_owned()).canonicalize()?;
        Ok(match r.strip_prefix(&self.whole_from) {
            Ok(rest) => self.whole_at.join(rest),
            Err(_) => r,
        })
    }
}

/// Where `path` is read (`read_from`): itself, but for a scene read as if it were in another place.
pub fn real(path: &Path) -> std::borrow::Cow<'_, Path> {
    match read_from().and_then(|e| e.real(path)) {
        Some(p) => std::borrow::Cow::Owned(p),
        None => std::borrow::Cow::Borrowed(path),
    }
}

/// `path` made whole as a reading makes it (`PLEAMAR_READ_FROM` too), not noted.
pub fn made_whole(path: &Path) -> std::io::Result<PathBuf> {
    whole(path)
}

fn whole(path: &Path) -> std::io::Result<PathBuf> {
    match read_from() {
        Some(e) => e.whole(path),
        None => path.canonicalize(),
    }
}

/// A file's length and when it was written (`Input::Stat`).
fn stat(p: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(real(p)).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some((m.len(), at))
}

impl Input {
    /// Whether it says the same now.
    pub fn same_now(&self) -> bool {
        match self {
            Input::Read(p, h) => std::fs::read(real(p)).ok().map(|b| hash(&b)) == *h,
            Input::Looked(p, dir, was) => (if *dir { real(p).is_dir() } else { real(p).is_file() }) == *was,
            Input::Resolved(p, to) => whole(p).ok() == *to,
            Input::Stat(p, was) => stat(p) == *was,
        }
    }
}

/// What a reading noted: what it took from the disk, and what it left said outside the scene
/// (the pictures a live image may name, the scene's folder: `text::name_scene_picture`), which a
/// scene given back instead of read says again.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Noted {
    pub inputs: Vec<Input>,
    pub pictures: Vec<(String, PathBuf)>,
    pub folder: Option<PathBuf>,
    /// What the reading said about the scene as it read it (notes, a figure's warnings, texts
    /// without a translation): said again when the scene comes from the disk (`scene_cache`).
    pub said: Vec<String>,
}

impl Noted {
    /// Whether every input says the same now.
    pub fn same_now(&self) -> bool {
        self.inputs.iter().all(Input::same_now)
    }

    /// What the reading left said, said again.
    pub fn say_again(&self) {
        if let Some(d) = &self.folder {
            crate::text::set_scene_folder(d.clone());
        }
        for (name, path) in &self.pictures {
            crate::text::name_scene_picture(name, path.clone());
        }
    }
}

/// Where a scene was read from: its path, the rows it was asked to make (`rows::asked`), what
/// the reading noted, and the files to watch for it.
#[derive(Debug)]
pub struct Origin {
    pub path: String,
    pub rows: String,
    pub noted: Noted,
    pub files: Vec<PathBuf>,
    /// What the render works out of it before it arrives (`render::prepare_readers`), put in
    /// place again when it is given back.
    pub prepared: Option<crate::render::Prepared>,
}

thread_local! {
    static NOTED: RefCell<Option<Noted>> = const { RefCell::new(None) };
}

/// Runs `read` noting what it takes from the disk, on this thread.
pub fn noting<T>(read: impl FnOnce() -> T) -> (T, Noted) {
    let outer = NOTED.with(|n| n.borrow_mut().replace(Noted::default()));
    let r = read();
    let noted = NOTED.with(|n| std::mem::replace(&mut *n.borrow_mut(), outer)).unwrap_or_default();
    (r, noted)
}

fn note(i: Input) {
    NOTED.with(|n| {
        if let Some(v) = n.borrow_mut().as_mut()
            && !v.inputs.contains(&i)
        {
            v.inputs.push(i);
        }
    });
}

/// Carry a separately cached reading's dependencies into the outer scene's cache entry.
pub(crate) fn note_inputs(inputs: Vec<Input>) {
    for input in inputs {
        note(input);
    }
}

/// `text::set_scene_folder`, noted.
pub fn scene_folder(dir: PathBuf) {
    NOTED.with(|n| {
        if let Some(v) = n.borrow_mut().as_mut() {
            v.folder = Some(dir.clone());
        }
    });
    crate::text::set_scene_folder(dir);
}

/// `text::name_scene_picture`, noted.
pub fn scene_picture(name: &str, path: PathBuf) {
    NOTED.with(|n| {
        if let Some(v) = n.borrow_mut().as_mut() {
            v.pictures.push((name.to_owned(), path.clone()));
        }
    });
    crate::text::name_scene_picture(name, path);
}

pub fn hash(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

/// A note about the scene, said (on stderr) and noted with the reading (`Noted::said`).
pub fn said(m: String) {
    eprintln!("{m}");
    NOTED.with(|n| {
        if let Some(v) = n.borrow_mut().as_mut() {
            v.said.push(m);
        }
    });
}

/// `Path::canonicalize`, noted.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let r = whole(path);
    note(Input::Resolved(path.to_owned(), r.as_ref().ok().cloned()));
    r
}

/// A file only opened, noted by its length and date (`Input::Stat`).
pub fn opened(path: &Path) {
    note(Input::Stat(path.to_owned(), stat(path)));
}

/// `std::fs::read`, noted.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let r = std::fs::read(real(path));
    note(Input::Read(path.to_owned(), r.as_ref().ok().map(|b| hash(b))));
    r
}

/// `std::fs::read_to_string`, noted.
pub fn read_to_string(path: &Path) -> std::io::Result<String> {
    let r = std::fs::read(real(path));
    note(Input::Read(path.to_owned(), r.as_ref().ok().map(|b| hash(b))));
    String::from_utf8(r?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// `Path::is_file`, noted.
pub fn is_file(path: &Path) -> bool {
    let r = real(path).is_file();
    note(Input::Looked(path.to_owned(), false, r));
    r
}

/// `Path::is_dir`, noted.
pub fn is_dir(path: &Path) -> bool {
    let r = real(path).is_dir();
    note(Input::Looked(path.to_owned(), true, r));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_read_as_if_in_its_place() {
        let dir = std::env::temp_dir().join(format!("pleamar-elsewhere-{}", std::process::id()));
        for d in ["app/sub", "next/sub", "other"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join("next/sub/a.plm"), "new").unwrap();
        std::fs::write(dir.join("other/b.plm"), "b").unwrap();
        let e = Elsewhere { at: dir.join("app"), from: dir.join("next"), whole_at: dir.join("app"), whole_from: dir.join("next") };
        assert_eq!(e.real(&dir.join("app/sub/a.plm")), Some(dir.join("next/sub/a.plm")));
        assert_eq!(e.real(&dir.join("other/b.plm")), None);
        assert_eq!(e.whole(&dir.join("app/sub/../sub/a.plm")).unwrap(), dir.join("app/sub/a.plm"));
        assert_eq!(e.whole(&dir.join("other/b.plm")).unwrap(), dir.join("other/b.plm"));
        assert!(e.whole(&dir.join("app/absent.plm")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_noted_as_it_was_read() {
        let dir = std::env::temp_dir().join(format!("pleamar-inputs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.plm");
        std::fs::write(&f, "one").unwrap();
        let (_, noted) = noting(|| {
            let _ = read_to_string(&f);
            is_file(&dir.join("absent.luau"))
        });
        assert_eq!(noted.inputs.len(), 2);
        assert!(noted.same_now());
        std::fs::write(&f, "two").unwrap();
        assert!(!noted.inputs[0].same_now(), "what it says now is not what was read");
        std::fs::write(&f, "one").unwrap();
        assert!(noted.same_now(), "written back as it was");
        std::fs::write(dir.join("absent.luau"), "").unwrap();
        assert!(!noted.inputs[1].same_now(), "something where nothing was");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
