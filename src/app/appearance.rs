use bevy::prelude::{Color, KeyCode};
use serde::{Deserialize, Deserializer, Serialize};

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
  pub const OPTIONS: [(Self, &'static str); 8] =
    [(Self::Vsync, "垂直同步"), (Self::Unlimited, "不限制"), (Self::Cap30, "30 FPS"), (Self::Cap60, "60 FPS"), (Self::Cap90, "90 FPS"), (Self::Cap120, "120 FPS"), (Self::Cap144, "144 FPS"), (Self::Cap240, "240 FPS")];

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
  pub effect_style: HitEffect,
  pub fade_game_info: bool,
  pub show_key_labels: bool,
  pub show_top_info: bool,
  pub show_hit_names: bool,
  pub show_fps: bool,
  pub fps_limit: FpsLimit,
  /// Background image / GIF / video path. Defaults to the bundled image; an
  /// empty string means no background (fully transparent).
  pub background_path: String,
  /// Fill the window (cover) or show the whole frame with black bars (contain).
  pub background_fit: BackgroundFit,
  /// Longest decoded edge for background images, GIFs and videos.
  pub video_resolution: VideoResolution,
  pub lane_style: LaneStyle,
  /// Per-lane background colors. Accepts the old `Vec<Option<[f32; 3]>>` form.
  #[serde(default, deserialize_with = "deserialize_lane_colors")]
  pub lane_colors: LaneColorSet,
  /// Per-lane note colors used by every note kind that still follows the lane.
  pub note_colors: LaneColorSet,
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

  pub fn lane_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.lane_colors.color(lane, lane_count) }

  pub fn note_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.note_colors.color(lane, lane_count) }

  pub fn key_color(&self, lane: usize, lane_count: usize) -> [f32; 3] { self.key_colors.color(lane, lane_count) }

  pub fn lane_color_bevy(&self, lane: usize, lane_count: usize) -> Color {
    let [red, green, blue] = self.lane_color(lane, lane_count);
    Color::srgb(red, green, blue)
  }

  pub fn note_color_bevy(&self, lane: usize, lane_count: usize) -> Color {
    let [red, green, blue] = self.note_color(lane, lane_count);
    Color::srgb(red, green, blue)
  }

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
