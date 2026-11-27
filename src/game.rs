//! Gameplay: arena, note rendering, input and judging.

use std::collections::HashMap;
use std::fmt::Write as _;

use KeyMode::{Fit, Free, Loose, Strict};
use bevy::app::AppExit;
use bevy::input::ButtonInput;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::sprite::Anchor;
use bevy::text::{Justify, LineBreak, TextBackgroundColor, TextLayout};

use crate::app::{AppData, Appearance, BackgroundState, FpsCounter, HitEffect, LaneStyle, PreviewPanel, RESULT_LOOP_DELAY, RunResult, Screen, ScreenInfo, SettingsPanel, StartOptions, TextContrast};
use crate::audio::AudioEngine;
use crate::chart::NoteKind::{Hit, Hold, Pass};
use crate::chart::{Chart, Note};
use crate::config::{RestartThreshold, Windows};
use crate::input::{self, KeyMode};
use crate::textures::{Textures, UiFont};
use crate::video::VideoState;

pub const JUDGE_Y: f32 = -260.0;
const LANE_SPACING: f32 = 104.0;
const LANE_WIDTH: f32 = 94.0;
const COUNTDOWN: f32 = 2.8;
/// Grace period shown after leaving the pause screen.
pub const RESUME_COUNTDOWN: f32 = 3.0;
const PLAYFIELD_TOP: f32 = 333.0;
const PASS_FADE: f32 = 0.45;
/// Nominal sprite size shared by every note head.
const NOTE_SIZE: f32 = 92.0;
/// The pass glyph fills less of its square than the circular note sprites.
const PASS_INK_SCALE: f32 = 1.16;
const HUD_SHADOW_ALPHA: f32 = 0.72;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judgement {
  Perfect,
  Good,
  Normal,
  Miss,
}

