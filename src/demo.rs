//! Built-in demo track so the game can be tried without a media file.
//!
//! The loop is deterministic: a four-chord synthwave progression with kick,
//! snare, hats, bass, pad and a pentatonic lead. It deliberately has strong
//! transients in several frequency ranges so every generated note kind shows up.

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;

use crate::analysis::analyze_with_progress;
use crate::loader::{DECODE_RATE, LoadedMedia, MediaInfo};
use crate::timing::StageTimer;

const BPM: f32 = 128.0;
const SECONDS: f32 = 52.0;

pub fn demo_media(progress: &mut dyn FnMut(f32, &str)) -> LoadedMedia {
  let mut timer = StageTimer::start();
  progress(0.02, "合成演示曲目…");
  let samples = timer.time("合成", synthesize);
  progress(0.3, "分析演示频谱…");
  let analysis = timer.time("频谱分析", || analyze_with_progress(&samples, 2, DECODE_RATE, &mut |p| progress(0.3 + p * 0.68, "分析演示频谱…")));
  let duration = samples.len() as f32 / 2.0 / DECODE_RATE as f32;
  let balance_gain = timer.time("响度均衡", || crate::audio::balance_gain(&samples));
  let hash = crate::song::hash_bytes(b"builtin://neon-pulse");
  let timings = timer.finish();
  progress(1.0, "演示曲目就绪");
  LoadedMedia {
    info: MediaInfo { path: PathBuf::from("builtin://neon-pulse"), title: "Neon Pulse · 内置演示".into(), duration, audio_channels: 2, sample_rate: DECODE_RATE, has_video: false, width: 0, height: 0, fps: 0.0 },
    analysis,
    stereo: Arc::new(samples),
    balance_gain,
    hash,
    first_frame: None,
    timings,
  }
}

fn synthesize() -> Vec<f32> {
  let rate = DECODE_RATE as f32;
  let frames = (SECONDS * rate) as usize;
  let mut out = vec![0.0f32; frames * 2];
  let beat = 60.0 / BPM;
  let bar = beat * 4.0;
  let roots = [45.0, 41.0, 48.0, 43.0];
  let chords = [[0.0, 3.0, 7.0], [0.0, 4.0, 7.0], [0.0, 4.0, 7.0], [0.0, 3.0, 7.0]];
  let melody = [69.0, 72.0, 76.0, 79.0, 76.0, 72.0, 74.0, 71.0, 69.0, 72.0, 76.0, 81.0, 79.0, 76.0, 74.0, 72.0];
  let mut noise = 0x1234_5678u32;
  let mut next_noise = || {
    noise ^= noise << 13;
    noise ^= noise >> 17;
    noise ^= noise << 5;
    (noise as f32 / u32::MAX as f32) * 2.0 - 1.0
  };

  let bars = (SECONDS / bar).ceil() as usize;
  for bar_index in 0..bars {
    let start = bar_index as f32 * bar;
    if start >= SECONDS {
      break;
    }
    let chord_index = bar_index % 4;
    let root = midi_hz(roots[chord_index]);
    let chord = chords[chord_index];
    let intro = bar_index < 2;

    for step in 0..8 {
      let t = start + step as f32 * beat * 0.5;
      if t >= SECONDS {
        break;
      }
      // Kick on every beat, snare on 2 and 4, hats on eighths.
      if step % 2 == 0 {
        add_kick(&mut out, t, 0.95);
      }
      if step == 2 || step == 6 {
        add_noise_hit(&mut out, t, 0.36, 0.16, &mut next_noise);
        add_tone(&mut out, t, 0.12, 180.0, 0.22, 16.0);
      }
      add_noise_hit(&mut out, t, 0.055, 0.028, &mut next_noise);
      if !intro && step % 2 == 1 {
        add_bass(&mut out, t, beat * 0.42, root, 0.20);
      }
    }

    add_pad(&mut out, start, bar, root, chord, if intro { 0.10 } else { 0.075 });
    if !intro {
      for (i, semitone) in melody.iter().enumerate() {
        let t = start + i as f32 * beat * 0.5;
        if t >= SECONDS {
          break;
        }
        add_lead(&mut out, t, beat * 0.42, midi_hz(*semitone), 0.13, i as f32 * 0.37);
      }
    }

    // A riser before every fourth bar keeps the generated build-ups lively.
    if bar_index % 8 == 7 {
      add_riser(&mut out, start + bar - beat * 1.5, beat * 1.5);
    }
  }

  let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
  if peak > 1e-6 {
    let gain = 0.78 / peak;
    for s in &mut out {
      *s = (*s * gain).clamp(-1.0, 1.0);
    }
  }
  out
}

fn midi_hz(note: f32) -> f32 { 440.0 * 2.0f32.powf((note - 69.0) / 12.0) }

