//! Visual editors (milestone 3): space, pane and profiles, shown in a side panel.
//! Each editor works on a draft; Save applies it to a copy of the config, which core
//! validates before writing. Problems are shown in the editor and nothing is saved.

use crate::chrome::Glyph;
use crate::git_accounts::{glyph_of, paint_at_start, ICON_ROOM};
use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::edit::{dependents, rename_pane, rename_space};
use agentdeck_core::logins;
use agentdeck_core::setup::Setup;
use agentdeck_core::util::{is_slug, parse_duration, slugify, split_command};
use agentdeck_core::*;
use eframe::egui::{self, Color32, RichText};

pub enum Editor {
    Space(Box<SpaceDraft>),
    Pane(Box<PaneDraft>),
    Profiles(ProfilesDraft),
    Theme(Box<crate::theme_editor::ThemeDraft>),
    Discover(Box<crate::discover_panel::DiscoverDraft>),
}

impl Editor {
    /// Tells one open form from another (each draft lives in its own box).
    pub fn identity(&self) -> (std::mem::Discriminant<Editor>, usize) {
        let at = match self {
            Editor::Space(d) => &**d as *const SpaceDraft as usize,
            Editor::Pane(d) => &**d as *const PaneDraft as usize,
            Editor::Theme(d) => &**d as *const crate::theme_editor::ThemeDraft as usize,
            Editor::Discover(d) => &**d as *const crate::discover_panel::DiscoverDraft as usize,
            Editor::Profiles(_) => 0,
        };
        (std::mem::discriminant(self), at)
    }
}

/// What the editor wants the app to do this frame.
pub enum Outcome {
    Keep,
    Close,
    /// Save this config (already validated shape-wise; core validates fully).
    Save(Config, String),
    /// Write this theme file and switch to it.
    SaveTheme(Box<agentdeck_core::theme::Theme>),
    /// Switch to this existing theme (e.g. back to the default) without writing a file.
    UseTheme(String),
    /// Follow Windows' light or dark mode (on/off), with these dark and light themes.
    ThemeModes(bool, String, String),
    /// Save this config and keep the panel open (adding several items).
    SaveKeepOpen(Config, String),
    /// Open the Git accounts box over the form, which stays as it is.
    GitAccounts,
}

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

// ===================================================================== helpers

fn hex_of(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// A form's label, as wide as the others, so the controls line up from section to section.
pub fn form_label(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.set_min_width(theme::fs(92.0));
        ui.label(label)
    })
    .inner
}

fn row(ui: &mut egui::Ui, label: &str, help: &str, add: impl FnOnce(&mut egui::Ui)) {
    form_label(ui, label).on_hover_text(help);
    add(ui);
    ui.end_row();
}

fn text(ui: &mut egui::Ui, s: &mut String, hint: &str) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(s)
            .hint_text(hint)
            .desired_width(ui.available_width().max(120.0)),
    )
}

/// Text field for a duration, red when it doesn't parse.
fn duration(ui: &mut egui::Ui, s: &mut String) {
    let ok = parse_duration(s).is_ok();
    let r = ui.add(
        egui::TextEdit::singleline(s)
            .desired_width(90.0)
            .text_color_opt((!ok).then_some(theme::failed())),
    );
    if !ok {
        r.on_hover_text("use e.g. 500ms, 2s, 10m, 1h");
    }
}

fn folder_field(ui: &mut egui::Ui, s: &mut String, hint: &str) {
    // the "…" button first (right edge), the text field takes exactly what is left,
    // so the row ends where the other fields end
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(w, ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let browse =
                crate::glass::action(ui, egui::Button::new("…"), None).on_hover_text("Browse…");
            ui.add(
                egui::TextEdit::singleline(s)
                    .hint_text(hint)
                    .desired_width(ui.available_width().max(80.0)),
            );
            if browse.clicked() {
                let start = agentdeck_core::util::expand(s);
                if let Some(p) = crate::pick::folder(Some(std::path::Path::new(&start))) {
                    *s = p.display().to_string();
                }
            }
        },
    );
}

/// Like [`folder_field`], but the "…" button picks a file (a key file, say).
fn file_field(ui: &mut egui::Ui, s: &mut String, hint: &str) {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(w, ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let browse =
                crate::glass::action(ui, egui::Button::new("…"), None).on_hover_text("Browse…");
            ui.add(
                egui::TextEdit::singleline(s)
                    .hint_text(hint)
                    .desired_width(ui.available_width().max(80.0)),
            );
            if browse.clicked() {
                let start = std::path::PathBuf::from(agentdeck_core::util::expand(s));
                if let Some(p) = crate::pick::file(start.parent(), None) {
                    *s = p.display().to_string();
                }
            }
        },
    );
}

fn is_login_var(name: &str) -> bool {
    name == agentdeck_core::accounts::CLAUDE_VAR || name == agentdeck_core::accounts::CODEX_VAR
}

/// The account list: the agents' logos and the account's name (who is signed in shows on
/// hover). `by_hand`: the pane's own login folder. True when one was picked.
fn account_combo(
    ui: &mut egui::Ui,
    id: &str,
    choices: &[agentdeck_core::accounts::Choice],
    profile: &mut String,
    by_hand: Option<String>,
) -> bool {
    let chosen = choices
        .iter()
        .find(|c| by_hand.is_none() && c.name == *profile);
    let shown = match &by_hand {
        Some(_) => "Set on this pane".to_string(),
        None => chosen.map_or_else(|| profile.clone(), account_text),
    };
    let mut picked = false;
    let out = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(if id == "space-profile" {
            SPACE_COMBO
        } else {
            PANE_COMBO
        })
        .truncate()
        .show_glass(ui, |ui| {
            for c in choices {
                let text = account_text(c);
                let r = ui.pick(by_hand.is_none() && *profile == c.name, text);
                account_logos(ui, c, r.rect);
                if r.clicked() {
                    *profile = c.name.clone();
                    picked = true;
                }
                account_hover(r, c);
            }
        });
    match chosen {
        Some(c) => {
            account_logos(ui, c, out.response.rect);
            account_hover(out.response, c);
        }
        None => {
            if let Some(folder) = by_hand {
                out.response.on_hover_text(folder);
            }
        }
    }
    picked
}

/// The two account drop-downs of the space form are as wide as each other: room for "This PC's
/// git" and an email.
const SPACE_COMBO: f32 = 280.0;

/// The pane form's "Icon" and "Account": one width for both.
const PANE_COMBO: f32 = 260.0;

/// In a pane's draft: this PC's own login, under a space that has another account.
const PC_LOGIN: &str = "!pc";

/// The room a logo takes before a name, in spaces.
const LOGO_ROOM: &str = "      ";

fn account_text(c: &agentdeck_core::accounts::Choice) -> String {
    let logos = usize::from(c.claude.is_some()) + usize::from(c.codex.is_some());
    format!("{}{}", LOGO_ROOM.repeat(logos), c.title)
}

fn account_logos(ui: &egui::Ui, c: &agentdeck_core::accounts::Choice, rect: egui::Rect) {
    let glyphs = [
        c.claude.as_ref().map(|_| crate::chrome::Glyph::Claude),
        c.codex.as_ref().map(|_| crate::chrome::Glyph::Codex),
    ];
    let mut at = egui::pos2(rect.left() + 18.0, rect.center().y);
    for glyph in glyphs.into_iter().flatten() {
        crate::chrome::paint_glyph(ui.painter(), at, 15.0, glyph);
        at.x += 22.0;
    }
}

fn account_hover(r: egui::Response, c: &agentdeck_core::accounts::Choice) {
    let who: Vec<String> = [("Claude", &c.claude), ("Codex", &c.codex)]
        .into_iter()
        .filter_map(|(agent, email)| email.as_ref().map(|e| format!("{agent}: {e}")))
        .collect();
    if !who.is_empty() {
        r.on_hover_text(who.join("\n"));
    }
}

/// Rows of name and value. With a `title` (and what it says on hover), "+ add" sits at the right
/// of the title's line; without one, under the rows.
fn kv_table(
    ui: &mut egui::Ui,
    id: &str,
    title: Option<(&str, &str)>,
    rows: &mut Vec<(String, String)>,
    key_hint: &str,
    val_hint: &str,
) {
    let mut remove = None;
    let mut add = false;
    if let Some((title, hint)) = title {
        ui.horizontal(|ui| {
            let label = ui.label(title);
            if !hint.is_empty() {
                label.on_hover_text(hint);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                add = crate::kit::small_button(ui, "+ add").clicked();
                // a faint line from the title to its button, so the two read as one
                let gap = ui.available_rect_before_wrap();
                let line = ui.visuals().widgets.noninteractive.bg_stroke;
                ui.painter()
                    .hline(gap.x_range().shrink(6.0), gap.center().y, line);
            });
        });
    }
    // (an empty grid would still take a line)
    if !rows.is_empty() {
        egui::Grid::new(id)
            .num_columns(3)
            .spacing([6.0, 4.0])
            .show(ui, |ui| {
                for (i, (k, v)) in rows.iter_mut().enumerate() {
                    ui.add(
                        egui::TextEdit::singleline(k)
                            .hint_text(key_hint)
                            .desired_width(120.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(v)
                            .hint_text(val_hint)
                            .desired_width(170.0),
                    );
                    if crate::kit::small_button(ui, "✕").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
    }
    if let Some(i) = remove {
        rows.remove(i);
    }
    if title.is_none() {
        add = crate::kit::small_button(ui, "+ add").clicked();
    }
    if add {
        rows.push((String::new(), String::new()));
    }
}

/// "use the default" checkbox + a size in points.
fn font_size_field(ui: &mut egui::Ui, v: &mut Option<f32>, default_label: &str) {
    ui.horizontal(|ui| {
        let mut own = v.is_some();
        if ui.checkbox(&mut own, "own size").changed() {
            *v = if own { Some(13.0) } else { None };
        }
        match v {
            Some(f) => {
                ui.add(
                    egui::DragValue::new(f)
                        .range(6.0..=40.0)
                        .speed(0.25)
                        .suffix(" pt"),
                );
            }
            None => {
                ui.label(RichText::new(default_label).color(theme::muted()));
            }
        }
    });
}

fn pinned_id() -> egui::Id {
    egui::Id::unique("agentdeck-editor-title")
}

/// The panel title is drawn by the panel itself, pinned above the scrolling content
/// next to the close button; editors just say what it is.
pub fn pinned_title(ui: &egui::Ui, title: &str) {
    ui.ctx()
        .data_mut(|d| d.insert_temp(pinned_id(), title.to_string()));
}

pub fn take_pinned_title(ctx: &egui::Context) -> String {
    ctx.data(|d| d.get_temp::<String>(pinned_id()))
        .unwrap_or_default()
}

fn header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    pinned_title(ui, title);
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).small().color(theme::muted()));
    }
    ui.add_space(6.0);
}

