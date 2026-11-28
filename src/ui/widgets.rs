use bevy_egui::egui;

use super::style::*;
use super::tips::*;
use crate::app::{AppData, ChartInfoPanel, PreviewPanel, RecentPanel};
use crate::config::RestartThreshold;
use crate::tuning::Field;

pub(super) fn open_recent_panel(panel: &mut RecentPanel, data: &AppData) {
  panel.open = true;
  panel.error = None;
  panel.confirm_delete = None;
  panel.selected = (!data.recent.is_empty()).then_some(0);
}

/// Opens the chart info page for `target`, copying its data into the panel.
/// A target that is not the loaded song can still be viewed and edited, but
/// applying its presets is disabled until it is opened.
pub(super) fn open_chart_info(panel: &mut ChartInfoPanel, data: &AppData, target: Option<u64>) {
  panel.open = true;
  panel.target = target;
  panel.confirm_clear_history = false;
  let entry = target.and_then(|hash| data.recent.iter().find(|entry| entry.hash == hash));
  panel.path_input = entry.map_or_else(String::new, |entry| entry.path.clone());
  let current = target.is_some() && target == data.song_hash;
  panel.song = if current { data.song.clone() } else { target.map(crate::song::load_song).unwrap_or_default() };
  let fallback = if current { data.song_name() } else { entry.map_or("未命名", |entry| entry.title.as_str()) };
  if panel.song.name.trim().is_empty() {
    panel.song.name = fallback.to_owned();
  }
  panel.chart_name_input = if current { data.chart_name_input.clone() } else { crate::song::next_chart_name(&panel.song.charts) };
}

pub(super) fn play_options_ui(ui: &mut egui::Ui, data: &mut AppData) {
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::Autoplay);
    let response = ui.checkbox(&mut data.params.autoplay, "自动演示");
    explain(&response, &TIP_AUTOPLAY);
    manual_on_change(data, Field::Autoplay, &response);
    source_chip(ui, data, Field::LoopSong);
    let response = ui.checkbox(&mut data.params.loop_song, "单曲循环");
    explain(&response, &TIP_LOOP_SONG);
    manual_on_change(data, Field::LoopSong, &response);
    source_chip(ui, data, Field::BackgroundPause);
    let response = ui.checkbox(&mut data.params.background_pause, "后台暂停");
    explain(&response, &TIP_BACKGROUND_PAUSE);
    manual_on_change(data, Field::BackgroundPause, &response);
  });
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::RestartThreshold);
    label_tip(ui, "失误重开", &TIP_RESTART_THRESHOLD);
    for (threshold, label) in RestartThreshold::OPTIONS {
      let response = ui.selectable_value(&mut data.params.restart_threshold, threshold, label);
      let tip = Tip { title: "失误重开", detail: threshold.description(), default: "关闭" };
      explain(&response, &tip);
      manual_on_change(data, Field::RestartThreshold, &response);
    }
  });
  hint(ui, "失误重开会立即从曲目开头重来，本次游玩不会写入历史。");
}

/// Opens the dedicated appearance / preview page. The page is driven by the
/// real gameplay scene, so opening it from the menu starts a preview run.
pub(super) fn open_preview(preview: &mut PreviewPanel, from_pause: bool) {
  preview.open = true;
  preview.from_pause = from_pause;
  preview.listening = None;
  preview.compact = false;
  preview.auto_test = false;
}
