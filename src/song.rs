//! Per-song data indexed by the media file content hash.
//!
//! Each song gets one JSON file in the user's configuration directory holding
//! its saved chart presets and its play history. The generated "default chart"
//! is never written; an empty `charts` list means the song only has that
//! implicit default.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::app::{AppData, Appearance, LaneColorSet, LaneStyle, RunResult, grade};
use crate::config::{BandGain, BandGate, Params, default_gain_bands, default_gate_bands};
use crate::tuning::{Field, Origin};

/// Keeps the per-song history file bounded.
pub const HISTORY_LIMIT: usize = 100;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Stable 64-bit FNV-1a hash of a byte slice.
pub fn hash_bytes(bytes: &[u8]) -> u64 {
  let mut hash = FNV_OFFSET;
  for &byte in bytes {
    hash ^= u64::from(byte);
    hash = hash.wrapping_mul(FNV_PRIME);
  }
  hash
}

/// Hashes a media file's contents in streaming chunks.
pub fn hash_file(path: &Path) -> Result<u64, String> {
  let mut file = File::open(path).map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
  let mut buffer = [0u8; 64 * 1024];
  let mut hash = FNV_OFFSET;
  loop {
    let read = file.read(&mut buffer).map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
    if read == 0 {
      break;
    }
    for &byte in &buffer[..read] {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(FNV_PRIME);
    }
  }
  Ok(hash)
}

/// Directory holding all per-song JSON files, next to `config.json`.
pub fn songs_dir() -> PathBuf {
  match crate::config::config_path().parent() {
  Some(parent) if !parent.as_os_str().is_empty() => parent.join("songs"),
  _ => PathBuf::from("songs"),
  }
}

pub fn song_path(hash: u64) -> PathBuf { songs_dir().join(format!("{hash:016x}.json")) }

/// Removes one song's saved chart data. A missing file is already the desired
/// end state, so it is accepted silently.
pub fn delete_song(hash: u64) -> Result<(), String> {
  let path = song_path(hash);
  match std::fs::remove_file(&path) {
  Ok(()) => Ok(()),
  Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
  Err(error) => Err(format!("无法删除 {}：{error}", path.display())),
  }
}

/// Lowest unused index-style preset name, e.g. `谱面设置 1`.
pub fn next_chart_name(charts: &[ChartSetting]) -> String { (1..).map(|index| format!("谱面设置 {index}")).find(|candidate| charts.iter().all(|chart| chart.name != *candidate)).expect("an unused preset name always exists") }

/// Persists edits made on the chart info page for a song that is not loaded.
pub(crate) fn save_song_data(hash: u64, data: &SongData) -> Result<(), String> { save_song(hash, data) }

/// Reads one song's data; a missing or malformed file is simply empty.
pub fn load_song(hash: u64) -> SongData { read_song(&song_path(hash)) }

fn read_song(path: &Path) -> SongData {
  let Ok(text) = std::fs::read_to_string(path) else { return SongData::default() };
  let mut song: SongData = serde_json::from_str(&text).unwrap_or_default();
  for chart in &mut song.charts {
    chart.migrate_note_kind_colors();
  }
  song
}

/// Writes one song's data atomically enough for a small desktop app.
pub fn save_song(hash: u64, data: &SongData) -> Result<(), String> { write_song(&song_path(hash), data) }

fn write_song(path: &Path, data: &SongData) -> Result<(), String> {
  if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
    std::fs::create_dir_all(parent).map_err(|error| format!("无法创建谱面目录 {}：{error}", parent.display()))?;
  }
  let text = serde_json::to_string_pretty(data).map_err(|error| format!("无法序列化谱面数据：{error}"))?;
  let temporary = path.with_extension("json.tmp");
  std::fs::write(&temporary, text).map_err(|error| format!("无法写入 {}：{error}", temporary.display()))?;
  std::fs::rename(&temporary, path).map_err(|error| format!("无法保存 {}：{error}", path.display()))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SongData {
  /// Player-facing song name. Empty means "use the media metadata title";
  /// it is independent of the file name and path.
  pub name: String,
  /// Saved chart presets. The implicit default chart is never stored here.
  pub charts: Vec<ChartSetting>,
  /// Newest plays are appended at the end.
  pub history: Vec<PlayRecord>,
}