fn add_kick(out: &mut [f32], start: f32, amp: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (0.28 * rate) as usize;
  // Envelopes decay by a constant factor per sample; computing one `exp` for
  // the whole hit is much cheaper than one per sample and differs only in the
  // last few bits.
  let freq_decay = (-1.0 / (rate * 32.0)).exp();
  let env_decay = (-1.0 / (rate * 7.0)).exp();
  let mut freq_env = 1.0;
  let mut env = 1.0;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let freq = 46.0 + 110.0 * freq_env;
    let sample = (TAU * freq * t).sin() * env * amp;
    out[idx * 2] += sample;
    out[idx * 2 + 1] += sample;
    freq_env *= freq_decay;
    env *= env_decay;
  }
}

fn add_noise_hit(out: &mut [f32], start: f32, amp: f32, decay: f32, next_noise: &mut impl FnMut() -> f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (decay * 5.0 * rate) as usize;
  let env_decay = (-1.0 / (rate * decay.max(0.001))).exp();
  let mut previous = 0.0;
  let mut env = 1.0;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let white = next_noise();
    let high = white - previous * 0.7;
    previous = white;
    let sample = high * env * amp;
    let pan = if (idx / 64) % 2 == 0 { 0.85 } else { 0.65 };
    out[idx * 2] += sample * pan;
    out[idx * 2 + 1] += sample * (1.5 - pan);
    env *= env_decay;
  }
}

fn add_bass(out: &mut [f32], start: f32, duration: f32, freq: f32, amp: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (duration * rate) as usize;
  let env_decay = (-1.0 / (rate * 3.2)).exp();
  let mut env = 1.0;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let attack = (t * 40.0).min(1.0);
    let phase = TAU * freq * t;
    let (sin, cos) = phase.sin_cos();
    let sample = (sin * 0.8 + 2.0 * sin * cos * 0.2) * (attack * env) * amp;
    out[idx * 2] += sample;
    out[idx * 2 + 1] += sample;
    env *= env_decay;
  }
}

fn add_lead(out: &mut [f32], start: f32, duration: f32, freq: f32, amp: f32, phase_offset: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (duration * rate) as usize;
  let env_decay = (-1.0 / (rate * 4.5)).exp();
  let pan = 0.35 + 0.3 * (phase_offset.cos() * 0.5 + 0.5);
  let mut env = 1.0;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let attack = (t * 90.0).min(1.0);
    let vibrato = 1.0 + 0.006 * (TAU * 5.2 * t + phase_offset).sin();
    let phase = TAU * freq * vibrato * t;
    let sin = phase.sin();
    // sin(3x) = sin(x) * (3 - 4 sin^2(x)); one sine covers both partials.
    let sin3 = sin * (3.0 - 4.0 * sin * sin);
    let sample = (sin * 0.75 + sin3 * 0.12) * (attack * env) * amp;
    out[idx * 2] += sample * (1.3 - pan);
    out[idx * 2 + 1] += sample * pan;
    env *= env_decay;
  }
}

fn add_pad(out: &mut [f32], start: f32, duration: f32, root: f32, chord: [f32; 3], amp: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (duration.min(SECONDS - start) * rate) as usize;
  let freqs = chord.map(|semitone| root * 2.0f32.powf(semitone / 12.0));
  // The envelope and LFO are shared by all chord tones, so walk samples in the
  // outer loop and add every tone there. The former tone-major loop recomputed
  // both transcendentals once per chord tone.
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let env = (t * 2.0).min(1.0) * (1.0 - (t / duration.max(0.001)).clamp(0.0, 1.0)).sqrt();
    let lfo = 0.9 + 0.1 * (TAU * 0.23 * t).sin();
    let gain = env * amp * lfo;
    let mut sample = 0.0;
    for freq in freqs {
      let phase = TAU * freq * t;
      let (sin, cos) = phase.sin_cos();
      sample += (sin + 2.0 * sin * cos * 0.18) * gain;
    }
    out[idx * 2] += sample * 0.9;
    out[idx * 2 + 1] += sample * 1.1;
  }
}

fn add_riser(out: &mut [f32], start: f32, duration: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (duration * rate) as usize;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let progress = t / duration.max(0.001);
    let freq = 220.0 * 2.0f32.powf(progress * 2.0);
    let env = progress * progress * 0.10;
    let sample = (TAU * freq * t).sin() * env;
    out[idx * 2] += sample;
    out[idx * 2 + 1] += sample;
  }
}

fn add_tone(out: &mut [f32], start: f32, duration: f32, freq: f32, amp: f32, decay: f32) {
  let rate = DECODE_RATE as f32;
  let begin = (start * rate) as usize;
  let length = (duration * rate) as usize;
  let env_decay = (-decay / rate).exp();
  let mut env = 1.0;
  for i in 0..length {
    let idx = begin + i;
    if idx * 2 + 1 >= out.len() {
      break;
    }
    let t = i as f32 / rate;
    let sample = (TAU * freq * t).sin() * env * amp;
    out[idx * 2] += sample;
    out[idx * 2 + 1] += sample;
    env *= env_decay;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn demo_is_stereo_and_normalized() {
    let samples = synthesize();
    assert_eq!(samples.len() % 2, 0);
    assert!(samples.iter().all(|s| s.is_finite()));
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak <= 1.0 && peak > 0.5);
  }
}
