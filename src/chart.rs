//! Chart generation: turn spectral flux into beat-aligned, playable notes.
//!
//! Lane 0 is the lowest frequency present in the track and the last lane is
//! the highest. Onsets are snapped to a detected sixteenth-note grid, then
//! placed as holds (low), hits (middle), or pass notes (high).

use std::ops::Range;

use NoteKind::{Hit, Hold, Pass};

use crate::analysis::{Analysis, N_BANDS, band_range, percentile};
use crate::beat::{self, BeatGrid};
use crate::config::{Params, channel_groups};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
  Pass,
  Hit,
  Hold,
}

impl NoteKind {
  pub fn label(self) -> &'static str {
    match self {
    Pass => "经过",
    Hit => "打击",
    Hold => "长按",
    }
  }
}

#[derive(Clone, Copy, Debug)]
pub struct Note {
  /// Start time in source-audio seconds.
  pub time: f32,
  pub lane: usize,
  pub kind: NoteKind,
  /// Hold length in seconds; zero for the other kinds.
  pub duration: f32,
  pub channel: usize,
  /// Normalized onset strength used for visual intensity.
  pub strength: f32,
}

impl Note {
  pub fn end(&self) -> f32 { self.time + self.duration }
}

#[derive(Clone, Debug, Default)]
pub struct Chart {
  pub bpm: f32 = 0.0,
  pub notes: Vec<Note> = vec![],
  pub duration: f32 = 0.0,
  pub lane_count: usize = 0,
  pub channels: usize = 0,
  pub lanes_per_channel: usize = 0,
}

impl Chart {
  pub fn is_empty(&self) -> bool { self.notes.is_empty() }

  pub fn nps(&self) -> f32 { if self.duration <= 0.0 { 0.0 } else { self.notes.len() as f32 / self.duration } }

  pub fn counts(&self) -> (usize, usize, usize) {
    self.notes.iter().fold((0, 0, 0), |(p, h, l), note| match note.kind {
    Pass => (p + 1, h, l),
    Hit => (p, h + 1, l),
    Hold => (p, h, l + 1),
    })
  }

  pub fn last_note_time(&self) -> f32 { self.notes.last().map_or(0.0, Note::end) }

  /// Fills `counts` with the number of notes in each lane.
  pub fn lane_counts_into(&self, counts: &mut [usize]) {
    counts.fill(0);
    for note in &self.notes {
      if let Some(slot) = counts.get_mut(note.lane) {
        *slot += 1;
      }
    }
  }

  /// Number of notes in each lane.
  pub fn lane_counts(&self) -> Box<[usize]> {
    let mut counts = vec![0; self.lane_count].into_boxed_slice();
    self.lane_counts_into(&mut counts);
    counts
  }
}

/// Feature matrices after joining source channels into `target` groups.
struct Merged {
  energy: Vec<f32>,
  flux: Vec<f32>,
  centroid: Vec<f32>,
  rms: Vec<f32>,
  channels: usize,
  frames: usize,
}

impl Merged {
  fn new(analysis: &Analysis, target: usize) -> Self {
    let groups = channel_groups(analysis.source_channels, target);
    let channels = groups.len();
    let frames = analysis.frames;
    let mut energy = vec![0.0; channels * frames * N_BANDS];
    let mut flux = vec![0.0; channels * frames * N_BANDS];
    let mut centroid = vec![0.0; channels * frames];
    let mut rms = vec![0.0; channels * frames];
    for (group_index, group) in groups.iter().enumerate() {
      let scale = 1.0 / group.len().max(1) as f32;
      for frame in 0..frames {
        for band in 0..N_BANDS {
          let mut e = 0.0;
          let mut f = 0.0;
          for &source in group {
            let channel = &analysis.channels[source];
            e += channel.energy_at(frame, band);
            f += channel.flux_at(frame, band);
          }
          let index = (group_index * frames + frame) * N_BANDS + band;
          energy[index] = e * scale;
          flux[index] = f * scale;
        }
        let c = group.iter().map(|&s| analysis.channels[s].centroid_hz[frame]).sum::<f32>() * scale;
        centroid[group_index * frames + frame] = c;
        let loudness = group.iter().map(|&s| analysis.channels[s].rms[frame]).sum::<f32>() * scale;
        rms[group_index * frames + frame] = loudness;
      }
    }
    Self { energy, flux, centroid, rms, channels, frames }
  }