impl Judgement {
  fn label(self) -> &'static str {
    match self {
    Self::Perfect => "完美",
    Self::Good => "良好",
    Self::Normal => "偏移",
    Self::Miss => "错过",
    }
  }

  fn points(self) -> u64 {
    match self {
    Self::Perfect => 1000,
    Self::Good => 700,
    Self::Normal => 400,
    Self::Miss => 0,
    }
  }

  fn color(self) -> Color {
    match self {
    Self::Perfect => Color::srgb(1.0, 0.82, 0.36),
    Self::Good => Color::srgb(0.42, 0.95, 0.62),
    Self::Normal => Color::srgb(0.58, 0.76, 0.98),
    Self::Miss => Color::srgb(1.0, 0.38, 0.45),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NoteState {
  Pending,
  Hold {
    quality: Judgement,
    auto: bool,
    /// Physical key holding the note; `None` in free mode, where any held key
    /// sustains every hold.
    key: Option<KeyCode>,
  },
  Pass {
    started: f32,
    hit: bool,
  },
  /// A hold released too early; the head keeps falling, dimmed, for a moment.
  Broken {
    started: f32,
  },
  Done,
}

#[derive(Clone, Copy, Debug)]
pub struct RuntimeNote {
  note: Note,
  state: NoteState,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
  pub perfect: u32,
  pub good: u32,
  pub normal: u32,
  pub miss: u32,
  pub combo: u32,
  pub max_combo: u32,
  pub score: u64,
  pub judged: u32,
  pub earned: u64,
  /// Sum of residual press timing errors in real seconds, for calibration.
  offset_sum: f32,
  offset_count: u32,
}

impl Stats {
  fn add(&mut self, judgement: Judgement) {
    self.judged += 1;
    if judgement == Judgement::Miss {
      self.miss += 1;
      self.combo = 0;
      return;
    }
    match judgement {
    Judgement::Perfect => self.perfect += 1,
    Judgement::Good => self.good += 1,
    Judgement::Normal => self.normal += 1,
    Judgement::Miss => unreachable!(),
    }
    self.combo += 1;
    self.max_combo = self.max_combo.max(self.combo);
    let points = judgement.points();
    self.score += points;
    self.earned += points;
  }

  /// Records a timed press; `error` already excludes the configured offset.
  fn add_offset(&mut self, error: f32) {
    self.offset_sum += error;
    self.offset_count += 1;
  }

  /// Mean signed residual press error in milliseconds; `None` when no timed
  /// press was made.
  pub fn average_offset_ms(&self) -> Option<f32> { (self.offset_count > 0).then_some(self.offset_sum / self.offset_count as f32 * 1000.0) }

  pub fn accuracy(&self) -> f32 { if self.judged == 0 { 1.0 } else { self.earned as f32 / (self.judged as f32 * 1000.0) } }
}

#[derive(Clone, Debug)]
struct Popup {
  text: &'static str,
  color: Color,
  timer: f32,
  /// True for hit results, which the "显示命中名称" option can hide.
  judgement: bool,
}

#[derive(Clone, Debug)]
pub struct Lane {
  x: f32,
  key: KeyCode,
  pressed: bool,
  last_press: f32,
}

#[derive(Resource)]
pub struct Gameplay {
  pub appearance: Appearance,
  pub time: f32,
  pub duration: f32,
  pub speed: f32,
  /// Visual note-size multiplier, kept in sync with the settings panel.
  pub note_size: f32,
  pub rate: f32,
  /// Judgement shift in real seconds; positive judges notes later.
  pub hit_offset: f32,
  pub windows: Windows,
  pub paused: bool,
  /// True while the appearance page drives this scene. Preview runs never
  /// judge notes, play the song or reach the results screen; the scene is the
  /// real gameplay renderer, not a copy of it.
  pub preview: bool,
  pub started: bool,
  /// Set once the output device has begun consuming the song buffer.
  pub clock_live: bool,
  /// Audio clock lead measured at playback start; removes device startup
  /// buffering so the first audio position does not push the clock forward.
  pub clock_lead: f32,
  pub finished: bool,
  pub audio_ok: bool,
  pub autoplay: bool,
  pub hit_sound: bool,
  /// Judgements below this threshold restart the run immediately.
  pub restart_threshold: RestartThreshold,
  /// Set when a bad judgement requests a fresh run; consumed by
  /// [`restart_failed_run`].
  pub restart_pending: bool,
  pub hit_volume: f32,
  /// Main-song volume currently applied to the audio player.
  pub output_volume: f32,
  pub title: String,
  pub difficulty: u8,
  pub key_mode: KeyMode,
  /// Set while the post-pause countdown runs; the clock and judgement stay
  /// frozen until it reaches zero.
  pub resuming: bool,
  pub resume_countdown: f32,
  pub notes: Vec<RuntimeNote>,
  pub lanes: Vec<Lane>,
  pub lanes_per_channel: usize,
  pub stats: Stats,
  popup: Option<Popup>,
  effects: Vec<(usize, Color)>,
  sounds_pending: u32,
  capture_sent: bool,
  exit_timer: Option<f32>,
  /// Every key currently held, used by the non-strict association modes.
  held_keys: Vec<KeyCode>,
  /// Keys that have already hit a note in `Fit` mode and their lanes; these
  /// constrain the left-to-right order of later presses.
  fit_refs: Vec<(KeyCode, usize)>,
  /// Recent presses that can satisfy pass notes after the key is released.
  recent_presses: Vec<(KeyCode, f32)>,
}

impl Gameplay {
  pub fn intro_alpha(&self) -> f32 { if !self.appearance.fade_game_info || self.time <= 4.0 { 1.0 } else { 1.0 - ((self.time - 4.0) / 2.0).clamp(0.0, 1.0) } }

  pub fn popup(&self) -> Option<(&'static str, Color, f32)> {
    let popup = self.popup.as_ref()?;
    if popup.judgement && !self.appearance.show_hit_names {
      return None;
    }
    Some((popup.text, popup.color, (popup.timer / 0.55).clamp(0.0, 1.0)))
  }

  fn any_key_held(&self) -> bool { !self.held_keys.is_empty() }

  /// Replays the exact hit feedback of a perfect judgement without scoring, so
  /// the appearance page exercises the gameplay effect, popup and sound paths.
  pub fn preview_hit(&mut self, lane: usize) {
    if lane >= self.lanes.len() {
      return;
    }
    self.popup = Some(Popup { text: Judgement::Perfect.label(), color: Judgement::Perfect.color(), timer: 0.55, judgement: true });
    self.effects.push((lane, Judgement::Perfect.color()));
    self.sounds_pending += 1;
  }

  /// Key bound to a preview lane, for turning real key presses into test hits.
  pub fn preview_lane_key(&self, lane: usize) -> Option<KeyCode> { self.lanes.get(lane).map(|lane| lane.key) }

  pub fn preview_lane_count(&self) -> usize { self.lanes.len() }

  /// Lights or dims a lane receptor while a key is held, exactly like gameplay.
  pub fn preview_pressed(&mut self, lane: usize, pressed: bool) {
    if let Some(lane) = self.lanes.get_mut(lane) {
      lane.pressed = pressed;
    }
  }

  /// Drops in-flight hit effects, e.g. when the appearance page closes.
  pub fn clear_effects(&mut self) { self.effects.clear(); }
}

/// Starts the post-pause countdown instead of resuming immediately.
///
/// The pre-song intro countdown is already a grace period with nothing to
/// prepare for, so resuming during it continues that countdown instead of
/// stacking a second one in front of it.
pub fn begin_resume(game: &mut Gameplay, audio: &AudioEngine) {
  if game.finished {
    return;
  }
  game.paused = false;
  if !game.started {
    game.resuming = false;
    game.resume_countdown = 0.0;
    return;
  }
  game.resuming = true;
  game.resume_countdown = RESUME_COUNTDOWN;
  audio.pause();
}

/// Freezes the clock, drops every held key and pauses the song. Shared by the
/// Esc key and the automatic background pause.
fn pause_game(game: &mut Gameplay, audio: &AudioEngine) {
  game.paused = true;
  game.resuming = false;
  game.resume_countdown = 0.0;
  game.held_keys.clear();
  game.fit_refs.clear();
  game.recent_presses.clear();
  for lane in &mut game.lanes {
    lane.pressed = false;
  }
  audio.pause();
}

/// Keeps the clock and the main song paused whenever the pause screen or the
/// pause-opened settings panel is visible, even if another system accidentally
/// cleared the flag.
pub fn enforce_pause(settings: Res<SettingsPanel>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>) {
  if game.paused || (settings.open && settings.from_pause) {
    game.paused = true;
    game.resuming = false;
    game.resume_countdown = 0.0;
    audio.pause();
  }
}

/// Pauses a running song when the window goes to the background. This is
/// controlled by the separate "后台暂停" option: rendering is suspended in the
/// background either way, but with the option off the clock and audio keep
/// advancing so the run is not interrupted. The pause is decided on the
/// focus-return frame as well: that frame is not presented, and a song paused
/// there must already be paused on every frame the player sees.
pub fn pause_in_background(background: Res<BackgroundState>, data: Res<AppData>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>) {
  if (!background.inactive && !background.catching_up()) || !data.params.background_pause || game.preview || game.finished || game.paused {
    return;
  }
  pause_game(&mut game, &audio);
}

/// Re-enters the gameplay state to replay the same chart after a judgement
/// below the configured restart threshold. Recording a result is skipped on
/// purpose: the interrupted run never reached the end.
pub fn restart_failed_run(mut game: ResMut<Gameplay>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>) {
  if !game.restart_pending {
    return;
  }
  game.restart_pending = false;
  game.finished = true;
  audio.stop();
  next.set(Screen::Game);
}

/// Advances the resume countdown, refreshing key state once it finishes.
pub fn update_resume(time: Res<Time>, keys: Res<ButtonInput<KeyCode>>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>) {
  if !game.resuming {
    return;
  }
  game.resume_countdown -= time.delta_secs();
  if game.resume_countdown > 0.0 {
    return;
  }
  game.resume_countdown = 0.0;
  game.resuming = false;
  game.held_keys = keys.get_pressed().copied().collect();
  game.fit_refs.clear();
  game.recent_presses.clear();
  for lane in &mut game.lanes {
    lane.pressed = keys.pressed(lane.key);
  }
  if !game.paused {
    audio.resume();
  }
}

#[derive(Component)]
pub struct GameEntity;

#[derive(Component)]
pub struct NoteVisual {
  index: usize,
  base_color: Color,
}

#[derive(Component, Clone, Copy)]
pub struct HoldPart {
  index: usize,
  tail: bool,
  base_color: Color,
}

#[derive(Component)]
pub struct LaneReceptor(usize);

#[derive(Component)]
pub struct LaneBackground(usize);

/// Full-screen tinted layer drawn above the background / video but below the
/// playfield. Its alpha is the "底色叠加" option.
#[derive(Component)]
pub struct Backdrop;

#[derive(Component)]
pub struct Effect {
  life: f32,
  max: f32,
  color: Color,
  ring: bool,
}

#[derive(Component)]
pub struct HudScore;
#[derive(Component)]
pub struct HudAccuracy;
#[derive(Component)]
pub struct HudCombo;
#[derive(Component)]
pub struct HudCountdown;
#[derive(Component)]
pub struct HudProgress;
#[derive(Component)]
pub struct HudFps;

/// Shadow copy of a HUD text entity. Spawned separately and placed slightly
/// behind the parent so it cannot paint over the glyphs.
#[derive(Component)]
pub struct HudShadow(Entity);

pub fn setup_game(mut commands: Commands, data: Res<AppData>, preview: Res<PreviewPanel>, screen: Res<ScreenInfo>, textures: Res<Textures>, font: Res<UiFont>, mut images: ResMut<Assets<Image>>, mut video: NonSendMut<VideoState>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>) {
  let (Some(media), Some(chart)) = (data.media.as_ref(), data.chart.as_ref()) else {
    next.set(Screen::Menu);
    return;
  };
  if chart.notes.is_empty() {
    next.set(Screen::Menu);
    return;
  }
  let lane_count = chart.lane_count.clamp(1, 8);
  let lanes: Vec<Lane> = (0..lane_count).map(|index| Lane { x: (index as f32 - (lane_count as f32 - 1.0) * 0.5) * LANE_SPACING, key: data.appearance.lane_key(index, lane_count), pressed: false, last_press: f32::NEG_INFINITY }).collect();
  let params = &data.params;
  let duration = media.duration();
  let output_volume = params.output_volume(if params.auto_volume { media.balance_gain } else { 1.0 });
  commands.insert_resource(Gameplay {
    appearance: data.appearance.clone(),
    time: -COUNTDOWN,
    duration,
    speed: params.effective_note_speed(),
    note_size: params.note_size_scale(),
    rate: params.playback_rate(),
    hit_offset: params.hit_offset(),
    windows: params.windows(),
    paused: false,
    started: false,
    clock_live: false,
    clock_lead: 0.0,
    finished: false,
    audio_ok: false,
    preview: preview.open && !preview.from_pause,
    autoplay: params.autoplay || (preview.open && !preview.from_pause),
    hit_sound: params.hit_sound,
    restart_threshold: params.restart_threshold,
    restart_pending: false,
    hit_volume: (params.playback_volume() * 0.45).clamp(0.0, 1.0),
    output_volume,
    title: media.info.title.clone(),
    difficulty: params.difficulty,
    key_mode: params.key_mode,
    resuming: false,
    resume_countdown: 0.0,
    notes: chart.notes.iter().map(|note| RuntimeNote { note: *note, state: NoteState::Pending }).collect(),
    lanes,
    lanes_per_channel: chart.lanes_per_channel.max(1),
    stats: Stats::default(),
    popup: None,
    effects: Vec::new(),
    sounds_pending: 0,
    capture_sent: false,
    exit_timer: None,
    held_keys: Vec::new(),
    fit_refs: Vec::new(),
    recent_presses: Vec::new(),
  });

  spawn_arena(&mut commands, &textures, &font, lane_count, &data.appearance);
  spawn_notes(&mut commands, &textures, chart, &data.appearance, params.effective_note_speed(), params.note_size_scale());
  spawn_hud(&mut commands, &font);
  if media.info.has_video && !params.disable_video {
    let max_edge = data.appearance.video_resolution.max_edge(screen.max_edge);
    video.start(&mut commands, &mut images, &media.info.path, media.info.width, media.info.height, max_edge);
  }
  audio.prepare_rate(&media.stereo, params.playback_rate());
}

pub fn cleanup_game(mut commands: Commands, entities: Query<Entity, With<GameEntity>>, mut video: NonSendMut<VideoState>, mut audio: NonSendMut<AudioEngine>) {
  audio.stop();
  video.stop(&mut commands);
  for entity in &entities {
    commands.entity(entity).despawn();
  }
  commands.remove_resource::<Gameplay>();
}

fn spawn_arena(commands: &mut Commands, textures: &Textures, font: &UiFont, lane_count: usize, appearance: &Appearance) {
  let total_width = (lane_count as f32 - 1.0) * LANE_SPACING + LANE_WIDTH;
  // Drawn above the default image, custom background and video (video sits at
  // z -700) so the overlay also tints video backgrounds.
  commands.spawn((Sprite::from_color(appearance.backdrop_color_bevy().with_alpha(appearance.backdrop_alpha.clamp(0.0, 1.0)), Vec2::splat(10_000.0)), Transform::from_xyz(0.0, 0.0, -650.0), Backdrop, GameEntity));
  for lane in 0..lane_count {
    let x = lane_x(lane, lane_count);
    let background = appearance.lane_color_bevy(lane, lane_count);
    let notes = appearance.note_color_bevy_for(lane, lane_count, crate::chart::NoteKind::Hit);
    let keys = appearance.key_color_bevy(lane, lane_count);
    commands.spawn((Sprite::from_color(background.with_alpha(appearance.lane_alpha.clamp(0.0, 1.0)), lane_background_size(appearance.lane_style)), Transform::from_xyz(x, 14.0, -80.0), LaneBackground(lane), GameEntity));
    commands.spawn((Sprite { image: textures.hit.clone(), custom_size: Some(Vec2::splat(74.0)), color: notes.with_alpha(0.14), ..default() }, Transform::from_xyz(x, JUDGE_Y, 3.0), LaneReceptor(lane), GameEntity));
    text_hud(commands, font, LaneKeyLabel(lane), appearance.lane_key_label(lane, lane_count), 20.0, x, JUDGE_Y - 62.0, keys.with_alpha(0.65), Anchor::CENTER);
    commands.spawn((Sprite::from_color(background.with_alpha(0.12), Vec2::new(LANE_WIDTH - 30.0, 1.0)), Transform::from_xyz(x, JUDGE_Y + 5.0, 4.0), GameEntity));
  }
  commands.spawn((Sprite::from_color(Color::srgba(0.55, 0.9, 1.0, 0.55), Vec2::new(total_width + 82.0, 3.0)), Transform::from_xyz(0.0, JUDGE_Y, 5.0), GameEntity));
}

fn lane_background_size(style: LaneStyle) -> Vec2 {
  match style {
  LaneStyle::Bar => Vec2::new(LANE_WIDTH - 6.0, 638.0),
  LaneStyle::Line => Vec2::new(3.0, 638.0),
  }
}

fn spawn_notes(commands: &mut Commands, textures: &Textures, chart: &Chart, appearance: &Appearance, speed: f32, size_scale: f32) {
  let size = NOTE_SIZE * size_scale;
  let lane_count = chart.lane_count.clamp(1, 8);
  for (index, note) in chart.notes.iter().enumerate() {
    let x = lane_x(note.lane, lane_count);
    let color = appearance.note_color_bevy_for(note.lane, lane_count, note.kind);
    let y = JUDGE_Y + (note.time + COUNTDOWN) * speed;
    let image = match note.kind {
    Pass => textures.pass.clone(),
    Hit => textures.hit.clone(),
    Hold => textures.cap.clone(),
    };
    let sprite_size = if note.kind == Pass { size * PASS_INK_SCALE } else { size };
    let base_color = color.with_alpha(0.95);
    let mut entity = commands.spawn((Sprite { image, custom_size: Some(Vec2::splat(sprite_size)), color: base_color, ..default() }, Transform::from_xyz(x, y, 1.0), NoteVisual { index, base_color }, GameEntity));
    if note.kind == Hold {
      let length = (note.duration * speed).max(20.0);
      entity.with_children(|parent| {
        parent.spawn((Sprite::from_color(color.with_alpha(0.38), Vec2::new(30.0 * size_scale, length)), Transform::from_xyz(0.0, length * 0.5, -0.2), HoldPart { index, tail: false, base_color: color.with_alpha(0.38) }));
        parent.spawn((Sprite { image: textures.cap.clone(), custom_size: Some(Vec2::splat(size)), color: color.with_alpha(0.9), ..default() }, Transform::from_xyz(0.0, length, 0.1), HoldPart { index, tail: true, base_color: color.with_alpha(0.9) }));
      });
    }
  }
}

fn spawn_hud(commands: &mut Commands, font: &UiFont) {
  text_hud(commands, font, HudScore, "SCORE 0000000", 22.0, -600.0, 340.0, Color::srgb(0.96, 0.94, 0.86), Anchor::CENTER_LEFT);
  text_hud(commands, font, HudAccuracy, "100.00%", 16.0, -600.0, 312.0, Color::srgb(0.7, 0.82, 0.95), Anchor::CENTER_LEFT);
  text_hud(commands, font, HudCombo, "", 58.0, -600.0, 40.0, Color::WHITE, Anchor::CENTER_LEFT);
  text_hud(commands, font, ComboLabel, "COMBO", 14.0, -600.0, 2.0, Color::srgba(0.7, 0.8, 0.95, 0.55), Anchor::CENTER_LEFT);
  text_hud(commands, font, HudCountdown, "", 84.0, 0.0, 30.0, Color::srgba(0.85, 0.95, 1.0, 0.9), Anchor::CENTER);
  text_hud(commands, font, HudProgress, "0.0s", 14.0, 600.0, -360.0, Color::srgba(0.6, 0.68, 0.82, 0.7), Anchor::CENTER_RIGHT);
  text_hud(commands, font, HudFps, "60 FPS", 12.5, 600.0, -338.0, Color::srgba(0.6, 0.68, 0.82, 0.65), Anchor::CENTER_RIGHT);
}

#[derive(Component)]
struct ComboLabel;
#[derive(Component)]
pub struct LaneKeyLabel(usize);

fn text_hud<M: Component>(commands: &mut Commands, font: &UiFont, marker: M, content: impl Into<String>, size: f32, x: f32, y: f32, color: Color, anchor: Anchor) {
  let content = content.into();
  let mut entity = commands.spawn((Text2d::new(content.clone()), TextFont { font: font.stack.clone(), font_size: FontSize::Px(size), ..default() }, TextColor(color), anchor, TextLayout::new(Justify::Center, LineBreak::NoWrap), Transform::from_xyz(x, y, 20.0), marker, GameEntity));
  // Both contrast options stay alive and are faded in by `update_hud`, so the
  // appearance page can switch text contrast without rebuilding the HUD.
  let parent = entity.id();
  entity.with_children(|parent_commands| {
    // A child text sprite at a lower z is guaranteed to stay behind the
    // glyphs, unlike the built-in Text2dShadow which can sort on top.
    parent_commands.spawn((Text2d::new(content), TextFont { font: font.stack.clone(), font_size: FontSize::Px(size), ..default() }, TextColor(Color::srgba(0.0, 0.0, 0.0, 0.0)), anchor, TextLayout::new(Justify::Center, LineBreak::NoWrap), Transform::from_xyz(size * 0.05, -size * 0.05, -0.5), HudShadow(parent)));
  });
  entity.insert(TextBackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.0)));
}

