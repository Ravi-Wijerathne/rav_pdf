//! Application dark/light theme styling (NFR-05.7).

use eframe::egui::{self, Color32, Stroke};

pub(crate) fn setup_custom_theme(ctx: &egui::Context, dark: bool) {
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = dark;

    if dark {
        visuals.panel_fill = Color32::from_rgb(24, 24, 27); // Zinc 900
        visuals.window_fill = Color32::from_rgb(32, 32, 36);
        visuals.faint_bg_color = Color32::from_rgb(39, 39, 42); // Zinc 800
        visuals.extreme_bg_color = Color32::from_rgb(18, 18, 20); // Canvas & input background
        visuals.code_bg_color = Color32::from_rgb(28, 28, 32);

        visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(63, 63, 70));
        visuals.window_rounding = egui::Rounding::same(8.0);
        visuals.menu_rounding = egui::Rounding::same(6.0);

        let rounding = egui::Rounding::same(5.0);

        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(30, 30, 34);
        visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(48, 48, 56));
        visuals.widgets.noninteractive.fg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(228, 228, 231));
        visuals.widgets.noninteractive.rounding = rounding;

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(39, 39, 44);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(58, 58, 66));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 220, 225));
        visuals.widgets.inactive.rounding = rounding;

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 52, 60);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(59, 130, 246));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.hovered.rounding = rounding;

        visuals.widgets.active.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(96, 165, 250));
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.active.rounding = rounding;

        visuals.widgets.open.bg_fill = Color32::from_rgb(44, 44, 50);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(59, 130, 246));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.open.rounding = rounding;

        visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(96, 165, 250));
    } else {
        visuals.panel_fill = Color32::from_rgb(241, 245, 249); // Slate 100
        visuals.window_fill = Color32::from_rgb(255, 255, 255);
        visuals.faint_bg_color = Color32::from_rgb(248, 250, 252); // Slate 50
        visuals.extreme_bg_color = Color32::from_rgb(226, 232, 240); // Slate 200
        visuals.code_bg_color = Color32::from_rgb(241, 245, 249);

        visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(203, 213, 225));
        visuals.window_rounding = egui::Rounding::same(8.0);
        visuals.menu_rounding = egui::Rounding::same(6.0);

        let rounding = egui::Rounding::same(5.0);

        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(248, 250, 252);
        visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(226, 232, 240));
        visuals.widgets.noninteractive.fg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(30, 41, 59));
        visuals.widgets.noninteractive.rounding = rounding;

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(255, 255, 255);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(203, 213, 225));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 23, 42));
        visuals.widgets.inactive.rounding = rounding;

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(238, 242, 246);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(37, 99, 235));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 23, 42));
        visuals.widgets.hovered.rounding = rounding;

        visuals.widgets.active.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(29, 78, 216));
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.active.rounding = rounding;

        visuals.widgets.open.bg_fill = Color32::from_rgb(241, 245, 249);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(37, 99, 235));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 23, 42));
        visuals.widgets.open.rounding = rounding;

        visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(29, 78, 216));
    }

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    ctx.set_style(style);
}
