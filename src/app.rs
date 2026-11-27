//! Shared application state: screen flow, media loading, file picker and results.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use bevy::prelude::*;
use bevy::window::{FileDragAndDrop, Monitor, OnMonitor, PrimaryWindow, WindowOccluded};
use bevy::winit::{UpdateMode, WinitSettings};
use serde::{Deserialize, Deserializer, Serialize};

use crate::chart;
use crate::config::{Params, RecentSong};
use crate::demo::demo_media;
use crate::loader::{LoadedMedia, load};
use crate::song::SongData;
use crate::tuning::{Field, Layers, Origin};

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
  #[default]
  Menu,
  Game,
  Result,
}

#[derive(Resource, Clone, Debug, Default)]
pub struct StartOptions {
  pub path: Option<PathBuf>,
  pub demo: bool,
  pub auto_start: bool,
  pub autoplay: bool,
  /// Capture one frame after this many seconds of gameplay, then exit.
  pub capture_at: Option<f32>,
  pub capture_path: Option<PathBuf>,
  pub capture_menu: Option<PathBuf>,
  /// Open the appearance / preview page after a short delay, capture it, exit.
  pub capture_preview: Option<PathBuf>,
  /// Pause the song at this song-clock second (development flag: exercises the
  /// pause screen, and whatever it must freeze, without keyboard input).
  pub pause_at: Option<f32>,
  /// Resume that many wall seconds after `pause_at` (development flag).
  pub resume_after: Option<f32>,
  pub benchmark: Option<f32>,
  pub difficulty: Option<u8>,
  pub rate: Option<f32>,
}

/// Seconds the result screen waits before a looping run starts again, giving
/// the player a moment to read the score and turn the loop off.
pub const RESULT_LOOP_DELAY: f32 = 4.0;

/// How gameplay text separates itself from the background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextContrast {
  None,
  #[default]
  Shadow,
  Background,
}

impl TextContrast {
  pub const OPTIONS: [(Self, &'static str); 3] = [(Self::None, "无"), (Self::Shadow, "阴影"), (Self::Background, "背景")];
}

/// Visual style of the flash that appears when a note is judged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HitEffect {
  Off,
  #[default]
  Glow,
  Ring,
}

impl HitEffect {
  pub const OPTIONS: [(Self, &'static str); 3] = [(Self::Off, "关闭"), (Self::Glow, "光晕"), (Self::Ring, "圆圈")];
}

/// Frame pacing selected in the settings panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FpsLimit {
  #[default]
  Vsync,
  Unlimited,
  Cap30,
  Cap60,
  Cap90,
  Cap120,
  Cap144,
  Cap240,
}

impl FpsLimit {
  pub const OPTIONS: [(Self, &'static str); 8] = [(Self::Vsync, "垂直同步"), (Self::Unlimited, "不限制"), (Self::Cap30, "30 FPS"), (Self::Cap60, "60 FPS"), (Self::Cap90, "90 FPS"), (Self::Cap120, "120 FPS"), (Self::Cap144, "144 FPS"), (Self::Cap240, "240 FPS")];

  /// Target frame rate, or `None` for vsync / unlimited.
  pub fn cap(self) -> Option<u32> {
    match self {
    Self::Vsync | Self::Unlimited => None,
    Self::Cap30 => Some(30),
    Self::Cap60 => Some(60),
    Self::Cap90 => Some(90),
    Self::Cap120 => Some(120),
    Self::Cap144 => Some(144),
    Self::Cap240 => Some(240),
    }
  }
}

/// Shape of the lane background behind the falling notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneStyle {
  #[default]
  Bar,
  Line,
}

impl LaneStyle {
  pub const OPTIONS: [(Self, &'static str); 2] = [(Self::Bar, "柱形"), (Self::Line, "线形")];
}

/// How background media fits the window. `Cover` fills the window and crops
/// the overflow; `Contain` keeps the whole picture visible inside black bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundFit {
  #[default]
  Cover,
  Contain,
}

impl BackgroundFit {
  pub const OPTIONS: [(Self, &'static str); 2] = [(Self::Cover, "铺满"), (Self::Contain, "完整显示")];
}

/// Upper bound for decoded background/video frames, measured on the longest
/// edge. `Screen` follows the monitor hosting the window, so the default never
/// decodes more pixels than the player can actually see.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoResolution {
  #[default]
  Screen,
  Hd720,
  Hd1080,
  Qhd1440,
  Uhd2160,
  /// Decode at the source resolution even when it exceeds the monitor.
  Source,
}

impl VideoResolution {
  pub const OPTIONS: [(Self, &'static str); 6] = [(Self::Screen, "屏幕大小"), (Self::Hd720, "720p"), (Self::Hd1080, "1080p"), (Self::Qhd1440, "1440p"), (Self::Uhd2160, "2160p"), (Self::Source, "原始")];

  /// Longest decoded edge, or `None` for the unconstrained source size.
  pub fn max_edge(self, screen_edge: u32) -> Option<u32> {
    match self {
    Self::Screen => Some(screen_edge.max(2)),
    Self::Hd720 => Some(1280),
    Self::Hd1080 => Some(1920),
    Self::Qhd1440 => Some(2560),
    Self::Uhd2160 => Some(3840),
    Self::Source => None,
    }
  }
}

/// Physical size of the display currently hosting the main window. Updated
/// every frame so the "屏幕大小" decode option follows monitor changes.
#[derive(Resource, Debug, Clone, Copy)]
pub struct ScreenInfo {
  /// Longest physical edge of the monitor, in pixels.
  pub max_edge: u32,
}

impl Default for ScreenInfo {
  fn default() -> Self { Self { max_edge: 1920 } }
}

pub fn update_screen_info(windows: Query<&OnMonitor, With<PrimaryWindow>>, monitors: Query<&Monitor>, mut info: ResMut<ScreenInfo>) { info.max_edge = windows.single().ok().and_then(|on_monitor| monitors.get(on_monitor.0).ok()).map(|monitor| monitor.physical_width.max(monitor.physical_height)).filter(|edge| *edge > 1).unwrap_or(1920); }

/// One independently configurable lane color category (background, note or key
/// hint). A solid color wins over per-lane overrides, which in turn use the
/// generated cyan-to-violet gradient.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaneColorSet {
  /// Per-lane overrides; `None` falls back to the generated palette.
  pub overrides: Vec<Option<[f32; 3]>>,
  /// When set, every lane uses this single color.
  pub solid: Option<[f32; 3]>,
}

/// Accepts both the current object form and the legacy per-lane array.
fn deserialize_lane_colors<'de, D>(deserializer: D) -> Result<LaneColorSet, D::Error>
where D: Deserializer<'de> {
  #[derive(Deserialize)]
  #[serde(untagged)]
  enum Compat {
    Current(LaneColorSet),
    Legacy(Vec<Option<[f32; 3]>>),
  }
  Ok(match Compat::deserialize(deserializer)? {
  Compat::Current(set) => set,
  Compat::Legacy(overrides) => LaneColorSet { overrides, solid: None },
  })
}

impl LaneColorSet {
  /// Resolves the set against `fallback`, which is the generated lane palette
  /// for lane categories and the lane's note color for note-type overrides.
  pub fn resolve(&self, lane: usize, fallback: [f32; 3]) -> [f32; 3] { self.solid.or_else(|| self.overrides.get(lane).copied().flatten()).unwrap_or(fallback) }

