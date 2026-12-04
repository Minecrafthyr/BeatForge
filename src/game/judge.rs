use KeyMode::{Fit, Free, Loose, Strict};
use bevy::prelude::*;

use super::controls::judge_time;
use super::*;
use crate::app::{AppData, BackgroundState};
use crate::audio::AudioEngine;
use crate::chart::NoteKind::{Hit, Hold, Pass};
use crate::config::Windows;
use crate::input::KeyMode;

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
    Pass => {
      game.notes[index].state = NoteState::Pass { started: game.time, hit: false };
      hit_pass(&mut game, index);
    }
    },
    NoteState::Hold { auto: true, .. } if game.time >= note.end() => award_note(&mut game, index, Judgement::Perfect),
    // The real-play path retires faded pass notes in `resolve_notes`, which the
    // preview skips; do it here so autoplay leaves no stuck pass state.
    NoteState::Pass { started, hit: true } if game.time - started > PASS_FADE => game.notes[index].state = NoteState::Done,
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
  let mut actions = vec![];
  let judge_time = judge_time(&game);
  let mut pass_credits = pass_sources(&game, judge_time);
  for index in 0..game.notes.len() {
    let note = game.notes[index].note;
    let lane_pressed = game.lanes.get(usize::from(note.lane)).is_some_and(|lane| lane.pressed);
    match game.notes[index].state {
    NoteState::Pending if note.kind == Pass && judge_time >= note.time => {
      game.notes[index].state = NoteState::Pass { started: game.time, hit: false };
      if pass_ready(&game, usize::from(note.lane), lane_pressed, judge_time, &mut pass_credits) {
        hit_pass(&mut game, index);
      }
    }
    NoteState::Pending if note.kind != Pass && judge_time - note.time > game.windows.normal * game.rate => actions.push((index, Resolution::Miss)),
    NoteState::Hold { auto: false, key, .. } if judge_time < note.end() && !hold_sustained(&game, key) && game.time > note.time + 0.02 => actions.push((index, Resolution::Break)),
    NoteState::Hold { quality, auto: false, .. } if judge_time >= note.end() => actions.push((index, Resolution::Award(quality))),
    NoteState::Pass { started, hit: false } if game.time - started > PASS_FADE => actions.push((index, Resolution::Miss)),
    NoteState::Pass { started, hit: false } if pass_ready(&game, usize::from(note.lane), lane_pressed, judge_time, &mut pass_credits) => {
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
  Fit | Loose => {
    let recent = game.recent_presses.iter().filter(|&&(key, press_time)| !game.held_keys.contains(&key) && judge_time - press_time <= game.windows.normal * game.rate).count();
    game.held_keys.len() + recent
  }
  Free => {
    let recent = game.recent_presses.iter().any(|&(_, press_time)| judge_time - press_time <= game.windows.normal * game.rate);
    if game.any_key_held() || recent { usize::MAX } else { 0 }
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
  Fit | Loose => {
    if *credits == 0 {
      return false;
    }
    *credits -= 1;
    true
  }
  Free => *credits > 0,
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
pub(super) fn break_hold(game: &mut Gameplay, index: usize) {
  if game.notes[index].state == NoteState::Done {
    return;
  }
  let lane = usize::from(game.notes[index].note.lane);
  game.stats.add(Judgement::Miss);
  game.notes[index].state = NoteState::Broken { started: game.time };
  game.popup = Some(Popup::judgement(Judgement::Miss));
  game.effects.push((lane as u8, Judgement::Miss.color()));
  check_restart_threshold(game, Judgement::Miss);
}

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
  game.popup = Some(Popup::judgement(Judgement::Perfect));
  let note = game.notes[index].note;
  game.effects.push((note.lane, Judgement::Perfect.color()));
  game.pass_sounds_pending.push(note.kind);
  check_restart_threshold(game, Judgement::Perfect);
}

pub(super) fn award_note(game: &mut Gameplay, index: usize, judgement: Judgement) {
  if game.notes[index].state == NoteState::Done {
    return;
  }
  let lane = usize::from(game.notes[index].note.lane);
  game.stats.add(judgement);
  game.notes[index].state = NoteState::Done;
  game.popup = Some(Popup::judgement(judgement));
  game.effects.push((lane as u8, judgement.color()));
  if judgement != Judgement::Miss {
    game.hit_sounds_pending.push(game.notes[index].note.kind);
  }
  check_restart_threshold(game, judgement);
}

/// Whether feedback audio may be played while the window is hidden. A hidden
/// window stays silent unless the "后台打击音效" option keeps the sounds going.
pub(super) fn background_audio_allowed(inactive: bool, background_hit_sounds: bool) -> bool { !inactive || background_hit_sounds }

/// Plays queued hit and pass feedback, each capped so a dense chord cannot
/// stack dozens of players in a single frame.
pub fn play_hit_sounds(mut game: ResMut<Gameplay>, mut audio: NonSendMut<AudioEngine>, background: Res<BackgroundState>, data: Res<AppData>) {
  if !background_audio_allowed(background.inactive, data.params.background_hit_sounds) {
    game.hit_sounds_pending.clear();
    game.pass_sounds_pending.clear();
    return;
  }
  let hits = game.hit_sounds_pending.len().min(4);
  let passes = game.pass_sounds_pending.len().min(4);
  // Most frames have no judgement; cloning the per-kind sound map (which can
  // hold custom paths) is only justified when a sound is actually played.
  if hits == 0 && passes == 0 {
    return;
  }
  let volumes = game.hit_volumes;
  if volumes.is_silent() {
    game.hit_sounds_pending.drain(..hits);
    game.pass_sounds_pending.drain(..passes);
    return;
  }
  let (style, note_sounds) = (game.sound_style, game.note_sounds.clone());
  for kind in game.hit_sounds_pending.drain(..hits) {
    let volume = volumes.get(kind);
    if volume > 0.0 {
      audio.play_note(volume, kind, style, &note_sounds);
    }
  }
  for kind in game.pass_sounds_pending.drain(..passes) {
    let volume = volumes.get(kind);
    if volume > 0.0 {
      audio.play_note(volume, kind, style, &note_sounds);
    }
  }
}

/// Requests a restart when the freshly recorded judgement falls below the
/// configured threshold. Autoplay and the appearance preview never restart.
pub(super) fn check_restart_threshold(game: &mut Gameplay, judgement: Judgement) {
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
  let lane = usize::from(game.notes[index].note.lane);
  game.stats.add(Judgement::Miss);
  game.notes[index].state = NoteState::Done;
  game.popup = Some(Popup::judgement(Judgement::Miss));
  game.effects.push((lane as u8, Judgement::Miss.color()));
  check_restart_threshold(game, Judgement::Miss);
}

pub(super) fn judge_window(dt: f32, windows: &Windows) -> Judgement {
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
