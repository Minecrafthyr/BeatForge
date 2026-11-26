//! Tunable chart-generation and gameplay parameters, plus settings persistence.

use std::ops::Range;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::app::Appearance;
use crate::input::KeyMode;

/// A frequency band that contributes to the onset score, weighted by `gain`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandGain {
  pub range: Range<f32>,
  pub gain: f32,
}

/// A frequency band that only passes onsets above an absolute energy threshold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandGate {
  pub range: Range<f32>,
  pub threshold: f32,
}

impl BandGain {
  /// Creates a band; the range is normalized so `start <= end`.
  pub fn new(start: f32, end: f32, gain: f32) -> Self { Self { range: start.min(end)..start.max(end), gain: gain.max(0.0) } }
}

impl Default for BandGain {
  fn default() -> Self { Self::new(25.0, 120.0, 1.0) }
}

impl BandGate {
  /// Creates a gate band; the range is normalized so `start <= end`.
  pub fn new(start: f32, end: f32, threshold: f32) -> Self { Self { range: start.min(end)..start.max(end), threshold: threshold.clamp(0.0, 1.0) } }
}

impl Default for BandGate {
  fn default() -> Self { Self::new(25.0, 120.0, 0.5) }
}

/// All user-facing knobs. Difficulty presets overwrite the automatic fields;
/// the manual fields are intentionally never touched by [`crate::difficulty`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
  pub difficulty: u8,
  /// Desired number of analysis / lane channels after merging.
  pub merge_channels: usize,
  pub lanes_per_channel: usize,
  /// Scroll speed in world pixels per second.
  pub note_speed: f32,
  /// Multiplier applied to the 80/100/120 ms judgement windows.
  pub leniency_scale: f32,
  /// Manual playback rate for the audio and the chart clock.
  pub rate: f32,
  pub leniency_mult: f32,
  pub note_speed_mult: f32,
  /// Shifts judgement in milliseconds without moving the notes. Positive
  /// values judge later, compensating for audio heard after the picture.
  pub hit_offset_ms: f32,
  /// Multiplier applied to every note sprite.
  pub note_size_mult: f32,
  /// Playback volume multiplier (1.0 = the previous default loudness).
  pub volume: f32,
  /// Normalize tracks by the median short-time loudness before playback.
  pub auto_volume: bool,
  pub disable_video: bool,
  pub autoplay: bool,
  /// Play a short click whenever a note is judged as hit.
  pub hit_sound: bool,
  /// How physical keys are matched to lanes during judgement.
  pub key_mode: KeyMode,
  /// Automatically derived target notes per second.
  pub density: f32,
  /// Automatically derived probability that a low-frequency onset becomes a hold.
  pub hold_ratio: f32,
  pub gain_bands: Vec<BandGain>,
  pub gate_bands: Vec<BandGate>,
}

impl Default for Params {
  fn default() -> Self {
    let mut p = Self { difficulty: 5, merge_channels: 2, lanes_per_channel: 2, note_speed: 790.0, leniency_scale: 1.0, rate: 1.0, leniency_mult: 1.0, note_speed_mult: 1.0, hit_offset_ms: 0.0, note_size_mult: 1.0, volume: 1.0, auto_volume: true, disable_video: false, autoplay: false, hit_sound: true, key_mode: KeyMode::Strict, density: 3.1, hold_ratio: 0.228, gain_bands: Vec::new(), gate_bands: Vec::new() };
    p.gain_bands = default_gain_bands();
    p.gate_bands = default_gate_bands();
    let difficulty = p.difficulty;
    crate::difficulty::apply(&mut p, difficulty);
    p
  }
}

impl Params {
  /// Number of lanes actually used; the keyboard layout supports at most eight.
  pub fn total_lanes(&self) -> usize { (self.merge_channels.max(1) * self.lanes_per_channel.max(1)).min(8) }

  /// Lanes per channel after applying the eight-lane cap.
  pub fn effective_lanes_per_channel(&self) -> usize {
    let channels = self.merge_channels.max(1);
    self.lanes_per_channel.clamp(1, (8 / channels).max(1))
  }

