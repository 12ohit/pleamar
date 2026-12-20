//! Canvas 2D for a live document: a `<canvas>` is a Blitz custom widget over a bitmap that stays between calls.
//!
//! The page's calls (`ctx.fillRect`, `ctx.arc`, `ctx.fillText`…) arrive here as `cv(id, op, args, text)` and are
//! recorded into an anyrender `Scene`. The scene is rasterised by `vello_cpu` only when somebody needs the pixels
//! (the painter of the view, `getImageData`, `drawImage(canvas)`, `toDataURL`), over the bitmap the last rasterising
//! left: so a canvas that is drawn on twice between two frames costs one raster, and one that is not touched costs
//! nothing. The bitmap is premultiplied RGBA8, as vello_cpu writes it; the widget hands Blitz one image of it.
//!
//! The text is parley's, with the fonts of the document (`use_fonts`), so what `measureText` says is what is drawn.
//! `JS` side: `canvas.js` (the `CanvasRenderingContext2D` object, gradients, patterns, `ImageData`, `Path2D`).

use super::Shared;
use anyrender::{AntiAliasing, Glyph, GlyphPixelSnap, ImageRenderer, Paint, PaintScene as _, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::ComputedStyles;
use blitz_dom::{NodeId, Widget};
use peniko::kurbo::{Affine, Arc as KArc, BezPath, Cap, Join, PathEl, Point, Rect, RoundedRect, RoundedRectRadii, Shape as _, Stroke, Vec2};
use peniko::{BlendMode, Blob, Color, Compose, Extend, Fill, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageQuality, ImageSampler, Mix};
use rquickjs::{ArrayBuffer, Ctx, Function, Object, TypedArray};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

/// The most pixels the canvases of one view may hold together (plan §2.2).
const MOST_PIXELS: u64 = 16 << 20;
/// The side of a canvas vello_cpu can raster.
const MOST_SIDE: u32 = 32_767;

thread_local! {
    static FONTS: RefCell<Option<parley::FontContext>> = const { RefCell::new(None) };
    static LAYOUT: RefCell<parley::LayoutContext<[u8; 4]>> = RefCell::new(parley::LayoutContext::new());
    static RENDERER: RefCell<Option<VelloCpuImageRenderer>> = const { RefCell::new(None) };
    static PIXELS: Cell<u64> = const { Cell::new(0) };
}

/// The fonts the document of this thread draws its text with: the canvas uses the same, so a measure matches a paint.
pub fn use_fonts(f: &blitz_dom::FontContext) {
    FONTS.with(|c| *c.borrow_mut() = Some(f.clone()));
}

pub fn color(s: &str) -> Option<Color> {
    let c = peniko::color::parse_color(s.trim()).ok()?;
    Some(c.to_alpha_color::<peniko::color::Srgb>())
}

/// How the fill or stroke is painted: a colour, or a gradient / pattern (an anyrender paint).
#[derive(Clone)]
enum Style {
    Color(Color),
    Paint(Rc<Paint>),
}

#[derive(Clone)]
struct State {
    tf: Affine,
    fill: Style,
    stroke: Style,
    lw: f64,
    cap: Cap,
    join: Join,
    miter: f64,
    alpha: f32,
    dash: Vec<f64>,
    dash_off: f64,
    font: String,
    align: u8,
    baseline: u8,
    /// The clips in force, outermost first: the path with the transform it was set under.
    clips: Vec<Rc<(Affine, BezPath)>>,
    comp: BlendMode,
    smooth: bool,
    quality: ImageQuality,
    letter_spacing: f32,
    shadow_warned: bool,
}

impl State {
    fn new() -> State {
        State {
            tf: Affine::IDENTITY,
            fill: Style::Color(Color::BLACK),
            stroke: Style::Color(Color::BLACK),
            lw: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 10.0,
            alpha: 1.0,
            dash: Vec::new(),
            dash_off: 0.0,
            font: "10px sans-serif".into(),
            align: 0,
            baseline: 0,
            clips: Vec::new(),
            comp: BlendMode::new(Mix::Normal, Compose::SrcOver),
            smooth: true,
            quality: ImageQuality::Medium,
            letter_spacing: 0.0,
            shadow_warned: false,
        }
    }
}

/// Where the pixels of a `drawImage` / pattern come from.
pub enum Source {
    /// Premultiplied pixels of another canvas.
    Canvas(Option<ImageData>),
    /// Straight-alpha RGBA8 (an `<img>`, an `ImageData`, a bitmap).
    Straight(ImageData),
}

pub struct Canvas {
    pub w: u32,
    pub h: u32,
    /// What was drawn up to the last raster (premultiplied RGBA8, `w*h*4`); `None` is all transparent.
    base: Option<ImageData>,
    /// What was drawn since: recorded, not yet rasterised.
    scene: Scene,
    pending: bool,
    /// Clip layers open in `scene` right now.
    layers: usize,
    st: State,
    stack: Vec<State>,
    path: BezPath,
    saved_paths: Vec<BezPath>,
    /// Bumped by every change of the pixels: the painter and `drawImage(canvas)` know what they hold is old.
    pub version: u64,
    /// Said once: something the canvas does not draw (the page can look it up in the log).
    warned: Vec<&'static str>,
    pub notes: Vec<String>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        PIXELS.with(|p| p.set(p.get().saturating_sub(self.w as u64 * self.h as u64)));
    }
}

fn bytes_image(bytes: Arc<Vec<u8>>, w: u32, h: u32, alpha: ImageAlphaType) -> ImageData {
    ImageData { data: Blob::new(bytes), format: ImageFormat::Rgba8, alpha_type: alpha, width: w, height: h }
}

impl Canvas {
    /// A canvas of `w`×`h`, or `None` if the view's canvases would go over their budget.
    pub fn new(w: u32, h: u32) -> Option<Canvas> {
        let (w, h) = (w.min(MOST_SIDE), h.min(MOST_SIDE));
        let px = w as u64 * h as u64;
        if PIXELS.with(|p| p.get()) + px > MOST_PIXELS {
            return None;
        }
        PIXELS.with(|p| p.set(p.get() + px));
        Some(Canvas { w, h, base: None, scene: Scene::new(), pending: false, layers: 0, st: State::new(), stack: Vec::new(), path: BezPath::new(), saved_paths: Vec::new(), version: 1, warned: Vec::new(), notes: Vec::new() })
    }

    /// `canvas.width = …`: the bitmap is cleared and the state goes back to its start. Returns false if it would not fit.
    pub fn resize(&mut self, w: u32, h: u32) -> bool {
        let (w, h) = (w.min(MOST_SIDE), h.min(MOST_SIDE));
        let old = self.w as u64 * self.h as u64;
        let new = w as u64 * h as u64;
        let total = PIXELS.with(|p| p.get());
        let ok = total - old + new <= MOST_PIXELS;
        let (w, h) = if ok { (w, h) } else { (0, 0) };
        PIXELS.with(|p| p.set(total - old + w as u64 * h as u64));
        self.w = w;
        self.h = h;
        self.base = None;
        self.scene.reset();
        self.pending = false;
        self.layers = 0;
        self.st = State::new();
        self.stack.clear();
        self.path = BezPath::new();
        self.version += 1;
        ok
    }

    fn warn(&mut self, key: &'static str, msg: &str) {
        if !self.warned.contains(&key) {
            self.warned.push(key);
            self.notes.push(msg.to_string());
        }
    }

