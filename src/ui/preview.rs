//! Dedicated appearance / preview page, rendered by the real gameplay scene.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::*;
use crate::app::{AppData, Appearance, BackgroundFit, FilePicker, HitEffect, LaneColorSet, LaneStyle, PreviewPanel, PreviewSection, Screen, ScreenInfo, TextContrast, VideoResolution};
use crate::audio::AudioEngine;
use crate::chart::NoteKind;
use crate::config::{BandGain, BandGate, NoteSoundMap, SoundChoice, SoundStyle};
use crate::game::Gameplay;
use crate::tuning::{Field, Origin};
use crate::{background, input};

const TIP_HIT_TEST: Tip = Tip::new("打击效果", "点击测试按钮或按下列键，会在真实判定线上播放当前命中特效；命中音效开启时同时发声，也会显示命中名称。", "—");

/// Feedback requests collected while the settings tab is drawn. They are played
/// after the UI so the immutable audio engine can be borrowed for the whole frame.
#[derive(Default)]
struct SoundPreview {
  /// Play the global style as a hit.
  style: bool,
}

#[derive(Clone, Copy)]
enum ColorKind {
  Background,
  Note,
  Key,
}

impl ColorKind {
  fn field(self) -> Field {
    match self {
    Self::Background => Field::LaneBgColors,
    Self::Note => Field::LaneNoteColors,
    Self::Key => Field::LaneKeyColors,
    }
  }

  fn tip(self) -> &'static Tip {
    match self {
    Self::Background => &TIP_LANE_BG_COLOR,
    Self::Note => &TIP_LANE_NOTE_COLOR,
    Self::Key => &TIP_LANE_KEY_COLOR,
    }
  }

  fn get(self, appearance: &mut Appearance) -> &mut LaneColorSet {
    match self {
    Self::Background => &mut appearance.lane_colors,
    Self::Note => &mut appearance.note_colors,
    Self::Key => &mut appearance.key_colors,
    }
  }
}

fn color_bytes(color: [f32; 3]) -> [u8; 3] { [(color[0] * 255.0) as u8, (color[1] * 255.0) as u8, (color[2] * 255.0) as u8] }

fn color_floats(color: [u8; 3]) -> [f32; 3] { [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0] }

fn kind_field(kind: NoteKind) -> Field {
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
  mut contexts: EguiContexts, mut data: ResMut<AppData>, picker: Res<FilePicker>, mut panel: ResMut<PreviewPanel>, keys: Res<ButtonInput<KeyCode>>, mut next: ResMut<NextState<Screen>>, screen_info: Res<ScreenInfo>, audio: NonSend<AudioEngine>,
  mut game: Option<ResMut<Gameplay>>, custom: Option<NonSend<background::CustomBackground>>,
) {
  if !panel.open {
    return;
  }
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
    let lanes = game.preview_lane_count();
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
          hint(ui, "按列键试打 · Esc 返回");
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
              let reset = ui.add_enabled(!panel.from_pause, egui::Button::new("重置进度"));
              let reset =
                if panel.from_pause { reset.on_disabled_hover_text("暂停中打开预览时不重置进度；返回后可继续游玩") } else { reset.on_hover_text("回到曲目开头重新自动演示；清空本次预览进度与命中特效") };
              if reset.clicked() {
                restart_progress = true;
              }
            });
          });
          if panel.from_pause {
            hint(ui, "暂停中 · 实际游戏画面 · 修改立即应用 · Esc 返回");
          } else {
            hint(ui, "实际游戏渲染 · 自动演示当前曲目 · Esc 返回");
          }
          ui.add_space(4.0);
          ui.separator();
          ui.horizontal_wrapped(|ui| {
            for (section, label) in PreviewSection::ALL {
              ui.selectable_value(&mut panel.section, section, egui::RichText::new(label).size(12.0));
            }
          });
          ui.separator();
          egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| match panel.section {
          PreviewSection::Analysis => analysis_tab(ui, &mut data, panel.from_pause),
          PreviewSection::Interface => interface_tab(ui, &mut data),
          PreviewSection::Background => background_tab(ui, &mut data, &picker, background_message, screen_info.max_edge),
          PreviewSection::Lanes => lanes_tab(ui, &mut data, &mut panel),
          PreviewSection::Display => display_tab(ui, &mut data),
          PreviewSection::Feedback => feedback_tab(ui, &mut data, &mut tests, &mut sounds, &mut sound_paths, audio.as_ref()),
          });
        });
    });
  }

  if restart_progress && !panel.from_pause {
    // Re-enter the gameplay state so the whole preview run (clock, notes,
    // audio and video) is rebuilt from the chart's first note. Analysis edits
    // only mark the chart dirty, so regenerate it first or the restarted run
    // would keep playing the old chart. The panel stays open and keeps its
    // selected section.
    data.ensure_chart();
    panel.listening = None;
    panel.auto_test = false;
    next.set(Screen::Game);
    return;
  }

  let escape = !escape_consumed && panel.listening.is_none() && !typing && ctx.input(|input| input.key_pressed(egui::Key::Escape));
  if close || escape {
    let from_pause = panel.from_pause;
    close_preview(&mut data, &mut panel);
    if let Some(game) = game.as_deref_mut() {
      game.preview = false;
      game.clear_effects();
      game.paused = from_pause;
    }
    if !from_pause {
      next.set(Screen::Menu);
    }
    return;
  }

  let hit_volume = (data.params.playback_volume() * 0.45).clamp(0.0, 1.0);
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