  pub fn effective_note_speed(&self) -> f32 { (self.note_speed * self.note_speed_mult).clamp(120.0, 4000.0) }

  pub fn effective_leniency_scale(&self) -> f32 { (self.leniency_scale * self.leniency_mult).clamp(0.25, 3.0) }

  /// Judgement windows in seconds after all multipliers.
  pub fn windows(&self) -> Windows {
    let scale = self.effective_leniency_scale();
    Windows { perfect: 0.080 * scale, good: 0.100 * scale, normal: 0.120 * scale }
  }

  pub fn playback_rate(&self) -> f32 { self.rate.clamp(0.25, 3.0) }

  /// Judgement timing shift in real-time seconds; positive values judge later.
  pub fn hit_offset(&self) -> f32 { (self.hit_offset_ms / 1000.0).clamp(-0.2, 0.2) }

  pub fn note_size_scale(&self) -> f32 { self.note_size_mult.clamp(0.5, 2.0) }

  pub fn playback_volume(&self) -> f32 { self.volume.clamp(0.0, 2.0) }

  /// Main-song output volume after the per-track balance gain.
  pub fn output_volume(&self, balance: f32) -> f32 { (0.9 * self.playback_volume() * balance).clamp(0.0, 4.0) }
}

/// Perfect / good / normal half-windows in seconds.
#[derive(Clone, Copy, Debug)]
pub struct Windows {
  pub perfect: f32,
  pub good: f32,
  pub normal: f32,
}

/// Current settings schema version. Version 2 made `background_path` the only
/// background switch and gives it a non-empty bundled default. Version 3
/// replaced the single note-kind colors with per-kind color sets that can
/// follow lanes, use one solid color, or override individual lanes.
pub const SETTINGS_VERSION: u32 = 3;

/// Everything written to the user's configuration file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
  pub version: u32,
  pub params: Params,
  pub appearance: Appearance,
}

/// Location of the persisted settings.
///
/// `BEATFORGE_CONFIG` wins when set; otherwise this follows the platform
/// convention (`%APPDATA%` on Windows, `Application Support` on macOS and
/// `$XDG_CONFIG_HOME`/`~/.config` elsewhere).
pub fn config_path() -> PathBuf {
  if let Some(path) = std::env::var_os("BEATFORGE_CONFIG").filter(|value| !value.is_empty()) {
    return PathBuf::from(path);
  }
  if cfg!(windows)
    && let Some(appdata) = std::env::var_os("APPDATA").filter(|value| !value.is_empty())
  {
    return PathBuf::from(appdata).join("BeatForge").join("config.json");
  }
  let home = std::env::var_os("HOME").map(PathBuf::from);
  if cfg!(target_os = "macos")
    && let Some(home) = home.as_ref()
  {
    return home.join("Library").join("Application Support").join("BeatForge").join("config.json");
  }
  if let Some(config) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
    return PathBuf::from(config).join("beatforge").join("config.json");
  }
  home.map_or_else(|| PathBuf::from("beatforge-config.json"), |home| home.join(".config").join("beatforge").join("config.json"))
}

/// Reads the settings file; a missing or malformed file simply falls back to defaults.
pub fn load_settings() -> Option<Settings> {
  let text = std::fs::read_to_string(config_path()).ok()?;
  let mut settings: Settings = serde_json::from_str(&text).ok()?;
  migrate_settings(&mut settings);
  Some(settings)
}

