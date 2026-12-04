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
  pub const fn new(start: f32, end: f32, gain: f32) -> Self { Self { range: start.min(end)..start.max(end), gain: gain.max(0.0) } }
}

impl BandGate {
  /// Creates a gate band; the range is normalized so `start <= end`.
  pub const fn new(start: f32, end: f32, threshold: f32) -> Self { Self { range: start.min(end)..start.max(end), threshold: threshold.clamp(0.0, 1.0) } }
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
  /// Keep playing the hit and pass feedback sounds while the window is hidden.
  /// Off by default, matching the silent background of earlier versions.
  pub background_hit_sounds: bool = false,
  /// Keep buffering a running song video while the window is hidden, so the
  /// frame presented on return is already current. Turning it off stops the
  /// background decode; the return frame then seeks to the song clock instead.
  pub background_video_preload: bool = true,
  /// How physical keys are matched to lanes during judgement.
  pub key_mode: KeyMode = KeyMode::Strict,
  /// Automatically derived target notes per second.
  pub density: f32 = 3.1,
  /// Balance between the three note kinds, `0.0` leaning on pass notes and
  /// `1.0` leaning on hits and holds. It sets the strength thresholds shared by
  /// [`crate::chart::generate`] and is refreshed by the difficulty preset.
  pub note_distribution: f32 = 0.4,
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

/// Formats a Unix timestamp as the local `MM-DD HH:MM` label.
pub fn write_local_timestamp(timestamp: u64, out: &mut impl std::fmt::Write) {
  if let Some(utc) = chrono::DateTime::from_timestamp(timestamp as i64, 0) {
    _ = write!(out, "{}", utc.with_timezone(&chrono::Local).format("%m-%d %H:%M"));
  } else {
    _ = out.write_char('—');
  }
}

impl RecentSong {
  /// Local `MM-DD HH:MM` label, falling back to a dash for pre-epoch times.
  pub fn when(&self) -> String {
    let mut out = String::new();
    write_local_timestamp(self.opened_at, &mut out);
    out
  }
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
fn migrate_settings(_settings: &mut Settings) {}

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

/// Four musically useful default gain bands: kick, low mids, mids, highs.
pub fn default_gain_bands() -> Vec<BandGain> { vec![BandGain::new(25.0, 120.0, 1.2), BandGain::new(120.0, 500.0, 1.0), BandGain::new(500.0, 2_000.0, 0.9), BandGain::new(2_000.0, 12_000.0, 0.6)] }

/// Number of default threshold bands. The edges are log-spaced over the
/// musical range, so the threshold ramp follows the same uniform distribution
/// the analyzer uses for its fine bands.
pub const GATE_BAND_COUNT: usize = 8;
const GATE_LOW_HZ: f32 = 30.0;
/// Most musical energy sits below the old top band's edge; keeping the ramp
/// there avoids an always-empty band pulling every onset score down.
const GATE_HIGH_HZ: f32 = 12_000.0;

/// Threshold bands use a separate list so their ranges can differ from the
/// gains. Both the edges and the preset thresholds are spread evenly: the
/// per-band threshold only rises linearly with the band index.
pub fn default_gate_bands() -> Vec<BandGate> {
  let ratio = (GATE_HIGH_HZ / GATE_LOW_HZ).powf(1.0 / GATE_BAND_COUNT as f32);
  let last = (GATE_BAND_COUNT - 1) as f32;
  (0..GATE_BAND_COUNT)
    .map(|index| {
      let low_hz = GATE_LOW_HZ * ratio.powi(index as i32);
      let high_hz = GATE_LOW_HZ * ratio.powi(index as i32 + 1);
      let threshold = 0.52 + 0.10 * index as f32 / last;
      BandGate::new(low_hz, high_hz, threshold)
    })
    .collect()
}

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
  fn default_gate_bands_are_evenly_spaced() {
    let bands = default_gate_bands();
    assert_eq!(bands.len(), GATE_BAND_COUNT);
    assert!(bands[0].range.start >= GATE_LOW_HZ - 0.01);
    assert!(bands[GATE_BAND_COUNT - 1].range.end <= GATE_HIGH_HZ + 0.01);
    let first_ratio = bands[1].range.start / bands[0].range.start;
    let first_threshold_step = bands[1].threshold - bands[0].threshold;
    for pair in bands.windows(2) {
      assert!((pair[0].range.end - pair[1].range.start).abs() < 0.01, "threshold bands must share edges");
      let ratio = pair[1].range.start / pair[0].range.start;
      assert!((ratio - first_ratio).abs() < 0.01, "frequency edges must be log-uniform");
      let step = pair[1].threshold - pair[0].threshold;
      assert!((step - first_threshold_step).abs() < 1e-6, "thresholds must be uniformly distributed");
    }
  }
}
