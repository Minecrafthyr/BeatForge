use bevy::prelude::Resource;

/// Shared overlay state for the detailed settings window. It can be opened
/// from the menu or from the pause screen; the analysis section is hidden in
/// the latter because it would invalidate the running chart.
#[derive(Resource, Default)]
pub struct SettingsPanel {
  pub open: bool,
  pub from_pause: bool,
  pub confirm_reset: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewSection {
  #[default]
  Interface,
  Background,
  Lanes,
  Notes,
  Display,
  /// Hit effects, hit sounds and the per-lane test buttons.
  Feedback,
}

impl PreviewSection {
  pub const ALL: [(Self, &'static str); 6] = [(Self::Interface, "界面"), (Self::Background, "背景"), (Self::Lanes, "音符列"), (Self::Notes, "音符"), (Self::Display, "游玩显示"), (Self::Feedback, "打击效果")];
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
}

/// The "past charts" overlay, opened from the menu and the detailed settings.
/// It lists previously opened media files and lets one be re-opened by path.
#[derive(Resource, Default)]
pub struct RecentPanel {
  pub open: bool,
  /// Index into [`AppData::recent`] whose metadata is shown.
  pub selected: Option<usize>,
  /// Editable path used by the panel's "open" button.
  pub path_input: String,
  /// Missing-file / load error shown inside the panel.
  pub error: Option<String>,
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
