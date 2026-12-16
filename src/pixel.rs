//! Pixel canvases a scene's logic draws on, pixel by pixel (`image hero = canvas "hero", W, H`, and the
//! `canvas` table in the logic). They live in memory, by name, apart from the scene: the render takes
//! their sheet (every frame side by side, each the composite of its visible layers) straight from here,
//! with no PNG made or read per change (`crate::text`, `canvas:NAME?version`).
//!
//! Layers and frames are `Arc`ed buffers, so an undo point costs a few pointers, and only a buffer that
//! is drawn on after one is copied.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub const MOST_SIDE: u32 = 512;
pub const MOST_FRAMES: usize = 64;
const MOST_UNDO: usize = 100;

#[derive(Clone)]
struct State {
    /// `[frame][layer]`: straight (not premultiplied) RGBA, `w * h * 4` bytes.
    frames: Vec<Vec<Arc<Vec<u8>>>>,
    /// Whether each layer (the same in every frame) is seen.
    shown: Vec<bool>,
    frame: usize,
    layer: usize,
}

#[derive(Clone)]
pub struct Canvas {
    w: u32,
    h: u32,
    now: State,
    undo: VecDeque<State>,
    redo: Vec<State>,
}

pub type Colour = [u8; 4];

/// `"#rgb"`, `"#rgba"`, `"#rrggbb"` or `"#rrggbbaa"`. `None` (not given) is transparent.
pub fn parse_colour(s: &str) -> Result<Colour, String> {
    let bad = || format!("\"{s}\" is not a colour: write \"#rgb\", \"#rgba\", \"#rrggbb\" or \"#rrggbbaa\" (transparent is \"#0000\")");
    let h = s.strip_prefix('#').ok_or_else(bad)?;
    if !h.is_ascii() {
        return Err(bad());
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8).ok_or_else(bad);
    let b = h.as_bytes();
    match b.len() {
        3 | 4 => {
            let mut out = [0, 0, 0, 255];
            for (i, c) in b.iter().enumerate() {
                let d = digit(*c)?;
                out[i] = d * 17;
            }
            Ok(out)
        }
        6 | 8 => {
            let mut out = [0, 0, 0, 255];
            for i in 0..b.len() / 2 {
                out[i] = digit(b[i * 2])? * 16 + digit(b[i * 2 + 1])?;
            }
            Ok(out)
        }
        _ => Err(bad()),
    }
}

pub fn colour_text(c: Colour) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
}

/// `top` over `under`, both straight.
fn over(under: Colour, top: Colour) -> Colour {
    match (top[3], under[3]) {
        (255, _) => top,
        (0, _) => under,
        (_, 0) => top,
        (ta, ua) => {
            let (ta, ua) = (ta as u32, ua as u32);
            let out = ta * 255 + ua * (255 - ta);
            let mix = |t: u8, u: u8| ((t as u32 * ta * 255 + u as u32 * ua * (255 - ta) + out / 2) / out) as u8;
            [mix(top[0], under[0]), mix(top[1], under[1]), mix(top[2], under[2]), ((out + 127) / 255) as u8]
        }
    }
}

impl Canvas {
    pub fn new(w: u32, h: u32, frames: usize) -> Result<Canvas, String> {
        if w == 0 || h == 0 || w > MOST_SIDE || h > MOST_SIDE {
            return Err(format!("a canvas is from 1 × 1 to {MOST_SIDE} × {MOST_SIDE} pixels a frame, not {w} × {h}"));
        }
        if frames == 0 || frames > MOST_FRAMES {
            return Err(format!("a canvas has from 1 to {MOST_FRAMES} frames, not {frames}"));
        }
        let blank = Arc::new(vec![0u8; (w * h * 4) as usize]);
        let now = State { frames: vec![vec![blank]; frames], shown: vec![true], frame: 0, layer: 0 };
        Ok(Canvas { w, h, now, undo: VecDeque::new(), redo: Vec::new() })
    }

    pub fn size(&self) -> (u32, u32, usize, usize) {
        (self.w, self.h, self.now.frames.len(), self.now.shown.len())
    }

