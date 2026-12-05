use std::fmt::Write as _;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::open_preview;
use crate::app::{Appearance, FpsCounter, PreviewPanel, Screen, SettingsPanel, TextContrast};
use crate::audio::AudioEngine;
use crate::difficulty;
use crate::game::{Gameplay, JUDGE_Y, begin_resume};

/// Opacity of the gameplay text shadow, relative to the text itself.
const SHADOW_ALPHA: f32 = 0.72;
/// Vertical offset of the key hints below the judgement line, in world units.
const LANE_LABEL_Y: f32 = JUDGE_Y - 62.0;

pub fn game_ui(mut contexts: EguiContexts, game: Option<Res<Gameplay>>, fps: Res<FpsCounter>, cameras: Query<(&Camera, &GlobalTransform, &Projection), With<Camera2d>>, settings: Res<SettingsPanel>) {
  let Some(game) = game else { return };
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  // The pause window keeps the frozen HUD visible; only the pause-opened
  // settings panel covers it entirely.
  if settings.open {
    return;
  }
  apply_contrast_style(ctx, &game.appearance);
  let screen = ctx.content_rect();
  let scale = hud_scale(screen, &cameras);
  paint_hud(ctx, &game, &fps, &cameras, scale);
  if let Some((text, color, alpha)) = game.popup() {
    let appearance = &game.appearance;
    let margin = appearance.hud_margin.clamp(0.0, screen.width().min(screen.height()) * 0.5);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("game-judgement")));
    paint_text(&painter, egui::pos2(screen.right() - margin, screen.center().y + 40.0 * scale), egui::Align2::RIGHT_CENTER, text, 34.0 * scale, hud_color(color, alpha), appearance);
  }
}

/// Font sizes used to live in world units, so the HUD grew with the camera
/// area. Keep that visual scale while the margins themselves stay in logical
/// pixels, as configured by the window-margin slider.
fn hud_scale(screen: egui::Rect, cameras: &Query<(&Camera, &GlobalTransform, &Projection), With<Camera2d>>) -> f32 {
  cameras
    .iter()
    .find_map(|(_, _, projection)| match projection {
    Projection::Orthographic(ortho) => Some(ortho.area.height()),
    _ => None,
    })
    .filter(|height| *height > 1.0)
    .map_or(1.0, |height| (screen.height() / height).clamp(0.5, 3.0))
}

/// Paints every gameplay HUD field with egui so the glyphs stay sharp at the
/// native window scale. All fields are anchored to the same fixed window
/// margin, independent of the camera area used by the playfield.
fn paint_hud(ctx: &egui::Context, game: &Gameplay, fps: &FpsCounter, cameras: &Query<(&Camera, &GlobalTransform, &Projection), With<Camera2d>>, scale: f32) {
  let appearance = &game.appearance;
  let screen = ctx.content_rect();
  let margin = appearance.hud_margin.clamp(0.0, screen.width().min(screen.height()) * 0.5);
  let left = screen.left() + margin;
  let right = screen.right() - margin;
  let top = screen.top() + margin;
  let bottom = screen.bottom() - margin;
  let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("game-hud")));
  let mut value = String::with_capacity(64);

  value.clear();
  _ = write!(value, "SCORE {:07}", game.stats.score);
  let score = paint_text(&painter, egui::pos2(left, top), egui::Align2::LEFT_TOP, &value, 22.0 * scale, hud_color(Color::srgb(0.96, 0.94, 0.86), 1.0), appearance);

  value.clear();
  _ = write!(value, "{:.2}%", game.stats.accuracy() * 100.0);
  paint_text(&painter, egui::pos2(left, score.bottom() + 8.0 * scale), egui::Align2::LEFT_TOP, &value, 16.0 * scale, hud_color(Color::srgb(0.7, 0.82, 0.95), 1.0), appearance);

  if game.appearance.show_top_info {
    let alpha = game.intro_alpha();
    if alpha > 0.004 {
      let title = paint_text(&painter, egui::pos2(right, top), egui::Align2::RIGHT_TOP, &game.title, 12.5 * scale, hud_color(Color::srgb(0.96, 0.97, 1.0), 0.9 * alpha), appearance);
      value.clear();
      _ = write!(value, "{} · ", difficulty::label(game.difficulty));
      game.appearance.write_lane_labels(game.lanes.len(), " ", &mut value);
      paint_text(&painter, egui::pos2(right, title.bottom() + 3.0 * scale), egui::Align2::RIGHT_TOP, &value, 11.0 * scale, hud_color(Color::srgb(0.88, 0.91, 0.97), 0.72 * alpha), appearance);
    }
  }

  if game.appearance.show_key_labels {
    let alpha = 0.65 * game.intro_alpha();
    if alpha > 0.004
      && let Some((camera, transform, _)) = cameras.iter().next()
    {
      let lane_count = game.lanes.len();
      for lane in 0..lane_count {
        let Some(x) = game.lane_x(lane) else { continue };
        let Ok(position) = camera.world_to_viewport(transform, Vec3::new(x, LANE_LABEL_Y, 20.0)) else { continue };
        paint_text(&painter, egui::pos2(position.x, position.y), egui::Align2::CENTER_CENTER, game.appearance.lane_key_label(lane, lane_count), 20.0 * scale, hud_color(game.appearance.key_color_bevy(lane, lane_count), alpha), appearance);
      }
    }
  }

  if game.stats.combo >= 1 {
    value.clear();
    _ = write!(value, "{}", game.stats.combo);
    paint_text(&painter, egui::pos2(left, screen.center().y - 40.0 * scale), egui::Align2::LEFT_CENTER, &value, 58.0 * scale, hud_color(Color::WHITE, 1.0), appearance);
  }
  paint_text(&painter, egui::pos2(left, screen.center().y - 2.0 * scale), egui::Align2::LEFT_CENTER, "COMBO", 14.0 * scale, hud_color(Color::srgba(0.7, 0.8, 0.95, 0.55), 1.0), appearance);

  value.clear();
  if game.resuming {
    _ = write!(value, "{}", game.resume_countdown.max(0.0).ceil() as i32);
  } else if game.time < 0.0 {
    _ = write!(value, "{}", (-game.time).ceil() as i32);
  } else if game.time < 0.55 {
    value.push_str("GO");
  }
  if !value.is_empty() {
    paint_text(&painter, egui::pos2(screen.center().x, screen.center().y - 30.0 * scale), egui::Align2::CENTER_CENTER, &value, 84.0 * scale, hud_color(Color::srgba(0.85, 0.95, 1.0, 0.9), 1.0), appearance);
  }

  value.clear();
  _ = write!(value, "{:0.1}s / {:0.1}s   ×{:.2}", game.time.max(0.0), game.duration, game.rate);
  let progress = paint_text(&painter, egui::pos2(right, bottom), egui::Align2::RIGHT_BOTTOM, &value, 14.0 * scale, hud_color(Color::srgba(0.6, 0.68, 0.82, 0.7), 1.0), appearance);
  if game.appearance.show_fps {
    value.clear();
    _ = write!(value, "{:.0} FPS", fps.smoothed);
    paint_text(&painter, egui::pos2(right, progress.top() - 5.0 * scale), egui::Align2::RIGHT_BOTTOM, &value, 12.5 * scale, hud_color(Color::srgba(0.6, 0.68, 0.82, 0.65), 1.0), appearance);
  }
}

