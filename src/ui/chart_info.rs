use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::*;
use crate::app::{AppData, ChartInfoPanel, RecentPanel};
use crate::song::{PlayRecord, next_chart_name, save_song_data};

fn close_chart_info(data: &mut AppData, panel: &mut ChartInfoPanel) {
  panel.open = false;
  if data.dirty {
    data.regenerate();
  }
}

pub fn chart_info_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut panel: ResMut<ChartInfoPanel>, mut recent: ResMut<RecentPanel>, windows: Query<&Window, With<PrimaryWindow>>) {
  if !panel.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  menu_zoom(ctx, &windows);
  apply_contrast_style(ctx, &data.appearance);

  let target = panel.target;
  let current = target.is_some() && target == data.song_hash;
  let has_path = target.is_some_and(|hash| data.recent.iter().any(|entry| entry.hash == hash));
  let fallback_name = if current { data.song_name().to_owned() } else { target.and_then(|hash| data.recent.iter().find(|entry| entry.hash == hash)).map_or_else(|| "未命名".to_owned(), |entry| entry.title.clone()) };
  let mut close = false;
  let mut load_chart = None;
  let mut delete_chart = None;
  let mut save_chart = false;
  let mut overwrite_chart = false;
  let mut apply_default_chart = false;
  let mut name_changed = false;
  let mut path_changed = false;
  let mut clear_history = false;
  let mut request_clear = false;
  let mut cancel_clear = false;
  let mut first = true;

  egui::Window::new("beatforge-chart-info").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(760.0, 650.0)).frame(panel_frame(&data.appearance)).show(
    ctx,
    |ui| {
      ui.set_min_height(650.0);
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new("谱面信息").size(22.0).strong().color(ACCENT));
        ui.label(egui::RichText::new("ⓘ").size(13.0).color(MUTED)).on_hover_text("这里保存每首曲目的谱面设置并查看游玩历史；默认谱面不会写入列表。");
        ui.label(egui::RichText::new("Esc 返回").size(11.0).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
          if ui.button("返回").clicked() {
            close = true;
          }
        });
      });
      ui.add_space(4.0);
      ui.separator();
      egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(540.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
        section(ui, "曲目", &mut first);
        let has_song = target.is_some();
        ui.add_enabled_ui(has_song, |ui| {
          ui.horizontal(|ui| {
            ui.label("谱面名称");
            let response = ui.add(egui::TextEdit::singleline(&mut panel.song.name).desired_width(300.0).hint_text(&fallback_name));
            explain(&response, &TIP_SONG_NAME);
            name_changed |= response.changed();
          });
          ui.horizontal(|ui| {
            ui.label("文件路径");
            let response = ui.add_enabled(has_path, egui::TextEdit::singleline(&mut panel.path_input).desired_width(360.0).hint_text("音频或视频的完整路径"));
            explain(&response, &TIP_CHART_PATH);
            path_changed |= response.changed();
          });
          if !has_path {
            hint(ui, "没有可修改的文件路径（内置演示，或该记录已从列表移除）。");
          }
        });
        if !has_song {
          let response = ui.label(egui::RichText::new("载入歌曲后即可保存谱面设置。").size(11.5).color(MUTED));
          explain(&response, &TIP_CHART_LIST);
        }
        if let Some(hash) = target {
          let info = ui.label(egui::RichText::new(format!("谱面 #{hash:016x} · {} 条谱面设置 · {} 次游玩", panel.song.charts.len(), panel.song.history.len())).size(11.5).color(MUTED));
          info.on_hover_text(format!("谱面数据：{}", crate::song::song_path(hash).display()));
        }

        section(ui, "谱面设置", &mut first);
        ui.add_enabled_ui(has_song, |ui| {
          ui.horizontal(|ui| {
            ui.label("谱面设置名称");
            let response = ui.add_enabled(current, egui::TextEdit::singleline(&mut panel.chart_name_input).desired_width(260.0).hint_text("谱面设置 1"));
            explain(&response, &TIP_CHART_NAME);
          });
          ui.horizontal_wrapped(|ui| {
            let response = ui.add_enabled(current, egui::Button::new("保存为新谱面"));
            explain(&response, &TIP_CHART_LIST);
            save_chart |= response.clicked();
            let response = ui.add_enabled(current && data.chart_index.is_some(), egui::Button::new("覆盖当前"));
            explain(&response, &TIP_CHART_LIST);
            overwrite_chart |= response.clicked();
            let response = ui.add_enabled(current, egui::Button::new("应用默认谱面"));
            explain(&response, &TIP_CHART_LIST);
            apply_default_chart |= response.clicked();
            let response = ui.add_enabled(current && data.chart_index.is_some(), egui::Button::new("删除当前"));
            explain(&response, &TIP_CHART_LIST);
            delete_chart = data.chart_index.filter(|_| current && response.clicked());
            let response = ui.button("切换谱面…");
            explain(&response, &TIP_RECENT);
            if response.clicked() {
              open_recent_panel(&mut recent, &data);
            }
          });
          if has_song && !current {
            hint(ui, "这条谱面记录不属于正在游玩的曲目；先在“切换谱面”中打开它，才能载入或保存谱面设置。");
          }
        });
        if panel.song.charts.is_empty() && has_song {
          let response = ui.label(egui::RichText::new("默认谱面（不保存）").size(11.5).color(MUTED));
          explain(&response, &TIP_CHART_LIST);
        }
        let mut summary = String::new();
        for (index, chart) in panel.song.charts.iter().enumerate() {
          ui.horizontal(|ui| {
            let selected = current && data.chart_index == Some(index);
            let name_width = (ui.available_width() - 260.0).max(120.0);
            let response = ui
              .scope(|ui| {
                ui.set_max_width(name_width);
                ui.add_enabled(current, egui::Button::selectable(selected, egui::RichText::new(&chart.name).size(12.5)).truncate())
              })
              .inner;
            explain(&response, &TIP_CHART_LIST);
            if response.clicked() {
              load_chart = Some(index);
            }
            chart.summary_into(&mut summary);
            hint(ui, &summary);
            let response = ui.add_enabled(current, egui::Button::new("载入").small());
            explain(&response, &TIP_CHART_LIST);
            if response.clicked() {
              load_chart = Some(index);
            }
            let response = ui.small_button("删除");
            explain(&response, &TIP_CHART_LIST);
            if response.clicked() {
              delete_chart = Some(index);
            }
          });
        }
        if let Some(error) = &data.song_error {
          ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
        }
        if let Some(notice) = &data.recent_notice {
          ui.label(egui::RichText::new(notice).size(11.5).color(GOLD));
        }

        section(ui, "游玩历史", &mut first);
        let has_history = !panel.song.history.is_empty();
        ui.horizontal(|ui| {
          if let Some(best) = panel.song.best() {
            ui.label(egui::RichText::new(format!("最佳 {:07} · {:.2}% · 难度 {}", best.score, best.accuracy * 100.0, best.difficulty)).size(11.5).color(GOLD));
          } else {
            hint(ui, "还没有最佳成绩。");
          }
          ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let response = ui.add_enabled(has_history, egui::Button::new("清除历史记录").small());
            explain(&response, &TIP_CLEAR_HISTORY);
            request_clear |= response.clicked();
          });
        });
        if panel.confirm_clear_history && has_history {
          ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("清除全部 {} 条游玩记录？此操作不可撤销。", panel.song.history.len())).size(11.5).color(DANGER));
            if ui.small_button("确认清除").clicked() {
              clear_history = true;
            }
            if ui.small_button("取消").clicked() {
              cancel_clear = true;
            }
          });
        }
        if panel.song.history.is_empty() {
          let response = ui.label(egui::RichText::new("还没有游玩记录。").size(11.5).color(MUTED));
          explain(&response, &TIP_HISTORY);
        } else {
          for record in panel.song.history.iter().rev().take(12) {
            history_row(ui, record);
          }
          if panel.song.history.len() > 12 {
            hint(ui, format!("仅显示最近 12 次，共 {} 次。", panel.song.history.len()));
          }
        }
      });
    },
  );

  if name_changed {
    if current {
      let name = panel.song.name.clone();
      data.rename_song(&name);
    } else if let Some(hash) = target {
      let display = panel.song.display_name(&fallback_name).to_owned();
      if let Some(entry) = data.recent.iter_mut().find(|entry| entry.hash == hash) {
        entry.title = display;
      }
      match save_song_data(hash, &panel.song) {
      Ok(()) => data.song_error = None,
      Err(error) => data.song_error = Some(error),
      }
    }
  }
  if path_changed && let Some(hash) = target {
    data.set_recent_path(hash, panel.path_input.clone());
  }

  if let Some(index) = delete_chart {
    if current {
      data.delete_chart_setting(index);
      panel.song = data.song.clone();
      panel.chart_name_input = data.chart_name_input.clone();
      data.dirty = true;
    } else if let Some(hash) = target
      && index < panel.song.charts.len()
    {
      panel.song.charts.remove(index);
      if let Err(error) = save_song_data(hash, &panel.song) {
        data.song_error = Some(error);
      }
    }
  }
  if load_chart.is_some()
    && current
    && let Some(index) = load_chart
    && data.load_chart_setting(index)
  {
    panel.chart_name_input = data.chart_name_input.clone();
    data.dirty = true;
  }
  if current && (save_chart || overwrite_chart) {
    data.song = panel.song.clone();
    data.chart_name_input = panel.chart_name_input.clone();
    let name = panel.chart_name_input.clone();
    if data.save_chart_setting(&name, overwrite_chart) {
      panel.song = data.song.clone();
      panel.chart_name_input = data.chart_name_input.clone();
      data.dirty = true;
    }
  }
  if current && apply_default_chart {
    data.apply_default_chart();
    panel.song = data.song.clone();
    panel.chart_name_input = next_chart_name(&panel.song.charts);
    data.chart_name_input = panel.chart_name_input.clone();
    data.dirty = true;
  }
  if request_clear {
    panel.confirm_clear_history = true;
  }
  if clear_history {
    if current {
      data.clear_history();
      panel.song = data.song.clone();
    } else if let Some(hash) = target {
      panel.song.history.clear();
      match save_song_data(hash, &panel.song) {
      Ok(()) => data.song_error = None,
      Err(error) => data.song_error = Some(error),
      }
    }
    panel.confirm_clear_history = false;
  } else if cancel_clear {
    panel.confirm_clear_history = false;
  }

  if close || (!recent.open && ctx.input(|input| input.key_pressed(egui::Key::Escape))) {
    close_chart_info(&mut data, &mut panel);
  }
}

