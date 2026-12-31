//! The bottom bar: the tab in front, the space's git, what needs you, spending and the PC.

use super::*;

impl App {
    /// What each agent console has used, as the bar's spending list has it.
    pub(crate) fn usage_report(&self) -> serde_json::Value {
        let today = usage::today_utc();
        let claude = self
            .claude_watch
            .iter()
            .filter_map(|(t, w)| w.usage(&today).map(|u| (t, u)));
        let codex = self
            .codex_watch
            .iter()
            .filter_map(|(t, w)| w.usage().map(|u| (t, u)));
        let consoles: Vec<serde_json::Value> = claude
            .chain(codex)
            .map(|(t, u)| {
                serde_json::json!({
                    "pane": t, "model": u.model, "local": u.local,
                    "tokens": u.tokens, "context": u.context, "context_window": u.window,
                    "dollars_estimate": u.cost,
                    "today_tokens": u.today_tokens, "today_dollars_estimate": u.today,
                    "plan_limits": u.plan.iter().map(|l| serde_json::json!({
                        "span": l.span, "used_percent": l.used, "resets_at": l.resets,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        serde_json::json!(consoles)
    }

    /// Move `step` tabs along the selected space's tab bar (Overview, then its open consoles
    /// in pane order), wrapping around.
    /// The bar under the consoles. Left: the tab in front (what it is, its model and state;
    /// for an agent its context, tokens and cost). Right: the space's git, how many consoles
    /// run or need you, today's spending, this PC's CPU and memory.
    pub(crate) fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        // what to measure: each console's supervisor (its programs are under it)
        self.sysstats.watch(
            self.running
                .iter()
                .map(|(t, l)| (t.clone(), l.supervisor_pid))
                .collect(),
        );
        let stats = self.sysstats.get();
        let today = usage::today_utc();
        let spend: Vec<(String, usage::Summary)> = self
            .claude_watch
            .iter()
            .filter_map(|(t, w)| w.usage(&today).map(|u| (t.clone(), u)))
            .chain(
                self.codex_watch
                    .iter()
                    .filter_map(|(t, w)| w.usage().map(|u| (t.clone(), u))),
            )
            .collect();
        let today_total: f64 = spend.iter().map(|(_, u)| u.today).sum();
        let today_tokens: u64 = spend.iter().map(|(_, u)| u.today_tokens).sum();
        let parts = self.cfg.settings.bar.clone();
        let dollars = parts.dollars;
        let sid = self.selected.clone();
        let tab = sid
            .as_ref()
            .and_then(|s| self.tabs.get(s).cloned().flatten());
        let acct = sid.as_deref().and_then(|s| {
            let pane = tab
                .as_deref()
                .and_then(|t| t.split_once('/').map(|(_, p)| p.to_string()));
            self.account_of(s, pane.as_deref())
        });
        // a waiting restart is never one of the things left out
        let pending = tab.as_deref().is_some_and(|t| self.account_pending(t));
        let small = |t: String| RichText::new(t).size(theme::fs(12.5)).color(theme::muted());
        let strong = |t: String| RichText::new(t).size(theme::fs(12.5)).color(theme::text());
        let pane_of = |t: &str| self.cfg.pane_at(t).cloned();
        let agent_front = tab
            .as_ref()
            .is_some_and(|t| spend.iter().any(|(k, _)| k == t));
        // the spending list the cost chip shows on hover, costliest first
        let mut spend_rows: Vec<SpendRow> = spend
            .iter()
            .map(|(t, u)| {
                let pane = pane_of(t);
                let space = self
                    .cfg
                    .space_of(t)
                    .map(|s| s.display_name().to_string())
                    .unwrap_or_default();
                let name = pane
                    .as_ref()
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                let (cost, free) = match (u.local, u.cost) {
                    (true, _) => ("free".to_string(), true),
                    (false, Some(c)) if dollars => (usage::dollars(c), false),
                    _ if !u.plan.is_empty() => (plan_text(&u.plan), false),
                    _ => (format!("{} tokens", usage::tokens(u.today_tokens)), false),
                };
                SpendRow {
                    glyph: pane
                        .as_ref()
                        .map(chrome::Glyph::mark)
                        .unwrap_or(chrome::Glyph::Claude),
                    name: format!("{space} › {name}"),
                    model: u.model.clone(),
                    tokens: usage::tokens(u.tokens),
                    cost,
                    free,
                    sort: u.cost.unwrap_or(0.0),
                }
            })
            .collect();
        spend_rows.sort_by(|a, b| {
            b.sort
                .partial_cmp(&a.sort)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let today_text = if dollars {
            usage::dollars(today_total)
        } else {
            format!("{} tokens", usage::tokens(today_tokens))
        };
        // the Context meter's place and the tab's plan limits, for the card above it
        // the meter was clicked: (what it showed, what comes next)
        let mut meter_click: Option<(String, String)> = None;
        let mut chip_click: Option<(String, String)> = None;
        // the bar is lower than a normal button: its chips are no taller than it
        let room = (theme::fs(12.5) + 10.0).round();
        ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.min(room);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            // the right side first: the left side gets the room that is left, never more
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                // beside a side panel the bar is narrow: the PC's load goes first, then the
                // branch is cut
                // What goes first when it all doesn't fit: the account, then the price chip,
                // then the PC's load.
                let load_text = format!(
                    "CPU {:.0}% · RAM {:.1}/{:.1} GB",
                    stats.cpu,
                    stats.mem_used as f64 / GIB,
                    stats.mem_total as f64 / GIB
                );
                let width =
                    |t: &str| text_width(ui, t, egui::FontId::proportional(theme::fs(12.5)));
                let front = tab.as_ref().filter(|t| !self.web.has(t));
                let used = front.and_then(|t| spend.iter().find(|(k, _)| k == t));
                // the left side without its price chip
                let left = match (front, used) {
                    (Some(t), used) => {
                        let name = pane_of(t)
                            .map(|p| p.display_name().to_string())
                            .unwrap_or_else(|| tab_fallback(t));
                        let more = used.map_or_else(
                            || width("| CPU 00% · 000 MB"),
                            // the model and the meter
                            |(_, u)| {
                                width(&u.model) + width("|") + width("Week 100%") + 76.0 + 30.0
                            },
                        );
                        f32::from(theme::m(14.0)) + 46.0 + width(&name) + width("quiet 10s") + more
                    }
                    (None, _) if tab.is_some() => 300.0,
                    (None, _) => 360.0,
                };
                let price = used.map_or(0.0, |(_, u)| {
                    let chips = cost_items(u, dollars, today_total, today_tokens);
                    let texts: Vec<&str> = chips.iter().map(|(_, t)| t.as_str()).collect();
                    cost_chip_width(ui, &texts) + 30.0 // and the separator
                });
                let git = sid
                    .as_ref()
                    .filter(|_| parts.git)
                    .and_then(|s| self.tasks.working(s))
                    .map_or(0.0, |(branch, c)| {
                        let changes = if c.files > 0 {
                            width(&format!("{} changed +{} −{}", c.files, c.added, c.removed))
                                + 36.0
                        } else {
                            0.0
                        };
                        width(&branch) + changes + 12.0
                    });
                let account = acct.as_ref().map_or(0.0, |(l, _)| {
                    let font = egui::TextStyle::Small.resolve(ui.style());
                    text_width(ui, &account_text(l), font) + 26.0
                });
                let loaded = stats.mem_total > 0 && parts.load;
                let load = if loaded {
                    width(&load_text) + 12.0
                } else {
                    0.0
                };
                let free = ui.available_width() - 8.0;
                let show_load = loaded && free >= left + git + load;
                let show_price = free >= left + git + load + price;
                let show_account = pending || free >= left + git + load + price + account;
                if show_load {
                    ui.label(small(load_text)).on_hover_ui(|ui| {
                        sysstats::sparkline(ui, &stats.history, stats.mem_total, "This PC");
                    });
                }
                // with an agent in front, today's total is in its cost chip
                if agent_front {
                } else if parts.today && dollars && today_total > 0.0 {
                    ui.label(strong(format!("Today {}", usage::dollars(today_total))))
                        .on_hover_text("What the agents cost today (estimated from list prices)");
                } else if parts.today && today_tokens > 0 {
                    ui.label(strong(format!(
                        "Today {} tokens",
                        usage::tokens(today_tokens)
                    )))
                    .on_hover_text("Tokens the agents used today");
                }
                if let Some((branch, c)) = sid
                    .as_ref()
                    .filter(|_| parts.git)
                    .and_then(|s| self.tasks.working(s))
                {
                    if c.files > 0 {
                        // right to left: the removed count first
                        if c.removed > 0 {
                            ui.label(
                                RichText::new(format!("−{}", c.removed))
                                    .size(theme::fs(12.5))
                                    .color(theme::failed()),
                            );
                        }
                        if c.added > 0 {
                            ui.label(
                                RichText::new(format!("+{}", c.added))
                                    .size(theme::fs(12.5))
                                    .color(theme::running()),
                            );
                        }
                        ui.label(small(format!("{} changed", c.files)));
                    }
                    let room = (ui.available_width() - 220.0).max(60.0);
                    ui.scope(|ui| {
                        ui.set_max_width(room);
                        ui.add(
                            egui::Label::new(
                                RichText::new(branch)
                                    .size(theme::fs(12.5))
                                    .color(theme::accent()),
                            )
                            .truncate(),
                        );
                    });
                }
                if let Some((l, _)) = acct.as_ref().filter(|_| show_account) {
                    account_chip(ui, l);
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let room = ui.max_rect().intersect(ui.clip_rect());
                    ui.set_clip_rect(room);
                    ui.add_space(f32::from(theme::m(14.0)));
                    match &tab {
                        // a browser tab: the page's title and address
                        Some(t) if self.web.has(t) => {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            chrome::paint_glyph(ui.painter(), r.center(), 15.0, chrome::Glyph::Web);
                            if let Some(w) = self.web.tabs.get(t) {
                                fit_label(ui, strong(w.label()));
                                fit_label(ui, small(w.url.clone()));
                            }
                        }
                        Some(t) => {
                            let pane = pane_of(t);
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            chrome::paint_glyph(
                                ui.painter(),
                                r.center(),
                                15.0,
                                pane.as_ref()
                                    .map(chrome::Glyph::mark)
                                    .unwrap_or(chrome::Glyph::Shell),
                            );
                            let name = pane
                                .as_ref()
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| tab_fallback(t));
                            fit_label(ui, strong(name));
                            let u = spend.iter().find(|(k, _)| k == t).map(|(_, u)| u.clone());
                            // room kept for the price chip: the model and the state go first
                            let keep = u
                                .as_ref()
                                .filter(|_| show_price)
                                .map(|u| {
                                    let chips = cost_items(u, dollars, today_total, today_tokens);
                                    let texts: Vec<&str> =
                                        chips.iter().map(|(_, t)| t.as_str()).collect();
                                    cost_chip_width(ui, &texts) + 20.0 // and the separator
                                })
                                .unwrap_or(0.0);
                            if let Some(u) = &u {
                                if ui.available_width() > keep + 160.0 {
                                    fit_label(ui, small(u.model.clone()));
                                }
                            }
                            let sess = self.sessions.get(t);
                            let (word, col) = if self.attention.contains_key(t) {
                                ("needs you".to_string(), theme::waiting())
                            } else if self.link_down.contains(t) {
                                ("reconnecting".to_string(), theme::waiting())
                            } else if sess.is_some_and(|s| !s.exited())
                                && self.crash_seen.contains(t)
                            {
                                ("stopped with an error".to_string(), theme::failed())
                            } else if sess.is_some_and(|s| s.exited()) {
                                ("ended".to_string(), theme::muted())
                            } else {
                                match self.work.get(t) {
                                    Some(Work::Busy) => ("working".to_string(), theme::waiting()),
                                    Some(Work::Done(_)) => ("done".to_string(), theme::running()),
                                    None => match sess.map(|s| s.activity.idle_for()) {
                                        Some(q) if q >= Duration::from_secs(2) => {
                                            (format!("quiet {}", short_age(q)), theme::muted())
                                        }
                                        Some(_) => ("printing".to_string(), theme::running()),
                                        None => (String::new(), theme::muted()),
                                    },
                                }
                            };
                            if !word.is_empty() && ui.available_width() > keep + 80.0 {
                                fit_label(ui, RichText::new(word).size(theme::fs(12.5)).color(col));
                            }
                            if let Some(u) = u.as_ref().filter(|_| ui.available_width() >= keep) {
                                if show_price {
                                    fit_label(ui, RichText::new("|").color(theme::hover()));
                                }
                                // most useful first: what doesn't fit is left out from the end
                                // this session or today, a click rolls to the other; hover lists
                                // every agent
                                let chips = cost_items(u, dollars, today_total, today_tokens);
                                let cur = chips
                                    .iter()
                                    .position(|(k, _)| *k == parts.cost)
                                    .unwrap_or(0);
                                let from = self.chip_roll.as_ref().and_then(|(k, at)| {
                                    let t = at.elapsed().as_secs_f32() / METER_ROLL;
                                    (t < 1.0)
                                        .then(|| chips.iter().find(|(c, _)| c == k))
                                        .flatten()
                                        .map(|(_, text)| (text.as_str(), t))
                                });
                                let texts: Vec<&str> =
                                    chips.iter().map(|(_, t)| t.as_str()).collect();
                                let r = show_price
                                    .then(|| cost_chip(ui, &chips[cur].1, from, &texts))
                                    .flatten();
                                if r.as_ref().is_some_and(|r| r.clicked()) && chips.len() > 1 {
                                    chip_click = Some((
                                        chips[cur].0.to_string(),
                                        chips[(cur + 1) % chips.len()].0.to_string(),
                                    ));
                                }
                                if let Some(r) = r {
                                    r.on_hover_ui(|ui| {
                                        spending_card(ui, &spend_rows, &today_text, dollars)
                                    });
                                }
                                let mut price: Vec<(&str, String)> = match u.cost {
                                    Some(c) if dollars && !u.local => vec![
                                        ("This session", usage::dollars(c)),
                                        ("Today, all agents", usage::dollars(today_total)),
                                    ],
                                    _ => vec![
                                        (
                                            "This session",
                                            format!("{} tokens", usage::tokens(u.tokens)),
                                        ),
                                        (
                                            "Today, all agents",
                                            format!("{} tokens", usage::tokens(today_tokens)),
                                        ),
                                    ],
                                };
                                // the tokens are in the meter's card, not on the bar
                                // (with dollars off the rows below are tokens already)
                                if parts.tokens && dollars && u.cost.is_some() && !u.local {
                                    price.insert(
                                        0,
                                        (
                                            "Tokens this session",
                                            format!(
                                                "{} · {:.0}% cached",
                                                usage::tokens(u.tokens),
                                                u.cached * 100.0
                                            ),
                                        ),
                                    );
                                }
                                // one meter: the plan's 5-hour window, its week, or the context;
                                // a click rolls it to the next, hovering shows them all
                                if (parts.context || parts.plan) && ui.available_width() > 150.0 {
                                    let items = meter_items(u, parts.context, parts.plan);
                                    if !items.is_empty() {
                                        let cur = items
                                            .iter()
                                            .position(|i| i.key == parts.meter)
                                            .unwrap_or(0);
                                        let from = self.meter_roll.as_ref().and_then(|(k, at)| {
                                            let t = at.elapsed().as_secs_f32() / METER_ROLL;
                                            (t < 1.0)
                                                .then(|| items.iter().find(|i| &i.key == k))
                                                .flatten()
                                                .map(|i| (i, t))
                                        });
                                        fit_label(ui, RichText::new("|").color(theme::hover()));
                                        let r = meter_widget(ui, &items[cur], from);
                                        if r.clicked() && items.len() > 1 {
                                            meter_click = Some((
                                                items[cur].key.clone(),
                                                items[(cur + 1) % items.len()].key.clone(),
                                            ));
                                        }
                                        r.on_hover_ui(|ui| meter_card(ui, &items, &price));
                                    }
                                }
                            } else if let Some((cpu, mem)) = stats.per.get(t).filter(|_| parts.load)
                            {
                                let load = format!("CPU {:.0}% · {}", cpu, sysstats::bytes(*mem));
                                // no separator with nothing after it
                                let font = egui::FontId::proportional(theme::fs(12.5));
                                let need = text_width(ui, &load, font) + 30.0;
                                let r = (need <= ui.available_width()).then(|| {
                                    ui.label(RichText::new("|").color(theme::hover()));
                                    ui.label(small(load))
                                });
                                let h = stats.per_history.get(t).cloned().unwrap_or_default();
                                if let Some(r) = r {
                                    r.on_hover_ui(|ui| {
                                        sysstats::sparkline(ui, &h, 0, "This console's programs");
                                    });
                                }
                            }
                        }
                        None => {
                            if let Some(s) = sid.as_ref().and_then(|s| self.cfg.space(s)) {
                                fit_label(ui, strong(s.display_name().to_string()));
                                let prefix = format!("{}/", s.id);
                                // as the sidebar counts them: a launcher that only waits
                                // isn't running anything
                                let live = self
                                    .running
                                    .iter()
                                    .filter(|(k, l)| {
                                        k.starts_with(&prefix) && l.state == State::Running
                                    })
                                    .count();
                                fit_label(
                                    ui,
                                    small(format!(
                                        "{} {} · {live} running",
                                        s.panes.len(),
                                        if s.panes.len() == 1 { "pane" } else { "panes" }
                                    )),
                                );
                                let mine = spend.iter().filter(|(k, _)| k.starts_with(&prefix));
                                let (cost, toks): (f64, u64) = mine
                                    .fold((0.0, 0), |(c, n), (_, u)| {
                                        (c + u.today, n + u.today_tokens)
                                    });
                                // the right side says what all agents used today: this
                                // space's share is news only when other spaces used some too
                                let shared = if dollars && cost > 0.0 {
                                    (today_total - cost >= 0.005).then(|| usage::dollars(cost))
                                } else {
                                    (toks > 0 && today_tokens > toks)
                                        .then(|| format!("{} tokens", usage::tokens(toks)))
                                };
                                if let Some(share) = shared.filter(|_| parts.today) {
                                    fit_label(ui, small(format!("agents today {share}")));
                                }
                            }
                        }
                    }
                });
            });
        });
        if let Some((from, next)) = chip_click {
            self.chip_roll = Some((from, Instant::now()));
            self.edit(|c| c.settings.bar.cost = next);
        }
        if self
            .chip_roll
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < METER_ROLL)
        {
            ui.ctx().request_repaint();
        }
        if let Some((from, next)) = meter_click {
            self.meter_roll = Some((from, Instant::now()));
            self.edit(|c| c.settings.bar.meter = next);
        }
        if self
            .meter_roll
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < METER_ROLL)
        {
            ui.ctx().request_repaint();
        }
    }
}