impl SongData {
  pub fn best(&self) -> Option<&PlayRecord> { self.history.iter().max_by(|a, b| a.score.cmp(&b.score).then(a.accuracy.total_cmp(&b.accuracy))) }

  /// Name shown in the UI; `fallback` is the media metadata / file title.
  pub fn display_name<'a>(&'a self, fallback: &'a str) -> &'a str {
    let name = self.name.trim();
    if name.is_empty() { fallback } else { name }
  }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartSetting {
  pub name: String,
  /// Custom background path. Only meaningful for audio-only media, because a
  /// video already supplies its own picture.
  pub background: Option<String>,
  pub difficulty: u8,
  pub merge_channels: usize,
  pub lanes_per_channel: usize,
  pub gain_bands: Vec<BandGain>,
  pub gate_bands: Vec<BandGate>,
  pub lane_style: LaneStyle,
  pub lane_alpha: f32,
  pub lane_colors: LaneColorSet,
  pub note_colors: LaneColorSet,
  pub key_colors: LaneColorSet,
  pub note_pass_colors: LaneColorSet,
  pub note_hit_colors: LaneColorSet,
  pub note_hold_colors: LaneColorSet,
  pub lane_keys: Vec<String>,
  /// Version-2 solid note-kind colors, migrated into the per-kind color sets.
  #[serde(default, rename = "note_pass_color", skip_serializing)]
  pub legacy_note_pass_color: Option<[f32; 3]>,
  #[serde(default, rename = "note_hit_color", skip_serializing)]
  pub legacy_note_hit_color: Option<[f32; 3]>,
  #[serde(default, rename = "note_hold_color", skip_serializing)]
  pub legacy_note_hold_color: Option<[f32; 3]>,
}

impl Default for ChartSetting {
  fn default() -> Self {
    let params = Params::default();
    let appearance = Appearance::default();
    Self {
      name: "谱面设置 1".into(),
      background: None,
      difficulty: params.difficulty,
      merge_channels: params.merge_channels,
      lanes_per_channel: params.lanes_per_channel,
      gain_bands: default_gain_bands(),
      gate_bands: default_gate_bands(),
      lane_style: appearance.lane_style,
      lane_alpha: appearance.lane_alpha,
      lane_colors: appearance.lane_colors,
      note_colors: appearance.note_colors,
      key_colors: appearance.key_colors,
      note_pass_colors: appearance.note_pass_colors,
      note_hit_colors: appearance.note_hit_colors,
      note_hold_colors: appearance.note_hold_colors,
      lane_keys: appearance.lane_keys,
      legacy_note_pass_color: None,
      legacy_note_hit_color: None,
      legacy_note_hold_color: None,
    }
  }
}

impl ChartSetting {
  pub fn capture(data: &AppData, name: String) -> Self {
    let audio_only = data.media.as_ref().is_none_or(|media| !media.info.has_video);
    let background = audio_only.then(|| data.appearance.background_path.trim().to_owned()).filter(|path| !path.is_empty());
    Self {
      name,
      background,
      difficulty: data.params.difficulty,
      merge_channels: data.params.merge_channels,
      lanes_per_channel: data.params.lanes_per_channel,
      gain_bands: data.params.gain_bands.clone(),
      gate_bands: data.params.gate_bands.clone(),
      lane_style: data.appearance.lane_style,
      lane_alpha: data.appearance.lane_alpha,
      lane_colors: data.appearance.lane_colors.clone(),
      note_colors: data.appearance.note_colors.clone(),
      key_colors: data.appearance.key_colors.clone(),
      note_pass_colors: data.appearance.note_pass_colors.clone(),
      note_hit_colors: data.appearance.note_hit_colors.clone(),
      note_hold_colors: data.appearance.note_hold_colors.clone(),
      lane_keys: data.appearance.lane_keys.clone(),
      legacy_note_pass_color: None,
      legacy_note_hit_color: None,
      legacy_note_hold_color: None,
    }
  }

