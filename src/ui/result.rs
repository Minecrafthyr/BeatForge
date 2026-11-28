use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::open_chart_info;
use crate::app::{AppData, ChartInfoPanel, RESULT_LOOP_DELAY, RecentPanel, Screen};
use crate::tuning::Field;

pub fn result_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut next: ResMut<NextState<Screen>>) {
  let Ok(ctx) = contexts.ctx_mut() else { return };
  // Take the result for the duration of the frame instead of cloning it every
  // frame; it is put back unless a button leaves the screen.
  let Some(result) = data.result.take() else { return };
  reset_zoom(ctx);
  apply_contrast_style(ctx, &data.appearance);
  if data.params.loop_song {
    ctx.request_repaint();
  }
  let grade_color = match result.grade() {
  "SSS" | "SS" | "S" => GOLD,
  "A" => ACCENT,
  "B" => OKAY,
  "D" => DANGER,
  _ => TEXT,
  };
  let mut replay = false;
  let mut leave = false;
  egui::Window::new("result").title_bar(false).resizable(false).collapsible(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(620.0, 630.0)).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
    ui.vertical_centered(|ui| {
      let width = ui.available_width();
      clipped_label(ui, &result.title, egui::RichText::new(&result.title).size(15.0).color(MUTED), width);

      ui.label(egui::RichText::new(result.grade()).size(74.0).strong().color(grade_color));
      ui.label(egui::RichText::new(format!("{:07}", result.score)).size(30.0).strong().color(TEXT));
      ui.label(egui::RichText::new(if result.full_combo { "FULL COMBO" } else { "CLEAR" }).size(13.0).color(if result.full_combo { GOLD } else { MUTED }));
      ui.add_space(8.0);
    });
    ui.separator();
    ui.add_space(6.0);
    egui::Grid::new("result-stats").num_columns(2).spacing([40.0, 6.0]).show(ui, |ui| {
      result_row(ui, "完美", result.perfect.to_string(), GOLD);
      result_row(ui, "良好", result.good.to_string(), egui::Color32::from_rgb(110, 235, 160));
      result_row(ui, "偏移", result.normal.to_string(), egui::Color32::from_rgb(140, 184, 245));
      result_row(ui, "错过", result.miss.to_string(), DANGER);
      result_row(ui, "最大连击", result.max_combo.to_string(), TEXT);
      result_row(ui, "准确率", format!("{:.2}%", result.accuracy * 100.0), TEXT);
      result_row(ui, "音符", result.notes.to_string(), MUTED);
      result_row(ui, "倍速", format!("×{:.2}", result.rate), MUTED);
      result_row(ui, "平均偏移", result.average_offset_ms.map_or_else(|| "—".to_owned(), |value| format!("{value:+.0} ms")), MUTED);
      if result.autoplay {
        // A demo run may exceed the best score, so a signed delta would be
        // misleading; say plainly that the run was not recorded instead.
        result_row(ui, "历史最佳", result.best_score.map_or_else(|| "—".to_owned(), |best| format!("{best:07}")), MUTED);
        result_row(ui, "记录", "自动演示 · 不计入历史".to_owned(), ACCENT);
      } else {
        result_row(ui, "历史最佳", result.best_score.map_or_else(|| "首次游玩".to_owned(), |best| format!("{best:07}")), MUTED);
        let (delta_text, delta_color) = match result.best_score {
        Some(best) => {
          let delta = result.score as i64 - best as i64;
          (
            format!("{delta:+}"),
            if delta > 0 {
              GOLD
            } else if delta < 0 {
              DANGER
            } else {
              MUTED
            },
          )
        }
        None => ("—".to_owned(), MUTED),
        };
        result_row(ui, "与最佳差值", delta_text, delta_color);
      }
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
      let mut looping = data.params.loop_song;
      let response = ui.checkbox(&mut looping, "单曲循环");
      explain(&response, &TIP_LOOP_SONG);
      if response.changed() {
        data.params.loop_song = looping;
        data.mark_manual(Field::LoopSong);
        data.result_loop_remaining = if looping { RESULT_LOOP_DELAY } else { 0.0 };
      }
      if looping {
        hint(ui, format!("{:.0} 秒后自动重开", data.result_loop_remaining.max(0.0).ceil()));
      }
    });
    ui.add_space(8.0);
    let width = ui.available_width();
    if ui.add_sized([width, 42.0], egui::Button::new(egui::RichText::new("再来一次").size(16.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT)).clicked() {
      replay = true;
    }
    ui.add_space(6.0);
    if ui.add_sized([width, 34.0], egui::Button::new(egui::RichText::new("回到菜单").size(13.0))).clicked() {
      leave = true;
    }
  });
  if replay {
    data.result_loop_remaining = 0.0;
    data.ensure_chart();
    next.set(Screen::Game);
  } else if leave {
    data.result_loop_remaining = 0.0;
    next.set(Screen::Menu);
  } else {
    data.result = Some(result);
  }
}

