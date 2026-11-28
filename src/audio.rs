//! Playback clock and audio output.
//!
//! `rodio` is used directly (instead of Bevy audio) because the gameplay clock
//! and the video pipeline both need the source position, including speed changes.

use std::fmt::Write as _;
use std::io::Write;
use std::num::NonZero;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use rodio::cpal::BufferSize;
use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};

/// Small output buffer: keeps the clock close to the audible position and makes
/// pause/volume changes responsive. Rodio's default is 100 ms, far too much for
/// a rhythm game.
const OUTPUT_BUFFER_FRAMES: u32 = 1024;

struct StretchJob {
  rate: f32,
  rx: Receiver<Result<Vec<f32>, String>>,
}

/// Playback source over a shared PCM buffer, so starting a song does not copy
/// the whole track into the audio engine.
#[derive(Clone)]
struct SharedSamples {
  data: Arc<[f32]>,
  pos: usize,
}

impl SharedSamples {
  fn new(data: Arc<[f32]>) -> Self { Self { data, pos: 0 } }
}

impl Iterator for SharedSamples {
  type Item = f32;

  fn next(&mut self) -> Option<Self::Item> {
    let sample = *self.data.get(self.pos)?;
    self.pos += 1;
    Some(sample)
  }

  fn size_hint(&self) -> (usize, Option<usize>) {
    let remaining = self.data.len().saturating_sub(self.pos);
    (remaining, Some(remaining))
  }
}

impl ExactSizeIterator for SharedSamples {}

impl Source for SharedSamples {
  fn current_span_len(&self) -> Option<usize> { Some(self.data.len().saturating_sub(self.pos)) }

  fn channels(&self) -> ChannelCount { NonZero::new(2).unwrap() }

  fn sample_rate(&self) -> SampleRate { NonZero::new(48_000).unwrap() }

  fn total_duration(&self) -> Option<Duration> { Some(Duration::from_secs_f64(self.data.len() as f64 / (2.0 * 48_000.0))) }
}

pub struct AudioEngine {
  sink: Option<MixerDeviceSink>,
  player: Option<Player>,
  error: Option<String>,
  stretch: Option<StretchJob>,
  prepared: Option<(f32, Arc<[f32]>)>,
  /// Cached hit click, shared by every hit sound player.
  hit: Arc<[f32]>,
  /// Seconds of audio the device has accepted but not played yet.
  output_latency: f32,
  /// Source-audio seconds per second of the played buffer.
  source_scale: f32,
  /// Output latency expressed in source-audio seconds.
  latency_source: f32,
}

impl AudioEngine {
  pub fn new() -> Self {
    let sink = DeviceSinkBuilder::from_default_device().and_then(|builder| builder.with_buffer_size(BufferSize::Fixed(OUTPUT_BUFFER_FRAMES)).open_stream()).or_else(|_| DeviceSinkBuilder::open_default_sink());
    match sink {
    Ok(mut sink) => {
      sink.log_on_drop(false);
      let config = sink.config();
      let output_latency = match config.buffer_size() {
      BufferSize::Fixed(frames) => *frames as f32 / config.sample_rate().get() as f32,
      BufferSize::Default => 0.0,
      };
      Self { sink: Some(sink), player: None, error: None, stretch: None, prepared: None, hit: hit_click(), output_latency, source_scale: 1.0, latency_source: 0.0 }
    }
    Err(error) => Self { sink: None, player: None, error: Some(error.to_string()), stretch: None, prepared: None, hit: hit_click(), output_latency: 0.0, source_scale: 1.0, latency_source: 0.0 },
    }
  }

  /// Starts a pitch-preserving tempo conversion when `rate` is not 1.0.
  /// The countdown gives ffmpeg enough time to prepare before the song starts.
  pub fn prepare_rate(&mut self, stereo: Arc<[f32]>, rate: f32) {
    self.stretch = None;
    self.prepared = None;
    let rate = rate.clamp(0.25, 3.0);
    if (rate - 1.0).abs() < 0.002 || stereo.is_empty() {
      return;
    }
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new().name("audio-stretch".into()).spawn(move || {
      _ = tx.send(stretch_audio(&stereo, rate));
    });
    match spawned {
    Ok(_) => self.stretch = Some(StretchJob { rate, rx }),
    Err(error) => self.error = Some(format!("无法启动倍速音频线程：{error}")),
    }
  }

