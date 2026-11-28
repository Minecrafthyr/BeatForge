use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use super::scene::should_update_video;
use super::*;
use crate::app::{PreviewPanel, SettingsPanel};
use crate::audio::AudioEngine;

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
