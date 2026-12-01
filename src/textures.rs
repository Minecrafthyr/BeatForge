//! Procedurally generated art for notes, receptors, caps and glows.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::FontSource;

const NOTE_SIZE: u32 = 160;
const HIT_SIZE: u32 = 160;
const GLOW_SIZE: u32 = 128;
/// The ring is scaled up to ~4x on screen, so it needs a much finer source than
/// the glow to keep its edge smooth.
const RING_SIZE: u32 = 512;

#[derive(Resource, Clone)]
pub struct Textures {
  pub pass: Handle<Image>,
  pub hit: Handle<Image>,
  pub cap: Handle<Image>,
  pub glow: Handle<Image>,
  /// Hollow ring used by the expanding-circle hit effect.
  pub ring: Handle<Image>,
  /// Bundled cover art shown when no video is playing.
  pub background: Handle<Image>,
}

/// Text2d faces used by the gameplay HUD. The menus draw with egui, so the
/// 16 MB CJK face is only loaded when a game actually needs it.
#[derive(Resource, Default)]
pub struct UiFont {
  stack: Option<FontSource>,
}

impl UiFont {
  /// Full CJK primary face followed by a broad symbol fallback.
  pub fn stack(&self) -> &FontSource { self.stack.as_ref().expect("gameplay font requested before it was loaded") }

  pub fn load(&mut self, assets: &AssetServer) {
    if self.stack.is_some() {
      return;
    }
    let cjk = assets.load("fonts/NotoSansCJKsc-Regular.otf");
    let symbols = assets.load("fonts/NotoSansSymbols2-Regular.ttf");
    self.stack = Some(FontSource::list([FontSource::Handle(cjk), FontSource::Handle(symbols)]));
  }
}

pub fn setup_assets(mut commands: Commands, mut images: ResMut<Assets<Image>>, assets: Res<AssetServer>) {
  let textures = Textures {
    pass: images.add(note_glyph(NOTE_SIZE)),
    hit: images.add(hit_disc(HIT_SIZE)),
    cap: images.add(hold_cap(HIT_SIZE)),
    glow: images.add(radial_glow(GLOW_SIZE)),
    ring: images.add(expanding_ring(RING_SIZE)),
    background: assets.load("backgrounds/default.jpg"),
  };
  commands.insert_resource(textures);
  commands.insert_resource(UiFont::default());
}

/// Releases the CPU copy of the bundled background once it has been uploaded.
/// The JPEG is decoded to a full-window RGBA buffer; keeping that buffer for the
/// whole session costs several megabytes for an image that never changes.
pub fn release_background_cpu_data(mut images: ResMut<Assets<Image>>, textures: Res<Textures>, mut released: Local<bool>) {
  if *released {
    return;
  }
  // `None` until the asset server finishes decoding; `data == None` means a
  // previous extraction already took the pixels for the render world.
  let Some(mut image) = images.get_mut(&textures.background) else { return };
  if image.data.is_none() {
    return;
  }
  image.asset_usage = RenderAssetUsages::RENDER_WORLD;
  *released = true;
}

fn image_rgba(width: u32, height: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Image {
  let mut bytes = Vec::with_capacity((width * height * 4) as usize);
  for y in 0..height {
    for x in 0..width {
      bytes.extend_from_slice(&pixel(x, y));
    }
  }
  // Procedural art is uploaded once and never touched again, so the CPU copy
  // is dropped right after extraction instead of staying resident.
  Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, bytes, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD)
}

fn note_glyph(size: u32) -> Image {
  let s = size as f32;
  let scale = s / 160.0;
  image_rgba(size, size, |px, py| {
    const SS: u32 = 4;
    let mut covered = 0.0;
    for sy in 0..SS {
      for sx in 0..SS {
        let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / scale;
        let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / scale;
        let head = rotated_ellipse(x, y, 62.0, 112.0, 30.0, 21.0, -0.34);
        let stem = (82.0..94.0).contains(&x) && (30.0..112.0).contains(&y);
        let flag_a = capsule(x, y, 88.0, 34.0, 116.0, 47.0, 6.0);
        let flag_b = capsule(x, y, 116.0, 47.0, 111.0, 73.0, 5.5);
        if head || stem || flag_a || flag_b {
          covered += 1.0;
        }
      }
    }
    let alpha = (covered / (SS * SS) as f32 * 255.0).round() as u8;
    [255, 255, 255, alpha]
  })
}

