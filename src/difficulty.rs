//! The one-slider difficulty preset.
//!
//! Moving the difficulty resets every automatic parameter. Manual parameters
//! (`rate`, leniency multiplier, speed multiplier, video toggle) are untouched.

use crate::analysis::{MAX_HZ, MIN_HZ};
use crate::config::Params;

/// Applies the preset for `level` (1..=10) to all automatic parameters.
pub fn apply(params: &mut Params, level: u8) {
  let d = level.clamp(1, 10);
  let p = (d - 1) as f32 / 9.0;
  params.difficulty = d;
  params.note_speed = 660.0 + 32.0 * d as f32;
  params.leniency_scale = 1.16 - 0.04 * (d - 1) as f32;
  params.lanes_per_channel = match d {
  0..=2 => 1,
  3..=5 => 2,
  6..=8 => 3,
  _ => 4,
  };
  params.density = 0.9 + 0.55 * (d - 1) as f32;
  params.note_distribution = 0.20 + 0.05 * (d - 1) as f32;
  for band in &mut params.gain_bands {
    band.gain = gain_for(center(&band.range), p);
  }
  for band in &mut params.gate_bands {
    band.threshold = threshold_for(center(&band.range), p);
  }
}

pub fn center(range: &std::ops::Range<f32>) -> f32 { (range.start.max(1.0) * range.end.max(1.0)).sqrt() }

/// Weight of a band at normalized difficulty `p` (0 = easy, 1 = hard).
pub fn gain_for(freq: f32, p: f32) -> f32 {
  match freq {
  f if f < 150.0 => 1.35 - 0.05 * p,
  f if f < 500.0 => 1.00 + 0.08 * p,
  f if f < 2_000.0 => 0.65 + 0.30 * p,
  _ => 0.18 + 1.00 * p,
  }
}

/// Gate threshold at normalized difficulty `p`, interpolated evenly in log
/// frequency from the lowest to the highest audible band. High difficulty
/// lowers the whole ramp and therefore listens deeper.
pub fn threshold_for(freq: f32, p: f32) -> f32 {
  let low = 0.66 - 0.28 * p;
  let high = 0.78 - 0.28 * p;
  let position = (freq.max(1.0).ln() - MIN_HZ.ln()) / (MAX_HZ.ln() - MIN_HZ.ln());
  low + (high - low) * position.clamp(0.0, 1.0)
}

/// Short label used by the difficulty slider.
pub fn label(level: u8) -> &'static str {
  match level {
  1 => "1 · 闲庭信步",
  2 => "2 · 轻松摇摆",
  3 => "3 · 渐入佳境",
  4 => "4 · 有点意思",
  5 => "5 · 标准节奏",
  6 => "6 · 手指热身",
  7 => "7 · 高速连打",
  8 => "8 · 手忙脚乱",
  9 => "9 · 极限反应",
  _ => "10 · 不可名状",
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn harder_is_denser_and_faster() {
    let mut a = Params::default();
    let mut b = Params::default();
    apply(&mut a, 2);
    apply(&mut b, 9);
    assert!(b.density > a.density);
    assert!(b.note_distribution > a.note_distribution);
    assert!(b.note_speed > a.note_speed);
    assert!(b.leniency_scale < a.leniency_scale);
    assert!(b.lanes_per_channel >= a.lanes_per_channel);
  }

  #[test]
  fn gate_thresholds_rise_with_frequency_and_fall_with_difficulty() {
    assert!(threshold_for(50.0, 0.5) < threshold_for(5_000.0, 0.5));
    assert!(threshold_for(1_000.0, 1.0) < threshold_for(1_000.0, 0.0));
  }
}
