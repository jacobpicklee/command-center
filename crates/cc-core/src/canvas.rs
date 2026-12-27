//! Drawing. One software Direct2D target is shared by every surface: creating a GPU device would cost
//! about 50 MB, and this draws a full bar in well under a millisecond.

use crate::queue::Id;
use crate::theme::{self, Color};
use crate::{Image, Rect};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows::core::{HSTRING, Result, w};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Bold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

/// How a piece of text looks. `Style::new(14.0, theme::TEXT).bold().center()`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub color: Color,
    pub weight: Weight,
    align: Align,
}

impl Style {
    pub const fn new(size: f32, color: Color) -> Style {
        Style { size, color, weight: Weight::Regular, align: Align::Left }
    }
    pub const fn bold(self) -> Style {
        Style { weight: Weight::Bold, ..self }
    }
    pub const fn center(self) -> Style {
        Style { align: Align::Center, ..self }
    }
    pub const fn right(self) -> Style {
        Style { align: Align::Right, ..self }
    }
    pub const fn color(self, color: Color) -> Style {
        Style { color, ..self }
    }
}

/// A picture ready to draw. Cheap to clone. Only for the UI thread; other threads pass [`Image`].
#[derive(Clone)]
pub struct Bitmap(ID2D1Bitmap);

impl Bitmap {
    pub fn new(image: &Image) -> Result<Bitmap> {
        let gfx = Gfx::get()?;
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: PIXELS, dpiX: 96.0, dpiY: 96.0 };
        let size = D2D_SIZE_U { width: image.w, height: image.h };
        debug_assert_eq!(image.bgra.len(), (image.w * image.h * 4) as usize);
        unsafe { gfx.target.CreateBitmap(size, Some(image.bgra.as_ptr().cast()), image.w * 4, &props) }.map(Bitmap)
    }
}

/// Width of one line of text in logical pixels, for layouts worked out before drawing.
pub fn measure(text: &str, style: &Style) -> f32 {
    Gfx::get().map_or(0.0, |g| g.measure(text, style))
}

/// The height `Canvas::paragraph` would use, for layouts worked out before drawing.
pub fn paragraph_height(text: &str, w: f32, style: &Style, max_lines: usize) -> f32 {
    Gfx::get().ok().and_then(|g| g.wrap(text, w, style, max_lines)).map_or(0.0, |l| height(&l))
}

const PIXELS: D2D1_PIXEL_FORMAT =
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

type Format = (IDWriteTextFormat, IDWriteInlineObject);

pub(crate) struct Gfx {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    formats: RefCell<HashMap<(u32, Weight), Format>>,
}

thread_local! {
    /// Never released: that would happen while the process exits, when Direct2D is already gone, and end it with
    /// an error.
    static GFX: Cell<Option<&'static Gfx>> = const { Cell::new(None) };
}