fn section(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    crate::kit::collapsing(ui, title, open, add);
}

/// Save / Cancel / Delete footer. Delete needs a second click.
fn footer(
    ui: &mut egui::Ui,
    can_delete: bool,
    confirm: &mut bool,
    problems: &[String],
) -> (bool, bool, bool) {
    for p in problems {
        ui.label(
            RichText::new(format!("• {p}"))
                .color(theme::failed())
                .small(),
        );
    }
    ui.add_space(20.0);
    let (mut save, mut cancel, mut delete) = (false, false, false);
    ui.horizontal(|ui| {
        save = crate::glass::action(
            ui,
            egui::Button::new(RichText::new("Save").strong())
                .fill(theme::accent().gamma_multiply(0.5)),
            Some(crate::theme::accent()),
        )
        .clicked();
        cancel = crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked();
        if can_delete {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if *confirm {
                    "Click again to delete"
                } else {
                    "Delete"
                };
                if crate::glass::action(
                    ui,
                    egui::Button::new(RichText::new(label).color(theme::failed())),
                    None,
                )
                .clicked()
                {
                    if *confirm {
                        delete = true;
                    } else {
                        *confirm = true;
                    }
                }
            });
        }
    });
    (save, cancel, delete)
}

// ===================================================================== space

/// "Share this space…": ask where, write it, say what was left out.
fn share_space_file(cfg: &Config, id: &str) -> String {
    let shared =
        match agentdeck_core::share::export_space(cfg, id, &agentdeck_core::util::expand("~")) {
            Ok(s) => s,
            Err(e) => return format!("{e:#}"),
        };
    let Some(path) = crate::pick::save(
        "Share this space",
        &format!("{id}.agentdeck-space.toml"),
        Some(("AgentDeck space", &["toml"])),
    ) else {
        return "Cancelled.".into();
    };
    match std::fs::write(&path, &shared.text) {
        Ok(()) => format!(
            "Saved {}. Left out or changed: {}",
            path.display(),
            if shared.notes.is_empty() {
                "nothing".to_string()
            } else {
                shared.notes.join("; ")
            }
        ),
        Err(e) => format!("Could not write the file: {e}"),
    }
}

/// "Save as template": keep it in the templates folder.
fn save_space_template(cfg: &Config, id: &str) -> String {
    let Some(space) = cfg.space(id) else {
        return "No such space.".into();
    };
    let name = space.display_name().to_string();
    let result = (|| -> anyhow::Result<String> {
        let home = Home::locate()?;
        let shared =
            agentdeck_core::share::export_space(cfg, id, &agentdeck_core::util::expand("~"))?;
        let tid = agentdeck_core::share::save_template(home.shared_dir(), &name, &shared.text)?;
        Ok(format!(
            "Saved the template \"{name}\" ({tid}). It is in the \"Start from\" list of New space."
        ))
    })();
    result.unwrap_or_else(|e| format!("{e:#}"))
}

pub struct SpaceDraft {
    /// The accounts to choose from, read once when first shown.
    choices: Option<Vec<agentdeck_core::accounts::Choice>>,
    original: Option<String>,
    id: String,
    name: String,
    color: Color32,
    icon: String,
    folder: String,
    tags: String,
    font_size: Option<f32>,
    /// The space's agent account (a profile) and git identity.
    profile: String,
    git_name: String,
    git_email: String,
    git_ssh_key: String,
    git_gh_config: String,
    /// "Custom" was picked: the four values are typed by hand.
    git_custom: bool,
    /// The space's git identity as the form last read it.
    git_loaded: GitIdentity,
    /// The email this PC's git commits with here (read in the background), and for which folder.
    git_pc: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    git_pc_for: Option<String>,
    startup: SpaceStartup,
    use_when: bool,
    days: [bool; 7],
    hours: String,
    path_exists: String,
    problems: Vec<String>,
    confirm_delete: bool,
    id_touched: bool,
    /// New space: the templates to start from, and the one chosen (None = an empty space).
    templates: Vec<agentdeck_core::share::Template>,
    template: Option<usize>,
    /// What the last "Share this space" / "Save as template" did.
    msg: Option<String>,
    /// The port forwards of the space (ssh -L kept running).
    forwards: Vec<FwdRow>,
}

/// One port forward of the space as it is edited.
#[derive(Clone, Default)]
struct FwdRow {
    ssh: String,
    local: String,
    remote: String,
    /// Not edited here: kept as they are.
    port: Option<u16>,
    identity: Option<String>,
}

/// The templates, from the built-in ones and the templates folder.
fn load_templates() -> Vec<agentdeck_core::share::Template> {
    match Home::locate() {
        Ok(h) => agentdeck_core::share::all_templates(h.shared_dir()),
        Err(_) => agentdeck_core::share::builtin_templates(),
    }
}

impl SpaceDraft {
    pub fn new_space(cfg: &Config) -> SpaceDraft {
        let palette = [
            "#7E57C2", "#1565C0", "#2E7D32", "#CC7A00", "#00838F", "#AD1457",
        ];
        let color =
            theme::hex(Some(palette[cfg.spaces.len() % palette.len()])).unwrap_or(theme::accent());
        SpaceDraft {
            original: None,
            id: String::new(),
            name: String::new(),
            color,
            icon: String::new(),
            folder: String::new(),
            tags: String::new(),
            font_size: None,
            profile: String::new(),
            choices: None,
            git_name: String::new(),
            git_email: String::new(),
            git_ssh_key: String::new(),
            git_gh_config: String::new(),
            git_custom: false,
            git_loaded: GitIdentity::default(),
            git_pc: Default::default(),
            git_pc_for: None,
            startup: SpaceStartup::default(),
            use_when: false,
            days: [true, true, true, true, true, false, false],
            hours: "08:00-20:00".into(),
            path_exists: String::new(),
            problems: vec![],
            confirm_delete: false,
            id_touched: false,
            templates: load_templates(),
            template: None,
            msg: None,
            forwards: Vec::new(),
        }
    }

    pub fn edit(s: &Space) -> SpaceDraft {
        let when = s.startup.when.clone();
        SpaceDraft {
            choices: None,
            original: Some(s.id.clone()),
            id: s.id.clone(),
            name: s.name.clone().unwrap_or_default(),
            color: theme::hex(s.color.as_deref()).unwrap_or(theme::accent()),
            icon: s.icon.clone().unwrap_or_default(),
            folder: s.folder.clone().unwrap_or_default(),
            tags: s.tags.join(", "),
            font_size: s.font_size,
            profile: s.profile.clone().unwrap_or_default(),
            git_name: s
                .git_identity
                .as_ref()
                .and_then(|g| g.name.clone())
                .unwrap_or_default(),
            git_email: s
                .git_identity
                .as_ref()
                .and_then(|g| g.email.clone())
                .unwrap_or_default(),
            git_ssh_key: s
                .git_identity
                .as_ref()
                .and_then(|g| g.ssh_key.clone())
                .unwrap_or_default(),
            git_gh_config: s
                .git_identity
                .as_ref()
                .and_then(|g| g.gh_config.clone())
                .unwrap_or_default(),
            git_custom: false,
            git_loaded: s.git_identity.clone().unwrap_or_default(),
            git_pc: Default::default(),
            git_pc_for: None,
            startup: s.startup.clone(),
            use_when: when.is_some(),
            days: match &when {
                Some(w) if !w.days.is_empty() => DAYS.map(|d| w.days.iter().any(|x| x == d)),
                _ => [true; 7],
            },
            hours: when
                .and_then(|w| w.hours)
                .unwrap_or_else(|| "08:00-20:00".into()),
            path_exists: s.startup.when_path_exists.clone().unwrap_or_default(),
            problems: vec![],
            confirm_delete: false,
            id_touched: true,
            templates: Vec::new(),
            template: None,
            msg: None,
            forwards: s
                .panes
                .iter()
                .filter_map(|p| p.forward.as_ref())
                .map(|f| FwdRow {
                    ssh: f.ssh.clone(),
                    local: f.local.to_string(),
                    remote: f.remote.clone(),
                    port: f.port,
                    identity: f.identity.clone(),
                })
                .collect(),
        }
    }

    fn git_typed(&self) -> GitIdentity {
        let one = |x: &str| Some(x.trim().to_string()).filter(|x| !x.is_empty());
        GitIdentity {
            icon: None,
            name: one(&self.git_name),
            email: one(&self.git_email),
            ssh_key: one(&self.git_ssh_key),
            gh_config: one(&self.git_gh_config),
        }
    }

    fn git_fill(&mut self, i: &GitIdentity) {
        self.git_name = i.name.clone().unwrap_or_default();
        self.git_email = i.email.clone().unwrap_or_default();
        self.git_ssh_key = i.ssh_key.clone().unwrap_or_default();
        self.git_gh_config = i.gh_config.clone().unwrap_or_default();
    }

    /// The space's identity changed under the form (the Git accounts box): an untouched form
    /// shows the new one.
    fn git_follow(&mut self, cfg: &Config) {
        let Some(space) = self.original.as_deref().and_then(|id| cfg.space(id)) else {
            return;
        };
        let now = space.git_identity.clone().unwrap_or_default();
        if logins::same(&now, &self.git_loaded) {
            return;
        }
        if logins::same(&self.git_typed(), &self.git_loaded) {
            self.git_fill(&now);
            self.git_custom = false;
        }
        self.git_loaded = now;
    }

    /// Read, off the window's thread, the email this PC's git commits with in the space's repos.
    fn read_pc_email(&mut self, ui: &egui::Ui, cfg: &Config) {
        let folder = self.folder.trim().to_string();
        // not while a path is being typed
        let typing = ui.memory(|m| m.focused().is_some());
        if self.git_pc_for.as_ref() == Some(&folder) || (typing && self.git_pc_for.is_some()) {
            return;
        }
        self.git_pc_for = Some(folder.clone());
        let mut space = self
            .original
            .as_deref()
            .and_then(|id| cfg.space(id))
            .cloned()
            .unwrap_or_default();
        space.folder = Some(folder).filter(|f| !f.is_empty());
        let (out, ctx) = (self.git_pc.clone(), ui.ctx().clone());
        std::thread::spawn(move || {
            let mut dirs: Vec<std::path::PathBuf> = agentdeck_core::repos::find(&space)
                .into_iter()
                .map(|r| r.path)
                .collect();
            if dirs.is_empty() {
                dirs.extend(
                    space
                        .folder
                        .as_deref()
                        .map(|f| agentdeck_core::util::expand(f).into()),
                );
            }
            let mut emails: Vec<String> = dirs
                .iter()
                .filter_map(|d| logins::in_folder(d).email)
                .collect();
            emails.sort();
            emails.dedup();
            let said = match emails.len() {
                0 => None,
                1 => emails.pop(),
                _ => Some("differs by repo".to_string()),
            };
            if let Ok(mut o) = out.lock() {
                *o = said;
                ctx.request_repaint();
            }
        });
    }

