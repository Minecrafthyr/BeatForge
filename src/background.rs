//! Default background shown behind the menu and gameplay.
//!
//! The bundled image is used unless the user points the setting at another
//! image, animated GIF or video. Custom sources are decoded through ffmpeg and
//! looped, so all supported kinds share one pipeline.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::TryRecvError;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::app::{AppData, BackgroundFit, BackgroundState, ScreenInfo};
use crate::game::{Gameplay, clock_running};
use crate::loader::VideoProbe;
use crate::textures::Textures;
use crate::video::{FramePipe, SourceKind, VideoSize, VideoState, hardware_decoding};

/// Configured when the background field still points at the bundled image.
pub const DEFAULT_BACKGROUND_PATH: &str = "assets/backgrounds/default.jpg";
/// Fixed dimming for image / custom backgrounds. The old brightness option is
/// gone, but the bundled art stays comfortably behind the UI.
pub const BACKGROUND_BRIGHTNESS: f32 = 0.32;
const IMAGE_SIZE: Vec2 = Vec2::new(1920.0, 1084.0);
const BACKGROUND_Z: f32 = -980.0;
const CUSTOM_Z: f32 = -970.0;
/// Draws the black bars of the "完整显示" fit mode below every media layer.
const LETTERBOX_Z: f32 = -990.0;
const FALLBACK_AREA: Vec2 = Vec2::new(1280.0, 800.0);
/// Fallback decode size when a source reports no usable dimensions.
const CUSTOM_WIDTH: u32 = 1280;
const CUSTOM_HEIGHT: u32 = 720;
const CUSTOM_FPS: f32 = 60.0;

#[derive(Component)]
pub struct DefaultBackground;

/// Opaque letterbox behind media shown with [`BackgroundFit::Contain`].
#[derive(Component)]
pub struct Letterbox;

/// Absolute path of the bundled background in this installation.
pub fn bundled_default_path() -> &'static Path {
  static PATH: OnceLock<PathBuf> = OnceLock::new();
  PATH.get_or_init(|| {
    let current = std::env::current_dir().ok().map(|directory| directory.join(DEFAULT_BACKGROUND_PATH)).filter(|path| path.is_file());
    current.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DEFAULT_BACKGROUND_PATH))
  })
}

/// True when `path` names the bundled default image (the default setting). An
/// empty path is *not* the bundled default; it means a transparent background.
pub fn is_bundled_default(path: &str) -> bool {
  let path = path.trim();
  if path.is_empty() {
    return false;
  }
  path == DEFAULT_BACKGROUND_PATH || Path::new(path) == bundled_default_path()
}

/// Spawns the bundled background sprite once; the image itself streams in via
/// the asset server. Custom backgrounds live in [`CustomBackground`].
pub fn spawn_background(mut commands: Commands, textures: Res<Textures>) {
  commands.spawn((
    Sprite { image: textures.background.clone(), custom_size: Some(IMAGE_SIZE), color: Color::srgb(BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS), ..default() },
    Transform::from_xyz(0.0, 0.0, BACKGROUND_Z),
    DefaultBackground,
  ));
  commands.spawn((Sprite::from_color(Color::BLACK, Vec2::splat(10_000.0)), Transform::from_xyz(0.0, 0.0, LETTERBOX_Z), Visibility::Hidden, Letterbox));
}

/// Returns a size that covers `area` while preserving `aspect`.
pub fn cover_size(area: Vec2, aspect: f32) -> Vec2 {
  let aspect = aspect.max(0.01);
  if area.x / area.y.max(0.01) > aspect { Vec2::new(area.x, area.x / aspect) } else { Vec2::new(area.y * aspect, area.y) }
}

/// Returns a size that fits entirely inside `area` while preserving `aspect`.
pub fn contain_size(area: Vec2, aspect: f32) -> Vec2 {
  let aspect = aspect.max(0.01);
  if area.x / area.y.max(0.01) > aspect { Vec2::new(area.y * aspect, area.y) } else { Vec2::new(area.x, area.x / aspect) }
}

