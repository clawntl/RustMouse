//! Draws the menu with Direct2D into a bitmap with transparency.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::f32::consts::{FRAC_PI_2, TAU};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::{INNER, MARGIN, Menu, OUTER, icon};

/// Half the space between two items.
const GAP: f32 = 2.5;
/// Height of the boxes texts are laid out in.
const HEIGHT: f32 = 100.0;
/// Rounding of the items' corners.
const CORNER: f32 = 7.0;
/// Width and height of an icon.
const ICON: f32 = 34.0;
/// Between an icon and its label.
const SPACE: f32 = 4.0;

/// 0xRRGGBB.
type Rgb = u32;

/// Colours of the menu.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    item: Rgb,
    hub: Rgb,
    text: Rgb,
    faint: Rgb,
    accent: Rgb,
}

impl Theme {
    pub const DARK: Self = Self {
        item: 0x2B2D31,
        hub: 0x1E1F22,
        text: 0xF2F3F5,
        faint: 0xA3A7AE,
        accent: 0x4C8DFF,
    };
    pub const LIGHT: Self = Self {
        item: 0xFBFBFC,
        hub: 0xEDEEF0,
        text: 0x1B1C1E,
        faint: 0x5E6269,
        accent: 0x1F6FEB,
    };

    /// Dark or light like the user's apps, with the user's accent colour.
    pub fn system() -> Self {
        let light = dword(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
        );
        let mut theme = if light == Some(1) {
            Self::LIGHT
        } else {
            Self::DARK
        };
        // 0xAABBGGRR.
        if let Some(c) = dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")) {
            let [r, g, b, _] = c.to_le_bytes();
            let c = u32::from_be_bytes([0, r, g, b]);
            // An accent the ring's own colour would not show.
            if (luminance(c) - luminance(theme.item)).abs() > 0.12 {
                theme.accent = c;
            }
        }
        theme
    }

    fn is_dark(&self) -> bool {
        luminance(self.item) < 0.5
    }

    /// The item under the pointer: a tint of the accent colour, so that text
    /// and icons stay readable.
    fn hover(&self) -> Rgb {
        let (a, b) = (self.item.to_be_bytes(), self.accent.to_be_bytes());
        u32::from_be_bytes([0, 1, 2, 3].map(|i| {
            let (a, b) = (f32::from(a[i]), f32::from(b[i]));
            (a + (b - a) * 0.24) as u8
        }))
    }
}

/// Perceived brightness, 0 to 1.
fn luminance(c: Rgb) -> f32 {
    let [_, r, g, b] = c.to_be_bytes().map(f32::from);
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

fn dword(key: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: NUL-terminated names; `value` has the four bytes `size` says.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(value)
}

fn color(c: Rgb, a: f32) -> D2D1_COLOR_F {
    let [_, r, g, b] = c.to_be_bytes().map(|v| f32::from(v) / 255.0);
    D2D1_COLOR_F { r, g, b, a }
}

/// A point at `radius` in the direction `angle` (0 up, clockwise).
/// Between two colours.
fn mix(from: Rgb, to: Rgb, part: f32) -> Rgb {
    [16, 8, 0].into_iter().fold(0, |c, shift| {
        let at = |c: Rgb| (c >> shift & 0xFF) as f32;
        let v = at(from) + (at(to) - at(from)) * part;
        c | (v.round() as Rgb) << shift
    })
}

fn polar(middle: f32, radius: f32, angle: f32) -> Vector2 {
    let (sin, cos) = (angle - FRAC_PI_2).sin_cos();
    Vector2 {
        x: middle + radius * cos,
        y: middle + radius * sin,
    }
}

/// How much each item is highlighted, from 0 to 1, on the way to its state.
#[derive(Debug, Clone, PartialEq)]
pub struct Glow(Vec<f32>);

impl Glow {
    /// At its end, with one item lit.
    pub fn of(count: usize, lit: Option<usize>) -> Self {
        Self((0..count).map(|i| f32::from(lit == Some(i))).collect())
    }

    /// Goes on by a part of the whole way. False if there was nothing to do.
    pub fn step(&mut self, lit: Option<usize>, part: f32) -> bool {
        let mut moved = false;
        for (i, glow) in self.0.iter_mut().enumerate() {
            let to = f32::from(lit == Some(i));
            let next = *glow + (to - *glow).clamp(-part, part);
            moved |= next != *glow;
            *glow = next;
        }
        moved
    }
}

/// A menu being drawn: the bitmap and everything needed to redraw it.
pub struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    /// Width and height in pixels.
    pub size: i32,
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    write: IDWriteFactory,
    theme: Theme,
    menu: Menu,
    /// The icons as premultiplied BGRA, and their size in pixels.
    icons: Vec<Option<Vec<u8>>>,
    icon_size: u32,
    scale: f32,
}

