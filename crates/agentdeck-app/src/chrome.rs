//! Our own window chrome (no Windows title bar): minimal window buttons, drag-to-move,
//! double-click to maximize, resize from the edges, and Windows 11 rounded corners.

use crate::theme;
use agentdeck_core::setup::Setup;
use eframe::egui::{
    self, Color32, CursorIcon, Pos2, Rect, ResizeDirection, Sense, Stroke, Vec2, ViewportCommand,
};

static MAIN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Remember the main window, so maximized state can be asked from Windows itself.
pub fn set_main_window(hwnd: isize) {
    MAIN_HWND.store(hwnd, std::sync::atomic::Ordering::Relaxed);
}

/// Is the window maximized? Windows knows for sure; egui's copy can lag or be wrong for a
/// window without the system title bar.
pub fn maximized(ctx: &egui::Context) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn IsZoomed(hwnd: isize) -> i32;
        }
        let h = MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed);
        if h != 0 {
            // SAFETY: a plain query on our own window.
            return unsafe { IsZoomed(h) != 0 };
        }
    }
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Where the main window is, in physical pixels: (left, top, width, height). None when it is
/// minimized, not known yet, or off Windows.
pub fn window_rect() -> Option<[i32; 4]> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetWindowRect(hwnd: isize, r: *mut [i32; 4]) -> i32;
            fn IsIconic(hwnd: isize) -> i32;
        }
        let h = MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed);
        if h == 0 {
            return None;
        }
        let mut r = [0i32; 4];
        // SAFETY: a plain query on our own window, writing into a local.
        let ok = unsafe { IsIconic(h) == 0 && GetWindowRect(h, &mut r) != 0 };
        if ok {
            return Some([r[0], r[1], r[2] - r[0], r[3] - r[1]]);
        }
    }
    None
}

/// Is this window rectangle (left, top, width, height in physical pixels) on a screen that is
/// connected now? The middle of its title strip must be on a monitor, so the window can be grabbed.
pub fn on_a_screen(r: [i32; 4]) -> bool {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn MonitorFromPoint(p: Point, flags: u32) -> isize;
        }
        // SAFETY: a plain query; 0 = MONITOR_DEFAULTTONULL (no monitor gives 0).
        unsafe {
            MonitorFromPoint(
                Point {
                    x: r[0] + r[2] / 2,
                    y: r[1] + 12,
                },
                0,
            ) != 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = r;
        false
    }
}

/// Move and size the main window (physical pixels), without showing or activating it.
pub fn place_window(r: [i32; 4]) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn SetWindowPos(
                h: isize,
                after: isize,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                flags: u32,
            ) -> i32;
        }
        let h = MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed);
        if h == 0 {
            return false;
        }
        // SWP_NOZORDER | SWP_NOACTIVATE
        // SAFETY: moves our own window.
        unsafe { SetWindowPos(h, 0, r[0], r[1], r[2], r[3], 0x0004 | 0x0010) != 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = r;
        false
    }
}

/// The empty part of the top bar: drag moves the window, double-click maximizes or
/// restores it.
pub fn drag_area(ui: &mut egui::Ui, rect: Rect) {
    let id = egui::Id::unique("agentdeck-titlebar-drag");
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    // our own double-click: two presses close together in time and place. (A press
    // that already started a window move would swallow the second one.)
    let press = ui.input(|i| {
        i.pointer
            .button_pressed(egui::PointerButton::Primary)
            .then(|| i.pointer.interact_pos())
            .flatten()
            .map(|p| (p, i.time))
    });
    let last_key = id.with("last-press");
    // after a double-click, no window move until the button is let go: the window changes
    // size under the mouse, which looks like a drag, and a drag from the top of the screen
    // makes Windows maximize the window again
    let hold_key = id.with("after-double");
    if ui.input(|i| !i.pointer.primary_down()) {
        ui.data_mut(|d| d.remove::<bool>(hold_key));
    }
    let holding = ui.data(|d| d.get_temp::<bool>(hold_key).unwrap_or(false));
    if let Some((pos, time)) = press.filter(|(p, _)| rect.contains(*p) && resp.hovered()) {
        let last: Option<(egui::Pos2, f64)> = ui.data(|d| d.get_temp(last_key));
        let double = last.is_some_and(|(lp, lt)| time - lt < 0.45 && lp.distance(pos) < 6.0);
        if double {
            ui.data_mut(|d| {
                d.remove::<(egui::Pos2, f64)>(last_key);
                d.insert_temp(hold_key, true);
            });
            let m = maximized(ui.ctx());
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!m));
            return;
        }
        ui.data_mut(|d| d.insert_temp(last_key, (pos, time)));
    }
    // move the window only once the mouse really moves with the button down
    if !holding && resp.dragged_by(egui::PointerButton::Primary) && resp.drag_delta().length() > 0.0
    {
        if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
            if ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| p.distance(o) > 4.0)
            {
                ui.data_mut(|d| d.remove::<(egui::Pos2, f64)>(last_key));
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
    }
}

/// Minimize / maximize / close, drawn as thin icons (right-to-left layout expected).
/// How far the top bar's buttons sit above the middle of their row: the row ends on the
/// panel, so the middle reads low.
const BAR_LIFT: f32 = 1.5;

/// Room for a top-bar button, and the smaller box its hover background fills, centered a
/// little higher so it stays clear of the panel below.
fn bar_slot(ui: &mut egui::Ui, size: Vec2) -> (Rect, egui::Response) {
    let (slot, resp) = ui.allocate_exact_size(size, Sense::click());
    let r = Rect::from_center_size(
        slot.center() - Vec2::new(0.0, BAR_LIFT),
        Vec2::new(size.x, (size.y - 4.0).max(20.0)),
    );
    (r, resp)
}

pub fn window_buttons(ui: &mut egui::Ui) {
    let size = Vec2::new(40.0, 30.0);
    let ink = |hovered: bool| {
        if hovered {
            theme::text()
        } else {
            theme::muted()
        }
    };

    // close
    let (r, resp) = bar_slot(ui, size);
    if resp.hovered() {
        ui.painter().rect_filled(
            r,
            theme::radius().min(8.0),
            Color32::from_rgb(0xE8, 0x11, 0x23),
        );
    }
    let c = r.center();
    let col = if resp.hovered() {
        Color32::WHITE
    } else {
        theme::muted()
    };
    let s = Stroke::new(1.2, col);
    ui.painter()
        .line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], s);
    ui.painter()
        .line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(5.0, -5.0)], s);
    if resp.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    // maximize / restore
    let (r, resp) = bar_slot(ui, size);
    crate::glass::icon(ui, r, &resp, theme::radius().min(8.0));
    let s = Stroke::new(1.2, ink(resp.hovered()));
    let c = r.center();
    if maximized(ui.ctx()) {
        ui.painter().rect_stroke(
            Rect::from_center_size(c + Vec2::new(-1.5, 1.5), Vec2::splat(8.0)),
            1.5,
            s,
            egui::StrokeKind::Middle,
        );
        ui.painter()
            .line_segment([c + Vec2::new(-2.0, -4.5), c + Vec2::new(4.5, -4.5)], s);
        ui.painter()
            .line_segment([c + Vec2::new(4.5, -4.5), c + Vec2::new(4.5, 2.0)], s);
    } else {
        ui.painter().rect_stroke(
            Rect::from_center_size(c, Vec2::splat(10.0)),
            2.0,
            s,
            egui::StrokeKind::Middle,
        );
    }
    if resp.clicked() {
        let m = maximized(ui.ctx());
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!m));
    }

    // minimize
    let (r, resp) = bar_slot(ui, size);
    crate::glass::icon(ui, r, &resp, theme::radius().min(8.0));
    let c = r.center();
    ui.painter().line_segment(
        [c + Vec2::new(-5.0, 0.0), c + Vec2::new(5.0, 0.0)],
        Stroke::new(1.2, ink(resp.hovered())),
    );
    if resp.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Resize from the window edges (we have no system frame to grab).