    /// Bring the scene to the clips the state has (they stay open while the page draws, closed at a raster).
    fn sync_layers(&mut self) {
        while self.layers > self.st.clips.len() {
            self.scene.pop_layer();
            self.layers -= 1;
        }
        while self.layers < self.st.clips.len() {
            let c = self.st.clips[self.layers].clone();
            self.scene.push_clip_layer(Fill::NonZero, c.0, &c.1);
            self.layers += 1;
        }
    }

    /// Rasterise what was recorded over the bitmap.
    pub fn flush(&mut self) {
        if !self.pending || self.w == 0 || self.h == 0 {
            // Clips with nothing drawn under them need nothing.
            return;
        }
        while self.layers > 0 {
            self.scene.pop_layer();
            self.layers -= 1;
        }
        let (w, h) = (self.w, self.h);
        let scene = std::mem::replace(&mut self.scene, Scene::new());
        let base = self.base.take();
        let mut buf = vec![0u8; w as usize * h as usize * 4];
        RENDERER.with(|r| {
            let mut r = r.borrow_mut();
            let rr = r.get_or_insert_with(|| VelloCpuImageRenderer::new(w, h));
            rr.resize(w, h);
            rr.reset();
            rr.render(
                |s| {
                    if let Some(b) = &base {
                        s.draw_image(ImageBrush::new(b.clone()).with_quality(ImageQuality::Low).as_ref(), Affine::IDENTITY);
                    }
                    scene.replay(s, Affine::IDENTITY);
                },
                &mut buf,
            );
        });
        self.base = Some(bytes_image(Arc::new(buf), w, h, ImageAlphaType::AlphaPremultiplied));
        self.pending = false;
        self.version += 1;
    }

    /// The pixels as they are now (premultiplied), `None` if the canvas is empty.
    pub fn image(&mut self) -> Option<ImageData> {
        self.flush();
        self.base.clone()
    }

    /// The scene Blitz draws: the bitmap, one image, scaled to the box the layout gave.
    pub fn paint(&mut self, width: u32, height: u32) -> Scene {
        let mut s = Scene::new();
        if let Some(img) = self.image() {
            let tf = Affine::scale_non_uniform(width as f64 / self.w.max(1) as f64, height as f64 / self.h.max(1) as f64);
            let quality = if width == self.w && height == self.h { ImageQuality::Low } else { ImageQuality::Medium };
            s.draw_image(ImageBrush::new(img).with_quality(quality).as_ref(), tf);
        }
        s
    }

    // ---------------------------------------------------------------------------------------------------------
    // Drawing

    fn tint(&self, s: &Style) -> Paint {
        match s {
            Style::Color(c) => Paint::Solid(if self.st.alpha < 1.0 { c.multiply_alpha(self.st.alpha) } else { *c }),
            Style::Paint(p) => match &**p {
                Paint::Gradient(g) => Paint::Gradient(if self.st.alpha < 1.0 { g.clone().multiply_alpha(self.st.alpha) } else { g.clone() }),
                Paint::Image(i) => Paint::Image(if self.st.alpha < 1.0 { i.clone().multiply_alpha(self.st.alpha) } else { i.clone() }),
                other => other.clone(),
            },
        }
    }

    fn stroke_style(&self) -> Stroke {
        let mut s = Stroke::new(self.st.lw).with_join(self.st.join).with_caps(self.st.cap).with_miter_limit(self.st.miter);
        if !self.st.dash.is_empty() {
            s = s.with_dashes(self.st.dash_off, self.st.dash.iter().copied());
        }
        s
    }