pub fn fit_size(area: Vec2, aspect: f32, fit: BackgroundFit) -> Vec2 {
  match fit {
  BackgroundFit::Cover => cover_size(area, aspect),
  BackgroundFit::Contain => contain_size(area, aspect),
  }
}

fn camera_area(projections: &Query<&Projection, With<Camera2d>>) -> Vec2 {
  projections.iter().find_map(|projection| if let Projection::Orthographic(ortho) = projection { Some(ortho.area.size()) } else { None }).filter(|size| size.x > 1.0 && size.y > 1.0).unwrap_or(FALLBACK_AREA)
}

/// Keeps the bundled background centered and scaled with the configured fit,
/// and hides it while a song's video owns the background or a custom background
/// has produced a frame. Also toggles the letterbox bars used by contain mode. The video test uses the live decoder rather than the
/// last presented frame: a paused song keeps its frozen video frame on screen,
/// and the cover art must not flash in behind it.
pub fn update_background(
  data: Res<AppData>, projections: Query<&Projection, With<Camera2d>>, video: NonSend<VideoState>, custom: NonSend<CustomBackground>, mut backgrounds: Query<(&mut Sprite, &mut Visibility), (With<DefaultBackground>, Without<Letterbox>)>,
  mut letterboxes: Query<&mut Visibility, (With<Letterbox>, Without<DefaultBackground>)>,
) {
  let area = camera_area(&projections);
  let fit = data.appearance.background_fit;
  let enabled = is_bundled_default(&data.appearance.background_path) && !video.playing() && !custom.show();
  for (mut sprite, mut visibility) in &mut backgrounds {
    sprite.custom_size = Some(fit_size(area, IMAGE_SIZE.x / IMAGE_SIZE.y, fit));
    sprite.color = Color::srgb(BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS);
    *visibility = if enabled { Visibility::Visible } else { Visibility::Hidden };
  }
  // Contain mode leaves parts of the window uncovered; paint those with an
  // opaque letterbox instead of showing the desktop through the transparent
  // window.
  let letterbox = fit == BackgroundFit::Contain && (enabled || custom.show() || video.playing());
  for mut visibility in &mut letterboxes {
    *visibility = if letterbox { Visibility::Visible } else { Visibility::Hidden };
  }
}

struct ActiveBackground {
  pipe: FramePipe,
  path: PathBuf,
  kind: SourceKind,
  texture: Handle<Image>,
  sprite: Entity,
  size: VideoSize,
  next_index: u64,
  visible: bool,
  /// Whether the current pipe uses the hardware decoder.
  hardware: bool,
  /// Whether the current pipe delivered any frame; a hardware decoder that
  /// dies before its first frame is retried on the CPU.
  received: bool,
  /// Set once a still image or the end of a video produced its last frame.
  finished: bool,
}

/// One background path together with the decode budget it was opened with, so
/// changing the resolution option restarts the decoder.
#[derive(Clone, PartialEq, Eq)]
struct BackgroundRequest {
  path: PathBuf,
  max_edge: Option<u32>,
}

/// Non-send resource owning the optional custom background decoder.
#[derive(Default)]
pub struct CustomBackground {
  requested: Option<BackgroundRequest>,
  active: Option<ActiveBackground>,
  /// Wall time consumed by the frame clock. It accumulates rendered wall time
  /// so the loop can be frozen while a paused song sits in front of it.
  elapsed: f32,
  pub message: Option<String>,
}

impl CustomBackground {
  pub fn show(&self) -> bool { self.active.as_ref().is_some_and(|active| active.visible) }

  fn stop(&mut self, commands: &mut Commands) {
    if let Some(active) = self.active.take() {
      commands.entity(active.sprite).despawn();
    }
  }