impl Gfx {
    pub(crate) fn get() -> Result<&'static Gfx> {
        if let Some(gfx) = GFX.get() {
            return Ok(gfx);
        }
        let gfx = &*Box::leak(Box::new(Gfx::create()?));
        GFX.set(Some(gfx));
        Ok(gfx)
    }

    fn create() -> Result<Gfx> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: PIXELS,
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            // ClearType needs an opaque background, and these windows are see-through.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&d2d(theme::TEXT), None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Gfx { target, brush, write, formats: RefCell::default() })
        }
    }

    fn format(&self, style: &Style) -> Result<Format> {
        let key = ((style.size * 10.0) as u32, style.weight);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let weight = match style.weight {
            Weight::Regular => DWRITE_FONT_WEIGHT_MEDIUM,
            Weight::Bold => DWRITE_FONT_WEIGHT_BOLD,
        };
        let made = unsafe {
            let format = self.write.CreateTextFormat(
                &HSTRING::from(theme::FONT),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size,
                w!("en-us"),
            )?;
            let dots = self.write.CreateEllipsisTrimmingSign(&format)?;
            (format, dots)
        };
        self.formats.borrow_mut().insert(key, made.clone());
        Ok(made)
    }

    fn layout(&self, text: &str, style: &Style, w: f32, h: f32, wrap: bool) -> Result<IDWriteTextLayout> {
        let (format, dots) = self.format(style)?;
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.write.CreateTextLayout(&utf16, &format, w.max(0.0), h.max(0.0))?;
            for range in icons(text) {
                layout.SetFontFamilyName(&HSTRING::from(theme::ICON_FONT), range)?;
            }
            layout.SetTextAlignment(match style.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            if wrap {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            } else {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                layout.SetTrimming(&trim, &dots)?;
            }
            Ok(layout)
        }
    }

    fn measure(&self, text: &str, style: &Style) -> f32 {
        // Aligned to anything but the left, the width drowns in the size of the box.
        let style = Style { align: Align::Left, ..*style };
        self.layout(text, &style, f32::MAX, 100.0, false).map_or(0.0, |l| width(&l))
    }

    /// Text broken into lines of width `w`. What goes beyond `max_lines` is replaced by "…".
    fn wrap(&self, text: &str, w: f32, style: &Style, max_lines: usize) -> Option<IDWriteTextLayout> {
        let lay_out = |text: &str| self.layout(text, style, w, 10_000.0, true).ok();
        let layout = lay_out(text)?;
        let mut count = line_count(&layout);
        if count as usize <= max_lines {
            return Some(layout);
        }
        let mut lines = vec![DWRITE_LINE_METRICS::default(); count as usize];
        unsafe { layout.GetLineMetrics(Some(&mut lines), &mut count) }.ok()?;
        let keep: u32 = lines.iter().take(max_lines).map(|l| l.length).sum();
        let utf16: Vec<u16> = text.encode_utf16().take(keep as usize).collect();
        let mut cut = String::from_utf16_lossy(&utf16);
        loop {
            cut.truncate(cut.trim_end().len());
            let layout = lay_out(&format!("{cut}…"))?;
            // On a full last line the dots need the place of a letter or two.
            if line_count(&layout) as usize <= max_lines || cut.pop().is_none() {
                return Some(layout);
            }
        }
    }

    /// Runs `paint` against `dib` and returns the clickable areas it declared.
    pub(crate) fn paint(
        &self,
        dib: &Dib,
        scale: f32,
        hover: Option<Id>,
        pressed: Option<Id>,
        paint: impl FnOnce(&Canvas),
    ) -> Result<Vec<(Id, Rect)>> {
        let size = Rect::new(0.0, 0.0, dib.w as f32 / scale, dib.h as f32 / scale);
        unsafe {
            self.target.BindDC(dib.dc, &RECT { left: 0, top: 0, right: dib.w, bottom: dib.h })?;
            self.target.SetDpi(96.0 * scale, 96.0 * scale);
            self.target.BeginDraw();
            self.target.Clear(None);
        }
        let canvas =
            Canvas { gfx: self, scale, bounds: size, clip: Cell::new(size), hits: RefCell::default(), hover, pressed };
        // A panic must not leave the shared target between BeginDraw and EndDraw.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paint(&canvas)));
        let ended = unsafe { self.target.EndDraw(None, None) };
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
        ended?;
        Ok(canvas.hits.into_inner())
    }
}

/// What a paint function draws on. Coordinates are logical pixels.
pub struct Canvas<'a> {
    gfx: &'a Gfx,
    scale: f32,
    bounds: Rect,
    clip: Cell<Rect>,
    hits: RefCell<Vec<(Id, Rect)>>,
    hover: Option<Id>,
    pressed: Option<Id>,
}

