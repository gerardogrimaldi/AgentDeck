//! AgentDeck Setup: a small installer window in AgentDeck's own style.
//! `AgentDeck-Setup.exe` installs; `AgentDeck-Setup.exe --uninstall` removes it
//! (that's what Windows runs from Settings → Apps → Installed apps).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod install;

use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke, Vec2, ViewportCommand};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const BG: Color32 = Color32::from_rgb(0x0F, 0x11, 0x17);
const PANEL: Color32 = Color32::from_rgb(0x16, 0x19, 0x25);
const CARD: Color32 = Color32::from_rgb(0x1C, 0x20, 0x30);
const BORDER: Color32 = Color32::from_rgb(0x2A, 0x2F, 0x45);
const TEXT: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xF0);
const MUTED: Color32 = Color32::from_rgb(0x8A, 0x90, 0xA8);
const ACCENT: Color32 = Color32::from_rgb(0x8B, 0x7C, 0xF6);
const GREEN: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x97);
const RED: Color32 = Color32::from_rgb(0xFF, 0x5C, 0x7A);

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let uninstall = has("--uninstall");
    if has("--silent") {
        std::process::exit(silent(&args, uninstall));
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-256.png"))
        .unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(if uninstall {
                "Uninstall AgentDeck"
            } else {
                "AgentDeck Setup"
            })
            .with_inner_size([680.0, 540.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "AgentDeck Setup",
        options,
        Box::new(move |cc| Ok(Box::new(Setup::new(&cc.egui_ctx, uninstall)))),
    )
}

#[derive(Clone, PartialEq)]
enum Page {
    Welcome,
    Options,
    Working,
    Done,
    Failed(String),
    UninstallAsk,
}

struct Progress {
    text: String,
    frac: f32,
    result: Option<Result<(), String>>,
}

struct Setup {
    page: Page,
    uninstall: bool,
    opts: install::Options,
    dir_text: String,
    existing: Option<PathBuf>,
    delete_settings: bool,
    progress: Arc<Mutex<Progress>>,
    corners: bool,
    icon: Option<egui::TextureHandle>,
}

impl Setup {
    fn new(ctx: &egui::Context, uninstall: bool) -> Setup {
        style(ctx);
        let existing = install::existing_dir();
        let dir = if uninstall {
            std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(install::default_dir)
        } else {
            existing.clone().unwrap_or_else(install::default_dir)
        };
        Setup {
            page: if uninstall {
                Page::UninstallAsk
            } else {
                Page::Welcome
            },
            uninstall,
            dir_text: dir.display().to_string(),
            opts: install::Options {
                dir,
                desktop: true,
                start_menu: true,
                path: true,
                at_login: false,
                open_after: true,
            },
            existing,
            delete_settings: false,
            progress: Arc::new(Mutex::new(Progress {
                text: String::new(),
                frac: 0.0,
                result: None,
            })),
            corners: false,
            icon: eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-128.png"))
                .ok()
                .map(|d| {
                    let img = egui::ColorImage::from_rgba_unmultiplied(
                        [d.width as usize, d.height as usize],
                        &d.rgba,
                    );
                    ctx.load_texture("icon", img, egui::TextureOptions::LINEAR)
                }),
        }
    }

    fn start_work(&mut self, ctx: &egui::Context) {
        self.page = Page::Working;
        let p = self.progress.clone();
        let ctx = ctx.clone();
        let opts = self.opts.clone();
        let uninstall = self.uninstall;
        let delete_settings = self.delete_settings;
        std::thread::spawn(move || {
            let p2 = p.clone();
            let c2 = ctx.clone();
            let step = move |t: &str, f: f32| {
                if let Ok(mut g) = p2.lock() {
                    g.text = t.to_string();
                    g.frac = f;
                }
                c2.request_repaint();
            };
            let r = if uninstall {
                install::uninstall(&opts.dir, delete_settings, &step)
            } else {
                install::install(&opts, &step)
            };
            if let Ok(mut g) = p.lock() {
                g.result = Some(r.map_err(|e| format!("{e:#}")));
            }
            ctx.request_repaint();
        });
    }
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) =
        agentdeck_core::theme::find_font("Segoe UI Variable").and_then(|p| std::fs::read(p).ok())
    {
        fonts
            .font_data
            .insert("ui".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "ui".into());
    }
    // symbols such as ✓ come from Windows' symbol font, as a fallback
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    if let Ok(bytes) = std::fs::read(
        std::path::Path::new(&windir)
            .join("Fonts")
            .join("seguisym.ttf"),
    ) {
        fonts.font_data.insert(
            "symbols".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("symbols".into());
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.override_text_color = Some(TEXT);
        v.extreme_bg_color = Color32::from_rgb(0x0B, 0x0D, 0x12);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.5);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x25, 0x2A, 0x3D);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x30, 0x36, 0x50);
        s.spacing.item_spacing = egui::vec2(10.0, 12.0);
        s.spacing.button_padding = egui::vec2(16.0, 8.0);
        s.spacing.interact_size.y = 28.0;
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        s.text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
    });
}

