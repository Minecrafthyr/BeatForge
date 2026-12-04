//! Gameplay: arena, note rendering, input and judging.

mod controls;
mod judge;
mod scene;

#[cfg(test)]
mod tests;

use bevy::app::AppExit;
use bevy::input::ButtonInput;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
pub use controls::handle_keys;
pub use judge::{expire_broken, judge_autoplay, play_hit_sounds, resolve_notes};
pub use scene::{HUD_EDGE_MARGIN, pump_video, spawn_effects, sync_appearance, sync_backdrop, sync_lane_entities, update_effects, update_hold_visuals, update_hud, update_notes, update_video};
use scene::{spawn_arena, spawn_hud, spawn_notes};

use crate::app::{AppData, Appearance, BackgroundState, PreviewPanel, RESULT_LOOP_DELAY, RunResult, Screen, ScreenInfo, SettingsPanel, StartOptions};
use crate::audio::AudioEngine;
use crate::chart::{Note, NoteKind};
use crate::config::{NoteSoundMap, NoteVolumes, RestartThreshold, SoundStyle, Windows};
use crate::input::KeyMode;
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
  judgement: bool,
}
impl Popup {
  pub fn judgement(judgement: Judgement) -> Self { Self { text: judgement.label(), color: judgement.color(), timer: 1.0, judgement: true } }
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
  pub sound_style: SoundStyle,
  /// Per-note-kind sound overrides layered over `sound_style`.
  pub note_sounds: NoteSoundMap,
  /// Judgements below this threshold restart the run immediately.
  pub restart_threshold: RestartThreshold,
  /// Set when a bad judgement requests a fresh run; consumed by
  /// [`restart_failed_run`].
  pub restart_pending: bool,
  /// Effective feedback volume per note kind, refreshed by [`sync_appearance`].
  pub hit_volumes: NoteVolumes,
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
  effects: Vec<(u8, Color)>,
  /// Note kinds whose feedback is due this frame, one per judgement.
  hit_sounds_pending: Vec<NoteKind>,
  pass_sounds_pending: Vec<NoteKind>,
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
    Some((popup.text, popup.color, (popup.timer / 0.4).clamp(0.0, 1.0)))
  }

  fn any_key_held(&self) -> bool { !self.held_keys.is_empty() }

  /// Replays the exact hit feedback of a perfect judgement without scoring, so
  /// the appearance page exercises the gameplay effect, popup and sound paths.
  pub fn preview_hit(&mut self, lane: usize) {
    if lane >= self.lanes.len() {
      return;
    }
    self.popup = Some(Popup::judgement(Judgement::Perfect));
    self.effects.push((lane as u8, Judgement::Perfect.color()));
    self.hit_sounds_pending.push(NoteKind::Hit);
  }

  /// Key bound to a preview lane, for turning real key presses into test hits.
  pub fn preview_lane_key(&self, lane: usize) -> Option<KeyCode> { self.lanes.get(lane).map(|lane| lane.key) }

  /// Lights or dims a lane receptor while a key is held, exactly like gameplay.
  pub fn preview_pressed(&mut self, lane: usize, pressed: bool) {
    if let Some(lane) = self.lanes.get_mut(lane) {
      lane.pressed = pressed;
    }
  }

  /// Drops in-flight hit effects, e.g. when the appearance page closes.
  pub fn clear_effects(&mut self) { self.effects.clear(); }
}