fn analysis_tab(ui: &mut egui::Ui, data: &mut AppData, from_pause: bool) {
  heading(ui, "分析");
  if from_pause {
    hint(ui, "暂停中无法调整分析选项；返回后可继续游玩。");
  }
  ui.add_enabled_ui(!from_pause, |ui| {
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::MergeChannels);
      label_tip(ui, "声道合并", &TIP_CHANNELS);
      let max = data.max_source_channels();
      let response = ui.add(egui::DragValue::new(&mut data.params.merge_channels).range(1..=max).speed(0.1));
      explain(&response, &TIP_CHANNELS);
      if response.changed() {
        data.mark_manual(Field::MergeChannels);
      }
    });
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::LanesPerChannel);
      label_tip(ui, "每声道列数", &TIP_LANES);
      let response = ui.add(egui::DragValue::new(&mut data.params.lanes_per_channel).range(1..=4).speed(0.1));
      explain(&response, &TIP_LANES);
      if response.changed() {
        data.mark_manual(Field::LanesPerChannel);
      }
    });
    hint(ui, format!("实际 {} 列，每声道 {} 列（总上限 8）", data.params.total_lanes(), data.params.effective_lanes_per_channel()));
    ui.add_space(4.0);

    let mut gain_changed = false;
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::GainBands);
      label_tip(ui, "倍率频段", &TIP_GAIN_BANDS);
      let response = ui.button("恢复默认频段");
      explain(&response, &TIP_GAIN_BANDS);
      if response.clicked() {
        data.params.gain_bands.clone_from(&data.layers.default_chart.params.gain_bands);
        data.params.gate_bands.clone_from(&data.layers.default_chart.params.gate_bands);
        data.origins.insert(Field::GainBands, Origin::DefaultChart);
        data.origins.insert(Field::GateBands, Origin::DefaultChart);
        data.dirty = true;
      }
    });
    let mut remove_gain = None;
    for (index, band) in data.params.gain_bands.iter_mut().enumerate() {
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{index}")).size(10.0).color(MUTED));
        let response = ui.add(egui::DragValue::new(&mut band.range.start).range(20.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        ui.label("–");
        let response = ui.add(egui::DragValue::new(&mut band.range.end).range(21.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        ui.label("Hz  ×");
        let response = ui.add(egui::DragValue::new(&mut band.gain).range(0.0..=2.0).speed(0.01).fixed_decimals(2));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        if ui.small_button("×").clicked() {
          remove_gain = Some(index);
        }
      });
      let before = band.range.clone();
      normalize_range(&mut band.range);
      if before != band.range {
        gain_changed = true;
      }
    }
    if let Some(index) = remove_gain {
      data.params.gain_bands.remove(index);
      gain_changed = true;
    }
    let response = ui.small_button("+ 倍率频段");
    explain(&response, &TIP_GAIN_BANDS);
    if response.clicked() {
      data.params.gain_bands.push(BandGain::new(4000.0, 8000.0, 0.8));
      gain_changed = true;
    }
    if gain_changed {
      data.mark_manual(Field::GainBands);
    }
    ui.add_space(6.0);

    let mut gate_changed = false;
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::GateBands);
      label_tip(ui, "阈值频段", &TIP_GATE_BANDS);
    });
    let mut remove_gate = None;
    for (index, band) in data.params.gate_bands.iter_mut().enumerate() {
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{index}")).size(10.0).color(MUTED));
        let response = ui.add(egui::DragValue::new(&mut band.range.start).range(20.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        ui.label("–");
        let response = ui.add(egui::DragValue::new(&mut band.range.end).range(21.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        ui.label("Hz  ≥");
        let response = ui.add(egui::DragValue::new(&mut band.threshold).range(0.0..=1.0).speed(0.01).fixed_decimals(2));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        if ui.small_button("×").clicked() {
          remove_gate = Some(index);
        }
      });
      let before = band.range.clone();
      normalize_range(&mut band.range);
      if before != band.range {
        gate_changed = true;
      }
    }
    if let Some(index) = remove_gate {
      data.params.gate_bands.remove(index);
      gate_changed = true;
    }
    let response = ui.small_button("+ 阈值频段");
    explain(&response, &TIP_GATE_BANDS);
    if response.clicked() {
      data.params.gate_bands.push(BandGate::new(4000.0, 8000.0, 0.5));
      gate_changed = true;
    }
    if gate_changed {
      data.mark_manual(Field::GateBands);
    }
    hint(ui, "分析选项会改变谱面生成；重置进度或离开本页后自动重新生成谱面。");
  });
}

