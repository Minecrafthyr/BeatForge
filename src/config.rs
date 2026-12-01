//! Tunable chart-generation and gameplay parameters, plus settings persistence.

use std::ops::Range;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::app::Appearance;
use crate::chart::NoteKind;
use crate::input::KeyMode;

/// A frequency band that contributes to the onset score, weighted by `gain`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandGain {
  pub range: Range<f32> = 25.0..120.0,
  pub gain: f32 = 1.0,
}

/// A frequency band that only passes onsets above an absolute energy threshold.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandGate {
  pub range: Range<f32> = 25.0..120.0,
  pub threshold: f32 = 0.5,
}

impl BandGain {
  /// Creates a band; the range is normalized so `start <= end`.
  pub fn new(start: f32, end: f32, gain: f32) -> Self { Self { range: start.min(end)..start.max(end), gain: gain.max(0.0) } }
}

impl BandGate {
  /// Creates a gate band; the range is normalized so `start <= end`.
  pub fn new(start: f32, end: f32, threshold: f32) -> Self { Self { range: start.min(end)..start.max(end), threshold: threshold.clamp(0.0, 1.0) } }
}

/// Lowest judgement a run may receive before it is restarted automatically.
///
/// The values are ordered from the strictest requirement to the most lenient:
/// `Perfect` restarts on anything below 完美, `Good` on anything below 良好 and
/// `Normal` on anything below 偏移 (i.e. on a miss).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RestartThreshold {
  #[default]
  Off,
  Perfect,
  Good,
  Normal,
}

impl RestartThreshold {
  pub const OPTIONS: [(Self, &'static str); 4] = [(Self::Off, "关闭"), (Self::Perfect, "完美"), (Self::Good, "良好"), (Self::Normal, "偏移")];

  pub const fn label(self) -> &'static str {
    match self {
    Self::Off => "关闭",
    Self::Perfect => "完美",
    Self::Good => "良好",
    Self::Normal => "偏移",
    }
  }

  pub const fn description(self) -> &'static str {
    match self {
    Self::Off => "不自动重开",
    Self::Perfect => "出现良好、偏移或错过时重开",
    Self::Good => "出现偏移或错过时重开",
    Self::Normal => "出现错过时重开",
    }
  }

  /// True when a judgement worth `points` is below the configured threshold.
  /// Misses are worth `0`, so even the most lenient threshold catches them.
  pub const fn failed(self, points: u64) -> bool {
    match self {
    Self::Off => false,
    Self::Perfect => points < 1000,
    Self::Good => points < 700,
    Self::Normal => points < 400,
    }
  }
}

/// Timbre of the short feedback sounds layered over the song. Every style has a
/// fuller hit voice and a lighter, crisper pass voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoundStyle {
  /// Bright transient and high-passed tick, close to the demo track's hats.
  #[default]
  Crisp,
  /// The original synthesized click.
  Classic,
  /// Short resonant woodblock.
  Wood,
  /// Pitched metallic ping.
  Bell,
}

impl SoundStyle {
  pub const ALL: [Self; 4] = [Self::Crisp, Self::Classic, Self::Wood, Self::Bell];
  pub const OPTIONS: [(Self, &'static str); 4] = [(Self::Crisp, "清脆"), (Self::Classic, "经典"), (Self::Wood, "木质"), (Self::Bell, "铃音")];

  pub const fn label(self) -> &'static str {
    match self {
    Self::Crisp => "清脆",
    Self::Classic => "经典",
    Self::Wood => "木质",
    Self::Bell => "铃音",
    }
  }

  pub const fn description(self) -> &'static str {
    match self {
    Self::Crisp => "明亮短促的打击音，经过音符是类似演示曲节拍的高频轻击",
    Self::Classic => "最初版本的电子点击音，经过音符更轻更短",
    Self::Wood => "木鱼般的温暖短音，经过音符音高更高",
    Self::Bell => "带金属泛音的铃声，经过音符是一声轻脆的提示",
    }
  }

