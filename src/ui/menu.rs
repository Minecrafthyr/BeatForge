use std::fmt::Write as _;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::*;
use crate::app::{AppData, FilePicker, PreviewPanel, RecentPanel, Screen, SettingsPanel};
use crate::chart::Chart;
use crate::difficulty;
use crate::tuning::Field;

pub fn menu_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, picker: Res<FilePicker>, mut next: ResMut<NextState<Screen>>, mut settings: ResMut<SettingsPanel>, mut preview: ResMut<PreviewPanel>, mut recent: ResMut<RecentPanel>, windows: Query<&Window, With<PrimaryWindow>>, config: Option<Res<crate::app::ConfigSync>>) {
  if settings.open || preview.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  menu_zoom(ctx, &windows);
  apply_contrast_style(ctx, &data.appearance);
  let data = &mut *data;
  let mut regenerate = false;

  egui::Window::new("beatforge-menu").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(980.0, 724.0)).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
    ui.spacing_mut().item_spacing.y = 5.0;
    ui.horizontal(|ui| {
      ui.vertical(|ui| {
        ui.label(egui::RichText::new("BEATFORGE").size(27.0).strong().color(ACCENT));
        hint(ui, "把声音变成可以玩的谱面");
      });
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(egui::RichText::new("v0.1  ·  Bevy 0.20").size(11.0).color(MUTED));
      });
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);

    ui.columns(2, |columns| {
      let (left_slice, right_slice) = columns.split_at_mut(1);
      let left = &mut left_slice[0];
      let right = &mut right_slice[0];

      heading(left, "难度");
      let mut level = data.params.difficulty;
      let level_label = difficulty::label(level);
      let slider = left.add(egui::Slider::new(&mut level, 1..=10).show_value(false).text(level_label));
      explain(&slider, &TIP_DIFFICULTY);
      if slider.changed() {
        data.set_difficulty(level);
        data.regenerate();
      }
      left.horizontal(|ui| {
        ui.label(egui::RichText::new(difficulty::label(level)).size(16.0).strong().color(GOLD));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
          ui.label(egui::RichText::new(format!("{} 列 × {} 声道", data.params.total_lanes(), data.params.merge_channels)).size(11.0).color(MUTED));
        });
      });
      left.add_space(6.0);

      heading(left, "媒体");
      card(&data.appearance).show(left, |ui| {
        if let Some(media) = &data.media {
          clipped_label(ui, &media.info.title, egui::RichText::new(&media.info.title).size(15.0).strong().color(TEXT), ui.available_width());
          let mut meta = String::new();
          format_time_into(media.duration(), &mut meta);
          _ = write!(meta, "  ·  {}", format_channels(media.info.audio_channels));
          if media.info.has_video {
            _ = write!(meta, "  ·  视频 {}×{}", media.info.width, media.info.height);
          }
          hint(ui, &meta);
        }
        ui.add_space(4.0);
        if data.is_loading() {
          ui.add(egui::ProgressBar::new(data.progress).desired_width(ui.available_width()).show_percentage());
          hint(ui, &data.status);
        } else {
          ui.horizontal(|ui| {
            let browse = ui.button("浏览文件…");
            explain(&browse, &TIP_MEDIA);
            if browse.clicked() {
              picker.open();
            }
            let demo = ui.button("内置演示");
            explain(&demo, &TIP_MEDIA);
            if demo.clicked() {
              data.begin_demo();
            }
            let recent_button = ui.button("过去谱面…");
            explain(&recent_button, &TIP_RECENT);
            if recent_button.clicked() {
              open_recent_panel(&mut recent, data);
            }
          });
        }
        if let Some(error) = &data.error {
          ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
        }
        if let Some(notice) = &data.recent_notice {
          ui.label(egui::RichText::new(notice).size(11.5).color(GOLD));
        }
      });
      left.add_space(6.0);

      heading(left, "手动调整");
      card(&data.appearance).show(left, |ui| {
        let response = ui.add(egui::Slider::new(&mut data.params.rate, 0.5..=2.0).text("倍速").fixed_decimals(2));
        explain(&response, &TIP_RATE);
        manual_on_change(data, Field::Rate, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.leniency_mult, 0.5..=2.0).text("宽容度倍率").fixed_decimals(2));
        explain(&response, &TIP_LENIENCY_MULT);
        manual_on_change(data, Field::LeniencyMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.note_speed_mult, 0.5..=2.0).text("音符流速倍率").fixed_decimals(2));
        explain(&response, &TIP_NOTE_SPEED_MULT);
        manual_on_change(data, Field::NoteSpeedMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.note_size_mult, 0.5..=2.0).text("音符大小倍率").fixed_decimals(2));
        explain(&response, &TIP_NOTE_SIZE);
        manual_on_change(data, Field::NoteSizeMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.hit_offset_ms, -200.0..=200.0).text("命中偏移").suffix(" ms").fixed_decimals(0));
        explain(&response, &TIP_HIT_OFFSET);
        manual_on_change(data, Field::HitOffset, &response);
        let windows = data.params.windows();
        hint(ui, format!("判定 ±{:.0} / {:.0} / {:.0} ms   流速 {:.0} px/s", windows.perfect * 1000.0, windows.good * 1000.0, windows.normal * 1000.0, data.params.effective_note_speed()));
      });
      left.add_space(4.0);

      let can_preview = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
      left.horizontal(|ui| {
        let width = ((ui.available_width() - 8.0) * 0.5).max(80.0);
        if ui.add_sized([width, 28.0], egui::Button::new(egui::RichText::new("详细设置…").size(12.5))).clicked() {
          settings.open = true;
          settings.from_pause = false;
          settings.confirm_reset = false;
        }
        let preview_button = egui::Button::new(egui::RichText::new("外观与预览…").size(12.5).strong().color(ACCENT));
        let response = ui.add_enabled(can_preview, preview_button).on_hover_text(if can_preview { "用当前曲目自动演示，实际游戏渲染；修改立即生效且不记录成绩。" } else { "载入音乐后即可预览" });
        if response.clicked() {
          open_preview(&mut preview, false);
          data.ensure_chart();
          next.set(Screen::Game);
        }
      });
      left.add_space(4.0);

      right.vertical(|ui| {
        heading(ui, "预览");
        card(&data.appearance).show(ui, |ui| {
          waveform(ui, data);
          ui.add_space(6.0);
          if let Some(media) = &data.media {
            ui.horizontal(|ui| {
              let width = (ui.available_width() - 62.0).max(80.0);
              clipped_label(ui, &media.info.title, egui::RichText::new(&media.info.title).size(14.0).strong(), width);
              ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut time = String::new();
                format_time_into(media.duration(), &mut time);
                ui.label(egui::RichText::new(time).size(11.0).color(MUTED));
              });
            });
          }
          ui.add_space(4.0);
          ui.horizontal(|ui| {
            let response = ui.add(egui::Slider::new(&mut data.params.volume, 0.0..=2.0).text("音量").fixed_decimals(2));
            explain(&response, &TIP_VOLUME);
            manual_on_change(data, Field::Volume, &response);
            let balance = data.media.as_ref().map_or(1.0, |media| media.balance_gain);
            let label = if data.params.auto_volume { format!("音量均衡 ×{balance:.2}") } else { "音量均衡".to_owned() };
            let response = ui.checkbox(&mut data.params.auto_volume, label);
            explain(&response, &TIP_AUTO_VOLUME);
            manual_on_change(data, Field::AutoVolume, &response);
          });
          ui.horizontal_wrapped(|ui| {
            let response = ui.checkbox(&mut data.params.autoplay, "自动演示");
            explain(&response, &TIP_AUTOPLAY);
            manual_on_change(data, Field::Autoplay, &response);
            let response = ui.checkbox(&mut data.params.loop_song, "单曲循环");
            explain(&response, &TIP_LOOP_SONG);
            manual_on_change(data, Field::LoopSong, &response);
            let response = ui.checkbox(&mut data.params.background_pause, "后台暂停");
            explain(&response, &TIP_BACKGROUND_PAUSE);
            manual_on_change(data, Field::BackgroundPause, &response);
          });
        });
        ui.add_space(6.0);
        heading(ui, "谱面");
        card(&data.appearance).show(ui, |ui| {
          if let Some(chart) = &data.chart {
            density(ui, chart);
            ui.add_space(6.0);
            let (pass, hit, hold) = chart.counts();
            ui.add_space(4.0);
            let mut line = String::new();
            _ = write!(line, "{} 声道 × {} 列 · BPM {:.1}", chart.channels, chart.lanes_per_channel, chart.bpm);
            hint(ui, &line);
            line.clear();
            line.push_str("按键 ");
            data.appearance.write_lane_labels(chart.lane_count.min(8), "  ", &mut line);
            hint(ui, &line);
            let mut value = String::new();
            let stats = ui.horizontal_wrapped(|ui| {
              value.clear();
              _ = write!(value, "{}", chart.notes.len());
              stat(ui, "音符", &value);
              value.clear();
              _ = write!(value, "{:.1}", chart.nps());
              stat(ui, "NPS", &value);
              value.clear();
              _ = write!(value, "{pass}");
              stat(ui, "经过", &value);
              value.clear();
              _ = write!(value, "{hit}");
              stat(ui, "打击", &value);
              value.clear();
              _ = write!(value, "{hold}");
              stat(ui, "长按", &value);
            });
            explain(&stats.response, &TIP_NOTES);
          }
        });
        ui.add_space(6.0);
        let can_start = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
        let button = egui::Button::new(egui::RichText::new("开始游玩").size(18.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(if can_start { ACCENT } else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18) }).min_size(egui::vec2(ui.available_width(), 46.0));
        let start = ui.add_enabled(can_start, button);
        explain(&start, &TIP_START);
        if start.clicked() {
          settings.open = false;
          data.ensure_chart();
          next.set(Screen::Game);
        }
        if data.dirty {
          hint(ui, "参数已修改，开始时会重新生成谱面。");
        }
      });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(|ui| {
      let width = (ui.available_width() - 150.0).max(120.0);
      clipped_label(ui, &data.status, egui::RichText::new(&data.status).size(11.5).color(MUTED), width);
      if let Some(error) = config.as_deref().and_then(|sync| sync.error.as_deref()) {
        ui.label(egui::RichText::new(error).size(11.0).color(DANGER));
      }
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if data.dirty && ui.small_button("重新生成谱面").clicked() {
          regenerate = true;
        }
      });
    });
  });
  if regenerate {
    data.regenerate();
  }
}