fn interface_tab(ui: &mut egui::Ui, data: &mut AppData) {
  heading(ui, "界面");
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::Tint);
    let mut rgb = color_bytes(data.appearance.tint);
    let response = ui.color_edit_button_srgb(&mut rgb);
    explain(&response, &TIP_TINT);
    if response.changed() {
      data.appearance.tint = color_floats(rgb);
      data.mark_manual(Field::Tint);
    }
    label_tip(ui, "界面颜色", &TIP_TINT);
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::PanelAlpha);
    let response = ui.add(egui::Slider::new(&mut data.appearance.panel_alpha, 0.0..=1.0).text("面板不透明度").fixed_decimals(2));
    explain(&response, &TIP_PANEL_ALPHA);
    manual_on_change(data, Field::PanelAlpha, &response);
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::TextContrast);
    label_tip(ui, "文字对比度", &TIP_TEXT_CONTRAST);
    for (kind, label) in TextContrast::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.text_contrast, kind, label);
      explain(&response, &TIP_TEXT_CONTRAST);
      manual_on_change(data, Field::TextContrast, &response);
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::TextBgAlpha);
    let response = ui.add_enabled(data.appearance.text_contrast == TextContrast::Background, egui::Slider::new(&mut data.appearance.text_background_alpha, 0.1..=0.9).text("文字底色强度").fixed_decimals(2));
    explain(&response, &TIP_TEXT_BG_ALPHA);
    manual_on_change(data, Field::TextBgAlpha, &response);
  });
  hint(ui, "面板与文字对比度会立即作用于本页、菜单、选项与游玩 HUD。");
}