  pub const fn index(self) -> usize {
    match self {
    Self::Crisp => 0,
    Self::Classic => 1,
    Self::Wood => 2,
    Self::Bell => 3,
    }
  }
}

/// The feedback sound one note kind plays: a built-in [`SoundStyle`] or the
/// audio file at `path`. Serializes as a bare style name (`"wood"`) or as
/// `{"path": "..."}`, so the file form is easy to write by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SoundChoice {
  /// Plays the chosen style.
  Style(SoundStyle),
  /// Plays the audio file at `path`; a whitespace-only path falls back to the
  /// default style, so it never selects silence.
  File { path: String },
}

impl SoundChoice {
  /// The path of a custom sound file, trimmed, or `None` for a built-in style.
  pub fn file(&self) -> Option<&str> {
    match self {
    Self::Style(_) => None,
    Self::File { path } => Some(path.trim()).filter(|path| !path.is_empty()),
    }
  }

  pub fn is_file(&self) -> bool { self.file().is_some() }
}

impl Default for SoundChoice {
  fn default() -> Self { Self::Style(SoundStyle::default()) }
}

impl From<SoundStyle> for SoundChoice {
  fn from(style: SoundStyle) -> Self { Self::Style(style) }
}

/// Feedback sound per note kind. `None` inherits [`Params::sound_style`], so
/// only the kinds the player assigned take part in the settings layers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteSoundMap {
  pub pass: Option<SoundChoice>,
  pub hit: Option<SoundChoice>,
  pub hold: Option<SoundChoice>,
}

impl NoteSoundMap {
  /// Sound assigned to one kind, or `None` when it follows the global style.
  pub fn get(&self, kind: crate::chart::NoteKind) -> Option<&SoundChoice> {
    use crate::chart::NoteKind::*;
    match kind {
    Pass => self.pass.as_ref(),
    Hit => self.hit.as_ref(),
    Hold => self.hold.as_ref(),
    }
  }

  pub fn set(&mut self, kind: crate::chart::NoteKind, choice: Option<SoundChoice>) {
    use crate::chart::NoteKind::*;
    match kind {
    Pass => self.pass = choice,
    Hit => self.hit = choice,
    Hold => self.hold = choice,
    }
  }

  /// Sound one kind plays after falling back to `base`.
  pub fn choice(&self, kind: crate::chart::NoteKind, base: SoundStyle) -> SoundChoice { self.get(kind).cloned().unwrap_or(SoundChoice::Style(base)) }

  pub fn is_auto(&self) -> bool { self.pass.is_none() && self.hit.is_none() && self.hold.is_none() }

  /// Every custom sound file used by the map.
  pub fn files(&self) -> impl Iterator<Item = &str> { [&self.pass, &self.hit, &self.hold].into_iter().flatten().filter_map(SoundChoice::file) }
}

/// Per-note-kind feedback volume multipliers. Each one scales the global
/// [`Params::hit_sound_volume`], so a kind at `0.0` is silent without touching
/// the others.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteVolumes {
  pub pass: f32,
  pub hit: f32,
  pub hold: f32,
}

impl NoteVolumes {
  pub const SILENT: Self = Self { pass: 0.0, hit: 0.0, hold: 0.0 };
  pub const UNITY: Self = Self { pass: 1.0, hit: 1.0, hold: 1.0 };

  pub fn get(self, kind: NoteKind) -> f32 {
    match kind {
    NoteKind::Pass => self.pass,
    NoteKind::Hit => self.hit,
    NoteKind::Hold => self.hold,
    }
  }

  pub fn set(&mut self, kind: NoteKind, volume: f32) {
    let volume = volume.clamp(0.0, 2.0);
    match kind {
    NoteKind::Pass => self.pass = volume,
    NoteKind::Hit => self.hit = volume,
    NoteKind::Hold => self.hold = volume,
    }
  }

  pub fn is_silent(self) -> bool { self == Self::SILENT }
}

