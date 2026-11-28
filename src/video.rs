//! Video background playback through an ffmpeg rawvideo pipe.
//!
//! Frames are decoded at the source's own aspect ratio and only scaled down
//! to the configured decode budget, then selected against the audio clock, so
//! a slow decoder simply drops frames instead of desynchronising gameplay.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Used when a source reports no usable dimensions.
const FALLBACK_WIDTH: u32 = 960;
const FALLBACK_HEIGHT: u32 = 540;
/// Hard ceiling for the "原始" option; larger frames cannot be uploaded as one
/// texture on common GPUs and would exhaust memory long before that.
const MAX_TEXTURE_EDGE: u32 = 8192;
const VIDEO_FPS: f32 = 30.0;
/// Frames the decoder may buffer ahead of the playhead. Each frame is a full
/// RGBA buffer, so a deep queue is expensive; two frames (~66 ms at 30 fps)
/// already absorb short render stalls, and every extra slot costs a full frame.
const FRAME_QUEUE: usize = 2;
/// A resumed video seeks even when the clock moved by a single frame; steady
/// playback only restarts the decoder once it has fallen a full second behind,
/// which a merely slow decoder should never trigger.
const RESUME_SEEK_FRAMES: u64 = 0;
const DRIFT_SEEK_FRAMES: u64 = 30;

/// Pixel dimensions of a decoded video frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSize {
  pub width: u32,
  pub height: u32,
}

impl VideoSize {
  pub fn new(width: u32, height: u32) -> Self { if width == 0 || height == 0 { Self { width: FALLBACK_WIDTH, height: FALLBACK_HEIGHT } } else { Self { width, height } } }

  pub fn aspect(self) -> f32 { self.width as f32 / self.height.max(1) as f32 }

  /// Keeps the source aspect ratio while bounding the decoded texture size.
  /// Small sources stay untouched; oversized ones are scaled down to `max_edge`
  /// (the longest side). `None` keeps the source size up to the texture limit.
  pub fn decode(self, max_edge: Option<u32>) -> Self {
    let max_edge = max_edge.unwrap_or(MAX_TEXTURE_EDGE).max(2);
    let longest = self.width.max(self.height);
    if longest <= max_edge {
      return self;
    }
    let scale = max_edge as f32 / longest as f32;
    Self { width: ((self.width as f32 * scale).round() as u32).max(2), height: ((self.height as f32 * scale).round() as u32).max(2) }
  }
}

#[derive(Default)]
pub struct VideoState {
  active: Option<ActiveVideo>,
  pub message: Option<String>,
}

struct ActiveVideo {
  child: Child,
  frames: Receiver<Vec<u8>>,
  path: PathBuf,
  texture: Handle<Image>,
  sprite: Entity,
  /// Displayed dimensions of the source, before the decode budget.
  source: VideoSize,
  size: VideoSize,
  next_index: u64,
  visible: bool,
  /// Whether the clock was running on the previous update. A resume after any
  /// frozen state triggers a seek so the picture never replays the gap.
  was_playing: bool,
}

#[derive(Component)]
pub struct VideoSprite;

impl Drop for ActiveVideo {
  fn drop(&mut self) {
    _ = self.child.kill();
    _ = self.child.wait();
  }
}

/// Frame index the pipeline advances towards, derived from the song clock.
/// While the clock is not advancing (paused, resuming, finished, or still in
/// the intro countdown) this is `None`, so no frames are pulled or uploaded and
/// the last presented frame stays on screen.
fn target_frame(song_time: f32, playing: bool) -> Option<u64> { playing.then(|| (song_time.max(0.0) * VIDEO_FPS) as u64) }