/// True while [`advance_clock`] moves the song clock. Everything tied to the
/// song time — notes, judgements and video — must follow this instead of the
/// raw `paused` flag, so none of it keeps moving through the intro countdown
/// (the clock is negative there), the post-pause countdown or the results.
pub fn clock_running(game: &Gameplay) -> bool { !game.paused && !game.resuming && !game.finished }

pub fn advance_clock(time: Res<Time>, mut game: ResMut<Gameplay>, data: Res<AppData>, mut audio: NonSendMut<AudioEngine>, background: Res<BackgroundState>) {
  if !clock_running(&game) {
    return;
  }
  // The background tick is 10 Hz; allow the clock to absorb a whole background
  // frame so chart progression stays tied to wall time even without audio.
  let max_step = if background.inactive { 0.2 } else { 0.05 };
  let dt = time.delta_secs().min(max_step);
  if !game.started {
    game.time += dt;
    if game.time >= 0.0 {
      game.time = 0.0;
      if !audio.poll_stretch() {
        game.popup = Some(Popup { text: "正在准备倍速音频…", color: Judgement::Good.color(), timer: 0.25, judgement: false });
        return;
      }
      game.started = true;
      if let Some(media) = &data.media {
        let balance = if data.params.auto_volume { media.balance_gain } else { 1.0 };
        let volume = data.params.output_volume(balance);
        game.audio_ok = audio.start_ready(&media.stereo, game.rate, volume);
        game.output_volume = volume;
      }
      game.clock_live = !game.audio_ok || audio.output_started();
      if game.clock_live {
        game.clock_lead = audio.position().unwrap_or(0.0);
      }
      if !game.audio_ok {
        game.popup = Some(Popup { text: "没有可用的音频输出", color: Judgement::Miss.color(), timer: 2.0, judgement: false });
      }
    }
    return;
  }
  // Wait for the output device to accept the first buffer: starting the clock
  // at `play()` would make notes arrive one device-buffer early.
  if !game.clock_live {
    if game.audio_ok && !audio.output_started() {
      return;
    }
    game.clock_live = true;
    game.clock_lead = audio.position().unwrap_or(0.0);
  }
  if game.audio_ok {
    if audio.finished() {
      // Once the sample buffer is exhausted the reported position stops
      // moving; keep the clock running so the results screen still arrives.
      game.time += dt * game.rate;
    } else if let Some(position) = audio.position() {
      // Advance on wall time so notes scroll smoothly between the device's
      // buffer-sized position updates, but never fall behind audible audio.
      let audio_position = (position - game.clock_lead).max(0.0);
      game.time = (game.time + dt * game.rate).max(audio_position);
    } else {
      game.time += dt * game.rate;
    }
  } else {
    game.time += dt * game.rate;
  }
}

