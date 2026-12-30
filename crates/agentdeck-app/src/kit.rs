//! The look shared by Settings, the space and pane editors and the theme editor: section
//! titles that read as titles, panels, pills and joined-button choices.

use crate::theme;
use eframe::egui::{self, RichText, Sense};

/// A section title that reads as one: an accent bar, a bold title and a line under it, with
/// room above, and a short grey hint.
pub fn section(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(4.0, 20.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, theme::accent());
        ui.add_space(2.0);
        ui.label(
            RichText::new(title)
                .size(theme::fs(17.0))
                .strong()
                .color(theme::text()),
        );
    });
    if !hint.is_empty() {
        ui.add_space(2.0);
        ui.label(RichText::new(hint).small().color(theme::muted()));
    }
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
}

/// The same title, as a row you click to fold or unfold what is under it. Whether it is open
/// is remembered for the session.
pub fn collapsing(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(("kit-collapsing", title));
    let mut is_open = ui.data_mut(|d| *d.get_persisted_mut_or(id, open));
    ui.add_space(10.0);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    crate::glass::icon(ui, rect, &resp, 6.0);
    // the accent bar, the title, and a chevron that turns when it is open
    let bar = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(8.0, 0.0),
        egui::vec2(4.0, 18.0),
    );
    p.rect_filled(bar, 2.0, theme::accent());
    p.text(
        rect.left_center() + egui::vec2(20.0, 0.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(theme::fs(16.0)),
        theme::text(),
    );
    let c = rect.right_center() - egui::vec2(16.0, 0.0);
    let (a, b, tip) = if is_open {
        (
            c + egui::vec2(-5.0, -2.5),
            c + egui::vec2(5.0, -2.5),
            c + egui::vec2(0.0, 3.0),
        )
    } else {
        (
            c + egui::vec2(-2.5, -5.0),
            c + egui::vec2(-2.5, 5.0),
            c + egui::vec2(3.0, 0.0),
        )
    };
    let stroke = egui::Stroke::new(1.8, theme::muted());
    p.line_segment([a, tip], stroke);
    p.line_segment([b, tip], stroke);
    if resp.clicked() {
        is_open = !is_open;
        ui.data_mut(|d| d.insert_persisted(id, is_open));
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() + 1.0,
        egui::Stroke::new(1.0, theme::muted().gamma_multiply(0.25)),
    );
    if is_open {
        ui.add_space(8.0);
        add(ui);
    }
}

/// A panel for a group of related controls.
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::card())
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(14))
}

/// A small label in a rounded outline: "On", "Off", "Waiting…".
pub fn status_pill(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.7)))
        .fill(color.gamma_multiply(0.15))
        .corner_radius(11.0)
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(color));
        });
}

/// Buttons that keep their size when hovered or pressed: egui grows them by a pixel, which in a
/// row of joined buttons looks like they wobble.
pub fn steady(ui: &mut egui::Ui) {
    let w = &mut ui.visuals_mut().widgets;
    w.hovered.expansion = 0.0;
    w.active.expansion = 0.0;
    w.inactive.expansion = 0.0;
    w.hovered.bg_stroke = egui::Stroke::NONE;
}

/// Choose one of a few options, drawn as joined buttons.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, items: &[(T, &str)]) {
    ui.horizontal(|ui| {
        steady(ui);
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, label) in items {
            let on = *value == *v;
            let glass = theme::pal().glass.enabled;
            let b = egui::Button::new(RichText::new(*label).color(if on {
                theme::text()
            } else {
                theme::muted()
            }))
            .fill(if on && !glass {
                theme::accent().gamma_multiply(0.4)
            } else {
                egui::Color32::TRANSPARENT
            })
            .stroke(egui::Stroke::new(
                if glass { 0.0 } else { 1.0 },
                if on {
                    theme::accent()
                } else {
                    theme::muted().gamma_multiply(0.4)
                },
            ))
            .corner_radius(8.0)
            .min_size(egui::vec2(96.0, 30.0));
            if crate::glass::button(ui, on.then(theme::accent), |ui| ui.add(b))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *value = *v;
            }
        }
    });
}

/// In a wrapping row, a button that no longer fits goes to the next line whole; inside the
/// glass's child ui it would else break its own text, a letter a line.
pub(crate) fn keep_whole(ui: &mut egui::Ui, text: &egui::WidgetText, pad: f32) {
    if !ui.layout().main_wrap() {
        return;
    }
    let galley = text.clone().into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    if galley.size().x + 2.0 * pad > ui.available_size_before_wrap().x {
        ui.end_row();
    }
}

/// A small button: less padding than a normal one, but as tall as it needs to be to click (egui's own
/// `small_button` has no padding above and below, which made thin slivers of buttons).
pub fn small_button(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let h = (ui.spacing().interact_size.y * 0.8).round();
    let text: egui::WidgetText = text.into();
    let pad = ui.spacing().button_padding;
    let pad = egui::vec2((pad.x * 0.7).round(), 2.0);
    keep_whole(ui, &text, pad.x);
    crate::glass::button(ui, None, |ui| {
        ui.scope(|ui| {
            glass_flat(ui);
            ui.spacing_mut().button_padding = pad;
            let b = egui::Button::new(text).wrap_mode(egui::TextWrapMode::Extend);
            ui.add(b.min_size(egui::vec2(0.0, h)))
        })
        .inner
    })
}

