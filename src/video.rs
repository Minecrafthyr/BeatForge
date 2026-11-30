//! Video background playback through an ffmpeg rawvideo pipe.
//!
//! Frames are decoded at the source's own aspect ratio and only scaled down
//! to the configured decode budget, then selected against the audio clock, so
//! a slow decoder simply drops frames instead of desynchronising gameplay.
//!
//! Large sources are decoded and scaled by the GPU through VAAPI when a render
//! node exists, with an automatic software fallback for codecs the GPU cannot
//! handle. Frames are transferred as BGRA so the texture needs no CPU colour
//! conversion.
//!
//! The media loader preloads the first frame into [`VideoFrame`], so gameplay
//! can present a complete picture on the very first rendered frame instead of
//! waiting for a decoder to start. While the window is in the background the
//! decoder keeps following the song clock and holds the newest frame; the
//! return frame uploads it immediately instead of paying for a seek.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::time::Duration;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use itertools::Itertools;

/// Used when a source reports no usable dimensions.
const FALLBACK_WIDTH: u32 = 960;
const FALLBACK_HEIGHT: u32 = 540;
/// Hard ceiling for the "原始" option; larger frames cannot be uploaded as one
/// texture on common GPUs and would exhaust memory long before that.
const MAX_TEXTURE_EDGE: u32 = 8192;
const VIDEO_FPS: f32 = 30.0;
/// Frames the decoder may buffer ahead of the playhead. Each frame is a full
/// BGRA buffer, so a deep queue is expensive; two frames (~66 ms at 30 fps)
/// already absorb short render stalls, and every extra slot costs a full frame.
const FRAME_QUEUE: usize = 2;
/// Longest edge of the first frame decoded together with the media. Entry no
/// longer blocks on the decoder, so a half-resolution first picture is plenty;
/// the real decoder replaces it as soon as its first frame arrives.
const PREWARM_EDGE: u32 = 1920;
/// Upper bound for waiting on a restarted decoder while composing the frame
/// that the player is about to see. Kept generous for 4K sources on slow disks.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(1);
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

  /// Bytes of one BGRA frame at this size.
  pub fn bytes(self) -> usize { self.width as usize * self.height as usize * 4 }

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
    // NV12 hardware scaling requires even edges; a one-pixel difference is not
    // visible but keeps the VAAPI path usable for arbitrary aspect ratios.
    let width = ((self.width as f32 * scale).round() as u32).max(2) & !1;
    let height = ((self.height as f32 * scale).round() as u32).max(2) & !1;
    Self { width, height }
  }
}

/// One BGRA frame together with the dimensions it was decoded at.
#[derive(Clone, Debug)]
pub struct VideoFrame {
  pub size: VideoSize,
  pub data: Vec<u8>,
  /// Whether the frame came from the hardware decoder. Reusing the same mode
  /// for gameplay avoids a failed hardware start for a source it cannot decode.
  pub hardware: bool,
}

/// VAAPI render node used for hardware decoding, when there is one. The first
/// render node is tried; unsupported codecs fall back to software decoding in
/// [`preload_first_frame`] and in the playback loop.
fn vaapi_device() -> Option<&'static str> {
  static DEVICE: OnceLock<Option<String>> = OnceLock::new();
  DEVICE
    .get_or_init(|| {
      if !cfg!(target_os = "linux") || std::env::var_os("BEATFORGE_NO_HWACCEL").is_some() {
        return None;
      }
      std::fs::read_dir("/dev/dri").ok()?.flatten().map(|entry| entry.path()).filter(|path| path.file_name().and_then(OsStr::to_str).is_some_and(|name| name.starts_with("renderD"))).sorted().next().map(|path| path.to_string_lossy().into_owned())
    })
    .as_deref()
}