fn stat(ui: &mut egui::Ui, label: &str, value: &str) {
  ui.vertical(|ui| {
    ui.set_width(54.0);
    ui.vertical_centered(|ui| {
      ui.label(egui::RichText::new(value).size(18.0).strong().color(TEXT));
      ui.label(egui::RichText::new(label).size(10.0).color(MUTED));
    });
  });
}

fn waveform(ui: &mut egui::Ui, data: &AppData) {
  let width = ui.available_width();
  let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 78.0), egui::Sense::hover());
  let painter = ui.painter_at(rect);
  painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8));
  painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 36)), egui::StrokeKind::Inside);
  let Some(media) = &data.media else {
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, "等待声音", egui::FontId::proportional(13.0), MUTED);
    return;
  };
  let mid = rect.center().y;
  painter.line_segment([egui::pos2(rect.left() + 8.0, mid), egui::pos2(rect.right() - 8.0, mid)], egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 40)));
  let samples = &media.analysis.waveform;
  if samples.is_empty() {
    return;
  }
  let usable = (width - 16.0).max(1.0);
  for (index, sample) in samples.iter().enumerate() {
    let x = rect.left() + 8.0 + usable * index as f32 / samples.len() as f32;
    let amplitude = sample.abs().min(1.0) * 32.0;
    painter.line_segment([egui::pos2(x, mid - amplitude), egui::pos2(x, mid + amplitude)], egui::Stroke::new(1.0, egui::Color32::from_rgb(83, 197, 235)));
  }
}