  pub fn color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.resolve(lane, lane_palette(lane, lane_count)) }

  pub fn is_override(&self, lane: usize) -> bool { self.overrides.get(lane).is_some_and(Option::is_some) }

  /// True when the set defers every lane to the generated palette / base color.
  pub fn is_auto(&self) -> bool { self.solid.is_none() && self.overrides.iter().all(Option::is_none) }

  pub fn set_override(&mut self, lane: usize, color: [f32; 3]) {
    let length = self.overrides.len().max(lane + 1);
    self.overrides.resize(length, None);
    self.overrides[lane] = Some(color);
  }

  pub fn clear_override(&mut self, lane: usize) {
    if lane < self.overrides.len() {
      self.overrides[lane] = None;
    }
  }

  pub fn clear(&mut self) {
    self.overrides.clear();
    self.solid = None;
  }
}

/// User-adjustable visual tint. Panel and lane alphas can go all the way to an
/// opaque 100%; the defaults stay low so the background remains visible.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
  pub tint: [f32; 3],
  pub panel_alpha: f32,
  pub lane_alpha: f32,
  /// Tinted overlay drawn above the background image / video. 100% is opaque.
  pub backdrop_alpha: f32,
  /// Contrast treatment applied to egui screens and the gameplay HUD.
  pub text_contrast: TextContrast,
  /// Opacity of the text background plate in [`TextContrast::Background`] mode.
  pub text_background_alpha: f32,
  /// Flash style shown on a successful hit.
  pub effect_style: HitEffect,
  /// Fade the intro information after the song starts.
  pub fade_game_info: bool,
  /// Show the lane key labels under the judgement line.
  pub show_key_labels: bool,
  /// Show the song / difficulty line in the top-right corner.
  pub show_top_info: bool,
  /// Show the judgement name ("完美", "偏移", ...) on every hit.
  pub show_hit_names: bool,
  /// Show a live FPS counter in the gameplay HUD.
  pub show_fps: bool,
  pub fps_limit: FpsLimit,
  /// Background image / GIF / video path. Defaults to the bundled image; an
  /// empty string means no background (fully transparent).
  pub background_path: String,
  /// Fill the window (cover) or show the whole frame with black bars (contain).
  pub background_fit: BackgroundFit,
  /// Longest decoded edge for background images, GIFs and videos.
  pub video_resolution: VideoResolution,
  /// Lane background shape.
  pub lane_style: LaneStyle,
  /// Per-lane background colors. Accepts the old `Vec<Option<[f32; 3]>>` form.
  #[serde(default, deserialize_with = "deserialize_lane_colors")]
  pub lane_colors: LaneColorSet,
  /// Per-lane note colors used by every note kind that still follows the lane.
  pub note_colors: LaneColorSet,
  /// Per-lane key-hint colors.
  pub key_colors: LaneColorSet,
  /// Note colors per kind. Each set may follow the lane note color, use one
  /// solid color, or override individual lanes.
  pub note_pass_colors: LaneColorSet,
  pub note_hit_colors: LaneColorSet,
  pub note_hold_colors: LaneColorSet,
  /// Per-lane key overrides by display name; missing entries use the default layout.
  pub lane_keys: Vec<String>,
  /// Legacy switch from before `background_path` became the only background
  /// control. Read during migration, never written again.
  #[serde(default, rename = "background_image", skip_serializing)]
  pub legacy_background_image: Option<bool>,
  /// Version-2 solid note-kind colors, migrated into the per-kind color sets.
  #[serde(default, rename = "note_pass_color", skip_serializing)]
  pub legacy_note_pass_color: Option<[f32; 3]>,
  #[serde(default, rename = "note_hit_color", skip_serializing)]
  pub legacy_note_hit_color: Option<[f32; 3]>,
  #[serde(default, rename = "note_hold_color", skip_serializing)]
  pub legacy_note_hold_color: Option<[f32; 3]>,
}

impl Default for Appearance {
  fn default() -> Self {
    Self {
      tint: [0.72, 0.84, 1.0],
      panel_alpha: 0.5,
      lane_alpha: 0.16,
      backdrop_alpha: 0.0,
      text_contrast: TextContrast::Shadow,
      text_background_alpha: 0.38,
      effect_style: HitEffect::Glow,
      fade_game_info: true,
      show_key_labels: true,
      show_top_info: true,
      show_hit_names: true,
      show_fps: false,
      fps_limit: FpsLimit::Vsync,
      background_path: crate::background::DEFAULT_BACKGROUND_PATH.to_owned(),
      background_fit: BackgroundFit::Cover,
      video_resolution: VideoResolution::Screen,
      lane_style: LaneStyle::Bar,
      lane_colors: LaneColorSet::default(),
      note_colors: LaneColorSet::default(),
      key_colors: LaneColorSet::default(),
      note_pass_colors: LaneColorSet::default(),
      note_hit_colors: LaneColorSet::default(),
      note_hold_colors: LaneColorSet::default(),
      lane_keys: Vec::new(),
      legacy_background_image: None,
      legacy_note_pass_color: None,
      legacy_note_hit_color: None,
      legacy_note_hold_color: None,
    }
  }
}

impl Appearance {
  pub fn color(&self) -> Color { Color::srgb(self.tint[0], self.tint[1], self.tint[2]) }

