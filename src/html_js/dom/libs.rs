//! The libraries pleamar brings, the CDN addresses that mean them, and the bytecode cache of scripts.
//!
//! A page that says `<script src="https://cdn.jsdelivr.net/npm/chart.js"></script>` gets the copy inside pleamar:
//! no network, no permission to ask for, the same on every machine. Only the address of a library that is brought
//! is answered this way (Chart.js 4.x UMD today, MIT, `libs/LICENSE-chartjs.md`); any other address is as it was.
//!
//! Parsing a big script is most of what loading a library costs (Chart.js: 28 ms from the text, 5 ms from
//! bytecode). A script of the size of a library is compiled once and its bytecode kept in
//! `$XDG_CACHE_HOME/pleamar/html-bytecode` (or `~/.cache/…`), by what the text is and the engine that wrote it:
//! the second view of the same page does not parse it again. `PLEAMAR_HTML_BYTECODE=0` turns the cache off.
//! The engine's bytecode is not portable between versions: a file it cannot read is made again.

use rquickjs::{Ctx, Value, qjs};
use std::path::PathBuf;

/// Chart.js, the version in `libs/chart.umd.js`.
const CHART: &str = include_str!("../libs/chart.umd.js");
pub const CHART_VERSION: &str = "4.6.3";

/// The scripts of at least this many bytes are compiled once and read back.
const CACHE_FROM: usize = 32 << 10;
/// Tells the cache files of one engine from another's: the version of pleamar and of QuickJS bindings it was built with.
const ENGINE: &str = concat!("pleamar-", env!("CARGO_PKG_VERSION"), "-rquickjs-0.15");

/// The text of a library a `src` address means, if it is one pleamar brings.
pub fn bundled(src: &str) -> Option<&'static str> {
    chart_url(src).then_some(CHART)
}