    /// Everything drawn goes through here: with a composite operation of its own it gets a layer.
    fn draw(&mut self, f: impl FnOnce(&mut Scene, &State)) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        self.sync_layers();
        self.pending = true;
        self.version += 1;
        if self.st.shadow_warned {
            self.warn("shadow", "canvas: shadowBlur / shadowColor are not drawn in pleamar");
            self.st.shadow_warned = false;
        }
        if self.st.comp == BlendMode::new(Mix::Normal, Compose::SrcOver) {
            f(&mut self.scene, &self.st);
        } else {
            let all = Rect::new(0.0, 0.0, self.w as f64, self.h as f64);
            self.scene.push_layer(Fill::NonZero, self.st.comp, 1.0, Affine::IDENTITY, &all, None, None);
            f(&mut self.scene, &self.st);
            self.scene.pop_layer();
        }
    }

    fn fill_shape(&mut self, shape: &impl peniko::kurbo::Shape, rule: Fill) {
        let p = self.tint(&self.st.fill.clone());
        self.draw(|s, st| s.fill(rule, st.tf, &p, None, shape, AntiAliasing::Enabled));
    }

    fn stroke_shape(&mut self, shape: &impl peniko::kurbo::Shape) {
        let p = self.tint(&self.st.stroke.clone());
        let stroke = self.stroke_style();
        self.draw(|s, st| s.stroke(&stroke, st.tf, &p, None, shape, AntiAliasing::Enabled));
    }

    /// `clearRect`: a full clear drops everything recorded (and the bitmap) instead of drawing over it.
    fn clear_rect(&mut self, r: Rect) {
        if self.st.clips.is_empty() && self.st.tf == Affine::IDENTITY && r.x0 <= 0.0 && r.y0 <= 0.0 && r.x1 >= self.w as f64 && r.y1 >= self.h as f64 {
            self.scene.reset();
            self.base = None;
            self.pending = false;
            self.layers = 0;
            self.version += 1;
            return;
        }
        if self.w == 0 || self.h == 0 {
            return;
        }
        self.sync_layers();
        self.pending = true;
        self.version += 1;
        let tf = self.st.tf;
        self.scene.push_layer(Fill::NonZero, BlendMode::new(Mix::Normal, Compose::Clear), 1.0, tf, &r, None, None);
        self.scene.fill(Fill::NonZero, tf, Color::BLACK, None, &r, AntiAliasing::Enabled);
        self.scene.pop_layer();
    }

    fn font_parts(&self) -> (f32, String, f32, bool) {
        parse_font(&self.st.font)
    }

    fn layout(&self, text: &str) -> Option<parley::Layout<[u8; 4]>> {
        use parley::style::{FontFamily, FontStyle, FontWeight, StyleProperty};
        let (size, family, weight, italic) = self.font_parts();
        let fonts = FONTS.with(|f| f.borrow_mut().get_or_insert_with(parley::FontContext::default).clone());
        let mut fonts = fonts;
        // Parley keeps a context of its own per call; the fonts are the document's (shared inside).
        LAYOUT.with(|l| {
            let mut l = l.borrow_mut();
            let mut b = l.ranged_builder(&mut fonts, text, 1.0, true);
            b.push_default(StyleProperty::FontSize(size));
            b.push_default(StyleProperty::FontFamily(FontFamily::Source(family.into())));
            b.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
            if italic {
                b.push_default(StyleProperty::FontStyle(FontStyle::Italic));
            }
            if self.st.letter_spacing != 0.0 {
                b.push_default(StyleProperty::LetterSpacing(self.st.letter_spacing));
            }
            let mut lay = b.build(text);
            lay.break_all_lines(None);
            Some(lay)
        })
    }

    /// `[width, ascent above the baseline, descent below, left, right, fontAscent, fontDescent]`.
    pub fn measure(&self, text: &str) -> [f64; 7] {
        match self.layout(text) {
            Some(l) => {
                let w = l.full_width() as f64;
                let (_, asc, desc) = vmetrics(&l);
                let ox = match self.st.align {
                    1 => w / 2.0,
                    2 => w,
                    _ => 0.0,
                };
                [w, asc, desc, ox, w - ox, asc, desc]
            }
            None => {
                let size = self.font_parts().0 as f64;
                let w = text.chars().count() as f64 * size * 0.55;
                [w, size * 0.8, size * 0.2, 0.0, w, size * 0.8, size * 0.2]
            }
        }
    }

    fn text(&mut self, text: &str, x: f64, y: f64, max: Option<f64>, stroke: bool) {
        if text.is_empty() || self.w == 0 {
            return;
        }
        let Some(l) = self.layout(text) else { return };
        let w = l.full_width() as f64;
        let (base, asc, desc) = vmetrics(&l);
        let squeeze = match max {
            Some(m) if m > 0.0 && w > m => m / w,
            Some(m) if m <= 0.0 => return,
            _ => 1.0,
        };
        let ox = match self.st.align {
            1 => x - w * squeeze / 2.0,
            2 => x - w * squeeze,
            _ => x,
        };
        // textBaseline: 0 alphabetic, 1 top/hanging, 2 middle, 3 bottom/ideographic
        let oy = match self.st.baseline {
            1 => y - (base - asc),
            2 => y - (base - (asc - desc) / 2.0),
            3 => y - (base + desc),
            _ => y - base,
        };
        let tf0 = Affine::translate((ox, oy)) * Affine::scale_non_uniform(squeeze, 1.0);
        let paint = self.tint(&if stroke { self.st.stroke.clone() } else { self.st.fill.clone() });
        let lw = Stroke::new(self.st.lw).with_join(self.st.join).with_caps(self.st.cap).with_miter_limit(self.st.miter);
        self.draw(|s, st| {
            let tf = st.tf * tf0;
            for line in l.lines() {
                for item in line.items() {
                    let parley::PositionedLayoutItem::GlyphRun(run) = item else { continue };
                    let r = run.run();
                    let coords: &[i16] = bytemuck::cast_slice(r.normalized_coords());
                    let glyphs = run.positioned_glyphs().map(|g| Glyph { id: g.id as _, x: g.x, y: g.y });
                    if stroke {
                        s.draw_glyphs(r.font(), r.font_size(), GlyphPixelSnap::None, coords, Vec2::ZERO, &lw, &paint, 1.0, tf, None, glyphs, AntiAliasing::Enabled);
                    } else {
                        s.draw_glyphs(r.font(), r.font_size(), GlyphPixelSnap::Baseline, coords, Vec2::ZERO, Fill::NonZero, &paint, 1.0, tf, None, glyphs, AntiAliasing::Enabled);
                    }
                }
            }
        });
    }

    /// `drawImage`: the source rectangle of `src` into the destination rectangle, under the transform.
    pub fn draw_image(&mut self, src: &ImageData, s: [f64; 4], d: [f64; 4]) {
        let (sw, sh) = (src.width as f64, src.height as f64);
        if sw <= 0.0 || sh <= 0.0 || d[2] == 0.0 || d[3] == 0.0 || s[2] == 0.0 || s[3] == 0.0 {
            return;
        }
        let brush_tf = Affine::translate((d[0], d[1])) * Affine::scale_non_uniform(d[2] / s[2], d[3] / s[3]) * Affine::translate((-s[0], -s[1]));
        let mut brush = ImageBrush::new(src.clone()).with_quality(self.st.quality);
        if self.st.alpha < 1.0 {
            brush = brush.multiply_alpha(self.st.alpha);
        }
        let dest = Rect::new(d[0], d[1], d[0] + d[2], d[1] + d[3]).abs();
        let paint = Paint::Image(brush);
        self.draw(|sc, st| sc.fill(Fill::NonZero, st.tf, &paint, Some(brush_tf), &dest, AntiAliasing::Enabled));
    }

    /// `putImageData`: replaces the pixels (no transform, no clip, no compositing).
    pub fn put(&mut self, straight: &[u8], w: u32, h: u32, dx: i64, dy: i64) {
        self.flush();
        if self.w == 0 || self.h == 0 {
            return;
        }
        let mut cur: Vec<u8> = match self.base.take() {
            Some(b) => b.data.data().to_vec(),
            None => vec![0u8; self.w as usize * self.h as usize * 4],
        };
        for row in 0..h as i64 {
            let y = dy + row;
            if y < 0 || y >= self.h as i64 {
                continue;
            }
            for col in 0..w as i64 {
                let x = dx + col;
                if x < 0 || x >= self.w as i64 {
                    continue;
                }
                let si = ((row as usize) * w as usize + col as usize) * 4;
                let di = ((y as usize) * self.w as usize + x as usize) * 4;
                let a = straight[si + 3] as u32;
                for k in 0..3 {
                    cur[di + k] = ((straight[si + k] as u32 * a + 127) / 255) as u8;
                }
                cur[di + 3] = a as u8;
            }
        }
        self.base = Some(bytes_image(Arc::new(cur), self.w, self.h, ImageAlphaType::AlphaPremultiplied));
        self.version += 1;
    }

    /// `getImageData`: straight RGBA8 of a rectangle (outside the canvas it is transparent black).
    pub fn get(&mut self, x: i64, y: i64, w: u32, h: u32) -> Vec<u8> {
        self.flush();
        let mut out = vec![0u8; w as usize * h as usize * 4];
        let Some(b) = &self.base else { return out };
        let src = b.data.data();
        for row in 0..h as i64 {
            let sy = y + row;
            if sy < 0 || sy >= self.h as i64 {
                continue;
            }
            for col in 0..w as i64 {
                let sx = x + col;
                if sx < 0 || sx >= self.w as i64 {
                    continue;
                }
                let si = ((sy as usize) * self.w as usize + sx as usize) * 4;
                let di = ((row as usize) * w as usize + col as usize) * 4;
                let a = src[si + 3] as u32;
                if a == 255 {
                    out[di..di + 4].copy_from_slice(&src[si..si + 4]);
                } else if a > 0 {
                    for k in 0..3 {
                        out[di + k] = ((src[si + k] as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                    out[di + 3] = a as u8;
                }
            }
        }
        out
    }

    // ---------------------------------------------------------------------------------------------------------
    // The page's calls

    /// A property of the context. Returns whether the value was one the canvas takes (a wrong one is ignored).
    pub fn set(&mut self, prop: &str, n: f64, s: &str) -> bool {
        match prop {
            "fillStyle" | "strokeStyle" => match color(s) {
                Some(c) => {
                    if prop == "fillStyle" {
                        self.st.fill = Style::Color(c)
                    } else {
                        self.st.stroke = Style::Color(c)
                    }
                    true
                }
                None => false,
            },
            "lineWidth" => n.is_finite() && n > 0.0 && {
                self.st.lw = n;
                true
            },
            "lineCap" => {
                self.st.cap = match s {
                    "butt" => Cap::Butt,
                    "round" => Cap::Round,
                    "square" => Cap::Square,
                    _ => return false,
                };
                true
            }
            "lineJoin" => {
                self.st.join = match s {
                    "miter" => Join::Miter,
                    "round" => Join::Round,
                    "bevel" => Join::Bevel,
                    _ => return false,
                };
                true
            }
            "miterLimit" => n.is_finite() && n > 0.0 && {
                self.st.miter = n;
                true
            },
            "globalAlpha" => (0.0..=1.0).contains(&n) && {
                self.st.alpha = n as f32;
                true
            },
            "lineDashOffset" => n.is_finite() && {
                self.st.dash_off = n;
                true
            },
            "font" => {
                if s.trim().is_empty() {
                    return false;
                }
                self.st.font = s.to_string();
                true
            }
            "textAlign" => {
                self.st.align = match s {
                    "start" | "left" => 0,
                    "center" => 1,
                    "end" | "right" => 2,
                    _ => return false,
                };
                true
            }
            "textBaseline" => {
                self.st.baseline = match s {
                    "alphabetic" => 0,
                    "top" | "hanging" => 1,
                    "middle" => 2,
                    "bottom" | "ideographic" => 3,
                    _ => return false,
                };
                true
            }
            "globalCompositeOperation" => match composite(s) {
                Some(b) => {
                    self.st.comp = b;
                    true
                }
                None => false,
            },
            "imageSmoothingEnabled" => {
                self.st.smooth = n != 0.0;
                self.st.quality = if self.st.smooth { ImageQuality::Medium } else { ImageQuality::Low };
                true
            }
            "imageSmoothingQuality" => {
                if self.st.smooth {
                    self.st.quality = match s {
                        "low" => ImageQuality::Low,
                        "high" => ImageQuality::High,
                        _ => ImageQuality::Medium,
                    };
                }
                true
            }
            "letterSpacing" => {
                self.st.letter_spacing = s.trim().strip_suffix("px").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
                true
            }
            "shadowBlur" | "shadowOffsetX" | "shadowOffsetY" | "shadowColor" => {
                // The shadow is not drawn: said once when something is drawn with one that would show.
                if (prop == "shadowBlur" && n > 0.0) || (prop == "shadowOffsetX" && n != 0.0) || (prop == "shadowOffsetY" && n != 0.0) {
                    self.st.shadow_warned = true;
                }
                true
            }
            // `direction`, `fontKerning`, `fontStretch`, `fontVariantCaps`, `textRendering`, `wordSpacing`, `filter`: kept by the
            // JS side, not drawn differently.
            _ => true,
        }
    }

    pub fn set_dash(&mut self, a: &[f64]) {
        if a.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return;
        }
        let mut d = a.to_vec();
        if d.len() % 2 == 1 {
            d.extend_from_slice(a);
        }
        self.st.dash = if d.iter().all(|v| *v == 0.0) { Vec::new() } else { d };
    }

    pub fn set_style(&mut self, fill: bool, p: Paint) {
        let s = Style::Paint(Rc::new(p));
        if fill {
            self.st.fill = s
        } else {
            self.st.stroke = s
        }
    }

    pub fn op(&mut self, name: &str, a: &[f64], s: &str) -> f64 {
        let g = |i: usize| a.get(i).copied().unwrap_or(0.0);
        match name {
            "save" => self.stack.push(self.st.clone()),
            "restore" => {
                if let Some(old) = self.stack.pop() {
                    // Clips the state leaves go now; what stays is `sync_layers`' business.
                    while self.layers > old.clips.len() {
                        self.scene.pop_layer();
                        self.layers -= 1;
                    }
                    self.st = old;
                }
            }
            "reset" => {
                self.resize(self.w, self.h);
            }
            "resetTransform" => self.st.tf = Affine::IDENTITY,
            "beginPath" => self.path = BezPath::new(),
            "closePath" => {
                if !self.path.elements().is_empty() {
                    self.path.close_path()
                }
            }
            "moveTo" => {
                if a.iter().take(2).all(|v| v.is_finite()) {
                    self.path.move_to((g(0), g(1)))
                }
            }
            "lineTo" => {
                if a.iter().take(2).all(|v| v.is_finite()) {
                    if self.path.elements().is_empty() {
                        self.path.move_to((g(0), g(1)))
                    } else {
                        self.path.line_to((g(0), g(1)))
                    }
                }
            }
            "bezierCurveTo" => {
                if a.iter().take(6).all(|v| v.is_finite()) {
                    if self.path.elements().is_empty() {
                        self.path.move_to((g(0), g(1)))
                    }
                    self.path.curve_to((g(0), g(1)), (g(2), g(3)), (g(4), g(5)))
                }
            }
            "quadraticCurveTo" => {
                if a.iter().take(4).all(|v| v.is_finite()) {
                    if self.path.elements().is_empty() {
                        self.path.move_to((g(0), g(1)))
                    }
                    self.path.quad_to((g(0), g(1)), (g(2), g(3)))
                }
            }
            "rect" => {
                let (x, y, w, h) = (g(0), g(1), g(2), g(3));
                if a.iter().take(4).all(|v| v.is_finite()) {
                    self.path.move_to((x, y));
                    self.path.line_to((x + w, y));
                    self.path.line_to((x + w, y + h));
                    self.path.line_to((x, y + h));
                    self.path.close_path();
                    self.path.move_to((x, y));
                }
            }
            "roundRect" => {
                let r = Rect::new(g(0), g(1), g(0) + g(2), g(1) + g(3)).abs();
                let max = (r.width() / 2.0).min(r.height() / 2.0);
                let c = |v: f64| v.clamp(0.0, max.max(0.0));
                let radii = RoundedRectRadii::new(c(g(4)), c(g(5)), c(g(6)), c(g(7)));
                self.path.extend(RoundedRect::from_rect(r, radii).path_elements(0.1));
            }
            "arc" | "ellipse" => {
                let (cx, cy) = (g(0), g(1));
                let (rx, ry, rot, a0, a1, ccw) = if name == "arc" { (g(2), g(2), 0.0, g(3), g(4), g(5) != 0.0) } else { (g(2), g(3), g(4), g(5), g(6), g(7) != 0.0) };
                if !a.iter().all(|v| v.is_finite()) || rx < 0.0 || ry < 0.0 {
                    return 0.0;
                }
                let tau = std::f64::consts::TAU;
                let mut sweep = a1 - a0;
                if !ccw {
                    sweep = if sweep >= tau { tau } else { sweep.rem_euclid(tau) };
                } else {
                    sweep = if sweep <= -tau { -tau } else { -((-sweep).rem_euclid(tau)) };
                }
                let arc = KArc::new(Point::new(cx, cy), Vec2::new(rx, ry), a0, sweep, rot);
                let mut it = arc.path_elements(0.1);
                if let Some(PathEl::MoveTo(p)) = it.next() {
                    if self.path.elements().is_empty() {
                        self.path.move_to(p)
                    } else {
                        self.path.line_to(p)
                    }
                }
                self.path.extend(it);
            }
            "arcTo" => {
                let p1 = Point::new(g(0), g(1));
                let (p2, r) = (Point::new(g(2), g(3)), g(4));
                let cur = match self.path.current_position() {
                    Some(c) => c,
                    None => {
                        self.path.move_to(p1);
                        return 0.0;
                    }
                };
                let v0 = cur - p1;
                let v2 = p2 - p1;
                let (l0, l2) = (v0.hypot(), v2.hypot());
                if r <= 0.0 || l0 == 0.0 || l2 == 0.0 || v0.cross(v2).abs() < 1e-9 {
                    self.path.line_to(p1);
                } else {
                    let (u0, u2) = (v0 / l0, v2 / l2);
                    let ang = u0.dot(u2).clamp(-1.0, 1.0).acos();
                    let d = r / (ang / 2.0).tan();
                    let t0 = p1 + u0 * d;
                    let t1 = p1 + u2 * d;
                    let c = p1 + (u0 + u2).normalize() * (r / (ang / 2.0).sin());
                    let a0 = (t0 - c).atan2();
                    let a1 = (t1 - c).atan2();
                    let mut sweep = a1 - a0;
                    while sweep > std::f64::consts::PI {
                        sweep -= std::f64::consts::TAU
                    }
                    while sweep < -std::f64::consts::PI {
                        sweep += std::f64::consts::TAU
                    }
                    self.path.line_to(t0);
                    let arc = KArc::new(c, Vec2::new(r, r), a0, sweep, 0.0);
                    self.path.extend(arc.path_elements(0.1).skip(1));
                }
            }
            "addSvg" => {
                if let Ok(p) = BezPath::from_svg(s) {
                    self.path.extend(p.elements().iter().copied());
                }
            }
            "savePath" => self.saved_paths.push(std::mem::take(&mut self.path)),
            "restorePath" => self.path = self.saved_paths.pop().unwrap_or_default(),
            "fill" => {
                let p = self.path.clone();
                self.fill_shape(&p, if s == "evenodd" { Fill::EvenOdd } else { Fill::NonZero });
            }
            "stroke" => {
                let p = self.path.clone();
                self.stroke_shape(&p);
            }
            "clip" => {
                let mut p = self.path.clone();
                // The clip of the spec is the interior by the rule: evenodd paths are made into their nonzero outline.
                if s == "evenodd" {
                    self.warn("clip-evenodd", "canvas: clip('evenodd') is clipped by the nonzero rule in pleamar");
                }
                if p.elements().is_empty() {
                    // An empty path clips everything.
                    p.move_to((0.0, 0.0));
                }
                self.st.clips.push(Rc::new((self.st.tf, p)));
                self.sync_layers();
            }
            "fillRect" => {
                if a.iter().take(4).all(|v| v.is_finite()) {
                    self.fill_shape(&Rect::new(g(0), g(1), g(0) + g(2), g(1) + g(3)).abs(), Fill::NonZero)
                }
            }
            "strokeRect" => {
                if a.iter().take(4).all(|v| v.is_finite()) {
                    self.stroke_shape(&Rect::new(g(0), g(1), g(0) + g(2), g(1) + g(3)))
                }
            }
            "clearRect" => self.clear_rect(Rect::new(g(0), g(1), g(0) + g(2), g(1) + g(3)).abs()),
            "translate" => self.st.tf *= Affine::translate((g(0), g(1))),
            "scale" => self.st.tf *= Affine::scale_non_uniform(g(0), g(1)),
            "rotate" => self.st.tf *= Affine::rotate(g(0)),
            "transform" => self.st.tf *= Affine::new([g(0), g(1), g(2), g(3), g(4), g(5)]),
            "setTransform" => self.st.tf = Affine::new([g(0), g(1), g(2), g(3), g(4), g(5)]),
            "setLineDash" => self.set_dash(a),
            "fillText" => self.text(s, g(0), g(1), a.get(2).copied(), false),
            "strokeText" => self.text(s, g(0), g(1), a.get(2).copied(), true),
            "isPointInPath" => {
                let inv = self.st.tf.inverse();
                let p = inv * Point::new(g(0), g(1));
                let mut path = self.path.clone();
                if !path.elements().is_empty() {
                    path.close_path();
                }
                return if path.contains(p) { 1.0 } else { 0.0 };
            }
            "isPointInStroke" => {
                let inv = self.st.tf.inverse();
                let p = inv * Point::new(g(0), g(1));
                let outline = peniko::kurbo::stroke(self.path.elements().iter().copied(), &self.stroke_style(), &Default::default(), 0.1);
                return if outline.contains(p) { 1.0 } else { 0.0 };
            }
            "getTransform" => {}
            other => {
                let _ = other;
            }
        }
        0.0
    }

    pub fn transform(&self) -> [f64; 6] {
        self.st.tf.as_coeffs()
    }
}

/// (baseline from the top of the first line, font ascent, font descent) of a layout.
fn vmetrics(l: &parley::Layout<[u8; 4]>) -> (f64, f64, f64) {
    let Some(line) = l.lines().next() else { return (0.0, 0.0, 0.0) };
    let base = line.metrics().baseline as f64;
    match line.runs().next() {
        Some(r) => (base, r.font_metrics().ascent as f64, r.font_metrics().descent as f64),
        None => (base, base, 0.0),
    }
}

/// The bytes of a typed array of the page, copied (nothing runs JavaScript while the borrow lives).
fn bytes_of(a: &TypedArray<'_, u8>) -> Option<Vec<u8>> {
    // SAFETY: the slice is copied at once; no JavaScript runs while it is alive.
    unsafe { a.as_bytes().map(|b| b.to_vec()) }
}

fn composite(s: &str) -> Option<BlendMode> {
    let c = |m, c| Some(BlendMode::new(m, c));
    match s {
        "source-over" => c(Mix::Normal, Compose::SrcOver),
        "source-in" => c(Mix::Normal, Compose::SrcIn),
        "source-out" => c(Mix::Normal, Compose::SrcOut),
        "source-atop" => c(Mix::Normal, Compose::SrcAtop),
        "destination-over" => c(Mix::Normal, Compose::DestOver),
        "destination-in" => c(Mix::Normal, Compose::DestIn),
        "destination-out" => c(Mix::Normal, Compose::DestOut),
        "destination-atop" => c(Mix::Normal, Compose::DestAtop),
        "lighter" => c(Mix::Normal, Compose::PlusLighter),
        "copy" => c(Mix::Normal, Compose::Copy),
        "xor" => c(Mix::Normal, Compose::Xor),
        "multiply" => c(Mix::Multiply, Compose::SrcOver),
        "screen" => c(Mix::Screen, Compose::SrcOver),
        "overlay" => c(Mix::Overlay, Compose::SrcOver),
        "darken" => c(Mix::Darken, Compose::SrcOver),
        "lighten" => c(Mix::Lighten, Compose::SrcOver),
        "color-dodge" => c(Mix::ColorDodge, Compose::SrcOver),
        "color-burn" => c(Mix::ColorBurn, Compose::SrcOver),
        "hard-light" => c(Mix::HardLight, Compose::SrcOver),
        "soft-light" => c(Mix::SoftLight, Compose::SrcOver),
        "difference" => c(Mix::Difference, Compose::SrcOver),
        "exclusion" => c(Mix::Exclusion, Compose::SrcOver),
        "hue" => c(Mix::Hue, Compose::SrcOver),
        "saturation" => c(Mix::Saturation, Compose::SrcOver),
        "color" => c(Mix::Color, Compose::SrcOver),
        "luminosity" => c(Mix::Luminosity, Compose::SrcOver),
        _ => None,
    }
}

/// `"italic bold 12px/1.2 'Helvetica Neue', Arial, sans-serif"` → (size in px, family list, weight, italic).
fn parse_font(f: &str) -> (f32, String, f32, bool) {
    let mut weight = 400.0f32;
    let mut italic = false;
    let toks: Vec<&str> = f.split_whitespace().collect();
    for (i, t) in toks.iter().enumerate() {
        let head = t.split('/').next().unwrap_or(t);
        let size = [("px", 1.0), ("pt", 4.0 / 3.0), ("em", 16.0), ("rem", 16.0), ("pc", 16.0)]
            .iter()
            .find_map(|(u, k)| head.strip_suffix(u).and_then(|v| v.parse::<f32>().ok()).map(|v| v * k))
            .or_else(|| head.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()).map(|v| v * 0.16))
            .or_else(|| match head {
                "xx-small" => Some(9.0),
                "x-small" => Some(10.0),
                "small" => Some(13.0),
                "medium" => Some(16.0),
                "large" => Some(18.0),
                "x-large" => Some(24.0),
                "xx-large" => Some(32.0),
                _ => None,
            });
        if let Some(px) = size {
            let family = toks[i + 1..].join(" ");
            return (px.max(0.0), if family.is_empty() { "sans-serif".into() } else { family }, weight, italic);
        }
        match *t {
            "bold" => weight = 700.0,
            "bolder" => weight = 700.0,
            "lighter" => weight = 300.0,
            "italic" | "oblique" => italic = true,
            n => {
                if let Ok(v) = n.parse::<f32>() {
                    weight = v.clamp(1.0, 1000.0)
                }
            }
        }
    }
    (10.0, "sans-serif".into(), weight, italic)
}