    /// The "Git account" drop-down. True when "Git accounts…" was picked.
    fn git_combo(&mut self, ui: &mut egui::Ui, cfg: &Config) -> bool {
        self.read_pc_email(ui, cfg);
        let pc = self.git_pc.lock().ok().and_then(|e| e.clone());
        // the saved accounts, and the ones other spaces use
        let accounts: Vec<logins::Login> = logins::all(cfg)
            .into_iter()
            .filter(|l| {
                l.saved
                    || l.spaces
                        .iter()
                        .any(|(id, _)| Some(id) != self.original.as_ref())
            })
            .collect();
        let typed = self.git_typed();
        let found = accounts
            .iter()
            .position(|l| logins::same(&l.identity, &typed));
        if !typed.is_empty() && found.is_none() {
            self.git_custom = true;
        }
        let custom = self.git_custom;
        let two = |title: &str, under: &str, sep: &str| {
            // room for the picture; a second line starts under the first
            let second = sep == "\n";
            let mut job = egui::text::LayoutJob::default();
            let f = |color: Color32, size: f32| egui::TextFormat {
                font_id: egui::FontId::proportional(theme::fs(size)),
                color,
                valign: egui::Align::Center,
                ..Default::default()
            };
            job.append(title, ICON_ROOM, f(theme::text(), 13.0));
            if second {
                job.append("\n", 0.0, f(theme::muted(), 11.5));
                job.append(under, ICON_ROOM, f(theme::muted(), 11.5));
            } else if !under.is_empty() {
                job.append(&format!("{sep}{under}"), 0.0, f(theme::muted(), 11.5));
            }
            job
        };
        let pc_name = "This PC's git";
        let shown = match found {
            _ if custom => two("Custom", "", ""),
            Some(i) => two(&accounts[i].name, "", ""),
            None => two(pc_name, pc.as_deref().unwrap_or_default(), "   "),
        };
        let mut open = false;
        let shown_icon = match found {
            _ if custom => None,
            Some(i) => Some(glyph_of(&accounts[i].identity)),
            None => Some(Glyph::Git),
        };
        let pad = ui.spacing().button_padding.x;
        let out = egui::ComboBox::from_id_salt("space-git-account")
            .selected_text(shown)
            .width(SPACE_COMBO)
            .truncate()
            .height((ui.ctx().content_rect().height() * 0.6).max(360.0))
            .show_glass(ui, |ui| {
                let on = !custom && found.is_none();
                let under = "Follows your .gitconfig rules for each repo";
                let r = ui.pick(on, two(pc_name, under, "\n"));
                paint_at_start(ui, r.rect, pad, Glyph::Git);
                if r.clicked() {
                    self.git_fill(&GitIdentity::default());
                    self.git_custom = false;
                }
                for (n, l) in accounts.iter().enumerate() {
                    let mut under: Vec<String> = l.identity.email.iter().cloned().collect();
                    if let Some(u) = &l.gh_user {
                        under.push(format!("GitHub: {u}"));
                    } else if l.identity.ssh_key.is_some() {
                        under.push("SSH key".into());
                    }
                    let on = !custom && found == Some(n);
                    let r = ui.pick(on, two(&l.name, &under.join(" · "), "\n"));
                    paint_at_start(ui, r.rect, pad, glyph_of(&l.identity));
                    if r.clicked() {
                        self.git_fill(&l.identity);
                        self.git_custom = false;
                    }
                }
                ui.separator();
                let under = "Type a name, email, SSH key or GitHub login folder";
                if ui.pick(custom, two("Custom…", under, "\n")).clicked() {
                    self.git_custom = true;
                }
                if ui.pick(false, two("Git accounts…", "", "")).clicked() {
                    open = true;
                }
            });
        if let Some(g) = shown_icon {
            paint_at_start(ui, out.response.rect, pad, g);
        }
        open
    }

    fn build(&self, base: Option<&Space>) -> Space {
        let mut s = base.cloned().unwrap_or_default();
        s.id = self.id.trim().to_string();
        s.name = Some(self.name.trim().to_string()).filter(|x| !x.is_empty());
        s.color = Some(hex_of(self.color));
        s.icon = Some(self.icon.trim().to_string()).filter(|x| !x.is_empty());
        s.folder = Some(self.folder.trim().to_string()).filter(|x| !x.is_empty());
        s.tags = self
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        s.font_size = self.font_size;
        s.profile = Some(self.profile.clone()).filter(|x| !x.is_empty());
        // untouched: the space's own stays (the Git accounts box may have changed it meanwhile)
        let typed = self.git_typed();
        if self.original.is_none() || !logins::same(&typed, &self.git_loaded) {
            s.git_identity = Some(typed.for_space()).filter(|g| !g.is_empty());
        }
        s.startup = self.startup.clone();
        s.startup.when = self.use_when.then(|| When {
            days: if self.days.iter().all(|d| *d) {
                vec![]
            } else {
                DAYS.iter()
                    .zip(self.days)
                    .filter(|(_, on)| *on)
                    .map(|(d, _)| d.to_string())
                    .collect()
            },
            hours: Some(self.hours.trim().to_string()).filter(|h| !h.is_empty()),
        });
        s.startup.when_path_exists =
            Some(self.path_exists.trim().to_string()).filter(|x| !x.is_empty());
        // port forwards: a pane per row (the pane of a port still listed keeps its other settings)
        let wanted: Vec<Forward> = self
            .forwards
            .iter()
            .filter_map(|r| {
                Some(Forward {
                    ssh: r.ssh.trim().to_string(),
                    local: r.local.trim().parse().ok()?,
                    remote: Some(r.remote.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| r.local.trim().to_string()),
                    port: r.port,
                    identity: r.identity.clone(),
                })
            })
            .collect();
        s.panes.retain(|p| {
            p.forward
                .as_ref()
                .is_none_or(|f| wanted.iter().any(|w| w.local == f.local))
        });
        for w in wanted {
            match s
                .panes
                .iter_mut()
                .find(|p| p.forward.as_ref().is_some_and(|f| f.local == w.local))
            {
                Some(p) => p.forward = Some(w),
                None => s.panes.push(forward_pane(w)),
            }
        }
        s
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Outcome {
        let is_new = self.original.is_none();
        header(
            ui,
            if is_new { "New space" } else { "Edit space" },
            "A space groups the consoles, agents and servers of one project.",
        );

        if is_new && !self.templates.is_empty() {
            ui.label(RichText::new("Start from").small().color(theme::muted()));
            let shown = match self.template {
                Some(i) => self.templates[i].name.clone(),
                None => "An empty space".to_string(),
            };
            let before = self.template;
            egui::ComboBox::from_id_salt("space-template")
                .selected_text(shown)
                .width(260.0)
                .show_glass(ui, |ui| {
                    ui.pick_value(&mut self.template, None, "An empty space");
                    for (i, t) in self.templates.iter().enumerate() {
                        ui.pick_value(&mut self.template, Some(i), &t.name)
                            .on_hover_text(&t.description);
                    }
                });
            if let Some(i) = self.template {
                ui.label(
                    RichText::new(&self.templates[i].description)
                        .small()
                        .color(theme::muted()),
                );
                // a name and id from the template while the person has not typed their own
                if before != self.template && self.name.trim().is_empty() {
                    self.name = self.templates[i].name.clone();
                    if !self.id_touched {
                        self.id = slugify(&self.name);
                    }
                }
            }
            ui.add_space(8.0);
        }
        egui::Grid::new("space-basic")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                row(ui, "Name", "Shown in the sidebar", |ui| {
                    if text(ui, &mut self.name, "e.g. My project").changed() && !self.id_touched {
                        self.id = slugify(&self.name);
                    }
                });
                row(
                    ui,
                    "Id",
                    "Short unique slug: a-z 0-9 - _ (used by the CLI: agentdeck start <id>)",
                    |ui| {
                        if text(ui, &mut self.id, "e.g. my-project").changed() {
                            self.id_touched = true;
                        }
                    },
                );
                row(ui, "Color", "Sidebar dot, tab color of its panes", |ui| {
                    ui.horizontal(|ui| {
                        egui::color_picker::color_edit_button_srgba(
                            ui,
                            &mut self.color,
                            egui::color_picker::Alpha::Opaque,
                        );
                        ui.label(RichText::new(hex_of(self.color)).monospace().small());
                    });
                });
                row(
                    ui,
                    "Folder",
                    "Default working folder for its panes. ~ and %VARS% work.",
                    |ui| {
                        folder_field(
                            ui,
                            &mut self.folder,
                            if cfg!(windows) {
                                "~\\code\\my-project"
                            } else {
                                "~/code/my-project"
                            },
                        )
                    },
                );
                row(ui, "Tags", "Comma separated, used by search", |ui| {
                    text(ui, &mut self.tags, "work, web");
                });
                row(
                    ui,
                    "Icon",
                    "Optional icon name (used by themes later)",
                    |ui| {
                        text(ui, &mut self.icon, "");
                    },
                );
            });

