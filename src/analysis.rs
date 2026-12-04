//! Offline spectral analysis of decoded PCM.
//!
//! The analysis is intentionally self contained: ffmpeg only hands us raw
//! interleaved samples, every feature used by the chart generator is derived
//! here. All feature matrices are flat (`frame * BANDS + band`) to keep the
//! per-channel allocation count low.

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rayon::iter::{IntoParallelIterator, ParallelIterator};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

pub const FFT_SIZE: usize = 2048;
pub const HOP: usize = 512;
pub const BANDS: usize = 48;
pub const MIN_HZ: f32 = 30.0;
pub const MAX_HZ: f32 = 16_000.0;
/// Fewest frames worth handing to one worker; below this a thread costs more
/// than the FFTs it would run.
const MIN_PARALLEL_FRAMES: usize = 512;
/// How often the caller's progress callback is refreshed while workers run.
const PROGRESS_POLL: Duration = Duration::from_millis(50);
/// Completion is checked more often than progress is reported, so a short but
/// wide analysis is not stalled by the reporting interval.
const COMPLETION_POLL: Duration = Duration::from_millis(5);
/// Upper bound for analysis workers, so a long track cannot monopolize every
/// core the desktop and the audio engine need.
const MAX_WORKERS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandInfo {
  pub low_hz: f32,
  pub high_hz: f32,
  pub center_hz: f32,
}

// #[derive(Clone, Debug, Default)]
// pub struct ChannelBands {
//   /// Log-compressed band amplitude, normalized per band to roughly 0..1.
//   pub energy: Box<[f32]>,
//   /// Positive frame-to-frame change of `energy`, normalized to 0..1.
//   pub flux: Box<[f32]>,
//   /// Spectral centroid in Hz for every frame.
//   pub centroid: Box<[f32]>,
//   /// RMS of the analysis window for every frame.
//   pub rms: Box<[f32]>,
// }
// impl ChannelBands {
//   #[inline]
//   pub fn energy_at(&self, frame: usize, band: usize) -> f32 { self.energy[frame * BANDS + band] }

//   #[inline]
//   pub fn flux_at(&self, frame: usize, band: usize) -> f32 { self.flux[frame * BANDS + band] }
// }
#[derive(Clone, Debug, Default)]
pub struct ChannelBands {
  frames: u32,
  buf: Box<[f32]>,
}
pub struct ChannelBandsRef<'a> {
  pub energy: &'a mut [f32],
  pub flux: &'a mut [f32],
  pub centroid: &'a mut [f32],
  pub rms: &'a mut [f32],
}
impl ChannelBands {
  pub fn new(frames: u32) -> Self { Self { frames, buf: vec![0.0; frames as usize * (BANDS * 2 + 2)].into() } }

  #[inline]
  fn frame_count(&self) -> usize { self.frames as usize }

  pub fn energy(&self) -> &[f32] { &self.buf[..self.frame_count() * BANDS] }

  pub fn energy_at(&self, frame: usize, band: usize) -> f32 { self.energy()[frame * BANDS + band] }

  pub fn flux(&self) -> &[f32] { &self.buf[self.frame_count() * BANDS..self.frame_count() * BANDS * 2] }

  pub fn flux_at(&self, frame: usize, band: usize) -> f32 { self.flux()[frame * BANDS + band] }

  pub fn centroid(&self) -> &[f32] {
    let start = self.frame_count() * BANDS * 2;
    &self.buf[start..start + self.frame_count()]
  }

  pub fn rms(&self) -> &[f32] { &self.buf[self.frame_count() * (BANDS * 2 + 1)..] }

  pub fn energy_mut(&mut self) -> &mut [f32] { &mut self.buf[..self.frames as usize * BANDS] }

  pub fn flux_mut(&mut self) -> &mut [f32] { &mut self.buf[self.frames as usize * BANDS..self.frames as usize * BANDS * 2] }

