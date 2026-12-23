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
        let gold = Color32::from_rgb(255, 176, 57);
        let ivory = Color32::from_rgb(255, 246, 200);
        let ice = Color32::from_rgb(88, 174, 255);
        let thread = Color32::from_rgb(175, 199, 231).gamma_multiply(0.48 * self.brightness);
        let count = (r.width() / 76.).ceil() as usize + 1;
        for i in 0..count {
            let phase = i as f32 * 2.4;
            let length = [72., 136., 96., 174., 82., 119., 61., 155.][i % 8];
            let radius = [9., 14., 8., 18., 10., 13., 7., 16.][i % 8];
            let top = pos2(r.left() + 36. + 76. * i as f32, r.top() + 48.);
            let center = top + vec2(0., length);
            let light = self.brightness
                * if self.blink {
                    0.7 + 0.3 * (time * (1.4 + (i % 3) as f32 * 0.3) + phase).sin()
                } else {
                    1.
                };
            p.line_segment([top, center - vec2(0., radius)], Stroke::new(1., thread));
            for f in [0.34, 0.68] {
                let bead = top + vec2(0., length * f);
                glow(bead, 20. + spread * 28., ice, light * 0.8);
                p.circle_filled(bead, 1.9, Color32::WHITE.gamma_multiply(light));
            }
            glow(center, 100. + spread * 124., ice, light * 0.66);
            glow(center, radius * (2.8 + spread * 3.), gold, light * 0.95);
            let mut star = egui::Mesh::default();
            star.colored_vertex(center, ivory.gamma_multiply(light));
            for k in 0..10 {
                let (s, c) = (k as f32 * std::f32::consts::PI / 5.).sin_cos();
                let tip = k % 2 == 0;
                let point = center + vec2(s, -c) * radius * if tip { 1. } else { 0.46 };
                let color = if tip { ivory } else { gold };
                star.colored_vertex(point, color.gamma_multiply(light));
                star.add_triangle(0, k + 1, (k + 1) % 10 + 1);
            }
            p.add(egui::Shape::mesh(star));
            p.circle_filled(center, radius * 0.21, Color32::WHITE.gamma_multiply(light));
        }
    }
}
