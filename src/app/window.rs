use std::time::Duration;

use bevy::prelude::*;
use bevy::window::{FileDragAndDrop, Monitor, OnMonitor, PrimaryWindow, WindowOccluded};
use bevy::winit::{UpdateMode, WinitSettings};

use super::{AppData, Screen};
use crate::game::{Gameplay, clock_running};
use crate::video::VideoState;

/// Physical size of the display currently hosting the main window. Updated
/// every frame so the "屏幕大小" decode option follows monitor changes.
#[derive(Resource, Debug, Clone, Copy)]
pub struct ScreenInfo {
  /// Longest physical edge of the monitor, in pixels.
  pub max_edge: u32,
}

impl Default for ScreenInfo {
  fn default() -> Self { Self { max_edge: 1920 } }
}

pub fn update_screen_info(windows: Query<&OnMonitor, With<PrimaryWindow>>, monitors: Query<&Monitor>, mut info: ResMut<ScreenInfo>) {
  let max_edge = windows.single().ok().and_then(|on_monitor| monitors.get(on_monitor.0).ok()).map(|monitor| monitor.physical_width.max(monitor.physical_height)).filter(|edge| *edge > 1).unwrap_or(1920);
  // Writing the same value would mark the resource changed and wake every
  // consumer (background restart check) on every frame.
  if info.max_edge != max_edge {
    info.max_edge = max_edge;
  }
}
use crate::config::Params;

/// Whether the window is currently in the background. While inactive, the main
/// camera is switched off so no frame is rendered or presented; gameplay keeps
/// running unless the separate "后台暂停" option pauses it.
#[derive(Resource, Default)]
pub struct BackgroundState {
  pub inactive: bool,
  /// Last occlusion flag reported by the window backend. Minimized or fully
  /// covered windows are treated as background even when they still own focus.
  occluded: bool,
  /// Set for the first frame after the window becomes active again. The camera
  /// is already re-enabled on that frame, so the frame is presented complete;
  /// the marker only tells catch-up-sensitive systems (the video seek and the
  /// automatic background pause) that the clock moved while nothing was
  /// presented.
  resumed: bool,
}

impl BackgroundState {
  pub fn is_background(&self) -> bool { self.inactive }

  /// True on the first frame after the window returned from the background.
  pub fn catching_up(&self) -> bool { self.resumed }
}

/// Tracks window focus / occlusion and toggles the gameplay camera. Without an
/// active camera Bevy skips acquiring a swap-chain texture and submits no draw
/// calls, which is the strongest rendering suspension available to a desktop
/// Bevy app.
///
/// The camera is switched back on in the same `First` update that observes the
/// return. Every visible system runs later in that same frame, before render,
/// so the first picture the player sees after returning is rebuilt in one
/// frame instead of an extra hidden catch-up frame.
pub fn update_background_state(windows: Query<(Entity, &Window), With<PrimaryWindow>>, mut occluded_events: MessageReader<WindowOccluded>, mut state: ResMut<BackgroundState>, mut cameras: Query<&mut Camera, With<Camera2d>>) {
  let Ok((entity, window)) = windows.single() else { return };
  let was_inactive = state.inactive;
  // The marker only covers one frame: clear the previous return before looking
  // at this frame's focus state. Doing it here (in `First`, before any UI or
  // gameplay system) means the catch-up systems still see it later this frame,
  // while the next frame starts from a clean slate.
  state.resumed = false;
  for event in occluded_events.read() {
    if event.window == entity {
      state.occluded = event.occluded;
    }
  }
  // Focus is authoritative on Wayland, where the compositor does not report
  // occlusion; X11 and some desktop WMs additionally report WindowOccluded,
  // which also covers windows that are covered but still own focus.
  let inactive = !window.focused || state.occluded;
  if was_inactive == inactive {
    return;
  }
  state.inactive = inactive;
  state.resumed = !inactive;
  for mut camera in &mut cameras {
    camera.is_active = !inactive;
  }
}

/// Writes settings a short moment after the last change, so dragging a slider
/// does not hammer the disk on every frame.
#[derive(Resource, Default)]
pub struct ConfigSync {
  /// Last snapshot written to disk. Comparing it directly avoids serializing
  /// the whole settings object on every frame a UI panel marks `AppData`
  /// changed just by holding a mutable handle to it.
  saved: Option<crate::config::Settings>,
  debounce: f32,
  pub error: Option<String>,
}

/// Skips the settings serializer on idle frames while still letting a pending
/// debounce finish after the last edit.
pub fn settings_need_sync(data: Res<AppData>, sync: Res<ConfigSync>) -> bool { data.is_changed() || sync.debounce > 0.0 }