  /// Returns `true` when no stretch job is running or the pending job finished.
  pub fn poll_stretch(&mut self) -> bool {
    let Some((rate, result)) = self.stretch.as_ref().map(|job| (job.rate, job.rx.try_recv())) else { return true };
    match result {
    Ok(Ok(buffer)) => {
      self.stretch = None;
      self.prepared = Some((rate, Arc::from(buffer)));
      true
    }
    Ok(Err(error)) => {
      self.stretch = None;
      self.error = Some(error);
      true
    }
    Err(TryRecvError::Empty) => false,
    Err(TryRecvError::Disconnected) => {
      self.stretch = None;
      self.error = Some("倍速音频线程异常结束".into());
      true
    }
    }
  }

  /// Plays the original buffer at 1.0×, or a prepared tempo-converted buffer
  /// at 1.0×, so the pitch never follows the playback rate.
  pub fn start_ready(&mut self, stereo: Arc<[f32]>, rate: f32, volume: f32) -> bool {
    let rate = rate.clamp(0.25, 3.0);
    if (rate - 1.0).abs() > 0.002
      && let Some((prepared_rate, buffer)) = self.prepared.take()
      && (prepared_rate - rate).abs() < 0.002
    {
      return self.start_buffer(buffer, 1.0, rate, rate, volume);
    }
    self.start_buffer(stereo, rate, 1.0, rate, volume)
  }

  /// `speed` is rodio's resampling speed, `source_scale` converts played-buffer
  /// seconds to source-audio seconds, and `latency_scale` converts the device
  /// latency to source-audio seconds (always the chart's playback rate).
  fn start_buffer(&mut self, stereo: Arc<[f32]>, speed: f32, source_scale: f32, latency_scale: f32, volume: f32) -> bool {
    self.stop();
    let Some(sink) = &self.sink else { return false };
    if stereo.is_empty() {
      self.error = Some("音频样本为空".into());
      return false;
    }
    let player = Player::connect_new(sink.mixer());
    player.append(SharedSamples::new(stereo));
    player.set_speed(speed.clamp(0.25, 3.0));
    player.set_volume(volume.clamp(0.0, 4.0));
    player.play();
    self.source_scale = source_scale;
    self.latency_source = self.output_latency * latency_scale;
    self.player = Some(player);
    true
  }

  pub fn stop(&mut self) {
    if let Some(player) = self.player.take() {
      player.stop();
    }
  }

  pub fn pause(&self) {
    if let Some(player) = &self.player {
      player.pause();
    }
  }

  /// Changes the main song volume without restarting playback.
  pub fn set_volume(&self, volume: f32) {
    if let Some(player) = &self.player {
      player.set_volume(volume.clamp(0.0, 4.0));
    }
  }

  pub fn resume(&self) {
    if let Some(player) = &self.player {
      player.play();
    }
  }

  /// Audible source-audio seconds. `Player::get_pos` counts samples the device
  /// has *accepted*, which leads the speakers by the output buffer; subtracting
  /// that buffer keeps notes aligned with what the player actually hears.
  pub fn position(&self) -> Option<f32> {
    let player = self.player.as_ref()?;
    Some((player.get_pos().as_secs_f32() * self.source_scale - self.latency_source).max(0.0))
  }

  pub fn is_active(&self) -> bool { self.player.is_some() }

  /// True once the device has accepted its first buffer, i.e. when audible
  /// playback of the song is about to begin. Used to anchor the gameplay clock
  /// to the audio instead of to the near-silent buffer-fill phase.
  pub fn output_started(&self) -> bool { self.player.as_ref().is_some_and(|player| !player.get_pos().is_zero()) }

  /// True when the main song has reached the end of its sample buffer.
  pub fn finished(&self) -> bool { self.player.as_ref().is_some_and(Player::empty) }