/// Development controls for the pause screen, so it can be exercised headlessly:
/// `--pause-at` pauses at a song second and `--resume-after` resumes that many
/// wall seconds later. Both go through the same paths as Esc and the continue
/// button, including the resume countdown.
pub fn dev_pause_controls(time: Res<Time>, options: Res<StartOptions>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>, mut state: Local<DevPause>) {
  if let Some(at) = options.pause_at
    && !state.paused_once
    && clock_running(&game)
    && game.time >= at
  {
    state.paused_once = true;
    state.elapsed = 0.0;
    pause_game(&mut game, &audio);
    return;
  }
  if !game.paused {
    return;
  }
  let Some(after) = options.resume_after else { return };
  state.elapsed += time.delta_secs();
  if state.elapsed >= after {
    state.elapsed = 0.0;
    begin_resume(&mut game, &audio);
  }
}

/// State for [`dev_pause_controls`]; public only because it appears in the
/// system's signature.
#[derive(Default)]
pub struct DevPause {
  paused_once: bool,
  elapsed: f32,
}

pub fn handle_keys(keys: Res<ButtonInput<KeyCode>>, mut game: ResMut<Gameplay>, audio: NonSendMut<AudioEngine>, settings: Res<SettingsPanel>, preview: Res<PreviewPanel>) {
  if settings.open || preview.open || game.preview {
    return;
  }
  if keys.just_pressed(KeyCode::Escape) {
    if game.finished {
      return;
    }
    if game.resuming {
      game.resuming = false;
      game.resume_countdown = 0.0;
      game.paused = true;
      audio.pause();
      return;
    }
    if game.paused {
      begin_resume(&mut game, &audio);
      return;
    }
    pause_game(&mut game, &audio);
    return;
  }
  if game.paused || game.resuming || game.finished {
    return;
  }

  let now = game.time;
  for &key in keys.get_just_pressed() {
    if !game.held_keys.contains(&key) {
      game.held_keys.push(key);
    }
    game.recent_presses.push((key, now));
  }
  for &key in keys.get_just_released() {
    game.held_keys.retain(|held| *held != key);
    game.fit_refs.retain(|&(held, _)| held != key);
  }
  game.recent_presses.retain(|&(_, press_time)| now - press_time <= 1.0);
  for index in 0..game.lanes.len() {
    let key = game.lanes[index].key;
    game.lanes[index].pressed = keys.pressed(key);
    if keys.just_pressed(key) {
      // Pass notes may be hit by a press inside their window, so remember it
      // for both the judging and the warm-up paths.
      game.lanes[index].last_press = game.time;
    }
  }

  let judging = game.started && !game.autoplay;
  if !judging {
    // Before the song starts (and during autoplay) presses still light a
    // receptor and pop a small flash so the player can verify the layout.
    for &key in keys.get_just_pressed() {
      let lane = feedback_lane(&game, key);
      game.effects.push((lane, Judgement::Perfect.color()));
      game.sounds_pending += 1;
    }
    return;
  }

  for &key in keys.get_just_released() {
    release_key(&mut game, key);
  }

  match game.key_mode {
  Strict =>
    for index in 0..game.lanes.len() {
      let key = game.lanes[index].key;
      if keys.just_pressed(key) {
        press_lane(&mut game, index, key);
      }
    },
  Fit => {
    let mut pressed: Vec<KeyCode> = keys.get_just_pressed().copied().collect();
    pressed.sort_by_key(|&key| input::key_column(key));
    for key in pressed {
      press_fit(&mut game, key);
    }
  }
  Loose =>
    for &key in keys.get_just_pressed() {
      press_loose(&mut game, key);
    },
  Free =>
    for &key in keys.get_just_pressed() {
      press_free(&mut game, key);
    },
  }
}

/// Clock used for judgement decisions. The hit offset shifts this clock in
/// real time, so players can compensate for audio that is heard late.
fn judge_time(game: &Gameplay) -> f32 { game.time - game.hit_offset * game.rate }

/// Nearest lane used only for the warm-up receptor flash in non-strict modes.
fn feedback_lane(game: &Gameplay, key: KeyCode) -> usize {
  if game.lanes.is_empty() {
    return 0;
  }
  if game.key_mode == Strict {
    return game.lanes.iter().position(|lane| lane.key == key).unwrap_or(0);
  }
  let column = input::key_column(key);
  game.lanes.iter().enumerate().min_by_key(|(_, lane)| (input::key_column(lane.key) - column).abs()).map_or(0, |(index, _)| index)
}

/// Best judgeable non-pass note accepted by `allowed`, preferring the highest
/// judgement and then the smallest timing error.
fn best_note(game: &Gameplay, allowed: impl Fn(usize) -> bool) -> Option<(usize, Judgement)> {
  let mut best: Option<(usize, Judgement, f32)> = None;
  for (index, runtime) in game.notes.iter().enumerate() {
    if runtime.state != NoteState::Pending || runtime.note.kind == Pass || !allowed(runtime.note.lane) {
      continue;
    }
    let error = (game.time - runtime.note.time) / game.rate - game.hit_offset;
    let absolute = error.abs();
    let quality = judge_window(absolute, &game.windows);
    if quality == Judgement::Miss {
      continue;
    }
    let better = match best {
    None => true,
    Some((best_index, current, current_error)) => {
      if quality.points() != current.points() {
        quality.points() > current.points()
      } else if (absolute - current_error).abs() > 1e-6 {
        absolute < current_error
      } else {
        // Simultaneous notes: the leftmost key of a Fit chord must take the
        // leftmost lane, regardless of note insertion order.
        runtime.note.lane < game.notes[best_index].note.lane
      }
    }
    };
    if better {
      best = Some((index, quality, absolute));
    }
  }
  best.map(|(index, quality, _)| (index, quality))
}

fn start_note(game: &mut Gameplay, index: usize, quality: Judgement, key: Option<KeyCode>) {
  let note = game.notes[index].note;
  game.stats.add_offset((game.time - note.time) / game.rate - game.hit_offset);
  match note.kind {
  Hit => award_note(game, index, quality),
  Hold => {
    game.notes[index].state = NoteState::Hold { quality, auto: false, key };
    // A hold's starting judgement already counts: restart now instead of
    // waiting for the tail to be released.
    check_restart_threshold(game, quality);
  }
  Pass => {}
  }
}

/// Strict mode: only the key bound to the note's lane can start it.
fn press_lane(game: &mut Gameplay, lane: usize, key: KeyCode) {
  let Some((index, quality)) = best_note(game, |note_lane| note_lane == lane) else { return };
  start_note(game, index, quality, Some(key));
}

/// Fit mode: any key works, but held keys must keep the lanes' left-to-right order.
fn press_fit(game: &mut Gameplay, key: KeyCode) {
  let Some((index, quality)) = best_note(game, |lane| fit_order_ok(&game.fit_refs, key, lane)) else { return };
  let lane = game.notes[index].note.lane;
  game.fit_refs.retain(|&(held, _)| held != key);
  game.fit_refs.push((key, lane));
  start_note(game, index, quality, Some(key));
}

fn fit_order_ok(refs: &[(KeyCode, usize)], key: KeyCode, lane: usize) -> bool {
  let column = input::key_column(key);
  refs.iter().filter(|(held, _)| *held != key).all(|&(held, held_lane)| {
    let held_column = input::key_column(held);
    if column < held_column {
      lane < held_lane
    } else if column > held_column {
      lane > held_lane
    } else {
      true
    }
  })
}