fn background_tab(ui: &mut egui::Ui, data: &mut AppData, picker: &FilePicker, message: Option<&str>, screen_edge: u32) {
  heading(ui, "背景");
  ui.horizontal(|ui| {
    if source_chip(ui, data, Field::BackgroundPath) {
      let background = data.appearance.background_path.clone();
      data.background_input = background;
    }
  });
  ui.horizontal(|ui| {
    let response = ui.add_sized([ui.available_width() - 84.0, 22.0], egui::TextEdit::singleline(&mut data.background_input).hint_text("留空则透明"));
    explain(&response, &TIP_BACKGROUND_PATH);
    let entered = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if response.lost_focus() || entered {
      data.appearance.background_path = data.background_input.trim().to_owned();
      let background = data.appearance.background_path.clone();
      data.background_input = background;
      data.mark_manual(Field::BackgroundPath);
    }
    let browse = ui.button("浏览…");
    explain(&browse, &TIP_BACKGROUND_PATH);
    if browse.clicked() {
      picker.open_background();
    }
  });
  if let Some(message) = message {
    ui.label(egui::RichText::new(message).size(11.5).color(DANGER));
  }
  hint(ui, "支持任意分辨率的图片、GIF 动图与视频；会按原始比例适配并自动循环。输入框失去焦点后立即生效。");
  ui.add_space(4.0);
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::BackgroundFit);
    label_tip(ui, "画面适配", &TIP_BACKGROUND_FIT);
    for (fit, label) in BackgroundFit::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.background_fit, fit, label);
      explain(&response, &TIP_BACKGROUND_FIT);
      manual_on_change(data, Field::BackgroundFit, &response);
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::VideoResolution);
    label_tip(ui, "最大解码分辨率", &TIP_VIDEO_RESOLUTION);
  });
  ui.horizontal_wrapped(|ui| {
    for (resolution, label) in VideoResolution::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.video_resolution, resolution, label);
      explain(&response, &TIP_VIDEO_RESOLUTION);
      manual_on_change(data, Field::VideoResolution, &response);
    }
  });
  if data.appearance.video_resolution == VideoResolution::Screen {
    hint(ui, format!("当前屏幕最长边 {screen_edge} px；视频超过此尺寸时等比缩小。"));
  }
  ui.add_space(4.0);
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::BackdropAlpha);
    let response = ui.add(egui::Slider::new(&mut data.appearance.backdrop_alpha, 0.0..=1.0).text("底色叠加").fixed_decimals(2));
    explain(&response, &TIP_BACKDROP);
    manual_on_change(data, Field::BackdropAlpha, &response);
  });
  hint(ui, "提高底色叠加可以压暗背景图、GIF 或视频；画面会同步显示。");
}

fn lanes_tab(ui: &mut egui::Ui, data: &mut AppData, panel: &mut PreviewPanel) {
  let lanes = data.params.total_lanes().clamp(1, 8);
  heading(ui, "音符列");
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::LaneStyle);
    label_tip(ui, "背景样式", &TIP_LANE_STYLE);
    for (style, label) in LaneStyle::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.lane_style, style, label);
      explain(&response, &TIP_LANE_STYLE);
      manual_on_change(data, Field::LaneStyle, &response);
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::LaneAlpha);
    let response = ui.add(egui::Slider::new(&mut data.appearance.lane_alpha, 0.0..=1.0).text("音符列不透明度").fixed_decimals(2));
    explain(&response, &TIP_LANE_ALPHA);
    manual_on_change(data, Field::LaneAlpha, &response);
  });
  lane_color_editor(ui, data, ColorKind::Background);
  lane_color_editor(ui, data, ColorKind::Key);
  lane_color_editor(ui, data, ColorKind::Note);
  section_separator(ui);
  heading(ui, "音符");
  hint(ui, "每类音符可跟随列颜色、统一纯色，或逐列单独指定；逐列颜色优先于列的基础音符颜色。");
  note_kind_color_editor(ui, data, NoteKind::Pass, "经过");
  note_kind_color_editor(ui, data, NoteKind::Hit, "打击");
  note_kind_color_editor(ui, data, NoteKind::Hold, "长按");
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::NoteSpeedMult);
    let response = ui.add(egui::Slider::new(&mut data.params.note_speed_mult, 0.5..=2.0).text("音符流速倍率").fixed_decimals(2));
    explain(&response, &TIP_NOTE_SPEED_MULT);
    manual_on_change(data, Field::NoteSpeedMult, &response);
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::NoteSizeMult);
    let response = ui.add(egui::Slider::new(&mut data.params.note_size_mult, 0.5..=2.0).text("音符大小倍率").fixed_decimals(2));
    explain(&response, &TIP_NOTE_SIZE);
    manual_on_change(data, Field::NoteSizeMult, &response);
  });
  section_separator(ui);
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::LaneKeys);
    label_tip(ui, "关联键位", &TIP_LANE_KEY);
  });
  ui.horizontal_wrapped(|ui| {
    for lane in 0..lanes {
      ui.label(egui::RichText::new(format!("列 {}", lane + 1)).size(12.0).color(MUTED));
      let label = if panel.listening == Some(lane) { "按键…" } else { data.appearance.lane_key_label(lane, lanes) };
      let response = ui.add(egui::Button::new(label).min_size(egui::vec2(74.0, 20.0)));
      explain(&response, &TIP_LANE_KEY);
      if response.clicked() {
        panel.listening = Some(lane);
      }
      if data.appearance.lane_keys.get(lane).is_some_and(|name| !name.is_empty()) && ui.small_button("×").on_hover_text("恢复该列默认键位").clicked() {
        data.appearance.clear_lane_key(lane);
        data.mark_manual(Field::LaneKeys);
      }
    }
  });
  if let Some(lane) = panel.listening {
    hint(ui, format!("正在绑定第 {} 列：按下任意受支持的键，Esc 取消。", lane + 1));
  }
}