fn primary(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
            .fill(ACCENT)
            .min_size(Vec2::new(120.0, 34.0)),
    )
    .clicked()
}

fn secondary(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add(egui::Button::new(label).min_size(Vec2::new(100.0, 34.0)))
        .clicked()
}

fn round_corners(frame: &eframe::Frame) {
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
        if let Ok(h) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                let v: u32 = 2;
                // SAFETY: valid HWND from winit; the value outlives the call.
                unsafe {
                    DwmSetWindowAttribute(w.hwnd.get(), 33, &v as *const u32 as *const _, 4);
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = frame;
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if !self.corners {
            round_corners(frame);
            self.corners = true;
        }
        let ctx = ui.ctx().clone();
        // finished work → result page
        if self.page == Page::Working {
            if let Some(r) = self.progress.lock().ok().and_then(|g| g.result.clone()) {
                self.page = match r {
                    Ok(()) => Page::Done,
                    Err(e) => Page::Failed(e),
                };
            }
        }

        // title bar: drag to move, close
        egui::Panel::top("bar")
            .exact_size(40.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(t) = &self.icon {
                        ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(20.0)));
                    }
                    ui.label(
                        RichText::new(if self.uninstall {
                            "Uninstall AgentDeck"
                        } else {
                            "AgentDeck Setup"
                        })
                        .color(MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(40.0, 28.0), Sense::click());
                        if resp.hovered() {
                            ui.painter()
                                .rect_filled(r, 6.0, Color32::from_rgb(0xE8, 0x11, 0x23));
                        }
                        let c = r.center();
                        let s = Stroke::new(
                            1.2,
                            if resp.hovered() {
                                Color32::WHITE
                            } else {
                                MUTED
                            },
                        );
                        ui.painter()
                            .line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], s);
                        ui.painter()
                            .line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(5.0, -5.0)], s);
                        if resp.clicked() && self.page != Page::Working {
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        let rest = ui.available_rect_before_wrap();
                        if ui
                            .interact(rest, egui::Id::unique("setup-drag"), Sense::drag())
                            .drag_started()
                        {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    });
                });
            });

        // buttons pinned to the bottom, so they always show whatever the scaling
        egui::Panel::bottom("buttons")
            .exact_size(66.0)
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin {
                left: 36,
                right: 36,
                top: 12,
                bottom: 18,
            }))
            .show(ui, |ui| {
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| match self.page.clone() {
                        Page::Welcome => {
                            if primary(ui, "Continue") {
                                self.page = Page::Options;
                            }
                        }
                        Page::Options => {
                            if primary(
                                ui,
                                if self.existing.is_some() {
                                    "Update"
                                } else {
                                    "Install"
                                },
                            ) {
                                self.opts.dir = PathBuf::from(self.dir_text.trim());
                                self.start_work(&ctx);
                            }
                            if secondary(ui, "Back") {
                                self.page = Page::Welcome;
                            }
                        }
                        Page::Working => {}
                        Page::Done if self.uninstall => {
                            if primary(ui, "Close") {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                        Page::Done => {
                            let label = if self.opts.open_after {
                                "Open AgentDeck"
                            } else {
                                "Close"
                            };
                            if primary(ui, label) {
                                if self.opts.open_after {
                                    install::launch(&self.opts.dir);
                                }
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                        Page::Failed(_) => {
                            if primary(ui, "Try again") {
                                self.page = if self.uninstall {
                                    Page::UninstallAsk
                                } else {
                                    Page::Options
                                };
                            }
                            if secondary(ui, "Close") {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                        Page::UninstallAsk => {
                            let running = install::app_running();
                            ui.add_enabled_ui(!running, |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Uninstall")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(RED)
                                        .min_size(Vec2::new(120.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    self.start_work(&ctx);
                                }
                            });
                            if secondary(ui, "Cancel") {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                    },
                );
            });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 36, right: 36, top: 24, bottom: 8 })).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            match self.page.clone() {
                Page::Welcome => {
                    ui.horizontal(|ui| {
                        if let Some(t) = &self.icon {
                            ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(64.0)));
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new("AgentDeck").size(28.0).strong());
                            ui.label(RichText::new(format!("Version {}", install::VERSION)).color(MUTED));
                        });
                    });
                    ui.add_space(14.0);
                    ui.label(RichText::new("One window for your terminals, coding agents and dev servers.").size(16.0));
                    ui.label(RichText::new("Installs for your user only — no administrator rights needed. Your settings live in Documents\\AgentDeck and are kept on updates.").color(MUTED));
                    if let Some(d) = &self.existing {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("AgentDeck is already installed in {} — this will update it.", d.display())).color(GREEN));
                    }
                    if !install::has_payload() {
                        ui.add_space(6.0);
                        ui.label(RichText::new("Development build without the app inside: use AgentDeck-Setup.exe from a release.").color(RED));
                    }
                }
                Page::Options => {
                    ui.label(RichText::new("Install options").size(20.0).strong());
                    ui.add_space(6.0);
                    ui.label(RichText::new("Location").color(MUTED));
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 90.0).max(200.0);
                        ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(w));
                        if ui.button("Reset").on_hover_text("Back to the default folder").clicked() {
                            self.dir_text = install::default_dir().display().to_string();
                        }
                    });
                    ui.add_space(8.0);
                    egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(14).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.checkbox(&mut self.opts.desktop, "Desktop shortcut");
                        ui.checkbox(&mut self.opts.start_menu, "Start menu shortcut");
                        ui.checkbox(&mut self.opts.path, "Add `agentdeck` to the command line (PATH)");
                        ui.checkbox(&mut self.opts.at_login, "Start AgentDeck when I log in to Windows");
                        ui.checkbox(&mut self.opts.open_after, "Open AgentDeck when finished");
                    });
                }
                Page::Working => {
                    let (text, frac) = self.progress.lock().map(|g| (g.text.clone(), g.frac)).unwrap_or_default();
                    ui.add_space(50.0);
                    ui.label(RichText::new(if self.uninstall { "Uninstalling…" } else { "Installing…" }).size(20.0).strong());
                    ui.add_space(10.0);
                    ui.add(egui::ProgressBar::new(frac).desired_width(ui.available_width()).fill(ACCENT).corner_radius(6));
                    ui.label(RichText::new(text).color(MUTED));
                }
                Page::Done => {
                    ui.add_space(30.0);
                    ui.label(RichText::new("✓").size(40.0).color(GREEN));
                    if self.uninstall {
                        ui.label(RichText::new("AgentDeck was removed").size(22.0).strong());
                        ui.label(RichText::new(if self.delete_settings { "Your settings were deleted too." } else { "Your settings are still in Documents\\AgentDeck." }).color(MUTED));
                    } else {
                        ui.label(RichText::new("AgentDeck is ready").size(22.0).strong());
                        ui.label(RichText::new(format!("Installed in {}", self.opts.dir.display())).color(MUTED));
                        if self.opts.path {
                            ui.label(RichText::new("Open a new terminal to use the `agentdeck` command.").color(MUTED));
                        }
                    }
                }
                Page::Failed(e) => {
                    ui.add_space(30.0);
                    ui.label(RichText::new("Something went wrong").size(22.0).strong().color(RED));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        ui.label(RichText::new(e).monospace().color(MUTED));
                    });
                }
                Page::UninstallAsk => {
                    ui.label(RichText::new("Uninstall AgentDeck?").size(22.0).strong());
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("From {}", self.opts.dir.display())).color(MUTED));
                    ui.label(RichText::new("Removes the program, its shortcuts, the command-line entry and the Windows registration.").color(MUTED));
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.delete_settings, "Also delete my settings (Documents\\AgentDeck: spaces, themes, backups)");
                    let running = install::app_running();
                    if running {
                        ui.label(RichText::new("AgentDeck is open — close it first (its terminals will end).").color(RED));
                    }
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                }
            }
            });
        });
    }
}

