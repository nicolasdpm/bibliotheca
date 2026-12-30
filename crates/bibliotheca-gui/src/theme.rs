//! Tokens visuais fiéis ao `DESIGN.md` (Dark Grafite estilo Zed + Light Papel Editorial).

use bibliotheca_core::AppTheme;
use egui::{Color32, Margin, Rounding, Stroke, Style, Visuals};

/// Paleta semântica ativa usada em todos os painéis e componentes.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_base: Color32,
    pub bg_panel: Color32,
    pub bg_surface: Color32,
    pub bg_hover: Color32,
    pub border_hairline: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent_primary: Color32,
    pub accent_primary_hover: Color32,
    pub accent_link: Color32,
    pub status_ok: Color32,
    pub status_warn: Color32,
    pub status_err: Color32,
    pub on_accent: Color32,
}

impl Palette {
    pub fn for_theme(theme: AppTheme) -> Self {
        match theme {
            AppTheme::DarkZed => Self {
                bg_base: Color32::from_rgb(0x14, 0x16, 0x1B),
                bg_panel: Color32::from_rgb(0x1A, 0x1D, 0x24),
                bg_surface: Color32::from_rgb(0x22, 0x26, 0x30),
                bg_hover: Color32::from_rgb(0x2A, 0x2F, 0x3C),
                border_hairline: Color32::from_rgb(0x2C, 0x31, 0x3D),
                border_strong: Color32::from_rgb(0x3A, 0x41, 0x52),
                text_primary: Color32::from_rgb(0xE6, 0xE8, 0xEE),
                text_secondary: Color32::from_rgb(0x9A, 0xA3, 0xB5),
                text_muted: Color32::from_rgb(0x69, 0x72, 0x85),
                accent_primary: Color32::from_rgb(0xC8, 0x9B, 0x54),
                accent_primary_hover: Color32::from_rgb(0xD7, 0xAC, 0x68),
                accent_link: Color32::from_rgb(0x5A, 0x86, 0xC8),
                status_ok: Color32::from_rgb(0x4F, 0xA8, 0x7B),
                status_warn: Color32::from_rgb(0xD4, 0x9B, 0x4B),
                status_err: Color32::from_rgb(0xD1, 0x5B, 0x5B),
                on_accent: Color32::from_rgb(0x14, 0x16, 0x1B),
            },
            AppTheme::LightPapel => Self {
                bg_base: Color32::from_rgb(0xF5, 0xF3, 0xEE),
                bg_panel: Color32::from_rgb(0xEC, 0xE8, 0xDF),
                bg_surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                bg_hover: Color32::from_rgb(0xE2, 0xDD, 0xD2),
                border_hairline: Color32::from_rgb(0xD8, 0xD2, 0xC5),
                border_strong: Color32::from_rgb(0xC2, 0xBA, 0xAA),
                text_primary: Color32::from_rgb(0x1D, 0x20, 0x26),
                text_secondary: Color32::from_rgb(0x55, 0x5C, 0x68),
                text_muted: Color32::from_rgb(0x7A, 0x82, 0x91),
                accent_primary: Color32::from_rgb(0x9B, 0x6E, 0x2B),
                accent_primary_hover: Color32::from_rgb(0x83, 0x5A, 0x1F),
                accent_link: Color32::from_rgb(0x2F, 0x5E, 0x9E),
                status_ok: Color32::from_rgb(0x2E, 0x7D, 0x56),
                status_warn: Color32::from_rgb(0xA6, 0x6B, 0x1A),
                status_err: Color32::from_rgb(0xB3, 0x3A, 0x3A),
                on_accent: Color32::WHITE,
            },
        }
    }
}

/// Aplica o tema sóbrio sem sombras borradas e com bordas hairline `1px`.
pub fn apply_theme(ctx: &egui::Context, theme: AppTheme) -> Palette {
    let pal = Palette::for_theme(theme);
    let mut visuals = match theme {
        AppTheme::DarkZed => Visuals::dark(),
        AppTheme::LightPapel => Visuals::light(),
    };

    visuals.window_fill = pal.bg_panel;
    visuals.panel_fill = pal.bg_panel;
    visuals.extreme_bg_color = pal.bg_base;
    visuals.faint_bg_color = pal.bg_surface;
    visuals.override_text_color = Some(pal.text_primary);
    visuals.hyperlink_color = pal.accent_link;

    visuals.selection.bg_fill = pal.accent_primary.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent_primary);

    visuals.widgets.noninteractive.bg_fill = pal.bg_panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border_hairline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.rounding = Rounding::same(4.0);

    visuals.widgets.inactive.bg_fill = pal.bg_surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border_hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.inactive.rounding = Rounding::same(4.0);

    visuals.widgets.hovered.bg_fill = pal.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.rounding = Rounding::same(4.0);

    visuals.widgets.active.bg_fill = pal.bg_hover;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent_primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.rounding = Rounding::same(4.0);

    visuals.window_rounding = Rounding::same(6.0);
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border_hairline);
    visuals.window_shadow = egui::epaint::Shadow::NONE;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(12.0);
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));

    ctx.set_style(style);
    pal
}

/// Helper para botão de ação primária (Âmbar Pergaminho).
pub fn primary_button(ui: &mut egui::Ui, pal: Palette, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(pal.on_accent)
            .strong()
            .size(12.5),
    )
    .fill(pal.accent_primary)
    .stroke(Stroke::new(1.0_f32, pal.accent_primary_hover))
    .rounding(Rounding::same(4.0));
    ui.add(btn)
}

/// Badge discreto sem bordas pesadas.
pub fn badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).size(11.0).strong());
        });
}