impl Canvas {
    /// `scale` is pixels per unit at 96 dpi.
    pub fn new(menu: Menu, theme: Theme, scale: f32) -> Result<Self> {
        let size = (2.0 * (OUTER + MARGIN) * scale).ceil() as i32;
        let icon_size = (ICON * scale).round() as u32;
        let dark = theme.is_dark();
        let icons = menu
            .items
            .iter()
            .map(|i| icon::draw(i.icon.as_deref()?, icon_size, dark))
            .collect();
        // SAFETY: plain creation calls; the objects are released in `drop`
        // or by their own types.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                // Starting the graphics card takes a third of a second; one small
                // picture does not need it.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            })?;
            // Colour fringes do not work on a transparent window.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size,
                    biHeight: -size,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            Ok(Self {
                dc,
                bitmap,
                old: SelectObject(dc, bitmap.into()),
                bits: bits.cast(),
                size,
                factory,
                target,
                write,
                theme,
                menu,
                icons,
                icon_size,
                scale,
            })
        }
    }

    /// The device context the menu is drawn in.
    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// Premultiplied BGRA pixels, top row first.
    fn pixels(&self) -> &[u8] {
        let len = (self.size * self.size * 4) as usize;
        // SAFETY: the bitmap has `size` rows of `size` 4-byte pixels and
        // lives as long as `self`; GdiFlush ends pending drawing.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, len)
        }
    }

    /// Premultiplied BGRA pixels, top row first, and the width and height.
    pub fn picture(&self) -> (Vec<u8>, usize) {
        (self.pixels().to_vec(), self.size as usize)
    }

    /// Draws the menu with item `hover` highlighted.
    pub fn draw(&self, hover: Option<usize>) -> Result<()> {
        let full = Glow::of(self.menu.items.len(), hover);
        self.draw_part(hover, &full, 1.0)
    }

    /// Draws the menu with `hover` named in the middle, highlights that are
    /// on their way, and the ring at `size` of its own.
    pub fn draw_part(&self, hover: Option<usize>, glow: &Glow, size: f32) -> Result<()> {
        let all = RECT {
            left: 0,
            top: 0,
            right: self.size,
            bottom: self.size,
        };
        let middle = OUTER + MARGIN;
        let t = &self.target;
        // SAFETY: `dc` holds a bitmap of this size; all objects belong to
        // `target`'s factory and are used between BeginDraw and EndDraw.
        unsafe {
            t.BindDC(self.dc, &all)?;
            t.BeginDraw();
            t.Clear(Some(&color(0, 0.0)));
            t.SetTransform(&Matrix3x2 {
                m11: size,
                m22: size,
                m31: middle * (1.0 - size),
                m32: middle * (1.0 - size),
                ..Default::default()
            });
            self.shadow(middle)?;
            let brush = |c| t.CreateSolidColorBrush(&color(c, 1.0), None);
            let rounded = self.factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            let (item, text) = (brush(self.theme.item)?, brush(self.theme.text)?);
            let count = self.menu.items.len();
            for (i, content) in self.menu.items.iter().enumerate() {
                let shape = self.sector(middle, i, count)?;
                let lit = glow.0.get(i).copied().unwrap_or(0.0);
                let fill = if lit > 0.0 {
                    // A rim: the same shape, a little larger.
                    let accent = color(self.theme.accent, lit);
                    let accent = t.CreateSolidColorBrush(&accent, None)?;
                    t.DrawGeometry(&shape, &accent, 2.0 * CORNER + 3.0, &rounded);
                    brush(mix(self.theme.item, self.theme.hover(), lit))?
                } else {
                    item.clone()
                };
                t.FillGeometry(&shape, &fill, None);
                // A thick outline with round joins makes round corners.
                t.DrawGeometry(&shape, &fill, 2.0 * CORNER, &rounded);
                let at = polar(
                    middle,
                    (INNER + OUTER) / 2.0 + 5.0,
                    TAU * i as f32 / count as f32,
                );
                self.content(&content.label, self.icons[i].as_deref(), at, count, &text)?;
            }
            let hub = D2D1_ELLIPSE {
                point: Vector2 {
                    x: middle,
                    y: middle,
                },
                radiusX: INNER - 6.0,
                radiusY: INNER - 6.0,
            };
            t.FillEllipse(&hub, &brush(self.theme.hub)?);
            let faint = brush(self.theme.faint)?;
            let (words, ink) = match hover.and_then(|i| self.menu.items.get(i)) {
                Some(item) => (&item.label, &text),
                None => (&self.menu.title, &faint),
            };
            self.label(words, hub.point, 2.0 * INNER - 34.0, 13.5, ink)?;
            t.EndDraw(None, None)
        }
    }

    /// A soft shadow around the ring.
    fn shadow(&self, middle: f32) -> Result<()> {
        let radius = OUTER + MARGIN;
        let stop = |position, a| D2D1_GRADIENT_STOP {
            position,
            color: color(0, a),
        };
        let edge = OUTER / radius;
        let stops = [
            stop(0.0, 0.0),
            stop(0.3, 0.0),
            stop(0.34, 0.28),
            stop(edge - 0.02, 0.34),
            stop(edge + (1.0 - edge) * 0.45, 0.10),
            stop(1.0, 0.0),
        ];
        let point = Vector2 {
            x: middle,
            y: middle + 3.0,
        };
        // SAFETY: called between BeginDraw and EndDraw, with objects of this
        // target.
        unsafe {
            let stops = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = self.target.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: point,
                    gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                    radiusX: radius - 3.0,
                    radiusY: radius - 3.0,
                },
                None,
                &stops,
            )?;
            let ellipse = D2D1_ELLIPSE {
                point,
                radiusX: radius - 3.0,
                radiusY: radius - 3.0,
            };
            self.target.FillEllipse(&ellipse, &brush);
        }
        Ok(())
    }

    /// Item `i` of `count`, smaller by the corner rounding. The gaps have
    /// the same width all along.
    fn sector(&self, middle: f32, i: usize, count: usize) -> Result<ID2D1PathGeometry> {
        let (inner, outer) = (INNER + CORNER, OUTER - CORNER);
        let half = TAU / count as f32 / 2.0;
        let turn = TAU * i as f32 / count as f32;
        let inset = |radius: f32| half - ((GAP + CORNER) / radius).asin();
        let (a, b) = (inset(outer), inset(inner));
        let arc = |radius: f32, angle: f32, sweep, half: f32| D2D1_ARC_SEGMENT {
            point: polar(middle, radius, turn + angle),
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: sweep,
            arcSize: if 2.0 * half > TAU / 2.0 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        };
        // SAFETY: the sink gets one closed figure and is closed before the
        // geometry is used.
        unsafe {
            let shape = self.factory.CreatePathGeometry()?;
            let sink = shape.Open()?;
            sink.BeginFigure(polar(middle, outer, turn - a), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddArc(&arc(outer, a, D2D1_SWEEP_DIRECTION_CLOCKWISE, a));
            sink.AddLine(polar(middle, inner, turn + b));
            sink.AddArc(&arc(inner, -b, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, b));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(shape)
        }
    }

    /// The icon and the label of an item, one above the other.
    fn content(
        &self,
        label: &str,
        icon: Option<&[u8]>,
        at: Vector2,
        count: usize,
        ink: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let width = item_width(count);
        let Some(pixels) = icon else {
            return self.label(label, at, width, 13.0, ink);
        };
        let text = self.layout(label, width, 12.0)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: `metrics` is writable.
        unsafe { text.GetMetrics(&mut metrics)? };
        let top = at.y - (ICON + SPACE + metrics.height) / 2.0;
        // On whole pixels, so that it stays sharp.
        let whole = |v: f32| (v * self.scale).round() / self.scale;
        let side = self.icon_size as f32 / self.scale;
        let (left, upper) = (whole(at.x - side / 2.0), whole(top));
        let place = D2D_RECT_F {
            left,
            top: upper,
            right: left + side,
            bottom: upper + side,
        };
        let size = D2D_SIZE_U {
            width: self.icon_size,
            height: self.icon_size,
        };
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let middle = Vector2 {
            x: at.x,
            y: top + ICON + SPACE + metrics.height / 2.0,
        };
        // SAFETY: `pixels` has `icon_size` rows of `icon_size` 4-byte
        // pixels, and Direct2D copies them.
        unsafe {
            let bitmap = self.target.CreateBitmap(
                size,
                Some(pixels.as_ptr().cast()),
                4 * self.icon_size,
                &properties,
            )?;
            self.target.DrawBitmap(
                &bitmap,
                Some(&place),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        self.text(&text, middle, width, ink);
        Ok(())
    }

    /// Text centred on a point, wrapped to `width`, smaller if a word would
    /// not fit.
    fn label(
        &self,
        text: &str,
        at: Vector2,
        width: f32,
        size: f32,
        ink: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        self.text(&self.layout(text, width, size)?, at, width, ink);
        Ok(())
    }

    /// Draws a layout of this width with its middle at a point.
    fn text(
        &self,
        layout: &IDWriteTextLayout,
        at: Vector2,
        width: f32,
        ink: &ID2D1SolidColorBrush,
    ) {
        let origin = Vector2 {
            x: at.x - width / 2.0,
            y: at.y - HEIGHT / 2.0,
        };
        // SAFETY: called between BeginDraw and EndDraw, with objects of this
        // target.
        unsafe {
            self.target
                .DrawTextLayout(origin, layout, ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
    }

    /// Text in the middle of a box `width` wide and [`HEIGHT`] high.
    fn layout(&self, text: &str, width: f32, size: f32) -> Result<IDWriteTextLayout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = size;
        // SAFETY: NUL-terminated names; the layout copies the text.
        unsafe {
            loop {
                let format = self.write.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let layout = self.write.CreateTextLayout(&text, &format, width, HEIGHT)?;
                if size <= 9.0 || layout.DetermineMinWidth()? <= width {
                    return Ok(layout);
                }
                size -= 0.5;
            }
        }
    }
}

/// Width for the text of an item, in the middle of the ring.
fn item_width(count: usize) -> f32 {
    let chord = 2.0 * (INNER + OUTER) / 2.0 * (TAU / count.max(2) as f32 / 2.0).sin();
    (chord - 8.0).clamp(40.0, 108.0)
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created in `new`; the bitmap is no longer selected when it
        // is deleted.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// The menu as premultiplied BGRA pixels, and its width and height. For
/// tests and previews.
pub fn render(
    menu: &Menu,
    theme: Theme,
    scale: f32,
    hover: Option<usize>,
) -> Result<(Vec<u8>, usize)> {
    let canvas = Canvas::new(menu.clone(), theme, scale)?;
    canvas.draw(hover)?;
    Ok(canvas.picture())
}
