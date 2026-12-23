//! A single window-space backdrop. The panes tint it without fading their text.
use eframe::egui::{self, pos2, vec2, Color32, Stroke};

#[derive(Clone, Copy)]
pub struct Glass {
    pub enabled: bool,
    pub lights: bool,
    pub blink: bool,
    pub opacity: f32,
    pub brightness: f32,
    pub diffusion: f32,
}

// Cache one soft radial falloff for all bulbs and the larger ambient washes.
fn halo(ctx: &egui::Context) -> egui::TextureHandle {
    let key = egui::Id::unique("holiday-halo");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return tex;
    }
    let pixels: Vec<_> = (0..256 * 256)
        .flat_map(|i| {
            let x = (i % 256) as f32 / 127.5 - 1.0;
            let y = (i / 256) as f32 / 127.5 - 1.0;
            let a = (1.0 - (x * x + y * y).sqrt()).max(0.0).powi(3);
            [255, 255, 255, (255.0 * a).round() as u8]
        })
        .collect();
    let tex = ctx.load_texture(
        "holiday-halo",
        egui::ColorImage::from_rgba_unmultiplied([256, 256], &pixels),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

impl Glass {
    pub fn tint(self, base: Color32, weight: f32) -> Color32 {
        if self.enabled {
            base.gamma_multiply(self.opacity * weight)
        } else {
            base
        }
    }

    pub fn panel(self) -> Color32 {
        self.tint(crate::theme::panel(), 0.32)
    }

    // Continue the sidebar and tab bar into the cutout outside the panel arc.
    pub fn panel_corner(self, ui: &egui::Ui) {
        let radius = crate::theme::panel_radius().round();
        if !self.enabled || radius == 0.0 {
            return;
        }
        let origin = ui.max_rect().min;
        let mut mesh = egui::Mesh::default();
        let chrome = crate::theme::chrome();
        mesh.colored_vertex(origin, self.tint(chrome, 0.925));
        for i in 0..=24 {
            let t = i as f32 / 24.0;
            let (s, c) = (t * std::f32::consts::FRAC_PI_2).sin_cos();
            mesh.colored_vertex(
                origin + vec2(1.0 - c, 1.0 - s) * radius,
                self.tint(chrome, 0.85 + 0.15 * t),
            );
            if i > 0 {
                mesh.add_triangle(0, i, i + 1);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
    }

    pub fn backdrop(self, ui: &egui::Ui) {
        if !self.enabled {
            return;
        }
        let p = ui.painter();
        let r = ui.max_rect();
        p.rect_filled(r, 0.0, crate::theme::chrome());
        let spread = self.diffusion;
        let texture = halo(ui.ctx());
        let glow = |at, radius: f32, color: Color32, power| {
            p.image(
                texture.id(),
                egui::Rect::from_center_size(at, vec2(radius, radius) * 2.0),
                egui::Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                color.gamma_multiply(power),
            );
        };
        for (at, color) in [
            (r.left_top(), Color32::from_rgb(26, 177, 163)),
            (r.center_top(), Color32::from_rgb(123, 77, 207)),
            (r.right_top(), Color32::from_rgb(221, 67, 105)),
            (r.right_bottom(), Color32::from_rgb(66, 106, 215)),
        ] {
            glow(at, r.height() * (0.82 + spread * 0.65), color, 0.48);
        }
        if !self.lights || self.brightness <= 0.0 {
            return;
        }
        let time = if self.blink {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
            ui.input(|i| (i.time % 3600.0) as f32)
        } else {
            0.0
        };
        let amber = Color32::from_rgb(255, 135, 29);
        let honey = Color32::from_rgb(255, 206, 102);
        let brass = Color32::from_rgb(203, 138, 64).gamma_multiply(self.brightness);
        let cream = Color32::from_rgb(255, 249, 198);
        let count = (r.width() / 106.).ceil() as usize;
        for i in 0..count {
            let top = pos2(r.left() + 53. + 106. * i as f32, r.top() + 47.);
            let center = top + vec2(0., [87., 145., 110., 74., 127.][i % 5]);
            let size = [0.85, 1.15, 0.94, 0.72, 1.04][i % 5];
            let at = |x, y| center + vec2(x, y) * size;
            let phase = i as f32 * 2.399;
            let flicker = if self.blink {
                0.15 * (time * 3.7 + phase).sin()
                    + 0.08 * (time * 8.9 + phase * 3.).sin()
                    + 0.05 * (time * 13. + phase).sin()
            } else {
                0.
            };
            let power = self.brightness * (0.72 + flicker);
            let edge = Stroke::new(1.6, brass);
            p.line_segment([top, at(0., -31.)], Stroke::new(1., brass));
            p.circle_stroke(at(0., -26.), 5. * size, edge);
            glow(center, 120. + 185. * spread, amber, power * 0.73);
            glow(center, 48. + 42. * spread, honey, power);
            p.add(egui::Shape::convex_polygon(
                vec![at(-13., -13.), at(13., -13.), at(10., 16.), at(-10., 16.)],
                amber.gamma_multiply(power * 0.83),
                edge,
            ));
            p.add(egui::Shape::convex_polygon(
                vec![at(-16., -14.), at(-5., -22.), at(5., -22.), at(16., -14.)],
                Color32::from_rgb(113, 54, 33).gamma_multiply(self.brightness),
                edge,
            ));
            for sign in [-1., 1.] {
                p.line_segment([at(sign * 8., -13.), at(sign * 6., 16.)], edge);
                p.line_segment([at(sign * 3., -22.), at(sign * 8., -14.)], edge);
            }
            p.line_segment([at(-13., 17.), at(13., 17.)], Stroke::new(3., brass));
            p.circle_filled(at(0., 20.), 2.8 * size, brass);
            p.rect_filled(
                egui::Rect::from_two_pos(at(-3., 6.), at(3., 15.)),
                1.,
                cream.gamma_multiply(self.brightness),
            );
            let flame = at(flicker * 6., -8. - flicker * 10.);
            glow(center, 26. * size, cream, power);
            p.add(egui::Shape::convex_polygon(
                vec![flame, at(3.5, 1.), at(0., 5.), at(-3.5, 1.)],
                cream.gamma_multiply(power),
                Stroke::NONE,
            ));
            p.circle_filled(at(0., 2.), 2. * size, Color32::WHITE.gamma_multiply(power));
        }
    }
}
