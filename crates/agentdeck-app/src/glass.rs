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
        let ice = Color32::from_rgb(211, 251, 255);
        let aqua = Color32::from_rgb(25, 227, 222);
        let blue = Color32::from_rgb(82, 142, 255);
        let count = (r.width() / 82.).ceil() as usize;
        for i in 0..count {
            let top = pos2(r.left() + 38. + 82. * i as f32, r.top() + 48.);
            let radius = [14., 25., 16., 20., 12., 24.][i % 6];
            let center = top + vec2(0., [64., 124., 86., 150., 81., 108., 58.][i % 7]);
            let halo = if i % 3 == 1 { blue } else { aqua };
            let phase = time * 1.9 - i as f32 * 0.78;
            let pulse = if self.blink {
                (0.5 + 0.5 * phase.cos()).powi(4)
            } else {
                0.66
            };
            let light = self.brightness * (0.56 + 0.44 * pulse);
            let tip = center - vec2(0., radius);
            p.line_segment(
                [top, tip],
                Stroke::new(0.9, ice.gamma_multiply(self.brightness * 0.34)),
            );
            for j in 1..=3 {
                let bead = top + (tip - top) * (j as f32 / 4.);
                let power = if self.blink {
                    0.6 + 0.4 * (phase - j as f32 * 0.65).cos()
                } else {
                    1.
                };
                glow(bead, 22. + 26. * spread, halo, light * power);
                p.circle_filled(
                    bead,
                    if j == 2 { 2.6 } else { 1.55 },
                    ice.gamma_multiply(self.brightness * power),
                );
            }
            glow(center, 95. + 156. * spread, halo, light * 0.66);
            glow(center, 2.6 * radius, halo, light);
            let stroke = Stroke::new(1.4 + radius * 0.03, ice.gamma_multiply(light));
            for arm in 0..6 {
                let (s, c) = (arm as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
                let axis = vec2(s, -c) * radius;
                let side = vec2(c, s) * radius;
                p.line_segment([center, center + axis], stroke);
                for sign in [-1., 1.] {
                    for (start, length) in [(0.56, 0.23), (0.26, 0.15)] {
                        let base = center + axis * start;
                        p.line_segment([base, base + (axis + side * sign) * length], stroke);
                    }
                }
                p.circle_filled(center + axis, 1.9, ice.gamma_multiply(light));
            }
            glow(center, 18. + pulse * 24., Color32::WHITE, light);
            p.circle_filled(center, 3.4, Color32::WHITE.gamma_multiply(light));
        }
    }
}
