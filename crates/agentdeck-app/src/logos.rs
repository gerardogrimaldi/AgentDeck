//! The agents' own logos (from `assets/agents`), drawn wherever AgentDeck names an agent.
//! Each is its owner's trademark, used only to identify their product.

use crate::theme;
use agentdeck_core::setup::Setup;
use eframe::egui::{self, Color32, Rect, Vec2};

/// The SVG, and whether it is one color (those take the text color).
fn source(agent: Setup) -> (&'static str, bool) {
    match agent {
        Setup::Claude => (
            include_str!("../../../assets/agents/claudecode-color.svg"),
            false,
        ),
        Setup::Codex => (
            include_str!("../../../assets/agents/codex-color.svg"),
            false,
        ),
        Setup::Antigravity => (
            include_str!("../../../assets/agents/antigravity-color.svg"),
            false,
        ),
        Setup::Gemini => (
            include_str!("../../../assets/agents/geminicli-color.svg"),
            false,
        ),
        Setup::Copilot => (
            include_str!("../../../assets/agents/githubcopilot.svg"),
            true,
        ),
        Setup::OpenCode => (include_str!("../../../assets/agents/opencode.svg"), true),
        Setup::Ollama => (include_str!("../../../assets/agents/ollama.svg"), true),
    }
}

/// Draw `agent`'s logo filling the square `rect`.
pub fn paint(p: &egui::Painter, rect: Rect, agent: Setup) {
    let (svg, one_color) = source(agent);
    let px = (rect.width() * p.ctx().pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::unique(("agent-logo", agent.program(), px));
    let made: Option<egui::TextureHandle> = p.ctx().data(|d| d.get_temp(id));
    let Some(tex) = made.or_else(|| {
        let image = render(&svg.replace("currentColor", "#fff"), px)?;
        let t = p
            .ctx()
            .load_texture("agent-logo", image, egui::TextureOptions::LINEAR);
        p.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        Some(t)
    }) else {
        return;
    };
    let tint = if one_color {
        theme::text()
    } else {
        Color32::WHITE
    };
    p.image(
        tex.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

/// The logo as a widget of `side` points.
pub fn show(ui: &mut egui::Ui, agent: Setup, side: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    paint(ui.painter(), rect, agent);
}

/// `agent`'s logo, then whatever `add` draws (a name, a choice).
pub fn beside<R>(ui: &mut egui::Ui, agent: Setup, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        show(ui, agent, 16.0);
        add(ui)
    })
    .inner
}

/// The picture at `px` pixels a side.
fn render(svg: &str, px: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &Default::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    let size = tree.size();
    let scale = px as f32 / size.width().max(size.height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pm.as_mut(),
    );
    Some(egui::ColorImage::from_rgba_premultiplied(
        [px as usize, px as usize],
        pm.data(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_logo_draws_something() {
        for agent in agentdeck_core::setup::ALL {
            let image = render(&source(agent).0.replace("currentColor", "#fff"), 32)
                .unwrap_or_else(|| panic!("{agent:?}"));
            assert!(
                image.pixels().iter().any(|c| c.a() > 0),
                "{agent:?} is empty"
            );
        }
    }
}
