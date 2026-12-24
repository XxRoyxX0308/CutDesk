//! Colors, fonts and small drawing helpers.
//! The look comes from a real cutting desk: a green cutting mat and a yellow knife.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, Stroke, TextStyle,
    vec2,
};
use std::sync::Arc;

pub const DESK: Color32 = Color32::from_rgb(0x1C, 0x20, 0x1E);
pub const SHADE: Color32 = Color32::from_rgb(0x12, 0x15, 0x13);
pub const RAISED: Color32 = Color32::from_rgb(0x2B, 0x31, 0x2E);
pub const RAISED_HOVER: Color32 = Color32::from_rgb(0x38, 0x40, 0x3C);
pub const LINE: Color32 = Color32::from_rgb(0x36, 0x3D, 0x39);
pub const INK: Color32 = Color32::from_rgb(0xEC, 0xF0, 0xED);
pub const INK_SOFT: Color32 = Color32::from_rgb(0xA3, 0xAE, 0xA8);

pub const MAT: Color32 = Color32::from_rgb(0x1B, 0x4A, 0x3D);
pub const MAT_LINE: Color32 = Color32::from_rgb(0x2B, 0x5E, 0x4F);
pub const MAT_INK: Color32 = Color32::from_rgb(0xB9, 0xD6, 0xCB);
pub const CLIP: Color32 = Color32::from_rgb(0x0F, 0x2B, 0x23);
pub const WAVE: Color32 = Color32::from_rgb(0x7F, 0xBF, 0xA8);

/// Text clips look like strips of masking tape.
pub const TAPE: Color32 = Color32::from_rgb(0xE2, 0xD3, 0xAC);
pub const TAPE_INK: Color32 = Color32::from_rgb(0x2E, 0x27, 0x16);

pub const BLADE: Color32 = Color32::from_rgb(0xFF, 0xCF, 0x24);
pub const BLADE_HOVER: Color32 = Color32::from_rgb(0xFF, 0xDC, 0x5C);
pub const ON_BLADE: Color32 = Color32::from_rgb(0x24, 0x1D, 0x00);
pub const ALERT: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x75);
pub const ALERT_FILL: Color32 = Color32::from_rgb(0x5A, 0x24, 0x1C);

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    // Also makes the title bar of the window dark.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(12.5)),
            (TextStyle::Body, regular(15.0)),
            (TextStyle::Button, regular(15.0)),
            (TextStyle::Heading, bold(21.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.35;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 34.0;
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.slider_rail_height = 4.0;

        let v = &mut style.visuals;
        v.panel_fill = DESK;
        v.window_fill = DESK;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = SHADE;
        v.override_text_color = None;
        v.weak_text_color = Some(INK_SOFT);
        v.selection.bg_fill = BLADE;
        v.selection.stroke = Stroke::new(1.0, ON_BLADE);
        v.slider_trailing_fill = true;
        v.disabled_alpha = 0.4;

        let set = |w: &mut egui::style::WidgetVisuals, fill: Color32, edge: Color32| {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.5, INK);
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.0;
        };
        set(&mut v.widgets.noninteractive, DESK, LINE);
        set(&mut v.widgets.inactive, RAISED, RAISED);
        set(&mut v.widgets.hovered, RAISED_HOVER, RAISED_HOVER);
        set(&mut v.widgets.active, LINE, BLADE);
        set(&mut v.widgets.open, RAISED_HOVER, RAISED_HOVER);
    });
}

/// Windows fonts: Segoe UI for Latin letters, Microsoft JhengHei for Chinese,
/// Yu Gothic for Japanese and Malgun Gothic for Korean.
/// They are needed even in English mode, because file names and subtitles can contain them.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::Path::new(&windows).join("Fonts");
    let mut load = |file: &str| {
        let bytes = std::fs::read(folder.join(file)).ok()?;
        fonts.font_data.insert(file.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        Some(file.to_owned())
    };
    let regular: Vec<String> = ["segoeui.ttf", "msjh.ttc", "YuGothR.ttc", "malgun.ttf"].into_iter().filter_map(&mut load).collect();
    let bold: Vec<String> = ["seguisb.ttf", "msjhbd.ttc"].into_iter().filter_map(&mut load).collect();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let icons = "phosphor".to_owned();
    for (family, names) in
        [(FontFamily::Proportional, regular), (FontFamily::Name("bold".into()), bold)]
    {
        let list = names.into_iter().chain([icons.clone()]).chain(fallback.clone()).collect();
        fonts.families.insert(family, list);
    }
    fonts
}

/// The one button on screen that matters most.
pub fn primary_button(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (w, fill) in [
            (&mut widgets.inactive, BLADE),
            (&mut widgets.hovered, BLADE_HOVER),
            (&mut widgets.active, BLADE_HOVER),
        ] {
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, fill);
            w.fg_stroke = Stroke::new(1.5, ON_BLADE);
        }
        let text = egui::RichText::new(text).font(bold(15.0));
        ui.add(egui::Button::new(text).min_size(egui::vec2(0.0, 34.0)))
    })
    .inner
}

/// Gives an icon button a name for screen readers, and a tooltip.
pub fn named(response: egui::Response, name: &str, hint: &str) -> egui::Response {
    let enabled = response.enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response.on_hover_text(hint)
}

/// Paints the grid of a cutting mat, lined up so that a line passes through `origin`.
pub fn paint_mat(painter: &egui::Painter, rect: egui::Rect, origin: egui::Pos2, step: f32) {
    painter.rect_filled(rect, 0, MAT);
    let stroke = Stroke::new(1.0, MAT_LINE);
    let first = |from: f32, origin: f32| origin + ((from - origin) / step).ceil() * step;
    let mut x = first(rect.left(), origin.x);
    while x < rect.right() {
        painter.vline(x, rect.y_range(), stroke);
        x += step;
    }
    let mut y = first(rect.top(), origin.y);
    while y < rect.bottom() {
        painter.hline(rect.x_range(), y, stroke);
        y += step;
    }
}

/// 75.25 -> "1:15.2"
pub fn time_label(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0 + 1e-6).floor() as u64;
    let (hours, minutes) = (tenths / 36000, tenths / 600 % 60);
    let rest = format!("{:02}.{}", tenths / 10 % 60, tenths % 10);
    if hours > 0 { format!("{hours}:{minutes:02}:{rest}") } else { format!("{minutes}:{rest}") }
}

/// A bar with the percentage below it, and room for more behind that.
pub fn progress_bar(ui: &mut egui::Ui, progress: f32, more: impl FnOnce(&mut egui::Ui)) {
    ui.add(
        egui::ProgressBar::new(progress)
            .desired_height(12.0)
            .corner_radius(6)
            .fill(BLADE),
    );
    ui.horizontal(|ui| {
        let percent = format!("{:.0}%", progress * 100.0);
        ui.label(RichText::new(percent).font(bold(15.0)).color(INK));
        more(ui);
    });
}

/// A row of dialog buttons, the main one at the right.
pub fn buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add);
}

#[cfg(test)]
mod tests {
    #[test]
    fn time_labels() {
        assert_eq!(super::time_label(0.0), "0:00.0");
        assert_eq!(super::time_label(75.25), "1:15.2");
        assert_eq!(super::time_label(3599.99), "59:59.9");
        assert_eq!(super::time_label(3661.5), "1:01:01.5");
    }
}