  fn rms_at(&self, channel: usize, frame: usize) -> f32 { self.rms[channel * self.frames + frame] }

  /// Mean RMS in `[from, to)` frames for one analysis channel.
  fn mean_rms(&self, channel: usize, from: usize, to: usize) -> f32 {
    let base = channel * self.frames;
    let from = from.min(self.frames);
    let to = to.min(self.frames);
    if from >= to {
      return 0.0;
    }
    self.rms[base + from..base + to].iter().sum::<f32>() / (to - from) as f32
  }
}

/// Greedy onset selection sorted by strength, then beat-snapped lane placement.
pub fn generate(analysis: &Analysis, params: &Params) -> Chart {
  let target = params.merge_channels.clamp(1, analysis.source_channels.max(1));
  let lanes_per_channel = params.effective_lanes_per_channel();
  let lane_count = target * lanes_per_channel;
  let mut chart = Chart { duration: analysis.duration, lane_count, channels: target, lanes_per_channel, .. };
  if analysis.frames == 0 || lane_count == 0 {
    return chart;
  }

  let merged = Merged::new(analysis, target);
  let grid = beat::detect(&beat::envelope(&merged.flux, merged.channels, merged.frames), analysis.hop_seconds, analysis.frame_offset);
  chart.bpm = grid.bpm;
  let frequency = content_range(analysis);
  let loudness_reference = percentile(merged.rms.iter().copied(), 0.90).max(1e-4);
  let loudness_window = (0.22 / analysis.hop_seconds).round().max(1.0) as usize;
  let mut candidates = vec![];
  for channel in 0..target {
    let scores = channel_scores(analysis, &merged, channel, params);
    let reference = percentile(scores.iter().copied(), 0.95);
    if reference < 1e-4 {
      continue;
    }
    let smooth = smooth_scores(&scores);
    for frame in 2..merged.frames.saturating_sub(2) {
      let strength = smooth[frame] / reference;
      if strength < 0.06 || !is_peak(&smooth, frame) {
        continue;
      }
      let raw_time = analysis.frame_offset + frame as f32 * analysis.hop_seconds;
      if raw_time < 0.02 {
        continue;
      }
      let Some(time) = beat::snap(raw_time, analysis.duration, grid) else {
        continue;
      };
      let before = merged.mean_rms(channel, frame.saturating_sub(loudness_window), frame);
      let after = merged.mean_rms(channel, frame + 1, frame + loudness_window + 1);
      candidates.push(Candidate {
        time,
        frame,
        channel,
        strength,
        centroid: merged.centroid[channel * merged.frames + frame],
        loudness: merged.rms_at(channel, frame) / loudness_reference,
        before_loudness: before / loudness_reference,
        after_loudness: after / loudness_reference,
      });
    }
  }
  if candidates.is_empty() {
    return chart;
  }

  candidates.sort_by(|a, b| b.strength.total_cmp(&a.strength));
  let target_notes = (analysis.duration * params.density).round().clamp(0.0, 4000.0) as usize;
  if target_notes == 0 {
    return chart;
  }
  let quota = ((target_notes as f32 / target as f32) * 1.3).ceil() as usize + 2;
  let gap_frames = (0.075 / analysis.hop_seconds).round().max(1.0) as usize;
  let mut occupied = vec![false; target * merged.frames];
  let mut per_channel = vec![0usize; target];
  let mut selected = vec![];
  for candidate in &candidates {
    if selected.len() >= target_notes {
      break;
    }
    if per_channel[candidate.channel] >= quota {
      continue;
    }
    let row = candidate.channel * merged.frames;
    let start = candidate.frame.saturating_sub(gap_frames);
    let end = (candidate.frame + gap_frames + 1).min(merged.frames);
    if occupied[row + start..row + end].iter().any(|&value| value) {
      continue;
    }
    occupied[row + start..row + end].fill(true);
    per_channel[candidate.channel] += 1;
    selected.push(*candidate);
  }

  selected.sort_by(|a, b| a.time.total_cmp(&b.time));
  let selected_strengths: Vec<f32> = selected.iter().map(|candidate| candidate.strength).collect();
  // Easier charts can lean on pass notes; harder charts reserve more peaks for hits.
  let pass_share = (0.48 - 0.02 * (params.difficulty.saturating_sub(1)) as f32).clamp(0.28, 0.48);
  let small_cut = percentile(selected_strengths.iter().copied(), pass_share);
  let high_cut = percentile(selected_strengths, 0.58);
  // Rank every candidate pitch once, so a repeated melody keeps the same lane
  // instead of drifting with the local selection.
  let mut pitch_ranks: Vec<f32> = candidates.iter().map(|candidate| candidate.centroid).collect();
  pitch_ranks.sort_by(f32::total_cmp);
  let mut sustain_levels: Vec<f32> = candidates.iter().map(|candidate| candidate.before_loudness.max(candidate.after_loudness)).collect();
  sustain_levels.sort_by(f32::total_cmp);
  let sustain_reference = percentile(sustain_levels, 0.72).max(1e-3);
  let sustain_cut = sustain_reference * (1.0 - (params.hold_ratio - 0.14) * 0.5).clamp(0.68, 1.0);
  let mut lane_free = vec![f32::NEG_INFINITY; lane_count];
  let mut roll = 0x9E37_79B9_7F4A_7C15u64;
  for candidate in &selected {
    let preferred = lane_for_rank(candidate.centroid, &pitch_ranks, lane_count);
    let Some(lane) = choose_lane(preferred, lane_count, candidate.time, &lane_free, &mut roll) else {
      continue;
    };
    let (kind, duration) = choose_kind(candidate, lane, lane_count, grid, small_cut, high_cut, sustain_cut);
    let duration = if kind == Hold { duration.min(analysis.duration - candidate.time - 0.08).max(0.0) } else { 0.0 };
    let kind = if kind == Hold && duration < grid.step { Hit } else { kind };
    lane_free[lane] = if kind == Hold { candidate.time + duration + 0.10 } else { candidate.time + 0.045 };
    chart.notes.push(Note { time: candidate.time, lane, kind, duration: if kind == Hold { duration } else { 0.0 }, channel: candidate.channel, strength: candidate.strength.min(2.0) });
  }

  add_coverage(&mut chart, analysis, &merged, grid, params, &frequency, lane_count, loudness_reference, &pitch_ranks);
  strip_hits_inside_holds(&mut chart);
  ensure_all_lanes(&mut chart, &candidates, &frequency, lane_count);
  strip_hits_inside_holds(&mut chart);
  chart.notes.sort_by(|a, b| a.time.total_cmp(&b.time));
  chart
}

