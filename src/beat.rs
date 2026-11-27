//! Tempo and beat-grid estimation from a spectral-flux envelope.
//!
//! The grid is deliberately simple: one dominant tempo, one phase, and a
//! sixteenth-note step. Charts snap their onset times to this grid.

/// A beat grid in source-audio seconds.
#[derive(Clone, Copy, Debug)]
pub struct BeatGrid {
  pub bpm: f32,
  /// Time of the first beat.
  pub phase: f32,
  pub beat: f32,
  /// Quarter of a beat (a sixteenth note).
  pub step: f32,
}

impl Default for BeatGrid {
  fn default() -> Self {
    let beat = 0.5;
    Self { bpm: 120.0, phase: 0.0, beat, step: beat * 0.25 }
  }
}

/// Finds the strongest tempo between 60 and 190 BPM and the phase that hits
/// the most envelope peaks.
///
/// `frame_offset` is the time of the first envelope frame's center in seconds;
/// without it the grid would be reported in frame-index time and every snapped
/// note would land about one analysis hop early.
pub fn detect(envelope: &[f32], hop_seconds: f32, frame_offset: f32) -> BeatGrid {
  if envelope.len() < 16 || hop_seconds <= 0.0 {
    return BeatGrid::default();
  }
  let frames = envelope.len();
  let min_lag = (60.0 / (190.0 * hop_seconds)).round().max(1.0) as usize;
  let max_lag = ((60.0 / (60.0 * hop_seconds)).round() as usize).min(frames / 2).max(min_lag + 1);
  let mean = envelope.iter().sum::<f32>() / frames as f32;
  let centered: Vec<f32> = envelope.iter().map(|value| value - mean).collect();
  let variance = centered.iter().map(|value| value * value).sum::<f32>();
  if variance <= 1e-12 {
    return BeatGrid::default();
  }
  // Only a handful of lags are needed after the search, so compute the
  // normalized autocorrelation on demand instead of storing every score.
  let correlation = |lag: usize| {
    let mut numerator = 0.0;
    let mut tail = 0.0;
    for (a, b) in centered.iter().zip(&centered[lag..]) {
      numerator += a * b;
      tail += b * b;
    }
    let denominator = (variance * tail).sqrt();
    if denominator > 1e-12 { numerator / denominator } else { 0.0 }
  };
  let mut best_lag = min_lag;
  let mut best_score = f32::NEG_INFINITY;
  for lag in min_lag..=max_lag {
    let score = correlation(lag);
    if score > best_score {
      best_score = score;
      best_lag = lag;
    }
  }
  if best_score <= 0.0 {
    return BeatGrid::default();
  }
  // Autocorrelation often peaks at two beats. Prefer the half lag when it has
  // almost the same support, which keeps the grid on the musical beat.
  while best_lag / 2 >= min_lag {
    let half_score = correlation(best_lag / 2);
    if half_score < best_score * 0.82 {
      break;
    }
    best_lag /= 2;
    best_score = half_score;
  }
  let refine = |lag: usize| {
    if lag <= min_lag || lag + 1 > max_lag {
      return lag as f32;
    }
    let y0 = correlation(lag - 1);
    let y1 = correlation(lag);
    let y2 = correlation(lag + 1);
    let denom = y0 - 2.0 * y1 + y2;
    if denom.abs() < 1e-6 { lag as f32 } else { (lag as f32 + 0.5 * (y0 - y2) / denom).clamp(min_lag as f32, max_lag as f32) }
  };
  let lag = refine(best_lag);
  let bpm = (60.0 / (lag * hop_seconds)).clamp(60.0, 190.0);
  let beat = 60.0 / bpm;
  let period = (beat / hop_seconds).max(1.0);
  let phase_steps = period.round().max(1.0) as usize;
  let mut phase = 0.0;
  let mut phase_score = f32::NEG_INFINITY;
  for offset in 0..phase_steps {
    let mut score = 0.0;
    let mut position = offset as f32;
    while position < frames as f32 {
      let index = position.round() as usize;
      if let Some(value) = envelope.get(index) {
        score += *value;
      }
      position += period;
    }
    if score > phase_score {
      phase_score = score;
      phase = offset as f32 * hop_seconds;
    }
  }
  BeatGrid { bpm, phase: frame_offset + phase, beat, step: beat * 0.25 }
}

/// Snaps `time` to the nearest sixteenth note and keeps it inside `duration`.
pub fn snap(time: f32, duration: f32, grid: BeatGrid) -> Option<f32> {
  let offset = (time - grid.phase) / grid.step;
  let snapped = grid.phase + offset.round() * grid.step;
  (snapped >= 0.0 && snapped <= duration - 0.02).then_some(snapped)
}

/// Builds the envelope used for tempo detection from merged band flux.
pub fn envelope(flux: &[f32], channels: usize, frames: usize) -> Vec<f32> {
  let bands = crate::analysis::N_BANDS;
  (0..frames)
    .map(|frame| {
      let mut sum = 0.0;
      for channel in 0..channels {
        let row = (channel * frames + frame) * bands;
        sum += flux[row..row + bands].iter().sum::<f32>();
      }
      sum
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn detects_a_regular_pulse() {
    let hop = 0.01;
    let bpm = 120.0;
    let period = (60.0 / bpm / hop) as usize;
    let mut envelope = vec![0.0; 800];
    for frame in (5..800).step_by(period) {
      envelope[frame] = 1.0;
    }
    let grid = detect(&envelope, hop, 0.0);
    assert!((grid.bpm - bpm).abs() < 3.0, "bpm {}", grid.bpm);
    assert!((grid.phase - 0.05).abs() < 0.03, "phase {}", grid.phase);
    let shifted = detect(&envelope, hop, 0.02);
    assert!((shifted.phase - grid.phase - 0.02).abs() < 1e-5);
  }

  #[test]
  fn snap_lands_on_step() {
    let grid = BeatGrid::default();
    let snapped = snap(0.63, 2.0, grid).unwrap();
    assert!((snapped - 0.625).abs() < 1e-5);
  }

  #[test]
  fn empty_envelope_uses_default() {
    assert_eq!(detect(&[], 0.01, 0.0).bpm, 120.0);
  }
}