  /// One short, dry click layered over the song for hit feedback.
  pub fn play_hit(&self, volume: f32) {
    let Some(sink) = &self.sink else { return };
    let player = Player::connect_new(sink.mixer());
    player.append(SharedSamples::new(Arc::clone(&self.hit)));
    player.set_volume(volume.clamp(0.0, 1.0));
    player.play();
    player.detach();
  }

  pub fn error(&self) -> Option<&str> { self.error.as_deref() }

  /// Device-free engine for logic tests: every call is a no-op and
  /// [`AudioEngine::is_active`] stays false, like a machine without audio.
  #[cfg(test)]
  pub fn no_output() -> Self { Self { sink: None, player: None, error: None, stretch: None, prepared: None, hit: hit_click(), output_latency: 0.0, source_scale: 1.0, latency_source: 0.0 } }
}

/// Uses ffmpeg's `atempo` filter (chained outside 0.5–2.0×) to change tempo
/// without changing pitch. Input and output are raw interleaved stereo f32.
fn stretch_audio(stereo: &[f32], rate: f32) -> Result<Vec<f32>, String> {
  let mut child = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0", "-af"]).arg(atempo_chain(rate)).args(["-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|error| format!("无法启动 ffmpeg 处理倍速音频：{error}"))?;
  let Some(mut stdin) = child.stdin.take() else { return Err("无法写入 ffmpeg".into()) };
  // A scoped writer borrows the source samples, avoiding a full copy of the
  // decoded track; the scope joins the thread before returning.
  let output = std::thread::scope(|scope| -> Result<_, String> {
    std::thread::Builder::new()
      .name("audio-stretch-write".into())
      .spawn_scoped(scope, move || {
        let mut bytes = Vec::with_capacity(4096 * 4);
        for chunk in stereo.chunks(4096) {
          bytes.clear();
          for sample in chunk {
            bytes.extend_from_slice(&sample.to_le_bytes());
          }
          if stdin.write_all(&bytes).is_err() {
            break;
          }
        }
      })
      .map_err(|error| format!("无法启动倍速音频写入线程：{error}"))?;
    child.wait_with_output().map_err(|error| format!("等待倍速音频处理失败：{error}"))
  })?;
  if !output.status.success() {
    return Err(format!("倍速音频处理失败：{}", String::from_utf8_lossy(&output.stderr).trim()));
  }
  if output.stdout.len() < 4 {
    return Err("倍速音频处理结果为空".into());
  }
  let samples = output.stdout.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])).collect();
  Ok(samples)
}

fn atempo_chain(rate: f32) -> String {
  let mut rate = rate.clamp(0.25, 3.0);
  let mut chain = String::with_capacity(48);
  while rate > 2.001 {
    chain.push_str("atempo=2.0,");
    rate /= 2.0;
  }
  while rate < 0.499 {
    chain.push_str("atempo=0.5,");
    rate /= 0.5;
  }
  _ = write!(chain, "atempo={rate:.5},aresample=48000");
  chain
}

/// 80 ms stereo click: a bright transient plus a short pitched body.
fn hit_click() -> Arc<[f32]> {
  let rate = 48_000.0f32;
  let frames = (rate * 0.08) as usize;
  (0..frames)
    .into_iter()
    .flat_map(|i| {
      let t = i as f32 / rate;
      let body = (std::f32::consts::TAU * 760.0 * t).sin() * (-t * 44.0).exp();
      let sparkle = (std::f32::consts::TAU * 1_520.0 * t).sin() * (-t * 70.0).exp() * 0.4;
      let click = (-t * 240.0).exp() * 0.5;
      let sample = ((body + sparkle + click) * 0.32).clamp(-1.0, 1.0);
      [sample, sample]
    })
    .collect()
}

impl Default for AudioEngine {
  fn default() -> Self { Self::new() }
}