/// Pulls frames until the pipe catches up with `target`. Returns the newest
/// frame taken, if any.
fn drain(active: &mut ActiveVideo, target: u64) -> Option<Vec<u8>> {
  let mut newest = None;
  loop {
    if active.next_index > target {
      break;
    }
    match active.frames.try_recv() {
    Ok(frame) => {
      active.next_index += 1;
      newest = Some(frame);
    }
    Err(TryRecvError::Empty) => break,
    Err(TryRecvError::Disconnected) => {
      // The pipe ended early; remember where the clock is so a resume does not
      // try to skip a frame that will never arrive.
      active.next_index = target + 1;
      break;
    }
    }
  }
  newest
}

/// Whether the decoder must jump to `target` instead of decoding towards it.
/// After a pause the queued frames sit at the pause point, so catching up would
/// replay the whole gap; seeking presents the right moment immediately.
/// Whether the clock counted as running for the update about to happen. The
/// suspension holds the clock, so a resume after the window returned would
/// otherwise look like steady playback and decode the whole gap.
fn played_before(was_playing: bool, resumed: bool) -> bool { was_playing && !resumed }

fn should_seek(resumed: bool, next_index: u64, target: u64) -> bool {
  let lag = target.saturating_sub(next_index);
  if resumed { lag > RESUME_SEEK_FRAMES } else { lag > DRIFT_SEEK_FRAMES }
}

