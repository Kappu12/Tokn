//! Small GDI+ drawing surface. All GDI resources live on the window thread.
#![allow(unsafe_op_in_unsafe_fn, clippy::too_many_arguments)]
use std::{
    collections::HashMap,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Graphics::{Gdi::*, GdiPlus::*},
    UI::WindowsAndMessaging::HICON,
};

pub type Color = u32;
pub fn point(x: f32, y: f32) -> PointF {
    PointF { X: x, Y: y }
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF {
        X: x,
        Y: y,
        Width: w,
        Height: h,
    }
}
pub struct Canvas {
    g: *mut GpGraphics,
    frosted: bool,
    format: *mut GpStringFormat,
    fonts: HashMap<(u8, bool), *mut GpFont>,
}
struct Brush(*mut GpBrush);
impl Drop for Brush {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteBrush(self.0);
        }
    }
}
struct Pen(*mut GpPen);
impl Drop for Pen {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePen(self.0);
        }
    }
}
fn solid(color: Color) -> Brush {
    unsafe {
        let mut b = null_mut();
        GdipCreateSolidFill(color, &mut b);
        Brush(b.cast())
    }
}
fn pen(color: Color, width: f32) -> Pen {
    unsafe {
        let mut p = null_mut();
        GdipCreatePen1(color, width, UnitPixel, &mut p);
        Pen(p)
    }
}
fn gradient(y: f32, height: f32, a: Color, b: Color) -> Brush {
    unsafe {
        let mut fill = null_mut();
        GdipCreateLineBrushFromRect(
            &rect(0., y, 390., height),
            a,
            b,
            LinearGradientModeVertical,
            WrapModeTileFlipY,
            &mut fill,
        );
        Brush(fill.cast())
    }
}
impl Canvas {
    pub unsafe fn new(dc: HDC, scale: f32) -> Self {
        let mut g = null_mut();
        GdipCreateFromHDC(dc, &mut g);
        Self::from_graphics(g, scale)
    }
    unsafe fn from_graphics(g: *mut GpGraphics, scale: f32) -> Self {
        GdipSetPageUnit(g, UnitPixel);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderAppend);
        let mut format = null_mut();
        GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut format);
        GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
        GdipSetStringFormatTrimming(format, StringTrimmingEllipsisCharacter);
        Self {
            g,
            frosted: false,
            format,
            fonts: HashMap::new(),
        }
    }
    pub fn background(&self, h: f32, opacity: u8) {
        unsafe {
            let alpha = if self.frosted {
                (opacity as u32 * 255 + 50) / 100
            } else {
                255
            } << 24;
            GdipFillRectangle(
                self.g,
                gradient(0., h, alpha | 0x29313e, alpha | 0x151820).0,
                -1.,
                -1.,
                392.,
                h + 2.,
            );
            GdipFillRectangle(
                self.g,
                gradient(0., 185., 0x16b8d5fa, 0x00b8d5fa).0,
                0.,
                0.,
                390.,
                184.,
            );
            let mut path = null_mut();
            GdipCreatePath(FillModeWinding, &mut path);
            for (x, y, angle) in [
                (0.55, 0.55, 180.),
                (350.45, 0.55, 270.),
                (350.45, h - 39.55, 0.),
                (0.55, h - 39.55, 90.),
            ] {
                GdipAddPathArc(path, x, y, 39., 39., angle, 90.);
            }
            GdipClosePathFigure(path);
            let edge = gradient(0., h, 0x64e4f1ff, 0x1c98bafe);
            let mut p = null_mut();
            GdipCreatePen2(edge.0, 1.05, UnitPixel, &mut p);
            GdipDrawPath(self.g, p, path);
            GdipDeletePen(p);
            GdipDeletePath(path);
        }
    }
    pub fn box_fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
        if w <= 0. || h <= 0. {
            return;
        }
        let r = r.min(w / 2.).min(h / 2.);
        unsafe {
            let b = solid(color);
            if r <= 0. {
                GdipFillRectangle(self.g, b.0, x, y, w, h);
                return;
            }
            let mut path = null_mut();
            GdipCreatePath(FillModeWinding, &mut path);
            let d = 2. * r;
            for (px, py, a) in [
                (x, y, 180.),
                (x + w - d, y, 270.),
                (x + w - d, y + h - d, 0.),
                (x, y + h - d, 90.),
            ] {
                GdipAddPathArc(path, px, py, d, d, a, 90.);
            }
            GdipClosePathFigure(path);
            GdipFillPath(self.g, b.0, path);
            GdipDeletePath(path);
        }
    }
    pub fn line(&self, x: f32, y: f32, u: f32, v: f32, width: f32, color: Color) {
        unsafe {
            GdipDrawLine(self.g, pen(color, width).0, x, y, u, v);
        }
    }
    pub fn arc(&self, x: f32, y: f32, d: f32, angle: f32, sweep: f32, width: f32, color: Color) {
        unsafe {
            GdipDrawArc(self.g, pen(color, width).0, x, y, d, d, angle, sweep);
        }
    }
    pub fn logo(&self, x: f32, y: f32) {
        for points in [
            [(4., 3.), (23., 3.), (20.5, 7.), (1.5, 7.)],
            [(9., 9.), (15., 9.), (8., 21.), (2., 21.)],
            [(17., 9.), (21., 9.), (16.5, 17.), (12.5, 17.)],
        ] {
            let p = points.map(|(u, v)| point(x + u, y + v));
            unsafe {
                GdipFillPolygon2(self.g, solid(0xfff6f7fa).0, p.as_ptr(), 4);
            }
        }
    }
    pub fn trend(&self, points: &[PointF], y: f32, color: Color) {
        let mut curve = Vec::with_capacity(points.len() * 8);
        curve.push(points[0]);
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            for i in 1..=8 {
                let t = i as f32 / 8.;
                let s = t * t * (3. - 2. * t);
                curve.push(point(a.X + (b.X - a.X) * t, a.Y + (b.Y - a.Y) * s));
            }
        }
        let count = curve.len() as i32;
        curve.push(point(366., y + 68.));
        curve.push(point(24., y + 68.));
        unsafe {
            GdipFillPolygon2(
                self.g,
                gradient(y, 68., 0x4490c8ff, 0x0090c8ff).0,
                curve.as_ptr(),
                count + 2,
            );
            GdipDrawLines(self.g, pen(color, 1.8).0, curve.as_ptr(), count);
        }
    }
    pub fn label(
        &mut self,
        s: &str,
        x: f32,
        cy: f32,
        w: f32,
        size: u8,
        bold: bool,
        right: bool,
        color: Color,
    ) {
        if s.is_empty() || w <= 0. {
            return;
        }
        unsafe {
            let font = *self.fonts.entry((size, bold)).or_insert_with(|| {
                let mut family = null_mut();
                let mut font = null_mut();
                let face = if bold {
                    windows_sys::w!("Segoe UI Semibold")
                } else {
                    windows_sys::w!("Segoe UI")
                };
                if GdipCreateFontFamilyFromName(face, null_mut(), &mut family) != 0 {
                    GdipGetGenericFontFamilySansSerif(&mut family);
                }
                GdipCreateFont(family, size as f32, FontStyleRegular, UnitPixel, &mut font);
                GdipDeleteFontFamily(family);
                font
            });
            let data: Vec<u16> = s.encode_utf16().collect();
            let h = size as f32 * 1.7;
            let pad = size as f32 / 6.;
            GdipSetStringFormatAlign(
                self.format,
                if right {
                    StringAlignmentFar
                } else {
                    StringAlignmentNear
                },
            );
            GdipDrawString(
                self.g,
                data.as_ptr(),
                data.len() as i32,
                font,
                &rect(x - pad, cy - h / 2., w + pad * 2., h),
                self.format,
                solid(color).0,
            );
        }
    }
    pub fn text(&mut self, s: &str, x: f32, y: f32, w: f32, size: u8, color: Color) {
        self.label(s, x, y, w, size, false, false, color)
    }
    pub fn end(&mut self, s: &str, x: f32, y: f32, w: f32, size: u8, color: Color) {
        self.label(s, x - w, y, w, size, false, true, color)
    }
    pub fn heading(&mut self, s: &str, y: f32) {
        self.label(s, 20., y, 148., 14, true, false, 0xfff6f7fa)
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts.values() {
                GdipDeleteFont(*font);
            }
            GdipDeleteStringFormat(self.format);
            GdipDeleteGraphics(self.g);
        }
    }
}
pub unsafe fn icon() -> HICON {
    let mut bitmap = null_mut();
    GdipCreateBitmapFromScan0(48, 48, 0, 0x26200a, null(), &mut bitmap);
    let mut g = null_mut();
    GdipGetImageGraphicsContext(bitmap.cast(), &mut g);
    let c = Canvas::from_graphics(g, 2.);
    c.box_fill(0., 0., 24., 24., 5., 0xff1d2330);
    c.logo(0., 0.);
    drop(c);
    let mut icon = null_mut();
    GdipCreateHICONFromBitmap(bitmap, &mut icon);
    GdipDisposeImage(bitmap.cast());
    icon
}