impl Canvas<'_> {
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Makes `r` clickable as `id`. Areas declared later lie on top.
    pub fn hit(&self, id: Id, r: Rect) {
        let r = r.intersect(&self.clip.get());
        if r.w > 0.0 && r.h > 0.0 {
            self.hits.borrow_mut().push((id, r));
        }
    }
    pub fn is_hover(&self, id: Id) -> bool {
        self.hover == Some(id)
    }
    pub fn is_pressed(&self, id: Id) -> bool {
        self.pressed == Some(id) && self.is_hover(id)
    }

    pub fn fill(&self, r: Rect, radius: f32, color: Color) {
        unsafe {
            let brush = self.brush(color);
            if radius <= 0.0 {
                self.gfx.target.FillRectangle(&r.d2d(), brush);
            } else {
                self.gfx.target.FillRoundedRectangle(&rounded(r, radius), brush);
            }
        }
    }

    /// A 1 px line just inside the edge of `r`.
    pub fn outline(&self, r: Rect, radius: f32, color: Color) {
        unsafe {
            let r = rounded(r.inset(0.5, 0.5), (radius - 0.5).max(0.0));
            self.gfx.target.DrawRoundedRectangle(&r, self.brush(color), 1.0, None);
        }
    }

    /// One line, vertically centred in `r`, cut off with "…" when too long.
    pub fn text(&self, text: &str, r: Rect, style: Style) {
        if let Ok(layout) = self.gfx.layout(text, &style, r.w, r.h, false) {
            self.draw_layout(&layout, r, style.color);
        }
    }

    /// Like `text`, with the characters at `hits` (char indices) in another colour.
    pub fn text_marked(&self, text: &str, r: Rect, style: Style, hits: &[usize], mark: Color) {
        let Ok(layout) = self.gfx.layout(text, &style, r.w, r.h, false) else { return };
        if !hits.is_empty()
            && let Ok(brush) = unsafe { self.gfx.target.CreateSolidColorBrush(&d2d(mark), None) }
        {
            let mut at = 0;
            for (i, c) in text.chars().enumerate() {
                let length = c.len_utf16() as u32;
                if hits.contains(&i) {
                    let range = DWRITE_TEXT_RANGE { startPosition: at, length };
                    let _ = unsafe { layout.SetDrawingEffect(&brush, range) };
                }
                at += length;
            }
        }
        self.draw_layout(&layout, r, style.color);
    }

    /// Wrapped text from the top left of `r`, at most `max_lines` lines. Returns the height used.
    pub fn paragraph(&self, text: &str, r: Rect, style: Style, max_lines: usize) -> f32 {
        let Some(layout) = self.gfx.wrap(text, r.w, &style, max_lines) else { return 0.0 };
        self.draw_layout(&layout, r, style.color);
        height(&layout)
    }

    pub fn measure(&self, text: &str, style: &Style) -> f32 {
        self.gfx.measure(text, style)
    }

    /// A Nerd Font icon in the middle of `r`.
    pub fn glyph(&self, glyph: char, r: Rect, size: f32, color: Color) {
        self.text(glyph.encode_utf8(&mut [0; 4]), r, Style::new(size, color).center());
    }

    pub fn bitmap(&self, bitmap: &Bitmap, r: Rect, opacity: f32) {
        unsafe {
            let mode = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
            self.gfx.target.DrawBitmap(&bitmap.0, Some(&r.d2d()), opacity, mode, None);
        }
    }

    /// Every pixel of the bitmap `times` as large, sharp, from the top left of `r`. `times` is in physical pixels.
    pub fn pixels(&self, bitmap: &Bitmap, r: Rect, times: u32) {
        let on = |v: f32| (v * self.scale).round() / self.scale;
        unsafe {
            let size = bitmap.0.GetPixelSize();
            let side = |n: u32| (n * times) as f32 / self.scale;
            let to = Rect::new(on(r.x), on(r.y), side(size.width), side(size.height));
            let mode = D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
            self.gfx.target.DrawBitmap(&bitmap.0, Some(&to.d2d()), 1.0, mode, None);
        }
    }

    /// Draws with everything outside `r` cut off, also for clicks. For scrolling lists.
    pub fn clipped(&self, r: Rect, draw: impl FnOnce(&Self)) {
        /// Undone also when `draw` panics: Direct2D drops the whole picture if one is missing.
        struct Clip<'a, 'b>(&'a Canvas<'b>, Rect);
        impl Drop for Clip<'_, '_> {
            fn drop(&mut self) {
                unsafe { self.0.gfx.target.PopAxisAlignedClip() };
                self.0.clip.set(self.1);
            }
        }
        unsafe { self.gfx.target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
        let _clip = Clip(self, self.clip.replace(r.intersect(&self.clip.get())));
        draw(self);
    }

    // Shared looks, so every module matches.

    /// Fills the whole surface as a popup or panel.
    pub fn panel(&self) {
        self.fill(self.bounds, theme::RADIUS, theme::BASE);
        self.outline(self.bounds, theme::RADIUS, theme::BORDER);
    }

    /// Clickable area with a background while hovered. Draw the content on top.
    pub fn button(&self, id: Id, r: Rect) {
        self.hit(id, r);
        if self.is_pressed(id) {
            self.fill(r, theme::RADIUS_SMALL, theme::SURFACE1);
        } else if self.is_hover(id) {
            self.fill(r, theme::RADIUS_SMALL, theme::SURFACE0);
        }
    }

    /// An on/off switch, 36 by 20, centred in `r`.
    pub fn switch(&self, id: Id, r: Rect, on: bool) {
        let track = r.center(36.0, 20.0);
        self.hit(id, r);
        self.fill(track, 10.0, if on { theme::ACCENT } else { theme::SURFACE1 });
        let x = if on { track.right() - 17.0 } else { track.x + 3.0 };
        self.fill(Rect::new(x, track.y + 3.0, 14.0, 14.0), 7.0, if on { theme::CRUST } else { theme::SUBTEXT0 });
    }

    /// A horizontal slider; `value` is 0 to 1. Feed `Down` and `Drag` positions to `slider_value`.
    pub fn slider(&self, id: Id, r: Rect, value: f32) {
        self.hit(id, r);
        let track = r.center(r.w, 6.0);
        self.fill(track, 3.0, theme::SURFACE1);
        let filled = Rect::new(track.x, track.y, (track.w * value.clamp(0.0, 1.0)).max(6.0), track.h);
        self.fill(filled, 3.0, theme::ACCENT);
        let size = if self.is_hover(id) { 14.0 } else { 10.0 };
        let knob = Rect::new((filled.right() - size / 2.0).min(track.right() - size), 0.0, size, size);
        self.fill(Rect { y: r.y + (r.h - size) / 2.0, ..knob }, size / 2.0, theme::TEXT);
    }

    pub fn slider_value(r: Rect, x: f32) -> f32 {
        if r.w <= 0.0 { 0.0 } else { ((x - r.x) / r.w).clamp(0.0, 1.0) }
    }

    fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.gfx.brush.SetColor(&d2d(color)) };
        &self.gfx.brush
    }

    fn draw_layout(&self, layout: &IDWriteTextLayout, r: Rect, color: Color) {
        // No options, as they cost memory that Direct2D never gives back: 6 MB for clipping to boxes between two
        // pixels, though the text already fits, and half a MB for every colour emoji.
        let options = D2D1_DRAW_TEXT_OPTIONS_NONE;
        // Letters look the same everywhere if they start on a whole pixel. Centred and right-aligned text does not
        // start at the edge of its box.
        let inside = metrics(layout).left;
        let x = ((r.x + inside) * self.scale).round() / self.scale - inside;
        unsafe { self.gfx.target.DrawTextLayout(Vector2 { x, y: r.y }, layout, self.brush(color), options) };
    }
}

