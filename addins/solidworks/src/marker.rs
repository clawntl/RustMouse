//! The mark at the centre of rotation: a small window that clicks go through,
//! above SolidWorks' view. The stock add-in draws one into the view itself.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::w;

/// Its size at 96 dots per inch.
const SIZE_96: i32 = 22;

/// How much of the dot covers a pixel at this distance from the middle, and
/// how bright it is there; both 0 to 1. A dark dot in a white, a dark and a
/// white ring is seen on every colour.
fn pixel(distance: f64, radius: f64) -> (f64, f64) {
    let inside = |edge: f64| (edge - distance + 0.5).clamp(0.0, 1.0);
    let mut light = 1.0;
    for (edge, colour) in [(0.86, 0.1), (0.62, 1.0), (0.38, 0.1)] {
        let k = inside(radius * edge);
        light = light * (1.0 - k) + colour * k;
    }
    (inside(radius), light)
}

/// Its pixels, with the colours multiplied by the opacity as Windows wants.
fn picture(size: i32) -> Vec<u32> {
    let radius = f64::from(size) / 2.0;
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (f64::from(x) + 0.5 - radius, f64::from(y) + 0.5 - radius);
            let (cover, light) = pixel(dx.hypot(dy), radius - 0.5);
            let a = (cover * 230.0).round() as u32;
            let c = (cover * light * 230.0).round() as u32;
            out.push(a << 24 | c << 16 | c << 8 | c);
        }
    }
    out
}

/// The window.
#[derive(Debug)]
pub struct Marker {
    window: HWND,
    size: i32,
    shown: bool,
}

impl Marker {
    /// Above `owner`, SolidWorks' main window; not shown yet.
    pub fn new(owner: isize) -> Option<Self> {
        let owner = HWND(owner as *mut _);
        // SAFETY: a window handle, or Windows refuses; the class is its own.
        let (window, dpi) = unsafe {
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                None,
                None,
            )
            .ok()?;
            (window, GetDpiForWindow(owner).max(96))
        };
        let size = SIZE_96 * dpi as i32 / 96;
        let marker = Self {
            window,
            size,
            shown: false,
        };
        marker.paint();
        Some(marker)
    }

    fn paint(&self) {
        let pixels = picture(self.size);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.size,
                biHeight: -self.size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: the bitmap has room for the pixels; everything made here is
        // deleted here.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            if let Ok(bitmap) =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
                let old = SelectObject(dc, bitmap.into());
                let _ = UpdateLayeredWindow(
                    self.window,
                    None,
                    None,
                    Some(&SIZE {
                        cx: self.size,
                        cy: self.size,
                    }),
                    Some(dc),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
            }
            let _ = DeleteDC(dc);
        }
    }

    /// Shows it at a pixel of the window `view`, or hides it if that is outside.
    pub fn show(&mut self, view: isize, x: f64, y: f64) {
        let view = HWND(view as *mut _);
        let mut client = RECT::default();
        // SAFETY: plain calls; a window that is gone fails.
        let inside = unsafe { GetClientRect(view, &mut client) }.is_ok()
            && (0.0..f64::from(client.right)).contains(&x)
            && (0.0..f64::from(client.bottom)).contains(&y);
        if !inside {
            return self.hide();
        }
        let mut at = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };
        // SAFETY: windows of this thread, or Windows refuses.
        unsafe {
            let _ = ClientToScreen(view, &mut at);
            let _ = SetWindowPos(
                self.window,
                None,
                at.x - self.size / 2,
                at.y - self.size / 2,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            if !self.shown {
                let _ = ShowWindow(self.window, SW_SHOWNA);
            }
        }
        self.shown = true;
    }

    /// Hides it.
    pub fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            // SAFETY: our own window.
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        // SAFETY: our own window; it may be gone with its owner.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_and_clear_outside() {
        let p = picture(22);
        assert_eq!(p.len(), 22 * 22);
        assert_eq!(p[0], 0);
        // The middle is dark, and nothing is brighter than its opacity.
        assert_eq!(p[11 * 22 + 11] >> 24, 230);
        assert!(p.iter().all(|c| (c & 0xFF) <= c >> 24));
    }
}
