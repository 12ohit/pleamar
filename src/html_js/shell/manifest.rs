//! A shell written only in HTML: `pleamar --html FILE.html`. The page says where it goes and what it asks for in its own
//! `<meta>` tags, and pleamar writes the scene they mean (the same six lines a person would write in a `.plm`) and runs it:
//! there are not two worlds, `pleamar --html FILE --print-scene` shows the scene to carry on from there when a native
//! glass behind it or a `.plm` panel beside it is wanted.
//!
//! ```html
//! <meta name="pleamar-surface" content="size: 320, full; anchor: left; level: top; reserve: 320; screens: each">
//! <meta name="pleamar-permissions" content='services: "audio", "audio.volume", "workspaces", "workspaces.focus"; run: "date"'>
//! <meta name="pleamar-hosts" content="api.example.com">
//! <meta name="pleamar-view" content="transparent">
//! ```
//!
//! The `content` of the first two is the SAME syntax the `.plm` blocks have (`surface { … }`, `permissions { … }`), read by
//! the same compiler with the same mistakes. `pleamar:surface` (a colon) is the same name. Opening the file is deciding,
//! as opening a `.plm` is: what it asks is printed at start (with a ⚠ on what captures the person or reaches any host) and
//! `pleamar --permissions FILE.html` says it without running anything.

use crate::scene::Permissions;
use std::path::{Path, PathBuf};

/// What the page's tags say.
#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub name: String,
    pub html: PathBuf,
    /// The text of `surface { … }`, as written (empty: the defaults).
    pub surface: String,
    /// What the page asks for, read from its tags.
    pub permissions: Permissions,
    /// The text of `permissions { … }` that says it.
    pub permissions_text: String,
    /// `transparent`, if the view says so.
    pub transparent: bool,
    /// The tags that were not understood, said once.
    pub notes: Vec<String>,
    /// Whether the page has any `pleamar-…` tag at all: a page with none is a plain document, not a shell.
    pub declared: bool,
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#34;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The `<meta name=… content=…>` tags of a document, in order: (name, content).
pub fn meta_tags(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<meta") {
        let start = at + i;
        let after = lower.as_bytes().get(start + 5).copied().unwrap_or(b' ');
        let Some(end) = lower[start..].find('>') else { break };
        let tag = &html[start..start + end];
        at = start + end + 1;
        if !(after as char).is_ascii_whitespace() {
            continue;
        }
        let (mut name, mut content) = (None, None);
        for (k, v) in attributes(&tag[5..]) {
            match k.as_str() {
                "name" => name = Some(unescape(&v)),
                "content" => content = Some(unescape(&v)),
                _ => {}
            }
        }
        if let (Some(n), Some(c)) = (name, content) {
            out.push((n, c));
        }
    }
    out
}

/// `a="1" b='2' c=3 d`: its attributes.
fn attributes(s: &str) -> Vec<(String, String)> {
    let b: Vec<char> = s.chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        while i < b.len() && (b[i].is_whitespace() || b[i] == '/') {
            i += 1;
        }
        let k0 = i;
        while i < b.len() && !b[i].is_whitespace() && b[i] != '=' && b[i] != '/' {
            i += 1;
        }
        let key: String = b[k0..i].iter().collect::<String>().to_ascii_lowercase();
        if key.is_empty() {
            i += 1;
            continue;
        }
        while i < b.len() && b[i].is_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == '=' {
            i += 1;
            while i < b.len() && b[i].is_whitespace() {
                i += 1;
            }
            let val: String;
            if i < b.len() && (b[i] == '"' || b[i] == '\'') {
                let q = b[i];
                i += 1;
                let v0 = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                val = b[v0..i].iter().collect();
                i += 1;
            } else {
                let v0 = i;
                while i < b.len() && !b[i].is_whitespace() {
                    i += 1;
                }
                val = b[v0..i].iter().collect();
            }
            out.push((key, val));
        } else {
            out.push((key, String::new()));
        }
    }
    out
}

/// `services: "audio", "audio.*"; run: "date"; hosts: "a.example"` as the lists of a `permissions { }`.
fn read_permissions(text: &str, into: &mut Permissions) -> Result<(), String> {
    for part in split_outside_quotes(text, ';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((key, rest)) = part.split_once(':') else { return Err(format!("pleamar-permissions: «{part}» is not `key: \"value\", …`")) };
        let words = split_outside_quotes(rest, ',')
            .into_iter()
            .map(|w| w.trim().to_owned())
            .filter(|w| !w.is_empty())
            .map(|w| w.strip_prefix('"').and_then(|w| w.strip_suffix('"')).map(str::to_owned).ok_or_else(|| format!("pleamar-permissions: «{w}» is not a quoted text (`{}: \"audio\", \"media\"`)", key.trim())))
            .collect::<Result<Vec<_>, _>>()?;
        match key.trim() {
            "run" => into.commands.extend(words),
            "services" => into.services.extend(words),
            "env" => into.env.extend(words),
            "hosts" => into.hosts.extend(words.iter().flat_map(|l| l.split(',')).map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned)),
            other => return Err(format!("pleamar-permissions: «{other}» is not one of run, services, env, hosts")),
        }
    }
    Ok(())
}