  /// Darkened tint used by the backdrop overlay, so raising the slider actually
  /// dims the background / video instead of washing it out.
  pub fn backdrop_color(&self) -> [f32; 3] { [self.tint[0] * 0.35, self.tint[1] * 0.35, self.tint[2] * 0.35] }

  pub fn backdrop_color_bevy(&self) -> Color {
    let [red, green, blue] = self.backdrop_color();
    Color::srgb(red, green, blue)
  }

  /// Effective lane background color for `lane`.
  pub fn lane_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.lane_colors.color(lane, lane_count) }

  /// Effective note color for `lane`.
  pub fn note_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.note_colors.color(lane, lane_count) }

  /// Effective key-hint color for `lane`.
  pub fn key_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.key_colors.color(lane, lane_count) }

  pub fn lane_color_bevy(&self, lane: usize, lane_count: usize) -> Color {
    let [red, green, blue] = self.lane_color(lane, lane_count);
    Color::srgb(red, green, blue)
  }

  pub fn note_color_bevy(&self, lane: usize, lane_count: usize) -> Color {
    let [red, green, blue] = self.note_color(lane, lane_count);
    Color::srgb(red, green, blue)
  }

  /// Color set assigned to every note of one kind.
  pub fn note_kind_colors(&self, kind: crate::chart::NoteKind) -> &LaneColorSet {
    match kind {
    crate::chart::NoteKind::Pass => &self.note_pass_colors,
    crate::chart::NoteKind::Hit => &self.note_hit_colors,
    crate::chart::NoteKind::Hold => &self.note_hold_colors,
    }
  }

  pub fn note_kind_colors_mut(&mut self, kind: crate::chart::NoteKind) -> &mut LaneColorSet {
    match kind {
    crate::chart::NoteKind::Pass => &mut self.note_pass_colors,
    crate::chart::NoteKind::Hit => &mut self.note_hit_colors,
    crate::chart::NoteKind::Hold => &mut self.note_hold_colors,
    }
  }

  /// Note color after combining the per-lane note color with the type override.
  pub fn effective_note_color(&self, lane: usize, lane_count: usize, kind: crate::chart::NoteKind) -> [f32; 3] {
    let fallback = self.note_color(lane, lane_count);
    self.note_kind_colors(kind).resolve(lane, fallback)
  }

  pub fn note_color_bevy_for(&self, lane: usize, lane_count: usize, kind: crate::chart::NoteKind) -> Color {
    let [red, green, blue] = self.effective_note_color(lane, lane_count, kind);
    Color::srgb(red, green, blue)
  }

  pub fn key_color_bevy(&self, lane: usize, lane_count: usize) -> Color {
    let [red, green, blue] = self.key_color(lane, lane_count);
    Color::srgb(red, green, blue)
  }

  /// Effective key bound to `lane`, honoring the per-lane override.
  pub fn lane_key(&self, lane: usize, lane_count: usize) -> KeyCode { self.lane_keys.get(lane).and_then(|name| crate::input::key_from_name(name)).unwrap_or_else(|| crate::input::default_lane_keys(lane_count)[lane.min(lane_count.max(1) - 1)]) }

  pub fn lane_key_label(&self, lane: usize, lane_count: usize) -> &'static str { crate::input::key_label(self.lane_key(lane, lane_count)) }

  /// Lane key hints in left-to-right order, as a lazy iterator over the
  /// default / user-bound layout.
  pub fn lane_labels(&self, lane_count: usize) -> impl Iterator<Item = &'static str> + '_ { (0..lane_count).map(move |lane| self.lane_key_label(lane, lane_count)) }

  /// Appends [`Appearance::lane_labels`], separated by `separator`, to `out`.
  pub fn write_lane_labels(&self, lane_count: usize, separator: &str, out: &mut String) {
    for (index, label) in self.lane_labels(lane_count).enumerate() {
      if index > 0 {
        out.push_str(separator);
      }
      out.push_str(label);
    }
  }

