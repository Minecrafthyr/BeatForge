use std::fmt::Write as _;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::ext::UiExt;
use super::style::*;
use super::tips::*;
use super::widgets::*;
use crate::app::{AppData, ChartInfoPanel, FilePicker, PreviewPanel, Screen, SettingsPanel, SongsPanel};
use crate::difficulty;
use crate::tuning::Field;

pub fn menu_ui(
  mut contexts: EguiContexts, mut data: ResMut<AppData>, picker: Res<FilePicker>, mut next: ResMut<NextState<Screen>>, mut settings: ResMut<SettingsPanel>, mut preview: ResMut<PreviewPanel>, mut recent: ResMut<SongsPanel>,
  mut chart_info: ResMut<ChartInfoPanel>, windows: Query<&Window, With<PrimaryWindow>>, config: Option<Res<crate::app::ConfigSync>>,
) {
  if settings.open || preview.open || chart_info.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  menu_zoom(ctx, &windows);
  apply_contrast_style(ctx, &data.appearance);
  let data = &mut *data;
  let song_name = data.song_name().to_owned();
  let mut regenerate = false;

  egui::Window::new("beatforge-menu").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(1024.0, 768.0)).frame(panel_frame(&data.appearance)).show(
    ctx,
    |ui| {
      ui.spacing_mut().item_spacing.y = 5.0;
      ui.horizontal(|ui| {
        ui.vertical(|ui| {
          ui.label(egui::RichText::new("BEATFORGE").size(27.0).strong().color(ACCENT));
          ui.hint("把声音变成可以玩的谱面");
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
          ui.label(egui::RichText::new(format!("{}  ·  Bevy 0.20", env!("CARGO_PKG_VERSION"))).size(11.0).color(MUTED));
        });
      });
      ui.add_space(8.0);
      ui.separator();
      ui.add_space(4.0);

      ui.columns(2, |columns| {
        let (left_slice, right_slice) = columns.split_at_mut(1);
        let left = &mut left_slice[0];
        let right = &mut right_slice[0];

        left.section_heading("难度");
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

        left.section_heading("媒体");
        card(&data.appearance).show(left, |ui| {
          if let Some(media) = &data.media {
            ui.clipped_label(&song_name, egui::RichText::new(&song_name).size(15.0).strong().color(TEXT), ui.available_width());
            let mut meta = String::new();
            format_time_into(media.duration(), &mut meta);
            _ = write!(meta, "  ·  {}", format_channels(usize::from(media.info.audio_channels)));
            if media.info.has_video {
              _ = write!(meta, "  ·  视频 {}×{}", media.info.width, media.info.height);
            }
            if let Some(load_time) = data.load_time {
              _ = write!(meta, "  ·  加载耗时 {:.2} 秒", load_time.as_secs_f32());
            }
            let load_breakdown = data.media.as_ref().map(|media| media.timings.summary()).unwrap_or_default();
            let hint = ui.hint(&meta);
            if !load_breakdown.is_empty() {
              hint.on_hover_text(format!("各阶段耗时：\n{load_breakdown}"));
            }
          }
          ui.add_space(4.0);
          if data.is_loading() {
            ui.add(egui::ProgressBar::new(data.progress).desired_width(ui.available_width()).show_percentage());
            ui.hint(&data.status);
          } else {
            ui.horizontal(|ui| {
              let demo = ui.button("内置演示");
              explain(&demo, &TIP_MEDIA);
              if demo.clicked() {
                data.begin_demo();
              }
              let browse = ui.button("浏览文件…");
              explain(&browse, &TIP_MEDIA);
              if browse.clicked() {
                picker.open();
              }
              let recent_button = ui.button("切换曲目…");
              explain(&recent_button, &TIP_RECENT);
              if recent_button.clicked() {
                open_songs_panel(&mut recent, data);
              }
              let chart_info_button = ui.button("曲目信息…");
              explain(&chart_info_button, &TIP_CHART_INFO);
              if chart_info_button.clicked() {
                open_songs_info(&mut chart_info, data, data.song_hash);
              }
            });
            ui.add_space(4.0);
          }
          if let Some(error) = &data.error {
            ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
          }
          if let Some(notice) = &data.recent_notice {
            ui.label(egui::RichText::new(notice).size(11.5).color(GOLD));
          }
        });
        left.add_space(6.0);

        left.section_heading("玩法");
        card(&data.appearance).show(left, |ui| ui.play_options_ui(data));
        left.add_space(6.0);

        let can_preview = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
        left.horizontal(|ui| {
          if ui.button(egui::RichText::new("选项…").size(14.0)).clicked() {
            settings.open = true;
            settings.from_pause = false;
            settings.confirm_reset = false;
          }
          ui.add_enabled_ui(can_preview, |ui| {
            if ui.button(egui::RichText::new("外观与预览…").size(14.0).strong().color(ACCENT)).on_hover_text(if can_preview { "用当前曲目自动演示，实际游戏渲染；修改立即生效且不记录成绩。" } else { "载入音乐后即可预览" }).clicked()
            {
              open_preview(&mut preview, false);
              data.ensure_chart();
              next.set(Screen::Game);
            }
          });
        });
        left.add_space(4.0);

        right.vertical(|ui| {
          ui.section_heading("预览");
          card(&data.appearance).show(ui, |ui| {
            ui.waveform(data);
            ui.add_space(6.0);
            if let Some(media) = &data.media {
              ui.horizontal(|ui| {
                let width = (ui.available_width() - 62.0).max(80.0);
                ui.clipped_label(&song_name, egui::RichText::new(&song_name).size(14.0).strong(), width);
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
          });
          ui.add_space(6.0);
          ui.section_heading("谱面");
          card(&data.appearance).show(ui, |ui| {
            if let Some(chart) = &data.chart {
              ui.density(chart);
              ui.add_space(6.0);
              let (pass, hit, hold) = chart.counts();
              ui.add_space(4.0);
              let mut line = String::new();
              _ = write!(line, "{} 声道 × {} 列 · BPM {:.1}", chart.channels, chart.lanes_per_channel, chart.bpm);
              ui.hint(&line);
              line.clear();
              line.push_str("按键 ");
              data.appearance.write_lane_labels(chart.lane_count.min(8), "  ", &mut line);
              ui.hint(&line);
              let mut value = String::new();
              let stats = ui.horizontal_wrapped(|ui| {
                value.clear();
                _ = write!(value, "{}", chart.notes.len());
                ui.stat("音符", &value);
                value.clear();
                _ = write!(value, "{:.1}", chart.nps());
                ui.stat("NPS", &value);
                value.clear();
                _ = write!(value, "{pass}");
                ui.stat("经过", &value);
                value.clear();
                _ = write!(value, "{hit}");
                ui.stat("打击", &value);
                value.clear();
                _ = write!(value, "{hold}");
                ui.stat("长按", &value);
              });
              explain(&stats.response, &TIP_NOTES);
            }
          });
          ui.add_space(6.0);
          let can_start = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
          let button = egui::Button::new(egui::RichText::new("开始游玩").size(18.0).strong().color(egui::Color32::from_rgb(7, 15, 22)))
            .fill(if can_start { ACCENT } else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18) })
            .min_size(egui::vec2(ui.available_width(), 46.0));
          let start = ui.add_enabled(can_start, button);
          explain(&start, &TIP_START);
          if start.clicked() {
            settings.open = false;
            data.ensure_chart();
            next.set(Screen::Game);
          }
          if data.dirty {
            ui.hint("参数已修改，开始时会重新生成谱面。");
          }
        });
      });

      ui.add_space(4.0);
      ui.separator();
      ui.horizontal(|ui| {
        let width = (ui.available_width() - 150.0).max(120.0);
        ui.clipped_label(&data.status, egui::RichText::new(&data.status).size(11.5).color(MUTED), width);
        if let Some(error) = config.as_deref().and_then(|sync| sync.error.as_deref()) {
          ui.label(egui::RichText::new(error).size(11.0).color(DANGER));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
          if data.dirty && ui.small_button("重新生成谱面").clicked() {
            regenerate = true;
          }
        });
      });
    },
  );
  if regenerate {
    data.regenerate();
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
