use bevy::prelude::*;
use bevy::window::{Monitor, OnMonitor, PrimaryWindow, WindowOccluded};

use super::*;
use crate::config::Params;

#[test]
fn lane_key_override_falls_back_to_the_default_layout() {
  let mut appearance = Appearance::default();
  assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyD);
  assert_eq!(appearance.lane_key(1, 4), KeyCode::KeyF);
  appearance.set_lane_key(0, KeyCode::KeyA);
  assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyA);
  appearance.clear_lane_key(0);
  assert_eq!(appearance.lane_key(0, 4), KeyCode::KeyD);
}

#[test]
fn one_lane_color_override_keeps_the_other_palette_colors() {
  let mut appearance = Appearance::default();
  let first = appearance.lane_color(0, 4);
  appearance.lane_colors.set_override(3, [1.0, 0.0, 0.0]);
  assert_eq!(appearance.lane_color(3, 4), [1.0, 0.0, 0.0]);
  assert_eq!(appearance.lane_color(0, 4), first);
  assert_eq!(appearance.lane_color(0, 4), lane_palette(0, 4));
}

#[test]
fn hud_margin_defaults_to_twenty_pixels_for_new_and_old_settings() {
  assert_eq!(Appearance::default().hud_margin, 20.0);
  let appearance: Appearance = serde_json::from_str("{}").unwrap();
  assert_eq!(appearance.hud_margin, 20.0, "settings written before the margin option must keep the default");
}

