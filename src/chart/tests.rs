use super::*;
use crate::analysis::{ChannelBands, ChannelBandsRef, fine_bands};

fn synthetic() -> Analysis {
  let frames = 240;
  let mut c = ChannelBands::new(frames as u32);
  let ChannelBandsRef { energy, flux, centroid, rms } = c.disjoint_mut();
  rms.fill(0.5);
  for frame in (5..frames).step_by(12) {
    for band in 0..8 {
      energy[frame * BANDS + band] = 0.9;
      flux[frame * BANDS + band] = 1.0;
    }
    centroid[frame] = 100.0;
  }
  for frame in (9..frames).step_by(9) {
    for band in 24..32 {
      energy[frame * BANDS + band] = 0.8;
      flux[frame * BANDS + band] = 0.9;
    }
    centroid[frame] = 2_000.0;
  }
  Analysis { sample_rate: 48_000, source_channels: 1, frames: frames as u32, hop_seconds: 512.0 / 48_000.0, frame_offset: 2048.0 / 96_000.0, duration: 4.0, bands: fine_bands(48_000), channels: vec![c], waveform: vec![0.2; 64] }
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
  assert!(chart.notes.iter().all(|note| usize::from(note.lane) < chart.lane_count && note.time >= 0.0));
  let (_, _, holds) = chart.counts();
  assert!(holds > 0);
  assert!(chart.nps() > 0.5);
  assert!(chart.lane_counts().iter().all(|&count| count > 0));
}

#[test]
fn note_distribution_shifts_the_kind_thresholds() {
  let analysis = synthetic();
  let mut params = Params::default();
  params.merge_channels = 1;
  params.lanes_per_channel = 2;
  params.density = 6.0;
  let mut pass_heavy = params.clone();
  pass_heavy.note_distribution = 0.0;
  let mut hold_heavy = params;
  hold_heavy.note_distribution = 1.0;
  let (pass_low, hit_low, hold_low) = generate(&analysis, &pass_heavy).counts();
  let (pass_high, hit_high, hold_high) = generate(&analysis, &hold_heavy).counts();
  assert!(pass_low > pass_high, "lower distribution must keep more pass notes: {pass_low} vs {pass_high}");
  assert!(hit_high + hold_high >= hit_low + hold_low, "higher distribution must keep at least as many hit/hold notes");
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
  assert!(chart.notes.iter().any(|note| note.time == 1.3 && usize::from(note.lane) == 1));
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
  assert!(chart.notes.iter().all(|note| usize::from(note.lane) < 4));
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
  let grid = beat::detect(&beat::envelope(&merged.channel_bands.flux(), merged.channels, merged.frames), analysis.hop_seconds, analysis.frame_offset);
  let mut params = params;
  params.merge_channels = 1;
  params.lanes_per_channel = 2;
  let chart = generate(&analysis, &params);
  for note in &chart.notes {
    let position = (note.time - grid.phase) / grid.step;
    assert!((position - position.round()).abs() < 0.02, "note {} is off beat", note.time);
  }
}

/// Notes and the working candidates are the bulk of a generated chart's
/// memory, so their compact layout is part of the memory budget: a field that
/// grows back is a regression.
#[test]
fn notes_and_candidates_stay_compact() {
  assert_eq!(std::mem::size_of::<Note>(), 16);
  assert_eq!(std::mem::size_of::<Candidate>(), 32);
}
