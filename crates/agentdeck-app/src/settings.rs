//! Settings window: app startup and defaults.

use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::setup::Setup;
use agentdeck_core::shortcuts as sc;
use agentdeck_core::util::parse_duration;
use agentdeck_core::*;
use eframe::egui::{self, RichText};

/// A pairing code on show: its links, a QR code for each, and when it was made.
struct Pairing {
    /// The 6 digits, "482 913": for the Home Screen copy of the page, which can't scan.
    short: String,
    urls: Vec<String>,
    qrs: Vec<Vec<Vec<bool>>>,
    made: std::time::Instant,
}

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    draft: Option<Settings>,
    error: Option<String>,
    /// The phone settings as saved (the page only runs for what is saved).
    saved_phone: Phone,
    pairing: Option<Pairing>,
    phones: Vec<agentdeck_core::phone::Paired>,
    /// This PC's addresses, looked up when the window opens (and on "Check again").
    addrs: Addrs,
    /// What Windows Firewall blocks the phone page on (checked in the background when Settings
    /// opens, and again after "Allow it"); None while checking.
    firewall: std::sync::Arc<std::sync::Mutex<Option<Vec<agentdeck_core::firewall::Blocked>>>>,
    /// Wi-Fi was picked while it was off: waits for a yes (it is not encrypted), keeping what was picked.
    wifi_ask: Option<PhoneNetwork>,
    /// Whether the page really answers at its addresses, and when that was last tried.
    answering: Option<(std::time::Instant, bool)>,
    /// The answer check running off the window's thread, and its result.
    probe_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    probe_result: std::sync::Arc<std::sync::Mutex<Option<bool>>>,
    /// Which editors are installed, looked up once (each look checks files and searches PATH;
    /// the window asked every frame, for every editor in the list).
    editors_found: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, bool>>>,
    /// The internet address (Funnel) was ticked: waits for a yes.
    public_ask: bool,
    /// The spaces (id, name), for choosing which notify the phones; and the phones that have
    /// notifications on (their ids), with the last test sent.
    spaces: Vec<(String, String)>,
    push_on: Vec<String>,
    push_note: Option<(String, std::time::Instant)>,
    /// The shortcut waiting for its new keys, and what to tell about the last keys that did not work.
    capturing: Option<&'static str>,
    shortcut_msg: Option<String>,
    /// The accounts (profiles) and who is logged in to each; filled by the app when Settings opens.
    accounts: Vec<agentdeck_core::accounts::Account>,
    /// The command of each "+" menu entry as text (parallel to `quick_add`).
    quick_cmd: Vec<String>,
    new_account: String,
    new_account_codex: bool,
}

/// The phones that are paired.
fn read_phones() -> Vec<agentdeck_core::phone::Paired> {
    Home::locate()
        .map(|h| agentdeck_core::phone::list(&h.dir))
        .unwrap_or_default()
}

/// The entries of the "+" menu that are yours: what each is called, what it makes, its icon.
fn quick_menu_card(ui: &mut egui::Ui, d: &mut Settings, cmds: &mut Vec<String>) {
    use agentdeck_core::model::{QuickItem, QuickKind, QUICK_ICONS};
    // keep the command texts in step with the entries
    cmds.resize(d.quick_add.len(), String::new());
    let kinds = [
        (QuickKind::Terminal, "A terminal"),
        (QuickKind::Claude, "Claude Code"),
        (QuickKind::Codex, "Codex"),
        (QuickKind::Command, "A command"),
        (QuickKind::Ssh, "A fixed SSH machine"),
        (QuickKind::AskSsh, "Ask for the SSH machine"),
    ];
    let mut remove = None;
    for (i, q) in d.quick_add.iter_mut().enumerate() {
        egui::Frame::new()
            .fill(theme::card())
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                    crate::chrome::paint_glyph(
                        ui.painter(),
                        r.center(),
                        18.0,
                        crate::chrome::Glyph::named(q.icon_name()),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut q.label)
                            .hint_text("name in the menu")
                            .desired_width(150.0),
                    );
                    egui::ComboBox::from_id_salt(("quick-kind", i))
                        .selected_text(
                            kinds
                                .iter()
                                .find(|(k, _)| *k == q.kind)
                                .map(|(_, l)| *l)
                                .unwrap_or(""),
                        )
                        .show_glass(ui, |ui| {
                            for (k, l) in kinds {
                                ui.pick_value(&mut q.kind, k, l);
                            }
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::kit::small_button(ui, "Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Icon").small().color(theme::muted()));
                    let shown = q.icon.clone().unwrap_or_else(|| "automatic".into());
                    egui::ComboBox::from_id_salt(("quick-icon", i))
                        .selected_text(shown)
                        .show_glass(ui, |ui| {
                            ui.pick_value(&mut q.icon, None, "automatic");
                            for name in QUICK_ICONS {
                                ui.pick_value(&mut q.icon, Some((*name).to_string()), *name);
                            }
                        });
                    match q.kind {
                        QuickKind::Command => {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut cmds[i])
                                    .hint_text("npm run dev")
                                    .desired_width(f32::INFINITY),
                            );
                            if r.changed() {
                                q.command = agentdeck_core::util::split_command(&cmds[i]);
                            }
                        }
                        QuickKind::Ssh => {
                            let mut host = q.ssh.clone().unwrap_or_default();
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut host)
                                        .hint_text("user@host")
                                        .desired_width(f32::INFINITY),
                                )
                                .changed()
                            {
                                q.ssh = Some(host);
                            }
                        }
                        _ => {}
                    }
                });
            });
        ui.add_space(4.0);
    }
    if let Some(i) = remove {
        d.quick_add.remove(i);
        cmds.remove(i);
    }
    if d.quick_add.len() < 12
        && crate::glass::action(ui, egui::Button::new("+ Add an entry"), None).clicked()
    {
        d.quick_add.push(QuickItem {
            label: "New entry".into(),
            ..Default::default()
        });
        cmds.push(String::new());
    }
}

/// A toggle drawn as a small rounded pill: lit when on, dim when off.
fn pill(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let (fill, stroke, text) = if *on {
        (
            theme::accent().gamma_multiply(0.35),
            theme::accent(),
            theme::text(),
        )
    } else {
        (
            egui::Color32::TRANSPARENT,
            theme::muted().gamma_multiply(0.45),
            theme::muted(),
        )
    };
    let mut r = crate::glass::action(
        ui,
        egui::Button::new(RichText::new(label).color(text))
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, stroke))
            .corner_radius(12.0)
            .min_size(egui::vec2(0.0, 26.0)),
        (*on).then(theme::accent),
    );
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "● Tailscale  100.64.0.1:7899", or what is missing.
fn address_row(ui: &mut egui::Ui, name: &str, addr: Option<String>, missing: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        let color = if addr.is_some() {
            theme::running()
        } else {
            theme::attention()
        };
        ui.painter().circle_filled(r.center(), 4.0, color);
        ui.label(RichText::new(name).strong());
        match addr {
            Some(a) => ui.label(RichText::new(a).monospace()),
            None => ui.label(RichText::new(missing).small().color(theme::attention())),
        };
    });
}

