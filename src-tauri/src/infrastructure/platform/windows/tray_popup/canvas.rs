//! One top-down bitmap per popup. Native child controls copy their own area,
//! so hover, focus, clipped rows and the confirmation shade share one image.
use super::layout::{Bounds, Rect};
use image::RgbaImage;
use std::ptr::NonNull;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, RECT, SIZE},
        Graphics::{
            Direct2D::{self as d2d, Common},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{Error, Interface, Result, w},
};

impl From<Rect> for RECT {
    fn from(r: Rect) -> Self {
        Self {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        }
    }
}

fn rgb(argb: u32) -> COLORREF {
    COLORREF(argb.swap_bytes() >> 8)
}

pub(super) fn mix(bg: u32, fg: u32, alpha: u32) -> u32 {
    if alpha >= 255 {
        fg
    } else if alpha == 0 {
        bg
    } else {
        // Bias upwards by half an 8-bit unit to avoid a dark seam in flat fills.
        let per_channel =
            |s: u32| (((fg >> s) & 255) * alpha + ((bg >> s) & 255) * (255 - alpha) + 127) / 255;
        (per_channel(16) << 16) | (per_channel(8) << 8) | per_channel(0)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Font {
    Note,
    Text,
    Bold,
    Dialog,
    Heading,
    Shortcut,
    Label,
}

pub(super) struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    bits: NonNull<u32>,
    size: Bounds,
    fonts: [HFONT; 7],
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: deleting this private DC first releases all selected objects.
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
            for font in self.fonts {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

impl Canvas {
    pub fn create(size: Bounds) -> Result<Self> {
        if size.width <= 0 || size.height <= 0 {
            return Err(Error::from_thread());
        }
        let mut ptr = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.width,
                biHeight: -size.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the section is 32 bpp with a stride of exactly width * 4.
        // It and its DC are owned by this value and never leave the UI thread.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut ptr, None, 0)?;
            let Some(bits) = NonNull::new(ptr.cast::<u32>()) else {
                let _ = DeleteObject(bitmap.into());
                return Err(Error::from_thread());
            };
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                let _ = DeleteObject(bitmap.into());
                return Err(Error::from_thread());
            }
            let mut canvas = Self {
                dc,
                bitmap,
                bits,
                size,
                fonts: [HFONT::default(); 7],
            };
            if SelectObject(dc, bitmap.into()).is_invalid() {
                return Err(Error::from_thread());
            }
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(NULL_PEN));
            for (slot, (px, weight, face)) in canvas.fonts.iter_mut().zip([
                (12, 400, w!("Microsoft YaHei UI")),
                (13, 400, w!("Microsoft YaHei UI")),
                (13, 700, w!("Segoe UI")),
                (14, 400, w!("Microsoft YaHei UI")),
                (16, 700, w!("Microsoft YaHei UI")),
                (13, 700, w!("Consolas")),
                (12, 700, w!("Microsoft YaHei UI")),
            ]) {
                *slot = CreateFontW(
                    -size.px(px),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    face,
                );
                if slot.is_invalid() {
                    return Err(Error::from_thread());
                }
            }
            Ok(canvas)
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the checked, owned top-down DIB stays selected. Flush before
        // direct access, and borrow the bitmap exclusively while writing it.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(
                self.bits.as_ptr(),
                self.size.width as usize * self.size.height as usize,
            )
        }
    }

    pub fn paint(&self, hwnd: HWND, source: Rect) -> bool {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: BeginPaint/EndPaint are paired for the live HWND's WM_PAINT.
        unsafe {
            let dc = BeginPaint(hwnd, &mut paint);
            let painted = !dc.is_invalid()
                && BitBlt(
                    dc,
                    0,
                    0,
                    source.w,
                    source.h,
                    Some(self.dc),
                    source.x,
                    source.y,
                    SRCCOPY,
                )
                .is_ok();
            let _ = EndPaint(hwnd, &paint);
            painted
        }
    }

    pub fn fill(&self, r: Rect, radius: i32, color: u32) {
        if r.w == 0 || r.h == 0 {
            return;
        }
        // SAFETY: the stock brush and null pen are selected for this DC's lifetime.
        unsafe {
            SetDCBrushColor(self.dc, rgb(color));
            if radius == 0 {
                let _ = PatBlt(self.dc, r.x, r.y, r.w, r.h, PATCOPY);
            } else {
                let _ = RoundRect(
                    self.dc,
                    r.x,
                    r.y,
                    r.x + r.w + 1,
                    r.y + r.h + 1,
                    2 * radius,
                    2 * radius,
                );
            }
        }
    }

    pub fn outline(&self, r: Rect, color: u32, thickness: i32) {
        self.fill(Rect::new(r.x, r.y, r.w, thickness), 0, color);
        self.fill(
            Rect::new(r.x, r.y + r.h - thickness, r.w, thickness),
            0,
            color,
        );
        self.fill(Rect::new(r.x, r.y, thickness, r.h), 0, color);
        self.fill(
            Rect::new(r.x + r.w - thickness, r.y, thickness, r.h),
            0,
            color,
        );
    }

    pub fn measure(&self, text: &str, font: Font) -> i32 {
        let mut size = SIZE::default();
        // SAFETY: all fonts and the DC outlive this call.
        unsafe {
            SelectObject(self.dc, self.fonts[font as usize].into());
            let _ =
                GetTextExtentPoint32W(self.dc, &text.encode_utf16().collect::<Vec<_>>(), &mut size);
        }
        size.cx
    }

    pub fn text(&self, rect: Rect, text: &str, font: Font, color: u32, align: DRAW_TEXT_FORMAT) {
        if rect.w == 0 || rect.h == 0 || text.is_empty() {
            return;
        }
        let mut data = text.encode_utf16().collect::<Vec<_>>();
        let mut flags = align | DT_END_ELLIPSIS | DT_NOPREFIX;
        if !align.contains(DT_WORDBREAK) {
            flags |= DT_SINGLELINE | DT_VCENTER;
        }
        // SAFETY: the provided text and rectangle remain alive for this synchronous call.
        unsafe {
            SelectObject(self.dc, self.fonts[font as usize].into());
            SetTextColor(self.dc, rgb(color));
            DrawTextW(self.dc, &mut data, &mut rect.into(), flags);
        }
    }

    pub fn icon(&mut self, rect: Rect, image: &RgbaImage, tint: Option<u32>) {
        let (w, h) = (self.size.width, self.size.height);
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        let clip = rect.intersect(Rect::new(0, 0, w, h));
        let pixels = self.pixels();
        for y in clip.y..clip.y + clip.h {
            for x in clip.x..clip.x + clip.w {
                let Some(pixel) = image.get_pixel_checked((x - rect.x) as u32, (y - rect.y) as u32)
                else {
                    continue;
                };
                let p = pixel.0;
                let src = tint.unwrap_or_else(|| u32::from_be_bytes([0, p[0], p[1], p[2]]));
                let dst = &mut pixels[(y * w + x) as usize];
                *dst = mix(*dst, src, p[3] as u32);
            }
        }
    }

    pub fn shade(&mut self, dialog: Rect, overlay: u32, shadow: u32) {
        // --shadow-dialog uses a 48px blur (sigma 24px) and an 18px vertical
        // shift. Integrate the Gaussian once along each axis, off the hot path
        // for the task animation. The opaque dialog covers the interior.
        let size = self.size;
        let sigma = size.px(24) as f32;
        let coverage = |length, start, extent| {
            let cdf = |v: i32| {
                let t = v as f32 / sigma;
                0.5 * (1.0 + (0.7978846 * (t + 0.044715 * t.powi(3))).tanh())
            };
            (0..length)
                .map(|i| cdf(i - start) - cdf(i - start - extent))
                .collect::<Vec<_>>()
        };
        let x = coverage(size.width, dialog.x, dialog.w);
        let y = coverage(size.height, dialog.y + size.px(18), dialog.h);
        for (line, row) in self.pixels().chunks_exact_mut(size.width as usize).zip(y) {
            let alpha = row * (shadow >> 24) as f32;
            for (p, col) in line.iter_mut().zip(&x) {
                let base = mix(*p, overlay, overlay >> 24);
                *p = mix(base, shadow, (col * alpha) as u32);
            }
        }
    }

    pub fn ring(&mut self, rect: Rect, view: Rect, bg: u32, color: u32, phase: f32) {
        let w = self.size.width;
        let clip = rect
            .intersect(view)
            .intersect(Rect::new(0, 0, w, self.size.height));
        let rad = rect.w as f32 / 2.;
        let inner = rad - self.size.px(2) as f32;
        let (s, c) = (phase * std::f32::consts::TAU).sin_cos();
        let pixels = self.pixels();
        for y in clip.y..clip.y + clip.h {
            for x in clip.x..clip.x + clip.w {
                let u = (x - rect.x) as f32 + 0.5 - rad;
                let v = (y - rect.y) as f32 + 0.5 - rad;
                let d = u.hypot(v);
                let a = (rad + 0.5 - d).min(d - inner + 0.5);
                if a <= 0. {
                    continue;
                }
                let alpha = if u * (s + c) + v * (s - c) >= 0. {
                    255.
                } else {
                    51.
                };
                pixels[(y * w + x) as usize] = mix(bg, color, (a.min(1.) * alpha) as u32);
            }
        }
    }

    pub fn svg(&self, rect: Rect, data: &str) -> Result<()> {
        let size = Common::D2D_SIZE_F {
            width: rect.w as f32,
            height: rect.h as f32,
        };
        // SAFETY: Direct2D reads the in-memory XML stream synchronously. The
        // restricted AiIcon SVG has no WebView, scripting or external resolver.
        unsafe {
            let factory: d2d::ID2D1Factory =
                d2d::D2D1CreateFactory(d2d::D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&d2d::D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: Common::D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: Common::D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            })?;
            target.BindDC(self.dc, &rect.into())?;
            let ctx: d2d::ID2D1DeviceContext5 = target.cast()?;
            let stream = SHCreateMemStream(Some(data.as_bytes())).ok_or_else(Error::from_thread)?;
            let image = ctx.CreateSvgDocument(&stream, size)?;
            let root = image.GetRoot()?;
            for name in [w!("width"), w!("height")] {
                root.SetAttributeValue3(name, d2d::D2D1_SVG_ATTRIBUTE_STRING_TYPE_SVG, w!("100%"))?;
            }
            ctx.BeginDraw();
            ctx.DrawSvgDocument(&image);
            ctx.EndDraw(None, None)
        }
    }
}