/// Lays out one HUD line at `position` and paints it with the configured
/// contrast treatment. Returns the text rectangle so stacked fields can follow
/// the real font metrics of the active UI font.
fn paint_text(painter: &egui::Painter, position: egui::Pos2, align: egui::Align2, text: &str, size: f32, color: egui::Color32, appearance: &Appearance) -> egui::Rect {
  let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), color);
  let rect = align.anchor_size(position, galley.size());
  match appearance.text_contrast {
  TextContrast::None => {}
  TextContrast::Shadow => {
    let offset = egui::vec2(size * 0.05, size * 0.05);
    let alpha = (SHADOW_ALPHA * color.a() as f32) as u8;
    painter.galley_with_override_text_color(rect.min + offset, galley.clone(), egui::Color32::from_black_alpha(alpha));
  }
  TextContrast::Background => {
    let alpha = (appearance.text_background_alpha.clamp(0.0, 1.0) * color.a() as f32) as u8;
    painter.rect_filled(rect.expand2(egui::vec2(size * 0.12, size * 0.04)), 2, egui::Color32::from_black_alpha(alpha));
  }
  }
  painter.galley(rect.min, galley, color);
  rect
}

fn hud_color(color: Color, alpha: f32) -> egui::Color32 {
  let color = color.to_srgba();
  let alpha = (color.alpha * alpha).clamp(0.0, 1.0);
  egui::Color32::from_rgba_unmultiplied((color.red * 255.0) as u8, (color.green * 255.0) as u8, (color.blue * 255.0) as u8, (alpha * 255.0) as u8)
}

pub fn pause_ui(mut contexts: EguiContexts, game: Option<ResMut<Gameplay>>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>, mut settings: ResMut<SettingsPanel>, mut preview: ResMut<PreviewPanel>) {
  let Some(mut game) = game else { return };
  if !game.paused || settings.open || preview.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  apply_contrast_style(ctx, &game.appearance);
  pause_backdrop(ctx);
  let mut resume = false;
  let mut open_settings = false;
  let mut open_preview_page = false;
  let mut leave = false;
  egui::Window::new("pause").title_bar(false).resizable(false).collapsible(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(480.0, 320.0)).frame(panel_frame(&game.appearance)).show(ctx, |ui| {
    ui.vertical_centered(|ui| {
      ui.label(egui::RichText::new("已暂停").size(26.0).strong().color(ACCENT));
      ui.add_space(6.0);
      ui.label(egui::RichText::new(format!("得分 {}   ·   连击 {}", game.stats.score, game.stats.combo)).size(14.0).color(TEXT));
      ui.label(egui::RichText::new(format!("{:.2}%   ·   {} 个音符", game.stats.accuracy() * 100.0, game.notes.len())).size(12.0).color(MUTED));
      ui.add_space(14.0);
      let width = ui.available_width();
      let continue_button = ui.add_sized([width, 38.0], egui::Button::new(egui::RichText::new("继续").size(15.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT));
      explain(&continue_button, &TIP_CONTINUE);
      if continue_button.clicked() {
        resume = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("选项").size(13.0))).clicked() {
        open_settings = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("外观与预览").size(13.0).strong().color(ACCENT))).clicked() {
        open_preview_page = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("回到菜单").size(13.0))).clicked() {
        leave = true;
      }
    });
  });
  if resume {
    begin_resume(&mut game, &audio);
  }
  if open_settings {
    game.paused = true;
    audio.pause();
    settings.open = true;
    settings.from_pause = true;
    settings.confirm_reset = false;
  }
  if open_preview_page {
    game.paused = true;
    game.preview = true;
    audio.pause();
    open_preview(&mut preview, true);
  }
  if leave {
    audio.stop();
    next.set(Screen::Menu);
  }
}