/// Loose mode: any key hits the best note in any lane, one note per press.
fn press_loose(game: &mut Gameplay, key: KeyCode) {
  let Some((index, quality)) = best_note(game, |_| true) else { return };
  start_note(game, index, quality, Some(key));
}

/// Free mode: one press starts every judgeable hit and hold across all lanes.
fn press_free(game: &mut Gameplay, _key: KeyCode) {
  let mut targets = Vec::new();
  for (index, runtime) in game.notes.iter().enumerate() {
    if runtime.state != NoteState::Pending || runtime.note.kind == Pass {
      continue;
    }
    let error = (game.time - runtime.note.time) / game.rate - game.hit_offset;
    let quality = judge_window(error.abs(), &game.windows);
    if quality != Judgement::Miss {
      targets.push((index, quality));
    }
  }
  for (index, quality) in targets {
    start_note(game, index, quality, None);
  }
}

fn release_key(game: &mut Gameplay, key: KeyCode) {
  for index in 0..game.notes.len() {
    let note = game.notes[index].note;
    if let NoteState::Hold { quality, auto: false, key: Some(held) } = game.notes[index].state
      && held == key
    {
      if judge_time(game) >= note.end() - 0.03 {
        award_note(game, index, quality);
      } else {
        break_hold(game, index);
      }
      return;
    }
  }
}

pub fn judge_autoplay(mut game: ResMut<Gameplay>) {
  if !game.autoplay || game.paused || game.resuming || !game.started || game.finished {
    return;
  }
  for index in 0..game.notes.len() {
    let note = game.notes[index].note;
    match game.notes[index].state {
    NoteState::Pending if game.time >= note.time => match note.kind {
    Hit => award_note(&mut game, index, Judgement::Perfect),
    Hold => game.notes[index].state = NoteState::Hold { quality: Judgement::Perfect, auto: true, key: None },
    Pass => {}
    },
    NoteState::Hold { auto: true, .. } if game.time >= note.end() => award_note(&mut game, index, Judgement::Perfect),
    _ => {}
    }
  }
}

enum Resolution {
  Miss,
  Break,
  Award(Judgement),
}

pub fn resolve_notes(mut game: ResMut<Gameplay>) {
  if game.paused || game.resuming || game.finished || !game.started || game.preview {
    return;
  }
  let mut actions = Vec::new();
  let judge_time = judge_time(&game);
  let mut pass_credits = pass_sources(&game, judge_time);
  for index in 0..game.notes.len() {
    let note = game.notes[index].note;
    let lane_pressed = game.lanes.get(note.lane).is_some_and(|lane| lane.pressed);
    match game.notes[index].state {
    NoteState::Pending if note.kind == Pass && judge_time >= note.time => {
      game.notes[index].state = NoteState::Pass { started: game.time, hit: false };
      if pass_ready(&game, note.lane, lane_pressed, judge_time, &mut pass_credits) {
        hit_pass(&mut game, index);
      }
    }
    NoteState::Pending if note.kind != Pass && judge_time - note.time > game.windows.normal * game.rate => actions.push((index, Resolution::Miss)),
    NoteState::Hold { auto: false, key, .. } if judge_time < note.end() && !hold_sustained(&game, key) && game.time > note.time + 0.02 => actions.push((index, Resolution::Break)),
    NoteState::Hold { quality, auto: false, .. } if judge_time >= note.end() => actions.push((index, Resolution::Award(quality))),
    NoteState::Pass { started, hit: false } if game.time - started > PASS_FADE => actions.push((index, Resolution::Miss)),
    NoteState::Pass { started, hit: false } if pass_ready(&game, note.lane, lane_pressed, judge_time, &mut pass_credits) => {
      game.notes[index].state = NoteState::Pass { started, hit: false };
      hit_pass(&mut game, index);
    }
    NoteState::Pass { started, hit: true } if game.time - started > PASS_FADE => game.notes[index].state = NoteState::Done,
    _ => {}
    }
  }
  for (index, resolution) in actions {
    match resolution {
    Resolution::Miss => miss_note(&mut game, index),
    Resolution::Break => break_hold(&mut game, index),
    Resolution::Award(quality) => award_note(&mut game, index, quality),
    }
  }
}

/// Number of key sources available for pass notes. Strict mode uses the bound
/// key of each lane instead. Free mode has an unlimited pool as soon as any key
/// is held or was recently pressed.
fn pass_sources(game: &Gameplay, judge_time: f32) -> usize {
  match game.key_mode {
  Strict => 0,
  Free => {
    let recent = game.recent_presses.iter().any(|&(_, press_time)| judge_time - press_time <= game.windows.normal * game.rate);
    if game.any_key_held() || recent { usize::MAX } else { 0 }
  }
  Fit | Loose => {
    let recent = game.recent_presses.iter().filter(|&&(key, press_time)| !game.held_keys.contains(&key) && judge_time - press_time <= game.windows.normal * game.rate).count();
    game.held_keys.len() + recent
  }
  }
}

fn pass_ready(game: &Gameplay, lane: usize, lane_pressed: bool, judge_time: f32, credits: &mut usize) -> bool {
  if game.autoplay {
    return true;
  }
  match game.key_mode {
  Strict => {
    let recent = judge_time - game.lanes[lane].last_press <= game.windows.normal * game.rate;
    lane_pressed || recent
  }
  Free => *credits > 0,
  Fit | Loose => {
    if *credits == 0 {
      return false;
    }
    *credits -= 1;
    true
  }
  }
}

fn hold_sustained(game: &Gameplay, key: Option<KeyCode>) -> bool {
  match game.key_mode {
  Free => game.any_key_held(),
  _ => key.is_some_and(|key| game.held_keys.contains(&key)),
  }
}

/// A hold released early dims and keeps drifting instead of vanishing; it still
/// counts as a miss, exactly like before.
fn break_hold(game: &mut Gameplay, index: usize) {
  if game.notes[index].state == NoteState::Done {
    return;
  }
  let lane = game.notes[index].note.lane;
  game.stats.add(Judgement::Miss);
  game.notes[index].state = NoteState::Broken { started: game.time };
  game.popup = Some(Popup { text: "错过", color: Judgement::Miss.color(), timer: 0.55, judgement: true });
  game.effects.push((lane, Judgement::Miss.color()));
  check_restart_threshold(game, Judgement::Miss);
}

/// Removes broken hold visuals after their dim-down fade completes.
pub fn expire_broken(mut game: ResMut<Gameplay>) {
  let now = game.time;
  for runtime in &mut game.notes {
    if let NoteState::Broken { started } = runtime.state
      && now - started > 1.0
    {
      runtime.state = NoteState::Done;
    }
  }
}

fn hit_pass(game: &mut Gameplay, index: usize) {
  let NoteState::Pass { started, hit: false } = game.notes[index].state else { return };
  game.stats.add(Judgement::Perfect);
  game.notes[index].state = NoteState::Pass { started, hit: true };
  game.popup = Some(Popup { text: Judgement::Perfect.label(), color: Judgement::Perfect.color(), timer: 0.55, judgement: true });
  game.effects.push((game.notes[index].note.lane, Judgement::Perfect.color()));
  game.sounds_pending += 1;
  check_restart_threshold(game, Judgement::Perfect);
}

fn award_note(game: &mut Gameplay, index: usize, judgement: Judgement) {
  if game.notes[index].state == NoteState::Done {
    return;
  }
  let lane = game.notes[index].note.lane;
  game.stats.add(judgement);
  game.notes[index].state = NoteState::Done;
  game.popup = Some(Popup { text: judgement.label(), color: judgement.color(), timer: 0.55, judgement: true });
  game.effects.push((lane, judgement.color()));
  if judgement != Judgement::Miss {
    game.sounds_pending += 1;
  }
  check_restart_threshold(game, judgement);
}

/// Plays queued hit clicks, capped so a dense chord cannot stack dozens of
/// players in a single frame.
pub fn play_hit_sounds(mut game: ResMut<Gameplay>, audio: NonSendMut<AudioEngine>, background: Res<BackgroundState>) {
  if background.inactive {
    game.sounds_pending = 0;
    return;
  }
  let count = game.sounds_pending.min(4);
  game.sounds_pending = game.sounds_pending.saturating_sub(count);
  if count == 0 || !game.hit_sound {
    return;
  }
  for _ in 0..count {
    audio.play_hit(game.hit_volume);
  }
}