// ---------------------------------------------------------------------------------------------------------------
// The widget

pub struct CanvasWidget(pub Rc<RefCell<Canvas>>);

impl Widget for CanvasWidget {
    fn intrinsic_sizes(&self) -> blitz_dom::IntrinsicSizes {
        let c = self.0.borrow();
        blitz_dom::IntrinsicSizes { width: Some(c.w as f32), height: Some(c.h as f32), ratio: if c.h > 0 { Some(c.w as f32 / c.h as f32) } else { None } }
    }

    fn attribute_changed(&mut self, name: &str, _old: Option<&str>, new: Option<&str>) {
        if name != "width" && name != "height" {
            return;
        }
        let mut c = self.0.borrow_mut();
        let v = new.and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v >= 0.0).map(|v| v as u32).unwrap_or(if name == "width" { 300 } else { 150 });
        let (w, h) = if name == "width" { (v, c.h) } else { (c.w, v) };
        c.resize(w, h);
    }

    fn paint(&mut self, _r: &mut dyn anyrender::RenderContext, _s: &ComputedStyles, width: u32, height: u32, _scale: f64) -> Scene {
        self.0.borrow_mut().paint(width, height)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Natives

/// The canvases of a view, by the node they are the content of (weak: the widget owns the canvas).
#[derive(Default)]
pub struct Canvases {
    map: HashMap<NodeId, Weak<RefCell<Canvas>>>,
    /// Pictures of `<img>` nodes that are not in the document: Blitz only loads those that are, so each waits
    /// inside a hidden holder (image, holder) until it has arrived.
    held: Vec<(NodeId, NodeId)>,
}

fn nid(x: f64) -> NodeId {
    NodeId::from_u64(x as u64)
}

/// Does this node have a canvas (the page asked a context of it)?
pub(crate) fn has(sh: &Shared, n: NodeId) -> bool {
    sh.canvases.borrow().map.get(&n).is_some_and(|w| w.strong_count() > 0)
}

fn canvas_of(sh: &Shared, id: f64) -> Option<Rc<RefCell<Canvas>>> {
    sh.canvases.borrow().map.get(&nid(id)).and_then(|w| w.upgrade())
}

/// Make the widget of a `<canvas>` node if it has none. Returns false if the node is not a canvas or it will not fit.
fn ensure(sh: &Shared, id: f64) -> bool {
    if canvas_of(sh, id).is_some() {
        return true;
    }
    let n = nid(id);
    let (w, h) = {
        let d = sh.doc.borrow();
        let Some(e) = d.get_node(n).and_then(|x| x.element_data()) else { return false };
        if &*e.name.local != "canvas" {
            return false;
        }
        let dim = |name: &str, def: u32| e.attrs().iter().find(|a| &*a.name.local == name).and_then(|a| a.value.trim().parse::<f64>().ok()).filter(|v| *v >= 0.0).map(|v| v as u32).unwrap_or(def);
        (dim("width", 300), dim("height", 150))
    };
    let Some(cv) = Canvas::new(w, h) else {
        sh.log(super::LogLevel::Warn, "canvas: the canvases of this view would go over 16 megapixels");
        return false;
    };
    let cv = Rc::new(RefCell::new(cv));
    sh.canvases.borrow_mut().map.insert(n, Rc::downgrade(&cv));
    sh.doc.borrow_mut().mutate().set_custom_widget(n, Box::new(CanvasWidget(cv)));
    true
}

fn source_of_node(sh: &Shared, id: f64) -> Option<Source> {
    if let Some(cv) = canvas_of(sh, id) {
        return Some(Source::Canvas(cv.borrow_mut().image()));
    }
    let d = sh.doc.borrow();
    let e = d.get_node(nid(id))?.element_data()?;
    let r = e.raster_image_data()?;
    Some(Source::Straight(bytes_image(Arc::new(r.data.data().to_vec()), r.width, r.height, ImageAlphaType::Alpha)))
}

fn straight_image(bytes: &[u8], w: u32, h: u32) -> Option<ImageData> {
    if w == 0 || h == 0 || bytes.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    Some(bytes_image(Arc::new(bytes[..(w as usize) * (h as usize) * 4].to_vec()), w, h, ImageAlphaType::Alpha))
}

fn pattern_extend(rep: &str) -> (Extend, Extend) {
    match rep {
        "repeat-x" => (Extend::Repeat, Extend::Pad),
        "repeat-y" => (Extend::Pad, Extend::Repeat),
        "no-repeat" => (Extend::Pad, Extend::Pad),
        _ => (Extend::Repeat, Extend::Repeat),
    }
}

/// A gradient the page described: `{"k":"linear"|"radial"|"conic","c":[…],"s":[[offset,"colour"],…]}`.
fn gradient_of(spec: &serde_json::Value) -> Option<Gradient> {
    let k = spec.get("k")?.as_str()?;
    let c: Vec<f64> = spec.get("c")?.as_array()?.iter().filter_map(|v| v.as_f64()).collect();
    let mut stops: Vec<(f32, Color)> = spec.get("s")?.as_array()?.iter().filter_map(|st| Some((st.get(0)?.as_f64()? as f32, color(st.get(1)?.as_str()?)?))).collect();
    stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let g = match (k, c.len()) {
        ("linear", 4) => Gradient::new_linear((c[0], c[1]), (c[2], c[3])),
        ("radial", 6) => Gradient::new_two_point_radial((c[0], c[1]), c[2] as f32, (c[3], c[4]), c[5] as f32),
        ("conic", 3) => Gradient::new_sweep((c[1], c[2]), c[0] as f32, c[0] as f32 + std::f32::consts::TAU),
        _ => return None,
    };
    let stops: Vec<peniko::ColorStop> = stops.into_iter().map(|(o, col)| peniko::ColorStop::from((o.clamp(0.0, 1.0), col))).collect();
    // A gradient with no stops draws nothing (transparent black); one with a stop is that colour everywhere.
    if stops.is_empty() {
        return Some(Gradient::new_linear((0.0, 0.0), (1.0, 0.0)).with_stops([peniko::ColorStop::from((0.0, Color::TRANSPARENT))].as_slice()));
    }
    Some(g.with_stops(stops.as_slice()))
}

pub(crate) fn install<'js>(ctx: &Ctx<'js>, sh: &Rc<Shared>, n: &Object<'js>) -> rquickjs::Result<()> {
    macro_rules! f {
        ($name:expr, $func:expr) => {
            n.set($name, Function::new(ctx.clone(), $func)?.with_name($name)?)?;
        };
    }
    let s = sh.clone();
    f!("cvEnsure", move |id: f64| -> bool { ensure(&s, id) });

    // The page's calls: `(node, op, numbers, text)`. Drawing marks the document changed.
    let s = sh.clone();
    f!("cv", move |id: f64, op: String, a: Vec<f64>, t: String| -> f64 {
        let Some(cv) = canvas_of(&s, id) else { return 0.0 };
        let mut c = cv.borrow_mut();
        let r = c.op(&op, &a, &t);
        let notes = std::mem::take(&mut c.notes);
        drop(c);
        s.dirty.set(true);
        for m in notes {
            s.log(super::LogLevel::Warn, &m);
        }
        r
    });
    let s = sh.clone();
    f!("cvSet", move |id: f64, prop: String, v: f64, t: String| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let mut c = cv.borrow_mut();
        let r = c.set(&prop, v, &t);
        let notes = std::mem::take(&mut c.notes);
        drop(c);
        for m in notes {
            s.log(super::LogLevel::Warn, &m);
        }
        r
    });
    // `canvas.width = …` / `canvas.height = …` through the property (the attribute path goes through the widget).
    let s = sh.clone();
    f!("cvMeasure", move |id: f64, t: String| -> Vec<f64> {
        match canvas_of(&s, id) {
            Some(cv) => cv.borrow().measure(&t).to_vec(),
            None => vec![0.0; 7],
        }
    });
    let s = sh.clone();
    f!("cvTransform", move |id: f64| -> Vec<f64> { canvas_of(&s, id).map(|c| c.borrow().transform().to_vec()).unwrap_or_else(|| vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]) });
    let s = sh.clone();
    f!("cvSize", move |id: f64| -> Vec<f64> { canvas_of(&s, id).map(|c| vec![c.borrow().w as f64, c.borrow().h as f64]).unwrap_or_else(|| vec![0.0, 0.0]) });

    let s = sh.clone();
    f!("cvGet", move |ctx: Ctx<'js>, id: f64, x: f64, y: f64, w: f64, h: f64| -> rquickjs::Result<ArrayBuffer<'js>> {
        let (w, h) = (w.max(0.0) as u32, h.max(0.0) as u32);
        let bytes = match canvas_of(&s, id) {
            Some(cv) if (w as u64) * (h as u64) <= (64 << 20) => cv.borrow_mut().get(x as i64, y as i64, w, h),
            _ => vec![0u8; (w.min(8192) as usize) * (h.min(8192) as usize) * 4],
        };
        ArrayBuffer::new(ctx, bytes)
    });
    let s = sh.clone();
    f!("cvPut", move |id: f64, data: TypedArray<'js, u8>, w: f64, h: f64, x: f64, y: f64| {
        let Some(cv) = canvas_of(&s, id) else { return };
        let Some(bytes) = bytes_of(&data) else { return };
        let (w, h) = (w as u32, h as u32);
        if bytes.len() < (w as usize) * (h as usize) * 4 {
            return;
        }
        cv.borrow_mut().put(&bytes, w, h, x as i64, y as i64);
        s.dirty.set(true);
    });

    // A gradient or pattern as the fill or the stroke.
    let s = sh.clone();
    f!("cvGradient", move |id: f64, fill: bool, spec: String| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let Some(g) = serde_json::from_str::<serde_json::Value>(&spec).ok().as_ref().and_then(gradient_of) else { return false };
        cv.borrow_mut().set_style(fill, Paint::Gradient(g));
        true
    });
    // The pattern of a node (canvas or img), or of pixels the page holds.
    let s = sh.clone();
    f!("cvPatternNode", move |id: f64, fill: bool, src: f64, rep: String| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let img = match source_of_node(&s, src) {
            Some(Source::Canvas(Some(i))) | Some(Source::Straight(i)) => i,
            _ => return false,
        };
        let (x, y) = pattern_extend(&rep);
        cv.borrow_mut().set_style(fill, Paint::Image(ImageBrush { image: img, sampler: ImageSampler::new().with_x_extend(x).with_y_extend(y) }));
        true
    });
    let s = sh.clone();
    f!("cvPatternData", move |id: f64, fill: bool, data: TypedArray<'js, u8>, w: f64, h: f64, rep: String| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let Some(img) = bytes_of(&data).and_then(|b| straight_image(&b, w as u32, h as u32)) else { return false };
        let (x, y) = pattern_extend(&rep);
        cv.borrow_mut().set_style(fill, Paint::Image(ImageBrush { image: img, sampler: ImageSampler::new().with_x_extend(x).with_y_extend(y) }));
        true
    });

    // `drawImage` from a node (a canvas or an `<img>`): the source rect and the destination rect, `(sx, sy, sw, sh, dx, dy, dw, dh)`;
    // a source width of 0 means the whole image. Returns false if the node has no pixels yet.
    let s = sh.clone();
    f!("cvDrawNode", move |id: f64, src: f64, r: Vec<f64>| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let img = match source_of_node(&s, src) {
            Some(Source::Canvas(Some(i))) | Some(Source::Straight(i)) => i,
            Some(Source::Canvas(None)) => return true,
            None => return false,
        };
        let g = |i: usize| r.get(i).copied().unwrap_or(0.0);
        let sr = if g(2) > 0.0 && g(3) > 0.0 { [g(0), g(1), g(2), g(3)] } else { [0.0, 0.0, img.width as f64, img.height as f64] };
        let dr = if g(6) != 0.0 || g(7) != 0.0 { [g(4), g(5), g(6), g(7)] } else { [g(4), g(5), sr[2], sr[3]] };
        cv.borrow_mut().draw_image(&img, sr, dr);
        s.dirty.set(true);
        true
    });
    let s = sh.clone();
    f!("cvDrawData", move |id: f64, data: TypedArray<'js, u8>, w: f64, h: f64, r: Vec<f64>| -> bool {
        let Some(cv) = canvas_of(&s, id) else { return false };
        let Some(img) = bytes_of(&data).and_then(|b| straight_image(&b, w as u32, h as u32)) else { return false };
        let g = |i: usize| r.get(i).copied().unwrap_or(0.0);
        let sr = if g(2) > 0.0 && g(3) > 0.0 { [g(0), g(1), g(2), g(3)] } else { [0.0, 0.0, w, h] };
        let dr = if g(6) != 0.0 || g(7) != 0.0 { [g(4), g(5), g(6), g(7)] } else { [g(4), g(5), sr[2], sr[3]] };
        cv.borrow_mut().draw_image(&img, sr, dr);
        s.dirty.set(true);
        true
    });
    // The pixels of a node, straight alpha, for `createImageBitmap`: `[w, h]` then the data through `cvNodePixels`.
    let s = sh.clone();
    f!("cvNodeSize", move |src: f64| -> Vec<f64> {
        match source_of_node(&s, src) {
            Some(Source::Canvas(Some(i))) | Some(Source::Straight(i)) => vec![i.width as f64, i.height as f64],
            _ => vec![0.0, 0.0],
        }
    });
    let s = sh.clone();
    f!("cvNodePixels", move |ctx: Ctx<'js>, src: f64| -> rquickjs::Result<ArrayBuffer<'js>> {
        let bytes = match canvas_of(&s, src) {
            Some(cv) => {
                let (w, h) = (cv.borrow().w, cv.borrow().h);
                cv.borrow_mut().get(0, 0, w, h)
            }
            None => match source_of_node(&s, src) {
                Some(Source::Straight(i)) => i.data.data().to_vec(),
                _ => Vec::new(),
            },
        };
        ArrayBuffer::new(ctx, bytes)
    });
    // The natural size of an `<img>` (0×0 while it has not loaded).
    let s = sh.clone();
    f!("imgSize", move |id: f64| -> Vec<f64> {
        let d = s.doc.borrow();
        match d.get_node(nid(id)).and_then(|n| n.element_data()).and_then(|e| e.raster_image_data()) {
            Some(r) => vec![r.width as f64, r.height as f64],
            None => vec![0.0, 0.0],
        }
    });

    // Has the picture of an `<img>` arrived? What the net provider answered is taken into the document first.
    let s = sh.clone();
    f!("imgState", move |id: f64| -> i32 {
        let mut d = s.doc.borrow_mut();
        d.handle_messages();
        i32::from(d.get_node(nid(id)).and_then(|n| n.element_data()).and_then(|e| e.raster_image_data()).is_some())
    });

    // `new Image()` lives outside the document, where Blitz does not load pictures: park it in a hidden holder
    // while it comes (the page never gets to see the holder in that time but through the tree walkers).
    let s = sh.clone();
    f!("imgHold", move |id: f64| {
        let img = nid(id);
        let mut d = s.doc.borrow_mut();
        if d.get_node(img).is_none_or(|n| n.flags.is_in_document() || n.parent.is_some()) {
            return;
        }
        let root = d.root_element().id;
        let mut m = d.mutate();
        let holder = m.create_element(super::natives::qual("", "div"), Vec::new());
        m.set_attribute(holder, super::natives::qual("", "style"), "display:none");
        m.append_children(root, &[holder]);
        m.append_children(holder, &[img]);
        drop(m);
        s.canvases.borrow_mut().held.push((img, holder));
    });
    let s = sh.clone();
    f!("imgRelease", move |id: f64| {
        let img = nid(id);
        let Some(at) = s.canvases.borrow().held.iter().position(|(i, _)| *i == img) else { return };
        let (_, holder) = s.canvases.borrow_mut().held.remove(at);
        let mut d = s.doc.borrow_mut();
        let mut m = d.mutate();
        if m.doc.get_node(img).is_some_and(|n| n.parent == Some(holder)) {
            m.remove_node(img);
        }
        m.remove_and_drop_node(holder);
    });

    let s = sh.clone();
    f!("cvToDataURL", move |id: f64, kind: String, _q: f64| -> String {
        let Some(cv) = canvas_of(&s, id) else { return "data:,".into() };
        let (w, h) = (cv.borrow().w, cv.borrow().h);
        if w == 0 || h == 0 {
            return "data:,".into();
        }
        let px = cv.borrow_mut().get(0, 0, w, h);
        encode_data_url(&px, w, h, &kind)
    });
    Ok(())
}