  pub fn set_lane_key(&mut self, lane: usize, key: KeyCode) {
    if let Some(name) = crate::input::key_name(key) {
      let length = self.lane_keys.len().max(lane + 1);
      self.lane_keys.resize(length, String::new());
      self.lane_keys[lane] = name.to_owned();
    }
  }

  pub fn clear_lane_key(&mut self, lane: usize) {
    if lane < self.lane_keys.len() {
      self.lane_keys[lane].clear();
    }
  }
}

/// Generated cyan-to-violet gradient used when a lane has no custom color.
pub fn lane_palette(lane: usize, lane_count: usize) -> [f32; 3] {
  let t = if lane_count <= 1 { 0.0 } else { lane as f32 / (lane_count - 1) as f32 };
  let low = (0.32, 0.88, 0.98);
  let high = (0.78, 0.52, 1.0);
  [low.0 + (high.0 - low.0) * t, low.1 + (high.1 - low.1) * t, low.2 + (high.2 - low.2) * t]
}

/// Shared overlay state for the detailed settings window. It can be opened
/// from the menu or from the pause screen; the analysis section is hidden in
/// the latter because it would invalidate the running chart.
#[derive(Resource, Default)]
pub struct SettingsPanel {
  pub open: bool,
  pub from_pause: bool,
  pub confirm_reset: bool,
}

/// Sections of the dedicated appearance / preview page.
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
  /// Best score stored for this song before this run.
  pub best_score: Option<u64>,
}

/// Whether the window is currently in the background. While inactive, the main
/// camera is switched off so no frame is rendered or presented; gameplay keeps
/// running unless the separate "后台暂停" option pauses it.
#[derive(Resource, Default)]
pub struct BackgroundState {
  pub inactive: bool,
  /// Last occlusion flag reported by the window backend. Minimized or fully
  /// covered windows are treated as background even when they still own focus.
  occluded: bool,
  /// Set for the first frame after the window becomes active again. The camera
  /// stays off for that frame, which gives the systems that were frozen while
  /// suspended one update to rebuild the scene; the camera is switched on for
  /// the next frame, so the first frame the user sees is already complete.
  resumed: bool,
}

impl BackgroundState {
  pub fn is_background(&self) -> bool { self.inactive }

  /// True on the first frame after the window returned from the background.
  pub fn catching_up(&self) -> bool { self.resumed }
}