impl Default for NoteVolumes {
  fn default() -> Self { Self::UNITY }
}

/// All user-facing knobs. Difficulty presets overwrite the automatic fields;
/// the manual fields are intentionally never touched by [`crate::difficulty`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
  pub difficulty: u8 = 5,
  /// Desired number of analysis / lane channels after merging.
  pub merge_channels: usize = 2,
  pub lanes_per_channel: usize = 2,
  /// Scroll speed in world pixels per second.
  pub note_speed: f32 = 820.0,
  /// Multiplier applied to the 80/100/120 ms judgement windows.
  pub leniency_scale: f32 = 1.0,
  /// Manual playback rate for the audio and the chart clock.
  pub rate: f32 = 1.0,
  pub leniency_mult: f32 = 1.0,
  pub note_speed_mult: f32 = 1.0,
  /// Shifts judgement in milliseconds without moving the notes. Positive
  /// values judge later, compensating for audio heard after the picture.
  pub hit_offset_ms: f32 = 0.0,
  /// Multiplier applied to every note sprite.
  pub note_size_mult: f32 = 1.0,
  /// Playback volume multiplier (1.0 = the previous default loudness).
  pub volume: f32 = 1.0,
  /// Normalize tracks by the median short-time loudness before playback.
  pub auto_volume: bool = true,
  pub disable_video: bool = false,
  pub autoplay: bool = false,
  /// Feedback sound volume multiplier: `0.0` turns the sounds off, `1.0` keeps
  /// the default loudness and `2.0` doubles it.
  pub hit_sound_volume: f32 = 1.0,
  /// Per-kind multiplier applied on top of [`Params::hit_sound_volume`].
  pub note_volumes: NoteVolumes = NoteVolumes::UNITY,
  /// Pre-version-6 on/off switch, read only while migrating into
  /// [`Params::hit_sound_volume`].
  #[serde(default, rename = "hit_sound", skip_serializing)]
  pub legacy_hit_sound: Option<bool> = None,
  /// Timbre of the hit and pass feedback sounds.
  pub sound_style: SoundStyle = SoundStyle::Crisp,
  /// Per-note-kind feedback sounds; kinds left empty follow `sound_style`.
  pub note_sounds: NoteSoundMap = NoteSoundMap { pass: None, hit: None, hold: None },
  /// Automatically replay the song after a short result pause instead of
  /// waiting for the player to start the next run.
  pub loop_song: bool = false,
  /// Restart the run as soon as a judgement below this threshold appears.
  pub restart_threshold: RestartThreshold = RestartThreshold::Off,
  /// Pause the song when the window loses focus / is hidden. Rendering is
  /// suspended in the background regardless of this option.
  pub background_pause: bool = false,
  /// How physical keys are matched to lanes during judgement.
  pub key_mode: KeyMode = KeyMode::Strict,
  /// Automatically derived target notes per second.
  pub density: f32 = 3.1,
  /// Automatically derived probability that a low-frequency onset becomes a hold.
  pub hold_ratio: f32 = 0.228,
  /// Built by [`Default`]; the preset bands are not const.
  pub gain_bands: Vec<BandGain>,
  pub gate_bands: Vec<BandGate>,
  pub hardware_decode: bool = true,
}

