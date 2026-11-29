use bevy::prelude::Resource;

use crate::song::SongData;

/// Shared overlay state for the options window. It can be opened from the menu
/// or from the pause screen; playback rate is disabled in the latter because it
/// would invalidate the running song.
#[derive(Resource, Default)]
pub struct SettingsPanel {
  pub open: bool,
  pub from_pause: bool,
  pub confirm_reset: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewSection {
  /// Channel merging, lane counts and the gain / gate bands.
  Analysis,
  #[default]
  Interface,
  Background,
  Lanes,
  Display,
  /// Hit effects, hit sound volume and the per-lane test buttons.
  Feedback,
}

impl PreviewSection {
  pub const ALL: [(Self, &'static str); 6] = [(Self::Analysis, "分析"), (Self::Interface, "界面"), (Self::Background, "背景"), (Self::Lanes, "音符列"), (Self::Display, "游玩显示"), (Self::Feedback, "打击效果")];
}

/// The "chart info" page holding one song's name, media path, saved chart
/// presets and play history. It is opened from the menu or from a row of the
/// "switch chart" overlay, so its target song does not have to be the loaded
/// one.
#[derive(Resource, Default)]
pub struct ChartInfoPanel {
  pub open: bool,
  /// Content hash whose data is shown; `None` when no song is loaded.
  pub target: Option<u64>,
  /// Editable copy of the target song's data.
  pub song: SongData,
  /// Name typed into the "save chart preset" field.
  pub chart_name_input: String,
  /// Editable media path stored in the matching recent-file entry.
  pub path_input: String,
  /// Set while the "clear history" button waits for a second click.
  pub confirm_clear_history: bool,
}

/// State of the dedicated appearance / preview page. Like [`SettingsPanel`] it
/// can be opened from the menu or over a paused song. The page is rendered by
/// the real gameplay pipeline, so it owns no visual state of its own.
#[derive(Resource, Default)]
pub struct PreviewPanel {
  pub open: bool,
  pub from_pause: bool,
  pub section: PreviewSection,
  /// Lane currently waiting for a keyboard press to bind.
  pub listening: Option<usize>,
  /// Collapse the controls so the rendered playfield fills the whole window.
  pub compact: bool,
  /// Fire one test hit on the next frame; used by the screenshot CLI.
  pub auto_test: bool,
  /// Set when chart-generation options were edited in the paused preview; closing then rebuilds the run.
  pub chart_changed: bool,
  /// Set when the next gameplay start must rebuild the run but stay paused; consumed by [`crate::game::setup_game`].
  pub restart_paused: bool,
}

/// The "past charts" overlay, opened from the menu and the chart info page.
/// It lists previously opened media files and lets one be re-opened by path.
#[derive(Resource, Default)]
pub struct RecentPanel {
  pub open: bool,
  /// Index into [`AppData::recent`] whose metadata is shown.
  pub selected: Option<usize>,
  /// Row waiting for the second click that deletes its chart data.
  pub confirm_delete: Option<usize>,
  /// Missing-file / load error shown inside the panel.
  pub error: Option<String>,
  /// Play data of the selected entry, cached by content hash. Reading it from
  /// disk on every frame would mean a file read and JSON parse per frame.
  pub selected_song: Option<(u64, SongData)>,
}

#[derive(Clone, Debug)]
pub struct RunResult {
  pub title: String,
  pub difficulty: u8,
  pub score: u64,
  pub perfect: u32,
  pub good: u32,
  pub normal: u32,
  pub miss: u32,
  pub max_combo: u32,
  pub notes: u32,
  pub accuracy: f32,
  pub full_combo: bool,
  pub rate: f32,
  /// Mean signed residual press error in milliseconds; `None` for autoplay or
  /// when no timed press was made.
  pub average_offset_ms: Option<f32>,
  /// True when the whole run was judged for the player (the "自动演示"
  /// option). Demo runs are shown but never enter the play history.
  pub autoplay: bool,
  pub best_score: Option<u64>,
}

/// Accuracy grade shared by the result screen and the compact history list.
pub fn grade(accuracy: f32, full_combo: bool) -> &'static str {
  if full_combo && accuracy >= 0.99 {
    "SSS"
  } else if accuracy >= 0.975 {
    "SS"
  } else if accuracy >= 0.95 {
    "S"
  } else if accuracy >= 0.9 {
    "A"
  } else if accuracy >= 0.85 {
    "B"
  } else if accuracy >= 0.75 {
    "C"
  } else if accuracy >= 0.5 {
    "D"
  } else if accuracy >= 0.25 {
    "E"
  } else {
    "F"
  }
}

impl RunResult {
  pub fn grade(&self) -> &'static str { grade(self.accuracy, self.full_combo) }
}