/// Tracks window focus / occlusion and toggles the gameplay camera. Without an
/// active camera Bevy skips acquiring a swap-chain texture and submits no draw
/// calls, which is the strongest rendering suspension available to a desktop
/// Bevy app.
pub fn update_background_state(windows: Query<(Entity, &Window), With<PrimaryWindow>>, mut occluded_events: MessageReader<WindowOccluded>, mut state: ResMut<BackgroundState>, mut cameras: Query<&mut Camera, With<Camera2d>>) {
  let Ok((entity, window)) = windows.single() else { return };
  let was_inactive = state.inactive;
  // The marker only covers one frame: clear the previous return before looking
  // at this frame's focus state. Doing it here (in `First`, before any UI or
  // gameplay system) means the catch-up systems still see it later this frame,
  // while the next frame starts from a clean slate.
  let was_catching_up = state.catching_up();
  state.resumed = false;
  for event in occluded_events.read() {
    if event.window == entity {
      state.occluded = event.occluded;
    }
  }
  // Focus is authoritative on Wayland, where the compositor does not report
  // occlusion; X11 and some desktop WMs additionally report WindowOccluded,
  // which also covers windows that are covered but still own focus.
  let inactive = !window.focused || state.occluded;
  if was_inactive == inactive {
    // The camera is re-enabled one frame after focus returns. The focus-return
    // frame is not presented: keeping the camera off until the following frame
    // means the window keeps its last suspended picture for one more refresh
    // instead of flashing a half-rebuilt UI, while every visible system has
    // already refreshed its state for the frame that comes next.
    if !inactive && was_catching_up {
      for mut camera in &mut cameras {
        camera.is_active = true;
      }
    }
    return;
  }
  state.inactive = inactive;
  state.resumed = !inactive;
  let render = !inactive && !state.resumed;
  for mut camera in &mut cameras {
    camera.is_active = render;
  }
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

enum LoadMsg {
  Progress(f32, String),
  Finished(Result<LoadedMedia, String>),
}

struct LoadJob {
  rx: Mutex<Receiver<LoadMsg>>,
}

#[derive(Resource)]
pub struct AppData {
  pub params: Params,
  pub appearance: Appearance,
  pub media: Option<LoadedMedia>,
  pub chart: Option<chart::Chart>,
  pub progress: f32,
  pub status: String,
  pub error: Option<String>,
  pub dirty: bool,
  pub result: Option<RunResult>,
  /// Seconds left before the result screen restarts a looping run. Zero means
  /// no automatic restart is pending.
  pub result_loop_remaining: f32,
  pub autoplay: bool,
  /// Text shown in the detailed settings background path editor.
  pub background_input: String,
  /// Content hash of the loaded media, used to find its per-song data.
  pub song_hash: Option<u64>,
  /// Saved chart presets and play history for the loaded song.
  pub song: SongData,
  /// Index of the chart preset currently loaded from [`AppData::song`].
  pub chart_index: Option<usize>,
  /// Name typed into the "save chart preset" field.
  pub chart_name_input: String,
  /// Last per-song save failure, shown in the settings panel.
  pub song_error: Option<String>,
  /// Previously opened media files, newest first.
  pub recent: Vec<RecentSong>,
  /// Informational message about a changed file hash, shown in the menu and
  /// settings panels.
  pub recent_notice: Option<String>,
  pub layers: Layers,
  pub origins: HashMap<Field, Origin>,
  load: Option<LoadJob>,
}

impl AppData {
  pub fn new(options: &StartOptions) -> Self {
    let crate::config::Settings { params, appearance, recent, .. } = crate::config::load_settings().unwrap_or_default();
    let layers = Layers::new(&params, &appearance);
    let origins = layers.infer_origins(&params, &appearance);
    let mut data = Self { params, appearance, media: None, chart: None, progress: 0.0, status: "拖入音频或视频，或载入内置演示".into(), error: None, dirty: true, result: None, result_loop_remaining: 0.0, autoplay: options.autoplay, background_input: String::new(), song_hash: None, song: SongData::default(), chart_index: None, chart_name_input: "默认谱面".into(), song_error: None, recent, recent_notice: None, layers, origins, load: None };
    data.background_input = data.appearance.background_path.clone();
    if options.autoplay {
      data.params.autoplay = true;
      data.mark_manual(Field::Autoplay);
    }
    if let Some(level) = options.difficulty {
      data.set_difficulty(level);
    }
    if let Some(rate) = options.rate {
      data.params.rate = rate.clamp(0.5, 2.0);
      data.mark_manual(Field::Rate);
    }
    if options.demo {
      data.begin_demo();
    } else if let Some(path) = &options.path {
      data.begin_load(path.clone());
    }
    data
  }

  pub fn begin_demo(&mut self) {
    self.progress = 0.0;
    self.error = None;
    self.recent_notice = None;
    self.status = "正在合成演示曲目…".into();
    self.load = Some(spawn_job("demo-load", move |send| {
      let mut progress = |p: f32, message: &str| send(LoadMsg::Progress(p, message.to_owned()));
      Ok(demo_media(&mut progress))
    }));
  }

  pub fn begin_load(&mut self, path: PathBuf) {
    self.progress = 0.0;
    self.error = None;
    self.recent_notice = None;
    let name = path.file_name().map_or(Cow::Borrowed("媒体"), |name| name.to_string_lossy());
    self.status.clear();
    let _ = write!(self.status, "正在载入 {name}…");
    self.load = Some(spawn_job("media-load", move |send| {
      let mut progress = |p: f32, message: &str| send(LoadMsg::Progress(p, message.to_owned()));
      load(&path, &mut progress)
    }));
  }

  /// Starts loading a past chart's stored path. The file is checked first so a
  /// missing file opens an error without disturbing the current song or page.
  pub fn open_recent(&mut self, path_text: &str) -> Result<(), String> {
    let path_text = path_text.trim();
    if path_text.is_empty() {
      return Err("请输入音频或视频文件的路径".into());
    }
    let path = PathBuf::from(path_text);
    if !path.is_file() {
      return Err(format!("文件不存在：{}", path.display()));
    }
    self.begin_load(path);
    Ok(())
  }

  /// Removes one past-chart entry. The per-song JSON for its hash is left in
  /// place, so re-opening the same file later restores its presets and history.
  pub fn remove_recent(&mut self, index: usize) {
    if index < self.recent.len() {
      self.recent.remove(index);
    }
  }

  pub fn is_loading(&self) -> bool { self.load.is_some() }

  pub fn poll(&mut self) {
    let mut messages = Vec::new();
    if let Some(job) = &self.load {
      let rx = job.rx.lock().expect("load receiver poisoned");
      loop {
        match rx.try_recv() {
        Ok(message) => messages.push(message),
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => break,
        }
      }
    }
    let mut finished = false;
    for message in messages {
      match message {
      LoadMsg::Progress(p, status) => {
        self.progress = p;
        self.status = status;
      }
      LoadMsg::Finished(result) => {
        finished = true;
        self.progress = 1.0;
        match result {
        Ok(media) => {
          self.params.merge_channels = self.params.merge_channels.clamp(1, media.info.audio_channels.min(8));
          self.status.clear();
          let _ = write!(self.status, "已载入：{}", media.info.title);
          self.error = None;
          let hash = media.hash;
          self.open_song(hash, &media.info.title);
          self.note_recent(&media.info.path, hash, &media.info.title);
          self.media = Some(media);
          self.regenerate();
        }
        Err(error) => {
          self.error = Some(error);
          self.status = "载入失败".into();
        }
        }
      }
      }
    }
    if finished {
      self.load = None;
    }
  }

  pub fn regenerate(&mut self) {
    self.dirty = false;
    let generated = self.media.as_ref().map(|media| chart::generate(&media.analysis, &self.params));
    self.chart = generated;
  }

  pub fn ensure_chart(&mut self) {
    if self.chart.is_none() || self.dirty {
      self.regenerate();
    }
  }

  pub fn max_source_channels(&self) -> usize { self.media.as_ref().map_or(6, |m| m.info.audio_channels.clamp(1, 8)) }

  pub fn source_channels(&self) -> usize { self.media.as_ref().map_or(2, |m| m.info.audio_channels) }

  /// Restores every tunable parameter and every appearance option, keeping the
  /// loaded media, per-song presets and play history untouched.
  pub fn reset_settings(&mut self) {
    self.params = Params::default();
    self.appearance = Appearance::default();
    self.layers.chart = None;
    self.chart_index = None;
    self.refresh_default_chart();
    self.layers.manual = self.current_snapshot();
    self.origins.clear();
    for &field in Field::ALL {
      self.origins.insert(field, Origin::Default);
    }
    self.background_input.clone_from(&self.appearance.background_path);
    self.dirty = true;
  }
}

fn spawn_job<F>(name: &str, work: F) -> LoadJob
where F: FnOnce(&mut dyn FnMut(LoadMsg)) -> Result<LoadedMedia, String> + Send + 'static {
  let (tx, rx) = channel();
  std::thread::Builder::new()
    .name(name.into())
    .spawn(move || {
      let mut send = |message| {
        let _ = tx.send(message);
      };
      let result = work(&mut send);
      let _ = tx.send(LoadMsg::Finished(result));
    })
    .expect("failed to spawn media loader");
  LoadJob { rx: Mutex::new(rx) }
}

