use super::*;
use agentdeck_core::theme::Artwork;
use egui::{ColorImage, Rect, TextureHandle};
use std::path::Path;

fn load(dir: &Path, name: &str, blur: f32) -> Option<ColorImage> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    let file = dir.join(name).canonicalize().ok()?;
    if !file.starts_with(dir.canonicalize().ok()?) || file.metadata().ok()?.len() > 12_000_000 {
        return None;
    }
    let data = std::fs::read(file).ok()?;
    decode(name, data, blur)
}
pub(super) fn decode(name: &str, data: Vec<u8>, blur: f32) -> Option<ColorImage> {
    let mut pixels = if name.ends_with(".svg") {
        use resvg::{tiny_skia, usvg};
        let mut resolvers = usvg::Resolvers::default();
        resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
        resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
        let tree = usvg::Tree::from_str(
            std::str::from_utf8(&data).ok()?,
            &Default::default(),
            &resolvers,
        )
        .ok()?;
        let s = tree.size().to_int_size();
        if s.width() > 4096 || s.height() > 4096 || s.width() * s.height() > 8_500_000 {
            return None;
        }
        let mut pm = tiny_skia::Pixmap::new(s.width(), s.height())?;
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut pm.as_mut());
        let raw = pm
            .pixels()
            .iter()
            .flat_map(|v| {
                let c = v.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        image::RgbaImage::from_raw(s.width(), s.height(), raw)?
    } else {
        let reader = || {
            image::ImageReader::new(std::io::Cursor::new(&data))
                .with_guessed_format()
                .ok()
        };
        let (w, h) = reader()?.into_dimensions().ok()?;
        if w > 4096 || h > 4096 || w * h > 8_500_000 {
            return None;
        }
        reader()?.decode().ok()?.into_rgba8()
    };
    if blur > 0. {
        pixels = image::imageops::fast_blur(&pixels, blur);
    }
    Some(ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        &pixels,
    ))
}

