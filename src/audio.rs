//! Playback clock and audio output.
//!
//! `rodio` is used directly (instead of Bevy audio) because the gameplay clock
//! and the video pipeline both need the source position, including speed changes.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write;
use std::num::NonZero;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use rodio::cpal::BufferSize;
use rodio::{ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};

use crate::chart::NoteKind::{self, Pass};
use crate::config::{NoteSoundMap, SoundChoice, SoundStyle};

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
  /// Style whose two built-in voices are cached; `None` before the first load.
  feedback_style: Option<SoundStyle>,
  /// Currently used feedback samples, shared with every player playing them.
  hit: Arc<[f32]>,
  pass: Arc<[f32]>,
  /// Custom feedback sound files by path, decoded on first use.
  custom: HashMap<String, CustomSound>,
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
      Self {
        sink: Some(sink),
        player: None,
        error: None,
        stretch: None,
        prepared: None,
        feedback_style: None,
        hit: Arc::from([] as [f32; 0]),
        pass: Arc::from([] as [f32; 0]),
        custom: HashMap::new(),
        output_latency,
        source_scale: 1.0,
        latency_source: 0.0,
      }
    }
    Err(error) => Self {
      sink: None,
      player: None,
      error: Some(error.to_string()),
      stretch: None,
      prepared: None,
      feedback_style: None,
      hit: Arc::from([] as [f32; 0]),
      pass: Arc::from([] as [f32; 0]),
      custom: HashMap::new(),
      output_latency: 0.0,
      source_scale: 1.0,
      latency_source: 0.0,
    },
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

  /// Plays the feedback sound one note kind is assigned in `note_sounds`.
  ///
  /// A file that failed to decode falls back to `sound_style`, so a broken path
  /// never silences the feedback.
  pub fn play_note(&mut self, volume: f32, kind: NoteKind, sound_style: SoundStyle, note_sounds: &NoteSoundMap) { self.play_choice(volume, kind, &note_sounds.choice(kind, sound_style), sound_style) }

  /// Plays one explicit [`SoundChoice`], e.g. to audition the sound a button
  /// would assign.
  pub fn play_choice(&mut self, volume: f32, kind: NoteKind, choice: &SoundChoice, fallback: SoundStyle) {
    if let Some(samples) = self.choice_samples(kind, choice, fallback) {
      self.play_voice(samples, volume);
    }
  }

  /// Replaces the cached built-in samples with `style`'s hit and pass voices.
  /// Only the currently used pair is kept, so switching styles frees the old
  /// samples and reuses the new ones until another style replaces them.
  pub fn load_feedback_style(&mut self, style: SoundStyle) {
    if self.feedback_style == Some(style) {
      return;
    }
    self.hit = Arc::from(render_voice(style, false));
    self.pass = Arc::from(render_voice(style, true));
    self.feedback_style = Some(style);
  }

  /// Samples a resolved choice plays. A style uses exactly that style's voice;
  /// a custom file that is empty, missing or failed to decode falls back to
  /// `fallback` so a broken path never silences the feedback.
  fn choice_samples(&mut self, kind: NoteKind, choice: &SoundChoice, fallback: SoundStyle) -> Option<Arc<[f32]>> {
    match choice {
    SoundChoice::Style(style) => {
      self.load_feedback_style(*style);
      Some(self.voice(kind == Pass))
    }
    SoundChoice::File { .. } => match choice.file().and_then(|path| self.custom_file(path)) {
    Some(samples) => Some(samples),
    None => {
      self.load_feedback_style(fallback);
      Some(self.voice(kind == Pass))
    }
    },
    }
  }

  /// Cached sample for a hit or pass feedback sound.
  fn voice(&self, pass: bool) -> Arc<[f32]> { if pass { self.pass.clone() } else { self.hit.clone() } }

  /// Decodes `paths` and caches the result, keeping files that are already
  /// loaded. Bad paths are recorded so the settings page can explain them.
  pub fn load_sound_files<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
    for path in paths {
      self.custom.entry(path.to_owned()).or_insert_with(|| match decode_sound_file(path) {
      Ok(samples) => CustomSound::Ready(samples),
      Err(error) => CustomSound::Failed(error),
      });
    }
  }

  /// Problem reported for `path`, if any: the file was missing, unreadable or
  /// could not be decoded.
  pub fn sound_file_error(&self, path: &str) -> Option<&str> {
    match self.custom.get(path)? {
    CustomSound::Ready(_) => None,
    CustomSound::Failed(error) => Some(error),
    }
  }

  fn custom_file(&self, path: &str) -> Option<Arc<[f32]>> {
    match self.custom.get(path)? {
    CustomSound::Ready(samples) => Some(samples.clone()),
    CustomSound::Failed(_) => None,
    }
  }

  fn play_voice(&self, samples: Arc<[f32]>, volume: f32) {
    let Some(sink) = &self.sink else { return };
    let player = Player::connect_new(sink.mixer());
    player.append(SharedSamples::new(samples));
    player.set_volume(volume.clamp(0.0, 1.0));
    player.play();
    player.detach();
  }

  pub fn error(&self) -> Option<&str> { self.error.as_deref() }

  /// Device-free engine for logic tests: playback is a no-op and
  /// [`AudioEngine::is_active`] stays false, like a machine without audio.
  /// Custom sound files still decode, so their errors are testable.
  #[cfg(test)]
  pub fn no_output() -> Self {
    Self {
      sink: None,
      player: None,
      error: None,
      stretch: None,
      prepared: None,
      feedback_style: None,
      hit: Arc::from([] as [f32; 0]),
      pass: Arc::from([] as [f32; 0]),
      custom: HashMap::new(),
      output_latency: 0.0,
      source_scale: 1.0,
      latency_source: 0.0,
    }
  }
}

