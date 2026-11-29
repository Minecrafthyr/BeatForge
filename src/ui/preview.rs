//! Dedicated appearance / preview page, rendered by the real gameplay scene.

use bevy::prelude::*;
use bevy_egui::egui::scroll_area::ScrollBarVisibility::AlwaysVisible;
use bevy_egui::{EguiContexts, egui};

use super::ext::UiExt;
use super::style::*;
use super::tips::*;
use crate::app::{AppData, Appearance, FilePicker, LaneColorSet, PreviewPanel, PreviewSection, Screen, ScreenInfo};
use crate::audio::AudioEngine;
use crate::chart::NoteKind;
use crate::config::SoundChoice;
use crate::game::Gameplay;
use crate::tuning::Field;
use crate::{background, input};

pub(super) const TIP_HIT_TEST: Tip = Tip::new("打击效果", "点击测试按钮或按下列键，会在真实判定线上播放当前命中特效；打击音效音量不为 0 时同时发声，也会显示命中名称。", "—");

/// Feedback requests collected while the settings tab is drawn. They are played
/// after the UI so the audio engine is borrowed once for the whole frame.
#[derive(Default)]
pub(super) struct SoundPreview {
  /// Play the global style as a hit.
  pub(super) style: bool,
}

#[derive(Clone, Copy)]
pub(super) enum ColorKind {
  Background,
  Note,
  Key,
}

impl ColorKind {
  pub(super) fn field(self) -> Field {
    match self {
    Self::Background => Field::LaneBgColors,
    Self::Note => Field::LaneNoteColors,
    Self::Key => Field::LaneKeyColors,
    }
  }

  pub(super) fn tip(self) -> &'static Tip {
    match self {
    Self::Background => &TIP_LANE_BG_COLOR,
    Self::Note => &TIP_LANE_NOTE_COLOR,
    Self::Key => &TIP_LANE_KEY_COLOR,
    }
  }

  pub(super) fn get(self, appearance: &mut Appearance) -> &mut LaneColorSet {
    match self {
    Self::Background => &mut appearance.lane_colors,
    Self::Note => &mut appearance.note_colors,
    Self::Key => &mut appearance.key_colors,
    }
  }
}

pub(super) fn color_bytes(color: [f32; 3]) -> [u8; 3] { [(color[0] * 255.0) as u8, (color[1] * 255.0) as u8, (color[2] * 255.0) as u8] }

pub(super) fn color_floats(color: [u8; 3]) -> [f32; 3] { [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0] }

pub(super) fn kind_field(kind: NoteKind) -> Field {
  match kind {
  NoteKind::Pass => Field::NotePassColors,
  NoteKind::Hit => Field::NoteHitColors,
  NoteKind::Hold => Field::NoteHoldColors,
  }
}

/// Closes the page, committing a path edit made in the background tab.
fn close_preview(data: &mut AppData, panel: &mut PreviewPanel) {
  let path = data.background_input.trim().to_owned();
  if path != data.appearance.background_path {
    data.appearance.background_path.clone_from(&path);
    data.background_input = path;
    data.mark_manual(Field::BackgroundPath);
  }
  panel.open = false;
  panel.listening = None;
  panel.auto_test = false;
  if !panel.from_pause && data.dirty {
    data.regenerate();
  }
}