/// Version-1 files used an empty `background_path` to mean the bundled image.
/// Since an empty path now means "transparent", fill in the bundled path while
/// migrating older files. Version-2 files stored one solid color per note kind;
/// move those into the new per-kind color sets.
fn migrate_settings(settings: &mut Settings) {
  if settings.version < 2 && settings.appearance.background_path.trim().is_empty() && settings.appearance.legacy_background_image.unwrap_or(true) {
    settings.appearance.background_path = crate::background::DEFAULT_BACKGROUND_PATH.to_owned();
  }
  if settings.version < 3 {
    let appearance = &mut settings.appearance;
    let auto = appearance.note_pass_colors.is_auto();
    if auto && let Some(color) = appearance.legacy_note_pass_color.take() {
      appearance.note_pass_colors.solid = Some(color);
    }
    let auto = appearance.note_hit_colors.is_auto();
    if auto && let Some(color) = appearance.legacy_note_hit_color.take() {
      appearance.note_hit_colors.solid = Some(color);
    }
    let auto = appearance.note_hold_colors.is_auto();
    if auto && let Some(color) = appearance.legacy_note_hold_color.take() {
      appearance.note_hold_colors.solid = Some(color);
    }
  }
}

/// Writes the settings file atomically enough for a small desktop app.
pub fn save_settings(settings: &Settings) -> Result<(), String> {
  let path = config_path();
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent).map_err(|error| format!("无法创建配置目录 {}：{error}", parent.display()))?;
  }
  let text = serde_json::to_string_pretty(settings).map_err(|error| format!("无法序列化配置：{error}"))?;
  let temporary = path.with_extension("json.tmp");
  std::fs::write(&temporary, text).map_err(|error| format!("无法写入配置 {}：{error}", temporary.display()))?;
  std::fs::rename(&temporary, &path).map_err(|error| format!("无法保存配置 {}：{error}", path.display()))
}

/// Four musically useful default bands: kick, low mids, mids, highs.
pub fn default_gain_bands() -> Vec<BandGain> { vec![BandGain::new(25.0, 120.0, 1.2), BandGain::new(120.0, 500.0, 1.0), BandGain::new(500.0, 2_000.0, 0.9), BandGain::new(2_000.0, 12_000.0, 0.6)] }

/// Threshold bands use a separate list so their ranges can differ from the gains.
pub fn default_gate_bands() -> Vec<BandGate> { vec![BandGate::new(25.0, 120.0, 0.52), BandGate::new(120.0, 500.0, 0.56), BandGate::new(500.0, 2_000.0, 0.58), BandGate::new(2_000.0, 12_000.0, 0.62)] }