/// Adds pass notes on visibly loud regions that the density-limited selection
/// left empty, so a track never has audible, completely chartless passages.
fn add_coverage(chart: &mut Chart, analysis: &Analysis, merged: &Merged, grid: BeatGrid, params: &Params, frequency: &Range<f32>, lane_count: usize, loudness_reference: f32, pitch_ranks: &[f32]) {
  let min_gap = if params.difficulty <= 4 { 0.50 } else { 0.32 };
  let loud_threshold = 0.52;
  let mut last_added = f32::NEG_INFINITY;
  for frame in 2..merged.frames.saturating_sub(2) {
    let channel = (0..merged.channels).max_by(|a, b| merged.rms_at(*a, frame).total_cmp(&merged.rms_at(*b, frame))).unwrap_or(0);
    let level = merged.rms_at(channel, frame) / loudness_reference;
    if level < loud_threshold {
      continue;
    }
    let raw_time = analysis.frame_offset + frame as f32 * analysis.hop_seconds;
    let Some(time) = beat::snap(raw_time, analysis.duration, grid) else {
      continue;
    };
    if time - last_added < min_gap {
      continue;
    }
    if chart.notes.iter().any(|note| (note.time - time).abs() < min_gap * 0.8) {
      continue;
    }
    let centroid = merged.centroid[channel * merged.frames + frame];
    let lane = if pitch_ranks.is_empty() { lane_for(centroid, frequency, lane_count) } else { lane_for_rank(centroid, pitch_ranks, lane_count) };
    if inside_hold(chart, lane, time) {
      continue;
    }
    chart.notes.push(Note { time, lane, kind: Pass, duration: 0.0, channel, strength: level.min(2.0) });
    last_added = time;
  }
}