/// Decodes one frame at `size`, trying the hardware decoder first when there is
/// a render node. The caller is on the media loader thread, so a failed attempt
/// only delays the load rather than a rendered frame.
fn first_frame(path: &Path, size: VideoSize, hardware: bool) -> Option<VideoFrame> {
  let pipe = FramePipe::spawn(path, 0.0, size, SourceKind::Video, hardware)?;
  let data = pipe.next_within(FIRST_FRAME_TIMEOUT).ok()?;
  (data.len() == size.bytes()).then_some(VideoFrame { size, data, hardware })
}

/// Whether the GPU decoder is usable on this machine.
pub fn hardware_decoding() -> bool { vaapi_device().is_some() }

/// Decodes the first frame of `path` at a capped size while the media loads.
/// Gameplay can then upload it immediately when it starts, so entering the
/// scene never waits for a decoder process to deliver its first picture.
pub fn preload_first_frame(path: &Path, source: VideoSize, hardware_decode: bool) -> Option<VideoFrame> {
  let size = source.decode(Some(PREWARM_EDGE));
  if hardware_decode
    && hardware_decoding()
    && let frame @ Some(_) = first_frame(path, size, true)
  {
    return frame;
  }
  first_frame(path, size, false)
}

/// What kind of source a [`FramePipe`] decodes. Wallpapers loop or stay still,
/// while song videos seek and must not loop at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
  /// A song video: no looping and low-latency decoding for fast seeks.
  Video,
  /// A looping wallpaper GIF or video.
  Loop,
  /// A still image; one frame is enough.
  Still,
}

/// An ffmpeg rawvideo pipe plus the thread feeding it.
///
/// Decoded frames are sent through a bounded channel and returned to the
/// reader thread once the renderer replaces them, so steady playback reuses
/// full-size BGRA buffers instead of allocating and faulting in a new frame
/// every update.
pub struct FramePipe {
  child: Child,
  frames: Receiver<Vec<u8>>,
  spare: SyncSender<Vec<u8>>,
  frame_bytes: usize,
}

impl FramePipe {
  /// Spawns a decoder for `path`, starting at source second `start` for
  /// [`SourceKind::Video`] and [`SourceKind::Loop`]. Input seeking keeps
  /// restarts cheap enough for a pause/resume. With `hardware` the HEVC/H.264
  /// decode and the downscale run on the GPU (VAAPI), which is several times
  /// faster than software for large sources. The GPU also does the RGB
  /// conversion, so the frame is downloaded directly in the texture layout
  /// (BGRA) without a second CPU colour conversion. `setsar=1` makes anamorphic
  /// sources use square pixels on both paths.
  pub fn spawn(path: &Path, start: f32, size: VideoSize, kind: SourceKind, hardware: bool) -> Option<Self> {
    let device = vaapi_device().filter(|_| hardware && kind != SourceKind::Still);
    let VideoSize { width, height } = size;
    let filter = if device.is_some() { format!("scale_vaapi=w={width}:h={height}:format=bgra,hwdownload,format=bgra,setsar=1") } else { format!("scale={width}:{height}:flags=bilinear,setsar=1,format=bgra") };
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-nostdin"]);
    if let Some(device) = device {
      command.args(["-hwaccel", "vaapi", "-hwaccel_device", device, "-hwaccel_output_format", "vaapi"]);
    }
    // `low_delay` cuts the first-frame latency of a seek by roughly a third,
    // which is what a resume is waiting on. Continuous playback keeps frame
    // threading for throughput, and wallpapers never need low latency.
    if kind == SourceKind::Video && start > 0.0 {
      command.args(["-flags", "low_delay"]);
    }
    match kind {
    SourceKind::Loop => _ = command.args(["-stream_loop", "-1"]),
    SourceKind::Video | SourceKind::Still => {}
    }
    if start > 0.0 && matches!(kind, SourceKind::Video | SourceKind::Loop) {
      command.args(["-ss", &format!("{start:.3}")]);
    }
    command.arg("-i").arg(path).args(["-an", "-vf", &filter, "-r", "30", "-f", "rawvideo", "-pix_fmt", "bgra"]);
    if kind == SourceKind::Still {
      command.args(["-frames:v", "1"]);
    }
    let mut child = command.arg("pipe:1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let Some(mut stdout) = child.stdout.take() else {
      _ = child.kill();
      _ = child.wait();
      return None;
    };
    let frame_bytes = size.bytes();
    let (tx, frames) = sync_channel(FRAME_QUEUE);
    let (spare, spare_rx) = sync_channel(FRAME_QUEUE + 2);
    let reader = std::thread::Builder::new().name("ffmpeg-frames".into()).spawn(move || {
      loop {
        let mut frame = spare_rx.try_recv().ok().filter(|buffer: &Vec<u8>| buffer.len() == frame_bytes).unwrap_or_else(|| vec![0; frame_bytes]);
        if stdout.read_exact(&mut frame).is_err() {
          break;
        }
        if tx.send(frame).is_err() {
          break;
        }
      }
    });
    if reader.is_err() {
      _ = child.kill();
      _ = child.wait();
      return None;
    }
    Some(Self { child, frames, spare, frame_bytes })
  }