  /// Writes the preset's fields into a snapshot. `audio_only` decides whether
  /// the stored background path applies.
  pub fn apply(&self, params: &mut Params, appearance: &mut Appearance, audio_only: bool) {
    params.difficulty = self.difficulty.clamp(1, 10);
    params.merge_channels = self.merge_channels;
    params.lanes_per_channel = self.lanes_per_channel;
    params.gain_bands.clone_from(&self.gain_bands);
    params.gate_bands.clone_from(&self.gate_bands);
    appearance.lane_style = self.lane_style;
    appearance.lane_alpha = self.lane_alpha;
    appearance.lane_colors.clone_from(&self.lane_colors);
    appearance.note_colors.clone_from(&self.note_colors);
    appearance.key_colors.clone_from(&self.key_colors);
    appearance.note_pass_colors.clone_from(&self.note_pass_colors);
    appearance.note_hit_colors.clone_from(&self.note_hit_colors);
    appearance.note_hold_colors.clone_from(&self.note_hold_colors);
    appearance.lane_keys.clone_from(&self.lane_keys);
    if audio_only {
      appearance.background_path = self.background.clone().unwrap_or_default();
    }
  }

  /// Moves the old single note-kind colors into the per-kind color sets.
  fn migrate_note_kind_colors(&mut self) {
    let auto = self.note_pass_colors.is_auto();
    if auto && let Some(color) = self.legacy_note_pass_color.take() {
      self.note_pass_colors.solid = Some(color);
    }
    let auto = self.note_hit_colors.is_auto();
    if auto && let Some(color) = self.legacy_note_hit_color.take() {
      self.note_hit_colors.solid = Some(color);
    }
    let auto = self.note_hold_colors.is_auto();
    if auto && let Some(color) = self.legacy_note_hold_color.take() {
      self.note_hold_colors.solid = Some(color);
    }
  }

  /// Compact one-line summary used by the preset list.
  pub fn summary(&self) -> String {
    let mut out = String::new();
    self.summary_into(&mut out);
    out
  }

  /// Writes [`ChartSetting::summary`] into an existing buffer.
  pub fn summary_into(&self, out: &mut String) {
    out.clear();
    _ = write!(out, "难度 {} · {} 声道 × {} 列 · {} 条频段", self.difficulty, self.merge_channels, self.lanes_per_channel, self.gain_bands.len());
  }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayRecord {
  pub timestamp: u64,
  pub score: u64,
  pub accuracy: f32,
  pub perfect: u32,
  pub good: u32,
  pub normal: u32,
  pub miss: u32,
  pub max_combo: u32,
  pub notes: u32,
  pub rate: f32,
  pub difficulty: u8,
  pub full_combo: bool,
  pub average_offset_ms: Option<f32>,
  pub chart: Option<String>,
}

impl PlayRecord {
  pub fn from_result(result: &RunResult, chart: Option<String>) -> Self { Self { timestamp: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_secs()), score: result.score, accuracy: result.accuracy, perfect: result.perfect, good: result.good, normal: result.normal, miss: result.miss, max_combo: result.max_combo, notes: result.notes, rate: result.rate, difficulty: result.difficulty, full_combo: result.full_combo, average_offset_ms: result.average_offset_ms, chart } }

  pub fn grade(&self) -> &'static str { grade(self.accuracy, self.full_combo) }

  /// Local `MM-DD HH:MM` label, falling back to a dash for pre-epoch times.
  pub fn when(&self) -> String {
    let mut out = String::new();
    self.when_into(&mut out);
    out
  }

