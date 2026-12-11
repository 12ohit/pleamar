//! The files a unit is made of, read the way a compilation reads them (`Reader`): the unit's own
//! file first, then every file it brings in —what it `import`s, transitively, and any `include`—,
//! each once, in the order read. Its key (`units::key_for`) is made of their bytes.

use super::{Reader, inputs};
use std::path::{Path, PathBuf};

/// Each file of the unit at `path` with its text, the unit's first; or why it cannot be read
/// (a file missing, or one that does not parse far enough to know what it imports).
pub(crate) fn unit_files(path: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut l = Reader::default();
    let main = inputs::canonical(path).unwrap_or_else(|_| path.to_owned());
    l.open_stack.push(main.clone());
    let read = (|| {
        let mut entries = l.open(path)?;
        l.files[0].0 = main.clone();
        l.resolve_includes(&main, &mut entries)?;
        let hoisted = std::mem::take(&mut l.hoisted);
        entries.splice(0..0, hoisted);
        let mut brought = Vec::new();
        l.resolve_imports(&main, entries, &mut brought)?;
        Ok(())
    })();
    match read {
        // `pleamar:ui` and the like come inside the program: their text is read from it (`open`).
        Ok(()) => Ok(l.files),
        Err(e) => {
            let e: super::CompileError = e;
            Err(e.with_source(&l.files))
        }
    }
}