        ui.add_space(6.0);
        let has_accounts = !self.profile.is_empty()
            || !(self.git_name.is_empty()
                && self.git_email.is_empty()
                && self.git_ssh_key.is_empty()
                && self.git_gh_config.is_empty());
        self.git_follow(cfg);
        let mut open_accounts = false;
        section(ui, "Accounts", has_accounts, |ui| {
            ui.label(
                RichText::new(
                    "Who this space's agents log in as, and who its commits and pushes come from. Every pane in the space gets it; a pane can still pick its own account.",
                )
                .small()
                .color(theme::muted()),
            );
            ui.add_space(4.0);
            egui::Grid::new("space-accounts")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    row(
                        ui,
                        "Agent account",
                        "The Claude and Codex login this space's agents run as",
                        |ui| {
                            let choices = self
                                .choices
                                .get_or_insert_with(|| agentdeck_core::accounts::choices(cfg));
                            account_combo(ui, "space-profile", choices, &mut self.profile, None);
                        },
                    );
                    row(
                        ui,
                        "Git account",
                        "Who commits and pushes made here come from",
                        |ui| open_accounts |= self.git_combo(ui, cfg),
                    );
                    if !self.git_custom {
                        return;
                    }
                    row(ui, "Git name", "Name on commits made here", |ui| {
                        text(ui, &mut self.git_name, "e.g. Ada Lovelace");
                    });
                    row(ui, "Git email", "Email on commits made here", |ui| {
                        text(ui, &mut self.git_email, "e.g. ada@work.example");
                    });
                    row(
                        ui,
                        "SSH key",
                        "Private key file git uses over SSH in this space (ssh -i … -o IdentitiesOnly=yes)",
                        |ui| file_field(ui, &mut self.git_ssh_key, if cfg!(windows) { "~\\.ssh\\id_work" } else { "~/.ssh/id_work" }),
                    );
                    row(
                        ui,
                        "GitHub login folder",
                        "A folder for this space's GitHub CLI login (GH_CONFIG_DIR). Run `gh auth login` once in a pane of this space.",
                        |ui| folder_field(ui, &mut self.git_gh_config, if cfg!(windows) { "~\\.config\\gh-work" } else { "~/.config/gh-work" }),
                    );
                });
            ui.label(
                RichText::new("Add and sign in to accounts in Settings → AI accounts.")
                    .small()
                    .color(theme::muted()),
            );
        });
        if open_accounts {
            return Outcome::GitAccounts;
        }
        ui.add_space(6.0);
        section(ui, "Port forwards", !self.forwards.is_empty(), |ui| {
            ui.label(
                RichText::new(
                    "A port of this PC that reaches a port on another machine over ssh: the dev server of a VPS as localhost here. Each one starts with the space, starts again when the connection drops, and shows as ready when the port answers.",
                )
                .small()
                .color(theme::muted()),
            );
            ui.add_space(4.0);
            let mut remove = None;
            egui::Grid::new("space-forwards")
                .num_columns(4)
                .spacing([6.0, 6.0])
                .show(ui, |ui| {
                    if !self.forwards.is_empty() {
                        ui.label(RichText::new("ssh host").small().color(theme::muted()));
                        ui.label(RichText::new("local port").small().color(theme::muted()));
                        ui.label(
                            RichText::new("reaches (host:port or port)")
                                .small()
                                .color(theme::muted()),
                        );
                        ui.label("");
                        ui.end_row();
                    }
                    for (i, r) in self.forwards.iter_mut().enumerate() {
                        ui.add(
                            egui::TextEdit::singleline(&mut r.ssh)
                                .hint_text("user@host")
                                .desired_width(150.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut r.local)
                                .hint_text("5173")
                                .desired_width(60.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut r.remote)
                                .hint_text("localhost:5173")
                                .desired_width(150.0),
                        );
                        if crate::kit::small_button(ui, "✕")
                            .on_hover_text("Remove this forward")
                            .clicked()
                        {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                self.forwards.remove(i);
            }
            if crate::kit::small_button(ui, "Add a forward").clicked() {
                self.forwards.push(FwdRow::default());
            }
        });
        ui.add_space(6.0);
        section(ui, "Startup", true, |ui| {
            let st = &mut self.startup;
            ui.checkbox(&mut st.autostart, "Start this space when AgentDeck opens")
                .on_hover_text(
                    "Its panes marked autostart are started (Settings → When AgentDeck opens)",
                );
            egui::Grid::new("space-startup")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    row(
                        ui,
                        "Order",
                        "Lower starts first among autostarted spaces",
                        |ui| {
                            ui.add(egui::DragValue::new(&mut st.order).range(-100..=100));
                        },
                    );
                    row(ui, "Delay", "Wait before starting this space", |ui| {
                        duration(ui, &mut st.delay)
                    });
                    row(
                        ui,
                        "When opened",
                        "What happens when you open the space (coming with the app supervisor)",
                        |ui| {
                            egui::ComboBox::from_id_salt("on-open")
                                .selected_text(format!("{:?}", st.on_open))
                                .show_glass(ui, |ui| {
                                    ui.pick_value(&mut st.on_open, OnOpen::Nothing, "Nothing");
                                    ui.pick_value(
                                        &mut st.on_open,
                                        OnOpen::AutostartPanes,
                                        "AutostartPanes",
                                    );
                                    ui.pick_value(&mut st.on_open, OnOpen::All, "All");
                                });
                        },
                    );
                });
            ui.add_space(4.0);
            ui.checkbox(&mut self.use_when, "Only autostart on some days / hours");
            if self.use_when {
                ui.horizontal(|ui| {
                    for (i, d) in DAYS.iter().enumerate() {
                        ui.toggle_value(&mut self.days[i], *d);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Hours");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.hours)
                            .desired_width(110.0)
                            .hint_text("08:00-20:00"),
                    );
                });
            }
            ui.horizontal(|ui| {
                ui.label("Skip if this path is missing")
                    .on_hover_text("e.g. a USB drive or network share");
            });
            folder_field(ui, &mut self.path_exists, "(optional)");
        });

        ui.add_space(8.0);
        if let Some(orig) = self.original.clone() {
            if let Some(s) = cfg.space(&orig) {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} pane(s)", s.panes.len())).color(theme::muted()),
                    );
                    if crate::kit::small_button(ui, "Share this space…")
                        .on_hover_text("Save it as a file to give to someone, without secrets, session ids, git identity or your home folder")
                        .clicked()
                    {
                        self.msg = Some(share_space_file(cfg, &orig));
                    }
                    if crate::kit::small_button(ui, "Save as template")
                        .on_hover_text("Keep it (without anything personal) to start new spaces from")
                        .clicked()
                    {
                        self.msg = Some(save_space_template(cfg, &orig));
                    }
                });
                if let Some(m) = &self.msg {
                    ui.label(RichText::new(m).small().color(theme::muted()));
                }
            }
        }
        let (save, cancel, delete) = footer(ui, !is_new, &mut self.confirm_delete, &self.problems);
        if cancel {
            return Outcome::Close;
        }
        if delete {
            let mut c = cfg.clone();
            let id = self.original.clone().unwrap_or_default();
            c.spaces.retain(|s| s.id != id);
            return Outcome::Save(c, format!("deleted space '{id}'"));
        }
        if save {
            self.problems.clear();
            let id = self.id.trim().to_string();
            if !is_slug(&id) {
                self.problems
                    .push("Id must be lowercase letters, digits, - or _".into());
            }
            if self.original.as_deref() != Some(id.as_str()) && cfg.space(&id).is_some() {
                self.problems
                    .push(format!("A space with id '{id}' already exists"));
            }
            for r in &self.forwards {
                if r.local.trim().parse::<u16>().is_err() {
                    self.problems.push(format!(
                        "Port forward: '{}' is not a port of this PC (a number from 1024 up)",
                        r.local.trim()
                    ));
                }
            }
            if !self.problems.is_empty() {
                return Outcome::Keep;
            }
            let mut c = cfg.clone();
            match self.original.clone() {
                None => {
                    // from a template: its panes come with it, the form's name, folder and look over them
                    let from = self.template.and_then(|i| {
                        agentdeck_core::share::space_from_template(
                            cfg,
                            &self.templates[i],
                            &id,
                            None,
                            None,
                        )
                        .ok()
                        .map(|(s, _)| s)
                    });
                    c.spaces.push(self.build(from.as_ref()));
                }
                Some(orig) => {
                    rename_space(&mut c, &orig, &id);
                    let base = c.space(&id).cloned();
                    let built = self.build(base.as_ref());
                    if let Some(s) = c.space_mut(&id) {
                        *s = built;
                    }
                }
            }
            return Outcome::Save(c, format!("saved space '{id}'"));
        }
        Outcome::Keep
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }
}

// ===================================================================== pane

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Command,
    Agent,
    Shell,
}

#[derive(PartialEq, Clone, Copy)]
enum RunsOn {
    Local,
    Ssh,
    Wsl,
    Docker,
}

/// WSL distributions, read once (wsl.exe takes a moment).
fn wsl_distros() -> &'static [String] {
    static D: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    D.get_or_init(agentdeck_core::remote::wsl_distros)
}

#[derive(PartialEq, Clone, Copy)]
enum ReadyKind {
    None,
    Port,
    Url,
    Output,
    Delay,
}

pub struct PaneDraft {
    choices: Option<Vec<agentdeck_core::accounts::Choice>>,
    space: String,
    original: Option<String>,
    id: String,
    name: String,
    kind: PaneKind,
    mode: Mode,
    /// A web pane's page.
    url: String,
    command: String,
    agent: AgentKind,
    resume: String,
    model: String,
    program: String,
    flags: String,
    cwd: String,
    profile: String,
    /// The chosen icon's name; empty: what the pane is.
    icon: String,
    own_color: bool,
    color: Color32,
    open_in: Option<OpenIn>,
    font_size: Option<f32>,
    font: Option<String>,
    runs_on: RunsOn,
    ssh_host: String,
    ssh_port: String,
    ssh_identity: String,
    /// Keep what runs on the SSH host alive when the connection drops (tmux there).
    ssh_persist: bool,
    wsl_distro: String,
    /// Docker container to run in, and the running ones (read when Docker is picked).
    container: String,
    containers: Option<Vec<String>>,
    remote_dir: String,
    env: Vec<(String, String)>,
    secrets: Vec<(String, String)>,
    startup: PaneStartup,
    ready_kind: ReadyKind,
    ready_value: String,
    ready_status: String,
    pre_start: String,
    other_deps: String,
    notify: [bool; 3],
    problems: Vec<String>,
    confirm_delete: bool,
    id_touched: bool,
}

/// What the icon list calls each icon.
fn icon_name(name: &str) -> &str {
    match name {
        "claude" => "Claude",
        "codex" => "Codex",
        "ollama" => "Ollama",
        "agent" => "Agent",
        "server" => "Server",
        "shell" | "terminal" => "Terminal",
        "ssh" => "SSH",
        "git" => "Git",
        "play" => "Run",
        "check" => "Tests",
        "web" => "Web",
        "antigravity" => "Antigravity",
        "gemini" => "Gemini",
        "copilot" => "Copilot",
        "opencode" => "OpenCode",
        other => other,
    }
}

/// "Auto" and every icon a pane can be given, in a list with their pictures and names.
fn icon_picker(ui: &mut egui::Ui, icon: &mut String) {
    // room before a name for its picture
    const ROOM: &str = "       ";
    let paint = |ui: &egui::Ui, r: egui::Rect, name: &str| {
        let at = egui::pos2(r.left() + 16.0, r.center().y);
        let glyph = crate::chrome::Glyph::named(name);
        crate::chrome::paint_glyph(ui.painter(), at, 16.0, glyph);
    };
    let chosen = if icon.is_empty() {
        "Auto".to_string()
    } else {
        format!("{ROOM}{}", icon_name(icon))
    };
    let shown = egui::ComboBox::from_id_salt("pane-icon")
        .selected_text(chosen)
        .width(PANE_COMBO)
        .height(320.0)
        .show_glass(ui, |ui| {
            if ui.pick(icon.is_empty(), "Auto").clicked() {
                icon.clear();
            }
            for name in agentdeck_core::model::QUICK_ICONS {
                // ("terminal" is the same picture as "shell")
                if *name == "terminal" {
                    continue;
                }
                let label = format!("{ROOM}{}", icon_name(name));
                let r = ui.pick(icon == name, label);
                paint(ui, r.rect, name);
                if r.clicked() {
                    *icon = name.to_string();
                }
            }
        });
    if !icon.is_empty() {
        paint(ui, shown.response.rect, icon);
    }
}