  /// Writes [`PlayRecord::when`] into an existing buffer.
  pub fn when_into(&self, out: &mut String) { crate::config::write_local_timestamp(self.timestamp, out); }
}

impl AppData {
  /// Loads the song data for freshly opened media and clears the chart layer.
  ///
  /// `source_channels` constrains the channel merge. Unless the value was set
  /// by hand, it is taken from the default chart again so a mono track's
  /// automatic clamp to 1 does not stick as a manual value on the next song.
  pub fn open_song(&mut self, hash: u64, title: &str, source_channels: usize) {
    let manual_merge = self.origin(Field::MergeChannels) == Origin::Manual;
    self.song_hash = Some(hash);
    self.song = load_song(hash);
    self.chart_index = None;
    self.layers.chart = None;
    if self.song.name.trim().is_empty() {
      self.song.name = title.to_owned();
    }
    self.chart_name_input = next_chart_name(&self.song.charts);
    self.song_error = None;
    self.refresh_default_chart();
    let source_channels = source_channels.clamp(1, 8);
    self.params.merge_channels = if manual_merge { self.params.merge_channels } else { self.layers.default_chart.params.merge_channels }.clamp(1, source_channels);
    self.layers.manual = self.current_snapshot();
    self.infer_origins();
    if !manual_merge {
      self.origins.insert(Field::MergeChannels, Origin::DefaultChart);
    }
  }

  pub(crate) fn persist_song(&mut self) {
    let Some(hash) = self.song_hash else { return };
    match save_song(hash, &self.song) {
    Ok(()) => self.song_error = None,
    Err(error) => self.song_error = Some(error),
    }
  }

  /// Remembers successfully opened media in the past-charts list. Built-in /
  /// synthetic tracks have no reopenable file and are intentionally skipped.
  pub fn note_recent(&mut self, path: &Path, hash: u64) {
    if !path.is_file() {
      return;
    }
    let title = self.song_name().to_owned();
    let opened_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_secs());
    let notice = crate::config::record_recent(&mut self.recent, path.to_string_lossy().into_owned(), hash, title, opened_at);
    if let Some(notice) = notice {
      self.recent_notice = Some(notice);
    }
  }

  /// Saves the current configuration as a named preset. When `overwrite` is
  /// set the currently selected preset is replaced instead of appending.
  pub fn save_chart_setting(&mut self, name: &str, overwrite: bool) -> bool {
    if self.song_hash.is_none() {
      self.song_error = Some("请先载入歌曲，再保存谱面设置".into());
      return false;
    }
    let name = name.trim();
    if name.is_empty() {
      self.song_error = Some("谱面名称不能为空".into());
      return false;
    }
    let setting = ChartSetting::capture(self, name.to_owned());
    let index = if overwrite {
      match self.chart_index.filter(|&index| index < self.song.charts.len()) {
      Some(index) => {
        self.song.charts[index] = setting.clone();
        index
      }
      None => {
        self.song.charts.push(setting.clone());
        self.song.charts.len() - 1
      }
      }
    } else {
      self.song.charts.push(setting.clone());
      self.song.charts.len() - 1
    };
    self.chart_index = Some(index);
    self.chart_name_input = if overwrite { setting.name.clone() } else { next_chart_name(&self.song.charts) };
    self.params.difficulty = setting.difficulty;
    self.refresh_default_chart();
    let audio_only = self.media.as_ref().is_none_or(|media| !media.info.has_video);
    let mut snapshot = self.layers.default_chart.clone();
    setting.apply(&mut snapshot.params, &mut snapshot.appearance, audio_only);
    self.layers.chart = Some(snapshot);
    for &field in Field::ALL {
      if field.in_chart_setting() && (audio_only || field != Field::BackgroundPath) {
        self.origins.insert(field, Origin::Chart);
      }
    }
    self.persist_song();
    true
  }