/// Requests a restart when the freshly recorded judgement falls below the
/// configured threshold. Autoplay and the appearance preview never restart.
fn check_restart_threshold(game: &mut Gameplay, judgement: Judgement) {
  if game.restart_pending || game.finished || game.paused || game.resuming || !game.started || game.autoplay || game.preview {
    return;
  }
  if game.restart_threshold.failed(judgement.points()) {
    game.restart_pending = true;
    game.finished = true;
  }
}

fn miss_note(game: &mut Gameplay, index: usize) {
  if game.notes[index].state == NoteState::Done {
    return;
  }
  let lane = game.notes[index].note.lane;
  game.stats.add(Judgement::Miss);
  game.notes[index].state = NoteState::Done;
  game.popup = Some(Popup { text: "错过", color: Judgement::Miss.color(), timer: 0.55, judgement: true });
  game.effects.push((lane, Judgement::Miss.color()));
  check_restart_threshold(game, Judgement::Miss);
}

fn judge_window(dt: f32, windows: &Windows) -> Judgement {
  if dt <= windows.perfect {
    Judgement::Perfect
  } else if dt <= windows.good {
    Judgement::Good
  } else if dt <= windows.normal {
    Judgement::Normal
  } else {
    Judgement::Miss
  }
}

pub fn spawn_effects(mut commands: Commands, mut game: ResMut<Gameplay>, textures: Res<Textures>, background: Res<BackgroundState>) {
  // Nothing is visible in the background, so drop queued feedback instead of
  // spawning sprites that would otherwise burst onto the screen on return.
  if background.inactive {
    game.effects.clear();
    game.popup = None;
    return;
  }
  let style = game.appearance.effect_style;
  let lane_count = game.lanes.len();
  let lane_x: [f32; 8] = std::array::from_fn(|lane| game.lanes.get(lane).map_or(0.0, |lane| lane.x));
  for (lane, color) in game.effects.drain(..) {
    if lane >= lane_count || style == HitEffect::Off {
      continue;
    }
    let ring = style == HitEffect::Ring;
    let (image, size, alpha, life) = if ring { (textures.ring.clone(), 96.0, 0.9, 0.42) } else { (textures.glow.clone(), 130.0, 0.75, 0.34) };
    commands.spawn((Sprite { image, custom_size: Some(Vec2::splat(size)), color: color.with_alpha(alpha), ..default() }, Transform::from_xyz(lane_x[lane], JUDGE_Y, 6.0), Effect { life, max: life, color, ring }, GameEntity));
  }
}

pub fn update_effects(time: Res<Time>, game: Res<Gameplay>, mut commands: Commands, mut effects: Query<(Entity, &mut Effect, &mut Sprite, &mut Transform)>) {
  // Preview effects keep animating over the frozen pause frame; gameplay
  // effects still hold still while paused or resuming.
  if (game.paused || game.resuming) && !game.preview {
    return;
  }
  for (entity, mut effect, mut sprite, mut transform) in &mut effects {
    effect.life -= time.delta_secs();
    if effect.life <= 0.0 {
      commands.entity(entity).despawn();
      continue;
    }
    let t = effect.life / effect.max;
    if effect.ring {
      sprite.color = effect.color.with_alpha(0.85 * t);
      transform.scale = Vec3::splat(1.0 + (1.0 - t) * 3.1);
    } else {
      sprite.color = effect.color.with_alpha(0.75 * t);
      transform.scale = Vec3::splat(1.0 + (1.0 - t) * 0.9);
    }
  }
}

/// Keeps the hold body between its head and tail, clipped to the visible playfield.
/// The tail keeps moving toward the judgement line after the head is caught.
pub fn update_hold_visuals(game: Res<Gameplay>, mut parts: Query<(&HoldPart, &mut Transform, &mut Sprite, &mut Visibility)>) {
  for (part, mut transform, mut sprite, mut visibility) in &mut parts {
    let Some(runtime) = game.notes.get(part.index) else {
      *visibility = Visibility::Hidden;
      continue;
    };
    if runtime.note.kind != Hold || !matches!(runtime.state, NoteState::Pending | NoteState::Hold { .. } | NoteState::Broken { .. }) {
      *visibility = Visibility::Hidden;
      continue;
    }
    let note = runtime.note;
    let falling = JUDGE_Y + (note.time - game.time) * game.speed;
    let broken = match runtime.state {
    NoteState::Broken { started } => Some((1.0 - ((game.time - started) / 1.0).clamp(0.0, 1.0)) * 0.42),
    _ => None,
    };
    // A broken hold stays where the head was caught and dims in place instead
    // of snapping to the (already far below) falling position.
    let head_y = if broken.is_some() {
      JUDGE_Y
    } else if matches!(runtime.state, NoteState::Hold { .. }) {
      falling.max(JUDGE_Y)
    } else {
      falling
    };
    let tail_y = JUDGE_Y + (note.end() - game.time) * game.speed;
    if part.tail {
      let visible = tail_y >= head_y - 0.5 && tail_y <= PLAYFIELD_TOP;
      *visibility = if visible { Visibility::Visible } else { Visibility::Hidden };
      transform.translation.y = tail_y - head_y;
    } else {
      let top = tail_y.min(PLAYFIELD_TOP);
      let height = (top - head_y).max(0.0);
      *visibility = if height > 1.0 { Visibility::Visible } else { Visibility::Hidden };
      transform.translation.y = height * 0.5;
      sprite.custom_size = Some(Vec2::new(30.0 * game.note_size, height));
    }
    let alpha = part.base_color.alpha() * broken.unwrap_or(1.0);
    sprite.color = part.base_color.with_alpha(alpha);
  }
}

pub fn update_notes(mut commands: Commands, game: Res<Gameplay>, mut notes: Query<(Entity, &NoteVisual, &mut Transform, &mut Sprite), Without<LaneReceptor>>, mut receptors: Query<(&LaneReceptor, &mut Sprite), Without<NoteVisual>>) {
  for (entity, visual, mut transform, mut sprite) in &mut notes {
    let Some(runtime) = game.notes.get(visual.index) else {
      commands.entity(entity).despawn();
      continue;
    };
    if runtime.state == NoteState::Done {
      commands.entity(entity).despawn();
      continue;
    }
    let falling = JUDGE_Y + (runtime.note.time - game.time) * game.speed;
    match runtime.state {
    NoteState::Hold { .. } => transform.translation.y = falling.max(JUDGE_Y),
    NoteState::Pass { started, .. } => {
      let elapsed = (game.time - started).max(0.0);
      transform.translation.y = falling;
      sprite.color = visual.base_color.with_alpha(0.95 * (1.0 - elapsed / PASS_FADE).clamp(0.0, 1.0));
    }
    NoteState::Broken { started } => {
      let elapsed = (game.time - started).clamp(0.0, 1.0);
      transform.translation.y = JUDGE_Y;
      sprite.color = visual.base_color.with_alpha(0.42 * (1.0 - elapsed));
    }
    _ => transform.translation.y = falling,
    }
  }
  let lane_count = game.lanes.len();
  for (receptor, mut sprite) in &mut receptors {
    let lane = &game.lanes[receptor.0];
    let alpha = if lane.pressed { 0.42 } else { 0.12 };
    sprite.color = game.appearance.note_color_bevy_for(receptor.0, lane_count, crate::chart::NoteKind::Hit).with_alpha(alpha);
  }
}