fn encode_data_url(px: &[u8], w: u32, h: u32, kind: &str) -> String {
    let mut out = Vec::new();
    let img = image::RgbaImage::from_raw(w, h, px.to_vec());
    let (mime, ok) = match (kind, img) {
        ("image/jpeg", Some(i)) => ("image/jpeg", image::DynamicImage::ImageRgba8(i).to_rgb8().write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg).is_ok()),
        ("image/webp", Some(i)) => ("image/webp", i.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::WebP).is_ok()),
        (_, Some(i)) => ("image/png", i.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).is_ok()),
        _ => ("image/png", false),
    };
    if !ok {
        return "data:,".into();
    }
    format!("data:{mime};base64,{}", base64(&out))
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_font_shorthand_is_read() {
        assert_eq!(parse_font("12px sans-serif"), (12.0, "sans-serif".into(), 400.0, false));
        assert_eq!(parse_font("italic bold 14px/1.2 'Helvetica Neue', Arial"), (14.0, "'Helvetica Neue', Arial".into(), 700.0, true));
        assert_eq!(parse_font("1.5em serif").0, 24.0);
        assert_eq!(parse_font("600 9pt sans-serif").2, 600.0);
    }

    #[test]
    fn a_rect_is_drawn_and_read_back() {
        let mut c = Canvas::new(8, 8).unwrap();
        c.set("fillStyle", 0.0, "#ff0000");
        c.op("fillRect", &[2.0, 2.0, 4.0, 4.0], "");
        let px = c.get(0, 0, 8, 8);
        let at = |x: usize, y: usize| &px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(at(3, 3), &[255, 0, 0, 255]);
        assert_eq!(at(0, 0), &[0, 0, 0, 0]);
        c.op("clearRect", &[0.0, 0.0, 8.0, 8.0], "");
        assert_eq!(c.get(3, 3, 1, 1), vec![0, 0, 0, 0]);
    }

    #[test]
    fn a_clip_ends_with_its_restore() {
        let mut c = Canvas::new(10, 10).unwrap();
        c.set("fillStyle", 0.0, "#00ff00");
        c.op("save", &[], "");
        c.op("rect", &[0.0, 0.0, 5.0, 10.0], "");
        c.op("clip", &[], "");
        c.op("fillRect", &[0.0, 0.0, 10.0, 10.0], "");
        c.op("restore", &[], "");
        c.op("fillRect", &[8.0, 0.0, 2.0, 2.0], "");
        assert_eq!(c.get(2, 5, 1, 1), vec![0, 255, 0, 255]);
        assert_eq!(c.get(7, 5, 1, 1), vec![0, 0, 0, 0], "outside the clip");
        assert_eq!(c.get(9, 0, 1, 1), vec![0, 255, 0, 255], "after the restore the clip is gone");
    }

    #[test]
    fn what_was_drawn_stays_between_rasters() {
        let mut c = Canvas::new(4, 4).unwrap();
        c.set("fillStyle", 0.0, "#0000ff");
        c.op("fillRect", &[0.0, 0.0, 2.0, 2.0], "");
        assert_eq!(c.get(0, 0, 1, 1), vec![0, 0, 255, 255]);
        c.set("fillStyle", 0.0, "#ff0000");
        c.op("fillRect", &[2.0, 2.0, 2.0, 2.0], "");
        assert_eq!(c.get(0, 0, 1, 1), vec![0, 0, 255, 255], "the first rect is still there");
        assert_eq!(c.get(3, 3, 1, 1), vec![255, 0, 0, 255]);
    }

    #[test]
    fn put_then_get_gives_the_same_pixels() {
        let mut c = Canvas::new(4, 4).unwrap();
        c.put(&[10, 20, 30, 255, 1, 2, 3, 128], 2, 1, 1, 1);
        let g = c.get(1, 1, 2, 1);
        assert_eq!(&g[..4], &[10, 20, 30, 255]);
        assert!((g[7] as i32 - 128).abs() == 0);
        assert!((g[4] as i32 - 1).abs() <= 1 && (g[5] as i32 - 2).abs() <= 1);
    }

    #[test]
    fn the_pixels_of_all_canvases_have_a_ceiling() {
        let a = Canvas::new(4000, 4000).unwrap();
        assert!(Canvas::new(4000, 4000).is_none(), "32 MP are over the budget");
        drop(a);
        assert!(Canvas::new(4000, 4000).is_some(), "and the budget comes back when a canvas goes");
    }
}