pub fn resize_edges(ctx: &egui::Context) {
    if maximized(ctx) {
        return;
    }
    let screen = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let m = 5.0;
    let (l, r, t, b) = (
        pos.x - screen.left() < m,
        screen.right() - pos.x < m,
        pos.y - screen.top() < m,
        screen.bottom() - pos.y < m,
    );
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
        (.., true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }
}

/// Ask Windows 11 to round the corners of our borderless window (no-op elsewhere).
pub fn round_corners(frame: &eframe::Frame) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: isize,
                attr: u32,
                value: *const std::ffi::c_void,
                size: u32,
            ) -> i32;
        }
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_ROUND: u32 = 2;
        if let Ok(h) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                let v = DWMWCP_ROUND;
                // SAFETY: valid HWND from winit; the value outlives the call.
                unsafe {
                    DwmSetWindowAttribute(
                        w.hwnd.get(),
                        DWMWA_WINDOW_CORNER_PREFERENCE,
                        &v as *const u32 as *const _,
                        4,
                    );
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = frame;
}

/// The native window handle (0 when unknown).
pub fn hwnd(frame: &eframe::Frame) -> isize {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                return w.hwnd.get();
            }
        }
    }
    let _ = frame;
    0
}

/// Where the mouse is in the window (egui points), asked from Windows. Needed while files
/// are dragged in: Windows sends the window no mouse moves during a drag.
pub fn cursor_pos(hwnd: isize, pixels_per_point: f32) -> Option<Pos2> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetCursorPos(p: *mut Point) -> i32;
            fn ScreenToClient(hwnd: isize, p: *mut Point) -> i32;
        }
        if hwnd == 0 {
            return None;
        }
        let mut pt = Point { x: 0, y: 0 };
        // SAFETY: a local struct written by the calls; a valid window handle.
        let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 };
        ok.then(|| Pos2::new(pt.x as f32, pt.y as f32) / pixels_per_point.max(0.1))
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, pixels_per_point);
        None
    }
}

/// The usable part (no taskbar) of the screen the mouse is on, in physical pixels:
/// (left, top, right, bottom).
pub fn work_area_at_mouse() -> Option<[i32; 4]> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[repr(C)]
        struct MonitorInfo {
            size: u32,
            monitor: [i32; 4],
            work: [i32; 4],
            flags: u32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetPhysicalCursorPos(p: *mut [i32; 2]) -> i32;
            fn MonitorFromPoint(p: Point, flags: u32) -> isize;
            fn GetMonitorInfoW(m: isize, info: *mut MonitorInfo) -> i32;
        }
        let mut pt = [0i32; 2];
        let mut mi = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: [0; 4],
            work: [0; 4],
            flags: 0,
        };
        // SAFETY: local structs written by the calls.
        let ok = unsafe {
            GetPhysicalCursorPos(&mut pt) != 0 && {
                let m = MonitorFromPoint(Point { x: pt[0], y: pt[1] }, 2); // nearest
                m != 0 && GetMonitorInfoW(m, &mut mi) != 0
            }
        };
        ok.then_some(mi.work)
    }
    #[cfg(not(windows))]
    None
}

/// Key in the egui memory for where files are being dragged or dropped this frame.
pub fn drop_pos_id() -> egui::Id {
    egui::Id::unique("agentdeck-drop-pos")
}
/// Set by a console that took this frame's dropped files.
pub fn drop_taken_id() -> egui::Id {
    egui::Id::unique("agentdeck-drop-taken")
}

/// How far the top bar's left block sits below the middle of its row, to be level with the
/// tabs' names.
pub const TOP_DROP: f32 = 4.0;

