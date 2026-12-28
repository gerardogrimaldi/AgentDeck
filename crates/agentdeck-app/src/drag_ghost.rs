//! The tab being dragged, as a picture that follows the pointer anywhere on the screen (Windows).
//!
//! egui draws inside its own windows only, and a window made through it can't be this picture: it
//! comes with Windows' open animation, a shadow and a border, and can't be see-through. So a plain
//! layered window shows a copy of the pixels AgentDeck itself painted: the first frame of a drag
//! paints the tab in the window as usual, those pixels are read back, and from the next frame the
//! picture takes its place at the same screen pixels. One window, made once and kept hidden
//! between drags.

use eframe::egui::{self, Pos2, Rect};
use std::sync::{Arc, Mutex};

/// The tab as it was painted: where in the window (pixels), and its pixels once read back.
#[derive(Default)]
struct Shot {
    rect: [usize; 4],
    pixels: Option<Vec<egui::Color32>>,
}

/// Room around the tab for its shadow, in points (chrome::tab_float: blur 18, 6 down).
const SHADOW_BLUR: f32 = 18.0;
const SHADOW_DOWN: f32 = 6.0;
const SHADOW_ALPHA: f32 = 120.0 / 255.0;

#[derive(Default)]
pub struct DragGhost {
    /// This drag's picture being taken (a new one each drag: a late answer goes nowhere).
    shot: Option<Arc<Mutex<Shot>>>,
    /// The picture is in the layered window (its margin around the tab, pixels).
    ready: Option<i32>,
    /// The drag ended a frame ago: hidden once the window has painted the tab in its place.
    ending: bool,
    win: win::Layered,
}

impl DragGhost {
    /// A frame of a drag, the tab at `r` (whole pixels, points of the window at `origin` on the
    /// screen), its corners `radius`. Some(where) = paint it in the window; None = the picture
    /// shows it.
    pub fn frame(
        &mut self,
        ctx: &egui::Context,
        r: Rect,
        origin: Pos2,
        radius: f32,
    ) -> Option<Rect> {
        self.ending = false;
        let ppp = ctx.pixels_per_point();
        let px = |v: f32| (v * ppp).round() as i32;
        if self.ready.is_none() {
            if let Some((rect, pixels)) = self.shot.as_ref().and_then(|s| {
                let mut s = s.lock().ok()?;
                let p = s.pixels.take()?;
                Some((s.rect, p))
            }) {
                let (w, h) = (rect[2], rect[3]);
                let m = ((SHADOW_BLUR / 2.0 + SHADOW_DOWN) * ppp).ceil() as usize + 1;
                let pic = picture(&pixels, w, h, m, radius * ppp, ppp);
                if self.win.set_picture(&pic, w + 2 * m, h + 2 * m) {
                    self.ready = Some(m as i32);
                }
            }
        }
        if let Some(m) = self.ready {
            self.win.show(
                px(origin.x) + px(r.left()) - m,
                px(origin.y) + px(r.top()) - m,
            );
            return None;
        }
        // not taken yet: painted in the window, all of it inside (a quick pull can be past the
        // edge already)
        let c = ctx.content_rect();
        let to = Pos2::new(
            r.left().min(c.right() - r.width()).max(c.left()),
            r.top().min(c.bottom() - r.height()).max(c.top()),
        );
        let r = Rect::from_min_size(to, r.size());
        let at =
            [px(r.left()), px(r.top()), px(r.width()), px(r.height())].map(|v| v.max(0) as usize);
        match &self.shot {
            Some(s) => {
                if let Ok(mut s) = s.lock() {
                    s.rect = at;
                }
            }
            None => {
                let shot = Arc::new(Mutex::new(Shot {
                    rect: at,
                    pixels: None,
                }));
                self.shot = Some(shot.clone());
                let again = ctx.clone();
                // called right after a frame is painted: `rect` is where that frame had the tab
                ctx.request_screenshot(move |img| {
                    if let Ok(mut s) = shot.lock() {
                        s.pixels = crop(&img, s.rect);
                    }
                    again.request_repaint();
                });
            }
        }
        ctx.request_repaint();
        Some(r)
    }