impl Default for Params {
  fn default() -> Self {
    let mut params = Self { gain_bands: default_gain_bands(), gate_bands: default_gate_bands(), .. };
    let difficulty = params.difficulty;
    crate::difficulty::apply(&mut params, difficulty);
    params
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

  /// Effective feedback volume for one note kind. The global slider and the
  /// kind's own multiplier both scale the song volume, so lowering any of them
  /// lowers that kind's sound; `0.0` disables it.
  pub fn hit_volume(&self, kind: NoteKind) -> f32 { (HIT_SOUND_BASE_VOLUME * self.playback_volume() * self.hit_sound_volume.clamp(0.0, 2.0) * self.note_volumes.get(kind).clamp(0.0, 2.0)).clamp(0.0, 1.0) }

  /// Effective feedback volumes for every kind, as stored in [`crate::game::Gameplay`].
  pub fn hit_volumes(&self) -> NoteVolumes { NoteVolumes { pass: self.hit_volume(NoteKind::Pass), hit: self.hit_volume(NoteKind::Hit), hold: self.hit_volume(NoteKind::Hold) } }
}

/// Loudness of the feedback sounds at song volume 1.0 and a 100% sound slider.
pub const HIT_SOUND_BASE_VOLUME: f32 = 0.45;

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
/// follow lanes, use one solid color, or override individual lanes. Version 4
/// added the background fit and maximum decode resolution options. Version 5
/// added the feedback sound style. Version 6 replaced the hit sound switch with
/// a 0–200% volume slider. These fields default through serde, so older files
/// need no rewriting.
pub const SETTINGS_VERSION: u32 = 6;

/// How many previously opened files the "past charts" panel remembers.
pub const RECENT_LIMIT: usize = 50;

/// One media file that was opened before, with the content hash its chart
/// presets and play history are stored under.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentSong {
  /// Last known path, editable from the chart info page.
  pub path: String,
  pub hash: u64,
  pub title: String,
  /// Unix timestamp of the most recent successful open.
  pub opened_at: u64,
}

/// Formats a Unix timestamp as the local `MM-DD HH:MM` label shared by the
/// recent-file and play-history lists, reusing `out` instead of allocating a
/// fresh string for every visible row.
pub fn write_local_timestamp(timestamp: u64, out: &mut String) {
  use std::fmt::Write as _;
  out.clear();
  if let Some(utc) = chrono::DateTime::from_timestamp(timestamp as i64, 0) {
    _ = write!(out, "{}", utc.with_timezone(&chrono::Local).format("%m-%d %H:%M"));
  } else {
    out.push('—');
  }
}

impl RecentSong {
  /// Local `MM-DD HH:MM` label, falling back to a dash for pre-epoch times.
  pub fn when(&self) -> String {
    let mut out = String::new();
    self.when_into(&mut out);
    out
  }

  /// Writes [`RecentSong::when`] into an existing buffer.
  pub fn when_into(&self, out: &mut String) { write_local_timestamp(self.opened_at, out); }
}

/// Inserts or refreshes one recently opened file.
///
/// Entries are keyed by content hash: opening a moved copy updates the old
/// entry instead of adding a duplicate. If the same path now yields a different
/// hash, the new content is added as a separate entry and a notice is returned
/// so the UI can explain why the list grew.
pub fn record_recent(recent: &mut Vec<RecentSong>, path: String, hash: u64, title: String, opened_at: u64) -> Option<String> {
  let previous_path_hash = recent.iter().find(|entry| entry.path == path).map(|entry| entry.hash);
  if let Some(index) = recent.iter().position(|entry| entry.hash == hash) {
    let mut entry = recent.remove(index);
    entry.path = path;
    entry.title = title;
    entry.opened_at = opened_at;
    recent.insert(0, entry);
  } else {
    recent.insert(0, RecentSong { path, hash, title, opened_at });
    recent.truncate(RECENT_LIMIT);
  }
  previous_path_hash.filter(|old| *old != hash).map(|old| format!("文件内容已变化（哈希 {old:016x} → {hash:016x}），已作为新的谱面记录保存。"))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
  pub version: u32,
  pub params: Params,
  pub appearance: Appearance,
  /// Previously opened media files, newest first. Older settings files simply
  /// start with an empty list.
  pub songs: Vec<RecentSong>,
}

/// Borrowed view of [`Settings`], so the auto-save path can serialize the live
/// application state without cloning every option and the recent-file list.
#[derive(Serialize)]
pub struct SettingsRef<'a> {
  pub version: u32,
  pub params: &'a Params,
  pub appearance: &'a Appearance,
  pub songs: &'a [RecentSong],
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
  if let Some(enabled) = settings.params.legacy_hit_sound.take()
    && settings.version < 6
    && !enabled
  {
    settings.params.hit_sound_volume = 0.0;
  }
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