  /// Next decoded frame, if the reader has already produced one.
  pub fn try_next(&self) -> Result<Vec<u8>, TryRecvError> { self.frames.try_recv() }

  /// Next decoded frame, waiting at most `timeout`. Used when a restarted
  /// decoder must supply its first picture before the current frame is drawn.
  pub fn next_within(&self, timeout: Duration) -> Result<Vec<u8>, TryRecvError> {
    self.frames.recv_timeout(timeout).map_err(|error| match error {
    RecvTimeoutError::Timeout => TryRecvError::Empty,
    RecvTimeoutError::Disconnected => TryRecvError::Disconnected,
    })
  }

  /// Returns a replaced frame buffer to the decoder thread. Buffers of another
  /// size (a preloaded first frame, for example) are simply dropped there.
  pub fn recycle(&self, buffer: Vec<u8>) {
    if buffer.len() == self.frame_bytes {
      _ = self.spare.try_send(buffer);
    }
  }

  /// Stops the decoder while keeping queued frames readable.
  fn close(&mut self) {
    _ = self.child.kill();
    _ = self.child.wait();
  }
}

impl Drop for FramePipe {
  fn drop(&mut self) { self.close(); }
}

fn extent(size: VideoSize) -> Extent3d { Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 } }

fn asset_usages() -> RenderAssetUsages { RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD }

/// Creates an image for `size`. The data is supplied by the caller because the
/// renderer may first show a preloaded frame at a different resolution.
fn uninit_texture(size: VideoSize) -> Image { Image::new_uninit(extent(size), TextureDimension::D2, TextureFormat::Bgra8UnormSrgb, asset_usages()) }

#[derive(Default)]
pub struct VideoState {
  active: Option<ActiveVideo>,
  pub message: Option<String>,
}

struct ActiveVideo {
  pipe: FramePipe,
  path: PathBuf,
  texture: Handle<Image>,
  sprite: Entity,
  /// Displayed dimensions of the source, before the decode budget.
  source: VideoSize,
  size: VideoSize,
  /// Dimensions of the texture bound to `texture`. Usually equal to `size`; it
  /// differs while a preloaded first frame is still on screen.
  texture_size: VideoSize,
  next_index: u64,
  visible: bool,
  /// Whether the clock was running on the previous update. A resume after any
  /// frozen state triggers a seek so the picture never replays the gap.
  was_playing: bool,
  /// Whether the current pipe uses the hardware decoder.
  hardware: bool,
  /// Whether the current pipe delivered any frame. A hardware decoder that
  /// dies before its first frame is retried on the CPU instead of being
  /// mistaken for the end of the video.
  received: bool,
  /// Set by [`drain`] when a hardware decoder failed before producing a frame.
  failed: bool,
  /// Newest frame drained while the window was in the background. It is
  /// uploaded on the return frame, so decoding can stay current off-screen
  /// without paying for a texture upload that nobody sees.
  pending: Option<Vec<u8>>,
}