/// The internet address (Tailscale Funnel): the switch, asking first (`ask`), its limits and state.
fn public_controls(ui: &mut egui::Ui, ask: &mut bool, phone: &mut Phone) {
    {
        let mut on = phone.public;
        if ui
            .checkbox(&mut on, "Also from anywhere, with no VPN on the phone (Tailscale Funnel)")
            .on_hover_text("Publishes the page on the internet at https://<this PC's Tailscale name>. Phones already paired can use it without the Tailscale app; nobody can pair there.")
            .changed()
        {
            if on {
                *ask = true;
            } else {
                phone.public = false;
            }
        }
        if *ask {
            crate::kit::card().show(ui, |ui| {
                ui.label(RichText::new("Put the phone page on the internet?").strong());
                ui.label(
                    RichText::new(
                        "Anyone can reach the address, and the page can type into your consoles, which is control of this PC. AgentDeck keeps it tight: no pairing there (only phones you paired at home or over Tailscale), five wrong tries an hour and it closes, a phone unused for two weeks is refused, and you get a notification each time a phone uses it. It turns itself off after the hours below.",
                    )
                    .small()
                    .color(theme::attention()),
                );
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new("Turn it on"), None).clicked() {
                        phone.public = true;
                        *ask = false;
                    }
                    if crate::glass::action(ui, egui::Button::new("Not now"), None).clicked() {
                        *ask = false;
                    }
                });
            });
        }
        if !(phone.public || *ask) {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Turn off after")
                    .small()
                    .color(theme::muted()),
            );
            egui::ComboBox::from_id_salt("public-hours")
                .selected_text(match phone.public_hours {
                    0 => "never".to_string(),
                    h => format!("{h} h"),
                })
                .show_glass(ui, |ui| {
                    for h in [1u32, 4, 12, 24, 0] {
                        let label = if h == 0 {
                            "never".to_string()
                        } else {
                            format!("{h} h")
                        };
                        ui.pick_value(&mut phone.public_hours, h, label);
                    }
                });
            ui.checkbox(&mut phone.public_read_only, "Watch only (no typing)");
        });
        if !phone.public {
            return;
        }
        let st = Home::locate()
            .map(|h| agentdeck_core::phone_tls::funnel_status(&h.dir))
            .unwrap_or_default();
        if st.on {
            address_row(ui, "Internet", Some(st.url.clone()), "");
            if st.until > 0 {
                let left = st.until.saturating_sub(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                );
                ui.label(
                    RichText::new(format!(
                        "turns itself off in {} h {} min",
                        left / 3600,
                        left % 3600 / 60
                    ))
                    .small()
                    .color(theme::muted()),
                );
            }
        } else {
            let why = if st.why.is_empty() {
                "starting…".to_string()
            } else {
                st.why
            };
            address_row(ui, "Internet", None, &why);
            if !st.enable_link.is_empty() {
                ui.hyperlink_to("Allow Funnel for this PC (Tailscale)", st.enable_link)
                    .on_hover_text("AgentDeck tries again every 30 seconds until it works.");
            }
        }
    }
}

/// Ask Windows Firewall, in the background, whether it blocks this program on the networks the
/// phone page listens on; the answer lands in `slot` (None while asking).
fn check_firewall(
    slot: &std::sync::Arc<std::sync::Mutex<Option<Vec<agentdeck_core::firewall::Blocked>>>>,
    phone: &Phone,
) {
    let (slot, phone) = (slot.clone(), phone.clone());
    if let Ok(mut f) = slot.lock() {
        *f = None;
    }
    std::thread::spawn(move || {
        let found = match (phone.enabled, std::env::current_exe()) {
            (true, Ok(exe)) => {
                agentdeck_core::firewall::check(&exe, &agentdeck_core::phone::addresses(&phone))
            }
            _ => Vec::new(),
        };
        if let Ok(mut f) = slot.lock() {
            *f = Some(found);
        }
    });
}

/// Whether the Tailscale address also serves HTTPS (the phone page's host says so in
/// `state/phone-https.json`), or what is missing.
fn https_row(ui: &mut egui::Ui, port: u16) {
    let st = Home::locate()
        .map(|h| agentdeck_core::phone_tls::status(&h.dir))
        .unwrap_or_default();
    if st.on {
        address_row(ui, "HTTPS", Some(format!("{}:{port}", st.name)), "");
        return;
    }
    let why = if st.why.is_empty() {
        "checking…".to_string()
    } else {
        st.why
    };
    address_row(ui, "HTTPS", None, &why);
    if why.contains("admin console") {
        ui.hyperlink_to(
            "Open the Tailscale admin console (DNS)",
            "https://login.tailscale.com/admin/dns",
        )
        .on_hover_text(
            "Turn on HTTPS Certificates there; AgentDeck picks it up within 10 minutes.",
        );
    }
}

/// This PC's Tailscale and local-network addresses right now.
fn detect_addrs() -> Addrs {
    Addrs {
        tailscale: agentdeck_core::phone::tailscale_ip(),
        lan: agentdeck_core::phone::lan_ip(),
    }
}

/// "seen just now", "seen 5 min ago", "seen yesterday".
fn seen_ago(unix: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let s = now.saturating_sub(unix);
    match s {
        0..=89 => "seen just now".into(),
        90..=3599 => format!("seen {} min ago", s / 60),
        3600..=86_399 => format!("seen {} h ago", s / 3600),
        86_400..=172_799 => "seen yesterday".into(),
        _ => format!("seen {} days ago", s / 86_400),
    }
}

#[derive(Default, Clone, Copy)]
struct Addrs {
    tailscale: Option<std::net::Ipv4Addr>,
    lan: Option<std::net::Ipv4Addr>,
}

/// A QR code, drawn square.
fn draw_qr(ui: &mut egui::Ui, m: &[Vec<bool>]) {
    let size = 190.0;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, egui::Color32::WHITE);
    let n = m.len() as f32;
    let cell = size / (n + 4.0);
    for (y, row) in m.iter().enumerate() {
        for (x, dark) in row.iter().enumerate() {
            if *dark {
                let min = rect.min + egui::vec2((x as f32 + 2.0) * cell, (y as f32 + 2.0) * cell);
                p.rect_filled(
                    egui::Rect::from_min_size(min, egui::Vec2::splat(cell + 0.5)),
                    0.0,
                    egui::Color32::BLACK,
                );
            }
        }
    }
}