/// Is `src` an address of Chart.js 4.x UMD on one of the CDNs a page names it by?
fn chart_url(src: &str) -> bool {
    let rest = match src.strip_prefix("https://").or_else(|| src.strip_prefix("http://")).or_else(|| src.strip_prefix("//")) {
        Some(r) => r,
        None => return false,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.trim_matches('/');
    let (pkg, file) = match host {
        "cdn.jsdelivr.net" | "fastly.jsdelivr.net" | "gcore.jsdelivr.net" => match path.strip_prefix("npm/") {
            Some(p) => split_pkg(p),
            None => return false,
        },
        "unpkg.com" => split_pkg(path),
        "cdnjs.cloudflare.com" => {
            // /ajax/libs/Chart.js/4.4.1/chart.umd.min.js
            let Some(p) = path.strip_prefix("ajax/libs/Chart.js/") else { return false };
            let (v, f) = p.split_once('/').unwrap_or((p, ""));
            return version_ok(v) && !f.is_empty() && chart_file(f.strip_prefix("dist/").unwrap_or(f));
        }
        _ => return false,
    };
    let Some((name, ver)) = pkg else { return false };
    name == "chart.js" && version_ok(ver) && (file.is_empty() || chart_file(file.strip_prefix("dist/").unwrap_or(file)))
}

/// `chart.js@4.4.0/dist/chart.umd.js` → (("chart.js", "4.4.0"), "dist/chart.umd.js").
fn split_pkg(p: &str) -> (Option<(&str, &str)>, &str) {
    let (head, file) = if let Some(rest) = p.strip_prefix('@') {
        // A scoped package (`@kurkle/color`) is not Chart.js.
        let _ = rest;
        return (None, "");
    } else {
        p.split_once('/').unwrap_or((p, ""))
    };
    let (name, ver) = head.split_once('@').unwrap_or((head, ""));
    (Some((name, ver)), file)
}

/// The versions of Chart.js whose UMD is the one inside: unnamed, `latest`, any 4.x or a range of the 4s.
fn version_ok(v: &str) -> bool {
    v.is_empty() || v == "latest" || v.trim_start_matches(['^', '~', 'v', '=']).starts_with("4")
}

fn chart_file(f: &str) -> bool {
    matches!(f, "chart.js" | "chart.min.js" | "chart.umd.js" | "chart.umd.min.js" | "Chart.js" | "Chart.min.js" | "Chart.umd.js" | "Chart.umd.min.js")
}

// ---------------------------------------------------------------------------------------------------------------
// Bytecode

fn fnv64(b: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn cache_dir() -> Option<PathBuf> {
    if std::env::var("PLEAMAR_HTML_BYTECODE").is_ok_and(|v| v == "0") {
        return None;
    }
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("pleamar").join("html-bytecode"))
}

fn cache_file(name: &str, code: &str, strip: bool) -> Option<PathBuf> {
    let key = fnv64(code.as_bytes()) ^ fnv64(name.as_bytes()).rotate_left(17) ^ fnv64(ENGINE.as_bytes()).rotate_left(31);
    Some(cache_dir()?.join(format!("{key:016x}-{}{}.qjsbc", code.len(), if strip { "s" } else { "" })))
}

/// The bytecode of `code` as the engine writes it (`strip`: without line numbers, a third of the size).
fn compile(ctx: &Ctx<'_>, name: &str, code: &str, strip: bool) -> Option<Result<Vec<u8>, ()>> {
    let cname = std::ffi::CString::new(name).ok()?;
    let ccode = std::ffi::CString::new(code).ok()?;
    // SAFETY: plain calls of QuickJS on a live context; the compiled value is owned by `Value` and freed with it,
    // and the buffer `JS_WriteObject` returns is copied and freed with the engine's allocator.
    unsafe {
        let c = ctx.as_raw().as_ptr();
        let v = qjs::JS_Eval(c, ccode.as_ptr(), code.len() as _, cname.as_ptr(), (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32);
        if is_exception(v) {
            // A mistake of syntax: the exception stays pending for whoever asked.
            return Some(Err(()));
        }
        let val = Value::from_raw(ctx.clone(), v);
        let mut size: usize = 0;
        let buf = qjs::JS_WriteObject(c, &mut size as *mut usize as *mut _, val.as_raw(), (qjs::JS_WRITE_OBJ_BYTECODE | if strip { qjs::JS_WRITE_OBJ_STRIP_DEBUG } else { 0 }) as i32);
        if buf.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(buf as *const u8, size).to_vec();
        qjs::js_free(c, buf as *mut _);
        Some(Ok(out))
    }
}

/// QuickJS's «an exception is pending» result (`rquickjs::Type::Exception` is an `Error` object, not this).
fn is_exception(v: qjs::JSValue) -> bool {
    // SAFETY: reads the tag of a value.
    unsafe { qjs::JS_VALUE_GET_NORM_TAG(v) == qjs::JS_TAG_EXCEPTION }
}

/// Run bytecode as a global script. `Ok(None)` if the engine would not read it (another version, damaged).
fn run_bytecode(ctx: &Ctx<'_>, bc: &[u8]) -> Option<rquickjs::Result<()>> {
    // SAFETY: as in `compile`; `JS_EvalFunction` takes the reference it is given, so one more is made for it.
    unsafe {
        let c = ctx.as_raw().as_ptr();
        let f = qjs::JS_ReadObject(c, bc.as_ptr() as *const _, bc.len() as _, qjs::JS_READ_OBJ_BYTECODE as i32);
        if is_exception(f) {
            // Not bytecode this engine reads: the exception it raised is not the page's.
            let _ = ctx.catch();
            return None;
        }
        // `JS_EvalFunction` takes the reference it is given and frees it.
        let r = qjs::JS_EvalFunction(c, f);
        if is_exception(r) {
            return Some(Err(rquickjs::Error::Exception));
        }
        qjs::JS_FreeValue(c, r);
        Some(Ok(()))
    }
}

fn read_cached(path: &PathBuf) -> Option<Vec<u8>> {
    let b = std::fs::read(path).ok()?;
    // 8 bytes of checksum, then the bytecode: a file cut short while it was written is not used.
    let (sum, bc) = b.split_at_checked(8)?;
    (u64::from_le_bytes(sum.try_into().ok()?) == fnv64(bc)).then(|| bc.to_vec())
}

fn write_cached(path: &PathBuf, bc: &[u8]) {
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let mut out = fnv64(bc).to_le_bytes().to_vec();
    out.extend_from_slice(bc);
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, &out).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// What the cache did for the last script this thread ran: tests and the measure read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cached {
    /// Too small to be worth it, or the cache is off.
    Not,
    /// Read from the cache: nothing was parsed.
    Hit,
    /// Parsed, and the bytecode kept for next time.
    Made,
}

thread_local! {
    static LAST: std::cell::Cell<Cached> = const { std::cell::Cell::new(Cached::Not) };
}

pub fn last_cache_use() -> Cached {
    LAST.with(|l| l.get())
}

/// Run a classic script. A script of the size of a library goes through the bytecode cache; `bundled_lib` ones are kept
/// without line numbers (the page can't change them, and the heap is a third smaller).
pub fn eval_script(ctx: &Ctx<'_>, name: &str, code: &str, bundled_lib: bool) -> rquickjs::Result<()> {
    LAST.with(|l| l.set(Cached::Not));
    if code.len() >= CACHE_FROM && let Some(path) = cache_file(name, code, bundled_lib) {
        if let Some(bc) = read_cached(&path) && let Some(r) = run_bytecode(ctx, &bc) {
            LAST.with(|l| l.set(Cached::Hit));
            return r;
        }
        match compile(ctx, name, code, bundled_lib) {
            Some(Err(())) => return Err(rquickjs::Error::Exception),
            Some(Ok(bc)) => {
                write_cached(&path, &bc);
                LAST.with(|l| l.set(Cached::Made));
                if let Some(r) = run_bytecode(ctx, &bc) {
                    return r;
                }
            }
            None => {}
        }
    }
    let mut o = rquickjs::context::EvalOptions::default();
    o.strict = false;
    o.filename = Some(name.to_owned());
    ctx.eval_with_options::<(), _>(code, o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_addresses_of_chart_js_are_the_one_inside() {
        for u in [
            "https://cdn.jsdelivr.net/npm/chart.js",
            "https://cdn.jsdelivr.net/npm/chart.js@4",
            "https://cdn.jsdelivr.net/npm/chart.js@4.4.0/dist/chart.umd.js",
            "https://cdn.jsdelivr.net/npm/chart.js@^4.0.0/dist/chart.umd.min.js",
            "https://cdn.jsdelivr.net/npm/chart.js@latest/dist/chart.umd.js?x=1",
            "https://unpkg.com/chart.js",
            "https://unpkg.com/chart.js@4.2.1/dist/chart.umd.js",
            "https://cdnjs.cloudflare.com/ajax/libs/Chart.js/4.4.1/chart.umd.min.js",
            "https://cdnjs.cloudflare.com/ajax/libs/Chart.js/4.3.0/chart.min.js",
            "//cdn.jsdelivr.net/npm/chart.js/dist/chart.umd.js",
        ] {
            assert!(bundled(u).is_some(), "{u}");
        }
        for u in [
            "https://cdn.jsdelivr.net/npm/chart.js@2.9.4/dist/Chart.min.js",
            "https://cdn.jsdelivr.net/npm/chart.js@3.9.1",
            "https://cdn.jsdelivr.net/npm/d3@7",
            "https://cdn.jsdelivr.net/npm/chartjs-plugin-datalabels",
            "https://cdn.jsdelivr.net/npm/chart.js/auto/auto.js",
            "https://example.com/npm/chart.js",
            "https://cdnjs.cloudflare.com/ajax/libs/Chart.js/2.9.4/Chart.min.js",
            "chart.js",
            "app.js",
        ] {
            assert!(bundled(u).is_none(), "{u}");
        }
    }

    #[test]
    fn the_bundled_chart_js_says_its_version() {
        assert!(CHART.contains(&format!("Chart.js v{CHART_VERSION}")));
    }
}