fn result_row(ui: &mut egui::Ui, label: &str, value: String, color: egui::Color32) {
  ui.label(egui::RichText::new(label).size(13.0).color(MUTED));
  ui.label(egui::RichText::new(value).size(14.0).strong().color(color));
  ui.end_row();
}

/// Overlay listing previously opened files. Entered from either the menu or
/// the chart info page, so it is drawn after both of them.
pub fn recent_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut panel: ResMut<RecentPanel>, mut chart_info: ResMut<ChartInfoPanel>) {
  if !panel.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  apply_contrast_style(ctx, &data.appearance);
  let entries = &data.recent;
  let current_hash = data.song_hash;
  let selected = panel.selected.filter(|&index| index < entries.len());
  let pending_delete = panel.confirm_delete.filter(|&index| index < entries.len());
  let mut close = false;
  let mut select = None;
  let mut open_path = None;
  let mut details = None;
  let mut remove = None;
  let mut delete_chart = None;
  let mut cancel_delete = false;

  let modal = egui::Modal::new(egui::Id::new("beatforge-recent")).frame(modal_frame(&data.appearance)).show(ctx, |ui| {
    ui.set_width(720.0);
    ui.horizontal(|ui| {
      ui.label(egui::RichText::new("切换谱面").size(22.0).strong().color(ACCENT));
      ui.label(egui::RichText::new("按最近打开时间排序；选择一条记录即可切换曲目。").size(11.5).color(MUTED));
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("关闭").clicked() {
          close = true;
        }
      });
    });
    ui.add_space(4.0);
    ui.separator();

    if entries.is_empty() {
      ui.add_space(10.0);
      hint(ui, "还没有打开过可重新载入的文件。载入音频或视频后会自动记录在这里。");
      ui.add_space(10.0);
    } else {
      let mut when = String::new();
      egui::ScrollArea::vertical().max_height(250.0).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
        for (index, entry) in entries.iter().enumerate() {
          let is_selected = selected == Some(index);
          ui.horizontal(|ui| {
            let title_width = (ui.available_width() - 340.0).max(120.0);
            let title = ui
              .scope(|ui| {
                ui.set_max_width(title_width);
                ui.add(egui::Button::selectable(is_selected, egui::RichText::new(&entry.title).size(12.5)).truncate())
              })
              .inner;
            if title.clicked() {
              select = Some(index);
            }
            if current_hash == Some(entry.hash) {
              ui.label(egui::RichText::new("当前").size(10.0).strong().color(ACCENT));
            }
            ui.label(egui::RichText::new(format!("#{:016x}", entry.hash)).size(10.0).color(MUTED));
            entry.when_into(&mut when);
            ui.label(egui::RichText::new(&when).size(10.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
              if ui.small_button("删除").clicked() {
                panel.confirm_delete = Some(index);
              }
              if ui.small_button("详情").clicked() {
                details = Some(index);
              }
              if ui.small_button("打开").clicked() {
                select = Some(index);
                open_path = Some(entry.path.clone());
              }
            });
          });
          let missing = !std::path::Path::new(&entry.path).is_file();
          let path_width = ui.available_width().max(80.0);
          clipped_label(ui, &entry.path, egui::RichText::new(&entry.path).size(10.5).color(if missing { DANGER } else { MUTED }), path_width);
          if pending_delete == Some(index) {
            ui.horizontal(|ui| {
              ui.label(egui::RichText::new(format!("删除《{}》的全部谱面设置与游玩历史？此操作不可撤销。", entry.title)).size(11.5).color(DANGER));
              if ui.small_button("确认删除").clicked() {
                delete_chart = Some(index);
              }
              if ui.small_button("取消").clicked() {
                cancel_delete = true;
              }
            });
          }
          if index + 1 < entries.len() {
            ui.add_space(2.0);
          }
        }
      });
    }

    section_separator(ui);
    if let Some(entry) = selected.and_then(|index| entries.get(index)) {
      let song = crate::song::load_song(entry.hash);
      let missing = !std::path::Path::new(&entry.path).is_file();
      ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("谱面记录").size(12.5).strong().color(ACCENT));
        ui.label(egui::RichText::new(format!("#{:016x}", entry.hash)).size(10.5).color(MUTED));
        ui.label(egui::RichText::new(format!("{} 个谱面设置 · {} 次游玩", song.charts.len(), song.history.len())).size(10.5).color(MUTED));
        if let Some(best) = song.best() {
          ui.label(egui::RichText::new(format!("最佳 {:07} · {:.2}%", best.score, best.accuracy * 100.0)).size(10.5).color(GOLD));
        }
        ui.label(egui::RichText::new(if missing { "文件不存在" } else { "文件存在" }).size(10.5).color(if missing { DANGER } else { MUTED }));
      });
      if !song.charts.is_empty() {
        let mut names = String::from("谱面设置：");
        for (index, chart) in song.charts.iter().take(6).enumerate() {
          if index > 0 {
            names.push_str(" · ");
          }
          names.push_str(&chart.name);
        }
        hint(ui, names);
      }
    } else {
      hint(ui, "选择一条记录查看它的谱面设置与游玩记录。");
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
      let remove_button = ui.add_enabled(selected.is_some(), egui::Button::new("仅移除记录"));
      if remove_button.clicked() {
        remove = selected;
      }
      hint(ui, "“删除”会移除磁盘上的谱面资料；“仅移除记录”只从列表隐藏。");
    });
    if let Some(error) = &panel.error {
      ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
    }
  });

  if let Some(index) = select {
    panel.selected = Some(index);
    panel.error = None;
  }
  if let Some(index) = delete_chart {
    let deleted_hash = data.recent.get(index).map(|entry| entry.hash);
    match data.delete_recent_chart(index) {
    Ok(()) => {
      panel.confirm_delete = None;
      panel.selected = if data.recent.is_empty() { None } else { Some(index.min(data.recent.len() - 1)) };
      panel.error = None;
      if chart_info.target == deleted_hash {
        chart_info.open = false;
      }
    }
    Err(error) => {
      panel.confirm_delete = None;
      panel.error = Some(error);
    }
    }
  } else if cancel_delete {
    panel.confirm_delete = None;
  }
  if let Some(index) = remove {
    data.remove_recent(index);
    panel.selected = if data.recent.is_empty() { None } else { Some(index.min(data.recent.len() - 1)) };
    panel.error = None;
  }
  if let Some(index) = details
    && let Some(entry) = data.recent.get(index)
  {
    let hash = entry.hash;
    panel.selected = Some(index);
    panel.open = false;
    open_chart_info(&mut chart_info, &data, Some(hash));
  } else if let Some(path) = open_path {
    match data.open_recent(&path) {
    Ok(()) => {
      panel.open = false;
      panel.error = None;
    }
    Err(error) => {
      panel.error = Some(error);
    }
    }
  } else if close || modal.should_close() {
    panel.open = false;
  }
}
