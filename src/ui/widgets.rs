use crate::app::{AppData, ChartInfoPanel, PreviewPanel, RecentPanel};

pub(super) fn open_recent_panel(panel: &mut RecentPanel, data: &AppData) {
  panel.open = true;
  panel.error = None;
  panel.confirm_delete = None;
  panel.selected = (!data.recent.is_empty()).then_some(0);
  panel.selected_song = None;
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

/// Opens the dedicated appearance / preview page. The page is driven by the
/// real gameplay scene, so opening it from the menu starts a preview run.
pub(super) fn open_preview(preview: &mut PreviewPanel, from_pause: bool) {
  preview.open = true;
  preview.from_pause = from_pause;
  preview.listening = None;
  preview.compact = false;
  preview.auto_test = false;
  preview.chart_changed = false;
  preview.restart_paused = false;
}
