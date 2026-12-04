use std::collections::HashMap;
use std::fmt::Write as _;

use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::text::{Justify, LineBreak, TextBackgroundColor, TextLayout};

use super::*;
use crate::app::{AppData, Appearance, BackgroundState, FpsCounter, HitEffect, LaneStyle, ScreenInfo, TextContrast};
use crate::chart::Chart;
use crate::chart::NoteKind::{Hit, Hold, Pass};
use crate::textures::{Textures, UiFont};
use crate::video::VideoState;

pub(super) fn spawn_arena(commands: &mut Commands, textures: &Textures, font: &UiFont, lane_count: usize, appearance: &Appearance) {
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

pub(super) fn spawn_notes(commands: &mut Commands, textures: &Textures, chart: &Chart, appearance: &Appearance, speed: f32, size_scale: f32) {
  let size = NOTE_SIZE * size_scale;
  let lane_count = chart.lane_count.clamp(1, 8);
  for (index, note) in chart.notes.iter().enumerate() {
    let x = lane_x(usize::from(note.lane), lane_count);
    let color = appearance.note_color_bevy_for(usize::from(note.lane), lane_count, note.kind);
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

/// Distance every HUD corner label keeps from the window edge, as a fraction
/// of the visible camera area, so the inset scales with the window.
pub const HUD_EDGE_MARGIN: f32 = 0.03;
/// Camera area assumed while spawning; `update_hud` repositions the labels from
/// the real projection area on every frame.
const HUD_REFERENCE_AREA: Vec2 = Vec2::new(1280.0, 800.0);
/// Vertical gap between the score and accuracy labels.
const HUD_ACCURACY_GAP: f32 = 34.0;
/// Vertical gap between the progress and FPS labels.
const HUD_FPS_GAP: f32 = 22.0;

/// Inset corner coordinates `(left, right, top, bottom)` of the HUD for a
/// camera area, in the world units the HUD text lives in.
fn hud_corners(area: Vec2) -> (f32, f32, f32, f32) {
  let half = area * 0.5;
  let margin = area * HUD_EDGE_MARGIN;
  (-half.x + margin.x, half.x - margin.x, half.y - margin.y, -half.y + margin.y)
}

pub(super) fn spawn_hud(commands: &mut Commands, font: &UiFont) {
  // Every HUD field is anchored to a screen corner: score/accuracy to the
  // top-left, combo to the left-middle, progress/FPS to the bottom-right. The
  // spawn position uses the reference area; `update_hud` keeps the labels at
  // the 3% edge margin of the area the camera actually shows.
  let (left, right, top, bottom) = hud_corners(HUD_REFERENCE_AREA);
  text_hud(commands, font, HudScore, "SCORE 0000000", 22.0, left, top, Color::srgb(0.96, 0.94, 0.86), Anchor::TOP_LEFT);
  text_hud(commands, font, HudAccuracy, "100.00%", 16.0, left, top - HUD_ACCURACY_GAP, Color::srgb(0.7, 0.82, 0.95), Anchor::TOP_LEFT);
  text_hud(commands, font, HudCombo, "", 58.0, left, 40.0, Color::WHITE, Anchor::CENTER_LEFT);
  text_hud(commands, font, ComboLabel, "COMBO", 14.0, left, 2.0, Color::srgba(0.7, 0.8, 0.95, 0.55), Anchor::CENTER_LEFT);
  text_hud(commands, font, HudCountdown, "", 84.0, 0.0, 30.0, Color::srgba(0.85, 0.95, 1.0, 0.9), Anchor::CENTER);
  text_hud(commands, font, HudProgress, "0.0s", 14.0, right, bottom, Color::srgba(0.6, 0.68, 0.82, 0.7), Anchor::BOTTOM_RIGHT);
  text_hud(commands, font, HudFps, "60 FPS", 12.5, right, bottom + HUD_FPS_GAP, Color::srgba(0.6, 0.68, 0.82, 0.65), Anchor::BOTTOM_RIGHT);
}

#[derive(Component)]
pub struct ComboLabel;
#[derive(Component)]
pub struct LaneKeyLabel(usize);

fn text_hud<M: Component>(commands: &mut Commands, font: &UiFont, marker: M, content: impl Into<String>, size: f32, x: f32, y: f32, color: Color, anchor: Anchor) {
  let content = content.into();
  let mut entity = commands.spawn((
    Text2d::new(content.clone()),
    TextFont { font: font.stack().clone(), font_size: FontSize::Px(size), ..default() },
    TextColor(color),
    anchor,
    TextLayout::new(Justify::Center, LineBreak::NoWrap),
    Transform::from_xyz(x, y, 20.0),
    marker,
    GameEntity,
  ));
  // Both contrast options stay alive and are faded in by `update_hud`, so the
  // appearance page can switch text contrast without rebuilding the HUD.
  let parent = entity.id();
  entity.with_children(|parent_commands| {
    // A child text sprite at a lower z is guaranteed to stay behind the
    // glyphs, unlike the built-in Text2dShadow which can sort on top.
    parent_commands.spawn((
      Text2d::new(content),
      TextFont { font: font.stack().clone(), font_size: FontSize::Px(size), ..default() },
      TextColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
      anchor,
      TextLayout::new(Justify::Center, LineBreak::NoWrap),
      Transform::from_xyz(size * 0.05, -size * 0.05, -0.5),
      HudShadow(parent),
    ));
  });
  entity.insert(TextBackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.0)));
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
    if lane >= lane_count as u8 || style == HitEffect::Off {
      continue;
    }
    let ring = style == HitEffect::Ring;
    let (image, size, alpha, life) = if ring { (textures.ring.clone(), 96.0, 0.9, 0.42) } else { (textures.glow.clone(), 130.0, 0.75, 0.34) };
    commands.spawn((Sprite { image, custom_size: Some(Vec2::splat(size)), color: color.with_alpha(alpha), ..default() }, Transform::from_xyz(lane_x[lane as usize], JUDGE_Y, 6.0), Effect { life, max: life, color, ring }, GameEntity));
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

pub fn update_hud(
  time: Res<Time>, mut game: ResMut<Gameplay>, fps: Res<FpsCounter>, projections: Query<&Projection, With<Camera2d>>,
  mut hud: Query<
    (
      Entity,
      &mut Text2d,
      &mut TextColor,
      &mut Transform,
      Option<&HudScore>,
      Option<&HudAccuracy>,
      Option<&HudCombo>,
      Option<&ComboLabel>,
      Option<&HudCountdown>,
      Option<&HudProgress>,
      Option<&HudFps>,
      Option<&LaneKeyLabel>,
      Option<&mut TextBackgroundColor>,
    ),
    Without<HudShadow>,
  >,
  mut shadows: Query<(&HudShadow, &mut Text2d, &mut TextColor)>, mut parents: Local<HashMap<Entity, f32>>, mut value: Local<String>,
) {
  if let Some(popup) = &mut game.popup {
    popup.timer -= time.delta_secs();
    if popup.timer <= 0.0 {
      game.popup = None;
    }
  }
  let intro = game.intro_alpha();
  parents.clear();
  // The window can be resized or use an aspect ratio other than the reference
  // one, so re-anchor the corner labels to the area the camera actually shows.
  let area = projections
    .iter()
    .find_map(|projection| match projection {
    Projection::Orthographic(ortho) => Some(ortho.area.size()),
    _ => None,
    })
    .filter(|size| size.x > 1.0 && size.y > 1.0)
    .unwrap_or(HUD_REFERENCE_AREA);
  let (left, right, top, bottom) = hud_corners(area);
  // One scratch string is reused for every HUD field; `Text2d` keeps its own
  // allocation and is only rewritten when the formatted value changes.
  for (entity, mut text, mut color, mut transform, score, accuracy, combo, combo_label, countdown, progress, fps_marker, key, background) in &mut hud {
    value.clear();
    if score.is_some() {
      _ = write!(value, "SCORE {:07}", game.stats.score);
    } else if accuracy.is_some() {
      _ = write!(value, "{:.2}%", game.stats.accuracy() * 100.0);
    } else if combo.is_some() {
      if game.stats.combo >= 1 {
        _ = write!(value, "{}", game.stats.combo);
      }
    } else if combo_label.is_some() {
      value.push_str("COMBO");
    } else if countdown.is_some() {
      if game.resuming {
        _ = write!(value, "{}", game.resume_countdown.max(0.0).ceil() as i32);
      } else if game.time < 0.0 {
        _ = write!(value, "{}", (-game.time).ceil() as i32);
      } else if game.time < 0.55 {
        value.push_str("GO");
      }
    } else if progress.is_some() {
      _ = write!(value, "{:0.1}s / {:0.1}s   ×{:.2}", game.time.max(0.0), game.duration, game.rate);
    } else if fps_marker.is_some() {
      _ = write!(value, "{:.0} FPS", fps.smoothed);
      set_hud_alpha(&mut color, if game.appearance.show_fps { 0.65 } else { 0.0 });
    } else if key.is_some() {
      set_hud_alpha(&mut color, if game.appearance.show_key_labels { 0.65 * intro } else { 0.0 });
    }
    set_hud_text(&mut text, &value);
    if score.is_some() {
      set_hud_position(&mut transform, left, top);
    } else if accuracy.is_some() {
      set_hud_position(&mut transform, left, top - HUD_ACCURACY_GAP);
    } else if combo.is_some() || combo_label.is_some() {
      set_hud_x(&mut transform, left);
    } else if progress.is_some() {
      set_hud_position(&mut transform, right, bottom);
    } else if fps_marker.is_some() {
      set_hud_position(&mut transform, right, bottom + HUD_FPS_GAP);
    }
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

/// Avoids touching `Transform` change detection when the corner did not move.
fn set_hud_position(transform: &mut Transform, x: f32, y: f32) {
  if transform.translation.x != x || transform.translation.y != y {
    transform.translation.x = x;
    transform.translation.y = y;
  }
}

fn set_hud_x(transform: &mut Transform, x: f32) {
  if transform.translation.x != x {
    transform.translation.x = x;
  }
}

fn set_hud_alpha(color: &mut TextColor, alpha: f32) {
  if (color.0.alpha() - alpha).abs() > 0.004 {
    color.0 = color.0.with_alpha(alpha);
  }
}

/// A visible window always updates the video, and the focus-return frame runs
/// once more to replace the frame that went stale while nothing was presented.
pub(super) fn should_update_video(inactive: bool, catching_up: bool) -> bool { !inactive || catching_up }

/// Keeps a running song video's decoder fed while the window is hidden. Runs
/// instead of [`update_video`] in the background: frames are drained to the song
/// clock and the newest is kept for the return frame, without any texture
/// upload. Without this the decoder would sit at the background pause point and
/// the return frame would need a seek that can take seconds on sources with
/// sparse keyframes.
pub fn pump_video(mut video: NonSendMut<VideoState>, game: Res<Gameplay>, data: Res<AppData>) {
  // The preload option owns the background buffering: with it off the decoder
  // is left where the background stretch began, and the return frame seeks.
  if !data.params.background_video_preload {
    return;
  }
  video.pump(game.time, clock_running(&game));
}

pub fn update_video(
  background: Res<BackgroundState>, screen: Res<ScreenInfo>, mut video: NonSendMut<VideoState>, mut images: ResMut<Assets<Image>>, mut sprites: Query<(&mut Sprite, &mut Visibility), With<crate::video::VideoSprite>>,
  projections: Query<&Projection, With<Camera2d>>, game: Res<Gameplay>,
) {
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
  if !should_update_video(background.inactive, background.catching_up()) {
    return;
  }
  let (song_time, playing) = (game.time, clock_running(&game));
  let area = projections.iter().find_map(|p| if let Projection::Orthographic(ortho) = p { Some(ortho.area.size()) } else { None }).filter(|size| size.x > 1.0 && size.y > 1.0).unwrap_or(Vec2::new(1280.0, 800.0));
  let max_edge = game.appearance.video_resolution.max_edge(screen.max_edge);
  video.update(&mut images, &mut sprites, area, game.appearance.background_fit, max_edge, song_time, playing, background.catching_up());
}

/// Applies settings changed while paused (or between games) to the live
/// gameplay copies, note visuals and the main-song volume.
pub fn sync_appearance(data: Res<AppData>, mut game: ResMut<Gameplay>, audio: NonSend<AudioEngine>, mut visuals: ParamSet<(Query<(&mut NoteVisual, &mut Sprite)>, Query<(&mut HoldPart, &mut Sprite)>)>) {
  // Reapplying an unchanged snapshot would clone the note-sound map and rewrite
  // every note sprite's color on every frame.
  if !data.is_changed() {
    return;
  }
  let lane_count = game.lanes.len();
  game.key_mode = data.params.key_mode;
  game.sound_style = data.params.sound_style;
  game.note_sounds.clone_from(&data.params.note_sounds);
  game.restart_threshold = data.params.restart_threshold;
  game.autoplay = data.params.autoplay || game.preview;
  game.hit_volumes = data.params.hit_volumes();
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
    let base = game.appearance.note_color_bevy_for(usize::from(runtime.note.lane), lane_count, runtime.note.kind).with_alpha(0.95);
    visual.base_color = base;
    sprite.color = base;
  }
  for (mut part, mut sprite) in &mut visuals.p1() {
    let Some(runtime) = game.notes.get(part.index) else { continue };
    if part.tail {
      sprite.custom_size = Some(Vec2::splat(size));
    }
    let alpha = if part.tail { 0.9 } else { 0.38 };
    let base = game.appearance.note_color_bevy_for(usize::from(runtime.note.lane), lane_count, runtime.note.kind).with_alpha(alpha);
    part.base_color = base;
    sprite.color = base;
  }
}

/// Keeps lane backgrounds, receptors and key hints in sync with the three
/// separately configurable color categories. The pressed receptor tint is
/// refreshed by `update_notes`, so only an appearance edit needs this system.
pub fn sync_lane_entities(
  data: Res<AppData>, game: Res<Gameplay>, mut backgrounds: Query<(&LaneBackground, &mut Sprite), Without<LaneReceptor>>, mut receptors: Query<(&LaneReceptor, &mut Sprite), Without<LaneBackground>>,
  mut labels: Query<(&LaneKeyLabel, &mut Text2d, &mut TextColor)>,
) {
  if !data.is_changed() {
    return;
  }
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
  if !data.is_changed() {
    return;
  }
  let alpha = data.appearance.backdrop_alpha.clamp(0.0, 1.0);
  for mut sprite in &mut backdrops {
    sprite.color = data.appearance.backdrop_color_bevy().with_alpha(alpha);
  }
}