/// Exit codes (documented in docs/INSTALLER.md).
const EXIT_OK: i32 = 0;
const EXIT_FAILED: i32 = 1;
const EXIT_DISK_FULL: i32 = 112;
const EXIT_IN_PROGRESS: i32 = 1618;

/// True if another AgentDeck setup is already running (held until this process exits).
fn another_setup_running() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *const core::ffi::c_void, owner: i32, name: *const u16) -> isize;
        fn GetLastError() -> u32;
    }
    const ERROR_ALREADY_EXISTS: u32 = 183;
    let name: Vec<u16> = "Local\\AgentDeck-Setup\0".encode_utf16().collect();
    // SAFETY: plain Win32 call with a NUL-terminated name; the handle is kept for the
    // life of the process on purpose (it is the lock)
    unsafe {
        let h = CreateMutexW(core::ptr::null(), 0, name.as_ptr());
        h != 0 && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

/// Exit code for an install / uninstall error.
fn exit_code_for(e: &anyhow::Error) -> i32 {
    let disk_full = e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .and_then(|io| io.raw_os_error())
            .is_some_and(|code| code == 112 || code == 39)
    });
    if disk_full {
        EXIT_DISK_FULL
    } else {
        EXIT_FAILED
    }
}

/// `--silent`: no window. Exit codes: see `EXIT_*` and docs/INSTALLER.md.
fn silent(args: &[String], uninstall: bool) -> i32 {
    if another_setup_running() {
        eprintln!("error: another AgentDeck setup is already running");
        return EXIT_IN_PROGRESS;
    }
    let has = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let log = |t: &str, _f: f32| eprintln!("{t}");
    let result = if uninstall {
        let dir = value("--dir")
            .map(PathBuf::from)
            .or_else(install::existing_dir)
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|e| e.parent().map(|p| p.to_path_buf()))
            })
            .unwrap_or_else(install::default_dir);
        install::uninstall(&dir, has("--delete-settings"), &log)
    } else {
        let o = install::Options {
            dir: value("--dir")
                .map(PathBuf::from)
                .or_else(install::existing_dir)
                .unwrap_or_else(install::default_dir),
            desktop: !has("--no-desktop"),
            start_menu: !has("--no-start-menu"),
            path: !has("--no-path"),
            at_login: has("--at-login"),
            open_after: has("--open"),
        };
        let r = install::install(&o, &log);
        if r.is_ok() && o.open_after {
            install::launch(&o.dir);
        }
        r
    };
    match result {
        Ok(()) => EXIT_OK,
        Err(e) => {
            eprintln!("error: {e:#}");
            exit_code_for(&e)
        }
    }
}
