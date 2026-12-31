//! The "Git accounts" box: the accounts on the left, the picked one's form on the right, and
//! which spaces use it. "This PC" shows what every other space really gets, and lets each one be
//! given an account there.

use crate::chrome::Glyph;
use crate::git_ui::GitEdit;
use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::logins::{self, Change, InFolder, Login};
use agentdeck_core::model::{GitIdentity, ACCOUNT_ICONS};
use agentdeck_core::Config;
use eframe::egui::{self, RichText, Vec2};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Default)]
enum Push {
    #[default]
    Pc,
    GitHub,
    Ssh,
}

#[derive(Default, Clone)]
struct Form {
    was: Option<String>,
    name: String,
    user: String,
    email: String,
    push: Push,
    ssh_key: String,
    gh_dir: String,
    icon: String,
    spaces: BTreeSet<String>,
    had: Vec<String>,
}

#[derive(Default, PartialEq)]
enum Picked {
    #[default]
    Pc,
    Account,
    New,
}

#[derive(Default)]
pub struct Accounts {
    open: bool,
    picked: Picked,
    form: Form,
    list: Vec<Login>,
    at: Option<Instant>,
    /// What git does in each space's folder by itself (looked up off the UI thread).
    real: Arc<Mutex<HashMap<String, InFolder>>>,
    gh_user: Option<String>,
    gh_at: Option<Instant>,
}

fn text(o: &Option<String>) -> String {
    o.as_deref().unwrap_or("").trim().to_string()
}