#[test]
fn legacy_lane_color_arrays_still_deserialize() {
  let appearance: Appearance = serde_json::from_str(r#"{"lane_colors":[[0.1,0.2,0.3],null]}"#).unwrap();
  assert_eq!(appearance.lane_colors.overrides, vec![Some([0.1, 0.2, 0.3]), None]);
  assert_eq!(appearance.lane_colors.solid, None);
  assert_eq!(appearance.note_colors, LaneColorSet::default());
}

#[test]
fn note_kind_solid_color_overrides_per_lane_colors() {
  use crate::chart::NoteKind::*;
  let mut appearance = Appearance::default();
  let lane_color = appearance.effective_note_color(2, 4, Hit);
  appearance.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
  assert_eq!(appearance.effective_note_color(2, 4, Hit), [0.9, 0.1, 0.2]);
  assert_ne!(appearance.effective_note_color(2, 4, Hit), lane_color);
  assert_eq!(appearance.effective_note_color(0, 4, Pass), appearance.note_color(0, 4));
  appearance.note_hit_colors.clear();
  assert_eq!(appearance.effective_note_color(2, 4, Hit), lane_color);
}

#[test]
fn note_kind_and_lane_colors_compose_per_note() {
  use crate::chart::NoteKind::*;
  let mut appearance = Appearance::default();
  appearance.note_colors.set_override(1, [0.1, 0.2, 0.3]);
  appearance.note_hit_colors.solid = Some([0.9, 0.1, 0.2]);
  appearance.note_hold_colors.set_override(1, [0.3, 0.9, 0.4]);
  // Hit is solid everywhere, hold is custom only in lane 1, pass follows lanes.
  assert_eq!(appearance.effective_note_color(0, 4, Hit), [0.9, 0.1, 0.2]);
  assert_eq!(appearance.effective_note_color(1, 4, Hit), [0.9, 0.1, 0.2]);
  assert_eq!(appearance.effective_note_color(1, 4, Hold), [0.3, 0.9, 0.4]);
  assert_eq!(appearance.effective_note_color(1, 4, Pass), [0.1, 0.2, 0.3]);
  assert_eq!(appearance.effective_note_color(0, 4, Hold), appearance.note_color(0, 4));
}

#[test]
fn legacy_note_kind_colors_are_read_into_the_sets() {
  let appearance: Appearance = serde_json::from_str(r#"{"note_pass_color":[0.1,0.2,0.3],"note_hit_color":[0.4,0.5,0.6],"note_hold_color":null}"#).unwrap();
  assert_eq!(appearance.legacy_note_pass_color, Some([0.1, 0.2, 0.3]));
  assert_eq!(appearance.legacy_note_hit_color, Some([0.4, 0.5, 0.6]));
  assert_eq!(appearance.legacy_note_hold_color, None);
  assert!(appearance.note_pass_colors.is_auto());
}

#[test]
fn lane_color_categories_are_independent_and_support_solid_colors() {
  let mut appearance = Appearance::default();
  appearance.note_colors.set_override(1, [0.1, 0.2, 0.3]);
  assert_eq!(appearance.note_color(1, 4), [0.1, 0.2, 0.3]);
  assert_ne!(appearance.lane_color(1, 4), [0.1, 0.2, 0.3]);
  appearance.key_colors.solid = Some([0.9, 0.8, 0.7]);
  assert_eq!(appearance.key_color(3, 4), [0.9, 0.8, 0.7]);
  assert_eq!(appearance.key_color(0, 4), [0.9, 0.8, 0.7]);
}

#[test]
fn background_progress_follows_the_pause_and_loop_options() {
  let mut params = Params::default();
  assert!(background_progress_needed(&params, Screen::Game));
  assert!(!background_progress_needed(&params, Screen::Menu));
  // A finished run without the loop option stays on the result screen.
  assert!(!background_progress_needed(&params, Screen::Result));

  params.loop_song = true;
  // The result screen keeps ticking as soon as the loop is armed, including
  // the frame that clears the result and requests the next run.
  assert!(background_progress_needed(&params, Screen::Result));

  params.background_pause = true;
  assert!(!background_progress_needed(&params, Screen::Game));
  // The loop is about the result flow; the pause option only pauses a song.
  assert!(background_progress_needed(&params, Screen::Result));
}

#[test]
fn video_resolution_caps_follow_the_screen_and_explicit_limits() {
  let appearance = Appearance::default();
  assert_eq!(appearance.background_fit, BackgroundFit::Cover);
  assert_eq!(appearance.video_resolution, VideoResolution::Screen);
  assert_eq!(VideoResolution::Screen.max_edge(2560), Some(2560));
  assert_eq!(VideoResolution::Hd720.max_edge(2560), Some(1280));
  assert_eq!(VideoResolution::Hd1080.max_edge(2560), Some(1920));
  assert_eq!(VideoResolution::Qhd1440.max_edge(2560), Some(2560));
  assert_eq!(VideoResolution::Uhd2160.max_edge(2560), Some(3840));
  assert_eq!(VideoResolution::Source.max_edge(2560), None);
}

#[test]
fn screen_info_follows_the_monitor_hosting_the_window() {
  use bevy::ecs::system::RunSystemOnce;

  let mut world = World::new();
  world.init_resource::<ScreenInfo>();
  let monitor = world.spawn(Monitor { name: None, physical_width: 2560, physical_height: 1600, physical_position: IVec2::ZERO, refresh_rate_millihertz: None, scale_factor: 1.0, video_modes: vec![] }).id();
  world.spawn((Window::default(), PrimaryWindow, OnMonitor(monitor)));
  world.run_system_once(update_screen_info).unwrap();
  assert_eq!(world.resource::<ScreenInfo>().max_edge, 2560);

  // Without a monitor relation the conservative 1080p fallback is used.
  let mut orphan = World::new();
  orphan.init_resource::<ScreenInfo>();
  orphan.spawn((Window::default(), PrimaryWindow));
  orphan.run_system_once(update_screen_info).unwrap();
  assert_eq!(orphan.resource::<ScreenInfo>().max_edge, 1920);
}

#[test]
fn background_state_deactivates_the_camera_on_focus_loss_and_occlusion() {
  use bevy::ecs::message::Messages;
  use bevy::ecs::system::RunSystemOnce;

  let mut world = World::new();
  world.init_resource::<BackgroundState>();
  world.init_resource::<Messages<WindowOccluded>>();
  let window = world.spawn((Window::default(), PrimaryWindow)).id();
  let camera = world.spawn((Camera::default(), Camera2d)).id();

  world.run_system_once(update_background_state).unwrap();
  assert!(!world.resource::<BackgroundState>().inactive);
  assert!(world.get::<Camera>(camera).unwrap().is_active);

  world.get_mut::<Window>(window).unwrap().focused = false;
  world.run_system_once(update_background_state).unwrap();
  assert!(world.resource::<BackgroundState>().is_background());
  assert!(!world.resource::<BackgroundState>().catching_up());
  assert!(world.get::<Camera>(camera).unwrap().is_active);

  world.get_mut::<Window>(window).unwrap().focused = true;
  world.write_message(WindowOccluded { window, occluded: true });
  world.run_system_once(update_background_state).unwrap();
  assert!(world.resource::<BackgroundState>().is_background());
  assert!(!world.get::<Camera>(camera).unwrap().is_active);

  world.write_message(WindowOccluded { window, occluded: false });
  world.run_system_once(update_background_state).unwrap();
  assert!(!world.resource::<BackgroundState>().is_background());
  assert!(world.resource::<BackgroundState>().catching_up());
  // The returning frame is rendered in the same update, after every visible
  // system has rebuilt its state, so the camera is enabled immediately.
  assert!(world.get::<Camera>(camera).unwrap().is_active);

  // The catch-up marker is consumed by the following frame even though the
  // window stays active, so the UI systems run once and then settle down.
  world.run_system_once(update_background_state).unwrap();
  assert!(!world.resource::<BackgroundState>().is_background());
  assert!(!world.resource::<BackgroundState>().catching_up());
  assert!(world.get::<Camera>(camera).unwrap().is_active);
}
