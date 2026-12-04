use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use super::judge::background_audio_allowed;
use super::scene::should_update_video;
use super::*;
use crate::app::{PreviewPanel, SettingsPanel};
use crate::audio::AudioEngine;
use crate::chart::{Note, NoteKind};
use crate::config::{SoundChoice, SoundStyle};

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
  assert!(clock_running(world.resource::<Gameplay>()));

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

/// The preview runs the game scene with real-play resolution disabled, so its
/// autoplay path must judge pass notes itself instead of leaving them silent.
#[test]
fn autoplay_hits_pass_notes_in_the_preview() {
  let mut game = Gameplay::synthetic();
  game.autoplay = true;
  game.preview = true;
  game.time = 1.0;
  game.notes = vec![RuntimeNote { note: Note { time: 1.0, lane: 0, kind: NoteKind::Pass, duration: 0.0, channel: 0, strength: 1.0 }, state: NoteState::Pending }];
  let mut world = World::new();
  world.insert_resource(game);

  world.run_system_once(judge_autoplay).expect("judge_autoplay runs");
  let game = world.resource::<Gameplay>();
  assert!(matches!(game.notes[0].state, NoteState::Pass { hit: true, .. }), "autoplay must hit the pass note");
  assert_eq!(game.effects.len(), 1, "the pass note must spawn a hit effect");
  assert_eq!(game.stats.perfect, 1);

  world.resource_mut::<Gameplay>().time = 1.0 + PASS_FADE + 0.01;
  world.run_system_once(judge_autoplay).expect("judge_autoplay runs");
  assert_eq!(world.resource::<Gameplay>().notes[0].state, NoteState::Done, "a faded pass note must be retired without `resolve_notes`");
}

fn note(kind: NoteKind, lane: u8) -> RuntimeNote { RuntimeNote { note: Note { time: 1.0, lane, kind, duration: 0.0, channel: 0, strength: 1.0 }, state: NoteState::Pending } }

/// Each judged note queues its own kind, so the sound player can resolve the
/// per-kind assignment instead of playing one global style.
#[test]
fn judgements_queue_the_sound_of_their_note_kind() {
  let mut game = Gameplay::synthetic();
  game.preview = true;
  game.autoplay = true;
  game.time = 1.0;
  game.notes = vec![note(NoteKind::Hit, 0), note(NoteKind::Pass, 1), note(NoteKind::Hold, 2)];
  let mut world = World::new();
  world.insert_resource(game);
  world.run_system_once(judge_autoplay).expect("judge_autoplay runs");

  let game = world.resource::<Gameplay>();
  assert_eq!(game.hit_sounds_pending, vec![NoteKind::Hit], "the hit note queues a hit sound");
  assert_eq!(game.pass_sounds_pending, vec![NoteKind::Pass], "the pass note queues a pass sound");

  world.resource_mut::<Gameplay>().notes[2].state = NoteState::Hold { quality: Judgement::Perfect, auto: true, key: None };
  world.resource_mut::<Gameplay>().time = 5.0;
  world.resource_mut::<Gameplay>().hit_sounds_pending.clear();
  world.run_system_once(judge_autoplay).expect("judge_autoplay runs");
  assert_eq!(world.resource::<Gameplay>().hit_sounds_pending, vec![NoteKind::Hold], "a completed hold queues a hold sound");
}

/// A press that judges no note must stay silent: before the song starts and
/// during autoplay only the warm-up flash may show, and a lane with nothing in
/// the judgement window must not feed the sound queue either.
#[test]
fn presses_that_hit_no_note_stay_silent() {
  for (started, autoplay) in [(false, false), (true, true), (true, false)] {
    let mut world = World::new();
    let mut input = ButtonInput::<KeyCode>::default();
    input.press(KeyCode::KeyD);
    let mut game = Gameplay::synthetic();
    game.started = started;
    game.autoplay = autoplay;
    game.lanes = vec![Lane { x: 0.0, key: KeyCode::KeyD, pressed: false, last_press: f32::NEG_INFINITY }];
    world.insert_resource(input);
    world.insert_resource(game);
    world.insert_resource(SettingsPanel::default());
    world.insert_resource(PreviewPanel::default());
    world.insert_non_send(AudioEngine::no_output());

    world.run_system_once(handle_keys).expect("handle_keys runs");
    let game = world.resource::<Gameplay>();
    assert!(game.hit_sounds_pending.is_empty(), "started={started} autoplay={autoplay}: a press with no note must be silent");
    let warm_up_flash = usize::from(!started || autoplay);
    assert_eq!(game.effects.len(), warm_up_flash, "started={started} autoplay={autoplay}: only the warm-up press flashes");
  }
}

#[test]
fn queued_sounds_are_dropped_when_hit_sound_volume_is_zero() {
  let mut game = Gameplay::synthetic();
  game.hit_volumes = crate::config::NoteVolumes::SILENT;
  game.hit_sounds_pending = vec![NoteKind::Hit; 2];
  game.pass_sounds_pending = vec![NoteKind::Pass];
  let mut world = World::new();
  world.insert_resource(game);
  world.insert_resource(crate::app::BackgroundState::default());
  world.insert_resource(crate::app::AppData::new(&crate::app::StartOptions::default()));
  world.insert_non_send(AudioEngine::no_output());
  world.run_system_once(play_hit_sounds).expect("play_hit_sounds runs");
  let game = world.resource::<Gameplay>();
  assert!(game.hit_sounds_pending.is_empty() && game.pass_sounds_pending.is_empty());
}

/// A hidden window drops feedback audio unless the separate background sound
/// option asks for it; an unfocused window is not hidden and always plays.
#[test]
fn hidden_windows_are_silent_unless_background_sounds_are_enabled() {
  assert!(background_audio_allowed(false, false));
  assert!(background_audio_allowed(false, true));
  assert!(!background_audio_allowed(true, false), "a hidden window stays silent by default");
  assert!(background_audio_allowed(true, true), "the background sound option keeps feedback audio playing");
}

/// The preview resolves a lane's test hit through the per-kind map, the same
/// path a real judgement takes.
#[test]
fn preview_test_hits_carry_the_mapped_sound() {
  let mut game = Gameplay::synthetic();
  game.sound_style = SoundStyle::Crisp;
  game.note_sounds.hit = Some(SoundChoice::Style(SoundStyle::Bell));
  assert_eq!(game.note_sounds.choice(NoteKind::Hit, game.sound_style), SoundChoice::Style(SoundStyle::Bell));
  assert_eq!(game.note_sounds.choice(NoteKind::Pass, game.sound_style), SoundChoice::Style(SoundStyle::Crisp));
  assert_eq!(SoundChoice::File { path: "tap.wav".into() }.file(), Some("tap.wav"));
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

#[test]
fn video_updates_while_visible_and_on_the_focus_return_frame() {
  assert!(should_update_video(false, false), "a visible window must update the video");
  assert!(should_update_video(false, true));
  assert!(should_update_video(true, true), "the focus-return frame must replace the stale frame");
  assert!(!should_update_video(true, false), "a backgrounded window freezes the video");
}