fn some(s: &str) -> Option<String> {
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

impl Form {
    fn of(l: &Login) -> Form {
        let i = &l.identity;
        let used: Vec<String> = l.spaces.iter().map(|(s, _)| s.clone()).collect();
        Form {
            was: l.saved.then(|| l.name.clone()),
            name: l.name.clone(),
            user: text(&i.name),
            email: text(&i.email),
            push: if !text(&i.ssh_key).is_empty() {
                Push::Ssh
            } else if !text(&i.gh_config).is_empty() {
                Push::GitHub
            } else {
                Push::Pc
            },
            ssh_key: text(&i.ssh_key),
            gh_dir: text(&i.gh_config),
            icon: text(&i.icon),
            spaces: used.iter().cloned().collect(),
            had: used,
        }
    }

    fn identity(&self) -> GitIdentity {
        GitIdentity {
            icon: some(&self.icon),
            name: some(&self.user),
            email: some(&self.email),
            ssh_key: (self.push == Push::Ssh)
                .then(|| some(&self.ssh_key))
                .flatten(),
            gh_config: (self.push == Push::GitHub)
                .then(|| some(&self.gh_dir))
                .flatten(),
        }
    }

    fn change(&self) -> Change {
        Change {
            was: self.was.clone(),
            name: self.name.trim().to_string(),
            identity: self.identity(),
            spaces: self.spaces.iter().cloned().collect(),
            had: self.had.clone(),
        }
    }
}

/// The room a picture takes at the start of a line.
pub(crate) const ICON_ROOM: f32 = 24.0;

/// The picture of an account: the one chosen for it, else a person.
pub(crate) fn glyph_of(i: &GitIdentity) -> Glyph {
    i.icon
        .as_deref()
        .filter(|n| ACCOUNT_ICONS.contains(n))
        .map_or(Glyph::Person, Glyph::named)
}

/// Draw a picture in the room left at the start of `r`, level with its middle.
pub(crate) fn paint_at_start(ui: &egui::Ui, r: egui::Rect, pad: f32, g: Glyph) {
    let at = egui::pos2(r.left() + pad + 8.0, r.center().y);
    crate::chrome::paint_glyph(ui.painter(), at, 16.0, g);
}

fn icon_label(name: &str) -> &str {
    match name {
        "work" => "Work",
        "home" => "Home",
        "star" => "Star",
        "heart" => "Heart",
        _ => "Person",
    }
}

/// The pictures an account can be given, with their names.
fn icon_combo(ui: &mut egui::Ui, icon: &mut String) {
    let line = |text: &str| {
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Body.resolve(ui.style());
        job.append(
            text,
            ICON_ROOM,
            egui::TextFormat::simple(font, theme::text()),
        );
        job
    };
    let shown = if icon.is_empty() {
        "person"
    } else {
        icon.as_str()
    }
    .to_string();
    let pad = ui.spacing().button_padding.x;
    let out = egui::ComboBox::from_id_salt("git-account-icon")
        .selected_text(line(icon_label(&shown)))
        .width(160.0)
        .show_glass(ui, |ui| {
            for name in ACCOUNT_ICONS {
                let mut job = egui::text::LayoutJob::default();
                let font = egui::TextStyle::Body.resolve(ui.style());
                job.append(
                    icon_label(name),
                    ICON_ROOM,
                    egui::TextFormat::simple(font, theme::text()),
                );
                let r = ui.pick(shown == *name, job);
                paint_at_start(ui, r.rect, pad, Glyph::named(name));
                if r.clicked() {
                    *icon = name.to_string();
                }
            }
        });
    paint_at_start(ui, out.response.rect, pad, Glyph::named(&shown));
}

/// A row of the left list.
fn entry(ui: &mut egui::Ui, on: bool, title: &str, under: &str, icon: Glyph) -> bool {
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    job.append(
        title,
        ICON_ROOM,
        egui::TextFormat::simple(body, theme::text()),
    );
    job.append(
        "\n",
        0.0,
        egui::TextFormat::simple(small.clone(), theme::muted()),
    );
    job.append(
        under,
        ICON_ROOM,
        egui::TextFormat::simple(small, theme::muted()),
    );
    job.wrap.max_width = ui.available_width() - 16.0;
    job.wrap.max_rows = 2;
    let fill = if on && !theme::pal().glass.enabled {
        theme::accent().gamma_multiply(0.3)
    } else {
        egui::Color32::TRANSPARENT
    };
    let size = Vec2::new(ui.available_width(), 46.0);
    // as small as its words and then stretched: in this column they start at the left, so the
    // picture has one place in every row
    let b = egui::Button::new(job)
        .fill(fill)
        .corner_radius(8.0)
        .min_size(size);
    let row = if on {
        crate::kit::glassed(ui, true, |ui| ui.add(b))
    } else {
        ui.add(b)
    };
    paint_at_start(ui, row.rect, ui.spacing().button_padding.x, icon);
    row.clicked()
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    ui.end_row();
}

impl Accounts {
    pub fn open(&mut self) {
        self.open = true;
        self.picked = Picked::Pc;
        self.at = None;
    }

    /// Draw the box when open; what it asks to change in the config.
    pub fn show(&mut self, ctx: &egui::Context, cfg: &Config) -> Option<GitEdit> {
        if !self.open {
            return None;
        }
        if self.at.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.at = Some(Instant::now());
            self.list = logins::all(cfg);
            let folders: Vec<(String, PathBuf)> = cfg
                .spaces
                .iter()
                .filter_map(|s| {
                    let f = s.folder.as_deref()?;
                    Some((s.id.clone(), PathBuf::from(agentdeck_core::util::expand(f))))
                })
                .collect();
            let (out, ctx2) = (self.real.clone(), ctx.clone());
            std::thread::spawn(move || {
                let all = folders
                    .into_iter()
                    .map(|(id, f)| (id, logins::in_folder(&f)))
                    .collect();
                if let Ok(mut o) = out.lock() {
                    *o = all;
                }
                ctx2.request_repaint();
            });
        }
        // a GitHub sign-in going on: who is signed in now
        if self.picked != Picked::Pc && self.form.push == Push::GitHub {
            if self
                .gh_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
            {
                self.gh_at = Some(Instant::now());
                let d = agentdeck_core::util::expand(&self.form.gh_dir);
                self.gh_user = some(&self.form.gh_dir)
                    .and_then(|_| agentdeck_core::accounts::gh_login(&PathBuf::from(d)));
            }
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let mut edit = None;
        let mut close = false;
        let height = (ctx.content_rect().height() - 200.0).clamp(260.0, 520.0);
        let resp = egui::Modal::new(egui::Id::unique("git-accounts"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(720.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Git accounts").size(theme::fs(18.0)).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(210.0, height),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| self.accounts(ui),
                    );
                    ui.separator();
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), height),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("git-account-form")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_max_width(ui.available_width() - 8.0);
                                    edit = if self.picked == Picked::Pc {
                                        self.this_pc(ui, cfg)
                                    } else {
                                        self.editor(ui, cfg)
                                    };
                                });
                        },
                    );
                });
            });
        if close || resp.should_close() {
            self.open = false;
        }
        if edit.is_some() {
            self.at = None;
        }
        edit
    }

    fn accounts(&mut self, ui: &mut egui::Ui) {
        if entry(
            ui,
            self.picked == Picked::Pc,
            "This PC",
            "what spaces use by default",
            Glyph::Git,
        ) {
            self.picked = Picked::Pc;
        }
        for l in self.list.clone() {
            let on = self.picked == Picked::Account && self.form.name == l.name;
            let icon = glyph_of(&l.identity);
            if entry(ui, on, &l.name, &text(&l.identity.email), icon) {
                self.picked = Picked::Account;
                self.form = Form::of(&l);
                self.gh_at = None;
            }
        }
        ui.add_space(6.0);
        if crate::kit::small_button(ui, "+ New account").clicked() {
            self.picked = Picked::New;
            self.form = Form::default();
            self.gh_at = None;
        }
    }

    /// Every space, what it commits and pushes as, and a box to give it another account.
    fn this_pc(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Option<GitEdit> {
        let mut edit = None;
        let real = self.real.lock().map(|r| r.clone()).unwrap_or_default();
        ui.label(
            RichText::new("Pick the account of each space. \"This PC\" leaves it to git's own settings for that folder.")
                .small()
                .color(theme::muted()),
        );
        ui.add_space(6.0);
        for s in &cfg.spaces {
            let own = s.git_identity.as_ref().filter(|i| !i.is_empty());
            let current = own.and_then(|i| self.list.iter().find(|l| logins::same(&l.identity, i)));
            let pc = real.get(&s.id).cloned().unwrap_or_default();
            crate::kit::card()
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // the box first: a long name gets the room that is left
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::ComboBox::from_id_salt(("git-space", &s.id))
                                .selected_text(current.map_or("This PC", |l| l.name.as_str()))
                                .width(150.0)
                                .show_glass(ui, |ui| {
                                    if ui.pick(own.is_none(), "This PC").clicked() {
                                        edit = Some(GitEdit::SetSpace(s.id.clone(), None));
                                    }
                                    for l in &self.list {
                                        let on = current.is_some_and(|c| c.name == l.name);
                                        if ui.pick(on, &l.name).clicked() {
                                            edit = Some(GitEdit::SetSpace(
                                                s.id.clone(),
                                                Some(l.identity.clone()),
                                            ));
                                        }
                                    }
                                });
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(s.display_name()).strong())
                                            .truncate(),
                                    );
                                },
                            );
                        });
                    });
                    let email = own
                        .and_then(|i| some(&text(&i.email)))
                        .or(pc.email.clone())
                        .unwrap_or_else(|| "no email set".into());
                    let push = match own {
                        Some(i) if !text(&i.ssh_key).is_empty() => "SSH key".to_string(),
                        Some(i) if !text(&i.gh_config).is_empty() => {
                            logins::gh_user(i).unwrap_or_else(|| "not signed in".into())
                        }
                        _ => pc.push.clone().unwrap_or_else(|| "saved login".into()),
                    };
                    let line = if own.is_none() && !pc.repo {
                        "not a repository itself: each project in it uses its folder's git settings"
                            .to_string()
                    } else {
                        format!("{email}  ·  pushes as {push}")
                    };
                    ui.label(RichText::new(line).small().color(theme::muted()));
                });
        }
        edit
    }

    /// The form of one account.
    fn editor(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Option<GitEdit> {
        let f = &mut self.form;
        egui::Grid::new("git-account")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .min_col_width(90.0)
            .show(ui, |ui| {
                field(ui, "Account", &mut f.name, "personal, work…");
                ui.label("Icon");
                icon_combo(ui, &mut f.icon);
                ui.end_row();
                field(ui, "Name", &mut f.user, "Your Name (on commits)");
                field(ui, "Email", &mut f.email, "you@example.com (on commits)");
                ui.label("Pushes with");
                crate::kit::segmented(
                    ui,
                    &mut f.push,
                    &[
                        (Push::Pc, "This PC's"),
                        (Push::GitHub, "GitHub"),
                        (Push::Ssh, "SSH key"),
                    ],
                );
                ui.end_row();
                match f.push {
                    Push::Ssh => field(ui, "Key file", &mut f.ssh_key, "~\\.ssh\\id_ed25519"),
                    Push::GitHub => {
                        ui.label("GitHub");
                        ui.horizontal_wrapped(|ui| {
                            let can = !f.name.trim().is_empty();
                            if crate::kit::button_enabled(ui, can, egui::Button::new("Sign in…"))
                                .on_hover_text("Opens a terminal with `gh auth login` for this account; you sign in there")
                                .on_disabled_hover_text("Give the account a name first")
                                .clicked()
                            {
                                if f.gh_dir.is_empty() {
                                    f.gh_dir = logins::new_gh_dir(&f.name);
                                }
                                let _ = logins::open_gh_login(&f.gh_dir);
                                self.gh_at = None;
                            }
                            match &self.gh_user {
                                Some(u) => ui.label(
                                    RichText::new(format!("signed in as {u}"))
                                        .color(theme::running()),
                                ),
                                None => ui.label(
                                    RichText::new("not signed in").color(theme::muted()),
                                ),
                            };
                        });
                        ui.end_row();
                    }
                    Push::Pc => {}
                }
            });
        ui.add_space(10.0);
        ui.label(RichText::new("Spaces that use it").strong());
        for s in &cfg.spaces {
            let mut on = f.spaces.contains(&s.id);
            if ui.checkbox(&mut on, s.display_name()).changed() {
                if on {
                    f.spaces.insert(s.id.clone());
                } else {
                    f.spaces.remove(&s.id);
                }
            }
        }
        ui.add_space(10.0);
        let name = f.name.trim();
        let taken = f.was.as_deref() != Some(name) && cfg.git_logins.contains_key(name);
        let ready = !name.is_empty()
            && !taken
            && !f.identity().is_empty()
            && match f.push {
                Push::Pc => true,
                Push::GitHub => !f.gh_dir.is_empty(),
                Push::Ssh => !f.ssh_key.trim().is_empty(),
            };
        let mut edit = None;
        let mut deleted = false;
        ui.horizontal(|ui| {
            if crate::kit::button_enabled(
                ui,
                ready,
                egui::Button::new(RichText::new("Save").strong()),
            )
            .on_disabled_hover_text(if taken {
                "Another account has that name"
            } else {
                "It needs a name, and a name or email for commits"
            })
            .clicked()
            {
                edit = Some(GitEdit::Account(f.change()));
                f.was = Some(f.name.trim().to_string());
                f.had = f.spaces.iter().cloned().collect();
            }
            if self.picked == Picked::Account
                && crate::kit::small_button(ui, "Delete")
                    .on_hover_text("Forget it: its spaces go back to this PC's own")
                    .clicked()
            {
                edit = Some(GitEdit::DeleteAccount(f.change()));
                deleted = true;
            }
        });
        if deleted {
            self.picked = Picked::Pc;
        } else if edit.is_some() {
            self.picked = Picked::Account;
        }
        edit
    }
}
