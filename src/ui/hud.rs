use std::fmt::Write as _;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use super::ext::UiExt;
use super::style::*;
use super::tips::*;
use super::widgets::open_preview;
use crate::app::{AppData, PreviewPanel, Screen, SettingsPanel};
use crate::audio::AudioEngine;
use crate::difficulty;
use crate::game::{Gameplay, HUD_EDGE_MARGIN, begin_resume};

pub fn game_ui(mut contexts: EguiContexts, game: Option<Res<Gameplay>>, data: Option<Res<AppData>>, settings: Res<SettingsPanel>) {
  let (Some(game), Some(data)) = (game, data) else { return };
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  // The pause window keeps the frozen HUD visible; only the pause-opened
  // settings panel covers it entirely.
  if settings.open {
    return;
  }
  apply_contrast_style(ctx, &game.appearance);
  let intro = game.intro_alpha();
  if game.appearance.show_top_info && intro > 0.01 {
    let lane_count = data.chart.as_ref().map(|chart| chart.lane_count).unwrap_or(0);
    let mut sub = String::new();
    _ = write!(sub, "{} · ", difficulty::label(game.difficulty));
    game.appearance.write_lane_labels(lane_count, " ", &mut sub);
    // Keep the top-right info light like the rest of the HUD instead of
    // tinting it with the panel color, which can vanish over dark video.
    let title_color = egui::Color32::from_rgba_unmultiplied(246, 248, 255, (230.0 * intro) as u8);
    let sub_color = egui::Color32::from_rgba_unmultiplied(224, 232, 248, (185.0 * intro) as u8);
    // The screen info sits one shared HUD edge margin away from the top-right
    // corner, matching the world-space HUD inset.
    let screen = ctx.content_rect();
    let margin = egui::vec2(screen.width(), screen.height()) * HUD_EDGE_MARGIN;
    egui::Area::new(egui::Id::new("game-static")).anchor(egui::Align2::RIGHT_TOP, egui::vec2(-margin.x, margin.y)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
      ui.set_width(260.0);
      ui.with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
        ui.contrast_text(&game.title, 12.5, title_color, &game.appearance);
        ui.contrast_text(&sub, 11.0, sub_color, &game.appearance);
      });
    });
  }
  if let Some((text, color, alpha)) = game.popup() {
    let srgba = color.to_srgba();
    let popup_color = egui::Color32::from_rgba_unmultiplied((srgba.red * 255.0) as u8, (srgba.green * 255.0) as u8, (srgba.blue * 255.0) as u8, (srgba.alpha * alpha * 255.0) as u8);
    egui::Area::new(egui::Id::new("game-judgement")).anchor(egui::Align2::RIGHT_CENTER, egui::vec2(-70.0, 40.0)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
      ui.contrast_text(text, 34.0, popup_color, &game.appearance);
    });
  }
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
