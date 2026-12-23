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
        // A thin canopy with uneven strings of warm pin lights. Each
        // shimmer travels down one drop at a slightly different speed.
        let gold = Color32::from_rgb(255, 166, 58);
        let ivory = Color32::from_rgb(255, 242, 197);
        let wire = Color32::from_rgb(213, 185, 134).gamma_multiply(self.brightness * 0.32);
        let pitch = 34.0;
        let count = (r.width() / pitch).ceil() as usize + 2;
        let anchor = |i: usize| {
            let x = i as f32 * pitch - 14.;
            let u = (x + 46.).rem_euclid(408.) / 408.;
            pos2(r.left() + x, r.top() + 55. + 88. * u * (1. - u))
        };
        p.add(egui::Shape::line(
            (0..count).map(anchor).collect(),
            Stroke::new(1.2, wire),
        ));
        for i in 0..count {
            let top = anchor(i);
            let n = [3, 5, 2, 4, 7, 3, 2, 5, 3, 6, 4, 2][i % 12];
            let spacing = 19. + (i % 3) as f32 * 2.;
            p.line_segment(
                [top, top + vec2(0., spacing * n as f32)],
                Stroke::new(0.85, wire),
            );
            let phase = i as f32 * 2.39996 + time * (1.6 + (i % 5) as f32 * 0.18);
            for j in 1..=n {
                let bulb = top + vec2(0., j as f32 * spacing);
                let tip = j == n;
                let peak = if self.blink {
                    (0.5 + 0.5 * (phase - j as f32 * 0.84).cos()).powi(6)
                } else {
                    0.55
                };
                let light = self.brightness * (0.42 + peak * 0.58);
                let color = if (i + j) % 4 == 0 { ivory } else { gold };
                if tip {
                    glow(bulb, 75. + 115. * spread, gold, light * 0.44);
                }
                glow(bulb, 16. + 38. * spread, color, light * 0.88);
                let size = if tip { 3.5 } else { 2.1 };
                p.circle_filled(bulb, size + 0.9, color.gamma_multiply(light));
                p.circle_filled(bulb, size, ivory.gamma_multiply(light));
                if tip && peak > 0.35 {
                    let glint = ivory.gamma_multiply((peak - 0.35) * self.brightness);
                    for axis in [vec2(7., 0.), vec2(0., 11.)] {
                        p.line_segment([bulb - axis, bulb + axis], Stroke::new(1., glint));
                    }
                }
            }
        }
    }
}