impl ActiveVideo {
  /// Rebuilds the texture and decoder for a new decode budget while keeping the
  /// current playback position.
  fn resize(&mut self, commands: &mut Commands, images: &mut Assets<Image>, size: VideoSize, start_frame: u64) {
    let Some((child, frames)) = spawn_ffmpeg(&self.path, start_frame as f32 / VIDEO_FPS, size) else { return };
    _ = self.child.kill();
    _ = self.child.wait();
    commands.entity(self.sprite).despawn();
    // `new_uninit` skips the full-size zero buffer: the first decoded frame is
    // uploaded into an empty GPU texture a few frames later, and at large
    // decode sizes that placeholder would otherwise be a wasted allocation.
    let texture = images.add(Image::new_uninit(Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
    let sprite = commands.spawn((Sprite { image: texture.clone(), custom_size: Some(Vec2::new(size.width as f32, size.height as f32)), color: Color::WHITE, ..default() }, Transform::from_xyz(0.0, 0.0, -700.0), Visibility::Hidden, VideoSprite)).id();
    self.child = child;
    self.frames = frames;
    self.texture = texture;
    self.sprite = sprite;
    self.size = size;
    self.next_index = start_frame;
    self.visible = false;
  }

  /// Replaces the decoder with one that starts at `target`, keeping the sprite
  /// and texture (and therefore the currently frozen frame) untouched.
  fn seek(&mut self, target: u64) {
    let seconds = target as f32 / VIDEO_FPS;
    match spawn_ffmpeg(&self.path, seconds, self.size) {
    Some((child, frames)) => {
      _ = self.child.kill();
      _ = self.child.wait();
      self.child = child;
      self.frames = frames;
      self.next_index = target;
    }
    None => {
      // Without a decoder the frozen frame is all that is left; drop the old
      // pipe so its stale, pre-pause frames are never presented as current.
      _ = self.child.kill();
      self.next_index = target + 1;
    }
    }
  }
}

impl VideoState {
  /// Starts playback for a source whose displayed dimensions are `width` and
  /// `height`. Any resolution is accepted; the aspect ratio is preserved and
  /// oversized frames are downscaled to `max_edge`.
  pub fn start(&mut self, commands: &mut Commands, images: &mut Assets<Image>, path: &Path, width: u32, height: u32, max_edge: Option<u32>) {
    if self.active.is_some() {
      return;
    }
    let source = VideoSize::new(width, height);
    let size = source.decode(max_edge);
    let Some((child, frames)) = spawn_ffmpeg(path, 0.0, size) else {
      self.message = Some("无法启动视频解码".into());
      return;
    };
    // `new_uninit` skips the full-size zero buffer: the first decoded frame is
    // uploaded into an empty GPU texture a few frames later, and at large
    // decode sizes that placeholder would otherwise be a wasted allocation.
    let texture = images.add(Image::new_uninit(Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
    let sprite = commands.spawn((Sprite { image: texture.clone(), custom_size: Some(Vec2::new(size.width as f32, size.height as f32)), color: Color::WHITE, ..default() }, Transform::from_xyz(0.0, 0.0, -700.0), Visibility::Hidden, VideoSprite)).id();
    self.active = Some(ActiveVideo { child, frames, path: path.to_path_buf(), texture, sprite, source, size, next_index: 0, visible: false, was_playing: false });
    self.message = None;
  }

  /// Presents the frame for `song_time` while `playing`. A stopped clock never
  /// touches the pipe or the texture, so a paused song keeps its frame still;
  /// the decoder simply blocks on its full frame queue until playback resumes,
  /// and the resume seeks past the paused stretch rather than replaying it.
  /// The sprite still tracks the camera area while frozen, so a window resize
  /// on the pause screen does not leave the last frame uncovered.
  /// `resumed` is true on the first frame after a suspended window returns:
  /// the clock jumped while nothing was presented, so the frozen picture is
  /// stale and the next running clock seeks instead of decoding through it.
  pub fn update(
    &mut self, commands: &mut Commands, images: &mut Assets<Image>, sprites: &mut Query<(&mut Sprite, &mut Visibility), With<VideoSprite>>, area: Vec2, fit: crate::app::BackgroundFit, max_edge: Option<u32>, song_time: f32, playing: bool,
    resumed: bool,
  ) {
    let Some(active) = &mut self.active else { return };
    let desired = active.source.decode(max_edge);
    if played_before(active.was_playing, resumed) && !playing {
      active.was_playing = false;
    }
    if let Some(target) = target_frame(song_time, playing) {
      let resumed = !active.was_playing;
      active.was_playing = true;
      // A changed decode budget resizes the texture on the next playing frame;
      // while paused the frozen frame is left alone until playback resumes.
      if desired != active.size {
        active.resize(commands, images, desired, target);
      } else if should_seek(resumed, active.next_index, target) {
        active.seek(target);
      }
      if let Some(frame) = drain(active, target)
        && let Some(mut image) = images.get_mut(&active.texture)
      {
        image.data = Some(frame);
        active.visible = true;
      }
    } else {
      active.was_playing = false;
    }
    if let Ok((mut sprite, mut visibility)) = sprites.get_mut(active.sprite) {
      sprite.custom_size = Some(crate::background::fit_size(area, active.size.aspect(), fit));
      *visibility = if active.visible { Visibility::Visible } else { Visibility::Hidden };
    }
  }

  /// True while a decoder is running for the current song, i.e. a video is
  /// (or is about to be) presented as the background.
  pub fn playing(&self) -> bool { self.active.is_some() }

  pub fn sprite(&self) -> Option<Entity> { self.active.as_ref().map(|active| active.sprite) }

  pub fn stop(&mut self, commands: &mut Commands) {
    if let Some(mut active) = self.active.take() {
      _ = active.child.kill();
      _ = active.child.wait();
      commands.entity(active.sprite).despawn();
    }
  }
}

/// Spawns a decoder for `path`, starting at source second `start` (`0.0` plays
/// from the beginning). Input seeking keeps the restart cheap enough for a
/// pause/resume. The filter scales to the planned size without cropping, and
/// `setsar=1` makes anamorphic sources use square pixels.
fn spawn_ffmpeg(path: &Path, start: f32, size: VideoSize) -> Option<(Child, Receiver<Vec<u8>>)> {
  let filter = format!("scale={}:{}:flags=lanczos,setsar=1", size.width, size.height);
  let mut command = Command::new("ffmpeg");
  command.args(["-v", "error", "-nostdin"]);
  if start > 0.0 {
    command.args(["-ss", &format!("{start:.3}")]);
  }
  let mut child = command.arg("-i").arg(path).args(["-an", "-vf", &filter, "-r", "30", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
  let mut stdout = child.stdout.take()?;
  let (tx, rx): (SyncSender<Vec<u8>>, Receiver<Vec<u8>>) = sync_channel(FRAME_QUEUE);
  let frame_bytes = (size.width * size.height * 4) as usize;
  std::thread::Builder::new()
    .name("ffmpeg-frames".into())
    .spawn(move || {
      loop {
        let mut frame = vec![0; frame_bytes];
        if stdout.read_exact(&mut frame).is_err() {
          break;
        }
        if tx.send(frame).is_err() {
          break;
        }
      }
    })
    .ok()?;
  Some((child, rx))
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;

  fn active(frames: Receiver<Vec<u8>>, next_index: u64) -> ActiveVideo {
    ActiveVideo {
      child: fake_child(),
      frames,
      path: PathBuf::new(),
      texture: Handle::default(),
      sprite: Entity::PLACEHOLDER,
      source: VideoSize::new(FALLBACK_WIDTH, FALLBACK_HEIGHT),
      size: VideoSize::new(FALLBACK_WIDTH, FALLBACK_HEIGHT),
      next_index,
      visible: false,
      was_playing: true,
    }
  }

  #[test]
  fn decode_size_keeps_the_source_aspect_ratio() {
    let cap = Some(1920);
    assert_eq!(VideoSize::new(640, 360).decode(cap), VideoSize { width: 640, height: 360 });
    assert_eq!(VideoSize::new(1280, 720).decode(cap), VideoSize { width: 1280, height: 720 });
    assert_eq!(VideoSize::new(3840, 2160).decode(cap), VideoSize { width: 1920, height: 1080 });
    assert_eq!(VideoSize::new(2560, 1080).decode(cap), VideoSize { width: 1920, height: 810 });
    assert_eq!(VideoSize::new(1080, 1920).decode(cap), VideoSize { width: 1080, height: 1920 });
    assert_eq!(VideoSize::new(2160, 3840).decode(cap), VideoSize { width: 1080, height: 1920 });
    // "Screen" and the fixed presets simply pass a different budget.
    assert_eq!(VideoSize::new(3840, 2160).decode(Some(2560)), VideoSize { width: 2560, height: 1440 });
    assert_eq!(VideoSize::new(3840, 2160).decode(None), VideoSize { width: 3840, height: 2160 });
    // "原始" still respects the maximum texture edge.
    assert_eq!(VideoSize::new(16_000, 9_000).decode(None), VideoSize { width: 8192, height: 4608 });
    assert_eq!(VideoSize::new(0, 0).decode(cap), VideoSize { width: FALLBACK_WIDTH, height: FALLBACK_HEIGHT });
  }

  #[test]
  fn stopped_clock_never_advances_the_frame_target() {
    for time in [-3.0, 0.0, 4.0, 120.0] {
      assert_eq!(target_frame(time, false), None, "time {time}");
    }
    assert_eq!(target_frame(-3.0, true), Some(0));
    assert_eq!(target_frame(2.0, true), Some(60));
  }

  #[test]
  fn drain_stops_at_the_target_and_ignores_later_frames() {
    let (tx, rx) = sync_channel(8);
    for frame in 0..4u8 {
      tx.send(vec![frame]).unwrap();
    }
    drop(tx);
    let mut active = active(rx, 0);
    // Only the frames up to the clock are taken; the rest stay queued.
    let newest = drain(&mut active, 1);
    assert_eq!(newest.as_deref(), Some(&[1u8][..]));
    assert_eq!(active.next_index, 2);
  }

  #[test]
  fn a_resume_does_not_look_like_steady_playback() {
    // The clock was running before the window went away, but the resume frame
    // must not treat the gap as decoded playback.
    assert!(played_before(true, false));
    assert!(!played_before(true, true));
    assert!(!played_before(false, false));
    assert!(!played_before(false, true));
  }

  #[test]
  fn a_resume_seeks_instead_of_replaying_the_pause_gap() {
    // Waking up after a pause must jump to the clock, however small the gap.
    assert!(should_seek(true, 180, 181));
    // Resuming without the clock moving needs no restart.
    assert!(!should_seek(true, 180, 180));
    // Steady playback tolerates a slow decoder but not a whole second of lag.
    assert!(!should_seek(false, 180, 210));
    assert!(should_seek(false, 180, 211));
  }

  /// A resume must present the frame for the current timestamp rather than the
  /// queued pause point, so the decoder is restarted with an input seek.
  #[test]
  fn seeking_starts_the_decoder_at_the_requested_time() {
    let path = std::env::temp_dir().join(format!("beatforge-seek-{}.mp4", std::process::id()));
    let generated = Command::new("ffmpeg")
      .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=4", "-f", "lavfi", "-i", "color=lime:s=320x180:r=30:d=4", "-f", "lavfi", "-i", "color=blue:s=320x180:r=30:d=4"])
      .args(["-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0,format=yuv420p[v]", "-map", "[v]", "-g", "15", "-c:v", "libx264"])
      .arg(&path)
      .status()
      .expect("ffmpeg available");
    assert!(generated.success(), "could not build the test clip");

    let size = VideoSize::new(320, 180).decode(Some(1920));
    assert_eq!(first_frame_color(&path, 0.0, size), 'r', "frame 0 is the red segment");
    // Second 9 lies in the blue segment (8–12); a non-seeking resume would
    // still be showing the red/green of the pause point.
    assert_eq!(first_frame_color(&path, 9.0, size), 'b', "the seek lands on second 9");
    _ = std::fs::remove_file(&path);
  }

  /// Sources of any shape are scaled without cropping, and the raw frame size
  /// matches the planned texture size.
  #[test]
  fn decodes_any_resolution_without_cropping() {
    for (width, height) in [(180, 320), (480, 180), (320, 240), (1920, 1080)] {
      let path = std::env::temp_dir().join(format!("beatforge-size-{width}x{height}-{}.mp4", std::process::id()));
      let source = format!("testsrc2=s={width}x{height}:r=30:d=1");
      let generated = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", &source, "-c:v", "libx264"]).arg(&path).status().expect("ffmpeg available");
      assert!(generated.success(), "could not build the {width}x{height} clip");

      let size = VideoSize::new(width, height).decode(Some(1920));
      assert_eq!(size, VideoSize { width, height });
      let (mut child, frames) = spawn_ffmpeg(&path, 0.0, size).expect("decoder starts");
      let frame = frames.recv_timeout(Duration::from_secs(60)).expect("decoder delivers a frame");
      assert_eq!(frame.len(), (size.width * size.height * 4) as usize, "{width}x{height} frame size");
      _ = child.kill();
      _ = child.wait();
      _ = std::fs::remove_file(&path);
    }
  }

  /// Dominant channel of the first RGBA frame the decoder delivers.
  fn first_frame_color(path: &Path, start: f32, size: VideoSize) -> char {
    let (mut child, frames) = spawn_ffmpeg(path, start, size).expect("decoder starts");
    let frame = frames.recv_timeout(Duration::from_secs(60)).expect("decoder delivers a frame");
    _ = child.kill();
    _ = child.wait();
    let center = ((size.height / 2 * size.width + size.width / 2) * 4) as usize;
    let [r, g, b, _] = [frame[center], frame[center + 1], frame[center + 2], frame[center + 3]];
    if r > g && r > b {
      'r'
    } else if g > r && g > b {
      'g'
    } else {
      'b'
    }
  }

  /// Spawns a short-lived process so `Child` fields are never null.
  fn fake_child() -> Child { Command::new("true").spawn().expect("spawn true") }
}