/// A search-field-looking button that opens the command palette.
pub fn search_button(ui: &mut egui::Ui, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    let rect = rect.translate(Vec2::new(0.0, TOP_DROP));
    let p = ui.painter();
    crate::glass::control(ui, rect, &resp, theme::radius(), theme::card());
    // magnifier
    let c = rect.left_center() + Vec2::new(16.0, -1.0);
    p.circle_stroke(c, 4.5, Stroke::new(1.4, theme::muted()));
    p.line_segment(
        [c + Vec2::new(3.3, 3.3), c + Vec2::new(6.5, 6.5)],
        Stroke::new(1.4, theme::muted()),
    );
    p.text(
        rect.left_center() + Vec2::new(30.0, 0.0),
        egui::Align2::LEFT_CENTER,
        "Search or run",
        egui::FontId::proportional(crate::theme::fs(13.5)),
        theme::muted(),
    );
    if width > 190.0 {
        p.text(
            rect.right_center() - Vec2::new(10.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            "Ctrl K",
            egui::FontId::proportional(crate::theme::fs(11.5)),
            theme::muted().gamma_multiply(0.8),
        );
    }
    resp.on_hover_text(format!(
        "Search spaces, panes and actions ({})",
        crate::shortcuts::text("palette")
    ))
}

/// A small icon button with a hand-drawn "+".
pub fn plus_button(ui: &mut egui::Ui, tip: &str) -> egui::Response {
    plus(ui, tip, -BAR_LIFT)
}

/// The "+" beside a heading (the sidebar's "Spaces"): level with its text.
pub fn plus_by_text(ui: &mut egui::Ui, tip: &str) -> egui::Response {
    plus(ui, tip, 1.5)
}

fn plus(ui: &mut egui::Ui, tip: &str, down: f32) -> egui::Response {
    let (slot, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let r = slot.translate(Vec2::new(0.0, down));
    crate::glass::icon(ui, r, &resp, 6.0);
    let c = r.center();
    let s = Stroke::new(
        1.5,
        if resp.hovered() {
            theme::text()
        } else {
            theme::muted()
        },
    );
    ui.painter()
        .line_segment([c - Vec2::new(5.5, 0.0), c + Vec2::new(5.5, 0.0)], s);
    ui.painter()
        .line_segment([c - Vec2::new(0.0, 5.5), c + Vec2::new(0.0, 5.5)], s);
    resp.on_hover_text(tip)
}

/// A small screen on its stand: the saved machines, beside "+".
pub fn machines_button(ui: &mut egui::Ui) -> egui::Response {
    let (slot, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let r = slot.translate(Vec2::new(0.0, 1.5));
    crate::glass::icon(ui, r, &resp, 6.0);
    let c = r.center();
    let col = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    let s = Stroke::new(1.3, col);
    let screen = egui::Rect::from_center_size(c - Vec2::new(0.0, 1.5), Vec2::new(13.0, 9.0));
    ui.painter()
        .rect_stroke(screen, 1.5, s, egui::StrokeKind::Middle);
    let foot = screen.center_bottom();
    ui.painter()
        .line_segment([foot, foot + Vec2::new(0.0, 2.5)], s);
    ui.painter()
        .line_segment([foot + Vec2::new(-3.5, 2.5), foot + Vec2::new(3.5, 2.5)], s);
    resp.on_hover_text("Machines: terminals on other computers")
}

/// A small keyboard icon button (the shortcuts card).
/// The inbox button of the top bar: a tray, with how many consoles wait for you.
pub fn inbox_button(ui: &mut egui::Ui, waiting: usize) -> egui::Response {
    let (r, resp) = bar_slot(ui, Vec2::new(36.0, 30.0));
    crate::glass::icon(ui, r, &resp, theme::radius().min(8.0));
    let ink = if resp.hovered() || waiting > 0 {
        theme::text()
    } else {
        theme::muted()
    };
    let c = r.center();
    let p = ui.painter();
    // a tray: an open box with a dip in the middle of its rim
    let (w, h) = (16.0, 11.0);
    let (l, t, rr, b) = (c.x - w / 2.0, c.y - h / 2.0, c.x + w / 2.0, c.y + h / 2.0);
    let rim = c.y + 1.0;
    let s = Stroke::new(1.2, ink);
    p.line_segment([egui::pos2(l + 2.5, t), egui::pos2(rr - 2.5, t)], s);
    p.line_segment([egui::pos2(l + 2.5, t), egui::pos2(l, rim)], s);
    p.line_segment([egui::pos2(rr - 2.5, t), egui::pos2(rr, rim)], s);
    p.rect_stroke(
        Rect::from_min_max(egui::pos2(l, rim), egui::pos2(rr, b)),
        1.5,
        s,
        egui::StrokeKind::Middle,
    );
    p.add(egui::Shape::line(
        vec![
            egui::pos2(l, rim),
            egui::pos2(c.x - 3.0, rim),
            egui::pos2(c.x - 2.0, rim + 2.0),
            egui::pos2(c.x + 2.0, rim + 2.0),
            egui::pos2(c.x + 3.0, rim),
            egui::pos2(rr, rim),
        ],
        s,
    ));
    // in the button's top-right corner, inside it: past its edge the bar cut it off. One
    // console waiting is just a dot; a number only says something from two
    let ppp = p.ctx().pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let corner = egui::pos2(snap(r.right() - 9.0), snap(r.top() + 8.0));
    if waiting == 1 {
        p.circle_filled(corner, 4.0, theme::waiting());
    } else if waiting > 1 {
        let label = if waiting > 9 {
            "9+".to_string()
        } else {
            waiting.to_string()
        };
        // every digit of this font sits in the middle of its own space (a "1" of the other
        // doesn't), and the number is centred by what is drawn, not by its line of text
        let font = egui::FontId::monospace(crate::theme::fs(10.0));
        let g = p.layout_no_wrap(label, font, Color32::BLACK);
        let w = (g.size().x + 6.0).max(14.0);
        let badge = Rect::from_center_size(
            egui::pos2(snap(r.right() - w / 2.0 - 1.0), corner.y),
            Vec2::new(w, 14.0),
        );
        p.rect_filled(badge, 7.0, theme::waiting());
        let drawn = g.mesh_bounds.center().to_vec2();
        p.galley(badge.center() - drawn, g, Color32::BLACK);
    }
    let _ = (rr, t);
    resp.on_hover_text("Inbox: every console, the ones waiting for you first")
}

/// The manual's button of the top bar: a ? in a circle.
pub fn help_button(ui: &mut egui::Ui) -> egui::Response {
    // the same slot as the inbox button, so they line up and space evenly
    let (r, resp) = bar_slot(ui, Vec2::new(36.0, 30.0));
    crate::glass::icon(ui, r, &resp, theme::radius().min(8.0));
    let ink = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    let p = ui.painter();
    p.circle_stroke(r.center(), 8.0, Stroke::new(1.2, ink));
    // centred by the glyph, not the text line (the line's room for descenders put the ? low)
    let g = p.layout_no_wrap("?".into(), egui::FontId::proportional(11.5), ink);
    let row = g.rows.first().map(|r| r.rect()).unwrap_or(g.rect);
    let glyph_h = row.height() * 0.72;
    let top = r.center().y - glyph_h / 2.0 - (row.height() - glyph_h) * 0.62;
    p.galley(egui::pos2(r.center().x - g.size().x / 2.0, top), g, ink);
    resp.on_hover_text(format!("Manual ({})", crate::shortcuts::text("manual")))
}

/// A small gear icon button.
pub fn gear_button(ui: &mut egui::Ui) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    let hot = resp.hovered();
    crate::glass::icon(ui, r, &resp, 6.0);
    paint_cog(
        ui.painter(),
        r.center(),
        if hot { theme::text() } else { theme::muted() },
    );
    resp
}

/// The settings cog, centred on `c`: one drawing for the settings button and the gear on a
/// space row.
///
/// The look to keep: a solid, filled cog (not an outline) with eight short, chunky teeth,
/// gently rounded at the corners, and one larger central hole. The hole is cut in the shape,
/// not painted over, so it stays see-through on hover. Check changes in the real app at normal
/// size.
fn paint_cog(p: &egui::Painter, c: egui::Pos2, color: egui::Color32) {
    // a solid cog: eight short, chunky teeth with rounded corners around one round hole.
    // The hole is left out of the shape (not painted over), so it stays see-through.
    const BODY: f32 = 6.3; // outer edge between teeth
    const TIP: f32 = 8.5; // top of a tooth
    const HOLE: f32 = 4.0;
    const TEETH: usize = 8;
    const STEPS: usize = 18; // outline points per tooth: enough for the rounded corners
    let pitch = std::f32::consts::TAU / TEETH as f32;
    let radius_at = |a: f32| {
        // distance from the nearest tooth's middle, as a share of one tooth's slice
        let u = ((a / pitch).rem_euclid(1.0) - 0.5).abs();
        let (top, base) = (0.12, 0.30); // half-widths of a tooth's top and base
        let s = if u <= top {
            1.0
        } else if u >= base {
            0.0
        } else {
            // eased flank: rounds both the top and the bottom corners
            let t = (u - top) / (base - top);
            0.5 + 0.5 * (std::f32::consts::PI * t).cos()
        };
        BODY + (TIP - BODY) * s
    };
    let n = TEETH * STEPS;
    let mut mesh = egui::Mesh::default();
    let mut outline = Vec::with_capacity(n);
    let mut hole = Vec::with_capacity(n);
    for i in 0..n {
        // offset half a tooth so a tooth points straight up
        let a =
            i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2 + pitch / 2.0;
        let d = Vec2::new(a.cos(), a.sin());
        let outer = c + d * radius_at(a);
        let inner = c + d * HOLE;
        mesh.colored_vertex(outer, color);
        mesh.colored_vertex(inner, color);
        outline.push(outer);
        hole.push(inner);
    }
    for i in 0..n as u32 {
        let (o, next) = (i * 2, ((i + 1) % n as u32) * 2);
        mesh.add_triangle(o, next, o + 1);
        mesh.add_triangle(next, next + 1, o + 1);
    }
    p.add(egui::Shape::mesh(mesh));
    // thin outlines in the same color smooth the edges (the mesh itself is not anti-aliased)
    let edge = Stroke::new(0.8, color);
    p.add(egui::Shape::closed_line(outline, edge));
    p.add(egui::Shape::closed_line(hole, edge));
}

/// A small gear icon (hover background when `hot`), the same cog as the settings button.
pub fn paint_gear(p: &egui::Painter, r: Rect, hot: bool) {
    if hot {
        p.rect_filled(r, 6.0, theme::icon_hover());
    }
    paint_cog(
        p,
        r.center(),
        if hot { theme::text() } else { theme::muted() },
    );
}

/// Height of a top-bar tab.
pub const TAB_H: f32 = 40.0;
const TAB_FONT: f32 = 15.0;
const TAB_PAD: f32 = 16.0;
const TAB_MIN_W: f32 = 140.0;
const TAB_LABEL_MAX: f32 = 200.0;
/// How far a tab's label sits above its middle.
const TAB_LIFT: f32 = 3.0;

/// Width of a top-bar tab with this label.
pub fn tab_width(ui: &egui::Ui, label: &str, dot: bool, stripe: bool, closable: bool) -> f32 {
    let g = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(theme::fs(TAB_FONT)),
        theme::text(),
    );
    let w = TAB_PAD
        + if dot { 15.0 } else { 0.0 }
        // a pane's tab: its color stripe and its kind's icon
        + if stripe { 11.0 + 20.0 } else { 0.0 }
        + g.size().x.min(TAB_LABEL_MAX)
        // same padding on the right as on the left (the × sits in its own room)
        + if closable { 34.0 } else { TAB_PAD };
    // roomy tabs: short names still get a decent block
    w.max(if closable { TAB_MIN_W } else { 0.0 })
}

/// What kind of program a pane runs, as a small icon (tabs, the bottom bar, Spending).
/// Agents show their maker's logo; the rest are simple marks of our own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Glyph {
    Claude,
    Codex,
    Ollama,
    Antigravity,
    Gemini,
    Copilot,
    OpenCode,
    Agent,
    Server,
    Shell,
    /// A machine over ssh.
    Ssh,
    /// A git branch.
    Git,
    /// A program to run.
    Play,
    /// A web page (browser tab).
    Web,
    /// Tests, checks: a tick in a circle.
    Check,
    /// Make a new one.
    Plus,
    /// The pictures of a Git account.
    Person,
    Work,
    Home,
    Star,
    Heart,
}