fn split_outside_quotes(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in s.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c == sep && !quoted {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// The text of `permissions { … }` that says these.
fn permissions_block(p: &Permissions) -> String {
    let quote = |l: &[String]| l.iter().map(|x| format!("\"{}\"", x.replace('\\', "\\\\").replace('"', "\\\""))).collect::<Vec<_>>().join(", ");
    let mut lines = Vec::new();
    if !p.commands.is_empty() {
        lines.push(format!("run: {}", quote(&p.commands)));
    }
    if !p.services.is_empty() {
        lines.push(format!("services: {}", quote(&p.services)));
    }
    if !p.env.is_empty() {
        lines.push(format!("env: {}", quote(&p.env)));
    }
    if !p.hosts.is_empty() {
        lines.push(format!("hosts: {}", quote(&p.hosts)));
    }
    lines.join("; ")
}

/// Reads the page and what its tags say.
pub fn read(file: &str) -> Result<Manifest, String> {
    let html = std::path::absolute(file).map_err(|e| format!("{file}: {e}"))?;
    let text = std::fs::read_to_string(&html).map_err(|e| format!("{file}: {e}"))?;
    from_text(&html, &text)
}

pub fn from_text(html: &Path, text: &str) -> Result<Manifest, String> {
    let mut m = Manifest { html: html.to_owned(), name: html.file_stem().map_or_else(|| "shell".into(), |s| s.to_string_lossy().into_owned()), ..Default::default() };
    for (name, content) in meta_tags(text) {
        let key = name.strip_prefix("pleamar-").or_else(|| name.strip_prefix("pleamar:")).map(str::to_owned);
        let Some(key) = key else { continue };
        m.declared = true;
        match key.as_str() {
            "surface" => {
                if !m.surface.is_empty() {
                    m.surface.push_str("; ");
                }
                m.surface.push_str(content.trim().trim_end_matches(';'));
            }
            "screens" => {
                if !m.surface.is_empty() {
                    m.surface.push_str("; ");
                }
                m.surface.push_str(&format!("screens: {}", content.trim()));
            }
            "permissions" => read_permissions(&content, &mut m.permissions)?,
            "hosts" => m.permissions.hosts.extend(content.split(',').map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned)),
            "view" => m.transparent |= content.split_whitespace().any(|w| w == "transparent"),
            "name" => {
                let n = content.trim();
                if n.is_empty() || !n.chars().all(|c| c.is_alphanumeric() || c == '_') || n.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    return Err(format!("pleamar-name: «{n}» is not a name for a scene (letters, digits and _, not starting with a digit)"));
                }
                m.name = n.to_owned();
            }
            other => m.notes.push(format!("the tag «{name}» says nothing pleamar knows ({other}): surface, permissions, hosts, screens, view, name")),
        }
    }
    // The scene's name is a word.
    m.name = m.name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if m.name.chars().next().is_none_or(|c| c.is_ascii_digit()) {
        m.name.insert(0, 's');
    }
    m.permissions_text = permissions_block(&m.permissions);
    Ok(m)
}

/// How big the document is drawn, from the surface's `size:` (`320, full` → `320, screen.height`).
fn image_size(surface: &str) -> String {
    for part in split_outside_quotes(surface, ';') {
        let Some((k, v)) = part.split_once(':') else { continue };
        if k.trim() != "size" {
            continue;
        }
        let dims: Vec<&str> = v.split(',').map(str::trim).collect();
        if dims.len() == 2 {
            let one = |d: &str, side: &str| if d == "full" { format!("screen.{side}") } else { d.to_owned() };
            return format!("{}, {}", one(dims[0], "width"), one(dims[1], "height"));
        }
    }
    "screen.width, screen.height".to_owned()
}