  /// Applies a saved preset to the working configuration.
  pub fn load_chart_setting(&mut self, index: usize) -> bool {
    let Some(setting) = self.song.charts.get(index).cloned() else {
      self.song_error = Some("该谱面设置已不存在".into());
      return false;
    };
    self.params.difficulty = setting.difficulty.clamp(1, 10);
    self.refresh_default_chart();
    let audio_only = self.media.as_ref().is_none_or(|media| !media.info.has_video);
    let mut snapshot = self.layers.default_chart.clone();
    setting.apply(&mut snapshot.params, &mut snapshot.appearance, audio_only);
    self.layers.chart = Some(snapshot.clone());
    let mut current = self.current_snapshot();
    for &field in Field::ALL {
      if field.in_difficulty_preset() {
        field.copy(&self.layers.default_chart, &mut current);
        self.origins.insert(field, Origin::DefaultChart);
      }
      if field.in_chart_setting() && (audio_only || field != Field::BackgroundPath) {
        field.copy(&snapshot, &mut current);
        self.origins.insert(field, Origin::Chart);
      }
    }
    self.params = current.params;
    self.appearance = current.appearance;
    self.background_input.clone_from(&self.appearance.background_path);
    self.params.merge_channels = self.params.merge_channels.clamp(1, self.max_source_channels());
    self.chart_index = Some(index);
    self.chart_name_input = setting.name;
    self.song_error = None;
    self.dirty = true;
    true
  }

  pub fn delete_chart_setting(&mut self, index: usize) {
    if index >= self.song.charts.len() {
      return;
    }
    self.song.charts.remove(index);
    match self.chart_index {
    Some(current) if current == index => {
      self.chart_index = None;
      self.layers.chart = None;
      self.chart_name_input = next_chart_name(&self.song.charts);
    }
    Some(current) if current > index => self.chart_index = Some(current - 1),
    _ => {}
    }
    self.infer_origins();
    self.persist_song();
  }

  /// Forgets every recorded play of the loaded song and persists the change.
  /// Saved chart presets are kept.
  pub fn clear_history(&mut self) {
    if self.song.history.is_empty() {
      return;
    }
    self.song.history.clear();
    self.persist_song();
  }