impl Glyph {
    /// The icon an entry of the "+" menu names (see `agentdeck_core::model::QUICK_ICONS`).
    pub fn named(name: &str) -> Glyph {
        match name {
            "claude" => Glyph::Claude,
            "codex" => Glyph::Codex,
            "ollama" => Glyph::Ollama,
            "antigravity" => Glyph::Antigravity,
            "gemini" => Glyph::Gemini,
            "copilot" => Glyph::Copilot,
            "opencode" => Glyph::OpenCode,
            "agent" => Glyph::Agent,
            "server" => Glyph::Server,
            "ssh" => Glyph::Ssh,
            "git" => Glyph::Git,
            "play" => Glyph::Play,
            "web" => Glyph::Web,
            "check" => Glyph::Check,
            "person" => Glyph::Person,
            "work" => Glyph::Work,
            "home" => Glyph::Home,
            "star" => Glyph::Star,
            "heart" => Glyph::Heart,
            _ => Glyph::Shell,
        }
    }

    /// The icon chosen for a pane, when it is one that can be drawn.
    pub fn chosen(p: &agentdeck_core::Pane) -> Option<Glyph> {
        p.icon
            .as_deref()
            .filter(|i| agentdeck_core::model::QUICK_ICONS.contains(i))
            .map(Glyph::named)
    }

    /// What to draw for a pane: its chosen icon, else what it is. (`of` stays what it is: a
    /// chosen picture doesn't turn an agent into something else.)
    pub fn mark(p: &agentdeck_core::Pane) -> Glyph {
        Glyph::chosen(p).unwrap_or_else(|| Glyph::of(p))
    }

    pub fn of(p: &agentdeck_core::Pane) -> Glyph {
        use agentdeck_core::{AgentKind, PaneKind};
        // a custom agent or a plain command that runs one of the known agents
        let program = p
            .agent
            .as_ref()
            .and_then(|a| a.program.as_deref())
            .or_else(|| p.command.as_ref()?.first().map(String::as_str));
        let custom = p.agent.as_ref().is_none_or(|a| a.kind == AgentKind::Custom);
        if let Some(known) = program.filter(|_| custom).and_then(Glyph::of_program) {
            return known;
        }
        match (&p.agent, p.kind) {
            (Some(a), _) => match a.kind {
                AgentKind::Claude => Glyph::Claude,
                AgentKind::Codex => Glyph::Codex,
                AgentKind::OllamaClaude => Glyph::Ollama,
                AgentKind::Custom => Glyph::Agent,
            },
            (None, PaneKind::Agent) => Glyph::Agent,
            (None, PaneKind::Server) => Glyph::Server,
            (None, PaneKind::Console) => Glyph::Shell,
            (None, PaneKind::Web) => Glyph::Web,
        }
    }
}

impl Glyph {
    /// The agent a program path or name runs.
    fn of_program(program: &str) -> Option<Glyph> {
        let file = program.rsplit(['\\', '/']).next()?;
        let name = file.split('.').next()?.to_ascii_lowercase();
        Some(match name.as_str() {
            "claude" => Glyph::Claude,
            "codex" => Glyph::Codex,
            "agy" => Glyph::Antigravity,
            "gemini" => Glyph::Gemini,
            "copilot" => Glyph::Copilot,
            "opencode" => Glyph::OpenCode,
            "ollama" => Glyph::Ollama,
            _ => return None,
        })
    }

    /// The agent whose logo this is.
    pub fn agent(self) -> Option<Setup> {
        Some(match self {
            Glyph::Claude => Setup::Claude,
            Glyph::Codex => Setup::Codex,
            Glyph::Ollama => Setup::Ollama,
            Glyph::Antigravity => Setup::Antigravity,
            Glyph::Gemini => Setup::Gemini,
            Glyph::Copilot => Setup::Copilot,
            Glyph::OpenCode => Setup::OpenCode,
            _ => return None,
        })
    }
}