fn smooth_scores(scores: &[f32]) -> Vec<f32> {
  (0..scores.len())
    .map(|frame| {
      let prev = scores[frame.saturating_sub(1)];
      let next = scores[(frame + 1).min(scores.len() - 1)];
      (prev + 2.0 * scores[frame] + next) * 0.25
    })
    .collect()
}

fn is_peak(scores: &[f32], frame: usize) -> bool { scores[frame] >= scores[frame - 1] && scores[frame] >= scores[frame - 2] && scores[frame] > scores[frame + 1] && scores[frame] > scores[frame + 2] }

/// The actual low/high frequency limits of the track, derived from per-band
/// average energy rather than from the analyzer's fixed 30 Hz–16 kHz range.
fn content_range(analysis: &Analysis) -> Range<f32> {
  let mut per_band = [0.0f32; N_BANDS];
  for channel in &analysis.channels {
    for frame in 0..analysis.frames {
      for (band, value) in per_band.iter_mut().enumerate() {
        *value += channel.energy_at(frame, band);
      }
    }
  }
  let max = per_band.iter().copied().fold(0.0, f32::max);
  if max <= 1e-5 {
    return 30.0..16_000.0;
  }
  let threshold = max * 0.04;
  let low = per_band.iter().position(|&value| value > threshold).unwrap_or(0);
  let high = per_band.iter().rposition(|&value| value > threshold).unwrap_or(N_BANDS - 1);
  let low_hz = analysis.bands[low].low_hz.max(30.0);
  let high_hz = analysis.bands[high].high_hz.min(16_000.0);
  if high_hz / low_hz < 2.0 { 30.0..16_000.0 } else { low_hz..high_hz }
}

fn lane_for_rank(centroid: f32, sorted: &[f32], lanes: usize) -> usize {
  if lanes <= 1 || sorted.is_empty() {
    return 0;
  }
  let rank = sorted.partition_point(|value| *value < centroid);
  (rank * lanes / sorted.len()).min(lanes - 1)
}

fn lane_for(centroid: f32, frequency: &Range<f32>, lanes: usize) -> usize {
  if lanes <= 1 {
    return 0;
  }
  let low = frequency.start.max(20.0);
  let high = frequency.end.max(low * 1.01);
  let normalized = ((centroid.max(low) / low).ln() / (high / low).ln()).clamp(0.0, 1.0);
  (normalized * (lanes - 1) as f32).round() as usize
}

fn choose_lane(preferred: usize, lanes: usize, time: f32, lane_free: &[f32], roll: &mut u64) -> Option<usize> {
  let mut best: Option<(usize, f32)> = None;
  for (lane, free_at) in lane_free.iter().enumerate().take(lanes) {
    if *free_at > time + 0.002 {
      continue;
    }
    let distance = preferred.abs_diff(lane) as f32;
    let cost = distance + next_roll(roll) * 0.15;
    if best.is_none_or(|(_, current)| cost < current) {
      best = Some((lane, cost));
    }
  }
  best.map(|(lane, _)| lane)
}

fn inside_hold(chart: &Chart, lane: usize, time: f32) -> bool { chart.notes.iter().any(|note| note.kind == Hold && note.lane == lane && time > note.time + 0.01 && time < note.end() - 0.01) }