pub struct Buffer {
    pub dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    previous: HGDIOBJ,
}
impl Buffer {
    pub unsafe fn new(dc: HDC, w: i32, h: i32) -> Self {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let mut bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            bitmap = CreateCompatibleBitmap(dc, w, h);
        }

        let dc = CreateCompatibleDC(dc);
        let previous = SelectObject(dc, bitmap);
        Self {
            dc,
            bitmap,
            bits: bits.cast(),
            previous,
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

// Sample only the panel footprint when opening. GDI downsamples directly
// into a tiny color grid; there is no full-resolution desktop bitmap.
pub struct Frost {
    colors: Vec<u32>,
    width: i32,
    height: i32,
}
impl Frost {
    pub unsafe fn sample(x: i32, y: i32, w: i32, h: i32) -> Option<Self> {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let width = 24;
        let height = (h * width / w.max(1)).clamp(16, 60);
        let grid = Buffer::new(screen, width, height);
        SetStretchBltMode(grid.dc, HALFTONE);
        SetBrushOrgEx(grid.dc, 0, 0, null_mut());
        let ok = StretchBlt(grid.dc, 0, 0, width, height, screen, x, y, w, h, SRCCOPY);
        ReleaseDC(null_mut(), screen);
        if ok == 0 || grid.bits.is_null() {
            return None;
        }
        GdiFlush();
        let data = std::slice::from_raw_parts(grid.bits, (width * height) as usize);
        let mut colors = vec![0u32; data.len()];
        // Binomial weights in both axes soften the already averaged cells.
        let weights = [1u32, 4, 6, 4, 1];
        for row in 0..height {
            for col in 0..width {
                let mut rgb = [0u32; 3];
                for (j, wy) in weights.iter().enumerate() {
                    let sy = (row + j as i32 - 2).clamp(0, height - 1);
                    for (i, wx) in weights.iter().enumerate() {
                        let sx = (col + i as i32 - 2).clamp(0, width - 1);
                        let px = data[(sy * width + sx) as usize];
                        for (k, v) in rgb.iter_mut().enumerate() {
                            *v += ((px >> (8 * k)) & 255) * wx * wy;
                        }
                    }
                }
                colors[(row * width + col) as usize] =
                    0xff000000 | ((rgb[2] >> 8) << 16) | ((rgb[1] >> 8) << 8) | (rgb[0] >> 8);
            }
        }
        Some(Self {
            colors,
            width,
            height,
        })
    }
    pub unsafe fn paint(&mut self, c: &mut Canvas, h: f32) {
        let mut img = null_mut();
        if GdipCreateBitmapFromScan0(
            self.width,
            self.height,
            self.width * 4,
            0x26200a,
            self.colors.as_mut_ptr().cast(),
            &mut img,
        ) == 0
        {
            GdipSetInterpolationMode(c.g, InterpolationModeBilinear);
            c.frosted = GdipDrawImageRect(c.g, img.cast(), -12., -12., 414., h + 24.) == 0;
            GdipDisposeImage(img.cast());
        }
    }
}