/// Draw `g` centered at `c`, `size` px across.
pub fn paint_glyph(p: &egui::Painter, c: Pos2, size: f32, g: Glyph) {
    let k = size / 24.0;
    let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * k, (y - 12.0) * k);
    let line = |w: f32, col: Color32| Stroke::new((w * k).max(1.0), col);
    if let Some(agent) = g.agent() {
        let side = (size * 0.92).round();
        crate::logos::paint(p, Rect::from_center_size(c, Vec2::splat(side)), agent);
        return;
    }
    match g {
        // drawn above, as their logos
        Glyph::Claude
        | Glyph::Codex
        | Glyph::Ollama
        | Glyph::Antigravity
        | Glyph::Gemini
        | Glyph::Copilot
        | Glyph::OpenCode => {}
        Glyph::Agent => {
            let col = Color32::from_rgb(0x34, 0xD3, 0x99);
            let pts = [
                at(12.0, 3.0),
                at(20.0, 7.5),
                at(20.0, 16.5),
                at(12.0, 21.0),
                at(4.0, 16.5),
                at(4.0, 7.5),
                at(12.0, 3.0),
            ];
            p.add(egui::Shape::line(pts.to_vec(), line(1.8, col)));
            p.circle_filled(c, 2.2 * k, col);
        }
        Glyph::Web => {
            // a globe: a circle, its middle line and a meridian
            let col = Color32::from_rgb(0x0E, 0x95, 0xD8);
            p.circle_stroke(at(12.0, 12.0), 8.5 * k, line(1.8, col));
            p.line_segment([at(3.5, 12.0), at(20.5, 12.0)], line(1.5, col));
            let r = Rect::from_center_size(at(12.0, 12.0), Vec2::new(8.0 * k, 17.0 * k));
            p.add(egui::Shape::ellipse_stroke(
                r.center(),
                r.size() / 2.0,
                line(1.5, col),
            ));
        }
        Glyph::Plus => {
            let col = Color32::from_rgb(0x0E, 0xA5, 0xE9);
            p.line_segment([at(12.0, 5.0), at(12.0, 19.0)], line(2.0, col));
            p.line_segment([at(5.0, 12.0), at(19.0, 12.0)], line(2.0, col));
        }
        Glyph::Person => {
            let col = Color32::from_rgb(0x8B, 0x7C, 0xF6);
            p.circle_stroke(at(12.0, 8.0), 3.8 * k, line(1.8, col));
            let shoulders = [
                (4.5, 20.0),
                (6.0, 16.0),
                (9.0, 14.5),
                (15.0, 14.5),
                (18.0, 16.0),
                (19.5, 20.0),
            ];
            p.add(egui::Shape::line(
                shoulders.iter().map(|(x, y)| at(*x, *y)).collect(),
                line(1.8, col),
            ));
        }
        Glyph::Work => {
            // a briefcase
            let col = Color32::from_rgb(0xD9, 0x8A, 0x2B);
            let body = Rect::from_min_max(at(3.0, 8.0), at(21.0, 20.0));
            p.rect_stroke(body, 2.0 * k, line(1.8, col), egui::StrokeKind::Middle);
            p.add(egui::Shape::line(
                vec![at(8.5, 8.0), at(8.5, 4.5), at(15.5, 4.5), at(15.5, 8.0)],
                line(1.8, col),
            ));
            p.line_segment([at(3.0, 13.0), at(21.0, 13.0)], line(1.5, col));
        }
        Glyph::Home => {
            let col = Color32::from_rgb(0x14, 0xB8, 0xA6);
            let house = [(3.5, 11.5), (12.0, 4.0), (20.5, 11.5)];
            let walls = [(6.0, 10.5), (6.0, 20.0), (18.0, 20.0), (18.0, 10.5)];
            for shape in [&house[..], &walls[..]] {
                p.add(egui::Shape::line(
                    shape.iter().map(|(x, y)| at(*x, *y)).collect(),
                    line(1.8, col),
                ));
            }
        }
        Glyph::Star => {
            let col = Color32::from_rgb(0xE5, 0xB4, 0x1A);
            let pts: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                    let r = if i % 2 == 0 { 9.5 } else { 4.2 };
                    at(12.0 + r * a.cos(), 12.5 + r * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, line(1.8, col)));
        }
        Glyph::Heart => {
            let col = Color32::from_rgb(0xEC, 0x48, 0x99);
            // the usual heart curve, closed
            let pts: Vec<Pos2> = (0..=32)
                .map(|i| {
                    let t = std::f32::consts::TAU * i as f32 / 32.0;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos()
                        - 5.0 * (2.0 * t).cos()
                        - 2.0 * (3.0 * t).cos()
                        - (4.0 * t).cos();
                    at(12.0 + x * 0.56, 11.0 - y * 0.56)
                })
                .collect();
            p.add(egui::Shape::line(pts, line(1.8, col)));
        }
        Glyph::Check => {
            // mid-tones: a pale blue vanished on a light theme
            let col = Color32::from_rgb(0x0E, 0xA5, 0xE9);
            p.circle_stroke(c, 9.0 * k, line(1.8, col));
            p.add(egui::Shape::line(
                vec![at(8.0, 12.5), at(11.0, 15.5), at(16.5, 9.5)],
                line(1.9, col),
            ));
        }
        Glyph::Server => {
            let col = Color32::from_rgb(0x22, 0xC5, 0x5E);
            for y in [4.0, 13.0] {
                let r = Rect::from_min_max(at(3.0, y), at(21.0, y + 7.0));
                p.rect_stroke(r, 2.0 * k, line(1.8, col), egui::StrokeKind::Middle);
                p.circle_filled(at(7.0, y + 3.5), 1.1 * k, col);
            }
        }
        Glyph::Ssh => {
            // a screen on a stand, with a small link mark
            let col = Color32::from_rgb(0xA8, 0x55, 0xF7);
            let r = Rect::from_min_max(at(2.5, 3.5), at(21.5, 15.5));
            p.rect_stroke(r, 2.5 * k, line(1.8, col), egui::StrokeKind::Middle);
            p.line_segment([at(12.0, 15.5), at(12.0, 19.5)], line(1.8, col));
            p.line_segment([at(7.5, 20.0), at(16.5, 20.0)], line(1.8, col));
            p.line_segment([at(7.0, 9.5), at(17.0, 9.5)], line(1.8, col));
            p.add(egui::Shape::line(
                vec![at(14.0, 7.0), at(17.0, 9.5), at(14.0, 12.0)],
                line(1.8, col),
            ));
        }
        Glyph::Git => {
            // a branch: a line with a side line and three dots
            let col = Color32::from_rgb(0xF0, 0x50, 0x32);
            p.line_segment([at(7.0, 6.5), at(7.0, 17.5)], line(1.8, col));
            p.add(egui::Shape::line(
                vec![at(7.0, 14.5), at(10.0, 11.5), at(16.5, 10.5)],
                line(1.8, col),
            ));
            for (x, y) in [(7.0, 5.5), (7.0, 18.5), (17.0, 10.5)] {
                p.circle_filled(at(x, y), 2.1 * k, col);
            }
        }
        Glyph::Play => {
            let col = Color32::from_rgb(0x14, 0xB8, 0xA6);
            p.add(egui::Shape::convex_polygon(
                vec![at(8.0, 5.0), at(8.0, 19.0), at(19.0, 12.0)],
                col.gamma_multiply(0.25),
                line(1.8, col),
            ));
        }
        Glyph::Shell => {
            let col = Color32::from_rgb(0x3B, 0x82, 0xF6);
            let r = Rect::from_min_max(at(2.5, 4.0), at(21.5, 20.0));
            p.rect_stroke(r, 3.0 * k, line(1.8, col), egui::StrokeKind::Middle);
            p.add(egui::Shape::line(
                vec![at(7.0, 10.0), at(9.5, 12.5), at(7.0, 15.0)],
                line(1.8, col),
            ));
            p.line_segment([at(12.0, 15.0), at(17.0, 15.0)], line(1.8, col));
        }
    }
}

/// What a tab shows before its name.
#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    /// Its state as a colored dot (running, waiting, stopped, needs you).
    Dot(Color32),
    /// An agent at work: a small spinning arc.
    Spin(Color32),
    /// An agent that finished what it was asked: a check (orange until you've seen it).
    Done(Color32),
    /// Reconnecting or restarting: a spinner, the icon faded.
    Wait(Color32),
    /// Stopped: a dot, the icon faded.
    Gone(Color32),
}