/// A button that matches the theme: with glass on, a glass surface behind a transparent button
/// (as the header's and the cards' action buttons); else a normal one.
pub fn button(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let text: egui::WidgetText = text.into();
    keep_whole(ui, &text, ui.spacing().button_padding.x);
    crate::glass::button(ui, None, |ui| {
        ui.scope(|ui| {
            glass_flat(ui);
            ui.add(egui::Button::new(text).wrap_mode(egui::TextWrapMode::Extend))
        })
        .inner
    })
}

/// [`button`] for a button that can be greyed out.
pub fn button_enabled(ui: &mut egui::Ui, enabled: bool, b: egui::Button) -> egui::Response {
    crate::glass::button(ui, None, |ui| {
        ui.scope(|ui| {
            glass_flat(ui);
            ui.add_enabled(enabled, b)
        })
        .inner
    })
}

/// With glass on, a button's own background goes (the glass surface is drawn behind it).
fn glass_flat(ui: &mut egui::Ui) {
    if crate::theme::pal().glass.enabled {
        crate::chrome::flat_buttons(ui);
    }
}

pub fn segmented_small<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, items: &[(T, &str)]) {
    ui.horizontal(|ui| {
        steady(ui);
        ui.spacing_mut().item_spacing.x = 2.0;
        for (v, label) in items {
            let on = *value == *v;
            let glass = theme::pal().glass.enabled;
            let b = egui::Button::new(RichText::new(*label).small().color(if on {
                theme::text()
            } else {
                theme::muted()
            }))
            .fill(if on && !glass {
                theme::accent().gamma_multiply(0.3)
            } else {
                egui::Color32::TRANSPARENT
            })
            .stroke(egui::Stroke::NONE)
            .corner_radius(6.0)
            .min_size(egui::vec2(0.0, 20.0));
            if crate::glass::button(ui, on.then(theme::accent), |ui| ui.add(b))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *value = *v;
            }
        }
    });
}

/// Is this ui inside a menu or a dropdown's list? Their entries stay flat.
fn in_popup(ui: &egui::Ui) -> bool {
    ui.stack()
        .iter()
        .any(|s| matches!(s.kind(), Some(egui::UiKind::Menu | egui::UiKind::Popup)))
}

/// The selectable items that follow the theme: with glass on, the picked one is a glass surface
/// like the buttons around it (the others stay plain, so a long list stays calm).
pub trait GlassUi {
    fn pick(&mut self, on: bool, text: impl Into<egui::WidgetText>) -> egui::Response;
    fn pick_value<T: PartialEq>(
        &mut self,
        current: &mut T,
        value: T,
        text: impl Into<egui::WidgetText>,
    ) -> egui::Response;
}

impl GlassUi for egui::Ui {
    fn pick(&mut self, on: bool, text: impl Into<egui::WidgetText>) -> egui::Response {
        let text: egui::WidgetText = text.into();
        if !on || !theme::pal().glass.enabled || in_popup(self) {
            return self.selectable_label(on, text);
        }
        crate::glass::button(self, Some(theme::accent()), |ui| {
            ui.scope(|ui| {
                crate::chrome::flat_buttons(ui);
                ui.visuals_mut().selection.bg_fill = egui::Color32::TRANSPARENT;
                ui.visuals_mut().selection.stroke.color = theme::text();
                ui.selectable_label(true, text)
            })
            .inner
        })
    }

    fn pick_value<T: PartialEq>(
        &mut self,
        current: &mut T,
        value: T,
        text: impl Into<egui::WidgetText>,
    ) -> egui::Response {
        let mut response = self.pick(*current == value, text);
        if response.clicked() && *current != value {
            *current = value;
            response.mark_changed();
        }
        response
    }
}

/// A dropdown that follows the theme: with glass on, its button is a glass surface.
pub trait GlassCombo {
    fn show_glass<R>(
        self,
        ui: &mut egui::Ui,
        list: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>>;
}

impl GlassCombo for egui::ComboBox<'_> {
    fn show_glass<R>(
        self,
        ui: &mut egui::Ui,
        list: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        if !theme::pal().glass.enabled {
            return self.show_ui(ui, list);
        }
        let style = ui.style().clone();
        let mut out = None;
        let response = crate::glass::button(ui, None, |ui| {
            ui.scope(|ui| {
                crate::chrome::flat_buttons(ui);
                let shown = self.show_ui(ui, |ui| {
                    // the list's entries keep their own look
                    ui.set_style(style);
                    list(ui)
                });
                out = shown.inner;
                shown.response
            })
            .inner
        });
        egui::InnerResponse::new(out, response)
    }
}

/// With glass on, `add`'s button as a glass surface (tinted when it is the picked one); else
/// just the button. For buttons that are placed or sized by hand.
/// In a wrapping row, start the next line when a button with this text wouldn't fit: the glass
/// look puts each button in a scope of its own, which takes the rest of the row and never wraps.
pub fn wrap_before(ui: &mut egui::Ui, text: &str) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let wide = galley.size().x + 2.0 * ui.spacing().button_padding.x;
    if ui.layout().main_wrap() && wide > ui.available_size_before_wrap().x {
        ui.end_row();
    }
}

pub fn glassed(
    ui: &mut egui::Ui,
    on: bool,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    crate::glass::button(ui, on.then(theme::accent), |ui| {
        ui.scope(|ui| {
            glass_flat(ui);
            add(ui)
        })
        .inner
    })
}
