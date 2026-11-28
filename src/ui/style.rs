use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::*;
use crate::app::{AppData, Appearance, TextContrast};
use crate::tuning::{Field, Origin};

pub(super) const ACCENT: egui::Color32 = egui::Color32::from_rgb(113, 214, 255);
pub(super) const GOLD: egui::Color32 = egui::Color32::from_rgb(255, 209, 128);
pub(super) const MUTED: egui::Color32 = egui::Color32::from_rgb(137, 145, 171);
pub(super) const TEXT: egui::Color32 = egui::Color32::from_rgb(232, 234, 245);
pub(super) const OKAY: egui::Color32 = egui::Color32::from_rgb(200, 234, 200);
pub(super) const DANGER: egui::Color32 = egui::Color32::from_rgb(255, 110, 122);

pub fn setup_egui_style(mut contexts: EguiContexts, mut done: Local<bool>) {
  if *done {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  let mut fonts = egui::FontDefinitions::default();
  fonts.font_data.insert("noto-cjk".into(), egui::FontData::from_static(include_bytes!("../../assets/fonts/NotoSansCJKsc-Regular.otf")).into());
  fonts.font_data.insert("noto-symbols".into(), egui::FontData::from_static(include_bytes!("../../assets/fonts/NotoSansSymbols2-Regular.ttf")).into());
  let proportional = fonts.families.entry(egui::FontFamily::Proportional).or_default();
  proportional.insert(0, "noto-symbols".into());
  proportional.insert(0, "noto-cjk".into());
  let monospace = fonts.families.entry(egui::FontFamily::Monospace).or_default();
  monospace.push("noto-cjk".into());
  monospace.push("noto-symbols".into());
  ctx.set_fonts(fonts);

  ctx.set_theme(egui::ThemePreference::Dark);
  let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
  style.visuals.dark_mode = true;
  style.visuals.panel_fill = egui::Color32::TRANSPARENT;
  // The custom windows draw their own frames; a visible window fill here keeps
  // tooltips and other popups readable.
  style.visuals.window_fill = egui::Color32::from_rgba_unmultiplied(8, 12, 20, 244);
  style.visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 50));
  style.visuals.extreme_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
  style.visuals.faint_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 12);
  style.visuals.code_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
  style.visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 14);
  style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 76);
  style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 96);
  style.visuals.widgets.active.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 112);
  style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 58));
  style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 44));
  style.visuals.window_shadow = egui::epaint::Shadow::NONE;
  style.visuals.popup_shadow = egui::epaint::Shadow::NONE;
  style.visuals.override_text_color = Some(TEXT);
  style.visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(113, 214, 255, 150);
  style.visuals.hyperlink_color = ACCENT;
  style.spacing.item_spacing = egui::vec2(8.0, 7.0);
  style.spacing.button_padding = egui::vec2(12.0, 7.0);
  style.spacing.slider_width = 220.0;
  style.spacing.tooltip_width = 300.0;
  ctx.set_style_of(egui::Theme::Dark, style.clone());
  ctx.set_style_of(egui::Theme::Light, style);
  *done = true;
}

pub(super) fn tint_color(tint: [f32; 3], alpha: f32) -> egui::Color32 {
  egui::Color32::from_rgba_unmultiplied((tint[0].clamp(0.0, 1.0) * 255.0) as u8, (tint[1].clamp(0.0, 1.0) * 255.0) as u8, (tint[2].clamp(0.0, 1.0) * 255.0) as u8, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Composites black under `color`, so the selected text-contrast mode also
/// darkens the menu and settings panels behind their labels.
pub(super) fn overlay_black(color: egui::Color32, alpha: f32) -> egui::Color32 {
  let alpha = alpha.clamp(0.0, 1.0);
  if alpha <= f32::EPSILON {
    return color;
  }
  let base = color.a() as f32 / 255.0;
  let out = alpha + base * (1.0 - alpha);
  if out <= f32::EPSILON {
    return egui::Color32::TRANSPARENT;
  }
  let scale = base * (1.0 - alpha) / out;
  egui::Color32::from_rgba_unmultiplied((color.r() as f32 * scale) as u8, (color.g() as f32 * scale) as u8, (color.b() as f32 * scale) as u8, (out * 255.0) as u8)
}

pub(super) fn contrast_floor(appearance: &Appearance) -> f32 {
  match appearance.text_contrast {
  TextContrast::None => 0.0,
  TextContrast::Shadow => appearance.text_background_alpha * 0.5,
  TextContrast::Background => appearance.text_background_alpha,
  }
}

pub(super) fn panel_frame(appearance: &Appearance) -> egui::Frame {
  let fill = overlay_black(tint_color(appearance.tint, appearance.panel_alpha), contrast_floor(appearance));
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(22)).corner_radius(18).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.28)))
}

pub(super) fn card(appearance: &Appearance) -> egui::Frame {
  let fill = overlay_black(tint_color(appearance.tint, appearance.panel_alpha * 0.55), contrast_floor(appearance) * 0.8);
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(12)).corner_radius(10).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.16)))
}

/// Opaque frame for modals that cover another egui screen. The normal panel
/// frame is intentionally translucent, which would let the menu text show
/// through the past-charts list.
pub(super) fn modal_frame(appearance: &Appearance) -> egui::Frame {
  let tint = appearance.tint;
  let fill = egui::Color32::from_rgb((8.0 + tint[0].clamp(0.0, 1.0) * 14.0) as u8, (12.0 + tint[1].clamp(0.0, 1.0) * 18.0) as u8, (20.0 + tint[2].clamp(0.0, 1.0) * 22.0) as u8);
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(22)).corner_radius(18).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.28)))
}