/// A file chosen from the external picker.
pub enum PickedFile {
  Media(PathBuf),
  Background(PathBuf),
}

#[derive(Resource, Default)]
pub struct FilePicker {
  media: Mutex<Option<Receiver<PathBuf>>>,
  background: Mutex<Option<Receiver<PathBuf>>>,
}

impl FilePicker {
  pub fn open(&self) { open_picker(&self.media, "选择音频或视频", "file-picker"); }

  pub fn open_background(&self) { open_picker(&self.background, "选择背景图片、动图或视频", "background-picker"); }

  fn poll(&self) -> Option<PickedFile> {
    if let Some(path) = poll_slot(&self.background) {
      return Some(PickedFile::Background(path));
    }
    poll_slot(&self.media).map(PickedFile::Media)
  }
}

fn open_picker(slot: &Mutex<Option<Receiver<PathBuf>>>, title: &'static str, name: &'static str) {
  let (tx, rx) = channel();
  if let Ok(mut slot) = slot.lock() {
    *slot = Some(rx);
  }
  std::thread::Builder::new()
    .name(name.into())
    .spawn(move || {
      let output = std::process::Command::new("zenity").args(["--file-selection", &format!("--title={title}"), "--separator=\n"]).output();
      if let Ok(output) = output
        && output.status.success()
      {
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !path.is_empty() {
          let _ = tx.send(PathBuf::from(path));
        }
      }
    })
    .ok();
}

fn poll_slot(slot: &Mutex<Option<Receiver<PathBuf>>>) -> Option<PathBuf> {
  let mut slot = slot.lock().ok()?;
  let rx = slot.as_ref()?;
  match rx.try_recv() {
  Ok(path) => {
    *slot = None;
    Some(path)
  }
  Err(TryRecvError::Empty) => None,
  Err(TryRecvError::Disconnected) => {
    *slot = None;
    None
  }
  }
}

pub fn poll_load(mut data: ResMut<AppData>, options: Res<StartOptions>, mut next: ResMut<NextState<Screen>>, mut started: Local<bool>) {
  data.poll();
  if options.auto_start && !*started && !data.is_loading() && data.media.is_some() {
    *started = true;
    data.ensure_chart();
    next.set(Screen::Game);
  }
}

pub fn poll_picker(picker: Res<FilePicker>, mut data: ResMut<AppData>) {
  match picker.poll() {
  Some(PickedFile::Media(path)) => data.begin_load(path),
  Some(PickedFile::Background(path)) => {
    let path = path.to_string_lossy().into_owned();
    data.background_input.clone_from(&path);
    data.appearance.background_path = path;
    data.mark_manual(Field::BackgroundPath);
  }
  None => {}
  }
}

/// Writes settings a short moment after the last change, so dragging a slider
/// does not hammer the disk on every frame.
#[derive(Resource, Default)]
pub struct ConfigSync {
  snapshot: String,
  debounce: f32,
  pub error: Option<String>,
}

/// Skips the settings serializer on idle frames while still letting a pending
/// debounce finish after the last edit.
pub fn settings_need_sync(data: Res<AppData>, sync: Res<ConfigSync>) -> bool { data.is_changed() || sync.debounce > 0.0 }

pub fn persist_settings(time: Res<Time>, data: Res<AppData>, mut sync: ResMut<ConfigSync>) {
  let settings = crate::config::SettingsRef { version: crate::config::SETTINGS_VERSION, params: &data.params, appearance: &data.appearance, recent: &data.recent };
  let Ok(encoded) = serde_json::to_string(&settings) else { return };
  if encoded == sync.snapshot {
    sync.debounce = 0.0;
    return;
  }
  if sync.debounce <= 0.0 {
    sync.debounce = 0.6;
  }
  sync.debounce -= time.delta_secs();
  if sync.debounce > 0.0 {
    return;
  }
  match crate::config::save_settings(&settings) {
  Ok(()) => {
    sync.snapshot = encoded;
    sync.error = None;
  }
  Err(error) => sync.error = Some(error),
  }
}

/// Smoothed frames per second used by the HUD.
#[derive(Resource, Default)]
pub struct FpsCounter {
  pub smoothed: f32,
}

/// Run condition for systems that only produce visible output. In the
/// background the whole scene is frozen (or keeps progressing with rendering
/// skipped), so rebuilding sprites, HUD text and egui layouts is wasted work.
/// They still run on the focus-return frame, while the camera is deliberately
/// kept off, so the next frame that is actually presented is already complete.
pub fn window_visible(background: Res<BackgroundState>) -> bool { !background.inactive }