fn display_tab(ui: &mut egui::Ui, data: &mut AppData) {
  heading(ui, "游玩显示");
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::FadeGameInfo);
    let response = ui.checkbox(&mut data.appearance.fade_game_info, "开始后淡出信息");
    explain(&response, &TIP_FADE_INFO);
    manual_on_change(data, Field::FadeGameInfo, &response);
    source_chip(ui, data, Field::ShowKeyLabels);
    let response = ui.checkbox(&mut data.appearance.show_key_labels, "显示按键提示");
    explain(&response, &TIP_KEY_LABELS);
    manual_on_change(data, Field::ShowKeyLabels, &response);
    source_chip(ui, data, Field::ShowTopInfo);
    let response = ui.checkbox(&mut data.appearance.show_top_info, "显示右上角信息");
    explain(&response, &TIP_TOP_INFO);
    manual_on_change(data, Field::ShowTopInfo, &response);
    source_chip(ui, data, Field::ShowHitNames);
    let response = ui.checkbox(&mut data.appearance.show_hit_names, "显示命中名称");
    explain(&response, &TIP_HIT_NAMES);
    manual_on_change(data, Field::ShowHitNames, &response);
    source_chip(ui, data, Field::ShowFps);
    let response = ui.checkbox(&mut data.appearance.show_fps, "显示 FPS");
    explain(&response, &TIP_SHOW_FPS);
    manual_on_change(data, Field::ShowFps, &response);
    source_chip(ui, data, Field::DisableVideo);
    let response = ui.checkbox(&mut data.params.disable_video, "禁用视频");
    explain(&response, &TIP_DISABLE_VIDEO);
    manual_on_change(data, Field::DisableVideo, &response);
  });
  section_separator(ui);
  heading(ui, "玩法");
  play_options_ui(ui, data);
  hint(ui, "以上选项也会在开始界面的“玩法”中出现，并随时保存。");
}