/// The agent meter: a name, a bar and a percentage. `from`: the value it is rolling away
/// from and how far along (0..1); the old one goes up and out, the new one comes up from
/// below.
fn meter_widget(
    ui: &mut egui::Ui,
    item: &MeterItem,
    from: Option<(&MeterItem, f32)>,
) -> egui::Response {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let width = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_string(), font.clone(), theme::text())
            .size()
            .x
    };
    // as wide as its name (while rolling, the wider of the two): no gap before a short one
    let name_w = from
        .map_or(0.0, |(o, _)| width(o.short))
        .max(width(item.short));
    let pct_w = width("100%");
    let h = ui.spacing().interact_size.y;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(name_w + 6.0 + 64.0 + 6.0 + pct_w, h),
        Sense::click(),
    );
    let p = ui.painter_at(rect);
    let draw = |it: &MeterItem, dy: f32, alpha: f32| {
        let r = rect.translate(Vec2::new(0.0, dy));
        let c = r.center().y;
        // next to its bar whatever its length
        p.text(
            egui::pos2(r.left() + name_w, c),
            egui::Align2::RIGHT_CENTER,
            it.short,
            font.clone(),
            theme::muted().gamma_multiply(alpha),
        );
        let bar = egui::Rect::from_min_size(
            egui::pos2(r.left() + name_w + 6.0, c - 3.0),
            Vec2::new(64.0, 6.0),
        );
        p.rect_filled(bar, 3.0, theme::hover().gamma_multiply(alpha));
        let mut fill = bar;
        fill.set_width(bar.width() * it.share);
        p.rect_filled(fill, 3.0, meter_color(it.share).gamma_multiply(alpha));
        p.text(
            egui::pos2(bar.right() + 6.0, c),
            egui::Align2::LEFT_CENTER,
            format!("{:.0}%", it.share * 100.0),
            font.clone(),
            theme::text().gamma_multiply(alpha),
        );
    };
    match from {
        Some((old, t)) => {
            let e = 1.0 - (1.0 - t).powi(3);
            draw(old, -e * h, 1.0 - e);
            draw(item, (1.0 - e) * h, e);
        }
        None => draw(item, 0.0, 1.0),
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What hovering the agent meter shows (like the CPU history): the plan's 5-hour window,
/// its week and the context, as bars, with when each limit starts over.
fn meter_card(ui: &mut egui::Ui, items: &[MeterItem], price: &[(&str, String)]) {
    let muted = |s: String| RichText::new(s).small().color(theme::muted());
    ui.label(muted("Plan and context".into()));
    let now_used = |it: &MeterItem| {
        // "used": Codex's own /status shows what is left, which reads like the opposite
        RichText::new(format!("{}  {:.0}% used", it.name, it.share * 100.0))
            .color(meter_color(it.share))
    };
    for it in items {
        ui.add_space(4.0);
        ui.label(now_used(it));
        let (bar, _) = ui.allocate_exact_size(Vec2::new(220.0, 6.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 3.0, theme::card());
        let mut fill = bar;
        fill.set_width(bar.width() * it.share);
        p.rect_filled(fill, 3.0, meter_color(it.share));
        if !it.detail.is_empty() {
            ui.label(muted(it.detail.clone()));
        }
    }
    if !items.iter().any(|i| i.key != "context") {
        ui.add_space(4.0);
        ui.label(muted(
            "No plan numbers yet: Claude sends them after its first\nreply (Pro and Max plans), Codex too. Still none after\na reply? The tab may have started before AgentDeck\nasked for them (v0.1.45): Restart it, it goes on with\nthe same conversation."
                .into(),
        ));
    }
    if !price.is_empty() {
        ui.separator();
        for (k, v) in price {
            ui.horizontal(|ui| {
                ui.label(muted((*k).into()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(v).color(theme::text()));
                });
            });
        }
    }
    ui.add_space(4.0);
    ui.label(muted("Click to show the next one".into()));
    // keep the countdown moving
    ui.ctx().request_repaint_after(Duration::from_secs(30));
}

/// What hovering the cost chip shows (like the CPU history): every agent console with its
/// model, tokens and cost, and today's total.
fn spending_card(ui: &mut egui::Ui, rows: &[SpendRow], today: &str, dollars: bool) {
    let muted = |s: &str| RichText::new(s).small().color(theme::muted());
    ui.label(muted(if dollars {
        "Spending (estimated from list prices)"
    } else {
        "Spending"
    }));
    ui.add_space(4.0);
    if rows.is_empty() {
        ui.label(muted("No agent sessions yet."));
    }
    egui::Grid::new("spending")
        .num_columns(5)
        // (the icon's column is as narrow as the icon)
        .min_col_width(0.0)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for r in rows {
                let (g, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                chrome::paint_glyph(ui.painter(), g.center(), 13.0, r.glyph);
                ui.label(RichText::new(&r.name).color(theme::text()));
                ui.label(muted(&r.model));
                ui.label(muted(&r.tokens));
                ui.label(if r.free {
                    RichText::new(&r.cost).color(theme::running())
                } else {
                    RichText::new(&r.cost).color(theme::text())
                });
                ui.end_row();
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(muted("Today, these sessions"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(today).strong().color(theme::text()));
        });
    });
    if dollars {
        ui.label(muted(
            "On a subscription there is nothing to pay per token: dollars\nshow what the same work would cost on the API.",
        ));
    }
}