fn ensure_all_lanes(chart: &mut Chart, candidates: &[Candidate], frequency: &Range<f32>, lane_count: usize) {
  let mut counts = [0usize; 8];
  chart.lane_counts_into(&mut counts);
  for (lane, &count) in counts.iter().take(lane_count).enumerate() {
    if count > 0 {
      continue;
    }
    let mut added = 0;
    for candidate in candidates.iter().filter(|candidate| lane_for(candidate.centroid, frequency, lane_count) == lane) {
      if inside_hold(chart, lane, candidate.time) {
        continue;
      }
      if chart.notes.iter().any(|note| note.lane == lane && (note.time - candidate.time).abs() < 0.12) {
        continue;
      }
      chart.notes.push(Note { time: candidate.time, lane, kind: Hit, duration: 0.0, channel: candidate.channel, strength: candidate.strength.min(2.0) });
      added += 1;
      if added >= 2 {
        break;
      }
    }
    if added == 0 {
      let fallback = if lane == 0 {
        candidates.iter().filter(|candidate| !inside_hold(chart, lane, candidate.time)).min_by(|a, b| a.centroid.total_cmp(&b.centroid))
      } else if lane + 1 == lane_count {
        candidates.iter().filter(|candidate| !inside_hold(chart, lane, candidate.time)).max_by(|a, b| a.centroid.total_cmp(&b.centroid))
      } else {
        candidates.iter().find(|candidate| !inside_hold(chart, lane, candidate.time))
      };
      if let Some(candidate) = fallback {
        chart.notes.push(Note { time: candidate.time, lane, kind: Hit, duration: 0.0, channel: candidate.channel, strength: candidate.strength.min(2.0) });
      }
    }
  }
}

/// A hit note whose onset lies under a hold cylinder in the same lane is
/// unreadable, so drop it.
fn strip_hits_inside_holds(chart: &mut Chart) {
  let holds: Vec<(usize, f32, f32)> = chart.notes.iter().filter(|note| note.kind == Hold).map(|note| (note.lane, note.time, note.end())).collect();
  if holds.is_empty() {
    return;
  }
  chart.notes.retain(|note| note.kind != Hit || !holds.iter().any(|&(lane, start, end)| lane == note.lane && note.time > start + 0.01 && note.time < end - 0.01));
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
  time: f32,
  frame: usize,
  channel: usize,
  strength: f32,
  centroid: f32,
  /// RMS at the onset and the mean RMS before/after it, relative to the track's loud reference.
  loudness: f32,
  before_loudness: f32,
  after_loudness: f32,
}

fn channel_scores(analysis: &Analysis, merged: &Merged, channel: usize, params: &Params) -> Vec<f32> {
  let frames = merged.frames;
  let bands = &analysis.bands;
  let base = channel * frames * N_BANDS;
  let mut weighted = vec![0.0f32; frames];
  for gain_band in &params.gain_bands {
    let range = band_range(bands, gain_band.range.clone());
    if range.is_empty() {
      continue;
    }
    for (frame, weight) in weighted.iter_mut().enumerate().take(frames) {
      let row = base + frame * N_BANDS;
      let sum: f32 = merged.flux[row + range.start..row + range.end].iter().sum();
      *weight += sum / range.len() as f32 * gain_band.gain;
    }
  }
  if params.gate_bands.is_empty() {
    return weighted;
  }
  let gates: Vec<_> = params
    .gate_bands
    .iter()
    .filter_map(|gate| {
      let range = band_range(bands, gate.range.clone());
      (!range.is_empty()).then_some((range, gate.threshold))
    })
    .collect();
  if gates.is_empty() {
    return weighted;
  }
  let mut scores = vec![0.0f32; frames];
  for frame in 0..frames {
    let row = base + frame * N_BANDS;
    let mut passed = 0.0;
    for (range, threshold) in &gates {
      let energy: f32 = merged.energy[row + range.start..row + range.end].iter().sum::<f32>() / range.len() as f32;
      passed += smoothstep(*threshold, 1.0, energy);
    }
    scores[frame] = weighted[frame] * (0.2 + 0.8 * passed / gates.len() as f32);
  }
  scores
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
  let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
  t * t * (3.0 - 2.0 * t)
}

/// Classifies an onset by its peak level and the loudness around it:
/// small peaks become pass notes, medium/high peaks become hits, and a high
/// peak inside a sustained loud passage becomes a hold. When several lanes are
/// available, holds are spread over alternating lanes so one column does not
/// own every long note.
fn choose_kind(candidate: &Candidate, lane: usize, lane_count: usize, grid: BeatGrid, small_cut: f32, high_cut: f32, sustain_cut: f32) -> (NoteKind, f32) {
  let high_peak = candidate.strength >= high_cut;
  let small_peak = candidate.strength < small_cut;
  let sustained = candidate.before_loudness.max(candidate.after_loudness) >= sustain_cut && candidate.loudness > 0.35;
  let hold_lane = lane_count <= 1 || lane % 2 == 0;
  if high_peak && sustained && hold_lane {
    // The loudness around the onset tells us the sound keeps going; hold for
    // roughly one beat, capped so a hold never eats the next phrase.
    let duration = (grid.beat * 1.15).clamp(0.36, 1.0);
    if duration >= grid.step {
      return (Hold, duration);
    }
  }
  if small_peak { (Pass, 0.0) } else { (Hit, 0.0) }
}

