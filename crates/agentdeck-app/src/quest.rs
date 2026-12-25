//! Local companions. Each pane keeps the same palette across launches and theme changes.
use super::*;
use egui::{vec2, Pos2, Rect};
const CAST: [(&str, u32, u32); 6] = [
    ("Pip", 0xe45538, 0xffbc51),
    ("Fern", 0x43936a, 0xace678),
    ("Mica", 0x547dca, 0x85e7f9),
    ("Bramble", 0x984ba6, 0xf4a7ed),
    ("Flint", 0xc7792e, 0xffe283),
    ("Dusk", 0x59638b, 0xcccbff),
];

fn seed(key: &str) -> usize {
    key.bytes()
        .fold(0u32, |v, b| v.wrapping_mul(31).wrapping_add(b as u32)) as usize
}
fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn crest(p: &egui::Painter, c: Pos2, id: &str) -> bool {
    if !theme::pal().layout.quest_roster {
        return false;
    }
    let (_, base, lit) = CAST[seed(id) % CAST.len()];
    let origin = c - vec2(8., 9.);
    for (y, row) in [
        "########", "#++++++#", "#++..++#", "#.++++.#", "#..++..#", "#......#", "##....##",
        " ##..## ", "  ####  ",
    ]
    .iter()
    .enumerate()
    {
        for (x, b) in row.bytes().enumerate() {
            if b != b' ' {
                p.rect_filled(
                    Rect::from_min_size(origin + vec2(x as f32, y as f32) * 2., Vec2::splat(2.)),
                    0.,
                    rgb(match b {
                        b'#' => 0x241722,
                        b'+' => lit,
                        _ => base,
                    }),
                );
            }
        }
    }
    true
}

fn companion(ui: &egui::Ui, r: Rect, role: usize, state: Inbox) {
    let (_, base, lit) = CAST[role];
    let moving = theme::pal().layout.quest_motion;
    let tick = if moving {
        ui.input(|i| (i.time * 6.) as usize) + role * 3
    } else {
        0
    };
    let working = state == Inbox::Working;
    if moving && matches!(state, Inbox::Working | Inbox::Quiet) {
        ui.ctx()
            .request_repaint_after(Duration::from_millis(if working { 165 } else { 850 }));
    }
    let phase = if working { tick % 6 } else { 0 };
    let bob = if working {
        i32::from(phase == 1 || phase == 2)
    } else {
        i32::from(tick / 6 % 2 == 1 && state == Inbox::Quiet)
    };
    let p = ui.painter_at(r);
    let origin = r.left_top().round();
    let px = |x: i32, y: i32, w: i32, h: i32, c: u32| {
        p.rect_filled(
            Rect::from_min_size(
                origin + vec2(x as f32, y as f32) * 2.5,
                vec2(w as f32, h as f32) * 2.5,
            ),
            0.,
            rgb(c),
        );
    };
    let ink = 0x221a2a;
    let gold = 0xffcb66;
    px(3, 18, 13, 1, 0x493744);
    for x in [5, 11] {
        px(x, 15, 4, 3, ink);
        px(x, 16, 3, 1, 0x966345);
    }
    let body = [
        "    ######    ",
        "  ##++++++##  ",
        " #++oo++++oo# ",
        " #+ooooooooo# ",
        "#+oo########o#",
        "#oo##......###",
        "#oo#..@..@..##",
        "#oo#..@..@..##",
        " #oo#......## ",
        "  ##++++++##  ",
        "  #oooyoooo#  ",
        " #o#oooooo#o# ",
        " #.#======#.# ",
        "  ##oo##oo##  ",
    ];
    for (j, row) in body.iter().enumerate() {
        for (i, v) in row.bytes().enumerate() {
            let color = match v {
                b'#' => ink,
                b'o' => base,
                b'+' => lit,
                b'.' => 0xffcb96,
                b'y' => gold,
                b'=' => 0x6f423c,
                b'@' if j == 6 && bob == 1 && !working => 0xffcb96,
                b'@' => ink,
                _ => continue,
            };
            px(3 + i as i32, 3 + j as i32 - bob, 1, 1, color);
        }
    }
    match role % 3 {
        0 => {
            px(6, -bob, 2, 4, base);
            px(12, -bob, 2, 4, base);
            px(6, 1 - bob, 1, 2, lit);
            px(12, 1 - bob, 1, 2, lit);
        }
        1 => {
            px(9, 1 - bob, 1, 3, 0x5daa54);
            px(10, 1 - bob, 4, 2, 0x80c859);
            px(12, -bob, 3, 1, 0xc5f384);
        }
        _ => {
            px(6, 2 - bob, 7, 2, gold);
            for x in [6, 9, 12] {
                px(x, 1 - bob, 1, 2, gold);
            }
            px(9, 2 - bob, 1, 1, base);
        }
    }
    let x = 16 + i32::from((2..=4).contains(&phase));
    let y = [10, 8, 6, 7, 9, 10][phase] - bob;
    px(x, y, 1, 15 - y, 0xc58849);
    px(x - 1, y - 1, 3, 3, lit);
    px(x, y, 1, 1, 0xffffff);
    if working {
        px(19, 2 + phase as i32, 1, 1, gold);
        px(15, 6 - phase as i32, 1, 1, lit);
    }
    if state == Inbox::NeedsYou {
        px(0, 0, 5, 7, 0xd83644);
        px(2, 1, 1, 3, 0xffffff);
        px(2, 5, 1, 1, 0xffffff);
    }
    if state == Inbox::Ended {
        px(0, 2, 5, 1, gold);
        px(2, 0, 1, 5, gold);
        px(1, 1, 3, 3, gold);
        px(2, 2, 1, 1, 0xffffff);
    }
}