/// The usual kinds of pane, one click from an empty space.
#[derive(Clone, Copy, PartialEq)]
pub enum PanePreset {
    Claude,
    Codex,
    Shell,
    Server,
}

impl PaneDraft {
    pub fn new_pane(space: &Space) -> PaneDraft {
        PaneDraft {
            space: space.id.clone(),
            original: None,
            id: String::new(),
            name: String::new(),
            kind: PaneKind::Server,
            mode: Mode::Command,
            url: String::new(),
            command: String::new(),
            agent: AgentKind::Claude,
            resume: String::new(),
            model: String::new(),
            program: String::new(),
            flags: String::new(),
            cwd: String::new(),
            profile: String::new(),
            choices: None,
            icon: String::new(),
            own_color: false,
            color: theme::hex(space.color.as_deref()).unwrap_or(theme::accent()),
            open_in: None,
            font_size: None,
            font: None,
            runs_on: RunsOn::Local,
            ssh_host: String::new(),
            ssh_port: String::new(),
            ssh_identity: String::new(),
            ssh_persist: false,
            wsl_distro: String::new(),
            container: String::new(),
            containers: None,
            remote_dir: String::new(),
            env: vec![],
            secrets: vec![],
            startup: PaneStartup::default(),
            ready_kind: ReadyKind::None,
            ready_value: String::new(),
            ready_status: String::new(),
            pre_start: String::new(),
            other_deps: String::new(),
            notify: [false; 3],
            problems: vec![],
            confirm_delete: false,
            id_touched: false,
        }
    }

    /// Fill the form from one entry of the "Start from" list: a terminal, Claude Code, Codex, a
    /// command, or an SSH machine. What was typed is replaced.
    fn apply_quick(&mut self, space: &Space, q: &agentdeck_core::model::QuickItem) {
        use agentdeck_core::model::QuickKind;
        let mut d = match q.kind {
            QuickKind::Claude => PaneDraft::preset(space, PanePreset::Claude),
            QuickKind::Codex => PaneDraft::preset(space, PanePreset::Codex),
            QuickKind::Command => PaneDraft::preset(space, PanePreset::Server),
            QuickKind::Terminal | QuickKind::Ssh | QuickKind::AskSsh => {
                PaneDraft::preset(space, PanePreset::Shell)
            }
        };
        let unique = |base: &str| {
            let mut id = base.to_string();
            let mut n = 1;
            while space.panes.iter().any(|x| x.id == id) {
                n += 1;
                id = format!("{base}-{n}");
            }
            id
        };
        match q.kind {
            QuickKind::Terminal => {
                // named like the "+" menu names it
                d.name = "Terminal".into();
                d.id = unique("terminal");
            }
            QuickKind::Command => {
                d.command = join_args(&q.command);
                d.name = q.label.clone();
                d.id = unique(&slugify(&q.label));
            }
            QuickKind::Ssh | QuickKind::AskSsh => {
                d.runs_on = RunsOn::Ssh;
                d.ssh_host = q.ssh.clone().unwrap_or_default();
                d.name = if d.ssh_host.is_empty() {
                    "SSH".into()
                } else {
                    d.ssh_host.clone()
                };
                d.id = unique(&if d.ssh_host.is_empty() {
                    "ssh".to_string()
                } else {
                    format!("ssh-{}", slugify(&d.ssh_host))
                });
            }
            _ => {}
        }
        *self = d;
    }

    /// A new pane that starts from one of the usual kinds, so the form opens already filled
    /// in (an id that is free in the space, a name, the right kind).
    pub fn preset(space: &Space, p: PanePreset) -> PaneDraft {
        let mut d = PaneDraft::new_pane(space);
        let (id, name) = match p {
            PanePreset::Claude => ("claude", "Claude Code"),
            PanePreset::Codex => ("codex", "Codex"),
            PanePreset::Shell => ("shell", "Shell"),
            PanePreset::Server => ("server", "Dev server"),
        };
        match p {
            PanePreset::Claude | PanePreset::Codex => {
                d.kind = PaneKind::Agent;
                d.mode = Mode::Agent;
                d.agent = if p == PanePreset::Claude {
                    AgentKind::Claude
                } else {
                    AgentKind::Codex
                };
            }
            PanePreset::Shell => {
                d.kind = PaneKind::Console;
                d.mode = Mode::Shell;
            }
            PanePreset::Server => {
                d.kind = PaneKind::Server;
                d.mode = Mode::Command;
            }
        }
        let mut pid = id.to_string();
        let mut n = 1;
        while space.panes.iter().any(|x| x.id == pid) {
            n += 1;
            pid = format!("{id}-{n}");
        }
        d.id = pid;
        d.name = name.to_string();
        d.id_touched = true;
        d
    }

    pub fn edit(space: &Space, p: &Pane) -> PaneDraft {
        let mut d = PaneDraft::new_pane(space);
        d.original = Some(p.id.clone());
        d.id = p.id.clone();
        d.id_touched = true;
        d.name = p.name.clone().unwrap_or_default();
        d.kind = p.kind;
        d.url = p.url.clone().unwrap_or_default();
        match (&p.agent, &p.command) {
            (Some(a), cmd) => {
                d.mode = Mode::Agent;
                d.agent = a.kind;
                d.resume = a.resume.clone().unwrap_or_default();
                d.model = a.model.clone().unwrap_or_default();
                d.program = a.program.clone().unwrap_or_default();
                d.flags = join_args(&a.flags);
                if let Some(c) = cmd {
                    d.command = join_args(c);
                }
            }
            (None, Some(c)) => {
                d.mode = Mode::Command;
                d.command = join_args(c);
            }
            (None, None) => d.mode = Mode::Shell,
        }
        d.cwd = p.cwd.clone().unwrap_or_default();
        d.profile = match p.profile.as_deref() {
            Some("") => PC_LOGIN.to_string(),
            other => other.unwrap_or_default().to_string(),
        };
        d.icon = p.icon.clone().unwrap_or_default();
        d.own_color = p.color.is_some();
        if let Some(c) = theme::hex(p.color.as_deref()) {
            d.color = c;
        }
        d.open_in = p.open_in;
        d.font_size = p.font_size;
        d.font = p.font.clone();
        if let Some(r) = &p.remote {
            d.runs_on = if r.docker.is_some() {
                RunsOn::Docker
            } else if r.ssh.is_some() {
                RunsOn::Ssh
            } else {
                RunsOn::Wsl
            };
            d.ssh_host = r.ssh.clone().unwrap_or_default();
            d.ssh_port = r.port.map(|x| x.to_string()).unwrap_or_default();
            d.ssh_identity = r.identity.clone().unwrap_or_default();
            d.ssh_persist = r.persist;
            d.wsl_distro = r.wsl.clone().unwrap_or_default();
            d.container = r.docker.clone().unwrap_or_default();
            d.remote_dir = r.dir.clone().unwrap_or_default();
        }
        d.env = p.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        d.secrets = p
            .env_from
            .iter()
            .map(|(k, v)| (k.clone(), v.trim_start_matches("secret:").to_string()))
            .collect();
        d.startup = p.startup.clone();
        if let Some(r) = &p.startup.ready {
            (d.ready_kind, d.ready_value) = if let Some(x) = r.port {
                (ReadyKind::Port, x.to_string())
            } else if let Some(u) = &r.url {
                (ReadyKind::Url, u.clone())
            } else if let Some(o) = &r.output {
                (ReadyKind::Output, o.clone())
            } else if let Some(x) = &r.delay {
                (ReadyKind::Delay, x.clone())
            } else {
                (ReadyKind::None, String::new())
            };
            d.ready_status = r.status.map(|s| s.to_string()).unwrap_or_default();
        }
        d.pre_start = p
            .startup
            .pre_start
            .as_ref()
            .map(|c| join_args(c))
            .unwrap_or_default();
        let siblings: Vec<&str> = space.panes.iter().map(|x| x.id.as_str()).collect();
        d.other_deps = p
            .startup
            .depends_on
            .iter()
            .filter(|x| !siblings.contains(&x.as_str()))
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        d.startup
            .depends_on
            .retain(|x| siblings.contains(&x.as_str()));
        d.notify = ["crash", "ready", "exit"].map(|n| p.startup.notify.iter().any(|x| x == n));
        d
    }