fn next_roll(state: &mut u64) -> f32 {
  let mut x = *state;
  x ^= x >> 12;
  x ^= x << 25;
  x ^= x >> 27;
  *state = x;
  ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u32 << 24) as f32
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::analysis::{ChannelBands, fine_bands};

  fn synthetic() -> Analysis {
    let frames = 240;
    let mut energy = vec![0.0; frames * N_BANDS];
    let mut flux = vec![0.0; frames * N_BANDS];
    let mut centroid = vec![0.0; frames];
    for frame in (5..frames).step_by(12) {
      for band in 0..8 {
        energy[frame * N_BANDS + band] = 0.9;
        flux[frame * N_BANDS + band] = 1.0;
      }
      centroid[frame] = 100.0;
    }
    for frame in (9..frames).step_by(9) {
      for band in 24..32 {
        energy[frame * N_BANDS + band] = 0.8;
        flux[frame * N_BANDS + band] = 0.9;
      }
      centroid[frame] = 2_000.0;
    }
    Analysis {
      sample_rate: 48_000,
      source_channels: 1,
      frames,
      hop_seconds: 512.0 / 48_000.0,
      frame_offset: 2048.0 / 96_000.0,
      duration: 4.0,
      bands: fine_bands(48_000),
      channels: vec![ChannelBands { energy, flux, centroid_hz: centroid, rms: vec![0.2; frames] }],
      waveform: vec![0.2; 64],
    }
  }

  #[test]
  fn generates_sorted_playable_notes() {
    let analysis = synthetic();
    let mut params = Params::default();
    params.merge_channels = 1;
    params.lanes_per_channel = 2;
    params.density = 6.0;
    let chart = generate(&analysis, &params);
    assert!(!chart.notes.is_empty());
    assert_eq!(chart.lane_count, 2);
    assert!(chart.notes.windows(2).all(|window| window[0].time <= window[1].time));
    assert!(chart.notes.iter().all(|note| note.lane < chart.lane_count && note.time >= 0.0));
    let (_, _, holds) = chart.counts();
    assert!(holds > 0);
    assert!(chart.nps() > 0.5);
    assert!(chart.lane_counts().iter().all(|&count| count > 0));
  }

  #[test]
  fn hold_does_not_overlap_next_note_in_same_lane() {
    let analysis = synthetic();
    let mut params = Params::default();
    params.merge_channels = 1;
    params.lanes_per_channel = 1;
    params.density = 5.0;
    let chart = generate(&analysis, &params);
    for pair in chart.notes.windows(2) {
      assert!(pair[0].end() <= pair[1].time + 0.001, "hold overlaps next note");
    }
  }

  #[test]
  fn strips_hits_inside_the_same_hold_lane() {
    let hold = Note { time: 1.0, lane: 0, kind: Hold, duration: 0.8, channel: 0, strength: 1.0 };
    let inside = Note { time: 1.3, lane: 0, kind: Hit, duration: 0.0, channel: 0, strength: 1.0 };
    let other_lane = Note { time: 1.3, lane: 1, kind: Hit, duration: 0.0, channel: 0, strength: 1.0 };
    let at_start = Note { time: 1.0, lane: 1, kind: Hit, duration: 0.0, channel: 0, strength: 1.0 };
    let mut chart = Chart { bpm: 120.0, notes: vec![hold, inside, other_lane, at_start], duration: 3.0, lane_count: 2, channels: 1, lanes_per_channel: 2 };
    strip_hits_inside_holds(&mut chart);
    assert_eq!(chart.notes.len(), 3);
    assert!(chart.notes.iter().any(|note| note.time == 1.3 && note.lane == 1));
  }

  #[test]
  fn holds_contain_no_hits_in_their_lane() {
    let analysis = synthetic();
    let mut params = Params::default();
    params.merge_channels = 1;
    params.lanes_per_channel = 2;
    params.density = 8.0;
    let chart = generate(&analysis, &params);
    for hold in chart.notes.iter().filter(|note| note.kind == Hold) {
      for hit in chart.notes.iter().filter(|note| note.kind == Hit && note.lane == hold.lane) {
        assert!(!(hit.time > hold.time + 0.001 && hit.time < hold.end() - 0.001), "hit at {} inside hold {}..{}", hit.time, hold.time, hold.end());
      }
    }
  }

  #[test]
  fn every_lane_has_notes_on_a_multi_channel_chart() {
    let mut analysis = synthetic();
    analysis.source_channels = 2;
    analysis.channels.push(analysis.channels[0].clone());
    let mut params = Params::default();
    params.merge_channels = 2;
    params.lanes_per_channel = 2;
    let chart = generate(&analysis, &params);
    assert_eq!(chart.channels, 2);
    assert_eq!(chart.lane_count, 4);
    assert!(chart.lane_counts().iter().all(|&count| count > 0));
    assert!(chart.notes.iter().all(|note| note.lane < 4));
  }

  #[test]
  fn pitch_mapping_spans_the_frequency_extremes() {
    let frequency = 30.0..16_000.0;
    assert_eq!(lane_for(40.0, &frequency, 4), 0);
    assert_eq!(lane_for(12_000.0, &frequency, 4), 3);
    assert_eq!(lane_for(900.0, &frequency, 1), 0);
  }

  #[test]
  fn peak_levels_choose_pass_hit_hold() {
    let grid = BeatGrid::default();
    let base = Candidate { time: 1.0, frame: 10, channel: 0, strength: 0.9, centroid: 500.0, loudness: 0.9, before_loudness: 0.2, after_loudness: 0.2 };
    let (small, _) = choose_kind(&Candidate { strength: 0.3, ..base }, 0, 4, grid, 0.5, 0.7, 0.5);
    let (medium, _) = choose_kind(&Candidate { strength: 0.6, ..base }, 0, 4, grid, 0.5, 0.7, 0.5);
    let (high, _) = choose_kind(&Candidate { strength: 0.95, ..base }, 0, 4, grid, 0.5, 0.7, 0.5);
    let (sustained, duration) = choose_kind(&Candidate { strength: 0.95, before_loudness: 0.9, after_loudness: 0.9, ..base }, 0, 4, grid, 0.5, 0.7, 0.5);
    assert_eq!(small, Pass);
    assert_eq!(medium, Hit);
    assert_eq!(high, Hit);
    assert_eq!(sustained, Hold);
    assert!(duration >= grid.step);
  }

  #[test]
  fn holds_are_distributed_across_lanes() {
    let grid = BeatGrid::default();
    let candidate = Candidate { time: 1.0, frame: 10, channel: 0, strength: 0.95, centroid: 120.0, loudness: 1.0, before_loudness: 1.0, after_loudness: 1.0 };
    let mut holds = 0;
    for lane in 0..4 {
      if choose_kind(&candidate, lane, 4, grid, 0.5, 0.7, 0.5).0 == Hold {
        holds += 1;
      }
    }
    assert!(holds > 0 && holds < 4, "holds should not claim every lane");
  }

  #[test]
  fn repeated_pitch_keeps_its_lane() {
    let frequency = 40.0..10_000.0;
    let first = lane_for(880.0, &frequency, 6);
    for _ in 0..8 {
      assert_eq!(lane_for(880.0, &frequency, 6), first);
    }
  }

  #[test]
  fn notes_land_on_the_detected_beat_grid() {
    let analysis = synthetic();
    let params = Params::default();
    let merged = Merged::new(&analysis, 1);
    let grid = beat::detect(&beat::envelope(&merged.flux, merged.channels, merged.frames), analysis.hop_seconds, analysis.frame_offset);
    let mut params = params;
    params.merge_channels = 1;
    params.lanes_per_channel = 2;
    let chart = generate(&analysis, &params);
    for note in &chart.notes {
      let position = (note.time - grid.phase) / grid.step;
      assert!((position - position.round()).abs() < 0.02, "note {} is off beat", note.time);
    }
  }
}
