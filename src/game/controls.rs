use KeyMode::{Fit, Free, Loose, Strict};
use bevy::input::ButtonInput;
use bevy::prelude::*;

use super::judge::{award_note, break_hold, check_restart_threshold, judge_window};
use super::*;
use crate::app::{PreviewPanel, SettingsPanel};
use crate::audio::AudioEngine;
use crate::chart::NoteKind::{Hit, Hold, Pass};
use crate::input::{self, KeyMode};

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
    // receptor and pop a small flash so the player can verify the layout, but
    // they judge nothing: a hit sound only belongs to a note actually hit.
    for &key in keys.get_just_pressed() {
      let lane = feedback_lane(&game, key);
      game.effects.push((lane as u8, Judgement::Perfect.color()));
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
pub(super) fn judge_time(game: &Gameplay) -> f32 { game.time - game.hit_offset * game.rate }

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
    if runtime.state != NoteState::Pending || runtime.note.kind == Pass || !allowed(usize::from(runtime.note.lane)) {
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
  let lane = usize::from(game.notes[index].note.lane);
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
  let mut targets = vec![];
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fit_order_requires_matching_left_to_right_lanes() {
    let refs = [(KeyCode::KeyD, 0)];
    assert!(fit_order_ok(&refs, KeyCode::KeyJ, 1));
    assert!(!fit_order_ok(&refs, KeyCode::KeyS, 1));
    assert!(fit_order_ok(&refs, KeyCode::KeyE, 1));
    assert!(fit_order_ok(&[], KeyCode::KeyJ, 3));
  }
}