fn feedback_tab(ui: &mut egui::Ui, data: &mut AppData, tests: &mut Vec<usize>, sounds: &mut SoundPreview, paths: &mut SoundPathBuffers, audio: &AudioEngine) {
  heading(ui, "打击效果");
  ui.horizontal(|ui| {
    if ui.button("测试打击").clicked() {
      tests.push(data.params.total_lanes().clamp(1, 8) / 2);
    }
    let info = ui.label(egui::RichText::new("ⓘ").size(12.0).color(MUTED));
    explain(&info, &TIP_HIT_TEST);
    hint(ui, "按下列键也会测试");
  });
  section_separator(ui);
  heading(ui, "特效与音效");
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::EffectStyle);
    label_tip(ui, "命中特效", &TIP_EFFECT);
    for (style, label) in HitEffect::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.effect_style, style, label);
      explain(&response, &TIP_EFFECT);
      manual_on_change(data, Field::EffectStyle, &response);
    }
    source_chip(ui, data, Field::HitSound);
    let response = ui.checkbox(&mut data.params.hit_sound, "命中音效");
    explain(&response, &TIP_HIT_SOUND);
    manual_on_change(data, Field::HitSound, &response);
  });
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::SoundStyle);
    label_tip(ui, "音效风格", &TIP_SOUND_STYLE);
    for (style, label) in SoundStyle::OPTIONS {
      let response = ui.selectable_value(&mut data.params.sound_style, style, label);
      let tip = Tip { title: "音效风格", detail: style.description(), default: "清脆" };
      explain(&response, &tip);
      if response.clicked() {
        sounds.style = true;
      }
      manual_on_change(data, Field::SoundStyle, &response);
    }
  });
  note_sound_editor(ui, data, paths, audio);
  section_separator(ui);
  let lanes = data.params.total_lanes().clamp(1, 8);
  heading(ui, "逐列测试");
  ui.horizontal_wrapped(|ui| {
    for lane in 0..lanes {
      let color = data.appearance.effective_note_color(lane, lanes, NoteKind::Hit);
      let [red, green, blue] = color_bytes(color);
      let label = data.appearance.lane_key_label(lane, lanes);
      let brightness = 0.299 * red as f32 + 0.587 * green as f32 + 0.114 * blue as f32;
      let text_color = if brightness > 140.0 { egui::Color32::from_rgb(8, 12, 18) } else { egui::Color32::from_rgb(245, 248, 255) };
      let button = egui::Button::new(egui::RichText::new(label).size(11.0).strong().color(text_color)).fill(egui::Color32::from_rgb(red, green, blue));
      let response = ui.add(button).on_hover_text(format!("测试第 {} 列（{}）", lane + 1, label));
      if response.clicked() {
        tests.push(lane);
      }
    }
  });
}

/// Per-note-kind feedback sounds: each kind plays the global style, a built-in
/// style, or a custom audio file. Only the kinds that differ from the global
/// style are stored, so the whole map shares one settings layer.
fn note_sound_editor(ui: &mut egui::Ui, data: &mut AppData, paths: &mut SoundPathBuffers, audio: &AudioEngine) {
  let base = data.params.sound_style;
  let mut assigned = data.params.note_sounds.clone();
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::NoteSounds);
    label_tip(ui, "按音符类型分配", &TIP_NOTE_SOUNDS);
    if ui.add_enabled(!assigned.is_auto(), egui::Button::new("全部跟随音效风格")).clicked() {
      assigned = NoteSoundMap::default();
    }
  });
  for kind in KINDS {
    let current = assigned.get(kind).cloned();
    let mut choice = current.clone();
    ui.horizontal(|ui| {
      ui.label(egui::RichText::new(format!("{}音符", kind.label())).size(12.0).color(TEXT));
      if ui.selectable_label(choice.is_none(), "默认").on_hover_text(format!("使用“{}”", base.label())).clicked() {
        choice = None;
      }
      for style in SoundStyle::ALL {
        if ui.selectable_label(choice == Some(SoundChoice::Style(style)), style.label()).clicked() {
          choice = Some(SoundChoice::Style(style));
        }
      }
      let keep_path = choice.as_ref().and_then(SoundChoice::file).map(str::to_owned);
      let chosen = choice.clone();
      let label = match chosen.as_ref().and_then(SoundChoice::file) {
      Some(path) => sound_choice_label(&SoundChoice::File { path: path.to_owned() }),
      None => "音频文件…".to_owned(),
      };
      let response = ui.selectable_label(matches!(choice, Some(SoundChoice::File { .. })), label).on_hover_text("使用一个音频文件作为该音符类型的打击音，在下方填写路径");
      explain(&response, &TIP_SOUND_PATH);
      if response.clicked() {
        choice = Some(SoundChoice::File { path: keep_path.unwrap_or_default() });
      }
    });
    if choice != current {
      assigned.set(kind, choice.filter(|choice| !choice.is_file() || choice.file().is_some()));
    }
    if let Some(SoundChoice::File { path }) = assigned.get(kind) {
      sound_path_row(ui, data, paths, kind, path, audio);
    }
  }
  if assigned != data.params.note_sounds {
    data.params.note_sounds = assigned;
    data.mark_manual(Field::NoteSounds);
  }
}