    pub fn frame(&self) -> usize {
        self.now.frame
    }

    pub fn layer(&self) -> usize {
        self.now.layer
    }

    pub fn set_frame(&mut self, k: usize) -> Result<(), String> {
        if k >= self.now.frames.len() {
            return Err(format!("no frame {}: there are {}", k + 1, self.now.frames.len()));
        }
        self.now.frame = k;
        Ok(())
    }

    pub fn set_layer(&mut self, k: usize) -> Result<(), String> {
        if k >= self.now.shown.len() {
            return Err(format!("no layer {}: there are {}", k + 1, self.now.shown.len()));
        }
        self.now.layer = k;
        Ok(())
    }

    pub fn add_frame(&mut self, copy_of: Option<usize>) -> Result<usize, String> {
        if self.now.frames.len() >= MOST_FRAMES {
            return Err(format!("a canvas has at most {MOST_FRAMES} frames"));
        }
        let one = match copy_of {
            Some(k) => self.now.frames.get(k).cloned().ok_or_else(|| format!("no frame {} to copy: there are {}", k + 1, self.now.frames.len()))?,
            None => {
                let blank = Arc::new(vec![0u8; (self.w * self.h * 4) as usize]);
                vec![blank; self.now.shown.len()]
            }
        };
        self.now.frames.push(one);
        Ok(self.now.frames.len() - 1)
    }

    pub fn remove_frame(&mut self, k: usize) -> Result<(), String> {
        if k >= self.now.frames.len() {
            return Err(format!("no frame {}: there are {}", k + 1, self.now.frames.len()));
        }
        if self.now.frames.len() == 1 {
            return Err("a canvas keeps at least one frame".into());
        }
        self.now.frames.remove(k);
        self.now.frame = self.now.frame.min(self.now.frames.len() - 1);
        Ok(())
    }

    pub fn move_frame(&mut self, k: usize, to: usize) -> Result<(), String> {
        let n = self.now.frames.len();
        if k >= n || to >= n {
            return Err(format!("frames go from 1 to {n}"));
        }
        let f = self.now.frames.remove(k);
        self.now.frames.insert(to, f);
        Ok(())
    }

    pub fn add_layer(&mut self) -> usize {
        let blank = Arc::new(vec![0u8; (self.w * self.h * 4) as usize]);
        for f in &mut self.now.frames {
            f.push(blank.clone());
        }
        self.now.shown.push(true);
        self.now.shown.len() - 1
    }

    pub fn remove_layer(&mut self, k: usize) -> Result<(), String> {
        if k >= self.now.shown.len() {
            return Err(format!("no layer {}: there are {}", k + 1, self.now.shown.len()));
        }
        if self.now.shown.len() == 1 {
            return Err("a canvas keeps at least one layer".into());
        }
        for f in &mut self.now.frames {
            f.remove(k);
        }
        self.now.shown.remove(k);
        self.now.layer = self.now.layer.min(self.now.shown.len() - 1);
        Ok(())
    }

    pub fn show_layer(&mut self, k: usize, on: bool) -> Result<(), String> {
        let n = self.now.shown.len();
        *self.now.shown.get_mut(k).ok_or_else(|| format!("no layer {}: there are {n}", k + 1))? = on;
        Ok(())
    }

    fn inside(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && x < self.w as i64 && y < self.h as i64
    }

    fn current(&mut self) -> &mut Vec<u8> {
        Arc::make_mut(&mut self.now.frames[self.now.frame][self.now.layer])
    }

    /// One pixel of the current layer; off the canvas is nothing.
    pub fn set(&mut self, x: i64, y: i64, c: Colour) {
        if self.inside(x, y) {
            let at = ((y as u32 * self.w + x as u32) * 4) as usize;
            self.current()[at..at + 4].copy_from_slice(&c);
        }
    }

    pub fn get(&self, x: i64, y: i64, all: bool) -> Option<Colour> {
        if !self.inside(x, y) {
            return None;
        }
        let at = ((y as u32 * self.w + x as u32) * 4) as usize;
        if all {
            return Some(self.composite(self.now.frame)[at..at + 4].try_into().unwrap());
        }
        Some(self.now.frames[self.now.frame][self.now.layer][at..at + 4].try_into().unwrap())
    }