  /// Appends a finished play to the song's history and persists it. Automatic
  /// demo runs are skipped so they never pollute the history or the best score.
  pub fn record_result(&mut self, result: &RunResult) {
    if self.song_hash.is_none() || result.autoplay {
      return;
    }
    let chart = self.chart_index.and_then(|index| self.song.charts.get(index)).map(|setting| setting.name.clone());
    self.song.history.push(PlayRecord::from_result(result, chart));
    if self.song.history.len() > HISTORY_LIMIT {
      let excess = self.song.history.len() - HISTORY_LIMIT;
      self.song.history.drain(..excess);
    }
    self.persist_song();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Automatic demo runs must leave the history — and therefore the best
  /// score and the on-disk file — exactly as a manual run found them.
  #[test]
  fn autoplay_runs_are_not_recorded_in_the_history() {
    let path = song_path(hash_bytes(b"autoplay-test"));
    let manual = SongData { history: vec![PlayRecord { score: 4321, accuracy: 0.9, ..Default::default() }], ..Default::default() };
    write_song(&path, &manual).unwrap();
    let hash = hash_bytes(b"autoplay-test");
    assert_eq!(song_path(hash), path, "the test writes to the song's real location");
    let mut data = AppData::new(&crate::app::StartOptions::default());
    data.song_hash = Some(hash);
    data.song = read_song(&path);

    let demo = RunResult { title: String::new(), difficulty: 5, score: 1_000_000, perfect: 100, good: 0, normal: 0, miss: 0, max_combo: 100, notes: 100, accuracy: 1.0, full_combo: true, rate: 1.0, average_offset_ms: None, autoplay: true, best_score: None };
    data.record_result(&demo);
    assert_eq!(data.song.history.len(), 1, "a demo run must not append to the history");
    assert_eq!(data.song.best().map(|record| record.score), Some(4321));
    assert_eq!(read_song(&path).history.len(), 1, "a demo run must not rewrite the song file");

    let play = RunResult { score: 5000, accuracy: 0.95, autoplay: false, ..demo };
    data.record_result(&play);
    assert_eq!(data.song.history.len(), 2, "a manual run is still recorded");
    assert_eq!(read_song(&path).history.len(), 2);
    _ = std::fs::remove_file(&path);
  }

  #[test]
  fn renaming_and_deleting_a_chart_updates_the_recent_entry_and_the_disk() {
    let hash = hash_bytes(b"rename-delete-test");
    let path = song_path(hash);
    write_song(&path, &SongData { name: "原名称".into(), ..Default::default() }).unwrap();
    let mut data = AppData::new(&crate::app::StartOptions::default());
    data.song_hash = Some(hash);
    data.song = read_song(&path);
    data.recent.clear();
    data.recent.push(crate::config::RecentSong { path: "/tmp/rename-delete.flac".into(), hash, title: "原名称".into(), opened_at: 1 });

    data.rename_song("新名称");
    assert_eq!(data.recent[0].title, "新名称");
    assert_eq!(read_song(&path).name, "新名称");

    data.delete_recent_chart(0).unwrap();
    assert!(data.recent.is_empty());
    assert_eq!(data.song_hash, None);
    assert!(!path.exists());
  }

  #[test]
  fn clearing_the_history_keeps_the_presets_and_the_semantics_of_the_disk_file() {
    let hash = hash_bytes(b"clear-history-test");
    let path = song_path(hash);
    write_song(&path, &SongData { charts: vec![ChartSetting { name: "谱面设置 1".into(), ..ChartSetting::default() }], history: vec![PlayRecord { score: 2000, ..Default::default() }], ..Default::default() }).unwrap();
    let mut data = AppData::new(&crate::app::StartOptions::default());
    data.song_hash = Some(hash);
    data.song = read_song(&path);

    data.clear_history();
    assert!(data.song.history.is_empty());
    assert_eq!(data.song.best(), None);
    assert_eq!(data.song.charts.len(), 1, "chart presets survive clearing the history");
    let saved = read_song(&path);
    assert!(saved.history.is_empty());
    assert_eq!(saved.charts.len(), 1);

    // A history-less entry was already the desired state: nothing is rewritten.
    std::fs::write(&path, "{").unwrap();
    data.clear_history();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    _ = std::fs::remove_file(&path);
  }

  #[test]
  fn hash_is_stable_and_sensitive() {
    assert_eq!(hash_bytes(b"beatforge"), hash_bytes(b"beatforge"));
    assert_ne!(hash_bytes(b"beatforge"), hash_bytes(b"beatforge "));
    assert_eq!(hash_bytes(b""), FNV_OFFSET);
  }

  #[test]
  fn chart_settings_round_trip_through_json() {
    let mut setting = ChartSetting::default();
    setting.name = "高速版".into();
    setting.difficulty = 8;
    setting.merge_channels = 4;
    setting.lane_colors.solid = Some([1.0, 0.2, 0.3]);
    setting.note_colors.set_override(1, [0.4, 0.9, 0.1]);
    setting.note_hit_colors.solid = Some([0.8, 0.2, 0.1]);
    setting.lane_keys = vec!["A".into(), "B".into()];
    let data = SongData { charts: vec![setting.clone()], history: vec![PlayRecord { score: 100, accuracy: 0.98, ..Default::default() }], ..Default::default() };
    let text = serde_json::to_string(&data).unwrap();
    let decoded: SongData = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.charts, vec![setting]);
    assert_eq!(decoded.charts[0].note_hit_colors.solid, Some([0.8, 0.2, 0.1]));
    assert_eq!(decoded.history[0].score, 100);
  }

  #[test]
  fn new_preset_names_use_the_lowest_free_index() {
    assert_eq!(next_chart_name(&[]), "谱面设置 1");
    let charts = vec![ChartSetting { name: "谱面设置 2".into(), ..ChartSetting::default() }, ChartSetting { name: "自定名称".into(), ..ChartSetting::default() }];
    assert_eq!(next_chart_name(&charts), "谱面设置 1");
    let charts = vec![ChartSetting { name: "谱面设置 1".into(), ..ChartSetting::default() }];
    assert_eq!(next_chart_name(&charts), "谱面设置 2");
  }