#[derive(Component)]
pub struct VideoSprite;

/// Frame index the pipeline advances towards, derived from the song clock.
/// While the clock is not advancing (paused, resuming, finished, or still in
/// the intro countdown) this is `None`, so no frames are pulled or uploaded and
/// the last presented frame stays on screen.
fn target_frame(song_time: f32, playing: bool) -> Option<u64> { playing.then(|| (song_time.max(0.0) * VIDEO_FPS) as u64) }

impl ActiveVideo {
  /// Pulls frames until the pipe catches up with `target`. Returns the newest
  /// frame taken, if any.
  fn drain(&mut self, target: u64) -> Option<Vec<u8>> {
    let mut newest = None;
    loop {
      if self.next_index > target {
        break;
      }
      match self.pipe.try_next() {
      Ok(frame) => {
        self.next_index += 1;
        self.received = true;
        newest = Some(frame);
      }
      Err(TryRecvError::Empty) => break,
      Err(TryRecvError::Disconnected) => {
        // A hardware decoder can reject a codec the GPU does not support. Mark
        // it so the caller retries on the CPU; a software decoder that produced
        // no frame really is at the end of the video.
        self.failed = !self.received && self.hardware;
        // Remember where the clock is so a resume does not try to skip a frame
        // that will never arrive.
        self.next_index = target + 1;
        break;
      }
      }
    }
    newest
  }

  /// Like [`drain`], but waits for the restarted decoder's first frame when the
  /// clock is not satisfied yet. Waiting belongs to the same frame the window is
  /// about to present, so a paused/backgrounded video does not show a stale
  /// picture that only catches up over the following frames.
  fn drain_waiting(&mut self, target: u64) -> Option<Vec<u8>> {
    let mut newest = None;
    if self.next_index <= target {
      match self.pipe.next_within(FIRST_FRAME_TIMEOUT) {
      Ok(frame) => {
        self.next_index += 1;
        self.received = true;
        newest = Some(frame);
      }
      Err(TryRecvError::Empty) => return None,
      Err(TryRecvError::Disconnected) => {
        self.failed = !self.received && self.hardware;
        self.next_index = target + 1;
        return None;
      }
      }
    }
    self.drain(target).or(newest)
  }

  /// Drains towards `target` and transparently retries a hardware decoder that
  /// failed before producing a frame on the CPU. The retry waits for the software
  /// decoder's first frame, so the frame presented in this update is not blank.
  fn advance(&mut self, target: u64, wait: bool) -> Option<Vec<u8>> {
    let mut newest = if wait { self.drain_waiting(target) } else { self.drain(target) };
    if self.failed {
      self.failed = false;
      self.restart(target, false);
      // A background pump must never wait on the CPU decoder; only the frame the
      // player is about to see is worth blocking for.
      let retry = if wait { self.drain_waiting(target) } else { self.drain(target) };
      newest = retry.or(newest);
    }
    newest
  }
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
  /// Replaces the decoder with one that starts at `target`, keeping the sprite
  /// and texture (and therefore the currently frozen frame) untouched.
  fn restart(&mut self, target: u64, hardware: bool) {
    let seconds = target as f32 / VIDEO_FPS;
    match FramePipe::spawn(&self.path, seconds, self.size, SourceKind::Video, hardware) {
    Some(pipe) => {
      self.pipe = pipe;
      self.next_index = target;
      self.hardware = hardware;
      self.received = false;
    }
    None => {
      // Without a decoder the frozen frame is all that is left; stop the old
      // pipe so its stale, pre-pause frames are never presented as current.
      self.pipe.close();
      self.next_index = target + 1;
    }
    }
  }