pub fn update_hud(time: Res<Time>, mut game: ResMut<Gameplay>, fps: Res<FpsCounter>, mut hud: Query<(Entity, &mut Text2d, &mut TextColor, Option<&HudScore>, Option<&HudAccuracy>, Option<&HudCombo>, Option<&HudCountdown>, Option<&HudProgress>, Option<&HudFps>, Option<&LaneKeyLabel>, Option<&mut TextBackgroundColor>), Without<HudShadow>>, mut shadows: Query<(&HudShadow, &mut Text2d, &mut TextColor)>, mut parents: Local<HashMap<Entity, f32>>, mut value: Local<String>) {
  if let Some(popup) = &mut game.popup {
    popup.timer -= time.delta_secs();
    if popup.timer <= 0.0 {
      game.popup = None;
    }
  }
  let intro = game.intro_alpha();
  parents.clear();
  // One scratch string is reused for every HUD field; `Text2d` keeps its own
  // allocation and is only rewritten when the formatted value changes.
  for (entity, mut text, mut color, score, accuracy, combo, countdown, progress, fps_marker, key, background) in &mut hud {
    value.clear();
    if score.is_some() {
      let _ = write!(value, "SCORE {:07}", game.stats.score);
    } else if accuracy.is_some() {
      let _ = write!(value, "{:.2}%", game.stats.accuracy() * 100.0);
    } else if combo.is_some() {
      if game.stats.combo >= 1 {
        let _ = write!(value, "{}", game.stats.combo);
      }
    } else if countdown.is_some() {
      if game.resuming {
        let _ = write!(value, "{}", game.resume_countdown.max(0.0).ceil() as i32);
      } else if game.time < 0.0 {
        let _ = write!(value, "{}", (-game.time).ceil() as i32);
      } else if game.time < 0.55 {
        value.push_str("GO");
      }
    } else if progress.is_some() {
      let _ = write!(value, "{:0.1}s / {:0.1}s   ×{:.2}", game.time.max(0.0), game.duration, game.rate);
    } else if fps_marker.is_some() {
      let _ = write!(value, "{:.0} FPS", fps.smoothed);
      set_hud_alpha(&mut color, if game.appearance.show_fps { 0.65 } else { 0.0 });
    } else if key.is_some() {
      set_hud_alpha(&mut color, if game.appearance.show_key_labels { 0.65 * intro } else { 0.0 });
    }
    set_hud_text(&mut text, &value);
    let alpha = color.0.alpha();
    if let Some(mut background) = background {
      let background_alpha = if game.appearance.text_contrast == TextContrast::Background { game.appearance.text_background_alpha * alpha } else { 0.0 };
      background.0 = background.0.with_alpha(background_alpha);
    }
    parents.insert(entity, alpha);
  }
  for (shadow, mut text, mut color) in &mut shadows {
    let Some(&alpha) = parents.get(&shadow.0) else { continue };
    // The shadow is a child of its HUD label, so the parent's (already
    // formatted) text can be read back instead of cloning it above.
    let Ok(parent) = hud.get(shadow.0) else { continue };
    if text.0 != parent.1.0 {
      text.0.clone_from(&parent.1.0);
    }
    let shadow_alpha = if game.appearance.text_contrast == TextContrast::Shadow { HUD_SHADOW_ALPHA * alpha } else { 0.0 };
    color.0 = Color::srgba(0.0, 0.0, 0.0, shadow_alpha);
  }
}

fn set_hud_text(text: &mut Text2d, value: &str) {
  if text.0 != value {
    text.0.clear();
    text.0.push_str(value);
  }
}

fn set_hud_alpha(color: &mut TextColor, alpha: f32) {
  if (color.0.alpha() - alpha).abs() > 0.004 {
    color.0 = color.0.with_alpha(alpha);
  }
}

pub fn update_video(background: Res<BackgroundState>, screen: Res<ScreenInfo>, mut video: NonSendMut<VideoState>, mut images: ResMut<Assets<Image>>, mut sprites: Query<(&mut Sprite, &mut Visibility), With<crate::video::VideoSprite>>, projections: Query<&Projection, With<Camera2d>>, game: Res<Gameplay>, mut commands: Commands) {
  // The video follows the song clock, which is frozen on the pause screen, the
  // pause-opened settings/preview pages, the post-pause countdown and the
  // results screen. `game.time` alone is negative during the intro countdown
  // and simply stops changing while paused, so the frame target would stay at
  // frame 0 and the video would appear to keep playing from the start; only a
  // running clock may pull or present frames. A backgrounded window also
  // freezes the picture, but the focus-return frame still runs this system
  // because the pause it may have triggered is neither the player's nor the
  // pause screen's: without it a song that runs on in the background keeps
  // presenting stale frames until another system asks for one.
  if !background.inactive && !background.catching_up() {
    return;
  }
  let (song_time, playing) = (game.time, clock_running(&game));
  let area = projections
    .iter()
    .find_map(|projection| match projection {
    Projection::Orthographic(ortho) => Some(ortho.area.size()),
    _ => None,
    })
    .filter(|size| size.x > 1.0 && size.y > 1.0)
    .unwrap_or(Vec2::new(1280.0, 800.0));
  let max_edge = game.appearance.video_resolution.max_edge(screen.max_edge);
  video.update(&mut commands, &mut images, &mut sprites, area, game.appearance.background_fit, max_edge, song_time, playing, background.catching_up());
}

pub fn finish_song(mut game: ResMut<Gameplay>, mut data: ResMut<AppData>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>) {
  if game.finished || game.paused || game.resuming || !game.started || game.preview {
    return;
  }
  let last_note = game.notes.iter().map(|runtime| runtime.note.end()).fold(0.0, f32::max);
  let audio_done = game.audio_ok && audio.finished() && game.time >= last_note + 0.4;
  if game.time < game.duration && !audio_done {
    return;
  }
  let mut unjudged = 0;
  for runtime in &mut game.notes {
    if runtime.state == NoteState::Done {
      continue;
    }
    // Broken holds and already-hit pass notes have their judgement recorded.
    let already_judged = matches!(runtime.state, NoteState::Broken { .. } | NoteState::Pass { hit: true, .. });
    runtime.state = NoteState::Done;
    if !already_judged {
      unjudged += 1;
    }
  }
  game.stats.miss += unjudged;
  game.stats.judged += unjudged;
  game.stats.combo = 0;
  let notes = game.notes.len() as u32;
  let best_score = data.song.best().map(|record| record.score);
  let result = RunResult { title: game.title.clone(), difficulty: game.difficulty, score: game.stats.score, perfect: game.stats.perfect, good: game.stats.good, normal: game.stats.normal, miss: game.stats.miss, max_combo: game.stats.max_combo, notes, accuracy: game.stats.accuracy(), full_combo: game.stats.miss == 0, rate: game.rate, average_offset_ms: game.stats.average_offset_ms(), autoplay: game.autoplay, best_score };
  data.result = Some(result.clone());
  data.result_loop_remaining = if data.params.loop_song { RESULT_LOOP_DELAY } else { 0.0 };
  data.record_result(&result);
  game.finished = true;
  audio.stop();
  next.set(Screen::Result);
}

/// Drives the single-song loop from the regular update schedule instead of the
/// egui result panel. The panel is skipped while the window is in the
/// background, so its timer used to freeze there and autoplay stopped after one
/// song; this system keeps the countdown and automatic restart alive in both
/// foreground and background.
pub fn advance_result_loop(time: Res<Time>, mut data: ResMut<AppData>, mut next: ResMut<NextState<Screen>>) {
  if !data.params.loop_song || data.result.is_none() {
    return;
  }
  data.result_loop_remaining = (data.result_loop_remaining - time.delta_secs()).max(0.0);
  if data.result_loop_remaining > 0.0 {
    return;
  }
  data.result = None;
  data.ensure_chart();
  next.set(Screen::Game);
}

pub fn capture_screenshot(time: Res<Time>, options: Res<StartOptions>, mut game: ResMut<Gameplay>, mut commands: Commands, mut exit: MessageWriter<AppExit>) {
  if let (Some(at), Some(path)) = (options.capture_at, &options.capture_path)
    && !game.capture_sent
    && game.time >= at
  {
    game.capture_sent = true;
    game.exit_timer = Some(1.0);
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
  }
  if let Some(timer) = &mut game.exit_timer {
    *timer -= time.delta_secs();
    if *timer <= 0.0 {
      exit.write(AppExit::Success);
    }
  }
}

/// Applies settings changed while paused (or between games) to the live
/// gameplay copies, note visuals and the main-song volume.
pub fn sync_appearance(data: Res<AppData>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>, mut visuals: ParamSet<(Query<(&mut NoteVisual, &mut Sprite)>, Query<(&mut HoldPart, &mut Sprite)>)>) {
  let lane_count = game.lanes.len();
  game.key_mode = data.params.key_mode;
  game.hit_sound = data.params.hit_sound;
  game.restart_threshold = data.params.restart_threshold;
  game.autoplay = data.params.autoplay || game.preview;
  game.hit_volume = (data.params.playback_volume() * 0.45).clamp(0.0, 1.0);
  game.hit_offset = data.params.hit_offset();
  game.windows = data.params.windows();
  game.speed = data.params.effective_note_speed();
  let previous_size = game.note_size;
  game.note_size = data.params.note_size_scale();
  let balance = if data.params.auto_volume { data.media.as_ref().map_or(1.0, |media| media.balance_gain) } else { 1.0 };
  let volume = data.params.output_volume(balance);
  if (game.output_volume - volume).abs() > 1e-4 {
    game.output_volume = volume;
    audio.set_volume(volume);
  }

  if game.appearance == data.appearance && (game.note_size - previous_size).abs() < 1e-6 {
    return;
  }
  game.appearance = data.appearance.clone();
  for (index, lane) in game.lanes.iter_mut().enumerate() {
    lane.key = data.appearance.lane_key(index, lane_count);
  }
  let size = NOTE_SIZE * game.note_size;
  for (mut visual, mut sprite) in &mut visuals.p0() {
    let Some(runtime) = game.notes.get(visual.index) else { continue };
    let sprite_size = if runtime.note.kind == Pass { size * PASS_INK_SCALE } else { size };
    sprite.custom_size = Some(Vec2::splat(sprite_size));
    let base = game.appearance.note_color_bevy_for(runtime.note.lane, lane_count, runtime.note.kind).with_alpha(0.95);
    visual.base_color = base;
    sprite.color = base;
  }
  for (mut part, mut sprite) in &mut visuals.p1() {
    let Some(runtime) = game.notes.get(part.index) else { continue };
    if part.tail {
      sprite.custom_size = Some(Vec2::splat(size));
    }
    let alpha = if part.tail { 0.9 } else { 0.38 };
    let base = game.appearance.note_color_bevy_for(runtime.note.lane, lane_count, runtime.note.kind).with_alpha(alpha);
    part.base_color = base;
    sprite.color = base;
  }
}