pub enum Outcome {
    None,
    /// Save and close the window.
    Save(Box<Settings>),
    /// Only the phone settings, saved at once (the Phone card applies its changes as you make them).
    SavePhone(Phone),
    /// The page doesn't answer: start it again.
    RestartPhone,
    /// Add an account (a profile with a new login folder) and open its login.
    AddAccount(String, agentdeck_core::accounts::Agent),
    /// Open a terminal to log in to this account.
    LoginAccount(String, agentdeck_core::accounts::Agent),
    /// Read who is logged in again.
    RefreshAccounts,
    /// The profiles editor, for the variables of an account.
    EditProfiles,
    /// The box with the accounts that commit and push.
    GitAccounts,
    /// The card that installs coding agents and signs them in.
    SetUpAgents,
    /// The folder the config is in, in the file manager.
    OpenFolder,
}

/// A pairing code and the links and QR codes for it, from the saved phone settings.
fn make_pairing(saved: &Phone) -> Result<Pairing, String> {
    let h = Home::locate().map_err(|e| format!("{e:#}"))?;
    let np = agentdeck_core::phone::new_pairing(&h.dir).map_err(|e| format!("{e:#}"))?;
    let https = agentdeck_core::phone::https_name(&h.dir);
    let urls = agentdeck_core::phone::pairing_urls(saved, &np.code, https.as_deref());
    let qrs = urls
        .iter()
        .filter_map(|u| agentdeck_core::phone::qr(u))
        .collect();
    Ok(Pairing {
        short: format!("{} {}", &np.short[..3], &np.short[3..]),
        urls,
        qrs,
        made: std::time::Instant::now(),
    })
}

impl SettingsWindow {
    /// The accounts to list (who is logged in to each).
    pub fn set_accounts(&mut self, v: Vec<agentdeck_core::accounts::Account>) {
        self.accounts = v;
    }

    pub fn open(&mut self, current: &Settings) {
        self.open = true;
        // an editor installed since last time is seen
        self.editors_found.borrow_mut().clear();
        self.draft = Some(current.clone());
        self.quick_cmd = current
            .quick_add
            .iter()
            .map(|q| crate::editor::join_args(&q.command))
            .collect();
        self.saved_phone = current.phone.clone();
        self.pairing = None;
        self.addrs = detect_addrs();
        self.check_firewall();
        self.refresh_phones();
        self.error = None;
    }

    fn check_firewall(&mut self) {
        check_firewall(&self.firewall, &self.saved_phone);
    }

