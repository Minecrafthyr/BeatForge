//! Shared application state: screen flow, media loading, file picker and results.

mod appearance;
mod loading;
mod panels;
mod window;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

pub use appearance::*;
use bevy::prelude::*;
use enum_map::EnumMap;
pub use loading::*;
use loading::{LoadJob, LoadMsg, spawn_job};
pub use panels::*;
pub use window::*;

use crate::chart;
use crate::config::{Params, RecentSong, Settings, load_settings};
use crate::demo::demo_media;
use crate::loader::{LoadedMedia, load};
use crate::song::{SongData, next_chart_name};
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

#[derive(Resource)]
pub struct AppData {
  pub params: Params,
  pub appearance: Appearance,
  pub media: Option<Box<LoadedMedia>>,
  pub chart: Option<chart::Chart>,
  /// Wall-clock duration of the most recent media load, shown on the start
  /// screen so slow files are easy to spot.
  pub load_time: Option<Duration>,
  pub progress: f32,
  pub status: String,
  pub error: Option<String>,
  pub dirty: bool,
  pub result: Option<RunResult>,
  /// Seconds left before the result screen restarts a looping run. Zero means
  /// no automatic restart is pending.
  pub result_loop_remaining: f32,
  pub autoplay: bool,
  /// Text shown in the appearance page's background path editor.
  pub background_input: String,
  /// Content hash of the loaded media, used to find its per-song data.
  pub song_hash: Option<u64>,
  /// Saved chart presets and play history for the loaded song.
  pub song: SongData,
  /// Index of the chart preset currently loaded from [`AppData::song`].
  pub chart_index: Option<usize>,
  /// Name typed into the "save chart preset" field.
  pub chart_name_input: String,
  /// Last per-song save failure, shown in the chart info page.
  pub song_error: Option<String>,
  /// Previously opened media files, newest first.
  pub songs: Vec<RecentSong>,
  /// Informational message about a changed file hash, shown in the menu and
  /// settings panels.
  pub recent_notice: Option<String>,
  pub layers: Layers,
  pub origins: EnumMap<Field, Origin>,
  load: Option<LoadJob>,
}