/// Every note kind, in the order the page lists them.
const KINDS: [NoteKind; 3] = [NoteKind::Pass, NoteKind::Hit, NoteKind::Hold];

/// Label for an assigned sound: a style name, or the custom file's name.
fn sound_choice_label(choice: &SoundChoice) -> String {
  match choice {
  SoundChoice::Style(style) => style.label().to_owned(),
  SoundChoice::File { path } => std::path::Path::new(path.trim()).file_name().map_or_else(|| "（未选择文件）".to_owned(), |name| format!("文件 · {}", name.to_string_lossy())),
  }
}

/// Committed path-field text per note kind, so the edit box always matches the
/// assigned file and a lost focus never leaves a stale draft behind.
#[derive(Default)]
struct SoundPathBuffers([String; 3]);

impl SoundPathBuffers {
  fn get_mut(&mut self, kind: NoteKind) -> &mut String {
    let index = match kind {
    NoteKind::Pass => 0,
    NoteKind::Hit => 1,
    NoteKind::Hold => 2,
    };
    &mut self.0[index]
  }
}

/// The path field and audition button of one kind assigned to a custom file.
fn sound_path_row(ui: &mut egui::Ui, data: &mut AppData, paths: &mut SoundPathBuffers, kind: NoteKind, path: &str, audio: &AudioEngine) {
  let draft = paths.get_mut(kind);
  if draft != path {
    draft.clone_from(&path.to_owned());
  }
  ui.horizontal(|ui| {
    ui.add_space(8.0);
    ui.label(egui::RichText::new("路径").size(11.5).color(MUTED));
    let response = ui.add_sized([ui.available_width() - 56.0, 20.0], egui::TextEdit::singleline(draft).hint_text("音效文件路径"));
    explain(&response, &TIP_SOUND_PATH);
    let entered = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if response.lost_focus() || entered {
      let choice = (!draft.trim().is_empty()).then(|| SoundChoice::File { path: draft.trim().to_owned() });
      data.params.note_sounds.set(kind, choice);
      data.mark_manual(Field::NoteSounds);
      response.surrender_focus();
    }
    if ui.button("试听").on_hover_text("播放该音符类型当前的音效").clicked() {
      let choice = data.params.note_sounds.choice(kind, data.params.sound_style);
      let volume = (data.params.playback_volume() * 0.45).clamp(0.0, 1.0);
      audio.play_choice(volume, kind, &choice, data.params.sound_style);
    }
  });
  ui.horizontal(|ui| {
    ui.add_space(8.0);
    match (audio.sound_file_error(path), path.is_empty()) {
    (Some(error), _) => hint(ui, format!("⚠ {error}")),
    (None, true) => hint(ui, "文件为空，将跟随“音效风格”。"),
    (None, false) => hint(ui, "支持 WAV / FLAC / OGG / MP3 / M4A；无法解码时改用“音效风格”。"),
    };
  });
}

fn lane_color_editor(ui: &mut egui::Ui, data: &mut AppData, kind: ColorKind) {
  let lanes = data.params.total_lanes().clamp(1, 8);
  let field = kind.field();
  let tip = kind.tip();
  let mut changed = false;
  ui.horizontal(|ui| {
    source_chip(ui, data, field);
    ui.label(egui::RichText::new(tip.title).size(12.0).color(TEXT));
    let mut solid = kind.get(&mut data.appearance).solid.is_some();
    let response = ui.checkbox(&mut solid, "纯色");
    explain(&response, &TIP_LANE_SOLID);
    if response.changed() {
      let current = kind.get(&mut data.appearance).color(0, lanes);
      kind.get(&mut data.appearance).solid = solid.then_some(current);
      changed = true;
    }
    if let Some(color) = kind.get(&mut data.appearance).solid {
      let mut rgb = color_bytes(color);
      let response = ui.color_edit_button_srgb(&mut rgb);
      explain(&response, tip);
      if response.changed() {
        kind.get(&mut data.appearance).solid = Some(color_floats(rgb));
        changed = true;
      }
    }
    if ui.small_button("↺").on_hover_text("恢复自动渐变").clicked() {
      kind.get(&mut data.appearance).clear();
      changed = true;
    }
  });
  let solid = kind.get(&mut data.appearance).solid.is_some();
  ui.add_enabled_ui(!solid, |ui| {
    ui.horizontal_wrapped(|ui| {
      for lane in 0..lanes {
        let color = kind.get(&mut data.appearance).color(lane, lanes);
        let mut rgb = color_bytes(color);
        let response = ui.color_edit_button_srgb(&mut rgb);
        explain(&response, tip);
        if response.changed() {
          kind.get(&mut data.appearance).set_override(lane, color_floats(rgb));
          changed = true;
        }
        if kind.get(&mut data.appearance).is_override(lane) {
          if ui.small_button("↺").on_hover_text(format!("恢复第 {} 列自动颜色", lane + 1)).clicked() {
            kind.get(&mut data.appearance).clear_override(lane);
            changed = true;
          }
        }
      }
    });
  });
  if changed {
    data.mark_manual(field);
  }
}