/// The cost chip: its text on a card, rolling up to the next text like the agent meter.
/// `texts`: everything it can show (it is as wide as the widest, so it doesn't jump).
fn cost_chip(
    ui: &mut egui::Ui,
    text: &str,
    from: Option<(&str, f32)>,
    texts: &[&str],
) -> Option<egui::Response> {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let w = cost_chip_width(ui, texts) - ui.spacing().button_padding.x * 2.0;
    let pad = ui.spacing().button_padding;
    let h = ui.spacing().interact_size.y;
    // no room for the whole chip: none of it (half a price reads wrong)
    if w + pad.x * 2.0 > ui.available_width() {
        return None;
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w + pad.x * 2.0, h), Sense::click());
    glass::control(ui, rect, &resp, 6.0, theme::card());
    let p = ui.painter_at(rect);
    let draw = |t: &str, dy: f32, alpha: f32| {
        p.text(
            rect.center() + Vec2::new(0.0, dy),
            egui::Align2::CENTER_CENTER,
            t,
            font.clone(),
            theme::text().gamma_multiply(alpha),
        );
    };
    match from {
        Some((old, t)) => {
            let e = 1.0 - (1.0 - t).powi(3);
            draw(old, -e * h, 1.0 - e);
            draw(text, (1.0 - e) * h, e);
        }
        None => draw(text, 0.0, 1.0),
    }
    Some(resp.on_hover_cursor(egui::CursorIcon::PointingHand))
}