pub fn persist_settings(time: Res<Time>, data: Res<AppData>, mut sync: ResMut<ConfigSync>) {
  let unchanged = sync.saved.as_ref().is_some_and(|saved| saved.params == data.params && saved.appearance == data.appearance && saved.songs == data.songs);
  if unchanged {
    sync.debounce = 0.0;
    return;
  }
  if sync.debounce <= 0.0 {
    sync.debounce = 0.6;
  }
  sync.debounce -= time.delta_secs();
  if sync.debounce > 0.0 {
    return;
  }
  let settings = crate::config::SettingsRef { version: crate::config::SETTINGS_VERSION, params: &data.params, appearance: &data.appearance, songs: &data.songs };
  match crate::config::save_settings(&settings) {
  Ok(()) => {
    sync.saved = Some(crate::config::Settings { version: crate::config::SETTINGS_VERSION, params: data.params.clone(), appearance: data.appearance.clone(), songs: data.songs.clone() });
    sync.error = None;
  }
  Err(error) => sync.error = Some(error),
  }
}

#[derive(Resource, Default)]
pub struct FpsCounter {
  pub smoothed: f32,
}

/// Run condition for systems that only produce visible output. In the
/// background the whole scene is frozen (or keeps progressing with rendering
/// skipped), so rebuilding sprites, HUD text and egui layouts is wasted work.
/// They run again on the focus-return frame, before that same frame is rendered
/// and presented, so the first visible frame after returning is complete.
pub fn window_visible(background: Res<BackgroundState>) -> bool { !background.inactive }

/// The inverse of [`window_visible`], for systems that only run while the
/// window is in the background (such as keeping a song video's decoder fed).
pub fn window_background(background: Res<BackgroundState>) -> bool { background.inactive }

/// Whether the app must keep ticking while the window is in the background.
/// An unpaused gameplay run keeps advancing (chart, audio clock, misses and
/// restart logic), and a looping result screen needs to reach its automatic
/// restart even without focus. Menus and paused songs are static until the
/// window returns, so winit can sleep.
pub fn background_progress_needed(params: &Params, screen: Screen) -> bool {
  match screen {
  Screen::Game => !params.background_pause,
  // Ignore whether the result is currently populated: the loop clears it on
  // the frame it requests the restart, and letting winit sleep between that
  // request and the state transition would stall the next run indefinitely.
  Screen::Result => params.loop_song,
  Screen::Menu => false,
  }
}

/// While the background-pause option is on, the app no longer needs the
/// default 60 Hz unfocused tick: the song is paused and no frame is presented,
/// so keep the winit wait long until focus (a window event) returns. With the
/// option off the game keeps advancing; the audio clock drives the chart clock, so chart
/// timing is unaffected while the update count drops. A running song video
/// needs a near-frame-rate tick so its decoder can follow the clock; without
/// one the return frame would have to seek through the hidden stretch.
pub fn sync_background_update_mode(data: Res<AppData>, screen: Res<State<Screen>>, video: NonSend<VideoState>, game: Option<Res<Gameplay>>, mut winit: ResMut<WinitSettings>) {
  let needs_progress = background_progress_needed(&data.params, *screen.get());
  // A running song video is pumped while the window is hidden, so its first
  // frame after returning is current. That needs roughly a frame-rate tick;
  // menus and paused songs keep the much cheaper 100 ms cadence.
  let video_progress = data.params.background_video_preload && video.playing() && game.as_deref().is_some_and(clock_running);
  let desired = if needs_progress { UpdateMode::reactive_low_power(Duration::from_millis(if video_progress { 33 } else { 100 })) } else { UpdateMode::reactive_low_power(Duration::from_secs(3600)) };
  if winit.unfocused_mode != desired {
    winit.unfocused_mode = desired;
  }
}

pub fn update_fps(time: Res<Time>, mut fps: ResMut<FpsCounter>) {
  let dt = time.delta_secs();
  if dt > 1e-6 {
    let instant = 1.0 / dt;
    fps.smoothed = if fps.smoothed <= 0.0 { instant } else { fps.smoothed * 0.9 + instant * 0.1 };
  }
}

pub fn handle_drops(mut reader: MessageReader<FileDragAndDrop>, mut data: ResMut<AppData>, screen: Res<State<Screen>>) {
  if *screen.get() != Screen::Menu {
    return;
  }
  for event in reader.read() {
    if let FileDragAndDrop::DroppedFile { path_buf, .. } = event {
      data.begin_load(path_buf.clone());
    }
  }
}