pub(super) fn apply_contrast_style(ctx: &egui::Context, appearance: &Appearance) {
  let color = match appearance.text_contrast {
  TextContrast::None => TEXT,
  TextContrast::Shadow | TextContrast::Background => egui::Color32::from_rgb(246, 248, 255),
  };
  ctx.style_mut_of(egui::Theme::Dark, |style| style.visuals.override_text_color = Some(color));
}

pub(super) fn heading(ui: &mut egui::Ui, text: impl Into<String>) {
  ui.label(egui::RichText::new(text).size(13.0).strong().color(egui::Color32::from_rgb(174, 184, 212)));
  ui.add_space(2.0);
}

pub(super) fn hint(ui: &mut egui::Ui, text: impl Into<String>) { ui.label(egui::RichText::new(text).size(11.5).color(MUTED)); }

/// One-line label that elides anything past `max_width`, keeping very long
/// titles and paths from widening fixed-size panels. The full text is shown on
/// hover.
pub(super) fn clipped_label(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>, rich: egui::RichText, max_width: f32) -> egui::Response {
  let width = max_width.min(ui.available_width()).max(1.0);
  let layout = egui::Layout::left_to_right(egui::Align::Center);
  let response = ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), layout, |ui| ui.add(egui::Label::new(rich).truncate())).inner;
  response.on_hover_text(text)
}

pub(super) fn section_separator(ui: &mut egui::Ui) {
  ui.add_space(4.0);
  let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
  ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(200, 220, 250, 120)));
  ui.add_space(3.0);
}

/// Starts a settings section. A separator is drawn before every heading except
/// the very first one.
pub(super) fn section(ui: &mut egui::Ui, text: &str, first: &mut bool) {
  if *first {
    *first = false;
  } else {
    section_separator(ui);
  }
  heading(ui, text);
}

pub(super) struct Tip {
  pub(super) title: &'static str,
  pub(super) detail: &'static str,
  pub(super) default: &'static str,
}

impl Tip {
  pub(super) const fn new(title: &'static str, detail: &'static str, default: &'static str) -> Self { Self { title, detail, default } }
}

/// Shows an option description when the widget is hovered or focused with Tab.
pub(super) fn explain(response: &egui::Response, tip: &Tip) {
  if !response.hovered() && !response.has_focus() {
    return;
  }
  egui::Tooltip::for_widget(response).show(|ui| {
    ui.set_max_width(320.0);
    ui.label(egui::RichText::new(tip.title).strong().color(ACCENT));
    ui.label(egui::RichText::new(tip.detail).size(12.0).color(TEXT));
    ui.label(egui::RichText::new(format!("默认：{}", tip.default)).size(11.0).color(MUTED));
  });
}

pub(super) fn label_tip(ui: &mut egui::Ui, text: &str, tip: &Tip) -> egui::Response {
  let response = ui.label(text);
  explain(&response, tip);
  response
}

pub(super) fn origin_color(origin: Origin) -> egui::Color32 {
  match origin {
  Origin::Default => MUTED,
  Origin::DefaultChart => ACCENT,
  Origin::Chart => GOLD,
  Origin::Manual => TEXT,
  }
}

/// Small chip showing where an option is inherited from. Clicking it lists the
/// four layers and applies the selected layer's value.
pub(super) fn source_chip(ui: &mut egui::Ui, data: &mut AppData, field: Field) -> bool {
  let current = data.origin(field);
  let label = egui::RichText::new(current.short()).size(9.5).color(origin_color(current));
  let has_chart = data.layers.chart.is_some();
  let mut switched = false;
  let response = ui.menu_button(label, |ui| {
    ui.set_max_width(280.0);
    ui.label(egui::RichText::new("继承来源").size(12.0).strong().color(ACCENT));
    for origin in Origin::ALL {
      let available = origin != Origin::Chart || has_chart;
      let text = if available { format!("{} · {}", origin.label(), origin.description()) } else { format!("{} · 未载入", origin.label()) };
      if ui.add_enabled(available, egui::Button::new(text).selected(current == origin)).clicked() {
        data.select_origin(field, origin);
        ui.close();
        switched = true;
      }
    }
  });
  response.response.on_hover_text(format!("来源：{}（{}）· 点击切换继承层", current.label(), current.description()));
  switched
}

pub(super) fn manual_on_change(data: &mut AppData, field: Field, response: &egui::Response) {
  if response.changed() {
    data.mark_manual(field);
  }
}

pub(super) fn menu_zoom(ctx: &egui::Context, windows: &Query<&Window, With<PrimaryWindow>>) {
  let Some(window) = windows.iter().next() else { return };
  let scale = (window.width() / 1000.0).min(window.height() / 740.0).clamp(0.55, 1.6);
  if (ctx.zoom_factor() - scale).abs() > 0.01 {
    ctx.set_zoom_factor(scale);
  }
}

pub(super) fn reset_zoom(ctx: &egui::Context) {
  if (ctx.zoom_factor() - 1.0).abs() > 0.001 {
    ctx.set_zoom_factor(1.0);
  }
}

/// Darkens the frozen gameplay behind the pause / pause-settings overlay so it
/// is obvious that the song is not running.
pub(super) fn pause_backdrop(ctx: &egui::Context) {
  egui::Area::new(egui::Id::new("pause-backdrop")).order(egui::Order::Background).fixed_pos(egui::Pos2::ZERO).interactable(false).show(ctx, |ui| {
    let rect = ctx.content_rect();
    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
  });
}

/// A key captured for a lane binding must not also activate the focused egui
/// widget (Space / Enter on the binding button, for example).
pub(super) fn consume_key_events(ctx: &egui::Context) { ctx.input_mut(|input| input.events.retain(|event| !matches!(event, egui::Event::Key { .. }))); }