    /// No tab is being dragged this frame.
    pub fn idle(&mut self, ctx: &egui::Context) {
        if self.shot.is_none() {
            return;
        }
        // the picture stays for the frame that paints the tab in its place: no blink
        if self.ready.is_some() && !self.ending {
            self.ending = true;
            ctx.request_repaint();
            return;
        }
        self.win.hide();
        self.shot = None;
        self.ready = None;
        self.ending = false;
    }
}

fn crop(img: &egui::ColorImage, [x, y, w, h]: [usize; 4]) -> Option<Vec<egui::Color32>> {
    let [iw, ih] = img.resolution();
    if w == 0 || h == 0 || x + w > iw || y + h > ih {
        return None;
    }
    Some(
        (y..y + h)
            .flat_map(|row| &img.pixels()[row * iw + x..row * iw + x + w])
            .copied()
            .collect(),
    )
}

/// Distance from a pixel's middle to a rounded box (0, 0, w, h): negative inside.
fn box_distance(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let qx = (x - w / 2.0).abs() - w / 2.0 + r;
    let qy = (y - h / 2.0).abs() - h / 2.0 + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// The tab's pixels with round corners on its soft shadow, `m` pixels of room around: rows of
/// 0xAARRGGBB, colors multiplied by their alpha (what a layered window takes).
fn picture(tab: &[egui::Color32], w: usize, h: usize, m: usize, radius: f32, ppp: f32) -> Vec<u32> {
    let (tw, th) = (w + 2 * m, h + 2 * m);
    let (fw, fh) = (w as f32, h as f32);
    let blur = SHADOW_BLUR * ppp;
    let mut out = Vec::with_capacity(tw * th);
    for y in 0..th {
        for x in 0..tw {
            let (fx, fy) = (x as f32 - m as f32 + 0.5, y as f32 - m as f32 + 0.5);
            let cover = (0.5 - box_distance(fx, fy, fw, fh, radius)).clamp(0.0, 1.0);
            let d = box_distance(fx, fy - SHADOW_DOWN * ppp, fw, fh, radius);
            let shade = (0.5 - d / blur).clamp(0.0, 1.0) * SHADOW_ALPHA;
            let alpha = cover + shade * (1.0 - cover);
            let mut rgb = [0u32; 3];
            if cover > 0.0 {
                let c = tab[(y - m) * w + (x - m)];
                rgb = [c.r(), c.g(), c.b()].map(|v| (f32::from(v) * cover).round() as u32);
            }
            let a = (alpha * 255.0).round() as u32;
            out.push(a << 24 | rgb[0].min(a) << 16 | rgb[1].min(a) << 8 | rgb[2].min(a));
        }
    }
    out
}

mod win {
    use std::ffi::c_void;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Blend {
        op: u8,
        flags: u8,
        alpha: u8,
        format: u8,
    }
    #[repr(C)]
    struct BitmapInfo {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bits: u16,
        compression: u32,
        image: u32,
        xppm: i32,
        yppm: i32,
        used: u32,
        important: u32,
        colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *const c_void,
        ) -> isize;
        fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, w: i32, hh: i32, f: u32) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn UpdateLayeredWindow(
            hwnd: isize,
            screen: isize,
            at: *const Point,
            size: *const Point,
            dc: isize,
            from: *const Point,
            key: u32,
            blend: *const Blend,
            flags: u32,
        ) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn DeleteDC(dc: isize) -> i32;
        fn CreateDIBSection(
            dc: isize,
            info: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            section: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(dc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
    }

    /// A see-through window that shows a picture: on top, clicks go through it, never focused,
    /// not in the taskbar. Made at the first picture, hidden in between.
    #[derive(Default)]
    pub struct Layered {
        hwnd: isize,
        shown: bool,
    }

    impl Layered {
        /// The picture to show (0xAARRGGBB, multiplied by alpha, top row first).
        pub fn set_picture(&mut self, px: &[u32], w: usize, h: usize) -> bool {
            assert_eq!(px.len(), w * h);
            const WS_POPUP: u32 = 0x8000_0000;
            // topmost, transparent (to the mouse), tool window, layered, no activate
            const EX: u32 = 0x8 | 0x20 | 0x80 | 0x8_0000 | 0x800_0000;
            // SAFETY: plain Win32 calls with valid arguments; the bitmap holds w × h pixels of 4
            // bytes, as many as are copied; every GDI object made here is freed here.
            unsafe {
                if self.hwnd == 0 {
                    let class: Vec<u16> = "Static\0".encode_utf16().collect();
                    let title: Vec<u16> = "AgentDeck tab\0".encode_utf16().collect();
                    self.hwnd = CreateWindowExW(
                        EX,
                        class.as_ptr(),
                        title.as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        0,
                        0,
                        0,
                        std::ptr::null(),
                    );
                    if self.hwnd == 0 {
                        return false;
                    }
                }
                let info = BitmapInfo {
                    size: 40,
                    width: w as i32,
                    height: -(h as i32), // top row first
                    planes: 1,
                    bits: 32,
                    compression: 0,
                    image: 0,
                    xppm: 0,
                    yppm: 0,
                    used: 0,
                    important: 0,
                    colors: [0],
                };
                let dc = CreateCompatibleDC(0);
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &info, 0, &mut bits, 0, 0);
                let mut ok = false;
                if bmp != 0 && !bits.is_null() {
                    std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u32>(), px.len());
                    let old = SelectObject(dc, bmp);
                    let size = Point {
                        x: w as i32,
                        y: h as i32,
                    };
                    let from = Point { x: 0, y: 0 };
                    let blend = Blend {
                        op: 0,
                        flags: 0,
                        alpha: 255,
                        format: 1, // AC_SRC_ALPHA
                    };
                    const ULW_ALPHA: u32 = 2;
                    ok = UpdateLayeredWindow(
                        self.hwnd,
                        0,
                        std::ptr::null(),
                        &size,
                        dc,
                        &from,
                        0,
                        &blend,
                        ULW_ALPHA,
                    ) != 0;
                    SelectObject(dc, old);
                }
                if bmp != 0 {
                    DeleteObject(bmp);
                }
                DeleteDC(dc);
                ok
            }
        }

        /// Its top-left corner at (x, y) screen pixels, shown.
        pub fn show(&mut self, x: i32, y: i32) {
            const TOPMOST: isize = -1;
            const NOSIZE: u32 = 0x1;
            const NOACTIVATE: u32 = 0x10;
            const SHOWWINDOW: u32 = 0x40;
            if self.hwnd != 0 {
                // SAFETY: our own window.
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        TOPMOST,
                        x,
                        y,
                        0,
                        0,
                        NOSIZE | NOACTIVATE | SHOWWINDOW,
                    );
                }
                self.shown = true;
            }
        }

        pub fn hide(&mut self) {
            if std::mem::take(&mut self.shown) {
                // SAFETY: our own window.
                unsafe {
                    ShowWindow(self.hwnd, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_keeps_the_tab_and_rounds_its_corners() {
        let c = egui::Color32::from_rgb(10, 20, 30);
        let (w, h, m) = (100, 40, 24);
        let p = picture(&vec![c; w * h], w, h, m, 10.0, 1.5);
        let at = |x: usize, y: usize| p[y * (w + 2 * m) + x];
        assert_eq!(at(m + 50, m + 20), 0xff0a141e, "the middle as painted");
        assert_eq!(at(m, m + 20), 0xff0a141e, "a straight edge too");
        assert!(at(m, m) >> 24 < 0x80, "the corner is see-through");
        assert_eq!(at(0, 0) >> 24, 0, "nothing at the picture's edge");
        assert!(at(m + 50, m + h + 2) >> 24 > 0, "a shadow under it");
        // colors never above their alpha (multiplied), or Windows draws them wrong
        assert!(p
            .iter()
            .all(|v| (v & 0xff) <= v >> 24 && (v >> 16 & 0xff) <= v >> 24));
    }

    #[test]
    fn crops_only_what_is_inside() {
        let mut img = egui::ColorImage::filled([8, 6], egui::Color32::BLACK);
        img[(3, 2)] = egui::Color32::WHITE;
        assert_eq!(crop(&img, [3, 2, 1, 1]), Some(vec![egui::Color32::WHITE]));
        assert_eq!(crop(&img, [3, 2, 6, 1]), None);
    }
}