impl AppData {
  pub fn new(options: &StartOptions) -> Self {
    let Settings { params, appearance, songs, .. } = load_settings().unwrap_or_default();
    let layers = Layers::new(&params, &appearance);
    let origins = layers.infer_origins(&params, &appearance);
    let mut data = Self {
      params,
      appearance,
      media: None,
      chart: None,
      load_time: None,
      progress: 0.0,
      status: "拖入音频或视频，或载入内置演示".into(),
      error: None,
      dirty: true,
      result: None,
      result_loop_remaining: 0.0,
      autoplay: options.autoplay,
      background_input: String::new(),
      song_hash: None,
      song: SongData::default(),
      chart_index: None,
      chart_name_input: "谱面设置 1".into(),
      song_error: None,
      songs,
      recent_notice: None,
      layers,
      origins,
      load: None,
    };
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

  /// Drops the previous song before a new load starts, so two full decoded
  /// tracks are never resident at the same time.
  fn release_media(&mut self) {
    self.media = None;
    self.chart = None;
  }

  pub fn begin_demo(&mut self) {
    self.release_media();
    self.load_time = None;
    self.progress = 0.0;
    self.error = None;
    self.recent_notice = None;
    self.status = "正在合成演示曲目…".into();
    self.load = Some(spawn_job("demo-load", move |send| {
      let mut progress = |p: f32, message: &str| send(LoadMsg::Progress(p, message.to_owned()));
      Ok(Box::new(demo_media(&mut progress)))
    }));
  }

  pub fn begin_load(&mut self, path: PathBuf) {
    self.release_media();
    self.load_time = None;
    self.progress = 0.0;
    self.error = None;
    self.recent_notice = None;
    let name = path.file_name().map_or(Cow::Borrowed("媒体"), |name| name.to_string_lossy());
    self.status.clear();
    _ = write!(self.status, "正在载入 {name}…");
    let hardware = self.params.hardware_decode;
    self.load = Some(spawn_job("media-load", move |send| load(&path, &mut |p: f32, message: &str| send(LoadMsg::Progress(p, message.to_owned())), hardware)));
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

  /// Name shown for the loaded media: the per-song custom name when set,
  /// otherwise the metadata title.
  pub fn song_name(&self) -> &str {
    let fallback = self.media.as_ref().map_or("未载入", |media| media.info.title.as_str());
    self.song.display_name(fallback)
  }

  /// Renames the loaded song without touching its media file. The name is
  /// stored in the per-song data and mirrored into the recent-file list.
  pub fn rename_song(&mut self, name: &str) {
    self.song.name = name.to_owned();
    let display = self.song_name().to_owned();
    if let Some(hash) = self.song_hash {
      if let Some(entry) = self.songs.iter_mut().find(|entry| entry.hash == hash) {
        entry.title = display.clone();
      }
      if self.status.starts_with("已载入：") {
        self.status = format!("已载入：{display}");
      }
      self.persist_song();
    }
  }

  /// Edits the stored media path of one recent entry without opening it.
  pub fn set_recent_path(&mut self, hash: u64, path: String) {
    if let Some(entry) = self.songs.iter_mut().find(|entry| entry.hash == hash) {
      entry.path = path;
    }
  }

  /// Removes one past-chart entry. The per-song JSON for its hash is left in
  /// place, so re-opening the same file later restores its presets and history.
  pub fn remove_recent(&mut self, index: usize) {
    if index < self.songs.len() {
      self.songs.remove(index);
    }
  }

  /// Deletes a saved chart's presets and play history from disk and forgets it
  /// in the recent-file list. If the deleted chart is loaded, the in-memory
  /// song data is dropped so later edits do not write it back.
  pub fn delete_recent_chart(&mut self, index: usize) -> Result<(), String> {
    let Some(entry) = self.songs.get(index) else { return Ok(()) };
    let hash = entry.hash;
    crate::song::delete_song(hash)?;
    self.songs.remove(index);
    if self.song_hash == Some(hash) {
      self.song_hash = None;
      self.song = SongData::default();
      self.chart_index = None;
      self.layers.chart = None;
      self.chart_name_input = next_chart_name(&self.song.charts);
      self.infer_origins();
    }
    Ok(())
  }

  pub fn is_loading(&self) -> bool { self.load.is_some() }

  pub fn poll(&mut self) {
    let mut messages = vec![];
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
      LoadMsg::Finished(result, elapsed) => {
        finished = true;
        self.progress = 1.0;
        self.load_time = Some(elapsed);
        match result {
        Ok(mut media) => {
          self.error = None;
          let hash = media.hash;
          let mut timings = std::mem::take(&mut media.timings);
          let started = Instant::now();
          self.open_song(hash, &media.info.title, usize::from(media.info.audio_channels));
          self.note_recent(&media.info.path, hash);
          let song_time = started.elapsed();
          timings.push("曲目数据", song_time);
          self.status.clear();
          let name = self.song_name().to_owned();
          _ = write!(self.status, "已载入：{name}");
          self.media = Some(media);
          let started = Instant::now();
          self.regenerate();
          let chart_time = started.elapsed();
          timings.push("谱面生成", chart_time);
          self.load_time = Some(elapsed + song_time + chart_time);
          if std::env::var_os("BEATFORGE_PROFILE").is_some() {
            eprintln!("载入耗时 {:.3} 秒：{}", self.load_time.unwrap_or_default().as_secs_f32(), timings.summary());
          }
          if let Some(media) = &mut self.media {
            media.timings = timings;
          }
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

  pub fn max_source_channels(&self) -> usize { self.media.as_ref().map_or(6, |m| usize::from(m.info.audio_channels.clamp(1, 8))) }

  pub fn source_channels(&self) -> usize { self.media.as_ref().map_or(2, |m| usize::from(m.info.audio_channels)) }

  /// Restores every tunable parameter and every appearance option, keeping the
  /// loaded media, per-song presets and play history untouched.
  pub fn reset_settings(&mut self) {
    self.params = Params::default();
    self.appearance = Appearance::default();
    self.layers.chart = None;
    self.chart_index = None;
    self.chart_name_input = next_chart_name(&self.song.charts);
    self.refresh_default_chart();
    self.layers.manual = self.current_snapshot();
    for field in self.origins.values_mut() {
      *field = Origin::Default;
    }
    self.background_input.clone_from(&self.appearance.background_path);
    self.dirty = true;
  }
}