/// The values the meter can show for a tab, in the order a click goes through them.
fn meter_items(u: &usage::Summary, context: bool, plan: bool) -> Vec<MeterItem> {
    let now = usage::now_secs();
    let mut v = Vec::new();
    if plan {
        for l in u.plan.iter().filter(|l| !l.stale(now)) {
            let (short, name) = match l.span.as_str() {
                "5h" => ("5h", "5-hour window"),
                "week" => ("Week", "Week"),
                _ => continue,
            };
            v.push(MeterItem {
                key: l.span.clone(),
                short,
                name,
                share: (l.used / 100.0).clamp(0.0, 1.0),
                detail: l
                    .resets
                    .map(|r| format!("resets in {}", usage::until(r, now)))
                    .unwrap_or_default(),
            });
        }
    }
    if context && u.window > 0 {
        v.push(MeterItem {
            key: "context".into(),
            short: "Context",
            name: "Context",
            share: (u.context as f32 / u.window as f32).clamp(0.0, 1.0),
            detail: format!(
                "{} of {} tokens in the model's mind",
                usage::tokens(u.context),
                usage::tokens(u.window)
            ),
        });
    }
    v
}

/// What the cost chip can show, in the order a click goes through them: ("session" |
/// "today", its text). A local model is free: one value only.
fn cost_items(
    u: &usage::Summary,
    dollars: bool,
    today_total: f64,
    today_tokens: u64,
) -> Vec<(&'static str, String)> {
    match u.cost {
        _ if u.local => vec![("session", "local model · free".into())],
        Some(c) if dollars => vec![
            ("session", format!("{} this session", usage::dollars(c))),
            ("today", format!("{} today", usage::dollars(today_total))),
        ],
        _ => vec![
            (
                "session",
                format!("{} tokens this session", usage::tokens(u.tokens)),
            ),
            (
                "today",
                format!("{} tokens today", usage::tokens(today_tokens)),
            ),
        ],
    }
}

/// How wide the cost chip is: as wide as the longest text it rolls through.
fn cost_chip_width(ui: &egui::Ui, texts: &[&str]) -> f32 {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let w = texts
        .iter()
        .map(|t| {
            ui.painter()
                .layout_no_wrap(t.to_string(), font.clone(), theme::text())
                .size()
                .x
        })
        .fold(0.0, f32::max);
    w + ui.spacing().button_padding.x * 2.0
}

/// How wide `t` is drawn in `font`.
fn text_width(ui: &egui::Ui, t: &str, font: egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(t.to_string(), font, theme::text())
        .size()
        .x
}

/// Blue, amber past 60 %, red past 85 %.
fn meter_color(share: f32) -> egui::Color32 {
    if share > 0.85 {
        theme::failed()
    } else if share > 0.6 {
        theme::waiting()
    } else {
        theme::accent()
    }
}

/// "5h 35% · week 79%" (limits whose window ended are left out).
fn plan_text(plan: &[usage::Limit]) -> String {
    let now = usage::now_secs();
    plan.iter()
        .filter(|l| !l.stale(now))
        .map(|l| format!("{} {:.0}%", l.span, l.used))
        .collect::<Vec<_>>()
        .join(" · ")
}