#[derive(Clone, Default)]
struct Slot {
    key: (String, u32),
    tex: Option<TextureHandle>,
}
fn texture(ctx: &egui::Context, index: usize) -> Option<TextureHandle> {
    ctx.data(|d| d.get_temp::<Slot>(egui::Id::unique(("art", index))))
        .and_then(|s| s.tex)
}
pub fn sync(ctx: &egui::Context, home: &Path, a: &Artwork) {
    for (i, file) in [
        &a.wallpaper,
        &a.sidebar,
        &a.toolbar,
        &a.folder,
        &a.agent,
        &a.claude,
        &a.codex,
        &a.shell,
    ]
    .into_iter()
    .enumerate()
    {
        let blur = if i < 2 { a.blur } else { 0. };
        let key = (file.clone(), blur.to_bits());
        let id = egui::Id::unique(("art", i));
        if ctx.data(|d| d.get_temp::<Slot>(id).is_some_and(|s| s.key == key)) {
            continue;
        }
        let dir = home.join("themes/artwork");
        let tex = load(&dir, file, blur)
            .map(|im| ctx.load_texture(file, im, egui::TextureOptions::LINEAR));
        ctx.data_mut(|d| d.insert_temp(id, Slot { key, tex }));
    }
}
pub fn draw(p: &egui::Painter, r: Rect, i: usize, a: &Artwork) {
    let Some(tex) = texture(p.ctx(), i) else {
        return;
    };
    if !r.is_positive() {
        return;
    }
    let uv = if i == 2 {
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))
    } else {
        let ratio = r.size() / tex.resolution_vec2();
        let size = ratio / (ratio.x.max(ratio.y) * a.scale);
        Rect::from_min_size(egui::pos2((1. - size.x) * a.x, (1. - size.y) * a.y), size)
    };
    p.image(tex.id(), r, uv, Color32::WHITE.gamma_multiply(a.opacity));
}
pub fn pane_icon(p: &egui::Painter, c: egui::Pos2, g: chrome::Glyph) -> bool {
    let id = match g {
        chrome::Glyph::Claude => 5,
        chrome::Glyph::Codex => 6,
        chrome::Glyph::Shell => 7,
        chrome::Glyph::Agent
        | chrome::Glyph::Ollama
        | chrome::Glyph::Antigravity
        | chrome::Glyph::Gemini
        | chrome::Glyph::Copilot
        | chrome::Glyph::OpenCode => 4,
        _ => return false,
    };
    icon(p, c, id) || (id != 4 && icon(p, c, 4))
}
pub fn icon(p: &egui::Painter, c: egui::Pos2, i: usize) -> bool {
    let Some(tex) = texture(p.ctx(), i) else {
        return false;
    };
    p.image(
        tex.id(),
        Rect::from_center_size(c, Vec2::splat(16.)),
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
    true
}
impl App {
    pub fn desktop_sessions(&mut self, ui: &mut egui::Ui) {
        let mut items: Vec<_> = self
            .sessions
            .keys()
            .filter_map(|id| {
                let (sid, pid) = id.split_once('/')?;
                let space = self.cfg.space(sid)?;
                let pane = space.pane(pid)?;
                Some((
                    sid.to_owned(),
                    id.clone(),
                    pane.display_name().to_string(),
                    chrome::Glyph::mark(pane),
                ))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        items.sort_by(|a, b| a.2.cmp(&b.2));
        ui.label(RichText::new("OPEN PANES").small().color(theme::muted()));
        let max = ui.available_height() * 0.3;
        egui::ScrollArea::vertical()
            .id_salt("desktop-open")
            .max_height(max)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (sid, id, name, glyph) in items {
                    let sel = self.selected.as_ref() == Some(&sid)
                        && self.tabs.get(&sid).and_then(Option::as_ref) == Some(&id);
                    let (r, res) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 23.), Sense::click());
                    let p = ui.painter_at(r);
                    if sel || res.hovered() {
                        p.rect_filled(
                            r,
                            1.,
                            if sel {
                                theme::selected()
                            } else {
                                theme::hover()
                            },
                        );
                    }
                    let c = r.left_center() + Vec2::new(16., 0.);
                    if !pane_icon(&p, c, glyph) {
                        chrome::paint_glyph(&p, c, 15., glyph);
                    }
                    p.text(
                        c + Vec2::new(16., 0.),
                        egui::Align2::LEFT_CENTER,
                        &name,
                        egui::FontId::proportional(theme::fs(14.)),
                        theme::text(),
                    );
                    if res.on_hover_text(&id).clicked() {
                        self.tabs.insert(sid.clone(), Some(id));
                        self.board_open = false;
                        self.go_to_space(&sid);
                    }
                }
            });
        ui.separator();
    }
    pub fn desktop_bar(&mut self, ui: &mut egui::Ui, a: &Artwork) {
        egui::Panel::top("desktop-actions")
            .exact_size(26.)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::chrome())
                    .inner_margin(egui::Margin::symmetric(10, 2)),
            )
            .show(ui, |ui| {
                draw(
                    ui.painter(),
                    ui.max_rect().expand2(Vec2::new(10., 2.)),
                    2,
                    a,
                );
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.;
                    ui.strong("AgentDeck");
                    let mut menu = None;
                    ui.menu_button("File", |ui| {
                        crate::theme::roomy_menu(ui);
                        if ui.button("New space").clicked() {
                            self.new_space();
                            ui.close();
                        }
                        if ui.button("Open configuration folder").clicked() {
                            self.open_folder();
                            ui.close();
                        }
                    });
                    ui.menu_button("Edit", |ui| {
                        crate::theme::roomy_menu(ui);
                        for (label, item) in [
                            ("Settings", MenuItem::Settings),
                            ("Theme", MenuItem::Theme),
                            ("Profiles", MenuItem::Profiles),
                        ] {
                            if ui.button(label).clicked() {
                                menu = Some(item);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("View", |ui| {
                        crate::theme::roomy_menu(ui);
                        if ui.button("Toggle sidebar").clicked() {
                            self.toggle_sidebar();
                            ui.close();
                        }
                        if ui.button("Toggle board").clicked() {
                            self.toggle_board();
                            ui.close();
                        }
                    });
                    ui.menu_button("Window", |ui| {
                        crate::theme::roomy_menu(ui);
                        for (label, step) in [("Previous space", -1), ("Next space", 1)] {
                            if ui.button(label).clicked() {
                                self.cycle_space(step);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Help", |ui| {
                        crate::theme::roomy_menu(ui);
                        if ui.button("Diagnostics").clicked() {
                            self.run_doctor();
                            ui.close();
                        }
                        if ui.button("Logs").clicked() {
                            self.open_logs();
                            ui.close();
                        }
                    });
                    self.handle_menu(ui.ctx(), menu);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Search commands").clicked() {
                            self.palette.toggle();
                        }
                        if let Some(space) =
                            self.selected.as_deref().and_then(|s| self.cfg.space(s))
                        {
                            ui.label(space.display_name());
                        }
                    });
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_gallery() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/alpine");
        let t = agentdeck_core::theme::load(&root, "alpine-silver").unwrap();
        let a = t.artwork;
        let dir = root.join("themes/artwork");
        for n in [
            a.toolbar,
            a.sidebar,
            a.wallpaper,
            a.claude,
            a.codex,
            a.shell,
            a.folder,
        ] {
            assert!(load(&dir, &n, 0.).is_some(), "{n}");
        }
        assert!(load(&dir, "../folder.svg", 0.).is_none());
    }
    #[test]
    fn raster_images() {
        let dir = std::env::temp_dir().join(format!("deck-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["sample.png", "sample.jpg"] {
            let path = dir.join(n);
            image::RgbImage::new(24, 24).save(&path).unwrap();
            assert_eq!(load(&dir, n, 1.).unwrap().resolution(), [24, 24]);
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