/// Joins adjacent source channels into `target` analysis channels.
///
/// When `target < source`, channel `i` belongs to group `i % target` (so a
/// stereo pair stays left/right and 5.1 surrounds split naturally). When
/// `target > source`, channels are reused in the same round-robin order.
pub fn channel_groups(source: usize, target: usize) -> Vec<Vec<usize>> {
  let source = source.max(1);
  let target = target.clamp(1, source.max(8));
  (0..target).map(|g| (0..source).filter(|c| c % target == g).collect()).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn windows_follow_base_values() {
    let p = Params::default();
    let w = p.windows();
    assert!((w.perfect - 0.080 * p.effective_leniency_scale()).abs() < 1e-6);
    assert!(w.perfect < w.good && w.good < w.normal);
  }

  #[test]
  fn lane_cap_holds() {
    let mut p = Params::default();
    p.merge_channels = 4;
    p.lanes_per_channel = 4;
    assert_eq!(p.total_lanes(), 8);
    assert_eq!(p.effective_lanes_per_channel(), 2);
  }

  #[test]
  fn hit_offset_is_clamped_and_survives_serialization() {
    let mut p = Params::default();
    assert_eq!(p.hit_offset(), 0.0);
    p.hit_offset_ms = 35.0;
    assert!((p.hit_offset() - 0.035).abs() < 1e-6);
    p.hit_offset_ms = 9_000.0;
    assert_eq!(p.hit_offset(), 0.2);
    p.hit_offset_ms = -9_000.0;
    assert_eq!(p.hit_offset(), -0.2);
    let text = serde_json::to_string(&Settings { version: SETTINGS_VERSION, params: p, appearance: Appearance::default() }).unwrap();
    let decoded: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.params.hit_offset_ms, -9_000.0);
  }

  #[test]
  fn note_size_and_volume_are_clamped() {
    let mut p = Params::default();
    p.note_size_mult = 5.0;
    p.volume = -1.0;
    assert_eq!(p.note_size_scale(), 2.0);
    assert_eq!(p.playback_volume(), 0.0);
    p.note_size_mult = 0.1;
    p.volume = 3.0;
    assert_eq!(p.note_size_scale(), 0.5);
    assert_eq!(p.playback_volume(), 2.0);
  }

  #[test]
  fn output_volume_scales_with_balance_and_clamps() {
    let mut p = Params::default();
    assert!((p.output_volume(1.0) - 0.9).abs() < 1e-6);
    p.volume = 2.0;
    assert_eq!(p.output_volume(3.0), 4.0);
    p.volume = 0.0;
    assert_eq!(p.output_volume(1.0), 0.0);
  }

  #[test]
  fn stereo_merge_preserves_sides() {
    assert_eq!(channel_groups(2, 1), vec![vec![0, 1]]);
    assert_eq!(channel_groups(2, 2), vec![vec![0], vec![1]]);
    assert_eq!(channel_groups(6, 2), vec![vec![0, 2, 4], vec![1, 3, 5]]);
  }

  #[test]
  fn settings_round_trip_keeps_bands_and_appearance() {
    let mut settings = Settings::default();
    settings.params.gain_bands.push(BandGain::new(240.0, 960.0, 0.77));
    settings.params.hit_sound = false;
    settings.appearance.show_fps = true;
    let text = serde_json::to_string(&settings).unwrap();
    let decoded: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.params.gain_bands, settings.params.gain_bands);
    assert!(!decoded.params.hit_sound);
    assert!(decoded.appearance.show_fps);
  }

  #[test]
  fn legacy_empty_background_migrates_to_the_bundled_image() {
    let mut settings = Settings::default();
    settings.appearance.background_path.clear();
    migrate_settings(&mut settings);
    assert_eq!(settings.appearance.background_path, crate::background::DEFAULT_BACKGROUND_PATH);

    let mut disabled = Settings::default();
    disabled.appearance.background_path.clear();
    disabled.appearance.legacy_background_image = Some(false);
    migrate_settings(&mut disabled);
    assert!(disabled.appearance.background_path.is_empty());

    let mut current = Settings::default();
    current.version = SETTINGS_VERSION;
    current.appearance.background_path.clear();
    migrate_settings(&mut current);
    assert!(current.appearance.background_path.is_empty());
  }

  #[test]
  fn legacy_note_kind_colors_migrate_into_solid_sets() {
    let mut settings: Settings = serde_json::from_str(r#"{"version":2,"params":{},"appearance":{"note_pass_color":[0.1,0.2,0.3],"note_hit_color":[0.4,0.5,0.6]}}"#).unwrap();
    assert!(settings.appearance.note_pass_colors.is_auto());
    migrate_settings(&mut settings);
    assert_eq!(settings.appearance.note_pass_colors.solid, Some([0.1, 0.2, 0.3]));
    assert_eq!(settings.appearance.note_hit_colors.solid, Some([0.4, 0.5, 0.6]));
    assert!(settings.appearance.note_hold_colors.is_auto());
    assert_eq!(settings.appearance.legacy_note_pass_color, None);
  }

  #[test]
  fn current_note_kind_sets_are_not_overwritten_by_legacy_fields() {
    let mut settings: Settings = serde_json::from_str(r#"{"version":2,"params":{},"appearance":{"note_pass_color":[0.1,0.2,0.3],"note_pass_colors":{"solid":[0.9,0.8,0.7]}}}"#).unwrap();
    migrate_settings(&mut settings);
    assert_eq!(settings.appearance.note_pass_colors.solid, Some([0.9, 0.8, 0.7]));
  }

  #[test]
  fn missing_fields_fall_back_to_defaults() {
    let decoded: Settings = serde_json::from_str(r#"{"params":{"difficulty":7},"appearance":{}}"#).unwrap();
    assert_eq!(decoded.params.difficulty, 7);
    assert!(!decoded.params.gain_bands.is_empty());
    assert_eq!(decoded.appearance.effect_style, crate::app::HitEffect::Glow);
  }
}
