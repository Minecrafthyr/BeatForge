use super::*;

/// Automatic demo runs must leave the history — and therefore the best
/// score and the on-disk file — exactly as a manual run found them.
#[test]
fn autoplay_runs_are_not_recorded_in_the_history() {
  let path = song_path(hash_bytes(b"autoplay-test"));
  let manual = SongData { history: vec![PlayRecord { score: 4321, accuracy: 0.9, .. }], .. };
  write_song(&path, &manual).unwrap();
  let hash = hash_bytes(b"autoplay-test");
  assert_eq!(song_path(hash), path, "the test writes to the song's real location");
  let mut data = AppData::new(&crate::app::StartOptions::default());
  data.song_hash = Some(hash);
  data.song = read_song(&path);

  let demo =
    RunResult { title: String::new(), difficulty: 5, score: 1_000_000, perfect: 100, good: 0, normal: 0, miss: 0, max_combo: 100, notes: 100, accuracy: 1.0, full_combo: true, rate: 1.0, average_offset_ms: None, autoplay: true, best_score: None };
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
  write_song(&path, &SongData { name: "原名称".into(), .. }).unwrap();
  let mut data = AppData::new(&crate::app::StartOptions::default());
  data.song_hash = Some(hash);
  data.song = read_song(&path);
  data.songs.clear();
  data.songs.push(crate::config::RecentSong { path: "/tmp/rename-delete.flac".into(), hash, title: "原名称".into(), opened_at: 1 });

  data.rename_song("新名称");
  assert_eq!(data.songs[0].title, "新名称");
  assert_eq!(read_song(&path).name, "新名称");

  data.delete_recent_chart(0).unwrap();
  assert!(data.songs.is_empty());
  assert_eq!(data.song_hash, None);
  assert!(!path.exists());
}

#[test]
fn clearing_the_history_keeps_the_presets_and_the_semantics_of_the_disk_file() {
  let hash = hash_bytes(b"clear-history-test");
  let path = song_path(hash);
  write_song(&path, &SongData { charts: vec![ChartSetting { name: "谱面设置 1".into(), ..ChartSetting::default() }], history: vec![PlayRecord { score: 2000, .. }], .. }).unwrap();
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
  setting.note_distribution = 0.62;
  setting.lane_colors.solid = Some([1.0, 0.2, 0.3]);
  setting.note_colors.set_override(1, [0.4, 0.9, 0.1]);
  setting.note_hit_colors.solid = Some([0.8, 0.2, 0.1]);
  setting.lane_keys = vec!["A".into(), "B".into()];
  let data = SongData { charts: vec![setting.clone()], history: vec![PlayRecord { score: 100, accuracy: 0.98, .. }], .. };
  let text = serde_json::to_string(&data).unwrap();
  let decoded: SongData = serde_json::from_str(&text).unwrap();
  assert_eq!(decoded.charts, vec![setting]);
  assert_eq!(decoded.charts[0].note_distribution, 0.62);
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
  write_song(&path, &SongData { name: "自定义曲名".into(), charts: vec![ChartSetting { name: "谱面设置 1".into(), ..ChartSetting::default() }], .. }).unwrap();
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
  let data = SongData { history: vec![PlayRecord { score: 500, accuracy: 0.99, .. }, PlayRecord { score: 700, accuracy: 0.90, .. }, PlayRecord { score: 700, accuracy: 0.95, .. }], .. };
  let best = data.best().unwrap();
  assert_eq!(best.score, 700);
  assert!((best.accuracy - 0.95).abs() < 1e-6);
  assert_eq!(SongData::default().best(), None);
}

#[test]
fn song_files_round_trip_on_disk() {
  let path = std::env::temp_dir().join(format!("beatforge-song-{}-{}.json", std::process::id(), hash_bytes(b"temp")));
  let data = SongData { name: "磁盘测试曲目".into(), charts: vec![ChartSetting { name: "磁盘测试".into(), ..ChartSetting::default() }], history: vec![PlayRecord { score: 4321, accuracy: 0.9, .. }] };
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