fn history_row(ui: &mut egui::Ui, record: &PlayRecord) {
  let color = match record.grade() {
  "SSS" | "S" => GOLD,
  "A" => ACCENT,
  "D" | "F" | "E" => DANGER,
  _ => TEXT,
  };
  let row = ui.horizontal(|ui| {
    ui.label(egui::RichText::new(record.when()).size(10.0).color(MUTED));
    ui.label(egui::RichText::new(record.grade()).size(12.0).strong().color(color));
    ui.label(egui::RichText::new(format!("{:07}", record.score)).size(12.0).color(TEXT));
    ui.label(egui::RichText::new(format!("{:.2}%", record.accuracy * 100.0)).size(10.5).color(MUTED));
    ui.label(egui::RichText::new(format!("P{} G{} N{} M{}", record.perfect, record.good, record.normal, record.miss)).size(10.0).color(MUTED));
    if record.full_combo {
      ui.label(egui::RichText::new("FC").size(10.0).strong().color(GOLD));
    }
    ui.label(egui::RichText::new(format!("×{:.2}", record.rate)).size(10.0).color(MUTED));
    if let Some(chart) = &record.chart {
      clipped_label(ui, chart, egui::RichText::new(chart).size(10.0).color(MUTED), 100.0);
    }
  });
  let offset = record.average_offset_ms.map_or_else(|| "—".to_owned(), |value| format!("{value:+.0} ms"));
  row.response.on_hover_text(format!("难度 {} · 最大连击 {} / {} · 平均偏移 {offset}", record.difficulty, record.max_combo, record.notes));
}