    fn build(&self, base: Option<&Pane>) -> Result<Pane, Vec<String>> {
        let mut errs = Vec::new();
        let mut p = base.cloned().unwrap_or_default();
        p.id = self.id.trim().to_string();
        p.name = Some(self.name.trim().to_string()).filter(|x| !x.is_empty());
        p.kind = self.kind;
        p.command = None;
        p.agent = None;
        p.url = None;
        p.icon = Some(self.icon.trim().to_string()).filter(|x| !x.is_empty());
        if self.kind == PaneKind::Web {
            // a page: nothing to run, nowhere else to run it
            let url = self.url.trim();
            if url.is_empty() {
                return Err(vec!["Page is empty: give the address it opens".to_string()]);
            }
            p.url = Some(url.to_string());
            p.remote = None;
            p.forward = None;
            p.color = self.own_color.then(|| hex_of(self.color));
            p.startup = self.startup.clone();
            return Ok(p);
        }
        match self.mode {
            Mode::Shell => {}
            Mode::Command => {
                let c = split_command(&self.command);
                if c.is_empty() {
                    errs.push("Command is empty".to_string());
                }
                p.command = Some(c);
            }
            Mode::Agent => {
                p.agent = Some(Agent {
                    kind: self.agent,
                    program: Some(self.program.trim().to_string()).filter(|x| !x.is_empty()),
                    resume: Some(self.resume.trim().to_string()).filter(|x| !x.is_empty()),
                    model: Some(self.model.trim().to_string()).filter(|x| !x.is_empty()),
                    flags: split_command(&self.flags),
                });
                if self.agent == AgentKind::Custom {
                    p.command = Some(split_command(&self.command));
                }
            }
        }
        p.cwd = Some(self.cwd.trim().to_string()).filter(|x| !x.is_empty());
        p.profile = match self.profile.as_str() {
            PC_LOGIN => Some(String::new()),
            "" => None,
            name => Some(name.to_string()),
        };
        p.color = self.own_color.then(|| hex_of(self.color));
        p.open_in = self.open_in;
        p.font_size = self.font_size;
        p.font = self.font.clone().filter(|f| !f.trim().is_empty());
        let opt = |s: &str| Some(s.trim().to_string()).filter(|x| !x.is_empty());
        p.remote = match self.runs_on {
            RunsOn::Local => None,
            RunsOn::Ssh => {
                if self.ssh_host.trim().is_empty() {
                    errs.push("SSH needs a host".into());
                }
                let port = match self.ssh_port.trim() {
                    "" => None,
                    x => match x.parse::<u16>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            errs.push("SSH port must be a number 1-65535".into());
                            None
                        }
                    },
                };
                let mut r = Remote {
                    ssh: opt(&self.ssh_host),
                    port,
                    identity: opt(&self.ssh_identity),
                    dir: opt(&self.remote_dir),
                    persist: self.ssh_persist,
                    ..Default::default()
                };
                // it stays on its saved machine only while the connection is the machine's: a
                // host changed here would be put back the next time the config is read
                if let Some(was) = base.and_then(|b| b.remote.as_ref()) {
                    if was.ssh == r.ssh && was.port == r.port && was.identity == r.identity {
                        r.attach = was.attach.clone().filter(|_| r.persist);
                        if was.persist == r.persist {
                            r.machine = was.machine.clone();
                        }
                    }
                }
                Some(r)
            }
            RunsOn::Docker => {
                let c = self.container.trim();
                if c.is_empty() || c.contains(char::is_whitespace) {
                    errs.push("Docker needs a container name".into());
                }
                Some(Remote {
                    docker: opt(c),
                    dir: opt(&self.remote_dir),
                    ..Default::default()
                })
            }
            RunsOn::Wsl => Some(Remote {
                wsl: Some(self.wsl_distro.trim().to_string()),
                dir: opt(&self.remote_dir),
                ..Default::default()
            }),
        };
        p.env = self
            .env
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.clone()))
            .collect();
        p.env_from = self
            .secrets
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), format!("secret:{}", v.trim())))
            .collect();
        p.startup = self.startup.clone();
        p.startup.depends_on.extend(
            self.other_deps
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        );
        p.startup.ready = match self.ready_kind {
            ReadyKind::None => None,
            ReadyKind::Port => match self.ready_value.trim().parse::<u16>() {
                Ok(port) => Some(Ready {
                    port: Some(port),
                    ..Default::default()
                }),
                Err(_) => {
                    errs.push("Ready port must be a number 1-65535".into());
                    None
                }
            },
            ReadyKind::Url => Some(Ready {
                url: Some(self.ready_value.trim().to_string()),
                status: self.ready_status.trim().parse().ok(),
                ..Default::default()
            }),
            ReadyKind::Output => Some(Ready {
                output: Some(self.ready_value.clone()),
                ..Default::default()
            }),
            ReadyKind::Delay => Some(Ready {
                delay: Some(self.ready_value.trim().to_string()),
                ..Default::default()
            }),
        };
        p.startup.pre_start = Some(split_command(&self.pre_start)).filter(|c| !c.is_empty());
        p.startup.notify = ["crash", "ready", "exit"]
            .iter()
            .zip(self.notify)
            .filter(|(_, on)| *on)
            .map(|(n, _)| n.to_string())
            .collect();
        if errs.is_empty() {
            Ok(p)
        } else {
            Err(errs)
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Outcome {
        let Some(space) = cfg.space(&self.space).cloned() else {
            return Outcome::Close;
        };
        let is_new = self.original.is_none();
        header(
            ui,
            if is_new { "New pane" } else { "Edit pane" },
            &format!(
                "in {} — {}",
                space.display_name(),
                if self.kind == PaneKind::Web {
                    "a web page that opens as a browser tab"
                } else {
                    "a console, agent or server that opens as a terminal tab"
                }
            ),
        );

        // a new pane starts from one of the usual kinds, or yours (Settings → The + menu)
        if is_new {
            let mut pick = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Start from").color(theme::muted()));
                egui::ComboBox::from_id_salt("pane-start-from")
                    .selected_text("Choose a kind…")
                    .width(220.0)
                    .show_glass(ui, |ui| {
                        for q in start_choices(cfg) {
                            if ui.pick(false, &q.label).clicked() {
                                pick = Some(q);
                            }
                        }
                    });
            });
            if let Some(q) = pick {
                self.apply_quick(&space, &q);
            }
            ui.add_space(6.0);
        }

        egui::Grid::new("pane-basic")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                row(ui, "Name", "Tab title", |ui| {
                    if text(ui, &mut self.name, "e.g. api").changed() && !self.id_touched {
                        self.id = slugify(&self.name);
                    }
                });
                row(ui, "Id", "Unique in the space: a-z 0-9 - _", |ui| {
                    if text(ui, &mut self.id, "e.g. api").changed() {
                        self.id_touched = true;
                    }
                });
                row(ui, "Kind", "Affects icon, status and presets", |ui| {
                    ui.horizontal(|ui| {
                        // close together: four of them must fit beside the label
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().button_padding.x = 10.0;
                        ui.pick_value(&mut self.kind, PaneKind::Server, "server");
                        ui.pick_value(&mut self.kind, PaneKind::Agent, "agent");
                        ui.pick_value(&mut self.kind, PaneKind::Console, "console");
                        ui.pick_value(&mut self.kind, PaneKind::Web, "browser");
                    });
                });
                row(
                    ui,
                    "Icon",
                    "On its tab and bar (default: what it runs)",
                    |ui| {
                        icon_picker(ui, &mut self.icon);
                    },
                );
                if self.kind == PaneKind::Web {
                    row(ui, "Page", "The address its browser tab opens", |ui| {
                        text(ui, &mut self.url, "http://localhost:3000");
                    });
                    return;
                }
                row(
                    ui,
                    "Runs",
                    "A command, a coding agent, or just a shell",
                    |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .pick_value(&mut self.mode, Mode::Command, "command")
                                .clicked()
                                && self.kind == PaneKind::Agent
                            {
                                self.kind = PaneKind::Server;
                            }
                            if ui
                                .pick_value(&mut self.mode, Mode::Agent, "agent")
                                .clicked()
                            {
                                self.kind = PaneKind::Agent;
                            }
                            if ui
                                .pick_value(&mut self.mode, Mode::Shell, "shell")
                                .clicked()
                            {
                                self.kind = PaneKind::Console;
                            }
                        });
                    },
                );
            });

        ui.add_space(4.0);
        match self.mode {
            _ if self.kind == PaneKind::Web => {}
            Mode::Command => {
                ui.label("Command line");
                ui.add(
                    egui::TextEdit::singleline(&mut self.command)
                        .code_editor()
                        .hint_text("npm run dev")
                        .desired_width(ui.available_width().max(120.0)),
                );
            }
            Mode::Shell => {
                ui.label(
                    RichText::new(match self.runs_on {
                        RunsOn::Local => format!(
                            "Opens {} (Settings → default shell)",
                            cfg.settings.default_shell
                        ),
                        RunsOn::Ssh => {
                            "Opens a login shell on the SSH host (Where → Runs on)".into()
                        }
                        RunsOn::Wsl => "Opens a shell in WSL (Where → Runs on)".into(),
                        RunsOn::Docker => {
                            "Opens a shell in the Docker container (Where → Runs on)".into()
                        }
                    })
                    .color(theme::muted()),
                );
            }
            Mode::Agent => {
                egui::Grid::new("pane-agent")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        row(ui, "Agent", "Which coding agent", |ui| {
                            egui::ComboBox::from_id_salt("agent-kind")
                                .selected_text(match self.agent {
                                    AgentKind::Claude => "Claude Code",
                                    AgentKind::Codex => "Codex",
                                    AgentKind::OllamaClaude => {
                                        "Claude Code on Ollama (local model)"
                                    }
                                    AgentKind::Custom => "Custom program",
                                })
                                .show_glass(ui, |ui| {
                                    for (agent, kind, name) in [
                                        (Setup::Claude, AgentKind::Claude, "Claude Code"),
                                        (Setup::Codex, AgentKind::Codex, "Codex"),
                                        (
                                            Setup::Ollama,
                                            AgentKind::OllamaClaude,
                                            "Claude Code on Ollama (local model)",
                                        ),
                                    ] {
                                        crate::logos::beside(ui, agent, |ui| {
                                            ui.pick_value(&mut self.agent, kind, name)
                                        });
                                    }
                                    ui.pick_value(
                                        &mut self.agent,
                                        AgentKind::Custom,
                                        "Custom program",
                                    );
                                });
                        });
                        if self.agent == AgentKind::Custom {
                            row(ui, "Command", "The program to run", |ui| {
                                text(ui, &mut self.command, "aider --model …");
                            });
                        } else {
                            row(
                                ui,
                                "Resume",
                                "Session id or name to resume (empty = new session)",
                                |ui| {
                                    text(ui, &mut self.resume, "session id");
                                },
                            );
                            row(
                                ui,
                                "Model",
                                if self.agent == AgentKind::OllamaClaude {
                                    "Ollama model (required)"
                                } else {
                                    "Optional model override"
                                },
                                |ui| {
                                    text(
                                        ui,
                                        &mut self.model,
                                        if self.agent == AgentKind::OllamaClaude {
                                            "qwen:4bit"
                                        } else {
                                            "(default)"
                                        },
                                    );
                                },
                            );
                            row(ui, "Flags", "Extra arguments, e.g. --bare", |ui| {
                                text(ui, &mut self.flags, "--bare");
                            });
                            row(
                                ui,
                                "Program",
                                "Path to the agent if it's not on PATH",
                                |ui| {
                                    text(ui, &mut self.program, "(on PATH)");
                                },
                            );
                        }
                    });
            }
        }

        ui.add_space(6.0);
        // a page runs nowhere and has no environment
        if self.kind != PaneKind::Web {
            section(ui, "Where & environment", true, |ui| {
                egui::Grid::new("pane-env")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    row(
                        ui,
                        "Runs on",
                        "This PC, another machine over SSH, a WSL Linux, or a running Docker container",
                        |ui| {
                            ui.horizontal(|ui| {
                                ui.pick_value(&mut self.runs_on, RunsOn::Local, "this PC");
                                ui.pick_value(&mut self.runs_on, RunsOn::Ssh, "SSH");
                                // WSL is part of Windows
                                if cfg!(windows) || self.runs_on == RunsOn::Wsl {
                                    ui.pick_value(&mut self.runs_on, RunsOn::Wsl, "WSL");
                                }
                                ui.pick_value(&mut self.runs_on, RunsOn::Docker, "Docker");
                            });
                        },
                    );
                    match self.runs_on {
                        RunsOn::Local => {}
                        RunsOn::Ssh => {
                            row(
                                ui,
                                "Host",
                                "A host from ~/.ssh/config, or user@host. Keys and ~/.ssh/config work as in a terminal.",
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let hosts = agentdeck_core::remote::ssh_hosts();
                                        let w = ui.available_width()
                                            - if hosts.is_empty() { 0.0 } else { 30.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.ssh_host)
                                                .hint_text("user@host")
                                                .desired_width(w.max(100.0)),
                                        );
                                        if !hosts.is_empty() {
                                            egui::ComboBox::from_id_salt("ssh-hosts")
                                                .selected_text("")
                                                .width(18.0)
                                                .show_glass(ui, |ui| {
                                                    for h in hosts {
                                                        if ui.pick(self.ssh_host == h, &h).clicked() {
                                                            self.ssh_host = h;
                                                        }
                                                    }
                                                });
                                        }
                                    });
                                },
                            );
                            row(ui, "Port", "Empty = 22, or the port in ~/.ssh/config", |ui| {
                                text(ui, &mut self.ssh_port, "22");
                            });
                            row(ui, "Key file", "Private key (ssh -i). Empty = ssh's usual keys", |ui| {
                                text(ui, &mut self.ssh_identity, "~/.ssh/id_ed25519");
                            });
                            row(
                                ui,
                                "Survive drops",
                                "Runs it inside tmux on the server (tmux must be installed there). If the connection drops, a laptop sleeps or the Wi-Fi changes, it keeps running there and AgentDeck reconnects to it by itself.",
                                |ui| {
                                    ui.checkbox(&mut self.ssh_persist, "Keep it running on the server (tmux)");
                                },
                            );
                        }
                        RunsOn::Wsl => {
                            row(ui, "Distribution", "Empty = the default WSL distribution", |ui| {
                                egui::ComboBox::from_id_salt("wsl-distro")
                                    .selected_text(if self.wsl_distro.is_empty() {
                                        "(default)".to_string()
                                    } else {
                                        self.wsl_distro.clone()
                                    })
                                    .show_glass(ui, |ui| {
                                        ui.pick_value(&mut self.wsl_distro, String::new(), "(default)");
                                        for d in wsl_distros() {
                                            ui.pick_value(&mut self.wsl_distro, d.clone(), d);
                                        }
                                    });
                            });
                        }
                        RunsOn::Docker => {
                            let running = self
                                .containers
                                .get_or_insert_with(agentdeck_core::remote::docker_containers)
                                .clone();
                            row(
                                ui,
                                "Container",
                                "Name or id of a running container (docker exec). Start it first.",
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let w = ui.available_width()
                                            - if running.is_empty() { 0.0 } else { 30.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.container)
                                                .hint_text("my-container")
                                                .desired_width(w.max(100.0)),
                                        );
                                        if !running.is_empty() {
                                            egui::ComboBox::from_id_salt("docker-containers")
                                                .selected_text("")
                                                .width(18.0)
                                                .show_glass(ui, |ui| {
                                                    for c in running {
                                                        if ui.pick(self.container == c, &c).clicked() {
                                                            self.container = c;
                                                        }
                                                    }
                                                });
                                        }
                                    });
                                },
                            );
                        }
                    }
                    if self.runs_on != RunsOn::Local {
                        row(
                            ui,
                            "Remote folder",
                            match self.runs_on {
                                RunsOn::Ssh => "Folder on the other machine, like ~/app. Empty = home.",
                                RunsOn::Docker => "Folder in the container, like /app. Empty = the image's own.",
                                _ => "Linux folder, like ~/app. Empty = the space folder as seen from WSL.",
                            },
                            |ui| {
                                text(ui, &mut self.remote_dir, "~/project");
                            },
                        );
                    }
                    row(ui, "Folder", "Empty = the space folder", |ui| {
                        folder_field(ui, &mut self.cwd, space.folder.as_deref().unwrap_or("~"))
                    });
                    row(
                        ui,
                        "Account",
                        "The login this pane runs as; the first choice is its space's, else this PC's",
                        |ui| {
                            let choices = self
                                .choices
                                .get_or_insert_with(|| agentdeck_core::accounts::choices(cfg));
                            // a folder written on the pane itself wins over any account
                            let by_hand = self
                                .env
                                .iter()
                                .find(|(k, _)| is_login_var(k))
                                .map(|(_, v)| v.clone());
                            // with an account on the space, "none" on a pane means that one
                            let mut choices = choices.clone();
                            let of_space = cfg
                                .space(&self.space)
                                .and_then(|s| s.profile.as_deref())
                                .filter(|p| !p.is_empty());
                            match (of_space, choices.first().cloned()) {
                                (Some(p), Some(mut pc)) => {
                                    pc.name = PC_LOGIN.to_string();
                                    choices.insert(1, pc);
                                    choices[0].title = format!("Same as the space ({p})");
                                    choices[0].claude = None;
                                    choices[0].codex = None;
                                }
                                // without one on the space, both mean the same
                                _ if self.profile == PC_LOGIN => self.profile.clear(),
                                _ => {}
                            }
                            if account_combo(ui, "profile", &choices, &mut self.profile, by_hand) {
                                self.env.retain(|(k, _)| !is_login_var(k));
                            }
                        },
                    );
                    row(
                        ui,
                        "Console font",
                        "Font of this pane's console. Off = the font in Theme > Console.",
                        |ui| {
                            ui.horizontal(|ui| {
                                let mut own = self.font.is_some();
                                if ui.checkbox(&mut own, "own font").changed() {
                                    self.font = own.then(|| "Cascadia Mono".to_string());
                                }
                                match &mut self.font {
                                    Some(f) => {
                                        ui.add(
                                            egui::TextEdit::singleline(f)
                                                .desired_width(150.0)
                                                .hint_text("font name"),
                                        );
                                        egui::ComboBox::from_id_salt("pane-font")
                                            .selected_text("")
                                            .width(18.0)
                                            .show_glass(ui, |ui| {
                                                for s in crate::theme_editor::MONO_FONTS {
                                                    ui.pick_value(f, s.to_string(), *s);
                                                }
                                            });
                                    }
                                    None => {
                                        ui.label(RichText::new("theme font").color(theme::muted()));
                                    }
                                }
                            });
                        },
                    );
                    row(
                        ui,
                        "Console size",
                        "Font size of this pane's console. Off = the size in Theme > Console.",
                        |ui| font_size_field(ui, &mut self.font_size, "theme size"),
                    );
                    row(ui, "Color", "Tab color (default: the space color)", |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.own_color, "own color");
                            if self.own_color {
                                egui::color_picker::color_edit_button_srgba(
                                    ui,
                                    &mut self.color,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            }
                        });
                    });
                });
                kv_table(
                    ui,
                    "env",
                    Some(("Environment variables", "")),
                    &mut self.env,
                    "NAME",
                    "value",
                );
                let secrets = format!(
                    "Read from the system's secret store when the pane starts (Windows Credential Manager, the Linux keyring, the macOS Keychain); never stored here.\nAdd one with: {}",
                    agentdeck_core::secrets::store_hint("<credential>")
                );
                kv_table(
                    ui,
                    "secrets",
                    Some(("Secrets", &secrets)),
                    &mut self.secrets,
                    "ENV_NAME",
                    "credential name",
                );
            });
        }

        section(ui, "Startup", true, |ui| {
            let st = &mut self.startup;
            ui.checkbox(&mut st.autostart, "Start when its space starts");
            egui::Grid::new("pane-startup")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    row(ui, "Delay", "Wait before starting", |ui| {
                        duration(ui, &mut st.delay)
                    });
                    row(ui, "Depends on", "Start after these panes", |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                for other in space
                                    .panes
                                    .iter()
                                    .filter(|p| Some(&p.id) != self.original.as_ref())
                                {
                                    let mut on = st.depends_on.contains(&other.id);
                                    if ui.toggle_value(&mut on, other.display_name()).changed() {
                                        if on {
                                            st.depends_on.push(other.id.clone());
                                        } else {
                                            st.depends_on.retain(|x| x != &other.id);
                                        }
                                    }
                                }
                            });
                            ui.add(
                                egui::TextEdit::singleline(&mut self.other_deps)
                                    .hint_text("other spaces: space/pane, …")
                                    .desired_width(ui.available_width().max(120.0)),
                            );
                        });
                    });
                    row(ui, "Wait for", "What the dependencies must reach", |ui| {
                        ui.horizontal(|ui| {
                            ui.pick_value(&mut st.wait_for, WaitFor::Ready, "ready");
                            ui.pick_value(&mut st.wait_for, WaitFor::Started, "started");
                        });
                    });
                    row(ui, "Timeout", "Give up waiting for dependencies", |ui| {
                        duration(ui, &mut st.timeout)
                    });
                    row(ui, "Ready when", "How others know this pane is up", |ui| {
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("ready-kind")
                                .selected_text(match self.ready_kind {
                                    ReadyKind::None => "as soon as it runs",
                                    ReadyKind::Port => "port accepts connections",
                                    ReadyKind::Url => "URL answers",
                                    ReadyKind::Output => "output matches",
                                    ReadyKind::Delay => "after a delay",
                                })
                                .show_glass(ui, |ui| {
                                    ui.pick_value(
                                        &mut self.ready_kind,
                                        ReadyKind::None,
                                        "as soon as it runs",
                                    );
                                    ui.pick_value(
                                        &mut self.ready_kind,
                                        ReadyKind::Port,
                                        "port accepts connections",
                                    );
                                    ui.pick_value(
                                        &mut self.ready_kind,
                                        ReadyKind::Url,
                                        "URL answers",
                                    );
                                    ui.pick_value(
                                        &mut self.ready_kind,
                                        ReadyKind::Output,
                                        "output matches",
                                    );
                                    ui.pick_value(
                                        &mut self.ready_kind,
                                        ReadyKind::Delay,
                                        "after a delay",
                                    );
                                });
                            let hint = match self.ready_kind {
                                ReadyKind::Port => "5173",
                                ReadyKind::Url => "http://localhost:3000/health",
                                ReadyKind::Output => "listening on",
                                ReadyKind::Delay => "5s",
                                ReadyKind::None => "",
                            };
                            if self.ready_kind != ReadyKind::None {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.ready_value)
                                        .hint_text(hint)
                                        .desired_width(200.0),
                                );
                            }
                            if self.ready_kind == ReadyKind::Url {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.ready_status)
                                        .hint_text("status")
                                        .desired_width(50.0),
                                );
                            }
                        });
                    });
                    row(
                        ui,
                        "Before start",
                        "One-shot command that must succeed first (e.g. npm install)",
                        |ui| {
                            text(ui, &mut self.pre_start, "(none)");
                        },
                    );
                });
        });

        section(ui, "When it stops", false, |ui| {
            let st = &mut self.startup;
            egui::Grid::new("pane-restart")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    row(ui, "Restart", "What to do when the program exits", |ui| {
                        ui.horizontal(|ui| {
                            ui.pick_value(&mut st.restart, Restart::Never, "never");
                            ui.pick_value(&mut st.restart, Restart::OnFailure, "on failure");
                            ui.pick_value(&mut st.restart, Restart::Always, "always");
                        });
                    });
                    if st.restart != Restart::Never {
                        row(ui, "First wait", "Wait before the first restart", |ui| {
                            duration(ui, &mut st.restart_delay)
                        });
                        row(ui, "Backoff", "Multiply the wait after each crash", |ui| {
                            ui.add(
                                egui::Slider::new(&mut st.restart_backoff, 1.0..=10.0)
                                    .step_by(0.5)
                                    .suffix("×"),
                            );
                        });
                        row(ui, "Max restarts", "Give up after this many…", |ui| {
                            ui.add(egui::DragValue::new(&mut st.max_restarts).range(0..=1000));
                        });
                        row(ui, "…within", "…in this time window", |ui| {
                            duration(ui, &mut st.restart_window)
                        });
                    }
                    row(ui, "Stop with", "How AgentDeck asks it to stop", |ui| {
                        ui.horizontal(|ui| {
                            ui.pick_value(&mut st.stop_signal, StopSignal::CtrlC, "Ctrl+C");
                            ui.pick_value(&mut st.stop_signal, StopSignal::CtrlBreak, "Ctrl+Break");
                            ui.pick_value(&mut st.stop_signal, StopSignal::Kill, "kill");
                        });
                    });
                    row(ui, "Force after", "Kill if still running after", |ui| {
                        duration(ui, &mut st.stop_timeout)
                    });
                    row(ui, "Notify on", "Show a notification", |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.notify[0], "crash");
                            ui.checkbox(&mut self.notify[1], "ready");
                            ui.checkbox(&mut self.notify[2], "exit");
                        });
                    });
                });
        });

        ui.add_space(8.0);
        let mut deps_note = None;
        if let Some(orig) = &self.original {
            let d = dependents(cfg, &self.space, orig);
            if !d.is_empty() {
                deps_note = Some(format!("Used by: {}", d.join(", ")));
            }
        }
        if let Some(n) = &deps_note {
            ui.label(RichText::new(n).small().color(theme::muted()));
        }
        let (save, cancel, delete) = footer(ui, !is_new, &mut self.confirm_delete, &self.problems);
        if cancel {
            return Outcome::Close;
        }
        if delete {
            let mut c = cfg.clone();
            let id = self.original.clone().unwrap_or_default();
            c.remove_pane(&self.space, &id);
            return Outcome::Save(c, format!("deleted pane '{}/{id}'", self.space));
        }
        if save {
            self.problems.clear();
            let id = self.id.trim().to_string();
            if !is_slug(&id) {
                self.problems
                    .push("Id must be lowercase letters, digits, - or _".into());
            }
            if self.original.as_deref() != Some(id.as_str()) && space.pane(&id).is_some() {
                self.problems
                    .push(format!("A pane with id '{id}' already exists here"));
            }
            let mut c = cfg.clone();
            if let Some(orig) = self.original.clone() {
                rename_pane(&mut c, &self.space, &orig, &id);
            }
            let base = c.space(&self.space).and_then(|s| s.pane(&id)).cloned();
            match self.build(base.as_ref()) {
                Ok(p) => {
                    if !self.problems.is_empty() {
                        return Outcome::Keep;
                    }
                    if let Some(s) = c.space_mut(&self.space) {
                        match s.panes.iter_mut().find(|x| x.id == id) {
                            Some(x) if self.original.is_some() => *x = p,
                            _ => s.panes.push(p),
                        }
                    }
                    return Outcome::Save(c, format!("saved pane '{}/{id}'", self.space));
                }
                Err(e) => {
                    self.problems.extend(e);
                    return Outcome::Keep;
                }
            }
        }
        Outcome::Keep
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }
}