fn paint_mark(p: &egui::Painter, c: Pos2, m: Mark) {
    match m {
        Mark::Dot(d) | Mark::Gone(d) => {
            p.circle_filled(c, 3.5, d);
        }
        Mark::Spin(col) | Mark::Wait(col) => {
            // a step spinner: 8 steps a second, the window redrawn only when it moves (a smooth
            // one redrew the whole window 30 times a second for as long as an agent worked)
            const STEPS_PER_SEC: f64 = 8.0;
            let t = p.ctx().input(|i| i.time);
            let step = (t * STEPS_PER_SEC).floor();
            let start = (step / STEPS_PER_SEC) as f32 * std::f32::consts::TAU * 0.75;
            let pts: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = start + i as f32 / 16.0 * std::f32::consts::PI * 1.4;
                    c + Vec2::new(a.cos(), a.sin()) * 4.5
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(1.8, col)));
            let next = (step + 1.0) / STEPS_PER_SEC - t;
            p.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(next.max(0.01)));
        }
        Mark::Done(col) => {
            let s = Stroke::new(2.0, col);
            p.line_segment([c + Vec2::new(-4.5, 0.0), c + Vec2::new(-1.5, 3.0)], s);
            p.line_segment([c + Vec2::new(-1.5, 3.0), c + Vec2::new(4.5, -3.5)], s);
        }
    }
}

/// Dot, color stripe and name of a tab, inside `rect`.
/// Where a tab's label is centred: a little above the middle (the tab runs into the panel below,
/// and its label lines up with the bar's other buttons).
fn tab_text_mid(rect: Rect) -> f32 {
    rect.center().y - TAB_LIFT
}

/// Where the dot, stripe, icon and × of a tab are centred: the letters sit lower than the middle
/// of their line (more room above than below), so the marks go down by that much to share the
/// text's line.
fn tab_mark_mid(rect: Rect) -> f32 {
    tab_text_mid(rect) + theme::fs(TAB_FONT) * 0.17
}

fn paint_tab_face(
    p: &egui::Painter,
    rect: Rect,
    label: &str,
    dot: Option<Mark>,
    stripe: Option<Color32>,
    glyph: Option<Glyph>,
    text: Color32,
) {
    let mid = tab_text_mid(rect);
    let g = p.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(theme::fs(TAB_FONT)),
        text,
    );
    let my = tab_mark_mid(rect);
    let mut x = rect.left() + TAB_PAD;
    if let Some(d) = dot {
        paint_mark(p, Pos2::new(x + 3.5, my), d);
        x += 15.0;
    }
    // the pane's color, like the stripe on its card
    if let Some(c) = stripe {
        let bar = Rect::from_min_size(Pos2::new(x, my - 7.0), Vec2::new(3.0, 14.0));
        p.rect_filled(bar, 1.5, c);
        x += 11.0;
        // and what kind of program it is (room for it is in tab_width with the stripe)
        if let Some(g) = glyph {
            let center = Pos2::new(x + 7., my);
            let mut icon = p.clone();
            if matches!(dot, Some(Mark::Wait(_) | Mark::Gone(_))) {
                icon.multiply_opacity(0.4);
            }
            if !crate::artwork::pane_icon(&icon, center, g) {
                paint_glyph(&icon, center, 15., g);
            }
        }
        x += 20.0;
    }
    let clip = Rect::from_min_max(
        Pos2::new(x, rect.top()),
        Pos2::new(x + TAB_LABEL_MAX, rect.bottom()),
    )
    .intersect(p.clip_rect());
    p.with_clip_rect(clip)
        .galley(Pos2::new(x, mid - g.size().y / 2.0), g, text);
}

/// How round the dragged tab's corners are.
pub fn tab_float_radius() -> f32 {
    theme::panel_radius().min(10.0)
}

/// A tab being dragged: it floats above everything at `rect`, lifted off the bar.
pub fn tab_float(
    ctx: &egui::Context,
    rect: Rect,
    label: &str,
    dot: Option<Mark>,
    stripe: Option<Color32>,
    glyph: Option<Glyph>,
) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("tab-drag"),
    ));
    let r = tab_float_radius();
    // (drag_ghost.rs draws the same shadow around the tab's picture)
    p.add(
        egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(120),
        }
        .as_shape(rect, r),
    );
    p.rect_filled(
        rect,
        r,
        theme::card().gamma_multiply(if theme::pal().glass.enabled {
            0.92
        } else {
            1.0
        }),
    );
    p.rect_stroke(
        rect,
        r,
        Stroke::new(
            1.0,
            theme::accent().gamma_multiply(if theme::pal().glass.enabled {
                theme::pal().glass.button_border
            } else {
                1.0
            }),
        ),
        egui::StrokeKind::Inside,
    );
    paint_tab_face(&p, rect, label, dot, stripe, glyph, theme::text());
}

/// An empty tab-sized slot (where a dragged tab will land); `id` keeps the drag alive.
/// The top bar's bottom edge (where the panel starts) this frame.
static TAB_FLOOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn set_tab_floor(y: f32) {
    TAB_FLOOR.store(y.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn tab_gap(ui: &mut egui::Ui, id: egui::Id, w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, TAB_H), Sense::hover());
    ui.interact(rect, id, Sense::drag());
}