  pub fn centroid_mut(&mut self) -> &mut [f32] {
    let (start, end) = (self.frames as usize * BANDS * 2, self.frames as usize * (BANDS * 2 + 1));
    &mut self.buf[start..end]
  }

  pub fn rms_mut(&mut self) -> &mut [f32] { &mut self.buf[self.frames as usize * (BANDS * 2 + 1)..] }

  #[inline]
  pub fn disjoint_mut(&mut self) -> ChannelBandsRef<'_> {
    let f = self.frame_count();
    let n = f * BANDS;
    let [energy, flux, centroid, rms] = unsafe { self.buf.get_disjoint_unchecked_mut([0..n, n..n * 2, n * 2..n * 2 + f, n * 2 + f..n * 2 + f * 2]) };
    ChannelBandsRef { energy, flux, centroid, rms }
  }
}

#[derive(Clone, Debug)]
pub struct Analysis {
  /// Source channel count; the loader accepts at most eight.
  pub source_channels: u8,
  pub frames: u32,
  pub sample_rate: u32,
  pub hop_seconds: f32,
  /// Time of the first analysis frame's center, in seconds.
  pub frame_offset: f32,
  pub duration: f32,
  pub bands: [BandInfo; 48],
  pub channels: Vec<ChannelBands>,
  /// Peak amplitude per bucket, used to draw a waveform.
  pub waveform: Vec<f32>,
}

/// Log-spaced band layout for a given sample rate.
pub fn fine_bands(sample_rate: u32) -> [BandInfo; 48] {
  let nyquist = sample_rate as f32 * 0.5;
  let high = MAX_HZ.min(nyquist * 0.95);
  let ratio = (high / MIN_HZ).powf(1.0 / BANDS as f32);
  std::array::from_fn::<_, BANDS, _>(|i| {
    let low_hz = MIN_HZ * ratio.powi(i as i32);
    let high_hz = MIN_HZ * ratio.powi(i as i32 + 1);
    BandInfo { low_hz, high_hz, center_hz: (low_hz * high_hz).sqrt() }
  })
}

/// Inclusive-exclusive range of fine bands overlapping `range` Hz.
pub fn band_range(bands: &[BandInfo], range: Range<f32>) -> Range<usize> {
  let start = bands.iter().position(|b| b.high_hz > range.start).unwrap_or(bands.len());
  let end = bands.iter().position(|b| b.low_hz >= range.end).unwrap_or(bands.len());
  start..end.max(start)
}

/// Linear-interpolated percentile of `values` (0..=1). Returns 0 for empty input.
pub fn percentile(values: impl IntoIterator<Item = f32>, p: f32) -> f32 {
  let mut buf: Vec<_> = values.into_iter().filter(|v| v.is_finite()).collect();
  percentile_buf(&mut buf, p)
}
pub fn percentile_buf(buf: &mut [f32], p: f32) -> f32 {
  if buf.is_empty() {
    return 0.0;
  }
  let pos = p.clamp(0.0, 1.0) * (buf.len() - 1) as f32;
  let lo = pos.floor() as usize;
  let frac = pos - lo as f32;
  let lo_value = *buf.select_nth_unstable_by(lo, f32::total_cmp).1;
  if frac == 0.0 {
    return lo_value;
  }
  let hi_value = *buf.select_nth_unstable_by(lo + 1, f32::total_cmp).1;
  lo_value + (hi_value - lo_value) * frac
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
  let window: [f32; FFT_SIZE] = std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / FFT_SIZE as f32).cos());

  let mut planner = RealFftPlanner::new();
  let fft = planner.plan_fft_forward(FFT_SIZE);
  let mut spectra: Vec<ChannelBands> = (0..channels).map(|_| ChannelBands::new(frames as u32)).collect();
  analyze_spectra(fft, samples, channels, frames, &window, &bands, &bins, &mut spectra, progress);

  for out in &mut spectra {
    normalize(out, frames);
  }
  progress(1.0);
  Analysis {
    sample_rate,
    source_channels: channels as u8,
    frames: frames as u32,
    hop_seconds: HOP as f32 / sample_rate as f32,
    frame_offset: FFT_SIZE as f32 / (2.0 * sample_rate as f32),
    duration: total_frames as f32 / sample_rate as f32,
    bands,
    channels: spectra,
    waveform: waveform_peaks(samples, channels, 1024),
  }
}

