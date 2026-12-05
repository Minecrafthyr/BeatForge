//! Layered settings provenance.
//!
//! Every tunable option can be inherited from one of four layers:
//!
//! - `默认设置`: the built-in defaults from [`crate::config::Params`] and
//!   [`crate::app::Appearance`].
//! - `默认谱面`: the automatic chart preset generated from the current
//!   difficulty.
//! - `谱面设置`: the saved per-song chart preset.
//! - `手动设置`: values the player has edited by hand.
//!
//! The UI exposes the active layer next to each option and lets the player
//! switch layers field by field, so a single manual tweak does not silently
//! replace the rest of the inherited configuration.

use enum_map::EnumMap;

use crate::app::{AppData, Appearance};
use crate::config::Params;
use crate::difficulty;

/// Where an option's current value comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Origin {
  #[default]
  Default,
  DefaultChart,
  Chart,
  Manual,
}

impl Origin {
  pub const ALL: [Self; 4] = [Self::Default, Self::DefaultChart, Self::Chart, Self::Manual];

  pub const fn label(self) -> &'static str {
    match self {
    Self::Default => "默认设置",
    Self::DefaultChart => "默认谱面",
    Self::Chart => "谱面设置",
    Self::Manual => "手动设置",
    }
  }

  pub const fn description(self) -> &'static str {
    match self {
    Self::Default => "内置默认值",
    Self::DefaultChart => "当前难度的自动谱面参数",
    Self::Chart => "当前歌曲保存的谱面设置（未保存项回退到默认谱面）",
    Self::Manual => "本次游玩手动调整的值",
    }
  }
}

/// A complete parameter and appearance snapshot used as one inheritance layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
  pub params: Params,
  pub appearance: Appearance,
}

macro_rules! snapshot_fields {
  ($($variant:ident => $group:ident . $field:ident),* $(,)?) => {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, enum_map::Enum)]
    pub enum Field { $($variant),* }

    impl Field {
      pub const ALL: &'static [Self] = &[$(Self::$variant),*];

      pub fn copy(self, from: &Snapshot, to: &mut Snapshot) {
        match self {
          $(Self::$variant => to.$group.$field = from.$group.$field.clone()),*
        }
      }

      pub fn equals(self, a: &Snapshot, b: &Snapshot) -> bool {
        match self {
          $(Self::$variant => a.$group.$field == b.$group.$field),*
        }
      }

      /// Fields rewritten whenever the difficulty changes.
      pub fn in_difficulty_preset(self) -> bool {
        matches!(self, Self::NoteSpeed | Self::LeniencyScale | Self::LanesPerChannel | Self::Density | Self::NoteDistribution | Self::GainBands | Self::GateBands)
      }

      /// Fields that affect the generated note chart.
      pub fn affects_chart(self) -> bool {
        matches!(self, Self::MergeChannels | Self::LanesPerChannel | Self::GainBands | Self::GateBands | Self::NoteSpeed | Self::LeniencyScale | Self::Density | Self::NoteDistribution)
      }

      /// Fields stored inside a per-song chart preset.
      pub fn in_chart_setting(self) -> bool {
        matches!(self, Self::MergeChannels | Self::LanesPerChannel | Self::NoteDistribution | Self::GainBands | Self::GateBands | Self::LaneStyle | Self::LaneAlpha | Self::LaneBgColors | Self::LaneNoteColors | Self::LaneKeyColors | Self::NotePassColors | Self::NoteHitColors | Self::NoteHoldColors | Self::LaneKeys | Self::BackgroundPath)
      }
    }
  };
}