  #[test]
  fn opening_a_song_keeps_its_custom_name_and_starts_preset_names_at_the_index() {
    let hash = hash_bytes(b"song-name-test");
    let path = song_path(hash);
    write_song(&path, &SongData { name: "自定义曲名".into(), charts: vec![ChartSetting { name: "谱面设置 1".into(), ..ChartSetting::default() }], ..Default::default() }).unwrap();
    let mut data = AppData::new(&crate::app::StartOptions::default());
    data.open_song(hash, "文件名标题", 2);
    assert_eq!(data.song_name(), "自定义曲名");
    assert_eq!(data.chart_name_input, "谱面设置 2");
    _ = std::fs::remove_file(&path);

    let mut data = AppData::new(&crate::app::StartOptions::default());
    data.open_song(hash, "文件名标题", 2);
    assert_eq!(data.song_name(), "文件名标题", "a missing song file falls back to the media title");
    assert_eq!(data.chart_name_input, "谱面设置 1");
  }

  #[test]
  fn legacy_chart_note_colors_migrate_into_sets() {
    let mut setting = ChartSetting::default();
    setting.legacy_note_pass_color = Some([0.1, 0.2, 0.3]);
    setting.legacy_note_hit_color = Some([0.4, 0.5, 0.6]);
    setting.migrate_note_kind_colors();
    assert_eq!(setting.note_pass_colors.solid, Some([0.1, 0.2, 0.3]));
    assert_eq!(setting.note_hit_colors.solid, Some([0.4, 0.5, 0.6]));
    assert!(setting.note_hold_colors.is_auto());
    assert_eq!(setting.legacy_note_pass_color, None);
  }

  #[test]
  fn chart_settings_keep_per_kind_per_lane_colors() {
    let mut setting = ChartSetting::default();
    setting.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
    setting.note_hold_colors.set_override(2, [0.3, 0.9, 0.4]);
    let text = serde_json::to_string(&setting).unwrap();
    let decoded: ChartSetting = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.note_hit_colors.solid, Some([0.9, 0.1, 0.2]));
    assert_eq!(decoded.note_hold_colors.overrides.get(2).copied().flatten(), Some([0.3, 0.9, 0.4]));
  }

  #[test]
  fn best_record_prefers_score_then_accuracy() {
    let data = SongData { history: vec![PlayRecord { score: 500, accuracy: 0.99, ..Default::default() }, PlayRecord { score: 700, accuracy: 0.90, ..Default::default() }, PlayRecord { score: 700, accuracy: 0.95, ..Default::default() }], ..Default::default() };
    let best = data.best().unwrap();
    assert_eq!(best.score, 700);
    assert!((best.accuracy - 0.95).abs() < 1e-6);
    assert_eq!(SongData::default().best(), None);
  }

  #[test]
  fn song_files_round_trip_on_disk() {
    let path = std::env::temp_dir().join(format!("beatforge-song-{}-{}.json", std::process::id(), hash_bytes(b"temp")));
    let data = SongData { name: "磁盘测试曲目".into(), charts: vec![ChartSetting { name: "磁盘测试".into(), ..ChartSetting::default() }], history: vec![PlayRecord { score: 4321, accuracy: 0.9, ..Default::default() }] };
    write_song(&path, &data).unwrap();
    let decoded = read_song(&path);
    assert_eq!(decoded.charts[0].name, "磁盘测试");
    assert_eq!(decoded.history[0].score, 4321);
    _ = std::fs::remove_file(&path);
  }

  #[test]
  fn apply_writes_background_only_for_audio() {
    let mut setting = ChartSetting::default();
    setting.background = Some("/tmp/wall.png".into());
    let mut appearance = Appearance::default();
    let mut params = Params::default();
    setting.apply(&mut params, &mut appearance, true);
    assert_eq!(appearance.background_path, "/tmp/wall.png");
    let mut appearance = Appearance::default();
    let untouched = appearance.background_path.clone();
    setting.apply(&mut params, &mut appearance, false);
    assert_eq!(appearance.background_path, untouched);
  }
}