/// Uses ffmpeg's `atempo` filter (chained outside 0.5–2.0×) to change tempo
/// without changing pitch. Input and output are raw interleaved stereo f32.
fn stretch_audio(stereo: &[f32], rate: f32) -> Result<Vec<f32>, String> {
  let mut child = Command::new("ffmpeg")
    .args(["-v", "error", "-nostdin", "-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0", "-af"])
    .arg(atempo_chain(rate))
    .args(["-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|error| format!("无法启动 ffmpeg 处理倍速音频：{error}"))?;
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

/// One decoded custom sound file, or the reason it could not be decoded.
enum CustomSound {
  Ready(Arc<[f32]>),
  Failed(String),
}

/// Decodes an audio file into the 48 kHz stereo buffer every voice shares,
/// mixed down to mono, resampled to 48 kHz and truncated to
/// [`MAX_CUSTOM_SECONDS`] so one long file cannot monopolize memory. The
/// conversion happens here so playback never converts on the audio thread.
fn decode_sound_file(path: &str) -> Result<Arc<[f32]>, String> {
  let file = std::fs::File::open(path).map_err(|error| format!("无法打开音效文件：{error}"))?;
  let decoder = Decoder::new(std::io::BufReader::new(file)).map_err(|error| format!("无法解码音效文件：{error}"))?;
  let channels = usize::from(decoder.channels().get());
  let rate = decoder.sample_rate().get();
  let max_frames = MAX_CUSTOM_SECONDS as usize * SOUND_RATE as usize;
  let mut samples = Vec::with_capacity(48_000 * 2);
  // Rodio's resampler can return an empty stream for Vorbis files, so the
  // source is mixed down first (where rate conversion leaves it untouched) and
  // converted to 48 kHz afterwards.
  for frame in decoder.collect::<Vec<f32>>().chunks(channels).take(max_frames) {
    let mono = frame.iter().sum::<f32>() / channels as f32;
    samples.extend([mono, mono]);
  }
  resample(&samples, rate, SOUND_RATE as u32)
}

/// Linearly interpolates stereo `samples` from `from` Hz to `to` Hz. Feedback
/// sounds are short transients, which linear interpolation reproduces well
/// enough; a same-rate conversion is a plain copy.
fn resample(samples: &[f32], from: u32, to: u32) -> Result<Arc<[f32]>, String> {
  if from == to || samples.is_empty() {
    return Ok(Arc::from(samples));
  }
  let frames = samples.len() / 2;
  let ratio = f64::from(from) / f64::from(to);
  let output_frames = ((frames as f64) / ratio).round() as usize;
  let mut output = Vec::with_capacity(output_frames * 2);
  for out in 0..output_frames {
    let position = out as f64 * ratio;
    let index = (position as usize).min(frames - 1);
    let fraction = (position - index as f64) as f32;
    let next = (index + 1).min(frames - 1);
    for channel in 0..2 {
      let first = samples[index * 2 + channel];
      let second = samples[next * 2 + channel];
      output.push(first + (second - first) * fraction);
    }
  }
  Ok(Arc::from(output))
}

/// Feedback samples share the 48 kHz stereo format of [`SharedSamples`].
const SOUND_RATE: f32 = 48_000.0;

/// Longest custom feedback sound kept; a longer file is truncated.
const MAX_CUSTOM_SECONDS: u32 = 10;

/// Renders a style's full hit voice or its lighter pass tap.
fn render_voice(style: SoundStyle, pass: bool) -> Vec<f32> {
  let sine = |freq: f32, t: f32| (std::f32::consts::TAU * freq * t).sin();
  match (style, pass) {
  (SoundStyle::Crisp, false) => render(0.10, 0.55, move |t| sine(1_180.0, t) * (-t * 55.0).exp() + sine(2_360.0, t) * (-t * 90.0).exp() * 0.35 + (-t * 320.0).exp() * 0.45),
  // High-passed noise burst shaped like the demo track's eighth-note hats.
  (SoundStyle::Crisp, true) => {
    let mut noise = Noise::new(0x51ed_2701);
    let mut previous = 0.0;
    render(0.05, 0.30, move |t| {
      let white = noise.next();
      let high = white - previous * 0.72;
      previous = white;
      high * (-t * 38.0).exp()
    })
  }
  (SoundStyle::Classic, false) => render(0.08, 0.55, move |t| (sine(760.0, t) * (-t * 44.0).exp() + sine(1_520.0, t) * (-t * 70.0).exp() * 0.4 + (-t * 240.0).exp() * 0.5) * 0.32),
  (SoundStyle::Classic, true) => render(0.05, 0.26, move |t| sine(980.0, t) * (-t * 62.0).exp() * 0.55 + sine(1_960.0, t) * (-t * 100.0).exp() * 0.25 + (-t * 340.0).exp() * 0.4),
  (SoundStyle::Wood, false) => {
    let mut noise = Noise::new(0x7f4a_7c15);
    let mut previous = 0.0;
    render(0.10, 0.60, move |t| {
      let white = noise.next();
      let attack = white - previous * 0.6;
      previous = white;
      sine(740.0, t) * (-t * 80.0).exp() * 0.7 + sine(1_480.0, t) * (-t * 130.0).exp() * 0.22 + attack * (-t * 420.0).exp() * 0.3
    })
  }
  (SoundStyle::Wood, true) => {
    let mut noise = Noise::new(0x3c6e_f35f);
    let mut previous = 0.0;
    render(0.045, 0.30, move |t| {
      let white = noise.next();
      let attack = white - previous * 0.5;
      previous = white;
      sine(1_240.0, t) * (-t * 120.0).exp() * 0.6 + sine(2_480.0, t) * (-t * 190.0).exp() * 0.18 + attack * (-t * 500.0).exp() * 0.2
    })
  }
  (SoundStyle::Bell, false) => render(0.22, 0.58, move |t| sine(1_046.5, t) * (-t * 20.0).exp() * 0.6 + sine(1_568.0, t) * (-t * 25.0).exp() * 0.42 + sine(2_093.0, t) * (-t * 32.0).exp() * 0.3 + sine(2_637.0, t) * (-t * 42.0).exp() * 0.18),
  (SoundStyle::Bell, true) => render(0.075, 0.28, move |t| sine(2_349.3, t) * (-t * 65.0).exp() * 0.55 + sine(3_136.0, t) * (-t * 90.0).exp() * 0.25 + sine(3_951.1, t) * (-t * 120.0).exp() * 0.12),
  }
}

/// Renders `seconds` of mono samples into stereo and normalizes the peak to
/// `peak`, so every style stays inside the mixer's headroom.
fn render(seconds: f32, peak: f32, mut voice: impl FnMut(f32) -> f32) -> Vec<f32> {
  let frames = (SOUND_RATE * seconds) as usize;
  let mut samples = Vec::with_capacity(frames * 2);
  for frame in 0..frames {
    let sample = voice(frame as f32 / SOUND_RATE);
    samples.extend([sample, sample]);
  }
  let max = samples.iter().fold(0.0f32, |max, sample| max.max(sample.abs()));
  if max > 1e-6 {
    let gain = peak / max;
    for sample in &mut samples {
      *sample *= gain;
    }
  }
  samples
}

/// Deterministic white noise for the noisy feedback voices.
struct Noise(u32);

impl Noise {
  fn new(seed: u32) -> Self { Self(seed | 1) }

  fn next(&mut self) -> f32 {
    self.0 ^= self.0 << 13;
    self.0 ^= self.0 >> 17;
    self.0 ^= self.0 << 5;
    (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
  }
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
  fn every_style_has_a_shorter_lighter_pass_voice() {
    let mut audio = AudioEngine::no_output();
    let peak = |samples: &[f32]| samples.iter().fold(0.0f32, |max, sample| max.max(sample.abs()));
    let mut previous_hits: Option<Arc<[f32]>> = None;
    for style in SoundStyle::ALL {
      audio.load_feedback_style(style);
      let hit = audio.hit.clone();
      let pass = audio.pass.clone();
      assert!(!hit.is_empty() && !pass.is_empty(), "{style:?} must have both voices");
      assert!(hit.iter().chain(pass.iter()).all(|sample| sample.is_finite() && sample.abs() <= 1.0), "{style:?} must stay finite and unclipped");
      assert!(pass.len() < hit.len(), "{style:?} pass tap must be shorter than the hit");
      assert!(peak(&pass) < peak(&hit), "{style:?} pass tap must be lighter than the hit");
      if let Some(previous) = previous_hits {
        assert_ne!(&*previous, &*hit, "{style:?} hit voice must differ from the last style");
      }
      previous_hits = Some(hit);
    }
  }

  #[test]
  fn only_the_current_style_is_cached() {
    let mut audio = AudioEngine::no_output();
    assert_eq!(audio.feedback_style, None, "constructing the engine must not render any voice");
    assert!(audio.hit.is_empty() && audio.pass.is_empty());
    audio.load_feedback_style(SoundStyle::Bell);
    assert_eq!(audio.feedback_style, Some(SoundStyle::Bell));
    assert!(!audio.hit.is_empty() && !audio.pass.is_empty(), "loading a style fills both samples");
    let bell = audio.hit.clone();
    audio.load_feedback_style(SoundStyle::Bell);
    assert!(Arc::ptr_eq(&bell, &audio.hit), "reloading the same style reuses the pair");
    audio.load_feedback_style(SoundStyle::Wood);
    assert_eq!(audio.feedback_style, Some(SoundStyle::Wood));
    assert!(!Arc::ptr_eq(&bell, &audio.hit), "switching styles replaces the pair");
  }

  #[test]
  fn assigned_styles_are_played_instead_of_the_global_fallback() {
    let mut audio = AudioEngine::no_output();
    let hit = audio.choice_samples(NoteKind::Hit, &SoundChoice::Style(SoundStyle::Bell), SoundStyle::Crisp).unwrap();
    assert_eq!(audio.feedback_style, Some(SoundStyle::Bell), "a per-kind style wins over the fallback");
    assert_eq!(&*hit, &*audio.hit);
    let pass = audio.choice_samples(NoteKind::Pass, &SoundChoice::Style(SoundStyle::Bell), SoundStyle::Crisp).unwrap();
    assert_eq!(&*pass, &*audio.pass, "the pass tap follows the assigned style too");

    let broken = audio.choice_samples(NoteKind::Hit, &SoundChoice::File { path: "missing.wav".into() }, SoundStyle::Crisp).unwrap();
    assert_eq!(audio.feedback_style, Some(SoundStyle::Crisp), "an undecodable file falls back to the global style");
    assert_eq!(&*broken, &*audio.hit);
  }

  #[test]
  fn pass_tap_is_brief_enough_for_dense_charts() {
    let mut audio = AudioEngine::no_output();
    for style in SoundStyle::ALL {
      audio.load_feedback_style(style);
      let seconds = audio.pass.len() as f32 / 2.0 / SOUND_RATE;
      assert!(seconds <= 0.08, "{style:?} pass tap lasts {seconds}s");
    }
  }

  /// Writes a deterministic 16-bit PCM WAV so decoding needs no fixture files.
  fn write_wav(path: &std::path::Path, channels: u16, rate: u32, seconds: f32) {
    let frames = (rate as f32 * seconds) as u32;
    let data_len = frames * u32::from(channels) * 2;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend(b"RIFF");
    bytes.extend((36 + data_len).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * u32::from(channels) * 2).to_le_bytes());
    bytes.extend((channels * 2).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(data_len.to_le_bytes());
    for frame in 0..frames {
      let sample = ((std::f32::consts::TAU * 440.0 * frame as f32 / rate as f32).sin() * 0.4 * i16::MAX as f32) as i16;
      for _ in 0..channels {
        bytes.extend(sample.to_le_bytes());
      }
    }
    std::fs::write(path, bytes).unwrap();
  }

  /// Unique scratch path ending in `extension`. The directory carries the
  /// descriptive name because the base file name may already contain a dot.
  fn temp_path(name: &str, extension: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("beatforge-audio-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("sound.{extension}"))
  }

  #[test]
  fn custom_sound_files_decode_into_stereo_feedback_samples() {
    let path = temp_path("stereo", "wav");
    write_wav(&path, 2, 44_100, 0.25);
    let samples = decode_sound_file(path.to_str().unwrap()).unwrap();
    assert_eq!(samples.len() % 2, 0, "decoded samples must stay interleaved stereo");
    let seconds = samples.len() as f32 / 2.0 / SOUND_RATE;
    assert!((seconds - 0.25).abs() < 0.01, "decoded {seconds}s");
    assert!(samples.as_chunks::<2>().0.iter().all(|frame| frame[0] == frame[1]), "a file is mixed down so both channels match");
    let peak = samples.iter().fold(0.0f32, |max, sample| max.max(sample.abs()));
    assert!(peak > 0.2, "decode must keep the signal, peak {peak}");
  }

  #[test]
  fn mono_sound_files_are_duplicated_to_both_channels() {
    let path = temp_path("mono", "wav");
    write_wav(&path, 1, 48_000, 0.2);
    let samples = decode_sound_file(path.to_str().unwrap()).unwrap();
    assert!(samples.as_chunks::<2>().0.iter().all(|frame| frame[0] == frame[1]), "both channels carry the same mono mix");
    assert!(samples.iter().any(|sample| *sample != 0.0), "resampling must not silence the file");
  }

  #[test]
  fn unreadable_or_undecodable_sound_files_report_an_error() {
    let missing = std::env::temp_dir().join("beatforge-audio-does-not-exist").join("missing.wav");
    let error = decode_sound_file(missing.to_str().unwrap()).unwrap_err();
    assert!(error.contains("无法打开音效文件"), "{error}");

    let junk = std::env::temp_dir().join(format!("beatforge-audio-junk-{}.wav", std::process::id()));
    std::fs::write(&junk, b"not an audio file at all").unwrap();
    let error = decode_sound_file(junk.to_str().unwrap()).unwrap_err();
    assert!(error.contains("无法解码音效文件"), "{error}");
    let _ = std::fs::remove_file(junk);
  }

  /// Every format the settings page advertises must decode. MP3 also covers
  /// the resampling path: the generated source is 44.1 kHz, which is not the
  /// engine's 48 kHz.
  #[test]
  fn advertised_sound_formats_decode() {
    let formats: [(&str, u16, u32); 4] = [("wav", 2, 48_000), ("flac", 1, 44_100), ("ogg", 2, 44_100), ("mp3", 2, 44_100)];
    for (format, channels, rate) in formats {
      let source = temp_path(&format!("format-{format}"), "wav");
      write_wav(&source, channels, rate, 0.2);
      let path = if format == "wav" { source.clone() } else { source.with_file_name(format!("converted.{format}")) };
      if format != "wav" {
        let converted = Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(&source).arg("-c:a").arg(if format == "flac" { "flac" } else { "libvorbis" }).arg(&path).status();
        if !converted.is_ok_and(|status| status.success()) {
          eprintln!("skipping {format}: ffmpeg cannot encode it here");
          continue;
        }
      }
      let samples = decode_sound_file(path.to_str().unwrap()).unwrap_or_else(|error| panic!("{format} must decode: {error}"));
      let seconds = samples.len() as f32 / 2.0 / SOUND_RATE;
      assert!((seconds - 0.2).abs() < 0.05, "{format} decoded {seconds}s, expected the 0.2s source");
      let peak = samples.iter().fold(0.0f32, |max, sample| max.max(sample.abs()));
      assert!(peak > 0.2, "{format} must keep its signal, peak {peak}");
    }
  }

  #[test]
  fn resampling_keeps_the_duration_and_the_pitch() {
    let source_rate = 44_100u32;
    let frames = source_rate / 4;
    let mut sine = Vec::with_capacity(frames as usize * 2);
    for frame in 0..frames {
      let sample = (std::f32::consts::TAU * 440.0 * frame as f32 / source_rate as f32).sin() * 0.5;
      sine.extend([sample, sample]);
    }
    let resampled = resample(&sine, source_rate, 48_000).unwrap();
    let seconds = resampled.len() as f32 / 2.0 / 48_000.0;
    assert!((seconds - 0.25).abs() < 0.005, "duration changed to {seconds}s");
    let left: Vec<f32> = resampled.as_chunks::<2>().0.iter().map(|frame| frame[0]).collect();
    let crossings = left.windows(2).filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0)).count();
    let hz = crossings as f32 / 2.0 / (left.len() as f32 / 48_000.0);
    assert!((hz - 440.0).abs() < 10.0, "estimated pitch {hz} Hz");
    assert_eq!(&*resample(&sine, 48_000, 48_000).unwrap(), &*sine, "a same-rate conversion is a copy");
  }

  #[test]
  fn sound_files_are_decoded_once_and_errors_are_cached() {
    let path = temp_path("cached", "wav");
    write_wav(&path, 2, 48_000, 0.1);
    let path = path.to_str().unwrap();
    let missing = "/definitely/not/a/sound.wav";
    let mut audio = AudioEngine::no_output();
    audio.load_sound_files([path, missing]);
    assert_eq!(audio.sound_file_error(path), None, "a decoded file reports no error");
    assert_eq!(audio.sound_file_error("never/assigned.wav"), None);
    assert!(audio.sound_file_error(missing).is_some_and(|error| error.contains("无法打开")));
    let cached = audio.custom_file(path).unwrap().clone().as_ptr().cast::<()>();
    audio.load_sound_files([path]);
    assert_eq!(audio.custom_file(path).unwrap().as_ptr().cast::<()>(), cached, "a decoded file is not decoded twice");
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
    let mut sine = vec![];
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