/// Decodes custom feedback sound files as soon as they are assigned, so the
/// settings page can report a bad path and the first judgement after changing
/// one already plays the right buffer. Runs on every screen, not just gameplay.
pub fn load_note_sounds(data: Res<AppData>, mut audio: NonSendMut<AudioEngine>) {
  // Only an assignment change can introduce a new file; an idle frame has
  // nothing to decode and must not walk the cache.
  if !data.is_changed() {
    return;
  }
  audio.load_sound_files(data.params.note_sounds.files());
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
/// focus-return frame as well, before that same frame is rendered, so a song
/// that paused there is already paused on every frame the player sees.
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

pub fn setup_game(
  mut commands: Commands, data: Res<AppData>, mut preview: ResMut<PreviewPanel>, screen: Res<ScreenInfo>, textures: Res<Textures>, mut font: ResMut<UiFont>, assets: Res<AssetServer>, mut images: ResMut<Assets<Image>>,
  mut video: NonSendMut<VideoState>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>,
) {
  // A paused preview rebuilds the run without unpausing it (reset or analysis edits); consume the flag even on a menu bail-out.
  let start_paused = preview.restart_paused || (preview.open && preview.from_pause);
  preview.restart_paused = false;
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
  let song_name = data.song_name().to_owned();
  commands.insert_resource(Gameplay {
    appearance: data.appearance.clone(),
    time: -COUNTDOWN,
    duration,
    speed: params.effective_note_speed(),
    note_size: params.note_size_scale(),
    rate: params.playback_rate(),
    hit_offset: params.hit_offset(),
    windows: params.windows(),
    paused: start_paused,
    started: false,
    clock_live: false,
    clock_lead: 0.0,
    finished: false,
    audio_ok: false,
    preview: preview.open && !preview.from_pause,
    autoplay: params.autoplay || (preview.open && !preview.from_pause),
    sound_style: params.sound_style,
    note_sounds: params.note_sounds.clone(),
    restart_threshold: params.restart_threshold,
    restart_pending: false,
    hit_volumes: params.hit_volumes(),
    output_volume,
    title: song_name,
    difficulty: params.difficulty,
    key_mode: params.key_mode,
    resuming: false,
    resume_countdown: 0.0,
    notes: chart.notes.iter().map(|note| RuntimeNote { note: *note, state: NoteState::Pending }).collect(),
    lanes,
    lanes_per_channel: chart.lanes_per_channel.max(1),
    stats: Stats::default(),
    popup: None,
    effects: vec![],
    hit_sounds_pending: vec![],
    pass_sounds_pending: vec![],
    capture_sent: false,
    exit_timer: None,
    held_keys: vec![],
    fit_refs: vec![],
    recent_presses: vec![],
  });

  font.load(&assets);
  spawn_arena(&mut commands, &textures, &font, lane_count, &data.appearance);
  spawn_notes(&mut commands, &textures, chart, &data.appearance, params.effective_note_speed(), params.note_size_scale());
  spawn_hud(&mut commands, &font);
  if media.info.has_video && !params.disable_video {
    let max_edge = data.appearance.video_resolution.max_edge(screen.max_edge);
    video.start(&mut commands, &mut images, &media.info.path, media.info.width, media.info.height, max_edge, media.first_frame.as_ref());
  }
  audio.load_feedback_style(params.sound_style);
  audio.prepare_rate(media.stereo.clone(), params.playback_rate());
}

pub fn cleanup_game(mut commands: Commands, entities: Query<Entity, With<GameEntity>>, mut video: NonSendMut<VideoState>, mut audio: NonSendMut<AudioEngine>) {
  audio.stop();
  video.stop(&mut commands);
  for entity in &entities {
    commands.entity(entity).despawn();
  }
  commands.remove_resource::<Gameplay>();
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
        game.audio_ok = audio.start_ready(media.stereo.clone(), game.rate, volume);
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

pub fn finish_song(mut game: ResMut<Gameplay>, mut data: ResMut<AppData>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>) {
  if game.finished || game.paused || game.resuming || !game.started || game.preview {
    return;
  }
  // The chart-end scan below is only relevant once the nominal duration is
  // reached; on every other frame the early return must not walk all notes.
  let audio_ended = game.audio_ok && audio.finished();
  if game.time < game.duration && !audio_ended {
    return;
  }
  let last_note = game.notes.iter().map(|runtime| runtime.note.end()).fold(0.0, f32::max);
  let audio_done = audio_ended && game.time >= last_note + 0.4;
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
  let result = RunResult {
    title: game.title.clone(),
    difficulty: game.difficulty,
    score: game.stats.score,
    perfect: game.stats.perfect,
    good: game.stats.good,
    normal: game.stats.normal,
    miss: game.stats.miss,
    max_combo: game.stats.max_combo,
    notes,
    accuracy: game.stats.accuracy(),
    full_combo: game.stats.miss == 0,
    rate: game.rate,
    average_offset_ms: game.stats.average_offset_ms(),
    autoplay: game.autoplay,
    best_score,
  };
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
      sound_style: SoundStyle::default(),
      note_sounds: NoteSoundMap::default(),
      restart_threshold: RestartThreshold::Off,
      restart_pending: false,
      hit_volumes: NoteVolumes::SILENT,
      output_volume: 0.0,
      title: String::new(),
      difficulty: 5,
      key_mode: KeyMode::Strict,
      resuming,
      resume_countdown: 0.0,
      notes: vec![],
      lanes: vec![],
      lanes_per_channel: 1,
      stats: Stats::default(),
      popup: None,
      effects: vec![],
      hit_sounds_pending: vec![],
      pass_sounds_pending: vec![],
      capture_sent: false,
      exit_timer: None,
      held_keys: vec![],
      fit_refs: vec![],
      recent_presses: vec![],
    }
  }
}