/// Keeps lane backgrounds, receptors and key hints in sync with the three
/// separately configurable color categories.
pub fn sync_lane_entities(data: Res<AppData>, game: Res<Gameplay>, mut backgrounds: Query<(&LaneBackground, &mut Sprite), Without<LaneReceptor>>, mut receptors: Query<(&LaneReceptor, &mut Sprite), Without<LaneBackground>>, mut labels: Query<(&LaneKeyLabel, &mut Text2d, &mut TextColor)>) {
  let lane_count = game.lanes.len();
  let style = data.appearance.lane_style;
  let lane_alpha = data.appearance.lane_alpha.clamp(0.0, 1.0);
  for (background, mut sprite) in &mut backgrounds {
    sprite.custom_size = Some(lane_background_size(style));
    sprite.color = data.appearance.lane_color_bevy(background.0, lane_count).with_alpha(lane_alpha);
  }
  for (receptor, mut sprite) in &mut receptors {
    let pressed = game.lanes.get(receptor.0).is_some_and(|lane| lane.pressed);
    let alpha = if pressed { 0.42 } else { 0.12 };
    sprite.color = data.appearance.note_color_bevy_for(receptor.0, lane_count, crate::chart::NoteKind::Hit).with_alpha(alpha);
  }
  for (label, mut text, mut color) in &mut labels {
    let name = data.appearance.lane_key_label(label.0, lane_count);
    if text.0 != name {
      text.0 = name.into();
    }
    let alpha = color.0.alpha();
    color.0 = data.appearance.key_color_bevy(label.0, lane_count).with_alpha(alpha);
  }
}

pub fn sync_backdrop(data: Res<AppData>, mut backdrops: Query<&mut Sprite, With<Backdrop>>) {
  let alpha = data.appearance.backdrop_alpha.clamp(0.0, 1.0);
  for mut sprite in &mut backdrops {
    sprite.color = data.appearance.backdrop_color_bevy().with_alpha(alpha);
  }
}

fn lane_x(lane: usize, count: usize) -> f32 { (lane as f32 - (count as f32 - 1.0) * 0.5) * LANE_SPACING }

#[cfg(test)]
use crate::config::Params;

#[cfg(test)]
impl Gameplay {
  /// Minimal gameplay state for logic tests that only look at pause flags.
  pub(crate) fn synthetic() -> Self { Self::synthetic_with(false, false, false) }

  /// [`Gameplay::synthetic`] with the frozen-state flags chosen by the caller,
  /// so other modules can build one without access to the private fields.
  pub(crate) fn synthetic_with(paused: bool, resuming: bool, finished: bool) -> Self {
    Self {
      appearance: Appearance::default(),
      time: 0.0,
      duration: 60.0,
      speed: 500.0,
      note_size: 1.0,
      rate: 1.0,
      hit_offset: 0.0,
      windows: Params::default().windows(),
      paused,
      preview: false,
      started: true,
      clock_live: true,
      clock_lead: 0.0,
      finished,
      audio_ok: false,
      autoplay: false,
      hit_sound: false,
      restart_threshold: RestartThreshold::Off,
      restart_pending: false,
      hit_volume: 0.0,
      output_volume: 0.0,
      title: String::new(),
      difficulty: 5,
      key_mode: KeyMode::Strict,
      resuming,
      resume_countdown: 0.0,
      notes: Vec::new(),
      lanes: Vec::new(),
      lanes_per_channel: 1,
      stats: Stats::default(),
      popup: None,
      effects: Vec::new(),
      sounds_pending: 0,
      capture_sent: false,
      exit_timer: None,
      held_keys: Vec::new(),
      fit_refs: Vec::new(),
      recent_presses: Vec::new(),
    }
  }
}

#[cfg(test)]
mod tests {
  use bevy::ecs::system::RunSystemOnce;

  use super::*;

  fn press_escape(world: &mut World) {
    world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
    world.run_system_once(handle_keys).expect("handle_keys runs");
  }

  /// The video pipeline keys off the song clock. Esc is the only way into the
  /// pause screen, so it must stop that clock — and with it the decoder — and
  /// the post-pause countdown must keep it stopped.
  #[test]
  fn escape_stops_the_song_clock_and_the_video_with_it() {
    let mut world = World::new();
    world.insert_resource(ButtonInput::<KeyCode>::default());
    world.insert_resource(Gameplay { time: 12.5, ..Gameplay::synthetic() });
    world.insert_resource(SettingsPanel::default());
    world.insert_resource(PreviewPanel::default());
    world.insert_non_send(AudioEngine::no_output());
    assert!(clock_running(&world.resource::<Gameplay>()));

    press_escape(&mut world);
    let game = world.resource::<Gameplay>();
    assert!(game.paused, "Esc must pause the song");
    assert!(!clock_running(game), "the video must not follow a paused song");

    press_escape(&mut world);
    let game = world.resource::<Gameplay>();
    assert!(game.resuming && !game.paused, "Esc on the pause screen starts the countdown");
    assert!(!clock_running(game), "the video stays frozen during the countdown");
  }

  #[test]
  fn resuming_during_the_intro_countdown_does_not_stack_a_second_countdown() {
    let mut world = World::new();
    world.insert_resource(ButtonInput::<KeyCode>::default());
    let mut game = Gameplay { time: -1.6, ..Gameplay::synthetic() };
    game.started = false;
    world.insert_resource(game);
    world.insert_resource(SettingsPanel::default());
    world.insert_resource(PreviewPanel::default());
    world.insert_non_send(AudioEngine::no_output());

    press_escape(&mut world);
    assert!(world.resource::<Gameplay>().paused, "Esc must pause the intro countdown");

    press_escape(&mut world);
    let game = world.resource::<Gameplay>();
    assert!(!game.paused, "resuming before the song starts must unpause immediately");
    assert!(!game.resuming && game.resume_countdown == 0.0, "the post-pause countdown must not run before the song starts");
    assert!(clock_running(game), "the intro countdown continues from where it stopped");
    assert_eq!(game.time, -1.6, "the intro countdown resumes from the frozen time");
  }

  #[test]
  fn clock_running_covers_every_frozen_state() {
    assert!(clock_running(&Gameplay::synthetic()));
    assert!(!clock_running(&Gameplay::synthetic_with(true, false, false)));
    assert!(!clock_running(&Gameplay::synthetic_with(false, true, false)));
    assert!(!clock_running(&Gameplay::synthetic_with(false, false, true)));
  }

  #[test]
  fn fit_order_requires_matching_left_to_right_lanes() {
    let refs = [(KeyCode::KeyD, 0)];
    assert!(fit_order_ok(&refs, KeyCode::KeyJ, 1));
    assert!(!fit_order_ok(&refs, KeyCode::KeyS, 1));
    assert!(fit_order_ok(&refs, KeyCode::KeyE, 1));
    assert!(fit_order_ok(&[], KeyCode::KeyJ, 3));
  }

  #[test]
  fn average_offset_averages_signed_press_errors() {
    let mut stats = Stats::default();
    assert_eq!(stats.average_offset_ms(), None);
    stats.add_offset(0.020);
    stats.add_offset(-0.040);
    let average = stats.average_offset_ms().unwrap();
    assert!((average + 10.0).abs() < 1e-3, "average {average}");
  }
}
