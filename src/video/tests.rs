use std::time::Duration;

use super::*;

fn fake_pipe(frames: Receiver<Vec<u8>>) -> FramePipe {
  let (spare, _) = sync_channel(4);
  FramePipe { child: fake_child(), frames, spare, frame_bytes: 1 }
}

fn active(pipe: FramePipe, next_index: u64) -> ActiveVideo {
  ActiveVideo {
    pipe,
    path: PathBuf::new(),
    texture: Handle::default(),
    sprite: Entity::PLACEHOLDER,
    source: VideoSize::new(FALLBACK_WIDTH, FALLBACK_HEIGHT),
    size: VideoSize::new(FALLBACK_WIDTH, FALLBACK_HEIGHT),
    texture_size: VideoSize::new(FALLBACK_WIDTH, FALLBACK_HEIGHT),
    next_index,
    visible: false,
    was_playing: true,
    hardware: false,
    received: false,
    failed: false,
    pending: None,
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
  assert_eq!(VideoSize::new(1920, 1080).bytes(), 1920 * 1080 * 4);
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
  let mut active = active(fake_pipe(rx), 0);
  // Only the frames up to the clock are taken; the rest stay queued.
  let newest = active.drain(1);
  assert_eq!(newest.as_deref(), Some(&[1u8][..]));
  assert_eq!(active.next_index, 2);
}

/// A restarted decoder delivers its first frame while this update is still
/// running, so the frame selected for the window is already current.
#[test]
fn a_waiting_drain_uses_the_first_frame_of_a_fresh_decoder() {
  let (tx, rx) = sync_channel(8);
  tx.send(vec![9u8]).unwrap();
  let mut active = active(fake_pipe(rx), 120);
  assert_eq!(active.drain_waiting(120).as_deref(), Some(&[9u8][..]));
  assert_eq!(active.next_index, 121);
}

#[test]
fn a_waiting_drain_gives_up_on_a_closed_pipe() {
  let (tx, rx) = sync_channel(1);
  drop(tx);
  let mut active = active(fake_pipe(rx), 120);
  assert_eq!(active.drain_waiting(130), None);
  assert_eq!(active.next_index, 131);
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

/// While the window is hidden the decoder keeps running and the newest
/// frame is held for the return frame instead of being uploaded.
#[test]
fn the_background_pump_keeps_the_newest_frame() {
  let (tx, rx) = sync_channel(8);
  for frame in 0..5u8 {
    tx.send(vec![frame]).unwrap();
  }
  let mut state = VideoState { active: Some(active(fake_pipe(rx), 0)), message: None };
  state.pump(0.1, true);
  assert_eq!(state.active.as_ref().and_then(|active| active.pending.as_deref()), Some(&[3u8][..]));
  assert_eq!(state.active.as_ref().map(|active| active.next_index), Some(4));
  assert!(state.active.as_ref().is_some_and(|active| active.received));
}

/// A frozen clock stops pumping, so a paused song keeps its pending frame.
#[test]
fn the_background_pump_holds_still_when_the_clock_is_frozen() {
  let (tx, rx) = sync_channel(8);
  tx.send(vec![7u8]).unwrap();
  let mut active = active(fake_pipe(rx), 0);
  active.pending = Some(vec![9u8]);
  let mut state = VideoState { active: Some(active), message: None };
  state.pump(1.0, false);
  let active = state.active.as_ref().unwrap();
  assert_eq!(active.pending.as_deref(), Some(&[9u8][..]));
  assert!(!active.was_playing);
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

/// A codec the GPU cannot decode falls back to the CPU decode inside the
/// same update, so a hardware-incapable source still gets its frame.
#[test]
fn a_rejected_hardware_codec_falls_back_to_software() {
  if !hardware_decoding() {
    return;
  }
  let path = std::env::temp_dir().join(format!("beatforge-fallback-{}.mkv", std::process::id()));
  let generated = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1", "-c:v", "ffv1"]).arg(&path).status().expect("ffmpeg available");
  assert!(generated.success(), "could not build the fallback clip");

  let size = VideoSize::new(320, 180);
  let pipe = FramePipe::spawn(&path, 0.0, size, SourceKind::Video, true).expect("decoder starts");
  let mut active = active(pipe, 0);
  active.path = path.clone();
  active.size = size;
  active.texture_size = size;
  active.hardware = true;
  active.received = false;
  let frame = active.advance(0, true).expect("the software retry delivers a frame");
  assert_eq!(frame.len(), size.bytes());
  assert!(!active.hardware, "the failed hardware mode is not retried");
  _ = std::fs::remove_file(&path);
}

/// The loader predecodes the first frame so entry can present it directly.
#[test]
fn the_preloaded_first_frame_matches_the_source_aspect_ratio() {
  let path = std::env::temp_dir().join(format!("beatforge-preload-{}.mp4", std::process::id()));
  let generated = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=1", "-c:v", "libx264"]).arg(&path).status().expect("ffmpeg available");
  assert!(generated.success(), "could not build the test clip");

  let frame = preload_first_frame(&path, VideoSize::new(320, 180), true).expect("the first frame decodes");
  assert_eq!(frame.size, VideoSize { width: 320, height: 180 });
  assert_eq!(frame.data.len(), frame.size.bytes());
  assert_eq!(dominant_color(&frame.data, frame.size), 'r');
  _ = std::fs::remove_file(&path);
}

/// The preloaded frame is uploaded while `start` runs, so the very first
/// gameplay frame already shows the video instead of an empty background.
#[test]
fn a_preloaded_frame_is_visible_on_entry() {
  use bevy::ecs::system::RunSystemOnce;

  let path = std::env::temp_dir().join(format!("beatforge-entry-{}.mp4", std::process::id()));
  let generated = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=1", "-c:v", "libx264"]).arg(&path).status().expect("ffmpeg available");
  assert!(generated.success(), "could not build the test clip");
  let frame = preload_first_frame(&path, VideoSize::new(320, 180), true).expect("the first frame decodes");
  let expected_size = frame.size;

  let start_path = path.clone();
  let mut world = World::new();
  world.init_resource::<Assets<Image>>();
  world.insert_non_send(VideoState::default());
  world
    .run_system_once(move |mut commands: Commands, mut video: NonSendMut<VideoState>, mut images: ResMut<Assets<Image>>| {
      video.start(&mut commands, &mut images, &start_path, 320, 180, Some(1920), Some(&frame));
    })
    .expect("start runs");

  let mut sprites = world.query::<(&Sprite, &Visibility, &VideoSprite)>();
  let (sprite, visibility, _) = sprites.iter(&world).next().expect("the video sprite is spawned");
  assert_eq!(*visibility, Visibility::Visible, "the preloaded frame is shown immediately");
  let image = world.resource::<Assets<Image>>().get(&sprite.image).expect("the texture exists");
  let data = image.data.as_ref().expect("the preloaded frame was uploaded");
  assert_eq!(data.len(), expected_size.bytes());
  assert_eq!(dominant_color(data, expected_size), 'r');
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
    let pipe = FramePipe::spawn(&path, 0.0, size, SourceKind::Video, false).expect("decoder starts");
    let frame = pipe.next_within(Duration::from_secs(60)).expect("decoder delivers a frame");
    assert_eq!(frame.len(), size.bytes(), "{width}x{height} frame size");
    _ = std::fs::remove_file(&path);
  }
}

/// A still wallpaper is decoded once: the reader delivers one frame and then
/// stops instead of re-encoding the same image thirty times per second.
#[test]
fn still_sources_deliver_exactly_one_frame() {
  let path = std::env::temp_dir().join(format!("beatforge-still-{}.png", std::process::id()));
  let generated = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=blue:s=320x180:d=1", "-frames:v", "1"]).arg(&path).status().expect("ffmpeg available");
  assert!(generated.success(), "could not build the test image");

  let size = VideoSize::new(320, 180);
  let pipe = FramePipe::spawn(&path, 0.0, size, SourceKind::Still, false).expect("decoder starts");
  let frame = pipe.next_within(Duration::from_secs(60)).expect("decoder delivers a frame");
  assert_eq!(dominant_color(&frame, size), 'b');
  assert!(matches!(pipe.next_within(Duration::from_secs(10)), Err(TryRecvError::Disconnected)), "a still image has no second frame");
  _ = std::fs::remove_file(&path);
}

/// Dominant channel of the first BGRA frame the decoder delivers.
fn first_frame_color(path: &Path, start: f32, size: VideoSize) -> char {
  let pipe = FramePipe::spawn(path, start, size, SourceKind::Video, false).expect("decoder starts");
  let frame = pipe.next_within(Duration::from_secs(60)).expect("decoder delivers a frame");
  dominant_color(&frame, size)
}

fn dominant_color(frame: &[u8], size: VideoSize) -> char {
  let center = ((size.height / 2 * size.width + size.width / 2) * 4) as usize;
  let [b, g, r, _] = [frame[center], frame[center + 1], frame[center + 2], frame[center + 3]];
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