snapshot_fields! {
  MergeChannels => params.merge_channels,
  LanesPerChannel => params.lanes_per_channel,
  GainBands => params.gain_bands,
  GateBands => params.gate_bands,
  NoteSpeed => params.note_speed,
  LeniencyScale => params.leniency_scale,
  Density => params.density,
  NoteDistribution => params.note_distribution,
  Rate => params.rate,
  LeniencyMult => params.leniency_mult,
  NoteSpeedMult => params.note_speed_mult,
  NoteSizeMult => params.note_size_mult,
  HitOffset => params.hit_offset_ms,
  Volume => params.volume,
  AutoVolume => params.auto_volume,
  DisableVideo => params.disable_video,
  HitSoundVolume => params.hit_sound_volume,
  NoteVolumes => params.note_volumes,
  SoundStyle => params.sound_style,
  NoteSounds => params.note_sounds,
  LoopSong => params.loop_song,
  RestartThreshold => params.restart_threshold,
  BackgroundPause => params.background_pause,
  BackgroundHitSounds => params.background_hit_sounds,
  BackgroundVideoPreload => params.background_video_preload,
  Autoplay => params.autoplay,
  KeyMode => params.key_mode,
  Tint => appearance.tint,
  PanelAlpha => appearance.panel_alpha,
  LaneAlpha => appearance.lane_alpha,
  BackdropAlpha => appearance.backdrop_alpha,
  TextContrast => appearance.text_contrast,
  TextBgAlpha => appearance.text_background_alpha,
  EffectStyle => appearance.effect_style,
  FadeGameInfo => appearance.fade_game_info,
  ShowKeyLabels => appearance.show_key_labels,
  ShowTopInfo => appearance.show_top_info,
  ShowHitNames => appearance.show_hit_names,
  ShowFps => appearance.show_fps,
  HudMargin => appearance.hud_margin,
  FpsLimit => appearance.fps_limit,
  HardwareDecode => appearance.hardware_decode,
  BackgroundPath => appearance.background_path,
  BackgroundFit => appearance.background_fit,
  VideoResolution => appearance.video_resolution,
  LaneStyle => appearance.lane_style,
  LaneBgColors => appearance.lane_colors,
  LaneNoteColors => appearance.note_colors,
  LaneKeyColors => appearance.key_colors,
  NotePassColors => appearance.note_pass_colors,
  NoteHitColors => appearance.note_hit_colors,
  NoteHoldColors => appearance.note_hold_colors,
  LaneKeys => appearance.lane_keys,
}

/// The four inheritance layers, plus the manual snapshot.
#[derive(Clone, Debug)]
pub struct Layers {
  pub defaults: Snapshot,
  pub default_chart: Snapshot,
  pub chart: Option<Snapshot>,
  pub manual: Snapshot,
}

impl Layers {
  pub fn new(params: &Params, appearance: &Appearance) -> Self {
    let defaults = Snapshot::default();
    let mut default_chart = defaults.clone();
    difficulty::apply(&mut default_chart.params, params.difficulty);
    Self { defaults, default_chart, chart: None, manual: Snapshot { params: params.clone(), appearance: appearance.clone() } }
  }

  pub fn source(&self, origin: Origin) -> &Snapshot {
    match origin {
    Origin::Default => &self.defaults,
    Origin::DefaultChart => &self.default_chart,
    Origin::Chart => self.chart.as_ref().unwrap_or(&self.default_chart),
    Origin::Manual => &self.manual,
    }
  }

  /// Guesses each option's layer by comparing the current values to the layers.
  pub fn infer_origins(&self, params: &Params, appearance: &Appearance) -> EnumMap<Field, Origin> {
    let current = Snapshot { params: params.clone(), appearance: appearance.clone() };
    Field::ALL
      .iter()
      .map(|&field| {
        let origin = if self.chart.as_ref().is_some_and(|chart| field.equals(&current, chart)) {
          Origin::Chart
        } else if field.equals(&current, &self.defaults) {
          Origin::Default
        } else if field.equals(&current, &self.default_chart) {
          Origin::DefaultChart
        } else {
          Origin::Manual
        };
        (field, origin)
      })
      .collect()
  }
}

impl AppData {
  pub fn origins(&self, field: Field) -> Origin { self.origins[field] }

  pub fn current_snapshot(&self) -> Snapshot { Snapshot { params: self.params.clone(), appearance: self.appearance.clone() } }

  /// Refreshes every origin badge from the current values.
  pub fn infer_origins(&mut self) { self.origins = self.layers.infer_origins(&self.params, &self.appearance); }

  /// Records an edited value as a manual override and remembers it for later
  /// "手动设置" switches.
  pub fn mark_manual(&mut self, field: Field) {
    let current = self.current_snapshot();
    field.copy(&current, &mut self.layers.manual);
    self.origins[field] = Origin::Manual;
    if field.affects_chart() {
      self.dirty = true;
    }
  }

  /// Re-applies the value stored in `origin` to one option.
  pub fn select_origin(&mut self, field: Field, origin: Origin) {
    let origin = if origin == Origin::Chart && self.layers.chart.is_none() { Origin::DefaultChart } else { origin };
    let mut current = self.current_snapshot();
    field.copy(self.layers.source(origin), &mut current);
    self.params = current.params;
    self.appearance = current.appearance;
    if field == Field::MergeChannels {
      self.params.merge_channels = self.params.merge_channels.clamp(1, self.max_source_channels());
    }
    if field == Field::BackgroundPath {
      self.background_input.clone_from(&self.appearance.background_path);
    }
    self.origins[field] = origin;
    if field.affects_chart() {
      self.dirty = true;
    }
  }

  /// Rebuilds the automatic layer from the current difficulty.
  pub fn refresh_default_chart(&mut self) {
    let mut default_chart = self.layers.defaults.clone();
    difficulty::apply(&mut default_chart.params, self.params.difficulty);
    self.layers.default_chart = default_chart;
  }