/// One tab of the top bar: status dot, name, × (always on the active tab, on hover otherwise).
/// `id` belongs to the tab, not to its place, so it slides when the tabs move around.
/// Returns (clicked, close clicked).
/// The fade over the tab strip's edge where tabs are scrolled out of sight, with how many
/// are hidden that way. True when that count was clicked.
/// `row_mid`: the middle of the tabs' row (their names sit a little above it).
pub fn tab_fade(ui: &mut egui::Ui, strip: Rect, row_mid: f32, left: bool, hidden: usize) -> bool {
    let w = 90.0;
    let r = if left {
        Rect::from_min_max(
            strip.left_top(),
            Pos2::new(strip.left() + w, strip.bottom()),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(strip.right() - w, strip.top()),
            strip.right_bottom(),
        )
    };
    let solid = theme::chrome();
    let with = |a: f32| {
        Color32::from_rgba_unmultiplied(solid.r(), solid.g(), solid.b(), (a * 255.0) as u8)
    };
    // solid at the edge, then easing out to nothing: (distance from the edge, opacity)
    let stops = [(0.0, 1.0), (0.35, 0.92), (0.7, 0.45), (1.0, 0.0)];
    let mut mesh = egui::Mesh::default();
    for (i, (t, a)) in stops.iter().enumerate() {
        let x = if left {
            r.left() + t * w
        } else {
            r.right() - t * w
        };
        mesh.colored_vertex(Pos2::new(x, r.top()), with(*a));
        mesh.colored_vertex(Pos2::new(x, r.bottom()), with(*a));
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    // in the bar's own layer, after the tabs: on top of them
    let p = ui.painter().with_clip_rect(r);
    p.add(egui::Shape::mesh(mesh));
    if hidden == 0 {
        return false;
    }
    // a small count at the very edge
    let label = if left {
        format!("‹ {hidden}")
    } else {
        format!("{hidden} ›")
    };
    let g = p.layout_no_wrap(
        label,
        egui::FontId::proportional(crate::theme::fs(14.5)),
        theme::text(),
    );
    let size = Vec2::new(g.size().x + 18.0, 28.0);
    let c = Pos2::new(
        if left {
            r.left() + 4.0 + size.x / 2.0
        } else {
            r.right() - 4.0 - size.x / 2.0
        },
        // on the tab names' line (the fade reaches down to the panel)
        row_mid - TAB_LIFT,
    );
    let pill = Rect::from_center_size(c, size);
    let resp = ui
        .interact(pill, egui::Id::unique(("tab-more", left)), Sense::click())
        .on_hover_text(if left {
            "Tabs to the left (or scroll with the mouse wheel)"
        } else {
            "Tabs to the right (or scroll with the mouse wheel)"
        });
    let fill = if resp.hovered() {
        theme::hover()
    } else {
        theme::card()
    };
    p.rect_filled(pill, 14.0, fill);
    p.galley(pill.center() - g.size() / 2.0, g, theme::text());
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Paint the bar and selected tab as adjacent regions. Stacking translucent
/// fills would darken the active tab and leave a seam against the panel.
pub fn glass_bar(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    let id = egui::Id::unique("glass-tab");
    ui.data_mut(|d| d.remove::<Vec<(Rect, Rect)>>(id));
    let screen = ui.ctx().content_rect();
    let bar = Rect::from_min_max(
        screen.min,
        Pos2::new(screen.right(), ui.max_rect().bottom()),
    );
    let painter = ui.painter().with_clip_rect(bar);
    let bg = painter.add(egui::Shape::Noop);
    contents(ui);
    let glass = theme::pal().glass;
    let tint = glass.tint(theme::chrome(), 1.0);
    let tabs = ui
        .data(|d| d.get_temp::<Vec<(Rect, Rect)>>(id))
        .unwrap_or_default();
    let mesh = tab_bar_mesh(bar, tabs, tint, glass.panel());
    painter.set(bg, egui::Shape::mesh(mesh));
}

fn tab_bar_mesh(
    bar: Rect,
    mut tabs: Vec<(Rect, Rect)>,
    tint: Color32,
    panel: Color32,
) -> egui::Mesh {
    tabs.retain(|(r, clip)| r.intersect(*clip).intersects(bar));
    tabs.sort_by(|a, b| a.0.left().total_cmp(&b.0.left()));
    let mut mesh = egui::Mesh::default();
    if tabs.is_empty() {
        mesh.add_colored_rect(bar, tint);
    }
    // Give each active split tab its own slice of the bar. Meeting at the
    // midpoint prevents overlapping translucent corners from darkening.
    let mut left = bar.left();
    for (i, &(tab, clip)) in tabs.iter().enumerate() {
        let right = tabs.get(i + 1).map_or(bar.right(), |(next, _)| {
            ((tab.right() + next.left()) * 0.5).clamp(left, bar.right())
        });
        let slice = Rect::from_min_max(Pos2::new(left, bar.top()), Pos2::new(right, bar.bottom()));
        append_tab_slice(&mut mesh, slice, tab, clip, tint, panel);
        left = right;
    }
    mesh
}

fn append_tab_slice(
    mesh: &mut egui::Mesh,
    bar: Rect,
    tab: Rect,
    clip: Rect,
    tint: Color32,
    panel: Color32,
) {
    let radius = tab_radius().min(tab.height() * 0.5);
    mesh.add_colored_rect(
        Rect::from_min_max(bar.min, Pos2::new(bar.right(), tab.top())),
        tint,
    );
    let edges = |y: f32| {
        let curve = |dy: f32| {
            radius
                - (radius * radius - (radius - dy).max(0.0).powi(2))
                    .max(0.0)
                    .sqrt()
        };
        let dx = curve(y - tab.top()) - curve(bar.bottom() - y);
        let bound = |x: f32| {
            x.max(clip.left())
                .min(clip.right())
                .clamp(bar.left(), bar.right())
        };
        [
            bar.left(),
            bound(tab.left() + dx),
            bound(tab.right() - dx),
            bar.right(),
        ]
    };
    let mut y = tab.top();
    while y < bar.bottom() {
        let next = (y + 0.5).min(bar.bottom());
        let (a, b) = (edges(y), edges(next));
        for (i, color) in [tint, panel, tint].into_iter().enumerate() {
            let k = mesh.vertices.len() as u32;
            for (xs, h) in [(a, y), (b, next)] {
                mesh.colored_vertex(Pos2::new(xs[i], h), color);
                mesh.colored_vertex(Pos2::new(xs[i + 1], h), color);
            }
            mesh.add_triangle(k, k + 1, k + 2);
            mesh.add_triangle(k + 2, k + 1, k + 3);
        }
        y = next;
    }
}

/// The radius of a tab's corners: rounded on top, and the inward curves at the bottom of
/// the selected one, where it flows into the panel.
pub fn tab_radius() -> f32 {
    theme::panel_radius().min(10.0).round()
}

/// Space between tabs: room for the selected tab's bottom curves, so they never reach the
/// tab beside it.
pub fn tab_spacing() -> f32 {
    (tab_radius() + 4.0).max(8.0)
}

/// Where the first tab starts, from the panel's edge: past the panel's own rounded corner,
/// so the selected tab's curve lands on the panel's straight top edge.
pub fn tab_inset() -> f32 {
    theme::panel_radius() + tab_radius() + 2.0
}

#[allow(clippy::too_many_arguments)]
pub fn tab(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    dot: Option<Mark>,
    stripe: Option<Color32>,
    glyph: Option<Glyph>,
    active: bool,
    closable: bool,
) -> (bool, bool, egui::Response) {
    let w = tab_width(ui, label, dot.is_some(), stripe.is_some(), closable);
    // like herdr: every tab is its own block, rounded on top, resting on the panel.
    let (slot, _) = ui.allocate_exact_size(Vec2::new(w, TAB_H), Sense::hover());
    let resp = ui.interact(slot, id, Sense::click_and_drag());
    // its name for screen readers (and UI automation): the tab's label, selected or not
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));
    // tabs slide to a new place (measured from the strip, so scrolling stays instant)
    let origin = ui.min_rect().left();
    let x = ui
        .ctx()
        .animate_value_with_time(id.with("x"), slot.left() - origin, 0.14);
    let mut rect = slot.translate(Vec2::new(x - (slot.left() - origin), 0.0));
    // the name and the × stay where the row puts them
    let face = rect;
    // down to the bar's bottom edge, so the tab always rests on the panel (the bar grows
    // with the density, the tab's row doesn't)
    let floor = f32::from_bits(TAB_FLOOR.load(std::sync::atomic::Ordering::Relaxed));
    if floor > rect.bottom() && floor - rect.bottom() < 40.0 {
        rect.max.y = floor;
    }
    let p = ui.painter();
    let r = tab_radius() as u8;
    // the active tab is the panel; the others have no background (like the "+")
    // until the mouse is over them
    let glass = theme::pal().glass;
    let strength = crate::glass::hover(ui, id, resp.hovered() && !active);
    if active && theme::pal().layout.tab_style != agentdeck_core::theme::TabStyle::Pill {
        let block = theme::pal().layout.tab_style == agentdeck_core::theme::TabStyle::Block;
        if block {
            p.rect_filled(rect, 0., theme::selected());
        }
        let y = if block {
            rect.top()
        } else {
            rect.bottom() - 3.
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), 3.)),
            0.,
            theme::accent(),
        );
    } else if glass.enabled {
        if active {
            ui.data_mut(|d| {
                d.get_temp_mut_or_default::<Vec<(Rect, Rect)>>(egui::Id::unique("glass-tab"))
                    .push((rect, p.clip_rect()))
            });
            p.add(crate::glass::reflection(rect, r as f32, 0.0));
        } else if strength > 0.0 {
            // Leave a clear gap above the panel for inactive tabs.
            let hover = Rect::from_center_size(
                face.center() - Vec2::new(0., TAB_LIFT),
                Vec2::new(face.width(), face.height() - 8.),
            );
            p.rect_filled(
                hover,
                r,
                crate::glass::wash(stripe.unwrap_or_else(theme::accent), strength),
            );
            p.add(crate::glass::surface_reflection(
                hover,
                r as f32,
                glass.glass_reflection * strength * 4.,
            ));
        }
    } else {
        let fill = if active {
            theme::panel()
        } else if resp.hovered() {
            theme::card()
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(
            rect,
            egui::CornerRadius {
                nw: r,
                ne: r,
                sw: 0,
                se: 0,
            },
            fill,
        );
        if active {
            // it flows into the panel below: inward curves at its bottom corners, as round
            // it flows into the panel below: inward curves at its bottom corners, each at most
            // half the gap, so two lit neighbours (a split) meet instead of cutting each other
            let f = (r as f32).min(tab_spacing() / 2.0).max(3.0);
            for (corner, sign) in [(rect.left_bottom(), -1.0), (rect.right_bottom(), 1.0)] {
                let sq = Rect::from_two_pos(corner, corner + Vec2::new(sign * f, -f));
                let fp = p.with_clip_rect(sq.intersect(p.clip_rect()));
                fp.rect_filled(sq, 0.0, theme::panel());
                fp.circle_filled(corner + Vec2::new(sign * f, -f), f, theme::chrome());
            }
        }
    }
    paint_tab_face(
        p,
        face,
        label,
        dot,
        stripe,
        glyph,
        if active {
            theme::text()
        } else {
            theme::muted().lerp_to_gamma(theme::text(), (strength * 5.).min(1.))
        },
    );
    let mut close = false;
    if closable {
        let cr = Rect::from_center_size(
            Pos2::new(face.right() - 16.0, tab_mark_mid(face)),
            Vec2::splat(18.0),
        );
        let hover_x = ui.rect_contains_pointer(cr);
        if active || resp.hovered() || hover_x {
            if hover_x {
                ui.painter().rect_filled(cr, 4.0, theme::icon_hover());
            }
            let c = cr.center();
            let s = Stroke::new(
                1.2,
                if hover_x {
                    theme::text()
                } else {
                    theme::muted()
                },
            );
            ui.painter()
                .line_segment([c + Vec2::new(-3.5, -3.5), c + Vec2::new(3.5, 3.5)], s);
            ui.painter()
                .line_segment([c + Vec2::new(-3.5, 3.5), c + Vec2::new(3.5, -3.5)], s);
        }
        // the × or a middle click (like a browser tab)
        if (resp.clicked() && hover_x) || resp.middle_clicked() {
            close = true;
        }
    }
    (resp.clicked() && !close, close, resp)
}

