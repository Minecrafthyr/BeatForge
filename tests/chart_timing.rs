//! Regression test: generated notes must line up with the audible onsets,
//! not with the analyzer's frame indices.

use beatforge::config::Params;
use beatforge::{analysis, chart};

fn click_track(seconds: f32, bpm: f32) -> Vec<f32> {
  let rate = 48_000.0f32;
  let frames = (seconds * rate) as usize;
  let mut out = vec![0.0f32; frames * 2];
  let beat = 60.0 / bpm;
  let mut time = 0.5;
  while time < seconds - 0.2 {
    let start = (time * rate) as usize;
    for i in 0..(rate * 0.12) as usize {
      if start + i >= frames {
        break;
      }
      let x = i as f32 / rate;
      let sample = ((std::f32::consts::TAU * 60.0 * x).sin() * (-x * 30.0).exp() * 0.8 + (std::f32::consts::TAU * 900.0 * x).sin() * (-x * 60.0).exp() * 0.4).clamp(-1.0, 1.0);
      out[(start + i) * 2] += sample;
      out[(start + i) * 2 + 1] += sample;
    }
    time += beat;
  }
  out
}

#[test]
fn chart_notes_follow_the_audio_onsets() {
  let bpm = 128.0;
  let samples = click_track(20.0, bpm);
  let analysis = analysis::analyze(&samples, 2, 48_000);
  let mut params = Params::default();
  params.merge_channels = 1;
  params.lanes_per_channel = 1;
  params.density = 2.0;
  params.gate_bands.clear();
  let chart = chart::generate(&analysis, &params);
  assert!(!chart.notes.is_empty());

  let beat = 60.0 / bpm;
  let mut errors: Vec<f32> = chart
    .notes
    .iter()
    .map(|note| {
      let ideal = 0.5 + ((note.time - 0.5) / beat).round() * beat;
      note.time - ideal
    })
    .collect();
  errors.sort_by(f32::total_cmp);
  let median = errors[errors.len() / 2];
  assert!(median.abs() < 0.020, "median timing error {:.1} ms", median * 1000.0);
  // A frame-index beat grid used to be ~21 ms early; guard against the bias.
  assert!(median > -0.015, "notes are {:.1} ms early", median * 1000.0);
}