  /// Applies a new difficulty while respecting manual and chart overrides.
  pub fn set_difficulty(&mut self, difficulty: u8) {
    self.params.difficulty = difficulty.clamp(1, 10);
    self.refresh_default_chart();
    let snapshot = self.layers.default_chart.clone();
    let mut current = self.current_snapshot();
    for &field in Field::ALL {
      if !field.in_difficulty_preset() {
        continue;
      }
      if self.origins[field] == Origin::Manual {
        continue;
      }
      field.copy(&snapshot, &mut current);
      self.origins[field] = Origin::DefaultChart;
    }
    self.params = current.params;
    self.appearance = current.appearance;
    self.params.merge_channels = self.params.merge_channels.clamp(1, self.max_source_channels());
    self.dirty = true;
  }

  /// Switches the chart back to the unsaved automatic chart.
  pub fn apply_default_chart(&mut self) {
    self.layers.chart = None;
    self.chart_index = None;
    self.refresh_default_chart();
    let snapshot = self.layers.default_chart.clone();
    let mut current = self.current_snapshot();
    for &field in Field::ALL {
      if field.in_chart_setting() || field.in_difficulty_preset() {
        field.copy(&snapshot, &mut current);
        self.origins[field] = Origin::DefaultChart;
      }
    }
    self.params = current.params;
    self.appearance = current.appearance;
    self.background_input.clone_from(&self.appearance.background_path);
    self.params.merge_channels = self.params.merge_channels.clamp(1, self.max_source_channels());
    self.dirty = true;
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::app::{LaneColorSet, StartOptions};
  use crate::chart::NoteKind;
  use crate::config::{BandGain, NoteVolumes};
  use crate::song::ChartSetting;

  fn fresh() -> AppData {
    let mut data = AppData::new(&StartOptions::default());
    data.params = Params::default();
    data.appearance = Appearance::default();
    data.layers = Layers::new(&data.params, &data.appearance);
    data.refresh_default_chart();
    data.infer_origins();
    data
  }

  #[test]
  fn selecting_a_layer_restores_that_layer_value() {
    let mut data = fresh();
    data.params.volume = 0.4;
    data.mark_manual(Field::Volume);
    assert_eq!(data.origins(Field::Volume), Origin::Manual);
    data.select_origin(Field::Volume, Origin::Default);
    assert_eq!(data.params.volume, Params::default().volume);
    data.select_origin(Field::Volume, Origin::Manual);
    assert_eq!(data.params.volume, 0.4);
  }

  #[test]
  fn difficulty_updates_automatic_fields_but_not_manual_ones() {
    let mut data = fresh();
    data.params.lanes_per_channel = 1;
    data.origins[Field::LanesPerChannel] = Origin::Manual;
    let density = data.params.density;
    data.set_difficulty(10);
    assert_eq!(data.params.lanes_per_channel, 1);
    assert!(data.params.density > density);
    assert_eq!(data.origins(Field::Density), Origin::DefaultChart);
  }

  #[test]
  fn note_sound_assignment_switches_layers_as_one_field() {
    use crate::config::{SoundChoice, SoundStyle};
    let mut data = fresh();
    data.params.note_sounds.hit = Some(SoundChoice::Style(SoundStyle::Bell));
    data.params.note_sounds.pass = Some(SoundChoice::File { path: "tap.wav".into() });
    data.mark_manual(Field::NoteSounds);
    assert_eq!(data.origins(Field::NoteSounds), Origin::Manual);
    data.select_origin(Field::NoteSounds, Origin::Default);
    assert!(data.params.note_sounds.is_auto());
    data.select_origin(Field::NoteSounds, Origin::Manual);
    assert_eq!(data.params.note_sounds.hit, Some(SoundChoice::Style(SoundStyle::Bell)));
    assert!(!data.params.note_sounds.is_auto());
    assert_eq!(data.origins(Field::SoundStyle), Origin::Default, "the global style keeps its own layer");
  }

  #[test]
  fn per_kind_volumes_switch_layers_as_one_field() {
    let mut data = fresh();
    data.params.note_volumes.set(NoteKind::Pass, 0.0);
    data.mark_manual(Field::NoteVolumes);
    assert_eq!(data.origins(Field::NoteVolumes), Origin::Manual);
    data.select_origin(Field::NoteVolumes, Origin::Default);
    assert_eq!(data.params.note_volumes, NoteVolumes::UNITY);
    data.select_origin(Field::NoteVolumes, Origin::Manual);
    assert_eq!(data.params.note_volumes.pass, 0.0);
  }

  #[test]
  fn manual_snapshot_is_per_field() {
    let mut data = fresh();
    data.params.note_size_mult = 1.7;
    data.mark_manual(Field::NoteSizeMult);
    data.select_origin(Field::NoteSizeMult, Origin::Default);
    assert_eq!(data.params.note_size_mult, 1.0);
    data.select_origin(Field::NoteSizeMult, Origin::Manual);
    assert_eq!(data.params.note_size_mult, 1.7);
  }

  #[test]
  fn loading_a_chart_preset_applies_its_fields_and_marks_them() {
    let mut data = fresh();
    let mut setting = ChartSetting::default();
    setting.name = "测试谱面".into();
    setting.difficulty = 8;
    setting.merge_channels = 1;
    setting.lanes_per_channel = 3;
    setting.note_distribution = 0.7;
    setting.gain_bands = vec![BandGain::new(100.0, 200.0, 1.5)];
    setting.note_colors.solid = Some([1.0, 0.0, 0.0]);
    setting.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
    data.song.charts.push(setting);
    assert!(data.load_chart_setting(0));
    assert_eq!(data.params.difficulty, 8);
    assert_eq!(data.params.merge_channels, 1);
    assert_eq!(data.params.lanes_per_channel, 3);
    assert_eq!(data.params.note_distribution, 0.7);
    assert_eq!(data.params.gain_bands.len(), 1);
    assert_eq!(data.origins(Field::MergeChannels), Origin::Chart);
    assert_eq!(data.origins(Field::NoteDistribution), Origin::Chart);
    assert_eq!(data.origins(Field::Density), Origin::DefaultChart);
    assert_eq!(data.appearance.note_colors.solid, Some([1.0, 0.0, 0.0]));
    assert_eq!(data.appearance.note_hit_colors.solid, Some([0.9, 0.1, 0.2]));
    assert_eq!(data.chart_name_input, "测试谱面");
  }

  #[test]
  fn channel_merge_returns_to_the_default_chart_after_a_mono_song() {
    let mut data = fresh();
    data.open_song(0x1111_1111_1111_1111, "单声道", 1);
    assert_eq!(data.params.merge_channels, 1);
    assert_eq!(data.origins(Field::MergeChannels), Origin::DefaultChart);

    data.open_song(0x2222_2222_2222_2222, "立体声", 2);
    assert_eq!(data.params.merge_channels, Params::default().merge_channels);
    assert_eq!(data.origins(Field::MergeChannels), Origin::DefaultChart);
  }

  #[test]
  fn manual_channel_merge_survives_opening_another_song() {
    let mut data = fresh();
    data.params.merge_channels = 1;
    data.mark_manual(Field::MergeChannels);
    data.open_song(0x3333_3333_3333_3333, "立体声", 2);
    assert_eq!(data.params.merge_channels, 1);
    assert_eq!(data.origins(Field::MergeChannels), Origin::Manual);
  }

  #[test]
  fn applying_the_default_chart_drops_the_saved_layer() {
    let mut data = fresh();
    data.song.charts.push(ChartSetting { difficulty: 9, merge_channels: 1, lanes_per_channel: 4, ..ChartSetting::default() });
    assert!(data.load_chart_setting(0));
    data.apply_default_chart();
    assert_eq!(data.layers.chart, None);
    assert_eq!(data.chart_index, None);
    assert_eq!(data.params.merge_channels, Params::default().merge_channels);
    assert_eq!(data.origins(Field::MergeChannels), Origin::DefaultChart);
  }

  #[test]
  fn note_kind_color_sets_switch_between_layers() {
    let mut data = fresh();
    data.appearance.note_hit_colors.solid = Some([1.0, 0.0, 0.0]);
    data.mark_manual(Field::NoteHitColors);
    data.select_origin(Field::NoteHitColors, Origin::Default);
    assert!(data.appearance.note_hit_colors.is_auto());
    data.select_origin(Field::NoteHitColors, Origin::Manual);
    assert_eq!(data.appearance.note_hit_colors.solid, Some([1.0, 0.0, 0.0]));
  }

  #[test]
  fn solid_and_per_lane_colors_are_distinct_fields() {
    let mut data = fresh();
    data.appearance.lane_colors = LaneColorSet::default();
    data.appearance.note_colors.solid = Some([0.0, 1.0, 0.0]);
    data.mark_manual(Field::LaneNoteColors);
    let mut snapshot = data.layers.defaults.clone();
    Field::LaneNoteColors.copy(&data.current_snapshot(), &mut snapshot);
    assert_eq!(snapshot.appearance.note_colors.solid, Some([0.0, 1.0, 0.0]));
    assert_eq!(snapshot.appearance.lane_colors.solid, None);
  }
}