/// Rounded rectangle outlined with small dots (an empty drop spot).
pub fn dotted_rect(p: &egui::Painter, r: Rect, radius: f32, col: Color32) {
    let rr = radius.min(r.height() / 2.0);
    let mut pts: Vec<Pos2> = Vec::new();
    // walk the rounded outline and drop a dot every few pixels
    let corners = [
        (
            r.right_top() + Vec2::new(-rr, rr),
            -std::f32::consts::FRAC_PI_2,
        ),
        (r.right_bottom() + Vec2::new(-rr, -rr), 0.0),
        (
            r.left_bottom() + Vec2::new(rr, -rr),
            std::f32::consts::FRAC_PI_2,
        ),
        (r.left_top() + Vec2::new(rr, rr), std::f32::consts::PI),
    ];
    for (c, a0) in corners {
        for i in 0..=8 {
            let a = a0 + std::f32::consts::FRAC_PI_2 * i as f32 / 8.0;
            pts.push(c + Vec2::new(a.cos(), a.sin()) * rr);
        }
    }
    pts.push(pts[0]);
    let mut carry = 0.0;
    let gap = 6.0;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        let mut t = carry;
        while t < len {
            p.circle_filled(a + (b - a) * (t / len), 1.1, col.gamma_multiply(0.8));
            t += gap;
        }
        carry = t - len;
    }
}

/// Buttons drawn after this call show no background until hovered (icon-style, like herdr).
pub fn flat_buttons(ui: &mut egui::Ui) {
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::NONE;
    if theme::pal().glass.enabled {
        for state in [&mut w.hovered, &mut w.open, &mut w.active] {
            state.weak_bg_fill = Color32::TRANSPARENT;
            state.bg_fill = state.weak_bg_fill;
            state.expansion = 0.0;
        }
    }
}

/// The × used at the top right of panels and dialogs.
pub fn close_x(ui: &mut egui::Ui) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    crate::glass::icon(ui, r, &resp, 6.0);
    let col = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    let c = r.center();
    let d = 5.5;
    let st = Stroke::new(1.6, col);
    ui.painter()
        .line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], st);
    ui.painter()
        .line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], st);
    resp.on_hover_text("Close")
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    #[test]
    fn split_tabs_cover_the_bar_once_and_reach_the_panel() {
        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(400., 56.));
        let tab = |x| Rect::from_min_size(Pos2::new(x, 16.), Vec2::new(100., 40.));
        let clip = Rect::from_min_max(Pos2::new(40., 0.), Pos2::new(340., 56.));
        let mesh = tab_bar_mesh(
            bar,
            vec![(tab(280.), clip), (tab(10.), clip), (tab(420.), clip)],
            Color32::BLACK,
            Color32::WHITE,
        );
        let mut area = 0.;
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let pos = |i: usize| mesh.vertices[triangle[i] as usize].pos;
            area += ((pos(1) - pos(0)).rot90().dot(pos(2) - pos(0))).abs() * 0.5;
        }
        assert!((area - bar.area()).abs() < 0.1);
        let bottom: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == Color32::WHITE && v.pos.y == bar.bottom())
            .map(|v| v.pos.x)
            .collect();
        assert!(bottom.contains(&40.) && bottom.contains(&340.));
        assert!(bottom.iter().all(|x| (40.0..=340.0).contains(x)));
    }
}

#[cfg(test)]
mod glyph_tests {
    use super::Glyph;

    #[test]
    fn known_agents_are_recognised_by_their_program() {
        assert_eq!(Glyph::of_program("agy"), Some(Glyph::Antigravity));
        assert_eq!(
            Glyph::of_program("C:\\tools\\OpenCode.cmd"),
            Some(Glyph::OpenCode)
        );
        assert_eq!(Glyph::of_program("/usr/bin/copilot"), Some(Glyph::Copilot));
        assert_eq!(Glyph::of_program("npm"), None);
    }
}
