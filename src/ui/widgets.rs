use bevy_egui::egui;

use super::style::*;
use super::tips::*;
use crate::app::{AppData, PreviewPanel, RecentPanel};
use crate::config::RestartThreshold;
use crate::tuning::Field;

pub(super) fn open_recent_panel(panel: &mut RecentPanel, data: &AppData) {
  panel.open = true;
  panel.error = None;
  panel.selected = (!data.recent.is_empty()).then_some(0);
  panel.path_input = data.recent.first().map_or_else(String::new, |entry| entry.path.clone());
}

pub(super) fn play_options_ui(ui: &mut egui::Ui, data: &mut AppData) {
  ui.horizontal_wrapped(|ui| {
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