/// Whether the app must keep ticking while the window is in the background.
/// An unpaused gameplay run keeps advancing (chart, audio clock, misses and
/// restart logic), and a looping result screen needs to reach its automatic
/// restart even without focus. Menus and paused songs are static until the
/// window returns, so winit can sleep.
pub fn background_progress_needed(params: &Params, screen: Screen) -> bool {
  match screen {
  Screen::Game => !params.background_pause,
  // Ignore whether the result is currently populated: the loop clears it on
  // the frame it requests the restart, and letting winit sleep between that
  // request and the state transition would stall the next run indefinitely.
  Screen::Result => params.loop_song,
  Screen::Menu => false,
  }
}

/// While the background-pause option is on, the app no longer needs the
/// default 60 Hz unfocused tick: the song is paused and no frame is presented,
/// so keep the winit wait long until focus (a window event) returns. With the
/// option off the game keeps advancing at 10 Hz; the audio clock drives the
/// chart clock, so chart timing is unaffected while the update count drops.
pub fn sync_background_update_mode(data: Res<AppData>, screen: Res<State<Screen>>, mut winit: ResMut<WinitSettings>) {
  let needs_progress = background_progress_needed(&data.params, *screen.get());
  let desired = if needs_progress { UpdateMode::reactive_low_power(Duration::from_millis(100)) } else { UpdateMode::reactive_low_power(Duration::from_secs(3600)) };
  if winit.unfocused_mode != desired {
    winit.unfocused_mode = desired;
  }
}

pub fn update_fps(time: Res<Time>, mut fps: ResMut<FpsCounter>) {
  let dt = time.delta_secs();
  if dt > 1e-6 {
    let instant = 1.0 / dt;
    fps.smoothed = if fps.smoothed <= 0.0 { instant } else { fps.smoothed * 0.9 + instant * 0.1 };
  }
}