  fn start(&mut self, commands: &mut Commands, images: &mut Assets<Image>, path: PathBuf, max_edge: Option<u32>, hardware: bool) {
    // Probe before opening the pipe so the texture matches the source's
    // displayed dimensions and aspect ratio. Images, GIFs and videos all work;
    // only sources beyond the decode budget are scaled down. The same probe
    // reports whether the source decodes to a single frame.
    let fallback = VideoSize::new(CUSTOM_WIDTH, CUSTOM_HEIGHT);
    let probe = crate::loader::probe_video(&path);
    let size = probe.map(|probe| VideoSize::new(probe.width, probe.height)).unwrap_or(fallback).decode(max_edge);
    let extension = path.extension().and_then(OsStr::to_str).map(str::to_ascii_lowercase).unwrap_or_default();
    let kind = if is_still_image(probe) { SourceKind::Still } else { SourceKind::Loop };
    // Animated GIFs are a software codec; trying the GPU first would only add
    // a failed decoder start to every wallpaper load.
    let hardware = kind == SourceKind::Loop && extension != "gif" && hardware && hardware_decoding();
    let Some(pipe) = FramePipe::spawn(&path, 0.0, size, kind, hardware) else {
      self.message = Some(format!("无法打开背景：{}", path.display()));
      return;
    };
    // The first decoded frame fills this texture; allocating a zeroed frame
    // here would only double the startup memory for a large wallpaper.
    let texture = images.add(Image::new_uninit(Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Bgra8UnormSrgb, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
    let sprite = commands
      .spawn((Sprite { image: texture.clone(), custom_size: Some(Vec2::new(size.width as f32, size.height as f32)), color: Color::WHITE, ..default() }, Transform::from_xyz(0.0, 0.0, CUSTOM_Z), Visibility::Hidden, CustomBackgroundSprite))
      .id();
    self.active = Some(ActiveBackground { pipe, path, kind, texture, sprite, size, next_index: 0, visible: false, hardware, received: false, finished: false });
    self.elapsed = 0.0;
    self.message = None;
  }

  /// `delta` is the frame time to add to the loop clock; pass 0.0 while the
  /// scene in front of the background is paused so an animated background
  /// freezes along with the song instead of playing on behind it.
  fn update_frames(&mut self, images: &mut Assets<Image>, area: Vec2, enabled: bool, delta: f32, fit: BackgroundFit, sprites: &mut Query<(&mut Sprite, &mut Visibility), With<CustomBackgroundSprite>>) {
    let Some(active) = &mut self.active else { return };
    self.elapsed += delta;
    let target = (self.elapsed * CUSTOM_FPS) as u64;
    let mut newest = None;
    if !active.finished {
      while active.next_index <= target {
        match active.pipe.try_next() {
        Ok(frame) => {
          active.next_index += 1;
          active.received = true;
          newest = Some(frame);
        }
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => {
          if !active.received && active.hardware {
            // The GPU rejected this codec; restart the wallpaper on the CPU
            // at the current loop position instead of leaving it blank.
            active.hardware = false;
            if let Some(pipe) = FramePipe::spawn(&active.path, self.elapsed, active.size, active.kind, false) {
              active.pipe = pipe;
              active.received = false;
              active.next_index = target;
              break;
            }
          }
          active.finished = true;
          active.next_index = target + 1;
          break;
        }
        }
      }
    }
    if let Some(frame) = newest
      && let Some(mut image) = images.get_mut(&active.texture)
    {
      if let Some(old) = image.data.replace(frame) {
        active.pipe.recycle(old);
      }
      active.visible = true;
    }
    let visible = enabled && active.visible;
    if let Ok((mut sprite, mut visibility)) = sprites.get_mut(active.sprite) {
      sprite.custom_size = Some(fit_size(area, active.size.aspect(), fit));
      sprite.color = Color::srgb(BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS, BACKGROUND_BRIGHTNESS);
      *visibility = if visible { Visibility::Visible } else { Visibility::Hidden };
    }
  }
}

#[derive(Component)]
pub struct CustomBackgroundSprite;

/// Frame time for background animation. A wallpaper video or GIF has no song
/// clock of its own, so it must be frozen explicitly while a paused song is on
/// screen; otherwise it keeps playing under the pause overlay.
fn animation_delta(wall: f32, game: Option<&Gameplay>) -> f32 { if game.is_some_and(|game| !clock_running(game)) { 0.0 } else { wall } }

/// Applies the configured background path and advances the custom frame stream.
/// The loop follows the same clock as the gameplay video: it keeps running on
/// the menus and results but freezes while a paused song is on screen.
pub fn update_custom_background(
  time: Res<Time>, background: Res<BackgroundState>, data: Res<AppData>, screen: Res<ScreenInfo>, projections: Query<&Projection, With<Camera2d>>, video: NonSend<VideoState>, game: Option<Res<Gameplay>>, mut custom: NonSendMut<CustomBackground>,
  mut commands: Commands, mut images: ResMut<Assets<Image>>, mut sprites: Query<(&mut Sprite, &mut Visibility), With<CustomBackgroundSprite>>,
) {
  if background.inactive {
    return;
  }
  // A song video covers the custom wallpaper completely (it is drawn above it)
  // and runs its own ffmpeg decoder. Stop the hidden wallpaper decoder instead
  // of letting both decoders queue full-resolution frames; the requested path
  // is remembered implicitly by restarting once the video is gone.
  if video.playing() {
    if custom.requested.is_some() {
      custom.stop(&mut commands);
      custom.requested = None;
    }
    return;
  }
  let max_edge = data.appearance.video_resolution.max_edge(screen.max_edge);
  // Compare against the live request without materializing a `PathBuf` every
  // frame; only an actual change needs to stop or restart the decoder.
  let path = data.appearance.background_path.trim();
  let wanted = (!path.is_empty() && !is_bundled_default(path)).then_some(path);
  let unchanged = match (&custom.requested, wanted) {
  (None, None) => true,
  (Some(request), Some(path)) => request.max_edge == max_edge && request.path == Path::new(path),
  _ => false,
  };
  if !unchanged {
    custom.stop(&mut commands);
    custom.requested = wanted.map(|path| BackgroundRequest { path: PathBuf::from(path), max_edge });
    if let Some(request) = custom.requested.clone() {
      custom.start(&mut commands, &mut images, request.path, request.max_edge, data.params.hardware_decode);
    }
  }
  let area = camera_area(&projections);
  let enabled = !video.playing();
  let delta = animation_delta(time.delta_secs(), game.as_deref());
  custom.update_frames(&mut images, area, enabled, delta, data.appearance.background_fit, &mut sprites);
}

/// Whether the probed source is a single-frame image, so it decodes once
/// instead of looping. Detection uses ffprobe's stream and demuxer metadata
/// rather than the path's extension, which may be missing or wrong.
fn is_still_image(probe: Option<VideoProbe>) -> bool { probe.is_some_and(|probe| probe.still) }

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bundled_default_is_recognized_but_empty_is_transparent() {
    assert!(is_bundled_default(DEFAULT_BACKGROUND_PATH));
    assert!(!is_bundled_default(""));
    assert!(!is_bundled_default("  "));
    assert!(!is_bundled_default("/tmp/another-wallpaper.png"));
    assert!(bundled_default_path().ends_with(DEFAULT_BACKGROUND_PATH));
  }

  #[test]
  fn fit_modes_cover_or_contain_the_window() {
    let area = Vec2::new(1280.0, 800.0);
    // A 16:9 picture covers the wider window and leaves black bars above and
    // below only in contain mode.
    assert_eq!(fit_size(area, 16.0 / 9.0, BackgroundFit::Cover), Vec2::new(1422.2223, 800.0));
    assert_eq!(fit_size(area, 16.0 / 9.0, BackgroundFit::Contain), Vec2::new(1280.0, 720.0));
    // A portrait picture covers by height and contains by height as well.
    assert_eq!(fit_size(area, 9.0 / 16.0, BackgroundFit::Cover), Vec2::new(1280.0, 2275.5557));
    assert_eq!(fit_size(area, 9.0 / 16.0, BackgroundFit::Contain), Vec2::new(450.0, 800.0));
  }

  #[test]
  fn a_paused_song_freezes_the_animated_background() {
    // Menus and a running song animate on wall time.
    assert_eq!(animation_delta(0.016, None), 0.016);
    assert_eq!(animation_delta(0.016, Some(&Gameplay::synthetic())), 0.016);
    // Every frozen gameplay state holds the wallpaper frame still.
    for game in [Gameplay::synthetic_with(true, false, false), Gameplay::synthetic_with(false, true, false), Gameplay::synthetic_with(false, false, true)] {
      assert_eq!(animation_delta(0.016, Some(&game)), 0.0);
    }
  }
}