pub fn preview_ui(
  mut contexts: EguiContexts, mut data: ResMut<AppData>, picker: Res<FilePicker>, mut panel: ResMut<PreviewPanel>, keys: Res<ButtonInput<KeyCode>>, mut next: ResMut<NextState<Screen>>, screen_info: Res<ScreenInfo>,
  mut audio: NonSendMut<AudioEngine>, mut game: Option<ResMut<Gameplay>>, custom: Option<NonSend<background::CustomBackground>>,
) {
  if !panel.open {
    return;
  }
  audio.load_feedback_style(data.params.sound_style);
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  apply_contrast_style(ctx, &data.appearance);
  let typing = ctx.egui_wants_keyboard_input();

  let mut escape_consumed = false;
  let mut bound_this_frame = false;
  if let Some(lane) = panel.listening
    && let Some(key) = keys.get_just_pressed().copied().next()
  {
    if key == KeyCode::Escape {
      panel.listening = None;
      escape_consumed = true;
      consume_key_events(ctx);
    } else if input::key_name(key).is_some() {
      data.appearance.set_lane_key(lane, key);
      data.mark_manual(Field::LaneKeys);
      panel.listening = None;
      bound_this_frame = true;
      consume_key_events(ctx);
    }
  }

  // Turn lane keys into real gameplay hit feedback and keep the receptors lit.
  let mut tests = Vec::with_capacity(9);
  if let Some(game) = game.as_deref_mut() {
    let lanes = game.lanes.len();
    if !typing && panel.listening.is_none() {
      for lane in 0..lanes {
        let Some(key) = game.preview_lane_key(lane) else { continue };
        game.preview_pressed(lane, keys.pressed(key));
        if !bound_this_frame && keys.just_pressed(key) {
          tests.push(lane);
        }
      }
    }
  }
  if panel.auto_test {
    panel.auto_test = false;
    tests.push(data.params.total_lanes().clamp(1, 8) / 2);
  }

  let background_message = custom.as_deref().and_then(|background| background.message.as_deref());
  let mut close = false;
  let mut restart_progress = false;
  let mut sounds = SoundPreview::default();
  let mut sound_paths = SoundPathBuffers::default();

  if panel.compact {
    egui::Area::new(egui::Id::new("preview-compact")).fixed_pos(egui::pos2(16.0, 16.0)).show(ctx, |ui| {
      egui::Frame::new().fill(overlay_black(tint_color(data.appearance.tint, data.appearance.panel_alpha), contrast_floor(&data.appearance))).inner_margin(egui::Margin::same(8)).corner_radius(10).show(ui, |ui| {
        ui.horizontal(|ui| {
          if ui.button("显示设置").clicked() {
            panel.compact = false;
          }
          if ui.button("返回").clicked() {
            close = true;
          }
          ui.hint("按列键试打 · Esc 返回");
        });
      });
    });
  } else {
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new("beatforge-preview")).fixed_pos(screen.min).order(egui::Order::Foreground).show(ctx, |ui| {
      egui::Frame::new()
        .fill(overlay_black(tint_color(data.appearance.tint, data.appearance.panel_alpha), contrast_floor(&data.appearance)))
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::ZERO)
        .stroke(egui::Stroke::new(1.0, tint_color(data.appearance.tint, 0.28)))
        .show(ui, |ui| {
          ui.set_width(430.0);
          ui.set_min_height((screen.height() - 32.0).max(200.0));
          ui.horizontal(|ui| {
            ui.label(egui::RichText::new("外观与预览").size(22.0).strong().color(ACCENT));
            let info = ui.label(egui::RichText::new("ⓘ").size(13.0).color(MUTED));
            info.on_hover_text("整个画面就是实际游戏的渲染结果：同一套贴图、下落、判定线与 HUD，并使用当前曲目自动演示。修改立即生效；按列键或测试按钮可试打，不会记录成绩。");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
              if ui.button("返回").clicked() {
                close = true;
              }
              if ui.button("隐藏").clicked() {
                panel.compact = true;
              }
              let reset = ui.add(egui::Button::new(if panel.from_pause { "重新开始" } else { "重置进度" }));
              let reset = if panel.from_pause { reset.on_hover_text("重新生成已修改的谱面，并从头开始游玩") } else { reset.on_hover_text("回到曲目开头重新自动演示；清空本次预览进度与命中特效") };
              if reset.clicked() {
                restart_progress = true;
              }
            });
          });
          if panel.from_pause {
            ui.hint("暂停 · 分析改动会在返回时重新生成谱面并从头开始本局 · Esc 返回");
          } else {
            ui.hint("预览 · 自动演示曲目 · Esc 返回");
          }
          ui.add_space(4.0);
          ui.separator();
          ui.horizontal_wrapped(|ui| {
            for (section, label) in PreviewSection::ALL {
              ui.selectable_value(&mut panel.section, section, egui::RichText::new(label).size(12.0));
            }
          });
          ui.separator();
          egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(AlwaysVisible).show(ui, |ui| match panel.section {
          PreviewSection::Analysis =>
            if ui.analysis_tab(&mut data) {
              panel.chart_changed = true;
            },
          PreviewSection::Interface => ui.interface_tab(&mut data),
          PreviewSection::Background => ui.background_tab(&mut data, &picker, background_message, screen_info.max_edge),
          PreviewSection::Lanes => ui.lanes_tab(&mut data, &mut panel),
          PreviewSection::Display => ui.display_tab(&mut data),
          PreviewSection::Feedback => ui.feedback_tab(&mut data, &mut tests, &mut sounds, &mut sound_paths, &mut audio),
          });
        });
    });
  }

  if restart_progress {
    // Rebuild the whole run from the chart's first note; the menu preview keeps this page open, while the paused page closes and starts the new run.
    data.ensure_chart();
    panel.listening = None;
    panel.auto_test = false;
    panel.chart_changed = false;
    if panel.from_pause {
      panel.open = false;
      panel.restart_paused = false;
      if let Some(game) = game.as_deref_mut() {
        game.preview = false;
        game.clear_effects();
        game.paused = true;
      }
    }
    next.set(Screen::Game);
    return;
  }

  let escape = !escape_consumed && panel.listening.is_none() && !typing && ctx.input(|input| input.key_pressed(egui::Key::Escape));
  if close || escape {
    let from_pause = panel.from_pause;
    let chart_changed = panel.chart_changed;
    close_preview(&mut data, &mut panel);
    if let Some(game) = game.as_deref_mut() {
      game.preview = false;
      game.clear_effects();
      game.paused = from_pause;
    }
    if from_pause && chart_changed {
      // The paused run still holds the old chart; rebuild it from the first note but keep it paused.
      data.ensure_chart();
      panel.chart_changed = false;
      panel.restart_paused = true;
      next.set(Screen::Game);
    } else if !from_pause {
      next.set(Screen::Menu);
    }
    return;
  }

  audio.load_feedback_style(data.params.sound_style);
  let hit_volume = data.params.hit_volume(NoteKind::Hit);
  if sounds.style {
    audio.play_choice(hit_volume, NoteKind::Hit, &SoundChoice::Style(data.params.sound_style), data.params.sound_style);
  }
  if let Some(game) = game.as_deref_mut() {
    for lane in tests {
      game.preview_hit(lane);
    }
  }
  ctx.request_repaint();
}

/// Every note kind, in the order the page lists them.
pub(super) const KINDS: [NoteKind; 3] = [NoteKind::Pass, NoteKind::Hit, NoteKind::Hold];

/// Label for an assigned sound: a style name, or the custom file's name.
pub(super) fn sound_choice_label(choice: &SoundChoice) -> String {
  match choice {
  SoundChoice::Style(style) => style.label().to_owned(),
  SoundChoice::File { path } => std::path::Path::new(path.trim()).file_name().map_or_else(|| "（未选择文件）".to_owned(), |name| format!("文件 · {}", name.to_string_lossy())),
  }
}

/// Committed path-field text per note kind, so the edit box always matches the
/// assigned file and a lost focus never leaves a stale draft behind.
#[derive(Default)]
pub(super) struct SoundPathBuffers([String; 3]);

impl SoundPathBuffers {
  pub(super) fn get_mut(&mut self, kind: NoteKind) -> &mut String { &mut self.0[kind as usize] }
}

pub(super) fn normalize_range(range: &mut std::ops::Range<f32>) {
  range.start = range.start.clamp(20.0, 21_900.0);
  range.end = range.end.clamp(range.start + 1.0, 22_000.0);
}