    /// Bresenham, both ends included.
    pub fn line(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: Colour) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        // (A line far off the canvas is not walked: only what the canvas can hold.)
        let reach = (self.w as i64 + self.h as i64) * 64 + 1;
        if dx > reach || -dy > reach {
            return;
        }
        loop {
            self.set(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn rect(&mut self, x: i64, y: i64, w: i64, h: i64, c: Colour, filled: bool) {
        if w <= 0 || h <= 0 {
            return;
        }
        // Only what is on the canvas is walked.
        let (xa, xb) = (x.max(0), (x + w).min(self.w as i64));
        let (ya, yb) = (y.max(0), (y + h).min(self.h as i64));
        for yy in ya..yb {
            for xx in xa..xb {
                if filled || xx == x || yy == y || xx == x + w - 1 || yy == y + h - 1 {
                    self.set(xx, yy, c);
                }
            }
        }
    }

    /// Flood fill of the current layer, 4-connected, by the exact colour of the pixel where it starts.
    pub fn fill(&mut self, x: i64, y: i64, c: Colour) {
        if !self.inside(x, y) {
            return;
        }
        let w = self.w as usize;
        let h = self.h as usize;
        let layer = self.current();
        let px = |layer: &Vec<u8>, i: usize| -> Colour { layer[i * 4..i * 4 + 4].try_into().unwrap() };
        let start = y as usize * w + x as usize;
        let target = px(layer, start);
        if target == c {
            return;
        }
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            if px(layer, i) != target {
                continue;
            }
            layer[i * 4..i * 4 + 4].copy_from_slice(&c);
            let (cx, cy) = (i % w, i / w);
            if cx > 0 {
                stack.push(i - 1);
            }
            if cx + 1 < w {
                stack.push(i + 1);
            }
            if cy > 0 {
                stack.push(i - w);
            }
            if cy + 1 < h {
                stack.push(i + w);
            }
        }
    }

    /// The current layer of the current frame, all of one colour (nothing, if not said).
    pub fn clear(&mut self, c: Colour) {
        for p in self.current().chunks_exact_mut(4) {
            p.copy_from_slice(&c);
        }
    }

    /// An undo point: what is there now.
    pub fn mark(&mut self) {
        if self.undo.len() >= MOST_UNDO {
            self.undo.pop_front();
        }
        self.undo.push_back(self.now.clone());
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop_back() {
            Some(before) => {
                let now = std::mem::replace(&mut self.now, before);
                self.redo.push(now);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(after) => {
                let now = std::mem::replace(&mut self.now, after);
                self.undo.push_back(now);
                true
            }
            None => false,
        }
    }

    /// Frame `k` as it is seen: its visible layers over each other, the last one on top.
    pub fn composite(&self, k: usize) -> Vec<u8> {
        let mut out = vec![0u8; (self.w * self.h * 4) as usize];
        for (layer, on) in self.now.frames[k].iter().zip(&self.now.shown) {
            if !*on {
                continue;
            }
            for (o, t) in out.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
                if t[3] == 0 {
                    continue;
                }
                let under: Colour = [o[0], o[1], o[2], o[3]];
                o.copy_from_slice(&over(under, [t[0], t[1], t[2], t[3]]));
            }
        }
        out
    }

    /// Every frame side by side, in one row: `w × frames` across and `h` down.
    pub fn sheet(&self) -> (u32, u32, Vec<u8>) {
        let n = self.now.frames.len() as u32;
        let (fw, row) = (self.w as usize * 4, (self.w * n) as usize * 4);
        let mut out = vec![0u8; row * self.h as usize];
        for k in 0..n as usize {
            let one = self.composite(k);
            for y in 0..self.h as usize {
                out[y * row + k * fw..y * row + (k + 1) * fw].copy_from_slice(&one[y * fw..(y + 1) * fw]);
            }
        }
        (self.w * n, self.h, out)
    }

    /// The PNG of the sheet, or of the current frame.
    pub fn png(&self, whole: bool) -> Result<Vec<u8>, String> {
        let (w, h, px) = if whole { self.sheet() } else { (self.w, self.h, self.composite(self.now.frame)) };
        let img = image::RgbaImage::from_raw(w, h, px).ok_or("the canvas is not whole")?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    }

    /// A PNG read as a sheet of `frames` across: a canvas of one layer.
    pub fn from_png(bytes: &[u8], frames: usize) -> Result<Canvas, String> {
        let img = image::load_from_memory(bytes).map_err(|e| format!("that is not a picture: {e}"))?.into_rgba8();
        let (w, h) = (img.width(), img.height());
        if frames == 0 || frames > MOST_FRAMES {
            return Err(format!("a canvas has from 1 to {MOST_FRAMES} frames, not {frames}"));
        }
        if w % frames as u32 != 0 {
            return Err(format!("a picture {w} pixels wide does not split into {frames} frames"));
        }
        let fw = w / frames as u32;
        let mut c = Canvas::new(fw, h, frames)?;
        let raw = img.as_raw();
        for k in 0..frames {
            let mut one = vec![0u8; (fw * h * 4) as usize];
            for y in 0..h as usize {
                let from = (y * w as usize + k * fw as usize) * 4;
                one[y * fw as usize * 4..(y + 1) * fw as usize * 4].copy_from_slice(&raw[from..from + fw as usize * 4]);
            }
            c.now.frames[k][0] = Arc::new(one);
        }
        Ok(c)
    }
}

struct Entry {
    canvas: Canvas,
    /// A new version was told to the render and it has not read it yet: more changes need not tell it again.
    announced: bool,
}

static CANVASES: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);
static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn lock() -> std::sync::MutexGuard<'static, Option<HashMap<String, Entry>>> {
    CANVASES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The name of a canvas is plain: letters, digits, `_` and `-`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Puts a canvas, replacing one of that name. Returns the version to tell the render.
