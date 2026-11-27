//! Offline spectral analysis of decoded PCM.
//!
//! The analysis is intentionally self contained: ffmpeg only hands us raw
//! interleaved samples, every feature used by the chart generator is derived
//! here. All feature matrices are flat (`frame * N_BANDS + band`) to keep the
//! per-channel allocation count low.

use std::ops::Range;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

pub const FFT_SIZE: usize = 2048;
pub const HOP: usize = 512;
pub const N_BANDS: usize = 48;
pub const MIN_HZ: f32 = 30.0;
pub const MAX_HZ: f32 = 16_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandInfo {
  pub low_hz: f32,
  pub high_hz: f32,
  pub center_hz: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ChannelBands {
  /// Log-compressed band amplitude, normalized per band to roughly 0..1.
  pub energy: Vec<f32>,
  /// Positive frame-to-frame change of `energy`, normalized to 0..1.
  pub flux: Vec<f32>,
  /// Spectral centroid in Hz for every frame.
  pub centroid_hz: Vec<f32>,
  /// RMS of the analysis window for every frame.
  pub rms: Vec<f32>,
}

impl ChannelBands {
  #[inline]
  pub fn energy_at(&self, frame: usize, band: usize) -> f32 { self.energy[frame * N_BANDS + band] }

  #[inline]
  pub fn flux_at(&self, frame: usize, band: usize) -> f32 { self.flux[frame * N_BANDS + band] }
}

#[derive(Clone, Debug)]
pub struct Analysis {
  pub sample_rate: u32,
  pub source_channels: usize,
  pub frames: usize,
  pub hop_seconds: f32,
  /// Time of the first analysis frame's center, in seconds.
  pub frame_offset: f32,
  pub duration: f32,
  pub bands: Vec<BandInfo>,
  pub channels: Vec<ChannelBands>,
  /// Peak amplitude per bucket, used to draw a waveform.
  pub waveform: Vec<f32>,
}

/// Log-spaced band layout for a given sample rate.
pub fn fine_bands(sample_rate: u32) -> Vec<BandInfo> {
  let nyquist = sample_rate as f32 * 0.5;
  let high = MAX_HZ.min(nyquist * 0.95);
  let ratio = (high / MIN_HZ).powf(1.0 / N_BANDS as f32);
  (0..N_BANDS)
    .map(|i| {
      let low_hz = MIN_HZ * ratio.powi(i as i32);
      let high_hz = MIN_HZ * ratio.powi(i as i32 + 1);
      BandInfo { low_hz, high_hz, center_hz: (low_hz * high_hz).sqrt() }
    })
    .collect()
}

/// Inclusive-exclusive range of fine bands overlapping `range` Hz.
pub fn band_range(bands: &[BandInfo], range: Range<f32>) -> Range<usize> {
  let start = bands.iter().position(|b| b.high_hz > range.start).unwrap_or(bands.len());
  let end = bands.iter().position(|b| b.low_hz >= range.end).unwrap_or(bands.len());
  start..end.max(start)
}

/// Linear-interpolated percentile of `values` (0..=1). Returns 0 for empty input.
pub fn percentile(values: &[f32], p: f32) -> f32 {
  let mut sorted: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
  if sorted.is_empty() {
    return 0.0;
  }
  let pos = p.clamp(0.0, 1.0) * (sorted.len() - 1) as f32;
  let lo = pos.floor() as usize;
  let hi = pos.ceil() as usize;
  let frac = pos - lo as f32;
  // Only the two order statistics around `pos` are needed, so select them
  // instead of sorting the whole sample.
  let lo_value = *sorted.select_nth_unstable_by(lo, f32::total_cmp).1;
  if lo == hi {
    return lo_value;
  }
  let hi_value = *sorted.select_nth_unstable_by(hi, f32::total_cmp).1;
  lo_value * (1.0 - frac) + hi_value * frac
}

/// Analyze interleaved f32 PCM. `channels` must be at least 1.
pub fn analyze(samples: &[f32], channels: usize, sample_rate: u32) -> Analysis { analyze_with_progress(samples, channels, sample_rate, &mut |_| {}) }

/// Same as [`analyze`], reporting progress in `0..=1`.
pub fn analyze_with_progress(samples: &[f32], channels: usize, sample_rate: u32, progress: &mut dyn FnMut(f32)) -> Analysis {
  let channels = channels.max(1);
  assert!(sample_rate > 0, "sample rate must be positive");
  let total_frames = samples.len() / channels;
  let frames = if total_frames < FFT_SIZE { 0 } else { (total_frames - FFT_SIZE) / HOP + 1 };
  let bands = fine_bands(sample_rate);
  let bins = band_bins(&bands, sample_rate);
  let window: [f32; FFT_SIZE] = std::array::from_fn(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos());

  let mut planner = FftPlanner::new();
  let fft = planner.plan_fft_forward(FFT_SIZE);
  let mut buffer = [Complex::default(); FFT_SIZE];
  let mut spectra: Vec<ChannelBands> = (0..channels).map(|_| ChannelBands { energy: vec![0.0; frames * N_BANDS], flux: vec![0.0; frames * N_BANDS], centroid_hz: vec![0.0; frames], rms: vec![0.0; frames] }).collect();

  for frame in 0..frames {
    let start = frame * HOP;
    for (channel, out) in spectra.iter_mut().enumerate() {
      let mut sum_sq = 0.0;
      for (i, slot) in buffer.iter_mut().enumerate() {
        let sample = samples[(start + i) * channels + channel];
        sum_sq += sample * sample;
        *slot = Complex::new(sample * window[i], 0.0);
      }
      fft.process(&mut buffer);
      out.rms[frame] = (sum_sq / FFT_SIZE as f32).sqrt();

      let mut weighted = 0.0;
      let mut weight = 0.0;
      for (band, (lo, hi)) in bins.iter().enumerate() {
        let mut power = 0.0;
        for bin in *lo..*hi {
          power += buffer[bin].norm_sqr();
        }
        let amplitude = (power / (hi - lo) as f32).sqrt() / (FFT_SIZE as f32 * 0.5);
        let energy = amplitude.mul_add(8.0, 1.0).ln();
        out.energy[frame * N_BANDS + band] = energy;
        weighted += amplitude * bands[band].center_hz;
        weight += amplitude;
      }
      out.centroid_hz[frame] = if weight > 1e-9 { weighted / weight } else { 0.0 };
    }

    if frame % 64 == 0 && frames > 0 {
      progress(frame as f32 / frames as f32);
    }
  }

  for out in &mut spectra {
    normalize(out, frames);
  }
  progress(1.0);
  let waveform = waveform_peaks(samples, channels, 1024);
  Analysis { sample_rate, source_channels: channels, frames, hop_seconds: HOP as f32 / sample_rate as f32, frame_offset: FFT_SIZE as f32 / (2.0 * sample_rate as f32), duration: total_frames as f32 / sample_rate as f32, bands, channels: spectra, waveform }
}

fn band_bins(bands: &[BandInfo], sample_rate: u32) -> Vec<(usize, usize)> {
  let bin_hz = sample_rate as f32 / FFT_SIZE as f32;
  let nyquist_bin = FFT_SIZE / 2;
  bands
    .iter()
    .map(|band| {
      let lo = ((band.low_hz / bin_hz).floor() as usize).clamp(1, nyquist_bin - 1);
      let hi = ((band.high_hz / bin_hz).ceil() as usize).clamp(lo + 1, nyquist_bin);
      (lo, hi)
    })
    .collect()
}

fn normalize(out: &mut ChannelBands, frames: usize) {
  let mut band = Vec::with_capacity(frames);
  for b in 0..N_BANDS {
    band.clear();
    band.extend((0..frames).map(|f| out.energy[f * N_BANDS + b]));
    let reference = percentile(&band, 0.98);
    if reference > 1e-4 {
      for f in 0..frames {
        out.energy[f * N_BANDS + b] = (out.energy[f * N_BANDS + b] / reference).clamp(0.0, 1.0);
      }
    }
  }

  // Fill the already allocated flux matrix in place instead of building a
  // second full-size buffer and replacing the first.
  for f in 1..frames {
    for b in 0..N_BANDS {
      let delta = out.energy[f * N_BANDS + b] - out.energy[(f - 1) * N_BANDS + b];
      out.flux[f * N_BANDS + b] = delta.max(0.0);
    }
  }
  let reference = percentile(&out.flux, 0.99);
  if reference > 1e-5 {
    for value in &mut out.flux {
      *value = (*value / reference).clamp(0.0, 1.0);
    }
  } else {
    out.flux.fill(0.0);
  }
}

/// Peak absolute sample per bucket, used as a lightweight waveform thumbnail.
pub fn waveform_peaks(samples: &[f32], channels: usize, buckets: usize) -> Vec<f32> {
  let frames = samples.len() / channels.max(1);
  if frames == 0 || buckets == 0 {
    return Vec::new();
  }
  let buckets = buckets.min(frames);
  (0..buckets)
    .map(|b| {
      let start = b * frames / buckets;
      let end = ((b + 1) * frames / buckets).max(start + 1);
      samples[start * channels..end * channels].iter().fold(0.0f32, |peak, s| peak.max(s.abs()))
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn tone(seconds: f32, sample_rate: u32, hz: f32) -> Vec<f32> { (0..(seconds * sample_rate as f32) as usize).map(|i| (std::f32::consts::TAU * hz * i as f32 / sample_rate as f32).sin() * 0.5).collect() }

  #[test]
  fn bands_cover_audio_range() {
    let bands = fine_bands(48_000);
    assert_eq!(bands.len(), N_BANDS);
    assert!(bands[0].low_hz >= MIN_HZ - 0.01);
    assert!(bands[N_BANDS - 1].high_hz <= MAX_HZ + 0.01);
    let range = band_range(&bands, 100.0..1000.0);
    assert!(!range.is_empty());
    assert!(bands[range.start].high_hz > 100.0);
    assert!(bands[range.end - 1].low_hz < 1000.0);
  }

  #[test]
  fn tone_has_energy_near_its_frequency() {
    let samples = tone(0.5, 48_000, 440.0);
    let analysis = analyze(&samples, 1, 48_000);
    assert!(analysis.frames > 40);
    let dominant = (0..N_BANDS).max_by(|&a, &b| analysis.channels[0].energy_at(10, a).total_cmp(&analysis.channels[0].energy_at(10, b))).unwrap();
    let center = analysis.bands[dominant].center_hz;
    assert!((center - 440.0).abs() < 60.0, "dominant band {center} Hz");
    assert!(analysis.channels[0].centroid_hz[10] > 200.0);
  }

  #[test]
  fn silence_is_finite_and_quiet() {
    let analysis = analyze(&vec![0.0; 48_000], 1, 48_000);
    assert!(analysis.channels[0].energy.iter().all(|v| v.is_finite()));
    assert!(analysis.channels[0].energy.iter().all(|&v| v == 0.0));
    assert!(analysis.waveform.iter().all(|&v| v == 0.0));
  }

  #[test]
  fn percentile_interpolates() {
    assert!((percentile(&[1.0, 2.0, 3.0], 0.5) - 2.0).abs() < 1e-6);
    assert_eq!(percentile(&[], 0.5), 0.0);
  }
}