  /// Swaps in a decoder for a new decode budget while keeping the current
  /// picture. The texture is rebuilt by the first frame of the new decoder, so
  /// no update ever shows an empty texture between the two sizes.
  fn resize(&mut self, size: VideoSize, start_frame: u64) {
    let Some(pipe) = FramePipe::spawn(&self.path, start_frame as f32 / VIDEO_FPS, size, SourceKind::Video, self.hardware) else { return };
    self.pipe = pipe;
    self.size = size;
    self.next_index = start_frame;
    self.received = false;
  }

  /// Uploads a frame, rebuilding the texture when its size changed (a preloaded
  /// first frame or a new decode budget). The replaced buffer goes back to the
  /// decoder for reuse.
  fn present(&mut self, images: &mut Assets<Image>, frame: Vec<u8>) {
    if self.texture_size == self.size
      && let Some(mut image) = images.get_mut(&self.texture)
      && image.data.as_ref().is_none_or(|data| data.len() == frame.len())
    {
      if let Some(old) = image.data.replace(frame) {
        self.pipe.recycle(old);
      }
      self.visible = true;
      return;
    }
    let texture = images.add(Image::new(extent(self.size), TextureDimension::D2, frame, TextureFormat::Bgra8UnormSrgb, asset_usages()));
    let old = std::mem::replace(&mut self.texture, texture);
    if let Some(old) = images.remove(&old)
      && let Some(data) = old.data
    {
      self.pipe.recycle(data);
    }
    self.texture_size = self.size;
    self.visible = true;
  }
}

impl VideoState {
  /// Starts playback for a source whose displayed dimensions are `width` and
  /// `height`. Any resolution is accepted; the aspect ratio is preserved and
  /// oversized frames are downscaled to `max_edge`. `first_frame` is the frame
  /// the media loader predecoded at the start of the file; when present, the
  /// video is visible on the very first rendered gameplay frame.
  pub fn start(&mut self, commands: &mut Commands, images: &mut Assets<Image>, path: &Path, width: u32, height: u32, max_edge: Option<u32>, first_frame: Option<&VideoFrame>) {
    if self.active.is_some() {
      return;
    }
    let source = VideoSize::new(width, height);
    let size = source.decode(max_edge);
    let hardware = first_frame.map_or_else(|| vaapi_device().is_some(), |frame| frame.hardware);
    let Some(pipe) = FramePipe::spawn(path, 0.0, size, SourceKind::Video, hardware) else {
      self.message = Some("无法启动视频解码".into());
      return;
    };
    let preloaded = first_frame.filter(|frame| frame.data.len() == frame.size.bytes() && (frame.size.aspect() - source.aspect()).abs() < 0.01).cloned();
    // Fall back to a short wait when the media predates the preload (or its
    // decode failed); the first gameplay frame must not miss the video.
    let (initial, next_index, received) = match preloaded {
    Some(frame) => (Some(frame), 0, false),
    None => match pipe.next_within(FIRST_FRAME_TIMEOUT) {
    Ok(data) => (Some(VideoFrame { size, data, hardware }), 1, true),
    Err(_) => (None, 0, false),
    },
    };
    let (texture, texture_size, visible) = match &initial {
    Some(frame) => (images.add(Image::new(extent(frame.size), TextureDimension::D2, frame.data.clone(), TextureFormat::Bgra8UnormSrgb, asset_usages())), frame.size, true),
    None => (images.add(uninit_texture(size)), size, false),
    };
    let visibility = if visible { Visibility::Visible } else { Visibility::Hidden };
    let sprite = commands.spawn((Sprite { image: texture.clone(), custom_size: Some(Vec2::new(size.width as f32, size.height as f32)), color: Color::WHITE, ..default() }, Transform::from_xyz(0.0, 0.0, -700.0), visibility, VideoSprite)).id();
    self.active = Some(ActiveVideo { pipe, path: path.to_path_buf(), texture, sprite, source, size, texture_size, next_index, visible, was_playing: false, hardware, received, failed: false, pending: None });
    self.message = None;
  }

