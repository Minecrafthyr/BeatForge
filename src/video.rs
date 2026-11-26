//! Video background playback through an ffmpeg rawvideo pipe.
//!
//! Frames are decoded at a modest 960x540 and selected against the audio clock,
//! so a slow decoder simply drops frames instead of desynchronising gameplay.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

const VIDEO_WIDTH: u32 = 960;
const VIDEO_HEIGHT: u32 = 540;
const VIDEO_FPS: f32 = 30.0;

#[derive(Default)]
pub struct VideoState {
  active: Option<ActiveVideo>,
  pub message: Option<String>,
}

struct ActiveVideo {
  child: Child,
  frames: Receiver<Vec<u8>>,
  texture: Handle<Image>,
  sprite: Entity,
  next_index: u64,
  visible: bool,
}

#[derive(Component)]
pub struct VideoSprite;

impl Drop for ActiveVideo {
  fn drop(&mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

impl VideoState {
  pub fn start(&mut self, commands: &mut Commands, images: &mut Assets<Image>, path: &Path) {
    if self.active.is_some() {
      return;
    }
    let Some((child, frames)) = spawn_ffmpeg(path) else {
      self.message = Some("无法启动视频解码".into());
      return;
    };
    let texture = images.add(Image::new(Extent3d { width: VIDEO_WIDTH, height: VIDEO_HEIGHT, depth_or_array_layers: 1 }, TextureDimension::D2, vec![0; (VIDEO_WIDTH * VIDEO_HEIGHT * 4) as usize], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
    let sprite = commands.spawn((Sprite { image: texture.clone(), custom_size: Some(Vec2::new(1280.0, 720.0)), color: Color::WHITE, ..default() }, Transform::from_xyz(0.0, 0.0, -700.0), Visibility::Hidden, VideoSprite)).id();
    self.active = Some(ActiveVideo { child, frames, texture, sprite, next_index: 0, visible: false });
    self.message = None;
  }

  pub fn update(&mut self, images: &mut Assets<Image>, sprites: &mut Query<(&mut Sprite, &mut Visibility), With<VideoSprite>>, area: Vec2, song_time: f32) {
    let Some(active) = &mut self.active else { return };
    let target = (song_time.max(0.0) * VIDEO_FPS) as u64;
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
        active.next_index = target + 1;
        break;
      }
      }
    }
    if let Some(frame) = newest
      && let Some(mut image) = images.get_mut(&active.texture)
    {
      image.data = Some(frame);
      active.visible = true;
    }
    if let Ok((mut sprite, mut visibility)) = sprites.get_mut(active.sprite) {
      sprite.custom_size = Some(crate::background::cover_size(area, VIDEO_WIDTH as f32 / VIDEO_HEIGHT as f32));
      *visibility = if active.visible { Visibility::Visible } else { Visibility::Hidden };
    }
  }

  pub fn show(&self) -> bool { self.active.as_ref().is_some_and(|active| active.visible) }

  pub fn sprite(&self) -> Option<Entity> { self.active.as_ref().map(|active| active.sprite) }

  pub fn stop(&mut self, commands: &mut Commands) {
    if let Some(mut active) = self.active.take() {
      let _ = active.child.kill();
      let _ = active.child.wait();
      commands.entity(active.sprite).despawn();
    }
  }
}

fn spawn_ffmpeg(path: &Path) -> Option<(Child, Receiver<Vec<u8>>)> {
  let filter = format!("scale={VIDEO_WIDTH}:{VIDEO_HEIGHT}:force_original_aspect_ratio=increase,crop={VIDEO_WIDTH}:{VIDEO_HEIGHT}");
  let mut child = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(path).args(["-an", "-vf", &filter, "-r", "30", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
  let mut stdout = child.stdout.take()?;
  let (tx, rx): (SyncSender<Vec<u8>>, Receiver<Vec<u8>>) = sync_channel(6);
  let frame_bytes = (VIDEO_WIDTH * VIDEO_HEIGHT * 4) as usize;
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
