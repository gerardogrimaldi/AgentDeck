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
        let colors = [
            Color32::from_rgb(252, 32, 69),
            Color32::from_rgb(20, 216, 147),
            gold,
        ];
        let thread = gold.gamma_multiply(self.brightness * 0.48);
        let count = (r.width() / 84.).ceil() as usize + 1;
        let cord = |x: f32| {
            let t = x.rem_euclid(420.) / 420.;
            pos2(r.left() + x, r.top() + 49. + 162. * t * (1. - t))
        };
        p.add(egui::Shape::line(
            (0..=count * 10).map(|k| cord(k as f32 * 8.4)).collect(),
            Stroke::new(1.2, thread),
        ));
        for i in 0..count {
            let x = i as f32 * 84.;
            let light = self.brightness
                * if self.blink {
                    0.8 + 0.2 * (time * 1.8 + i as f32 * 2.4).sin()
                } else {
                    1.
                };
            for k in 0..4 {
                let bead = cord(x + k as f32 * 21.);
                let power = if self.blink {
                    0.62 + 0.38 * (time * 3. + (i * 4 + k) as f32 * 1.3).sin()
                } else {
                    1.
                };
                glow(bead, 24. + 50. * spread, gold, power * self.brightness);
                p.circle_filled(bead, 2.6, ivory.gamma_multiply(power * self.brightness));
            }
            let top = cord(x + 42.);
            let radius = [13., 22., 16., 20., 11.][i % 5];
            let cap = top + vec2(0., [56., 85., 32., 61., 93.][i % 5]);
            let center = cap + vec2(0., radius + 3.);
            let color = colors[i % 3];
            glow(center, 100. + 140. * spread, color, light * 0.7);
            glow(center, radius * 3., color, light * 0.92);
            p.line_segment([top, cap], Stroke::new(1., thread));
            p.rect_filled(
                egui::Rect::from_center_size(cap, vec2(10., 8.)),
                2.,
                gold.gamma_multiply(light),
            );
            p.circle_filled(center, radius, color.gamma_multiply(light));
            let shine = |dx, dy| center + vec2(dx, dy) * radius;
            glow(shine(-0.25, -0.32), radius * 0.85, ivory, light * 0.85);
            p.circle_stroke(
                center,
                radius,
                Stroke::new(1., ivory.gamma_multiply(light * 0.72)),
            );
            for (start, end, width, power) in [(3.45, 4.5, 2.1, 0.94), (0.35, 1.45, 1.25, 0.56)] {
                let arc = (0..=16)
                    .map(|k| {
                        let a: f32 = start + (end - start) * k as f32 / 16.;
                        shine(0.77 * a.cos(), 0.77 * a.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(
                    arc,
                    Stroke::new(width, ivory.gamma_multiply(light * power)),
                ));
            }
            p.circle_filled(
                shine(-0.39, -0.44),
                radius * 0.115,
                Color32::WHITE.gamma_multiply(light),
            );
        }
    }
}