/// One worker's slice of one channel's feature matrices, covering
/// `rms.len()` consecutive analysis frames starting at `first_frame`.
struct ChunkJob<'a> {
  channel: usize,
  first_frame: usize,
  energy: &'a mut [f32],
  centroid: &'a mut [f32],
  rms: &'a mut [f32],
}

/// Number of frame/channel units to run concurrently. One core is kept free for
/// the UI, audio device and any background programs; the FFT plan itself is
/// shared because `realfft::RealToComplex` is `Sync`.
fn worker_budget(total_units: usize) -> usize {
  let available = std::thread::available_parallelism().map_or(1, |threads| threads.get().saturating_sub(1)).clamp(1, MAX_WORKERS);
  available.min(total_units.div_ceil(MIN_PARALLEL_FRAMES).max(1))
}

/// Splits every channel's frame range into chunks and analyses the chunks
/// concurrently, writing disjoint slices so no locking is needed. A single
/// worker (short tracks, or a machine with only one usable core) runs the
/// chunks in order and reports progress per frame.
fn analyze_spectra(fft: Arc<dyn RealToComplex<f32>>, samples: &[f32], channels: usize, frames: usize, window: &[f32; FFT_SIZE], bands: &[BandInfo], bins: &[(usize, usize)], spectra: &mut [ChannelBands], progress: &mut dyn FnMut(f32)) {
  if frames == 0 || channels == 0 {
    return;
  }
  let total_units = frames * channels;
  let workers = worker_budget(total_units);
  let per_channel = workers.div_ceil(channels).max(1).min(frames.div_ceil(MIN_PARALLEL_FRAMES).max(1));
  let chunk_frames = frames.div_ceil(per_channel).max(1);

  let mut jobs = Vec::new();
  for (channel, out) in spectra.iter_mut().enumerate() {
    let ChannelBandsRef { mut energy, mut centroid, mut rms, .. } = out.disjoint_mut();
    let mut first_frame = 0;
    while first_frame < frames {
      let len = chunk_frames.min(frames - first_frame);
      let (energy_chunk, remaining) = energy.split_at_mut(len * BANDS);
      energy = remaining;
      let (centroid_chunk, remaining) = centroid.split_at_mut(len);
      centroid = remaining;
      let (rms_chunk, remaining) = rms.split_at_mut(len);
      rms = remaining;
      jobs.push(ChunkJob { channel, first_frame, energy: energy_chunk, centroid: centroid_chunk, rms: rms_chunk });
      first_frame += len;
    }
  }

  let done = AtomicUsize::new(0);
  // A single-core budget runs every channel in order; spawning one thread per
  // channel would otherwise exceed the budget on small or many-channel inputs.
  if workers <= 1 || jobs.len() <= 1 {
    for job in jobs {
      let report = |units: usize| progress(units as f32 / total_units as f32);
      analyze_chunk(fft.as_ref(), samples, channels, job, window, bands, bins, &done, report);
    }
    return;
  }

  // One thread per batch, never more than the worker budget, so a source with
  // more channels than the machine has cores does not oversubscribe it.
  let worker_count = workers.min(jobs.len()).max(1);
  let mut batches: Vec<Vec<ChunkJob>> = (0..worker_count).map(|_| Vec::new()).collect();
  for (index, job) in jobs.into_iter().enumerate() {
    batches[index % worker_count].push(job);
  }
  std::thread::scope(|scope| {
    let mut handles = Vec::with_capacity(batches.len());
    for batch in batches {
      let fft = fft.clone();
      let done = &done;
      handles.push(scope.spawn(move || {
        for job in batch {
          analyze_chunk(fft.as_ref(), samples, channels, job, window, bands, bins, done, |_| {});
        }
      }));
    }
    let mut reported = None;
    while !handles.iter().all(|handle| handle.is_finished()) {
      let due = reported.is_none_or(|reported: Instant| reported.elapsed() >= PROGRESS_POLL);
      if due {
        progress((done.load(Ordering::Relaxed).min(total_units)) as f32 / total_units as f32);
        reported = Some(Instant::now());
      }
      std::thread::sleep(COMPLETION_POLL);
    }
    for handle in handles {
      handle.join().expect("spectral analysis worker panicked");
    }
  });
}
/// Analyses one chunk for one channel. The FFT plan is shared, while the
/// working buffer and scratch space are allocated once per chunk, so the
/// allocating `process` is never used per frame. A real-input transform runs an
/// N/2-point complex FFT plus a split step and keeps only N/2+1 bins, so it does
/// less work and touches less memory than the same-size complex transform.
#[allow(clippy::too_many_arguments)]
fn analyze_chunk(fft: &dyn RealToComplex<f32>, samples: &[f32], channels: usize, job: ChunkJob<'_>, window: &[f32; FFT_SIZE], bands: &[BandInfo], bins: &[(usize, usize)], done: &AtomicUsize, mut report: impl FnMut(usize)) {
  let ChunkJob { channel, first_frame, energy, centroid, rms } = job;
  let mut buffer = [0.0f32; FFT_SIZE];
  let mut spectrum = [Complex::default(); FFT_SIZE / 2 + 1];
  let mut scratch = vec![Complex::default(); fft.get_scratch_len()];
  for local in 0..rms.len() {
    let start = (first_frame + local) * HOP;
    // Each chunk already runs on its own worker thread. A nested rayon pass
    // would hand 2048 elements to the pool for every frame, paying far more in
    // scheduling than the window multiply and sum cost sequentially.
    let mut sum_sq = 0.0;
    for (i, slot) in buffer.iter_mut().enumerate() {
      let sample = samples[(start + i) * channels + channel];
      *slot = sample * window[i];
      sum_sq = sample.mul_add(sample, sum_sq);
    }
    fft.process_with_scratch(&mut buffer, &mut spectrum, &mut scratch).expect("analysis FFT buffers have the planned lengths");
    rms[local] = (sum_sq / FFT_SIZE as f32).sqrt();

    let mut weighted = 0.0;
    let mut weight = 0.0;
    let energy = &mut energy[local * BANDS..(local + 1) * BANDS];
    for (band, (lo, hi)) in bins.iter().enumerate() {
      let power: f32 = spectrum[*lo..*hi].iter().map(|bin| bin.norm_sqr()).sum();
      let amplitude = (power / (hi - lo) as f32).sqrt() / (FFT_SIZE as f32 * 0.5);
      energy[band] = amplitude.mul_add(8.0, 1.0).ln();
      weighted += amplitude * bands[band].center_hz;
      weight += amplitude;
    }
    centroid[local] = if weight > 1e-9 { weighted / weight } else { 0.0 };

    let units = done.fetch_add(1, Ordering::Relaxed) + 1;
    if units % 64 == 0 {
      report(units);
    }
  }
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
  let n = frames * BANDS;
  let ChannelBandsRef { energy, flux, .. } = out.disjoint_mut();
  let rows = energy.as_chunks_mut::<BANDS>().0;
  let mut buf = Vec::new();
  for b in 0..BANDS {
    buf.clear();
    buf.extend(rows.iter().map(|frame| frame[b]).filter(|v| v.is_finite()));
    let reference = percentile_buf(&mut buf, 0.98);
    if reference > 1e-4 {
      rows.iter_mut().for_each(|frame| frame[b] = (frame[b] / reference).clamp(0.0, 1.0));
    }
  }
  if frames > 1 {
    for ((dst, &curr), &prev) in std::iter::zip(std::iter::zip(&mut flux[BANDS..], &energy[BANDS..]), &energy[..n - BANDS]) {
      *dst = (curr - prev).max(0.0);
    }
  }
  buf.clear();
  buf.extend_from_slice(flux);
  let reference = percentile_buf(&mut buf, 0.99);
  if reference > 1e-5 {
    flux.iter_mut().for_each(|v| *v = (*v / reference).clamp(0.0, 1.0));
  } else {
    flux.fill(0.0);
  }
}
/// Peak absolute sample per bucket, used as a lightweight waveform thumbnail.
pub fn waveform_peaks(samples: &[f32], channels: usize, buckets: usize) -> Vec<f32> {
  let frames = samples.len() / channels.max(1);
  if frames == 0 || buckets == 0 {
    return vec![];
  }
  let buckets = buckets.min(frames);
  (0..buckets)
    .into_par_iter()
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

  fn tone(seconds: f32, sample_rate: u32, hz: f32) -> Vec<f32> { (0..(seconds * sample_rate as f32) as usize).map(|i| (TAU * hz * i as f32 / sample_rate as f32).sin() * 0.5).collect() }

  #[test]
  fn bands_cover_audio_range() {
    let bands = fine_bands(48_000);
    assert_eq!(bands.len(), BANDS);
    assert!(bands[0].low_hz >= MIN_HZ - 0.01);
    assert!(bands[BANDS - 1].high_hz <= MAX_HZ + 0.01);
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
    let dominant = (0..BANDS).max_by(|&a, &b| analysis.channels[0].energy_at(10, a).total_cmp(&analysis.channels[0].energy_at(10, b))).unwrap();
    let center = analysis.bands[dominant].center_hz;
    assert!((center - 440.0).abs() < 60.0, "dominant band {center} Hz");
    assert!(analysis.channels[0].centroid()[10] > 200.0);
  }

  #[test]
  fn silence_is_finite_and_quiet() {
    let analysis = analyze(&vec![0.0; 48_000], 1, 48_000);
    assert!(analysis.channels[0].energy().iter().all(|v| v.is_finite()));
    assert!(analysis.channels[0].energy().iter().all(|&v| v == 0.0));
    assert!(analysis.waveform.iter().all(|&v| v == 0.0));
  }

  #[test]
  fn percentile_interpolates() {
    assert!((percentile([1.0, 2.0, 3.0], 0.5) - 2.0).abs() < 1e-6);
    assert_eq!(percentile([], 0.5), 0.0);
  }

  /// Long enough for the worker pool to split both channels into several
  /// frame chunks; each channel must still land in its own feature matrix.
  #[test]
  fn stereo_channels_stay_separate_across_worker_chunks() {
    let rate = 48_000u32;
    let frames = rate as usize * 9;
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
      let t = frame as f32 / rate as f32;
      let left = (TAU * 220.0 * t).sin() * 0.5;
      let right = (TAU * 3_000.0 * t).sin() * 0.25;
      samples.extend([left, right]);
    }
    let analysis = analyze(&samples, 2, rate);
    assert_eq!(analysis.channels.len(), 2);

    let dominant_hz = |channel: usize| {
      let data = &analysis.channels[channel];
      let frame = data.rms().len() / 2;
      let band = (0..BANDS).max_by(|&a, &b| data.energy_at(frame, a).total_cmp(&data.energy_at(frame, b))).unwrap();
      analysis.bands[band].center_hz
    };
    let left_hz = dominant_hz(0);
    let right_hz = dominant_hz(1);
    assert!((left_hz - 220.0).abs() < 40.0, "left channel dominant {left_hz} Hz");
    assert!((right_hz - 3_000.0).abs() < 450.0, "right channel dominant {right_hz} Hz");
    for (&left, &right) in analysis.channels[0].rms().iter().zip(analysis.channels[1].rms()) {
      assert!((left / right - 2.0).abs() < 0.02, "left {left}, right {right}");
    }
    assert!(analysis.channels.iter().all(|channel| channel.energy().iter().chain(channel.flux()).chain(channel.centroid()).all(|value| value.is_finite())));
  }
}
