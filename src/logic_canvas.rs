//! The `canvas` table of a scene's logic: pixel canvases it draws on, kept in memory (`crate::pixel`) and
//! shown by `image hero = canvas "hero", W, H`. Each call that changes pixels tells the render once; many
//! calls before it looks are one redraw.

use crate::pixel::{self, Canvas, Colour};
use crate::scene::{intern, ToRender};
use mlua::{Lua, MultiValue, Table, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::Sender;

type Tx = Sender<ToRender>;

fn err(e: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::runtime(format!("canvas: {e}"))
}

fn tell(tx: &Tx, name: &str, version: u64) {
    let _ = tx.send(ToRender::Text(intern(&format!("·canvas.{name}")), format!("canvas:{name}?{version}")));
}

fn missing(name: &str) -> mlua::Error {
    err(format!("no canvas called \"{name}\": make it first with canvas.new(\"{name}\", w, h)"))
}

/// Reads a canvas.
fn look<R>(name: &str, f: impl FnOnce(&Canvas) -> Result<R, String>) -> mlua::Result<R> {
    pixel::read(name, f).ok_or_else(|| missing(name))?.map_err(err)
}

/// Changes a canvas: `f` answers what to give back and whether the pixels changed.
fn change<R>(tx: &Tx, name: &str, f: impl FnOnce(&mut Canvas) -> Result<(R, bool), String>) -> mlua::Result<R> {
    let (r, version) = pixel::edit(name, |c| match f(c) {
        Ok((r, changed)) => (Ok(r), changed),
        Err(e) => (Err(e), false),
    })
    .ok_or_else(|| missing(name))?;
    if let Some(v) = version {
        tell(tx, name, v);
    }
    r.map_err(err)
}

/// A colour a call takes: `nil` is transparent.
fn colour(v: &Value) -> mlua::Result<Colour> {
    match v {
        Value::Nil => Ok([0, 0, 0, 0]),
        Value::String(s) => pixel::parse_colour(&s.to_str()?).map_err(err),
        other => Err(err(format!("a colour is a text like \"#ff8800\" (or nil for transparent), not a {}", other.type_name()))),
    }
}

/// A coordinate or a size: a whole number (what is after the point is dropped).
fn whole(n: f64) -> i64 {
    n.floor().clamp(-1e9, 1e9) as i64
}

/// A frame or layer as the logic counts them (from 1) to how they are kept (from 0).
fn index(n: f64, what: &str) -> mlua::Result<usize> {
    let k = whole(n);
    if k < 1 {
        return Err(err(format!("{what}s count from 1, not {k}")));
    }
    Ok(k as usize - 1)
}

/// Where a file is: relative to the scene's folder, or a full path inside it. Nothing outside it.
fn place(folder: &Path, written: &str) -> mlua::Result<PathBuf> {
    let p = Path::new(written);
    let clean = !written.is_empty() && !p.components().any(|c| matches!(c, Component::ParentDir));
    let inside = if p.is_absolute() { p.starts_with(folder) } else { true };
    if !clean || !inside {
        return Err(err(format!("\"{written}\" has to be a file in this scene's folder, or in one inside it")));
    }
    Ok(if p.is_absolute() { p.to_owned() } else { folder.join(p) })
}

fn sibling_json(png: &Path) -> PathBuf {
    png.with_extension("json")
}

pub(crate) fn table(lua: &Lua, tx: &Tx, folder: PathBuf, allow: impl Fn(bool) -> mlua::Result<()> + Clone + Send + 'static) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    let txc = tx.clone();
    t.set("new", lua.create_function(move |_, (name, w, h, frames): (String, f64, f64, Option<f64>)| {
        if !pixel::valid_name(&name) {
            return Err(err(format!("a canvas's name is letters, digits, _ and -, up to 64: \"{name}\" is not one")));
        }
        let c = Canvas::new(whole(w).clamp(0, 100_000) as u32, whole(h).clamp(0, 100_000) as u32, whole(frames.unwrap_or(1.0)).clamp(0, 100_000) as usize).map_err(err)?;
        tell(&txc, &name, pixel::put(&name, c));
        Ok(())
    })?)?;

    t.set("size", lua.create_function(|_, name: String| {
        Ok(match pixel::read(&name, |c| c.size()) {
            Some((w, h, f, l)) => MultiValue::from_iter([Value::Number(w as f64), Value::Number(h as f64), Value::Number(f as f64), Value::Number(l as f64)]),
            None => MultiValue::from_iter([Value::Nil]),
        })
    })?)?;

    let txc = tx.clone();
    t.set("frame", lua.create_function(move |_, (name, k): (String, Option<f64>)| {
        let k = k.map(|k| index(k, "frame")).transpose()?;
        change(&txc, &name, |c| {
            if let Some(k) = k {
                c.set_frame(k)?;
            }
            Ok((c.frame() + 1, false))
        })
    })?)?;
    let txc = tx.clone();
    t.set("layer", lua.create_function(move |_, (name, k): (String, Option<f64>)| {
        let k = k.map(|k| index(k, "layer")).transpose()?;
        change(&txc, &name, |c| {
            if let Some(k) = k {
                c.set_layer(k)?;
            }
            Ok((c.layer() + 1, false))
        })
    })?)?;

    let txc = tx.clone();
    t.set("add_frame", lua.create_function(move |_, (name, copy): (String, Option<f64>)| {
        let copy = copy.map(|k| index(k, "frame")).transpose()?;
        change(&txc, &name, |c| Ok((c.add_frame(copy)? + 1, true)))
    })?)?;
    let txc = tx.clone();
    t.set("remove_frame", lua.create_function(move |_, (name, k): (String, f64)| {
        let k = index(k, "frame")?;
        change(&txc, &name, |c| Ok((c.remove_frame(k)?, true)))
    })?)?;
    let txc = tx.clone();
    t.set("move_frame", lua.create_function(move |_, (name, k, to): (String, f64, f64)| {
        let (k, to) = (index(k, "frame")?, index(to, "frame")?);
        change(&txc, &name, |c| Ok((c.move_frame(k, to)?, true)))
    })?)?;
    let txc = tx.clone();
    t.set("add_layer", lua.create_function(move |_, name: String| change(&txc, &name, |c| Ok((c.add_layer() + 1, true))))?)?;
    let txc = tx.clone();
    t.set("remove_layer", lua.create_function(move |_, (name, k): (String, f64)| {
        let k = index(k, "layer")?;
        change(&txc, &name, |c| Ok((c.remove_layer(k)?, true)))
    })?)?;
    let txc = tx.clone();
    t.set("show_layer", lua.create_function(move |_, (name, k, on): (String, f64, bool)| {
        let k = index(k, "layer")?;
        change(&txc, &name, |c| Ok((c.show_layer(k, on)?, true)))
    })?)?;

    let txc = tx.clone();
    t.set("set", lua.create_function(move |_, (name, x, y, c): (String, f64, f64, Value)| {
        let c = colour(&c)?;
        change(&txc, &name, |cv| Ok((cv.set(whole(x), whole(y), c), true)))
    })?)?;
    t.set("get", lua.create_function(|_, (name, x, y, all): (String, f64, f64, Option<bool>)| {
        look(&name, |c| Ok(c.get(whole(x), whole(y), all.unwrap_or(false)).map(pixel::colour_text)))
    })?)?;
    let txc = tx.clone();
    t.set("line", lua.create_function(move |_, (name, x0, y0, x1, y1, c): (String, f64, f64, f64, f64, Value)| {
        let c = colour(&c)?;
        change(&txc, &name, |cv| Ok((cv.line(whole(x0), whole(y0), whole(x1), whole(y1), c), true)))
    })?)?;
    let txc = tx.clone();
    t.set("rect", lua.create_function(move |_, (name, x, y, w, h, c, filled): (String, f64, f64, f64, f64, Value, Option<bool>)| {
        let c = colour(&c)?;
        change(&txc, &name, |cv| Ok((cv.rect(whole(x), whole(y), whole(w), whole(h), c, filled.unwrap_or(false)), true)))
    })?)?;
    let txc = tx.clone();
    t.set("fill", lua.create_function(move |_, (name, x, y, c): (String, f64, f64, Value)| {
        let c = colour(&c)?;
        change(&txc, &name, |cv| Ok((cv.fill(whole(x), whole(y), c), true)))
    })?)?;
    let txc = tx.clone();
    t.set("clear", lua.create_function(move |_, (name, c): (String, Value)| {
        let c = colour(&c)?;
        change(&txc, &name, |cv| Ok((cv.clear(c), true)))
    })?)?;

    let txc = tx.clone();
    t.set("mark", lua.create_function(move |_, name: String| change(&txc, &name, |c| Ok((c.mark(), false))))?)?;
    let txc = tx.clone();
    t.set("undo", lua.create_function(move |_, name: String| change(&txc, &name, |c| { let done = c.undo(); Ok((done, done)) }))?)?;
    let txc = tx.clone();
    t.set("redo", lua.create_function(move |_, name: String| change(&txc, &name, |c| { let done = c.redo(); Ok((done, done)) }))?)?;

    let (f, can) = (folder.clone(), allow.clone());
    t.set("save", lua.create_function(move |_, (name, path, what): (String, String, Option<String>)| {
        can(true)?;
        let whole_sheet = match what.as_deref() {
            None | Some("sheet") => true,
            Some("frame") => false,
            Some(other) => return Err(err(format!("\"{other}\" is not what to save: \"sheet\" (every frame) or \"frame\" (the current one)"))),
        };
        let at = place(&f, &path)?;
        let (png, size) = look(&name, |c| Ok((c.png(whole_sheet)?, c.size())))?;
        if let Some(dir) = at.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err(format!("{path}: {e}")))?;
        }
        std::fs::write(&at, png).map_err(|e| err(format!("{path}: {e}")))?;
        if whole_sheet {
            // Beside it, what it is made of: keeps an fps already written there.
            let json = sibling_json(&at);
            let fps = std::fs::read_to_string(&json).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).and_then(|v| v.get("fps").cloned()).unwrap_or(serde_json::json!(6));
            let text = serde_json::json!({ "w": size.0, "h": size.1, "frames": size.2, "fps": fps }).to_string();
            std::fs::write(&json, text).map_err(|e| err(format!("{}: {e}", json.display())))?;
        }
        Ok(at.to_string_lossy().into_owned())
    })?)?;

    let (f, txc) = (folder, tx.clone());
    t.set("load", lua.create_function(move |_, (name, from, frames): (String, mlua::String, Option<f64>)| {
        if !pixel::valid_name(&name) {
            return Err(err(format!("a canvas's name is letters, digits, _ and -, up to 64: \"{name}\" is not one")));
        }
        let bytes = from.as_bytes();
        let (data, json) = if bytes.starts_with(b"\x89PNG") {
            (bytes.to_vec(), None)
        } else {
            allow(false)?;
            let written = String::from_utf8_lossy(&bytes).into_owned();
            let at = place(&f, &written)?;
            (std::fs::read(&at).map_err(|e| err(format!("{written}: {e}")))?, Some(sibling_json(&at)))
        };
        let frames = match frames {
            Some(n) => whole(n).clamp(0, 100_000) as usize,
            None => json.and_then(|j| std::fs::read_to_string(j).ok()).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).and_then(|v| v.get("frames")?.as_u64()).map_or(1, |n| n as usize),
        };
        let c = Canvas::from_png(&data, frames).map_err(err)?;
        tell(&txc, &name, pixel::put(&name, c));
        Ok(())
    })?)?;

    t.set("png", lua.create_function(|lua, (name, what): (String, Option<String>)| {
        let whole_sheet = match what.as_deref() {
            None | Some("sheet") => true,
            Some("frame") => false,
            Some(other) => return Err(err(format!("\"{other}\" is not what to make: \"sheet\" (every frame) or \"frame\" (the current one)"))),
        };
        lua.create_string(look(&name, |c| c.png(whole_sheet))?)
    })?)?;

    Ok(t)
}