fn note_kind_color_editor(ui: &mut egui::Ui, data: &mut AppData, kind: NoteKind, label: &str) {
  let lanes = data.params.total_lanes().clamp(1, 8);
  let field = kind_field(kind);
  // The lane cap is eight, so the fallback palette fits on the stack.
  let mut fallbacks = [[0.0f32; 3]; 8];
  for (lane, fallback) in fallbacks.iter_mut().take(lanes).enumerate() {
    *fallback = data.appearance.note_color(lane, lanes);
  }
  let mut changed = false;
  ui.horizontal(|ui| {
    source_chip(ui, data, field);
    ui.label(egui::RichText::new(label).size(12.0).color(TEXT));
    let mut solid = data.appearance.note_kind_colors(kind).solid.is_some();
    let response = ui.checkbox(&mut solid, "纯色");
    explain(&response, &TIP_LANE_SOLID);
    if response.changed() {
      let base = data.appearance.note_kind_colors(kind).resolve(0, fallbacks[0]);
      data.appearance.note_kind_colors_mut(kind).solid = solid.then_some(base);
      changed = true;
    }
    if let Some(color) = data.appearance.note_kind_colors(kind).solid {
      let mut rgb = color_bytes(color);
      let response = ui.color_edit_button_srgb(&mut rgb);
      explain(&response, &TIP_NOTE_TYPE_COLOR);
      if response.changed() {
        data.appearance.note_kind_colors_mut(kind).solid = Some(color_floats(rgb));
        changed = true;
      }
    }
    if data.appearance.note_kind_colors(kind).is_auto() {
      ui.label(egui::RichText::new("跟随列颜色").size(10.0).color(MUTED));
    } else if ui.small_button("↺ 跟随列").on_hover_text("清除该类音符的纯色与逐列覆盖").clicked() {
      data.appearance.note_kind_colors_mut(kind).clear();
      changed = true;
    }
  });
  let solid = data.appearance.note_kind_colors(kind).solid.is_some();
  ui.add_enabled_ui(!solid, |ui| {
    ui.horizontal_wrapped(|ui| {
      for (lane, fallback) in fallbacks.iter().take(lanes).enumerate() {
        let color = data.appearance.note_kind_colors(kind).resolve(lane, *fallback);
        let mut rgb = color_bytes(color);
        let response = ui.color_edit_button_srgb(&mut rgb);
        explain(&response, &TIP_NOTE_TYPE_COLOR);
        if response.changed() {
          data.appearance.note_kind_colors_mut(kind).set_override(lane, color_floats(rgb));
          changed = true;
        }
        if data.appearance.note_kind_colors(kind).is_override(lane) {
          if ui.small_button("↺").on_hover_text(format!("恢复第 {} 列的列颜色", lane + 1)).clicked() {
            data.appearance.note_kind_colors_mut(kind).clear_override(lane);
            changed = true;
          }
        }
      }
    });
  });
  if changed {
    data.mark_manual(field);
  }
}

fn normalize_range(range: &mut std::ops::Range<f32>) {
  range.start = range.start.clamp(20.0, 21_900.0);
  range.end = range.end.clamp(range.start + 1.0, 22_000.0);
}