/// What a new pane can start from: the usual kinds (Claude Code, Codex, a terminal, a dev server,
/// an SSH machine), then the entries of Settings → The + menu.
fn start_choices(cfg: &Config) -> Vec<agentdeck_core::model::QuickItem> {
    use agentdeck_core::model::{default_quick_items, QuickItem, QuickKind};
    let mut v = default_quick_items();
    v.push(QuickItem {
        label: "Codex".into(),
        kind: QuickKind::Codex,
        ..Default::default()
    });
    v.push(QuickItem {
        label: "Dev server".into(),
        kind: QuickKind::Command,
        command: vec!["npm".into(), "run".into(), "dev".into()],
        ..Default::default()
    });
    v.extend(cfg.settings.quick_add.iter().cloned());
    v
}

pub fn join_args(a: &[String]) -> String {
    a.iter()
        .map(|x| {
            if x.is_empty() || x.contains(' ') {
                format!("\"{x}\"")
            } else {
                x.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ===================================================================== profiles

pub struct ProfilesDraft {
    rows: Vec<(String, Vec<(String, String)>)>,
    problems: Vec<String>,
}

impl ProfilesDraft {
    pub fn new(cfg: &Config) -> ProfilesDraft {
        ProfilesDraft {
            rows: cfg
                .profiles
                .iter()
                .map(|(n, vars)| {
                    (
                        n.clone(),
                        vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    )
                })
                .collect(),
            problems: vec![],
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Outcome {
        header(
            ui,
            "Profiles",
            "Named sets of environment variables, e.g. one CLAUDE_CONFIG_DIR per Claude account. Panes pick one.",
        );
        let mut remove = None;
        for (i, (name, vars)) in self.rows.iter_mut().enumerate() {
            egui::Frame::new()
                .fill(theme::card())
                .corner_radius(6.0)
                .inner_margin(crate::theme::m(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("profile-name")
                                .desired_width(200.0),
                        );
                        if crate::kit::small_button(ui, "Remove profile").clicked() {
                            remove = Some(i);
                        }
                    });
                    kv_table(ui, &format!("profile-{i}"), None, vars, "NAME", "value");
                });
            ui.add_space(6.0);
        }
        if let Some(i) = remove {
            self.rows.remove(i);
        }
        if crate::glass::action(ui, egui::Button::new("+ New profile"), None).clicked() {
            self.rows
                .push((String::new(), vec![(String::new(), String::new())]));
        }
        ui.add_space(10.0);
        let mut confirm = false;
        let (save, cancel, _) = footer(ui, false, &mut confirm, &self.problems);
        if cancel {
            return Outcome::Close;
        }
        if save {
            let mut c = cfg.clone();
            c.profiles.clear();
            for (name, vars) in &self.rows {
                let name = name.trim().to_string();
                if name.is_empty() {
                    continue;
                }
                c.profiles.insert(
                    name,
                    vars.iter()
                        .filter(|(k, _)| !k.trim().is_empty())
                        .map(|(k, v)| (k.trim().to_string(), v.clone()))
                        .collect(),
                );
            }
            return Outcome::Save(c, "saved profiles".into());
        }
        Outcome::Keep
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }
}

impl Editor {
    pub fn set_problems(&mut self, p: Vec<String>) {
        match self {
            Editor::Space(d) => d.set_problems(p),
            Editor::Pane(d) => d.set_problems(p),
            Editor::Profiles(d) => d.set_problems(p),
            Editor::Theme(d) => d.set_problems(p),
            Editor::Discover(d) => d.set_problems(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Start from" fills the form: each choice builds the pane it names.
    #[test]
    fn start_from_fills_the_form() {
        use agentdeck_core::model::{QuickItem, QuickKind};
        let cfg: Config = toml::from_str(
            r##"
            [[settings.quick_add]]
            label = "Git log"
            kind = "command"
            command = ["git", "log", "--oneline"]
            [[spaces]]
            id = "s"
            [[spaces.panes]]
            id = "terminal"
            "##,
        )
        .unwrap();
        let space = cfg.space("s").unwrap().clone();
        let names: Vec<String> = start_choices(&cfg).into_iter().map(|q| q.label).collect();
        assert_eq!(
            names,
            [
                "Claude Code",
                "Terminal",
                "SSH…",
                "Codex",
                "Dev server",
                "Git log"
            ]
        );
        let make = |q: QuickItem| {
            let mut d = PaneDraft::new_pane(&space);
            d.apply_quick(&space, &q);
            d.build(None).unwrap()
        };
        let item = |label: &str, kind| QuickItem {
            label: label.into(),
            kind,
            ..Default::default()
        };
        // a terminal: the id "terminal" is taken, so the next one is free
        let term = make(item("Terminal", QuickKind::Terminal));
        assert_eq!(term.id, "terminal-2");
        assert!(term.command.is_none() && term.agent.is_none());
        let claude = make(item("Claude Code", QuickKind::Claude));
        assert_eq!(
            claude.agent.as_ref().map(|a| a.kind),
            Some(AgentKind::Claude)
        );
        let cmd = make(QuickItem {
            command: vec!["git".into(), "log".into(), "--oneline".into()],
            ..item("Git log", QuickKind::Command)
        });
        assert_eq!(cmd.id, "git-log");
        assert_eq!(
            cmd.command.as_deref(),
            Some(&["git".to_string(), "log".into(), "--oneline".into()][..])
        );
        let ssh = make(QuickItem {
            ssh: Some("dev@box".into()),
            ..item("Box", QuickKind::Ssh)
        });
        assert_eq!(
            ssh.remote.as_ref().and_then(|r| r.ssh.as_deref()),
            Some("dev@box")
        );
        assert_eq!(ssh.id, "ssh-dev-box");
    }

    /// Opening a pane in the editor and saving without changes must not change it.
    #[test]
    fn pane_roundtrip_is_lossless() {
        let cfg: Config = toml::from_str(
            r##"
            [profiles.work]
            X = "1"
            [[spaces]]
            id = "s"
            color = "#112233"
            [[spaces.panes]]
            id = "db"
            command = ["docker", "compose", "up", "db"]
            [[spaces.panes]]
            id = "api"
            name = "API"
            kind = "server"
            command = ["npm", "run", "dev", "--", "--port", "3000"]
            cwd = "C:\\code"
            profile = "work"
            color = "#AABBCC"
            font_size = 15.5
            env = { A = "1", B = "two words" }
            env_from = { TOKEN = "secret:my-token" }
            [spaces.panes.startup]
            autostart = true
            delay = "2s"
            depends_on = ["db", "other/x"]
            ready = { url = "http://localhost:3000", status = 200 }
            restart = "on-failure"
            max_restarts = 7
            pre_start = ["npm", "install"]
            notify = ["crash"]
            [[spaces.panes]]
            id = "ai"
            kind = "agent"
            agent = { kind = "ollama-claude", model = "m:4bit", resume = "abc", flags = ["--bare", "--strict-mcp-config"], program = "C:\\o\\ollama.exe" }
            [[spaces.panes]]
            id = "sh"
        "##,
        )
        .unwrap();
        let s = cfg.space("s").unwrap();
        for p in &s.panes {
            let d = PaneDraft::edit(s, p);
            let back = d.build(Some(p)).unwrap();
            assert_eq!(&back, p, "pane {}", p.id);
        }
    }

    #[test]
    fn space_roundtrip_is_lossless() {
        let cfg: Config = toml::from_str(
            r##"
            [[spaces]]
            id = "s"
            name = "S"
            color = "#112233"
            folder = "~\\x"
            tags = ["a", "b"]
            font_size = 12
            startup = { autostart = true, order = 3, delay = "1s", when = { days = ["mon", "fri"], hours = "09:00-18:00" }, when_path_exists = "D:\\" }
        "##,
        )
        .unwrap();
        let s = cfg.space("s").unwrap();
        let back = SpaceDraft::edit(s).build(Some(s));
        assert_eq!(&back, s);
    }
}