  /// Presents the frame for `song_time` while `playing`. A stopped clock never
  /// touches the pipe or the texture, so a paused song keeps its frame still;
  /// the decoder simply blocks on its full frame queue until playback resumes,
  /// and the resume seeks past the paused stretch rather than replaying it.
  /// The sprite still tracks the camera area while frozen, so a window resize
  /// on the pause screen does not leave the last frame uncovered.
  /// `resumed` is true on the first frame after a suspended window returns.
  /// The background pump normally keeps a current frame ready, so the return
  /// update presents it without a seek; the marker still covers the rare case
  /// where the pump was not running and the clock jumped.
  pub fn update(&mut self, images: &mut Assets<Image>, sprites: &mut Query<(&mut Sprite, &mut Visibility), With<VideoSprite>>, area: Vec2, fit: crate::app::BackgroundFit, max_edge: Option<u32>, song_time: f32, playing: bool, resumed: bool) {
    let Some(active) = &mut self.active else { return };
    let desired = active.source.decode(max_edge);
    if let Some(frame) = active.pending.take() {
      if frame.len() == active.size.bytes() {
        active.present(images, frame);
      } else {
        active.pipe.recycle(frame);
      }
    }
    if played_before(active.was_playing, resumed) && !playing {
      active.was_playing = false;
    }
    if let Some(target) = target_frame(song_time, playing) {
      let resumed = !active.was_playing;
      active.was_playing = true;
      let mut restarted = false;
      // A changed decode budget resizes the texture on the next playing frame;
      // while paused the frozen frame is left alone until playback resumes.
      if desired != active.size {
        active.resize(desired, target);
        restarted = true;
      } else if should_seek(resumed, active.next_index, target) {
        active.restart(target, active.hardware);
        restarted = resumed;
      }
      let frame = active.advance(target, restarted && active.visible);
      if let Some(frame) = frame {
        active.present(images, frame);
      }
    } else {
      active.was_playing = false;
    }
    if let Ok((mut sprite, mut visibility)) = sprites.get_mut(active.sprite) {
      sprite.custom_size = Some(crate::background::fit_size(area, active.size.aspect(), fit));
      if sprite.image != active.texture {
        sprite.image = active.texture.clone();
      }
      *visibility = if active.visible { Visibility::Visible } else { Visibility::Hidden };
    }
  }

  /// Advances the decoder while the window is hidden without uploading any
  /// frame. Keeping the pipe near the song clock means the first frame after
  /// the window returns can be presented immediately, instead of freezing the
  /// main thread on a seek (which can take seconds for a sparse-keyframe
  /// source) or showing a picture from before the background stretch. The
  /// newest frame is kept in memory for the return frame.
  pub fn pump(&mut self, song_time: f32, playing: bool) {
    let Some(active) = &mut self.active else { return };
    let Some(target) = target_frame(song_time, playing) else {
      active.was_playing = false;
      return;
    };
    let resumed = !active.was_playing;
    active.was_playing = true;
    if should_seek(resumed, active.next_index, target) {
      active.restart(target, active.hardware);
    }
    if let Some(frame) = active.advance(target, false)
      && let Some(old) = active.pending.replace(frame)
    {
      active.pipe.recycle(old);
    }
  }

  /// True while a decoder is running for the current song, i.e. a video is
  /// (or is about to be) presented as the background.
  pub fn playing(&self) -> bool { self.active.is_some() }

  pub fn sprite(&self) -> Option<Entity> { self.active.as_ref().map(|active| active.sprite) }

  pub fn stop(&mut self, commands: &mut Commands) {
    if let Some(active) = self.active.take() {
      commands.entity(active.sprite).despawn();
    }
  }
}

#[cfg(test)]
mod tests;