/// Where `text` has icons. Windows does not look for private characters in other fonts by itself.
fn icons(text: &str) -> Vec<DWRITE_TEXT_RANGE> {
    let mut at = 0;
    let mut found = Vec::new();
    for c in text.chars() {
        let length = c.len_utf16() as u32;
        if matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}') {
            found.push(DWRITE_TEXT_RANGE { startPosition: at, length });
        }
        at += length;
    }
    found
}

fn metrics(layout: &IDWriteTextLayout) -> DWRITE_TEXT_METRICS {
    let mut m = DWRITE_TEXT_METRICS::default();
    let _ = unsafe { layout.GetMetrics(&mut m) };
    m
}
fn line_count(layout: &IDWriteTextLayout) -> u32 {
    let mut count = 0;
    // Fails with "buffer too small" while still reporting the count.
    let _ = unsafe { layout.GetLineMetrics(None, &mut count) };
    count
}
fn width(layout: &IDWriteTextLayout) -> f32 {
    metrics(layout).widthIncludingTrailingWhitespace.ceil()
}
fn height(layout: &IDWriteTextLayout) -> f32 {
    metrics(layout).height.ceil()
}

fn d2d(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}
fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }
}

/// A 32-bit memory bitmap with a device context, which Direct2D and GDI draw into. Starts out black and see-through.
pub struct Dib {
    pub dc: HDC,
    pub w: i32,
    pub h: i32,
    bits: *mut u8,
    bitmap: HBITMAP,
    before: HGDIOBJ,
}