fn density(ui: &mut egui::Ui, chart: &Chart) {
  let width = ui.available_width();
  let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::hover());
  let painter = ui.painter_at(rect);
  painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8));
  const BINS: usize = 64;
  let mut counts = [0u32; BINS];
  for note in &chart.notes {
    let normalized = (note.time / chart.duration.max(0.01)).clamp(0.0, 0.999);
    counts[(normalized * BINS as f32) as usize] += 1;
  }
  let max = counts.iter().copied().max().unwrap_or(1).max(1) as f32;
  let bar_width = (width - 16.0) / BINS as f32;
  for (index, count) in counts.iter().enumerate() {
    let height = 7.0 + (*count as f32 / max) * 46.0;
    let x = rect.left() + 8.0 + index as f32 * bar_width;
    painter.line_segment([egui::pos2(x, rect.bottom() - 8.0), egui::pos2(x, rect.bottom() - 8.0 - height)], egui::Stroke::new(bar_width.max(1.0) * 0.8, egui::Color32::from_rgb(122, 108, 244)));
  }
}

fn format_time_into(seconds: f32, out: &mut String) {
  let seconds = seconds.max(0.0) as u32;
  out.clear();
  _ = write!(out, "{}:{:02}", seconds / 60, seconds % 60);
}

fn format_channels(channels: usize) -> &'static str {
  match channels {
  1 => "单声道",
  2 => "立体声",
  6 => "5.1 声道",
  8 => "7.1 声道",
  _ => "多声道",
  }
}