/// The scene a page means.
pub fn scene_text(m: &Manifest) -> String {
    let mut s = format!("// Made by `pleamar --html {}` from the page's <meta> tags: change the page, not this.\n", m.html.display());
    s.push_str(&format!("scene {} {{\n", m.name));
    let surface = if m.surface.is_empty() { "size: 320, full; anchor: left".to_owned() } else { m.surface.clone() };
    s.push_str(&format!("    surface {{ {surface} }}\n"));
    if !m.permissions_text.is_empty() {
        s.push_str(&format!("    permissions {{ {} }}\n", m.permissions_text));
    }
    s.push_str(&format!("    text page = \"{}\"\n", m.html.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")));
    s.push_str(&format!("    image ui = html from page live system{}\n", if m.transparent { " transparent" } else { "" }));
    s.push_str(&format!("    image ui {{ at: 0, 0; size: {} }}\n", image_size(&surface)));
    s.push_str("}\n");
    s
}

/// What the page asks for, said so that it is understood (the line the logic prints at start, with its warnings).
pub fn permissions_line(m: &Manifest) -> String {
    crate::permissions::describe(&m.permissions)
}

/// Where the scene of a page is kept: in the cache, under a folder of its own, named for the page.
fn scene_path(m: &Manifest) -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let key = crate::html::hash(m.html.to_string_lossy().as_bytes()).0;
    base.join("pleamar").join("html-shells").join(format!("{key:016x}")).join(format!("{}.plm", m.name))
}

/// `pleamar --html FILE`: the scene written, and a watch on the page's tags that writes it again when they change (the
/// scene's own reload does the rest, as it does when a `surface { }` is edited).
pub fn prepare(file: &str) -> Result<String, String> {
    let m = read(file)?;
    let path = scene_path(&m);
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    let text = scene_text(&m);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    for n in &m.notes {
        eprintln!("html   · {n}");
    }
    println!("html   · {} · {}", m.html.display(), permissions_line(&m));
    if m.permissions.hosts.iter().any(|h| h == "*") {
        eprintln!("html   · ⚠ hosts: * lets the page reach any machine on the network");
    }
    let (html, scene, last) = (m.html.clone(), path.clone(), text);
    std::thread::Builder::new()
        .name("pleamar-html-tags".into())
        .spawn(move || {
            let (mut last, mut seen) = (last, std::fs::metadata(&html).and_then(|m| m.modified()).ok());
            loop {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let now = std::fs::metadata(&html).and_then(|m| m.modified()).ok();
                if now == seen {
                    continue;
                }
                seen = now;
                match read(&html.to_string_lossy()) {
                    Ok(m) => {
                        let text = scene_text(&m);
                        if text != last && std::fs::write(&scene, &text).is_ok() {
                            eprintln!("html   · the tags of {} changed: its surface is made again", html.display());
                            last = text;
                        }
                    }
                    Err(e) => eprintln!("html   · {e}"),
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// `pleamar --html FILE --print-scene`.
pub fn print_scene(file: &str) -> i32 {
    match read(file) {
        Ok(m) => {
            print!("{}", scene_text(&m));
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// `pleamar --permissions FILE.html`: what the page asks for, without running anything.
pub fn permissions_command(file: &str) -> i32 {
    match read(file) {
        Ok(m) => {
            println!("{} · {}", m.html.display(), permissions_line(&m));
            if m.permissions.hosts.iter().any(|h| h == "*") {
                println!("⚠ hosts: * lets the page reach any machine on the network");
            }
            for n in &m.notes {
                println!("{n}");
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tags_of_a_page_make_the_scene_it_means() {
        let html = r#"<!doctype html><meta charset="utf-8">
<meta name="pleamar-surface" content="size: 320, full; anchor: left; level: top; reserve: 320; screens: each">
<meta name='pleamar:permissions' content='services: "audio", "audio.*"; run: "date"'>
<meta name="pleamar-hosts" content="api.example.com, *">
<meta name="pleamar-view" content="transparent">
<body>hi</body>"#;
        let m = from_text(Path::new("/x/lateral.html"), html).unwrap();
        assert_eq!(m.name, "lateral");
        assert_eq!(m.permissions.services, ["audio", "audio.*"]);
        assert_eq!(m.permissions.commands, ["date"]);
        assert_eq!(m.permissions.hosts, ["api.example.com", "*"]);
        let s = scene_text(&m);
        assert!(s.contains("surface { size: 320, full; anchor: left; level: top; reserve: 320; screens: each }"), "{s}");
        assert!(s.contains("permissions { run: \"date\"; services: \"audio\", \"audio.*\"; hosts: \"api.example.com\", \"*\" }"), "{s}");
        assert!(s.contains("image ui = html from page live system transparent"), "{s}");
        assert!(s.contains("image ui { at: 0, 0; size: 320, screen.height }"), "{s}");
        assert!(permissions_line(&m).contains("⚠") || permissions_line(&m).contains("hosts"), "{}", permissions_line(&m));
    }

    #[test]
    fn a_mistake_in_a_tag_says_where() {
        let e = from_text(Path::new("a.html"), r#"<meta name="pleamar-permissions" content="services: audio">"#).unwrap_err();
        assert!(e.contains("not a quoted text"), "{e}");
        let e = from_text(Path::new("a.html"), r#"<meta name="pleamar-permissions" content='sudo: "x"'>"#).unwrap_err();
        assert!(e.contains("not one of run, services, env, hosts"), "{e}");
    }
}