/// Gain that brings a track's median short-time loudness close to a common
/// target, capped so normalization never pushes the peak into clipping.
pub fn balance_gain(stereo: &[f32]) -> f32 {
  const FRAME_SECONDS: f32 = 0.05;
  const TARGET_RMS: f32 = 0.11;
  const MIN_GAIN: f32 = 0.2;
  const MAX_GAIN: f32 = 4.0;
  let frame_len = (48_000.0 * FRAME_SECONDS) as usize * 2;
  if stereo.len() < frame_len {
    return 1.0;
  }
  let mut levels: Vec<f32> = stereo
    .chunks_exact(frame_len)
    .filter_map(|frame| {
      let rms = (frame.iter().map(|sample| sample * sample).sum::<f32>() / frame.len() as f32).sqrt();
      (rms > 1e-4).then_some(rms)
    })
    .collect();
  if levels.is_empty() {
    return 1.0;
  }
  let middle = levels.len() / 2;
  let (_, median, _) = levels.select_nth_unstable_by(middle, f32::total_cmp);
  let median = *median;
  let gain = (TARGET_RMS / median).clamp(MIN_GAIN, MAX_GAIN);
  let peak = stereo.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
  if peak > 1e-4 { gain.min(0.98 / peak) } else { 1.0 }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn constant(amplitude: f32, seconds: f32) -> Vec<f32> {
    let frames = (48_000.0 * seconds) as usize;
    vec![amplitude; frames * 2]
  }

  #[test]
  fn silence_keeps_unit_gain() {
    assert_eq!(balance_gain(&[]), 1.0);
    assert_eq!(balance_gain(&vec![0.0; 48_000]), 1.0);
  }

  #[test]
  fn quiet_tracks_receive_more_gain_than_loud_ones() {
    let quiet = balance_gain(&constant(0.04, 1.0));
    let loud = balance_gain(&constant(0.35, 1.0));
    assert!(quiet > loud, "quiet {quiet} should be boosted above loud {loud}");
    assert!(quiet <= 4.0 && loud >= 0.2);
  }

  #[test]
  fn shared_source_reports_the_whole_buffer_once() {
    let data = Arc::new([0.1, -0.2, 0.3, -0.4]);
    let mut source = SharedSamples::new(data.clone());
    assert_eq!(source.current_span_len(), Some(4));
    assert_eq!(source.total_duration(), Some(Duration::from_secs_f64(4.0 / 96_000.0)));
    assert_eq!(source.next(), Some(0.1));
    assert_eq!(source.next(), Some(-0.2));
    assert_eq!(source.by_ref().count(), 2);
    assert_eq!(source.current_span_len(), Some(0));
  }

  #[test]
  fn stretch_audio_preserves_pitch_while_changing_duration() {
    let rate = 48_000.0;
    let mut sine = Vec::new();
    for i in 0..(rate as usize * 2) {
      let sample = (std::f32::consts::TAU * 440.0 * i as f32 / rate).sin() * 0.5;
      sine.extend([sample, sample]);
    }
    let stretched = stretch_audio(&sine, 2.0).unwrap();
    let ratio = stretched.len() as f32 / sine.len() as f32;
    assert!((ratio - 0.5).abs() < 0.05, "duration ratio {ratio}");
    let left: Vec<f32> = stretched.as_chunks::<2>().0.iter().map(|frame| frame[0]).collect();
    let crossings = left.windows(2).filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0)).count();
    let hz = crossings as f32 / 2.0 / (left.len() as f32 / rate);
    assert!((hz - 440.0).abs() < 25.0, "estimated pitch {hz} Hz");
  }

  #[test]
  fn atempo_chain_stays_inside_filter_limits() {
    assert_eq!(atempo_chain(1.25), "atempo=1.25000,aresample=48000");
    assert_eq!(atempo_chain(3.0), "atempo=2.0,atempo=1.50000,aresample=48000");
    assert_eq!(atempo_chain(0.25), "atempo=0.5,atempo=0.50000,aresample=48000");
  }

  #[test]
  fn gain_respects_peak_headroom() {
    let gain = balance_gain(&constant(0.95, 1.0));
    assert!(gain * 0.95 <= 0.98 + 1e-6, "gain {gain} would clip");
  }
}