/// Writes the settings file atomically enough for a small desktop app. Accepts
/// either owned [`Settings`] or a borrowed [`SettingsRef`].
pub fn save_settings<T: Serialize + ?Sized>(settings: &T) -> Result<(), String> {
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
    let text = serde_json::to_string(&Settings { version: SETTINGS_VERSION, params: p, appearance: Appearance::default(), songs: vec![] }).unwrap();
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
  fn hit_sound_volume_scales_with_the_song_and_zero_disables_it() {
    let mut p = Params::default();
    assert!((p.hit_volume(NoteKind::Hit) - HIT_SOUND_BASE_VOLUME).abs() < 1e-6);
    p.hit_sound_volume = 0.0;
    assert_eq!(p.hit_volume(NoteKind::Hit), 0.0);
    p.hit_sound_volume = 2.0;
    assert!((p.hit_volume(NoteKind::Hit) - HIT_SOUND_BASE_VOLUME * 2.0).abs() < 1e-6);
    p.volume = 0.5;
    assert!((p.hit_volume(NoteKind::Hit) - HIT_SOUND_BASE_VOLUME).abs() < 1e-6);
    p.hit_sound_volume = 5.0;
    p.volume = 2.0;
    assert_eq!(p.hit_volume(NoteKind::Hit), 1.0, "the effective volume never exceeds full scale");
  }

  #[test]
  fn each_note_kind_has_an_independent_volume_multiplier() {
    let mut p = Params::default();
    p.note_volumes.set(NoteKind::Pass, 0.0);
    p.note_volumes.set(NoteKind::Hold, 1.5);
    assert_eq!(p.hit_volume(NoteKind::Pass), 0.0);
    assert!((p.hit_volume(NoteKind::Hit) - HIT_SOUND_BASE_VOLUME).abs() < 1e-6);
    assert!((p.hit_volume(NoteKind::Hold) - HIT_SOUND_BASE_VOLUME * 1.5).abs() < 1e-6);
    assert!(!p.hit_volumes().is_silent());
    p.note_volumes = NoteVolumes::SILENT;
    assert!(p.hit_volumes().is_silent());
    p.note_volumes.set(NoteKind::Hit, 5.0);
    assert_eq!(p.note_volumes.hit, 2.0, "per-kind volumes are clamped to the slider range");
    let decoded: Params = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(decoded.note_volumes, p.note_volumes);
  }

  #[test]
  fn legacy_hit_sound_switch_migrates_into_the_volume() {
    let mut off: Settings = serde_json::from_str(r#"{"version":5,"params":{"hit_sound":false}}"#).unwrap();
    migrate_settings(&mut off);
    assert_eq!(off.params.hit_sound_volume, 0.0);

    let mut on: Settings = serde_json::from_str(r#"{"version":5,"params":{"hit_sound":true}}"#).unwrap();
    migrate_settings(&mut on);
    assert_eq!(on.params.hit_sound_volume, 1.0);

    let mut current: Settings = serde_json::from_str(r#"{"version":6,"params":{"hit_sound":false}}"#).unwrap();
    migrate_settings(&mut current);
    assert_eq!(current.params.hit_sound_volume, 1.0, "only pre-version-6 files are migrated");
  }

  #[test]
  fn stereo_merge_preserves_sides() {
    assert_eq!(channel_groups(2, 1), vec![vec![0, 1]]);
    assert_eq!(channel_groups(2, 2), vec![vec![0], vec![1]]);
    assert_eq!(channel_groups(6, 2), vec![vec![0, 2, 4], vec![1, 3, 5]]);
  }

  #[test]
  fn restart_thresholds_only_reject_judgements_below_them() {
    assert!(!RestartThreshold::Off.failed(0));
    assert!(RestartThreshold::Perfect.failed(700));
    assert!(!RestartThreshold::Perfect.failed(1000));
    assert!(RestartThreshold::Good.failed(400));
    assert!(!RestartThreshold::Good.failed(700));
    assert!(RestartThreshold::Normal.failed(0));
    assert!(!RestartThreshold::Normal.failed(400));
  }

  #[test]
  fn gameplay_defaults_keep_background_pause_off_and_loop_off() {
    let p = Params::default();
    assert!(!p.loop_song);
    assert!(!p.background_pause);
    assert_eq!(p.restart_threshold, RestartThreshold::Off);
    let decoded: Params = serde_json::from_str("{}").unwrap();
    assert!(!decoded.background_pause);
    assert_eq!(decoded.restart_threshold, RestartThreshold::Off);
  }

  #[test]
  fn settings_round_trip_keeps_and_applies_migration_defaults() {
    let mut p = Params::default();
    p.loop_song = true;
    p.restart_threshold = RestartThreshold::Good;
    p.background_pause = false;
    let text = serde_json::to_string(&Settings { version: SETTINGS_VERSION, params: p, appearance: Appearance::default(), songs: vec![] }).unwrap();
    let decoded: Settings = serde_json::from_str(&text).unwrap();
    assert!(decoded.params.loop_song);
    assert_eq!(decoded.params.restart_threshold, RestartThreshold::Good);
    assert!(!decoded.params.background_pause);
  }

  #[test]
  fn sound_style_round_trips_and_defaults_to_crisp() {
    let p = Params { sound_style: SoundStyle::Bell, ..Params::default() };
    assert_eq!(Params::default().sound_style, SoundStyle::Crisp);
    let decoded: Params = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(decoded.sound_style, SoundStyle::Bell);
    let old: Params = serde_json::from_str("{}").unwrap();
    assert_eq!(old.sound_style, SoundStyle::Crisp);
  }

  #[test]
  fn note_sound_map_serializes_styles_and_files_compactly() {
    let mut map = NoteSoundMap::default();
    map.hit = Some(SoundChoice::Style(SoundStyle::Wood));
    map.pass = Some(SoundChoice::File { path: "sounds/tap.wav".into() });
    let text = serde_json::to_string(&map).unwrap();
    assert!(text.contains(r#""hit":"Wood""#) || text.contains(r#""hit":"wood""#), "{text}");
    assert!(text.contains(r#""pass":{"path":"sounds/tap.wav"}"#), "{text}");
    assert_eq!(serde_json::from_str::<NoteSoundMap>(&text).unwrap(), map);
  }

  #[test]
  fn missing_note_sounds_default_to_following_the_global_style() {
    let decoded: Params = serde_json::from_str(r#"{"sound_style":"Bell"}"#).unwrap();
    assert!(decoded.note_sounds.is_auto());
    assert_eq!(decoded.note_sounds.choice(crate::chart::NoteKind::Hold, decoded.sound_style), SoundChoice::Style(SoundStyle::Bell));
  }

  #[test]
  fn blank_sound_paths_never_select_a_file() {
    let blank = SoundChoice::File { path: "  ".into() };
    assert_eq!(blank.file(), None);
    assert!(!blank.is_file());
    let mut map = NoteSoundMap::default();
    map.set(crate::chart::NoteKind::Pass, Some(blank));
    assert!(map.files().next().is_none());
  }

  #[test]
  fn note_sound_overrides_are_per_kind_and_fall_back_to_the_base_style() {
    use crate::chart::NoteKind::*;
    let mut map = NoteSoundMap::default();
    map.set(Hold, Some(SoundChoice::File { path: "hold.wav".into() }));
    assert_eq!(map.choice(Hold, SoundStyle::Crisp), SoundChoice::File { path: "hold.wav".into() });
    assert_eq!(map.choice(Hit, SoundStyle::Crisp), SoundChoice::Style(SoundStyle::Crisp));
    assert_eq!(map.get(Pass), None);
    map.set(Hold, None);
    assert!(map.is_auto());
  }

  #[test]
  fn note_sounds_round_trip_through_settings() {
    let mut p = Params::default();
    p.note_sounds.hit = Some(SoundChoice::Style(SoundStyle::Bell));
    p.note_sounds.hold = Some(SoundChoice::File { path: "sounds/hold.flac".into() });
    let decoded: Params = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(decoded.note_sounds, p.note_sounds);
  }

  #[test]
  fn settings_round_trip_keeps_bands_and_appearance() {
    let mut settings = Settings::default();
    settings.params.gain_bands.push(BandGain::new(240.0, 960.0, 0.77));
    settings.params.hit_sound_volume = 0.35;
    settings.appearance.show_fps = true;
    settings.appearance.background_fit = crate::app::BackgroundFit::Contain;
    settings.appearance.video_resolution = crate::app::VideoResolution::Hd1080;
    let text = serde_json::to_string(&settings).unwrap();
    assert!(!text.contains("\"hit_sound\":"), "the legacy switch must not be written back");
    let decoded: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.params.gain_bands, settings.params.gain_bands);
    assert_eq!(decoded.params.hit_sound_volume, 0.35);
    assert!(decoded.appearance.show_fps);
    assert_eq!(decoded.appearance.background_fit, crate::app::BackgroundFit::Contain);
    assert_eq!(decoded.appearance.video_resolution, crate::app::VideoResolution::Hd1080);
  }

  #[test]
  fn older_settings_default_to_cover_and_screen_resolution() {
    let decoded: Settings = serde_json::from_str(r#"{"version":3,"params":{},"appearance":{"background_path":"assets/backgrounds/default.jpg"}}"#).unwrap();
    assert_eq!(decoded.appearance.background_fit, crate::app::BackgroundFit::Cover);
    assert_eq!(decoded.appearance.video_resolution, crate::app::VideoResolution::Screen);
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
    assert!(decoded.songs.is_empty());
  }

  #[test]
  fn recent_songs_round_trip_through_settings() {
    let mut settings = Settings::default();
    settings.songs.push(RecentSong { path: "/music/a.flac".into(), hash: 42, title: "A".into(), opened_at: 1_700_000_000 });
    let text = serde_json::to_string(&settings).unwrap();
    let decoded: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.songs, settings.songs);
  }

  #[test]
  fn recent_songs_dedupe_by_hash_and_keep_the_newest_first() {
    let mut recent = vec![];
    assert_eq!(record_recent(&mut recent, "/old/a.flac".into(), 1, "A".into(), 10), None);
    assert_eq!(record_recent(&mut recent, "/new/a.flac".into(), 1, "A2".into(), 20), None);
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].path, "/new/a.flac");
    assert_eq!(recent[0].title, "A2");
    assert_eq!(recent[0].opened_at, 20);
    record_recent(&mut recent, "/b.flac".into(), 2, "B".into(), 30);
    assert_eq!(recent[0].hash, 2);
    assert_eq!(recent[1].hash, 1);
  }

  #[test]
  fn changed_file_hash_adds_a_record_and_reports_it() {
    let mut recent = vec![];
    record_recent(&mut recent, "/song.flac".into(), 1, "Song".into(), 10);
    let notice = record_recent(&mut recent, "/song.flac".into(), 2, "Song".into(), 20).unwrap();
    assert!(notice.contains("哈希 0000000000000001 → 0000000000000002"));
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0].hash, 2);
    assert_eq!(recent[1].hash, 1);
  }

  #[test]
  fn recent_song_limit_is_enforced() {
    let mut recent = vec![];
    for hash in 0..(RECENT_LIMIT as u64 + 5) {
      record_recent(&mut recent, format!("/track-{hash}.flac"), hash, format!("Track {hash}"), hash);
    }
    assert_eq!(recent.len(), RECENT_LIMIT);
    assert_eq!(recent[0].hash, RECENT_LIMIT as u64 + 4);
  }
}