fn hit_disc(size: u32) -> Image {
  let s = size as f32;
  let scale = s / 160.0;
  image_rgba(size, size, |px, py| {
    let mut covered = 0.0;
    const SS: u32 = 4;
    for sy in 0..SS {
      for sx in 0..SS {
        let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / scale;
        let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / scale;
        let d = (x - 80.0).hypot(y - 80.0);
        if d < 46.0 || (48.0..55.0).contains(&d) {
          covered += 1.0;
        }
      }
    }
    let alpha = (covered / (SS * SS) as f32 * 255.0).round() as u8;
    [255, 255, 255, alpha]
  })
}

fn hold_cap(size: u32) -> Image {
  let s = size as f32;
  let scale = s / 160.0;
  image_rgba(size, size, |px, py| {
    let mut covered = 0.0;
    let mut edge = 0.0;
    const SS: u32 = 4;
    for sy in 0..SS {
      for sx in 0..SS {
        let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / scale;
        let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / scale;
        let d = (x - 80.0).hypot(y - 80.0);
        if d < 48.0 {
          covered += 1.0;
        }
        if (48.0..56.0).contains(&d) {
          edge += 1.0;
        }
      }
    }
    let center = covered / (SS * SS) as f32 * 170.0;
    let ring = edge / (SS * SS) as f32 * 255.0;
    let alpha = (center.max(ring)).clamp(0.0, 255.0) as u8;
    [255, 255, 255, alpha]
  })
}

/// Hollow uniform ring with a thin, anti-aliased edge. The sprite is scaled up
/// and faded over its lifetime to read as a clean shockwave, not a soft glow.
fn expanding_ring(size: u32) -> Image {
  let s = size as f32;
  const RADIUS: f32 = 0.40;
  const HALF_WIDTH: f32 = 0.018;
  const EDGE: f32 = 0.006;
  image_rgba(size, size, |px, py| {
    let x = (px as f32 + 0.5) / s * 2.0 - 1.0;
    let y = (py as f32 + 0.5) / s * 2.0 - 1.0;
    let d = (x * x + y * y).sqrt();
    let distance = (d - RADIUS).abs();
    let alpha = if distance <= HALF_WIDTH - EDGE {
      1.0
    } else if distance >= HALF_WIDTH {
      0.0
    } else {
      (HALF_WIDTH - distance) / EDGE
    };
    [255, 255, 255, (alpha * 255.0) as u8]
  })
}

fn radial_glow(size: u32) -> Image {
  let s = size as f32;
  image_rgba(size, size, |px, py| {
    let x = (px as f32 + 0.5) / s * 2.0 - 1.0;
    let y = (py as f32 + 0.5) / s * 2.0 - 1.0;
    let d = (x * x + y * y).sqrt().min(1.0);
    let alpha = ((1.0 - d).powf(2.2) * 255.0) as u8;
    [255, 255, 255, alpha]
  })
}

fn rotated_ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32, angle: f32) -> bool {
  let (sin, cos) = angle.sin_cos();
  let dx = x - cx;
  let dy = y - cy;
  let u = dx * cos + dy * sin;
  let v = -dx * sin + dy * cos;
  (u * u) / (rx * rx) + (v * v) / (ry * ry) <= 1.0
}

fn capsule(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32, radius: f32) -> bool {
  let dx = bx - ax;
  let dy = by - ay;
  let len_sq = dx * dx + dy * dy;
  let t = if len_sq > 0.0 { (((x - ax) * dx + (y - ay) * dy) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
  let px = ax + dx * t;
  let py = ay + dy * t;
  (x - px).hypot(y - py) <= radius
}
