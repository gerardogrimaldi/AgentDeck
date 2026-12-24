//! A single window-space backdrop. The panes tint it without fading their text.
use agentdeck_core::theme::Decoration;
use eframe::egui::{self, pos2, vec2, Color32, Stroke};

#[derive(Clone, Copy)]
pub struct Glass {
    pub enabled: bool,
    pub lights: bool,
    pub decoration: Decoration,
    pub blink: bool,
    pub opacity: f32,
    pub brightness: f32,
    pub hover_opacity: f32,
    pub button_opacity: f32,
    pub card_shadow: f32,
    pub button_shadow: f32,
    pub glass_reflection: f32,
    pub card_border: f32,
    pub button_border: f32,
    pub card_glow: f32,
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
        // blinking: 10 frames a second, and none while AgentDeck isn't the window in front (the
        // lights hold still there instead of redrawing the window for nobody)
        let focused = ui.input(|i| i.viewport().focused) != Some(false);
        let time = if self.blink {
            if focused {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            ui.input(|i| (i.time % 3600.0) as f32)
        } else {
            0.0
        };
        match self.decoration {
            Decoration::Garland => {
                let colors = [
                    Color32::from_rgb(255, 175, 45),
                    Color32::from_rgb(255, 44, 77),
                    Color32::from_rgb(34, 246, 162),
                    Color32::from_rgb(255, 217, 121),
                    Color32::from_rgb(57, 157, 255),
                    Color32::from_rgb(239, 90, 210),
                ];
                let (offset, period, height, sag, step) = (28.0, 354.0, 64.0, 124.0, 24.0);
                let cord = Color32::from_rgb(85, 128, 113).gamma_multiply(self.brightness);
                let anchor = |x: f32| {
                    let t = (x + offset).rem_euclid(period) / period;
                    pos2(r.left() + x, r.top() + height + 4.0 * t * (1.0 - t) * sag)
                };
                let count = (r.width() / step).ceil() as usize + 2;
                p.add(egui::Shape::line(
                    (0..=count * 4)
                        .map(|i| anchor((i as f32 * 0.25 - 1.0) * step))
                        .collect(),
                    Stroke::new(1.65, cord),
                ));
                for i in 0..count {
                    let top = anchor((i as f32 - 0.5) * step);
                    let socket = top + vec2(0., [9., 22., 12., 32., 16.][i % 5]);
                    let bulb = socket + vec2(0., 7.);
                    let color = colors[(i + offset as usize) % colors.len()];
                    let phase = i as f32 * 2.4 + offset;
                    let pulse = (time * (2.4 + (i % 7) as f32 * 0.31) + phase).sin();
                    let light = self.brightness
                        * if self.blink {
                            0.22 + 0.78 * ((pulse + 0.4) * 1.6).clamp(0., 1.)
                        } else {
                            1.
                        };
                    glow(bulb, 65. + 135. * spread, color, light * 0.48);
                    glow(bulb, 21. + 32. * spread, color, light);
                    p.line_segment([top, socket], Stroke::new(1.2, cord));
                    p.line_segment([socket - vec2(0., 4.), socket], Stroke::new(5., cord));
                    p.line_segment(
                        [socket + vec2(0., 4.), bulb],
                        Stroke::new(9., color.gamma_multiply(light)),
                    );
                    p.circle_filled(bulb, 4.5, color.gamma_multiply(light));
                    p.circle_filled(
                        bulb - vec2(0.7, 1.0),
                        2.8,
                        Color32::WHITE.gamma_multiply(light),
                    );
                }
            }
            Decoration::Icicles => {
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
            Decoration::Stars => {
                let gold = Color32::from_rgb(255, 176, 57);
                let ivory = Color32::from_rgb(255, 246, 200);
                let ice = Color32::from_rgb(88, 174, 255);
                let thread =
                    Color32::from_rgb(175, 199, 231).gamma_multiply(0.48 * self.brightness);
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
            Decoration::Baubles => {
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
                    for (start, end, width, power) in
                        [(3.45, 4.5, 2.1, 0.94), (0.35, 1.45, 1.25, 0.56)]
                    {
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
            Decoration::Snowflakes => {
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
                                p.line_segment(
                                    [base, base + (axis + side * sign) * length],
                                    stroke,
                                );
                            }
                        }
                        p.circle_filled(center + axis, 1.9, ice.gamma_multiply(light));
                    }
                    glow(center, 18. + pulse * 24., Color32::WHITE, light);
                    p.circle_filled(center, 3.4, Color32::WHITE.gamma_multiply(light));
                }
            }
            Decoration::Lanterns => {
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
            Decoration::Bells => {
                let silver = Color32::from_rgb(212, 231, 255);
                let gold = Color32::from_rgb(255, 194, 74);
                let red = Color32::from_rgb(243, 41, 64);
                for i in 0..(r.width() / 112.).ceil() as usize {
                    let top = pos2(r.left() + 56. + 112. * i as f32, r.top() + 48.);
                    let pivot = top + vec2(0., [48., 93., 65., 110., 55.][i % 5]);
                    let swing = if self.blink {
                        (time * 2.2 + i as f32 * 1.8).sin()
                    } else {
                        0.
                    };
                    let power = self.brightness * (0.82 + 0.18 * swing);
                    p.line_segment(
                        [top, pivot],
                        Stroke::new(1., gold.gamma_multiply(self.brightness)),
                    );
                    glow(
                        pivot + vec2(0., 18.),
                        95. + 120. * spread,
                        gold,
                        power * 0.68,
                    );
                    for sign in [-1., 1.] {
                        let (sin, cos) = (sign * 0.52 + swing * 0.12).sin_cos();
                        let at = |x, y| pivot + vec2(x * cos + y * sin, y * cos - x * sin);
                        let rim = Stroke::new(1.6, silver.gamma_multiply(self.brightness));
                        let mut shell = vec![at(-12., 27.), at(-9., 12.)];
                        for k in 0..=12 {
                            let a = k as f32 * std::f32::consts::PI / 12.;
                            shell.push(at(-9. * a.cos(), 12. - 9. * a.sin()));
                        }
                        shell.push(at(12., 27.));
                        p.add(egui::Shape::convex_polygon(
                            shell,
                            silver.gamma_multiply(power * 0.55),
                            rim,
                        ));
                        p.line_segment(
                            [at(-5., 10.), at(-6., 22.)],
                            Stroke::new(2., Color32::WHITE.gamma_multiply(power)),
                        );
                        p.line_segment(
                            [at(-13., 27.), at(13., 27.)],
                            Stroke::new(3., gold.gamma_multiply(power)),
                        );
                        glow(at(0., 30.), 36. + spread * 36., gold, power);
                        p.circle_filled(at(0., 31.), 3.8, gold.gamma_multiply(power));
                        p.add(egui::Shape::convex_polygon(
                            vec![
                                pivot,
                                pivot + vec2(12. * sign, -7.),
                                pivot + vec2(13. * sign, 4.),
                            ],
                            red.gamma_multiply(self.brightness),
                            Stroke::NONE,
                        ));
                    }
                    p.circle_filled(pivot, 4., gold.gamma_multiply(self.brightness));
                }
            }
        }
    }
}

/// Animate the background only, keeping labels and terminal cells crisp.
pub fn hover(ui: &egui::Ui, id: egui::Id, hot: bool) -> f32 {
    let glass = crate::theme::pal().glass;
    if !glass.enabled || glass.hover_opacity == 0.0 {
        return 0.0;
    }
    glass.hover_opacity
        * ui.ctx()
            .animate_bool_with_time(id.with("glass-hover"), hot, 0.14)
}

pub fn wash(accent: Color32, strength: f32) -> Color32 {
    accent
        .lerp_to_gamma(crate::theme::text(), 0.42)
        .gamma_multiply(strength)
}

pub fn icon(ui: &egui::Ui, r: egui::Rect, response: &egui::Response, radius: f32) {
    if !crate::theme::pal().glass.enabled {
        if response.hovered() {
            ui.painter().rect_filled(r, radius, crate::theme::hover());
        }
        return;
    }
    let amount = hover(ui, response.id, response.hovered() || response.has_focus());
    if amount > 0.0 {
        ui.painter()
            .rect_filled(r, radius, wash(crate::theme::accent(), amount));
        ui.painter().add(surface_reflection(
            r,
            radius,
            crate::theme::pal().glass.glass_reflection * amount * 4.0,
        ));
    }
}

/// Reserve a background before laying out the control so the reflection
/// never washes over its label, icon or keyboard focus ring.
pub fn button(
    ui: &mut egui::Ui,
    tint: Option<Color32>,
    draw: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    if !crate::theme::pal().glass.enabled {
        return draw(ui);
    }
    let painter = ui.painter().clone();
    let slot = painter.add(egui::Shape::Noop);
    let response = draw(ui);
    let r = response.rect;
    if r.width() < 4. || r.height() < 4. || !painter.is_visible() {
        return response;
    }
    let down = response.is_pointer_button_down_on();
    let strength = hover(ui, response.id, response.hovered() || response.has_focus());
    let dark = ui.visuals().dark_mode;
    let accent = tint.unwrap_or_else(crate::theme::accent);
    let body = if tint.is_some() {
        accent.gamma_multiply(0.30)
    } else if dark {
        Color32::from_white_alpha(35)
    } else {
        Color32::from_black_alpha(24)
    };
    painter.set(slot, button_surface(r, body, accent, strength, down));
    response
}

fn button_surface(
    r: egui::Rect,
    body: Color32,
    accent: Color32,
    strength: f32,
    down: bool,
) -> egui::Shape {
    let radius = 9.0_f32.min(r.height() * 0.5).min(r.width() * 0.5);
    let glass = crate::theme::pal().glass;
    let mut frame = egui::Frame::new().corner_radius(radius).fill(
        body.gamma_multiply(glass.button_opacity * 2.0)
            .blend(wash(accent, strength)),
    );
    if glass.button_border > 0.0 {
        frame = frame.stroke(Stroke::new(
            1.0,
            crate::theme::text().gamma_multiply(glass.button_border),
        ));
    }
    let surface = if down {
        frame
    } else {
        frame.shadow(egui::Shadow {
            offset: [0, 2],
            blur: 6,
            spread: 0,
            color: Color32::from_black_alpha(
                ((108.0 + 100.0 * strength) * glass.button_shadow) as u8,
            ),
        })
    };
    egui::Shape::Vec(vec![surface.paint(r), reflection(r, radius, strength)])
}

pub fn reflection(r: egui::Rect, radius: f32, strength: f32) -> egui::Shape {
    surface_reflection(
        r,
        radius,
        crate::theme::pal().glass.glass_reflection * (1.0 + 4.0 * strength),
    )
}

pub fn surface_reflection(r: egui::Rect, radius: f32, strength: f32) -> egui::Shape {
    let rect = r.shrink2(egui::vec2(radius, 0.0));
    let mut sheen = egui::Mesh::default();
    for (i, (t, alpha)) in [(0.0, 0), (0.22, 48), (0.65, 18), (1.0, 0)]
        .into_iter()
        .enumerate()
    {
        let x = rect.left() + t * rect.width();
        for dy in [0.0, 1.0] {
            sheen.colored_vertex(
                egui::pos2(x, rect.top() + dy),
                Color32::from_white_alpha((alpha as f32 * 2.0 * strength) as u8),
            );
        }
        if i > 0 {
            let k = i as u32 * 2;
            sheen.add_triangle(k - 2, k - 1, k);
            sheen.add_triangle(k - 1, k, k + 1);
        }
    }
    egui::Shape::mesh(sheen)
}

pub fn header_action(
    ui: &mut egui::Ui,
    label: &str,
    tint: Color32,
    primary: bool,
) -> egui::Response {
    button(ui, Some(tint), |ui| {
        let mut action = egui::Button::new(egui::RichText::new(label).strong());
        if crate::theme::pal().glass.enabled {
            action = action.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
        } else if primary {
            action = action.fill(crate::theme::darken(crate::theme::accent()));
        }
        ui.add(action)
    })
}

/// Full hit area for hand-painted controls such as Search and board cards.
pub fn control(
    ui: &egui::Ui,
    r: egui::Rect,
    response: &egui::Response,
    radius: f32,
    base: Color32,
) {
    let glass = crate::theme::pal().glass;
    if !glass.enabled {
        ui.painter().rect_filled(
            r,
            radius,
            if response.hovered() {
                crate::theme::hover()
            } else {
                base
            },
        );
        return;
    }
    let strength = hover(ui, response.id, response.hovered() || response.has_focus());
    let tint = wash(crate::theme::accent(), strength);
    ui.painter()
        .rect_filled(r, radius, glass.tint(base, 1.).blend(tint));
    ui.painter().add(reflection(r, radius, strength));
}

/// Retain the original layout, shortcuts and label when switching themes.
pub fn action(
    ui: &mut egui::Ui,
    widget: egui::Button<'_>,
    tint: Option<Color32>,
) -> egui::Response {
    if !crate::theme::pal().glass.enabled {
        return ui.add(widget);
    }
    button(ui, tint, |ui| {
        ui.add(widget.fill(Color32::TRANSPARENT).stroke(Stroke::NONE))
    })
}

pub fn enabled_action(
    ui: &mut egui::Ui,
    enabled: bool,
    widget: egui::Button<'_>,
    tint: Option<Color32>,
) -> egui::Response {
    if enabled {
        action(ui, widget, tint)
    } else {
        ui.add_enabled(false, widget)
    }
}