pub fn handle_drops(mut reader: MessageReader<FileDragAndDrop>, mut data: ResMut<AppData>, screen: Res<State<Screen>>) {
  if *screen.get() != Screen::Menu {
    return;
  }
  for event in reader.read() {
    if let FileDragAndDrop::DroppedFile { path_buf, .. } = event {
      data.begin_load(path_buf.clone());
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn lane_key_override_falls_back_to_the_default_layout() {
    let mut appearance = Appearance::default();
    assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyD);
    assert_eq!(appearance.lane_key(1, 4), KeyCode::KeyF);
    appearance.set_lane_key(0, KeyCode::KeyA);
    assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyA);
    appearance.clear_lane_key(0);
    assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyD);
  }

  #[test]
  fn one_lane_color_override_keeps_the_other_palette_colors() {
    let mut appearance = Appearance::default();
    let first = appearance.lane_color(0, 4);
    appearance.lane_colors.set_override(3, [1.0, 0.0, 0.0]);
    assert_eq!(appearance.lane_color(3, 4), [1.0, 0.0, 0.0]);
    assert_eq!(appearance.lane_color(0, 4), first);
    assert_eq!(appearance.lane_color(0, 4), lane_palette(0, 4));
  }

  #[test]
  fn legacy_lane_color_arrays_still_deserialize() {
    let appearance: Appearance = serde_json::from_str(r#"{"lane_colors":[[0.1,0.2,0.3],null]}"#).unwrap();
    assert_eq!(appearance.lane_colors.overrides, vec![Some([0.1, 0.2, 0.3]), None]);
    assert_eq!(appearance.lane_colors.solid, None);
    assert_eq!(appearance.note_colors, LaneColorSet::default());
  }

  #[test]
  fn note_kind_solid_color_overrides_per_lane_colors() {
    let mut appearance = Appearance::default();
    let lane_color = appearance.effective_note_color(2, 4, crate::chart::NoteKind::Hit);
    appearance.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
    assert_eq!(appearance.effective_note_color(2, 4, crate::chart::NoteKind::Hit), [0.9, 0.1, 0.2]);
    assert_ne!(appearance.effective_note_color(2, 4, crate::chart::NoteKind::Hit), lane_color);
    assert_eq!(appearance.effective_note_color(0, 4, crate::chart::NoteKind::Pass), appearance.note_color(0, 4));
    appearance.note_hit_colors.clear();
    assert_eq!(appearance.effective_note_color(2, 4, crate::chart::NoteKind::Hit), lane_color);
  }

  #[test]
  fn note_kind_and_lane_colors_compose_per_note() {
    let mut appearance = Appearance::default();
    appearance.note_colors.set_override(1, [0.1, 0.2, 0.3]);
    appearance.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
    appearance.note_hold_colors.set_override(1, [0.3, 0.9, 0.4]);
    // Hit is solid everywhere, hold is custom only in lane 1, pass follows lanes.
    assert_eq!(appearance.effective_note_color(0, 4, crate::chart::NoteKind::Hit), [0.9, 0.1, 0.2]);
    assert_eq!(appearance.effective_note_color(1, 4, crate::chart::NoteKind::Hit), [0.9, 0.1, 0.2]);
    assert_eq!(appearance.effective_note_color(1, 4, crate::chart::NoteKind::Hold), [0.3, 0.9, 0.4]);
    assert_eq!(appearance.effective_note_color(1, 4, crate::chart::NoteKind::Pass), [0.1, 0.2, 0.3]);
    assert_eq!(appearance.effective_note_color(0, 4, crate::chart::NoteKind::Hold), appearance.note_color(0, 4));
  }

  #[test]
  fn legacy_note_kind_colors_are_read_into_the_sets() {
    let appearance: Appearance = serde_json::from_str(r#"{"note_pass_color":[0.1,0.2,0.3],"note_hit_color":[0.4,0.5,0.6],"note_hold_color":null}"#).unwrap();
    assert_eq!(appearance.legacy_note_pass_color, Some([0.1, 0.2, 0.3]));
    assert_eq!(appearance.legacy_note_hit_color, Some([0.4, 0.5, 0.6]));
    assert_eq!(appearance.legacy_note_hold_color, None);
    assert!(appearance.note_pass_colors.is_auto());
  }

  #[test]
  fn lane_color_categories_are_independent_and_support_solid_colors() {
    let mut appearance = Appearance::default();
    appearance.note_colors.set_override(1, [0.1, 0.2, 0.3]);
    assert_eq!(appearance.note_color(1, 4), [0.1, 0.2, 0.3]);
    assert_ne!(appearance.lane_color(1, 4), [0.1, 0.2, 0.3]);
    appearance.key_colors.solid = Some([0.9, 0.8, 0.7]);
    assert_eq!(appearance.key_color(3, 4), [0.9, 0.8, 0.7]);
    assert_eq!(appearance.key_color(0, 4), [0.9, 0.8, 0.7]);
  }

  #[test]
  fn background_progress_follows_the_pause_and_loop_options() {
    let mut params = Params::default();
    assert!(background_progress_needed(&params, Screen::Game));
    assert!(!background_progress_needed(&params, Screen::Menu));
    // A finished run without the loop option stays on the result screen.
    assert!(!background_progress_needed(&params, Screen::Result));

    params.loop_song = true;
    // The result screen keeps ticking as soon as the loop is armed, including
    // the frame that clears the result and requests the next run.
    assert!(background_progress_needed(&params, Screen::Result));

    params.background_pause = true;
    assert!(!background_progress_needed(&params, Screen::Game));
    // The loop is about the result flow; the pause option only pauses a song.
    assert!(background_progress_needed(&params, Screen::Result));
  }

  #[test]
  fn video_resolution_caps_follow_the_screen_and_explicit_limits() {
    let appearance = Appearance::default();
    assert_eq!(appearance.background_fit, BackgroundFit::Cover);
    assert_eq!(appearance.video_resolution, VideoResolution::Screen);
    assert_eq!(VideoResolution::Screen.max_edge(2560), Some(2560));
    assert_eq!(VideoResolution::Hd720.max_edge(2560), Some(1280));
    assert_eq!(VideoResolution::Hd1080.max_edge(2560), Some(1920));
    assert_eq!(VideoResolution::Qhd1440.max_edge(2560), Some(2560));
    assert_eq!(VideoResolution::Uhd2160.max_edge(2560), Some(3840));
    assert_eq!(VideoResolution::Source.max_edge(2560), None);
  }

  #[test]
  fn screen_info_follows_the_monitor_hosting_the_window() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.init_resource::<ScreenInfo>();
    let monitor = world.spawn(Monitor { name: None, physical_width: 2560, physical_height: 1600, physical_position: IVec2::ZERO, refresh_rate_millihertz: None, scale_factor: 1.0, video_modes: Vec::new() }).id();
    world.spawn((Window::default(), PrimaryWindow, OnMonitor(monitor)));
    world.run_system_once(update_screen_info).unwrap();
    assert_eq!(world.resource::<ScreenInfo>().max_edge, 2560);

    // Without a monitor relation the conservative 1080p fallback is used.
    let mut orphan = World::new();
    orphan.init_resource::<ScreenInfo>();
    orphan.spawn((Window::default(), PrimaryWindow));
    orphan.run_system_once(update_screen_info).unwrap();
    assert_eq!(orphan.resource::<ScreenInfo>().max_edge, 1920);
  }

  #[test]
  fn background_state_deactivates_the_camera_on_focus_loss_and_occlusion() {
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.init_resource::<BackgroundState>();
    world.init_resource::<Messages<WindowOccluded>>();
    let window = world.spawn((Window::default(), PrimaryWindow)).id();
    let camera = world.spawn((Camera::default(), Camera2d)).id();

    world.run_system_once(update_background_state).unwrap();
    assert!(!world.resource::<BackgroundState>().inactive);
    assert!(world.get::<Camera>(camera).unwrap().is_active);

    world.get_mut::<Window>(window).unwrap().focused = false;
    world.run_system_once(update_background_state).unwrap();
    assert!(world.resource::<BackgroundState>().is_background());
    assert!(!world.resource::<BackgroundState>().catching_up());
    assert!(!world.get::<Camera>(camera).unwrap().is_active);

    world.get_mut::<Window>(window).unwrap().focused = true;
    world.write_message(WindowOccluded { window, occluded: true });
    world.run_system_once(update_background_state).unwrap();
    assert!(world.resource::<BackgroundState>().is_background());
    assert!(!world.get::<Camera>(camera).unwrap().is_active);

    world.write_message(WindowOccluded { window, occluded: false });
    world.run_system_once(update_background_state).unwrap();
    assert!(!world.resource::<BackgroundState>().is_background());
    assert!(world.resource::<BackgroundState>().catching_up());
    // The returning frame is not presented: the camera stays off for it and is
    // enabled on the next update, once all visible systems have caught up.
    assert!(!world.get::<Camera>(camera).unwrap().is_active);

    // The catch-up marker is consumed by the following frame even though the
    // window stays active, so the UI systems run once and then settle down.
    world.run_system_once(update_background_state).unwrap();
    assert!(!world.resource::<BackgroundState>().is_background());
    assert!(!world.resource::<BackgroundState>().catching_up());
    assert!(world.get::<Camera>(camera).unwrap().is_active);
  }
}