    fn refresh_phones(&mut self) {
        let home = Home::locate().ok();
        self.phones = home
            .as_ref()
            .map(|h| agentdeck_core::phone::list(&h.dir))
            .unwrap_or_default();
        self.push_on = home
            .as_ref()
            .map(|h| agentdeck_core::push::list(&h.dir))
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.phone)
            .collect();
        self.spaces = home
            .and_then(|h| h.load().ok())
            .map(|c| {
                c.spaces
                    .iter()
                    .map(|s| (s.id.clone(), s.display_name().to_string()))
                    .collect()
            })
            .unwrap_or_default();
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let Some(d) = self.draft.as_mut() else {
            return Outcome::None;
        };
        let mut outcome = Outcome::None;
        let mut close = false;
        // the sections scroll when the window is not tall enough; the title and the Save /
        // Cancel buttons stay where they are
        let max_h = (ctx.content_rect().height() - 230.0).clamp(240.0, 1000.0);
        let found = self.editors_found.clone();
        let editor_found = move |spec: &str| -> bool {
            *found
                .borrow_mut()
                .entry(spec.to_string())
                .or_insert_with(|| agentdeck_core::editors::found(spec))
        };
        // narrow sides, and less on the right: the close button sits in the corner and the
        // scrollbar by the edge
        let frame = crate::theme::modal_frame().inner_margin(egui::Margin {
            left: crate::theme::m(22.0),
            right: crate::theme::m(8.0),
            top: crate::theme::m(14.0),
            bottom: crate::theme::m(20.0),
        });
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-settings")).frame(frame).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").size(crate::theme::fs(18.0)).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::chrome::close_x(ui).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .id_salt("settings-scroll")
                .max_height(max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
            // one column: a long row must wrap, not push the scrollbar away from the rest
            ui.set_max_width(ui.available_width() - 6.0);
            crate::kit::section(ui, "Startup", "How AgentDeck starts and closes.");
            let st = &mut d.startup;
            if agentdeck_core::packaged::is_packaged() {
                ui.horizontal(|ui| {
                    ui.label("Launch AgentDeck when I log in to Windows:");
                    if ui.link("Windows Settings > Apps > Startup").clicked() {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg("ms-settings:startupapps")
                            .spawn();
                    }
                });
            } else {
                ui.checkbox(
                    &mut st.launch_with_windows,
                    if cfg!(windows) {
                        "Launch AgentDeck when I log in to Windows"
                    } else {
                        "Launch AgentDeck when I log in"
                    },
                );
            }
            ui.checkbox(&mut st.start_minimized, "Start minimized");
            ui.checkbox(
                &mut st.close_to_tray,
                "Closing the window hides AgentDeck to the tray (Quit is in the tray menu)",
            );
            egui::Grid::new("startup-grid")
                .num_columns(2)
                .spacing([20.0, 12.0])
                .show(ui, |ui| {
                    ui.label("When AgentDeck opens");
                    egui::ComboBox::from_id_salt("on-start")
                        .selected_text(match st.on_app_start {
                            OnAppStart::Nothing => "start nothing",
                            OnAppStart::Autostart => "start autostart spaces",
                            OnAppStart::Restore => "restore what was running",
                        })
                        .show_glass(ui, |ui| {
                            ui.pick_value(
                                &mut st.on_app_start,
                                OnAppStart::Nothing,
                                "start nothing",
                            );
                            ui.pick_value(
                                &mut st.on_app_start,
                                OnAppStart::Autostart,
                                "start autostart spaces",
                            );
                            ui.pick_value(
                                &mut st.on_app_start,
                                OnAppStart::Restore,
                                "restore what was running",
                            );
                        });
                    ui.end_row();

                    ui.label("When AgentDeck closes");
                    egui::ComboBox::from_id_salt("on-close")
                        .selected_text(match st.on_app_close {
                            OnAppClose::KeepRunning => "keep everything running",
                            OnAppClose::StopAll => "stop everything",
                            OnAppClose::Ask => "ask",
                        })
                        .show_glass(ui, |ui| {
                            ui.pick_value(&mut st.on_app_close, OnAppClose::Ask, "ask");
                            ui.pick_value(
                                &mut st.on_app_close,
                                OnAppClose::KeepRunning,
                                "keep everything running",
                            );
                            ui.pick_value(
                                &mut st.on_app_close,
                                OnAppClose::StopAll,
                                "stop everything",
                            );
                        });
                    ui.end_row();

                    ui.label("Wait before starting");
                    ui.add(
                        egui::TextEdit::singleline(&mut st.startup_delay)
                            .desired_width(80.0)
                            .hint_text("0s"),
                    );
                    ui.end_row();
                });

            crate::kit::section(ui, "Consoles", "How consoles and the bottom bar behave.");
            ui.checkbox(
                &mut d.background_consoles,
                "Keep consoles in a background process (they outlive the window)",
            );
            ui.label(
                RichText::new("They keep running through an update, and when AgentDeck closes keeping them; after a restart of the PC they open again. Applies to consoles started after the change.")
                    .small()
                    .color(theme::muted()),
            );
            ui.checkbox(
                &mut d.ctrl_wheel_zoom,
                "Ctrl + mouse wheel makes a console's text bigger or smaller",
            );
            ui.checkbox(
                &mut d.inbox_as_board,
                "The inbox button opens the board (consoles in columns) instead of the list",
            );
            ui.label(
                RichText::new("The board is also on Ctrl+Shift+B, and the list stays in the inbox button's menu when this is off.")
                    .small()
                    .color(theme::muted()),
            );
            ui.checkbox(&mut d.bottom_bar, "Bottom bar");
            ui.label(
                RichText::new("Under the consoles: the tab in front (model, context, tokens, cost), git and this PC.")
                    .small()
                    .color(theme::muted()),
            );
            if d.bottom_bar {
                ui.add_space(4.0);
                ui.indent("bar-parts", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        let b = &mut d.bar;
                        pill(ui, &mut b.context, "context");
                        pill(ui, &mut b.tokens, "tokens");
                        pill(ui, &mut b.dollars, "dollars")
                            .on_hover_text("Off = tokens only (on a subscription there is nothing to pay per token)");
                        pill(ui, &mut b.plan, "plan use")
                            .on_hover_text("The plan limits the agent reports (5 hours and week). Claude panes get them through a status line AgentDeck adds when they start.");
                        pill(ui, &mut b.git, "git");
                        pill(ui, &mut b.today, "today");
                        pill(ui, &mut b.load, "CPU / memory");
                    });
                });
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                ui.label("Hover cards open after");
                ui.add(
                    egui::Slider::new(&mut d.hover_delay_ms, 0..=1500)
                        .step_by(50.0)
                        .suffix(" ms"),
                )
                .on_hover_text("How long the mouse rests on something before its card opens (the bottom bar's cards, tips)");
            });
            ui.checkbox(
                &mut d.sidebar_tools,
                "Show the space's agents, MCP servers and skills in the sidebar",
            );
            ui.checkbox(
                &mut d.agents_know_space,
                "Agents get AgentDeck's tools and know the other consoles of their space",
            )
            .on_hover_text("Claude Code and Codex panes AgentDeck starts get its MCP server (to manage the deck: spaces, panes, consoles…) unless you set it up already, and a note on the other consoles of their space, so they read and restart them instead of running servers in their own shell. Takes effect when a pane starts.");
            ui.checkbox(&mut d.claude_debug_log, "Claude Code writes a debug log")
                .on_hover_text("To find out why one stopped: Claude records what it was doing in logs/claude of the config folder, on this PC only; the newest 10 are kept. It can hold parts of your conversations. Takes effect when a pane starts.");
            ui.checkbox(
                &mut d.open_files_in_vscode,
                format!(
                    "Ctrl+click on a code or text file opens it in {}, at its line{}",
                    agentdeck_core::editors::name_of(&d.editor),
                    if editor_found(&d.editor) {
                        ""
                    } else {
                        " (not found: the default app is used)"
                    }
                ),
            );
            // Ctrl+click on a script: a click on console text never runs one without this
            ui.horizontal(|ui| {
                use agentdeck_core::model::ScriptClick;
                ui.label("Ctrl+click on a script (.bat, .cmd, .ps1…)");
                egui::ComboBox::from_id_salt("script-click")
                    .selected_text(match d.script_click {
                        ScriptClick::Ask => "asks what to do",
                        ScriptClick::Editor => "opens it in the editor",
                        ScriptClick::Folder => "shows it in its folder",
                        ScriptClick::Run => "runs it",
                    })
                    .show_glass(ui, |ui| {
                        ui.pick_value(&mut d.script_click, ScriptClick::Ask, "asks what to do");
                        ui.pick_value(&mut d.script_click, ScriptClick::Editor, "opens it in the editor");
                        ui.pick_value(&mut d.script_click, ScriptClick::Folder, "shows it in its folder");
                        ui.pick_value(&mut d.script_click, ScriptClick::Run, "runs it");
                    });
            })
            .response
            .on_hover_text("Anything a console prints can be clicked, so asking is the safe choice. Scripts in a trusted folder (below) always run.");
            ui.horizontal(|ui| {
                use agentdeck_core::model::PictureClick;
                ui.label("Ctrl+click on a picture");
                egui::ComboBox::from_id_salt("picture-click")
                    .selected_text(match d.picture_click {
                        PictureClick::Ask => "asks what to do",
                        PictureClick::Tab => "opens it in a tab",
                        PictureClick::App => "opens it with its app",
                        PictureClick::Folder => "shows it in its folder",
                    })
                    .show_glass(ui, |ui| {
                        ui.pick_value(&mut d.picture_click, PictureClick::Ask, "asks what to do");
                        ui.pick_value(&mut d.picture_click, PictureClick::Tab, "opens it in a tab");
                        ui.pick_value(&mut d.picture_click, PictureClick::App, "opens it with its app");
                        ui.pick_value(&mut d.picture_click, PictureClick::Folder, "shows it in its folder");
                    });
            });
            if !d.trusted_script_folders.is_empty() {
                ui.label(RichText::new("Scripts in these folders run without asking:").small().color(theme::muted()));
                let mut drop = None;
                for (i, f) in d.trusted_script_folders.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(f).small().monospace());
                        if crate::kit::small_button(ui, "Remove").clicked() {
                            drop = Some(i);
                        }
                    });
                }
                if let Some(i) = drop {
                    d.trusted_script_folders.remove(i);
                }
            }

            ui.add_space(6.0);
            // Windows and X11 (Wayland lets no program take keys from the others)
            if crate::notify::hotkey_supported() {
            ui.horizontal(|ui| {
                ui.label("Show / hide from anywhere");
                ui.add(
                    egui::TextEdit::singleline(&mut d.hotkey)
                        .hint_text("none")
                        .desired_width(140.0),
                );
            })
            .response
            .on_hover_text("A key combination like ctrl+alt+space, ctrl+alt+a or win+shift+f5. Empty = none.");
            if !d.hotkey.trim().is_empty() && crate::notify::parse_hotkey(&d.hotkey).is_none() {
                ui.label(
                    RichText::new("Not a key combination (needs ctrl, alt, shift or win plus one key)")
                        .small()
                        .color(theme::failed()),
                );
            }
            }
            crate::kit::section(ui, "Phone", "Watch and answer your consoles from your phone.");
            let saved_on = self.saved_phone.enabled;
            let saved_addrs = agentdeck_core::phone::addresses(&self.saved_phone);
                // on: ask its addresses every few seconds whether something answers there
                let alive = if saved_on && !saved_addrs.is_empty() {
                    // asked off the window's thread: a connect to an address nothing answers at
                    // waits out its timeout, and the window mustn't stop drawing meanwhile
                    let stale = self.answering.is_none_or(|(t, _)| t.elapsed().as_secs() >= 3);
                    if stale && !self.probe_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        let at: Vec<std::net::SocketAddr> = saved_addrs
                            .iter()
                            .map(|ip| std::net::SocketAddr::new(*ip, self.saved_phone.port))
                            .collect();
                        let (slot, busy, ctx) =
                            (self.probe_result.clone(), self.probe_busy.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            let a = crate::phone_revive::answers(&at);
                            if let Ok(mut r) = slot.lock() {
                                *r = Some(a);
                            }
                            busy.store(false, std::sync::atomic::Ordering::SeqCst);
                            ctx.request_repaint();
                        });
                        let last = self.answering.map(|(_, a)| a).unwrap_or(true);
                        self.answering = Some((std::time::Instant::now(), last));
                    }
                    if let Some(a) = self.probe_result.lock().ok().and_then(|mut r| r.take()) {
                        self.answering = Some((std::time::Instant::now(), a));
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(3));
                    self.answering.is_none_or(|(_, a)| a)
                } else {
                    true
                };
            crate::kit::card().show(ui, |ui| {
                // the switch, and what is happening now
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.phone.enabled, RichText::new("Serve a page for my phone").strong())
                        .on_hover_text(
                            "A web page your phone opens to watch your consoles and answer them. \
                             Off until you turn it on; a phone pairs once with a QR code.",
                        );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (text, color) = if !saved_on {
                            ("Off", theme::muted())
                        } else if saved_addrs.is_empty() {
                            ("Waiting for an address", theme::attention())
                        } else if !alive {
                            ("Not answering", theme::failed())
                        } else {
                            ("On", theme::running())
                        };
                        crate::kit::status_pill(ui, text, color);
                    });
                });
                if saved_on && !alive {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("The page is on but nothing answers at its address: it stopped.")
                                .small()
                                .color(theme::failed()),
                        );
                        if crate::kit::small_button(ui, "Restart the page").clicked() {
                            self.answering = None;
                            outcome = Outcome::RestartPhone;
                        }
                    });
                }
                ui.label(
                    RichText::new("Changes in this card apply at once; no need to press Save.")
                        .small()
                        .color(theme::muted()),
                );
                if !d.phone.enabled {
                    ui.add_space(6.0);
                    // one step: turn it on, save, and show the code to pair with
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Turn on and pair a phone").strong()).fill(theme::accent().gamma_multiply(0.5)),
                        Some(crate::theme::accent()),
                    )
                        .on_hover_text("Turns the page on for Tailscale, saves, and shows the code to pair a phone with.")
                        .clicked()
                    {
                        d.phone.enabled = true;
                        d.phone.network = PhoneNetwork::Tailscale;
                        self.saved_phone = d.phone.clone();
                        self.addrs = detect_addrs();
                        match make_pairing(&self.saved_phone) {
                            Ok(p) => self.pairing = Some(p),
                            Err(e) => self.error = Some(e),
                        }
                        outcome = Outcome::SavePhone(d.phone.clone());
                    }
                }
                if d.phone.enabled {
                    ui.add_space(10.0);
                    // how the phone reaches this PC
                    ui.label(RichText::new("How your phone reaches this PC").small().color(theme::muted()));
                    let before = d.phone.network;
                    crate::kit::segmented(
                        ui,
                        &mut d.phone.network,
                        &[
                            (PhoneNetwork::Tailscale, "Tailscale"),
                            (PhoneNetwork::Lan, "Wi-Fi"),
                            (PhoneNetwork::Both, "Both"),
                        ],
                    );
                    // Wi-Fi is plain HTTP: turning it on is a choice that asks first
                    if matches!(before, PhoneNetwork::Tailscale)
                        && !matches!(d.phone.network, PhoneNetwork::Tailscale)
                    {
                        self.wifi_ask = Some(d.phone.network);
                        d.phone.network = PhoneNetwork::Tailscale;
                    }
                    if let Some(want) = self.wifi_ask {
                        crate::kit::card().show(ui, |ui| {
                            ui.label(RichText::new("Allow Wi-Fi without encryption?").strong());
                            ui.label(
                                RichText::new(
                                    "The Wi-Fi address is plain HTTP. Anyone on the same Wi-Fi who is watching the network can read what the phone sends, including its login, and then type into your consoles. Tailscale is encrypted and works at home too, so Wi-Fi is only worth it if you cannot use Tailscale.",
                                )
                                .small()
                                .color(theme::attention()),
                            );
                            ui.horizontal(|ui| {
                                if crate::glass::action(ui, egui::Button::new("Allow Wi-Fi"), None).clicked() {
                                    d.phone.network = want;
                                    self.wifi_ask = None;
                                }
                                if crate::glass::action(ui, egui::Button::new("Keep Tailscale only"), None).clicked() {
                                    self.wifi_ask = None;
                                }
                            });
                        });
                    }
                    let wifi = !matches!(d.phone.network, PhoneNetwork::Tailscale);
                    ui.label(
                        RichText::new(match d.phone.network {
                            PhoneNetwork::Tailscale => {
                                "Works from anywhere, even on mobile data. Encrypted. Needs Tailscale on this PC and on the phone."
                            }
                            PhoneNetwork::Lan => {
                                "Only while the phone is on the same Wi-Fi. Plain HTTP: someone on that network could read what the phone sends."
                            }
                            PhoneNetwork::Both => {
                                "Tailscale from anywhere, Wi-Fi at home. The Wi-Fi address is plain HTTP."
                            }
                        })
                        .small()
                        .color(if wifi { theme::attention() } else { theme::muted() }),
                    );
                    ui.add_space(8.0);
                    // the addresses this PC has right now
                    let port = d.phone.port;
                    let tailscale = self.addrs.tailscale;
                    let lan = self.addrs.lan;
                    if !matches!(d.phone.network, PhoneNetwork::Lan) {
                        address_row(
                            ui,
                            "Tailscale",
                            tailscale.map(|a| format!("{a}:{port}")),
                            "not found: install Tailscale and sign in",
                        );
                        if d.phone.enabled && tailscale.is_some() {
                            https_row(ui, port);
                            ui.add_space(4.0);
                            public_controls(ui, &mut self.public_ask, &mut d.phone);
                        }
                    }
                    if wifi {
                        address_row(
                            ui,
                            "Wi-Fi",
                            lan.map(|a| format!("{a}:{port}")),
                            "no local network address found",
                        );
                    }
                    // Windows Firewall shutting phones out of one of these networks
                    let blocked = self.firewall.lock().ok().and_then(|f| f.clone()).unwrap_or_default();
                    if d.phone.enabled && !blocked.is_empty() {
                        for b in &blocked {
                            ui.label(
                                RichText::new(format!(
                                    "Windows Firewall blocks AgentDeck on {} (a {} network): phones can't reach it there.",
                                    b.network,
                                    b.profile.to_lowercase()
                                ))
                                .small()
                                .color(theme::attention()),
                            );
                        }
                        if crate::kit::small_button(ui, "Allow it")
                            .on_hover_text("Lets AgentDeck take connections on those networks. Windows asks for an administrator first.")
                            .clicked()
                        {
                            let profiles: Vec<String> = blocked.iter().map(|b| b.profile.clone()).collect();
                            let slot = self.firewall.clone();
                            let phone = self.saved_phone.clone();
                            if let Ok(mut f) = slot.lock() {
                                *f = None;
                            }
                            std::thread::spawn(move || {
                                if let Ok(exe) = std::env::current_exe() {
                                    agentdeck_core::firewall::allow(&exe, &profiles);
                                    let found = agentdeck_core::firewall::check(
                                        &exe,
                                        &agentdeck_core::phone::addresses(&phone),
                                    );
                                    if let Ok(mut f) = slot.lock() {
                                        *f = Some(found);
                                    }
                                }
                            });
                        }
                    }
                    if crate::kit::small_button(ui, "Check again").on_hover_text("Look for this PC's addresses again").clicked() {
                        self.addrs = detect_addrs();
                        check_firewall(&self.firewall, &self.saved_phone);
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    // pairing
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Phones").strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::glass::enabled_action(ui, saved_on, egui::Button::new("Pair a phone").fill(theme::accent().gamma_multiply(0.4)), Some(crate::theme::accent()))
                                .on_disabled_hover_text("Turn the page on first; it starts within a few seconds.")
                                .clicked()
                            {
                                self.pairing = None;
                                self.addrs = detect_addrs();
                                match make_pairing(&self.saved_phone) {
                                    Ok(p) => self.pairing = Some(p),
                                    Err(e) => self.error = Some(e),
                                }
                            }
                        });
                    });
                    if let Some(p) = &self.pairing {
                        let left = 300u64.saturating_sub(p.made.elapsed().as_secs());
                        if left == 0 {
                            self.pairing = None;
                        } else if p.urls.is_empty() {
                            ui.label(
                                RichText::new("No address to listen on. Is Tailscale running on this PC?")
                                    .color(theme::failed()),
                            );
                        } else {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("On the phone: open the camera, point it at the code and tap the link.")
                                    .small()
                                    .color(theme::muted()),
                            );
                            ui.add_space(6.0);
                            // for the copy on the Home Screen, which can't scan (a scan opens Safari)
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Or type this code on the phone:")
                                        .small()
                                        .color(theme::muted()),
                                );
                                ui.label(
                                    RichText::new(&p.short)
                                        .monospace()
                                        .size(theme::fs(22.0))
                                        .strong()
                                        .color(theme::text()),
                                );
                            });
                            ui.add_space(6.0);
                            // one code for both networks: the Wi-Fi address when there is one. An
                            // app on it can use both (Wi-Fi, and Tailscale by its plain address); an
                            // app on the Tailscale address (HTTPS) may never call the Wi-Fi one
                            let is_tail = |u: &str| u.contains(".ts.net") || u.contains("//100.");
                            let pick = p
                                .urls
                                .iter()
                                .position(|u| !is_tail(u))
                                .unwrap_or(0);
                            if let (Some(m), Some(url)) = (p.qrs.get(pick), p.urls.get(pick)) {
                                let both = p.urls.len() > 1;
                                ui.vertical(|ui| {
                                    draw_qr(ui, m);
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(if both {
                                            "Wi-Fi and Tailscale"
                                        } else if is_tail(url) {
                                            "Tailscale"
                                        } else {
                                            "Wi-Fi"
                                        })
                                        .strong(),
                                    );
                                    ui.label(
                                        RichText::new(if both {
                                            "opens over Wi-Fi (scan it at home); the phone then knows both addresses and uses whichever answers, Tailscale when away"
                                        } else if is_tail(url) {
                                            "works anywhere"
                                        } else {
                                            "same Wi-Fi only"
                                        })
                                        .small()
                                        .color(theme::muted()),
                                    );
                                });
                            }
                            ui.add_space(4.0);
                            ui.add(
                                egui::ProgressBar::new(left as f32 / 300.0)
                                    .desired_width(190.0)
                                    .desired_height(4.0)
                                    .fill(theme::accent()),
                            );
                            ui.label(
                                RichText::new(format!("Works once. {left} s left."))
                                    .small()
                                    .color(theme::muted()),
                            );
                            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                        }
                    }
                    ui.add_space(6.0);
                    // the phones that are paired
                    let mut revoke = None;
                    if self.phones.is_empty() {
                        ui.label(RichText::new("No phone is paired yet.").small().color(theme::muted()));
                    }
                    let mut test = None;
                    for ph in &self.phones {
                        let notified = self.push_on.contains(&ph.id);
                        ui.horizontal(|ui| {
                            ui.label(&ph.name);
                            if notified {
                                ui.label(RichText::new("notifications on").small().color(theme::muted()))
                                    .on_hover_text("Notifications are on on this phone");
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if crate::kit::small_button(ui, "Revoke").on_hover_text("This phone can't get in any more").clicked() {
                                    revoke = Some(ph.id.clone());
                                }
                                if notified
                                    && crate::kit::small_button(ui, "Send test")
                                        .on_hover_text("Send a notification to this phone now")
                                        .clicked()
                                {
                                    test = Some((ph.id.clone(), ph.name.clone()));
                                }
                            });
                        });
                        // on its own line: next to the buttons it was cut off
                        ui.label(
                            RichText::new(format!("    {}", seen_ago(ph.last_seen)))
                                .small()
                                .color(theme::muted()),
                        );
                    }
                    if let Some((id, name)) = test {
                        if let Ok(h) = Home::locate() {
                            let dir = h.dir.clone();
                            std::thread::spawn(move || {
                                let msg = agentdeck_core::push::Message {
                                    title: "AgentDeck",
                                    body: "A test from the PC.",
                                    target: "",
                                };
                                agentdeck_core::push::send(&dir, &msg, Some(&id));
                            });
                        }
                        self.push_note = Some((format!("Sent a test to {name}"), std::time::Instant::now()));
                    }
                    if let Some((note, at)) = &self.push_note {
                        if at.elapsed() < std::time::Duration::from_secs(5) {
                            ui.label(RichText::new(note).small().color(theme::muted()));
                        }
                    }
                    // which spaces notify the phones (single consoles: right-click a tab)
                    if !self.push_on.is_empty() && !self.spaces.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Notify the phones about").small().color(theme::muted()));
                        ui.horizontal_wrapped(|ui| {
                            for (id, name) in &self.spaces {
                                let mut on = !d.phone.mute.contains(id);
                                if ui.checkbox(&mut on, name).changed() {
                                    if on {
                                        d.phone.mute.retain(|m| m != id);
                                    } else {
                                        d.phone.mute.push(id.clone());
                                    }
                                }
                            }
                        });
                        ui.label(
                            RichText::new("A single console: right-click its tab → Mute on the phone.")
                                .small()
                                .color(theme::muted()),
                        );
                    }
                    if let Some(id) = revoke {
                        if let Ok(h) = Home::locate() {
                            agentdeck_core::phone::revoke(&h.dir, &id);
                        }
                        self.phones = read_phones();
                    }
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(RichText::new("Advanced").small().color(theme::muted()))
                        .id_salt("phone-advanced")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Port");
                                ui.add(egui::DragValue::new(&mut d.phone.port).range(1024..=65535));
                            });
                        });
                }
            });
            // the Phone card applies as it is changed: a switch that waits for a Save button
            // further down (out of sight) looks broken
            if d.phone != self.saved_phone && matches!(outcome, Outcome::None) {
                self.saved_phone = d.phone.clone();
                outcome = Outcome::SavePhone(d.phone.clone());
            }
            // keyboard shortcuts: click one, press the new keys
            crate::kit::section(
                ui,
                "Keyboard shortcuts",
                "Click a shortcut, then press the new keys (Esc cancels). Saved with the rest.",
            );
            crate::kit::card().show(ui, |ui| {
                // the keys being typed
                if let Some(id) = self.capturing {
                    match crate::shortcuts::typed(ui) {
                        Some(crate::shortcuts::Typed::Cancel) => {
                            self.capturing = None;
                            self.shortcut_msg = None;
                        }
                        Some(crate::shortcuts::Typed::No(msg)) => self.shortcut_msg = Some(msg),
                        Some(crate::shortcuts::Typed::Combo(c)) => {
                            let mut want = d.shortcuts.clone();
                            let default = sc::ACTIONS.iter().find(|a| a.id == id).map(|a| a.default);
                            if default.and_then(sc::parse).as_ref() == Some(&c) {
                                want.remove(id); // back to the usual keys: nothing to remember
                            } else {
                                want.insert(id.to_string(), c.text());
                            }
                            match sc::problems(&want).into_iter().find(|(_, m)| m.contains("also used")) {
                                Some((_, m)) => self.shortcut_msg = Some(format!("{}: {m}.", c.text())),
                                None => {
                                    d.shortcuts = want;
                                    self.capturing = None;
                                    self.shortcut_msg = None;
                                }
                            }
                        }
                        None => {}
                    }
                }
                egui::Grid::new("shortcut-grid").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                    for (a, combo) in sc::effective(&d.shortcuts) {
                        ui.label(a.label);
                        let waiting = self.capturing == Some(a.id);
                        let text = if waiting {
                            "Press the keys…".to_string()
                        } else {
                            combo.as_ref().map_or_else(|| "off".to_string(), |c| c.text())
                        };
                        // the usual font: the code one sits high in a button
                        let b = egui::Button::new(text)
                            .min_size(egui::vec2(170.0, 24.0))
                            .fill(if waiting { theme::accent().gamma_multiply(0.5) } else { theme::card().gamma_multiply(1.6) });
                        if crate::glass::action(ui,  b, waiting.then(theme::accent)).clicked() {
                            self.capturing = if waiting { None } else { Some(a.id) };
                            self.shortcut_msg = None;
                        }
                        ui.horizontal(|ui| {
                            if d.shortcuts.contains_key(a.id)
                                && crate::kit::small_button(ui, "Reset").on_hover_text("Back to the usual keys").clicked()
                            {
                                d.shortcuts.remove(a.id);
                            }
                            if combo.is_some()
                                && crate::kit::small_button(ui, "Off").on_hover_text("No keys for this").clicked()
                            {
                                d.shortcuts.insert(a.id.to_string(), String::new());
                                self.capturing = None;
                            }
                        });
                        ui.end_row();
                    }
                });
                if let Some(m) = &self.shortcut_msg {
                    ui.add_space(4.0);
                    ui.label(RichText::new(m).small().color(theme::attention()));
                }
                if !d.shortcuts.is_empty() && crate::kit::small_button(ui, "Reset all to the usual keys").clicked() {
                    d.shortcuts.clear();
                    self.capturing = None;
                }
            });
            crate::shortcuts::set_capturing(self.capturing.is_some());
            crate::kit::section(
                ui,
                "The + menu",
                "Claude Code, Terminal and an SSH box are always there; add your own after them.",
            );
            quick_menu_card(ui, d, &mut self.quick_cmd);
            crate::kit::section(
                ui,
                "AI accounts",
                "The Claude and Codex logins your spaces use. A space picks one in Edit space; a new task can pick its own. The accounts that commit and push are in Git accounts.",
            );
            if self.accounts.is_empty() {
                ui.label(
                    RichText::new("No accounts yet: everything runs as the login this PC already has.")
                        .small()
                        .color(theme::muted()),
                );
            }
            for a in &self.accounts {
                ui.horizontal(|ui| {
                    for (dir, agent) in
                        [(&a.claude_dir, Setup::Claude), (&a.codex_dir, Setup::Codex)]
                    {
                        if dir.is_some() {
                            crate::logos::show(ui, agent, 16.0);
                        }
                    }
                    ui.label(RichText::new(&a.name).strong());
                    let text = a.login_text();
                    ui.label(RichText::new(&text).small().color(if text == "not signed in" {
                        theme::attention()
                    } else {
                        theme::muted()
                    }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if a.panes > 0 {
                            let n = if a.panes == 1 { "pane" } else { "panes" };
                            ui.label(
                                RichText::new(format!("set on {} {n}", a.panes))
                                    .small()
                                    .color(theme::muted()),
                            );
                            return;
                        }
                        if a.codex_dir.is_some()
                            && crate::kit::small_button(ui, "Log in to Codex").clicked()
                        {
                            outcome = Outcome::LoginAccount(
                                a.name.clone(),
                                agentdeck_core::accounts::Agent::Codex,
                            );
                        }
                        if a.claude_dir.is_some()
                            && crate::kit::small_button(ui, "Log in to Claude").clicked()
                        {
                            outcome = Outcome::LoginAccount(
                                a.name.clone(),
                                agentdeck_core::accounts::Agent::Claude,
                            );
                        }
                    });
                });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_account)
                        .hint_text("account name, e.g. work")
                        .desired_width(170.0),
                );
                for (codex, label) in [(false, "Claude"), (true, "Codex")] {
                    let on = self.new_account_codex == codex;
                    let button = crate::glass::action(ui, egui::Button::new(RichText::new(label).color(if on {
                                theme::text()
                            } else {
                                theme::muted()
                            }))
                            .fill(if on {
                                theme::accent().gamma_multiply(0.3)
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .min_size(egui::vec2(120.0, 0.0))
                            .corner_radius(6.0),on.then(crate::theme::accent));
                    // the logo inside its button, beside the centered name
                    let glyph = if codex { crate::chrome::Glyph::Codex } else { crate::chrome::Glyph::Claude };
                    let at = egui::pos2(button.rect.left() + 20.0, button.rect.center().y);
                    crate::chrome::paint_glyph(ui.painter(), at, 16.0, glyph);
                    if button.clicked() {
                        self.new_account_codex = codex;
                    }
                }
                if crate::glass::enabled_action(ui, !self.new_account.trim().is_empty(), egui::Button::new("Add account…"), None)
                    .on_hover_text("Makes the account and opens a terminal to log in to it")
                    .clicked()
                {
                    outcome = Outcome::AddAccount(
                        std::mem::take(&mut self.new_account),
                        if self.new_account_codex {
                            agentdeck_core::accounts::Agent::Codex
                        } else {
                            agentdeck_core::accounts::Agent::Claude
                        },
                    );
                }
            });
            ui.horizontal(|ui| {
                if crate::kit::small_button(ui, "Check who is logged in").clicked() {
                    outcome = Outcome::RefreshAccounts;
                }
                if crate::kit::small_button(ui, "Edit the variables…").clicked() {
                    outcome = Outcome::EditProfiles;
                }
                if crate::kit::small_button(ui, "Set up agents…").clicked() {
                    outcome = Outcome::SetUpAgents;
                }
                if crate::kit::small_button(ui, "Git accounts…").clicked() {
                    outcome = Outcome::GitAccounts;
                }
            });
            crate::kit::section(ui, "Updates", "");
            if agentdeck_core::packaged::is_packaged() {
                ui.label(
                    RichText::new(format!(
                        "You have v{}. This copy comes from the Microsoft Store, which installs updates.",
                        agentdeck_core::update::CURRENT
                    ))
                    .small()
                    .color(theme::muted()),
                );
            } else {
            ui.checkbox(&mut d.updates.check_on_start, "Look for a new version when AgentDeck opens (once a day)");
            ui.checkbox(&mut d.updates.auto_install, "Install it automatically (used after the next restart)");
            ui.label(
                RichText::new(format!(
                    "You have v{}. Updates come from GitHub Releases and are verified (SHA-256) before installing.",
                    agentdeck_core::update::CURRENT
                ))
                .small()
                .color(theme::muted()),
            );
            }

            crate::kit::section(ui, "Defaults", "");
            egui::Grid::new("defaults-grid")
                .num_columns(2)
                .spacing([20.0, 12.0])
                .show(ui, |ui| {
                    ui.label("Shell for console panes");
                    egui::ComboBox::from_id_salt("shell")
                        .selected_text(d.default_shell.clone())
                        .show_glass(ui, |ui| {
                            // the shells of this system ("login" = your login shell, $SHELL)
                            let shells: &[&str] = if cfg!(windows) {
                                &["powershell", "pwsh", "cmd", "bash"]
                            } else {
                                &["login", "bash", "zsh", "fish", "sh", "pwsh"]
                            };
                            for s in shells {
                                ui.pick_value(&mut d.default_shell, s.to_string(), *s);
                            }
                        });
                    ui.end_row();
                    ui.label("Editor")
                        .on_hover_text("Where Open in editor and Ctrl+click on a file in a console open files");
                    ui.horizontal(|ui| {
                        let known = agentdeck_core::editors::KNOWN
                            .iter()
                            .any(|(id, _)| *id == d.editor);
                        egui::ComboBox::from_id_salt("editor")
                            .selected_text(if known {
                                agentdeck_core::editors::name_of(&d.editor)
                            } else {
                                "Your own command".into()
                            })
                            .show_glass(ui, |ui| {
                                for (id, name) in agentdeck_core::editors::KNOWN {
                                    let label = if editor_found(id) {
                                        name.to_string()
                                    } else {
                                        format!("{name} (not found)")
                                    };
                                    ui.pick_value(&mut d.editor, id.to_string(), label);
                                }
                                if ui.pick(!known, "Your own command…").clicked() && known {
                                    d.editor = "rscode {file}".into();
                                }
                            });
                        if !known {
                            ui.add(
                                egui::TextEdit::singleline(&mut d.editor)
                                    .desired_width(260.0)
                                    .hint_text("rscode {file}"),
                            )
                            .on_hover_text("The program and its arguments: {file}, {line} and {folder} are put in (else the file goes last)");
                            if !editor_found(&d.editor) {
                                ui.label(RichText::new("not found").small().color(theme::failed()));
                            }
                        }
                    });
                    ui.end_row();
                });
                });

            if let Some(e) = &self.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::failed()));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if crate::glass::action(
                    ui,
                    egui::Button::new(RichText::new("Save").strong()).fill(crate::theme::accent().gamma_multiply(0.5)),
                    Some(crate::theme::accent()),
                )
                    .clicked()
                {
                    match parse_duration(&d.startup.startup_delay) {
                        Ok(_) => {
                            outcome = Outcome::Save(Box::new(d.clone()));
                            close = true;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::glass::action(ui, egui::Button::new("Open config folder"), None)
                        .clicked()
                    {
                        outcome = Outcome::OpenFolder;
                    }
                });
            });
        });
        if close || resp.should_close() {
            self.open = false;
            self.draft = None;
            self.capturing = None;
            self.shortcut_msg = None;
            crate::shortcuts::set_capturing(false);
        }
        outcome
    }
}