// The device context is used by one thread at a time, as nothing here is shared.
unsafe impl Send for Dib {}

impl Dib {
    pub fn new(w: i32, h: i32) -> Result<Dib> {
        let (w, h) = (w.max(1), h.max(1));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => {
                    let before = SelectObject(dc, bitmap.into());
                    Ok(Dib { dc, w, h, bits: bits.cast(), bitmap, before })
                }
                Err(e) => {
                    let _ = DeleteDC(dc);
                    Err(e)
                }
            }
        }
    }
}

impl Dib {
    fn len(&self) -> usize {
        self.w as usize * self.h as usize * 4
    }

    /// BGRA, row by row from the top.
    pub fn bytes(&self) -> &[u8] {
        // GDI may still have work on this thread that has not reached the pixels.
        let _ = unsafe { GdiFlush() };
        unsafe { std::slice::from_raw_parts(self.bits, self.len()) }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        let _ = unsafe { GdiFlush() };
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len()) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measuring_ignores_the_alignment() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let style = Style::new(12.0, theme::TEXT);
        let left = measure("Ctrl+Tab", &style);
        assert!(left > 40.0, "{left}");
        assert_eq!(measure("Ctrl+Tab", &style.center()), left);
        assert_eq!(measure("Ctrl+Tab", &style.right()), left);
    }

    #[test]
    fn long_paragraphs_end_in_dots() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let gfx = Gfx::get().unwrap();
        let style = Style::new(12.0, theme::TEXT);
        // Room for ten letters and a little more.
        let w = measure("0123456789", &style) + 2.0;
        let shown = |text: &str, lines: usize| {
            let layout = gfx.wrap(text, w, &style, lines).unwrap();
            let mut end = line_count(&layout);
            let mut all = vec![DWRITE_LINE_METRICS::default(); end as usize];
            unsafe { layout.GetLineMetrics(Some(&mut all), &mut end) }.unwrap();
            (end, all.iter().map(|l| l.length).sum::<u32>())
        };
        assert_eq!(shown("eins\nzwei\ndrei", 3), (3, 14));
        assert_eq!(shown("eins\nzwei\ndrei\nvier", 3), (3, 15), "nothing but the fourth line goes");
        let (count, length) = shown("0123456789abcdefghij", 1);
        assert!(count == 1 && (6..=10).contains(&length), "as many letters as fit, and the dots: {length}");
        assert_eq!(shown("", 3).0, 1);
        assert_eq!(shown("a b c", 0).0, 1);
        assert_eq!(paragraph_height("a\nb\nc", w, &style, 2), paragraph_height("a\nb", w, &style, 2));
    }
}