impl App {
    pub fn quest_roster(&mut self, ui: &mut egui::Ui) {
        let mut rows = self.inbox_items();
        rows.sort_by(|a, b| a.target.cmp(&b.target));
        let active = rows.iter().filter(|i| i.group == Inbox::Working).count();
        let needs = rows.iter().filter(|i| i.group == Inbox::NeedsYou).count();
        ui.horizontal(|ui| {
            ui.strong("Wayfarers");
            ui.label(
                RichText::new(format!("{} active  /  {} waiting", active, needs))
                    .small()
                    .color(theme::muted()),
            );
        });
        if rows.is_empty() {
            ui.label("Open a pane to meet a companion.");
        }
        egui::ScrollArea::vertical()
            .id_salt("quest-roster")
            .auto_shrink([false, true])
            .max_height(ui.available_height() * 0.59)
            .show(ui, |ui| {
                for item in rows {
                    let Some((space, _)) = item.target.split_once('/') else {
                        continue;
                    };
                    let selected = self.selected.as_deref() == Some(space)
                        && self.tabs.get(space).and_then(|x| x.as_ref()) == Some(&item.target);
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 66.), Sense::click());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let p = ui.painter_at(rect);
                    let role = seed(&item.target) % CAST.len();
                    let (label, col) = match item.group {
                        Inbox::Working => ("On the trail", theme::running()),
                        Inbox::NeedsYou => ("Needs you", theme::failed()),
                        Inbox::Ended => ("Journey ended", theme::accent()),
                        Inbox::Quiet => ("Resting", theme::muted()),
                    };
                    let fill = if selected {
                        theme::selected()
                    } else if response.hovered() {
                        theme::hover()
                    } else {
                        theme::card()
                    };
                    p.rect_filled(rect, 9., fill);
                    if selected {
                        p.rect_filled(
                            Rect::from_min_size(rect.min + vec2(0., 9.), vec2(3., 48.)),
                            1.,
                            theme::accent(),
                        );
                    }
                    companion(
                        ui,
                        Rect::from_min_size(rect.min + vec2(6., 8.), Vec2::splat(50.)),
                        role,
                        item.group,
                    );
                    let p = p.with_clip_rect(p.clip_rect().intersect(rect.shrink(4.)));
                    for (y, text, size, c) in [
                        (14., item.name.clone(), 14., theme::text()),
                        (
                            33.,
                            format!("{} · {}", CAST[role].0, item.space),
                            11.,
                            theme::muted(),
                        ),
                        (50., label.to_owned(), 12., col),
                    ] {
                        p.text(
                            rect.min + vec2(62., y),
                            egui::Align2::LEFT_CENTER,
                            text,
                            egui::FontId::proportional(size),
                            c,
                        );
                    }
                    if response
                        .on_hover_text(&item.what)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.board_open = false;
                        self.tabs
                            .insert(space.to_string(), Some(item.target.clone()));
                        self.go_to_space(space);
                    }
                }
            });
        ui.separator();
    }
}