pub fn put(name: &str, canvas: Canvas) -> u64 {
    lock().get_or_insert_with(HashMap::new).insert(name.to_owned(), Entry { canvas, announced: true });
    VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// Whether there is a canvas of that name.
pub fn exists(name: &str) -> bool {
    lock().as_ref().is_some_and(|m| m.contains_key(name))
}

/// Reads a canvas without changing it.
pub fn read<R>(name: &str, f: impl FnOnce(&Canvas) -> R) -> Option<R> {
    lock().as_ref()?.get(name).map(|e| f(&e.canvas))
}

/// Changes a canvas. The second answer is the version to tell the render, if it has to be told:
/// nothing when it was told already and has not read it yet. `changed` says whether the pixels did.
pub fn edit<R>(name: &str, f: impl FnOnce(&mut Canvas) -> (R, bool)) -> Option<(R, Option<u64>)> {
    let mut g = lock();
    let e = g.as_mut()?.get_mut(name)?;
    let (r, changed) = f(&mut e.canvas);
    let tell = changed && !e.announced;
    if changed {
        e.announced = true;
    }
    Some((r, tell.then(|| VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)))
}

/// The sheet the render draws: its size and its straight RGBA. Reading it is the render catching up.
pub fn sheet(name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let mut g = lock();
    let e = g.as_mut()?.get_mut(name)?;
    e.announced = false;
    Some(e.canvas.sheet())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Colour = [255, 0, 0, 255];
    const BLUE: Colour = [0, 0, 255, 255];

    fn at(c: &Canvas, x: i64, y: i64) -> Colour {
        c.get(x, y, true).unwrap()
    }

    #[test]
    fn colours_are_read_in_four_ways() {
        assert_eq!(parse_colour("#f00").unwrap(), [255, 0, 0, 255]);
        assert_eq!(parse_colour("#f008").unwrap(), [255, 0, 0, 136]);
        assert_eq!(parse_colour("#12ab34").unwrap(), [0x12, 0xab, 0x34, 255]);
        assert_eq!(parse_colour("#12ab3480").unwrap(), [0x12, 0xab, 0x34, 0x80]);
        assert_eq!(parse_colour("#0000").unwrap(), [0, 0, 0, 0]);
        assert!(parse_colour("red").is_err() && parse_colour("#12345").is_err() && parse_colour("#ggg").is_err());
        assert_eq!(colour_text([1, 2, 3, 255]), "#010203ff");
    }

    #[test]
    fn a_line_has_both_ends_and_no_gaps() {
        let mut c = Canvas::new(8, 8, 1).unwrap();
        c.line(0, 0, 7, 3, RED);
        assert_eq!((at(&c, 0, 0), at(&c, 7, 3)), (RED, RED));
        for x in 0..8 {
            let n = (0..8).filter(|&y| at(&c, x, y) == RED).count();
            assert!(n >= 1, "column {x} has no pixel");
        }
        // Straight down, and backwards.
        c.line(2, 6, 2, 1, BLUE);
        assert!((1..=6).all(|y| at(&c, 2, y) == BLUE));
        // Off the canvas is cut, not an error.
        c.line(-5, -5, 20, 20, RED);
        assert_eq!(at(&c, 4, 4), RED);
    }

    #[test]
    fn a_fill_stops_at_other_colours_and_not_at_corners() {
        let mut c = Canvas::new(5, 5, 1).unwrap();
        // A diagonal wall: 4-connected fill must not cross it.
        for i in 0..5 {
            c.set(i, 4 - i, BLUE);
        }
        c.fill(0, 0, RED);
        assert_eq!((at(&c, 1, 1), at(&c, 3, 0)), (RED, RED), "this side of the wall is filled");
        assert_eq!(at(&c, 2, 2), BLUE, "the wall stays");
        assert_eq!(at(&c, 4, 4), [0, 0, 0, 0], "the other side is not reached across a corner");
        // Same colour: nothing to do.
        c.fill(0, 0, RED);
        // A different shade is not a match.
        c.set(0, 0, [255, 0, 1, 255]);
        c.fill(1, 1, BLUE);
        assert_eq!(at(&c, 0, 0), [255, 0, 1, 255]);
    }

    #[test]
    fn a_rect_is_an_outline_or_filled() {
        let mut c = Canvas::new(6, 6, 1).unwrap();
        c.rect(1, 1, 4, 4, RED, false);
        assert_eq!((at(&c, 1, 1), at(&c, 4, 4), at(&c, 2, 2)), (RED, RED, [0, 0, 0, 0]));
        c.rect(1, 1, 4, 4, BLUE, true);
        assert_eq!(at(&c, 2, 2), BLUE);
    }

    #[test]
    fn layers_are_flattened_bottom_to_top_and_hidden_ones_do_not_count() {
        let mut c = Canvas::new(2, 1, 1).unwrap();
        c.set(0, 0, RED);
        c.set(1, 0, RED);
        let top = c.add_layer();
        c.set_layer(top).unwrap();
        c.set(0, 0, BLUE);
        c.set(1, 0, [0, 0, 255, 128]);
        assert_eq!(c.get(0, 0, false), Some(BLUE));
        assert_eq!(at(&c, 0, 0), BLUE);
        // Half blue over red: both parts, opaque.
        let m = at(&c, 1, 0);
        assert_eq!(m[3], 255);
        assert!(m[0] > 100 && m[0] < 150 && m[2] > 100 && m[2] < 150, "{m:?}");
        c.show_layer(top, false).unwrap();
        assert_eq!(at(&c, 0, 0), RED);
        assert_eq!(c.get(0, 0, false), Some(BLUE), "the layer still holds it");
        c.remove_layer(top).unwrap();
        assert!(c.remove_layer(0).is_err());
    }

    #[test]
    fn frames_make_the_sheet_side_by_side() {
        let mut c = Canvas::new(2, 2, 1).unwrap();
        c.set(0, 0, RED);
        let k = c.add_frame(Some(0)).unwrap();
        c.set_frame(k).unwrap();
        c.set(1, 1, BLUE);
        let k = c.add_frame(None).unwrap();
        assert_eq!(k, 2);
        let (w, h, px) = c.sheet();
        assert_eq!((w, h), (6, 2));
        let p = |x: usize, y: usize| -> Colour { px[(y * 6 + x) * 4..(y * 6 + x) * 4 + 4].try_into().unwrap() };
        assert_eq!((p(0, 0), p(2, 0), p(3, 1), p(1, 1)), (RED, RED, BLUE, [0, 0, 0, 0]));
        assert_eq!(p(4, 0), [0, 0, 0, 0]);
        // Moving and removing.
        c.move_frame(1, 0).unwrap();
        assert_eq!(c.sheet().2[(1 * 6 + 1) * 4..(1 * 6 + 1) * 4 + 4], BLUE);
        c.remove_frame(0).unwrap();
        assert_eq!(c.size().2, 2);
        assert!(Canvas::new(8, 8, MOST_FRAMES + 1).is_err() && Canvas::new(513, 8, 1).is_err());
    }

    #[test]
    fn undo_and_redo_walk_marks_over_frames_and_layers() {
        let mut c = Canvas::new(2, 2, 1).unwrap();
        c.mark();
        c.set(0, 0, RED);
        c.mark();
        c.add_frame(None).unwrap();
        c.set(1, 1, BLUE);
        assert!(c.undo());
        assert_eq!(c.size().2, 1, "the frame is gone");
        assert_eq!(at(&c, 0, 0), RED);
        assert!(c.undo());
        assert_eq!(at(&c, 0, 0), [0, 0, 0, 0]);
        assert!(!c.undo());
        assert!(c.redo() && c.redo());
        assert_eq!(c.size().2, 2);
        assert!(!c.redo());
        // A new mark forgets what could be redone.
        c.undo();
        c.mark();
        assert!(!c.redo());
        // At most 100 points.
        for _ in 0..150 {
            c.mark();
        }
        assert_eq!(c.undo.len(), 100);
    }

    #[test]
    fn a_png_saved_and_loaded_is_the_same_sheet() {
        let mut c = Canvas::new(3, 2, 2).unwrap();
        c.set(0, 0, RED);
        c.set_frame(1).unwrap();
        c.set(2, 1, [10, 20, 30, 128]);
        let bytes = c.png(true).unwrap();
        let back = Canvas::from_png(&bytes, 2).unwrap();
        assert_eq!(back.size(), (3, 2, 2, 1));
        assert_eq!(back.sheet(), c.sheet());
        // One frame of it.
        let one = Canvas::from_png(&c.png(false).unwrap(), 1).unwrap();
        assert_eq!(one.size(), (3, 2, 1, 1));
        assert!(Canvas::from_png(b"nope", 1).is_err());
        assert!(Canvas::from_png(&bytes, 5).is_err(), "6 pixels do not split in 5");
    }

    #[test]
    fn an_undo_point_does_not_copy_what_is_not_drawn_on() {
        let mut c = Canvas::new(64, 64, 4).unwrap();
        c.mark();
        c.set(0, 0, RED);
        // Only the layer drawn on was copied: the marked state still shares the other frames.
        assert!(Arc::ptr_eq(&c.undo[0].frames[1][0], &c.now.frames[1][0]));
        assert!(!Arc::ptr_eq(&c.undo[0].frames[0][0], &c.now.frames[0][0]));
    }

    #[test]
    fn the_registry_tells_the_render_once_until_it_reads() {
        let name = "test-registry";
        let v = put(name, Canvas::new(2, 2, 1).unwrap());
        assert!(v > 0);
        // `put` announces; nothing more is told until the render reads.
        assert_eq!(edit(name, |c| (c.set(0, 0, RED), true)).unwrap().1, None);
        assert!(sheet(name).is_some());
        assert!(edit(name, |c| (c.set(1, 0, RED), true)).unwrap().1.is_some());
        assert_eq!(edit(name, |c| (c.set(1, 1, RED), true)).unwrap().1, None);
        // A call that changes nothing tells nothing.
        sheet(name);
        assert_eq!(edit(name, |c| (c.size(), false)).unwrap().1, None);
        assert!(edit("nothing-here", |c| (c.size(), false)).is_none());
    }
}
