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

use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use rodio::cpal::BufferSize;
use rodio::{ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};

use crate::chart::NoteKind::{self, Pass};
use crate::config::{NoteSoundMap, SoundChoice, SoundStyle};

/// Small output buffer: keeps the clock close to the audible position and makes
/// pause/volume changes responsive. Rodio's default is 100 ms, far too much for
/// a rhythm game.
const OUTPUT_BUFFER_FRAMES: u32 = 1024;

/// One style's rendered `(hit, pass)` voices.
type StyleVoices = (Arc<Vec<f32>>, Arc<Vec<f32>>);

struct StretchJob {
  rate: f32,
  rx: Receiver<Result<Vec<f32>, String>>,
}

/// Playback source over a shared PCM buffer, so starting a song does not copy
/// the whole track into the audio engine.
#[derive(Clone)]
struct SharedSamples {
  data: Arc<Vec<f32>>,
  pos: usize,
}

impl SharedSamples {
  fn new(data: Arc<Vec<f32>>) -> Self { Self { data, pos: 0 } }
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
  prepared: Option<(f32, Arc<Vec<f32>>)>,
  /// Built-in feedback voices indexed by [`SoundStyle::index`], rendered on
  /// first use and kept for the engine's lifetime so mixing per-kind styles
  /// never re-renders.
  style_cache: [Option<StyleVoices>; SoundStyle::ALL.len()],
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
      Self { sink: Some(sink), player: None, error: None, stretch: None, prepared: None, style_cache: [const { None }; SoundStyle::ALL.len()], custom: HashMap::new(), output_latency, source_scale: 1.0, latency_source: 0.0 }
    }
    Err(error) =>
      Self { sink: None, player: None, error: Some(error.to_string()), stretch: None, prepared: None, style_cache: [const { None }; SoundStyle::ALL.len()], custom: HashMap::new(), output_latency: 0.0, source_scale: 1.0, latency_source: 0.0 },
    }
  }

  /// Starts a pitch-preserving tempo conversion when `rate` is not 1.0.
  /// The countdown gives ffmpeg enough time to prepare before the song starts.
  pub fn prepare_rate(&mut self, stereo: Arc<Vec<f32>>, rate: f32) {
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
      self.prepared = Some((rate, Arc::new(buffer)));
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
  pub fn start_ready(&mut self, stereo: Arc<Vec<f32>>, rate: f32, volume: f32) -> bool {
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
  fn start_buffer(&mut self, stereo: Arc<Vec<f32>>, speed: f32, source_scale: f32, latency_scale: f32, volume: f32) -> bool {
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

  /// Renders `style`'s hit and pass voices so the first note never pays for
  /// them. A style already in [`AudioEngine::style_cache`] is left untouched;
  /// every style keeps its pair, so per-kind styles never evict each other.
  pub fn load_feedback_style(&mut self, style: SoundStyle) {
    let slot = &mut self.style_cache[style.index()];
    if slot.is_none() {
      *slot = Some((Arc::new(render_voice(style, false)), Arc::new(render_voice(style, true))));
    }
  }

  /// Samples a resolved choice plays. A style uses exactly that style's voice;
  /// a custom file that is empty, missing or failed to decode falls back to
  /// `fallback` so a broken path never silences the feedback.
  fn choice_samples(&mut self, kind: NoteKind, choice: &SoundChoice, fallback: SoundStyle) -> Option<Arc<Vec<f32>>> {
    match choice {
    SoundChoice::Style(style) => Some(self.style_voice(*style, kind == Pass)),
    SoundChoice::File { .. } => match choice.file().and_then(|path| self.custom_file(path)) {
    Some(samples) => Some(samples),
    None => Some(self.style_voice(fallback, kind == Pass)),
    },
    }
  }

  /// Cached sample for one style's hit or pass voice, rendered on first use.
  fn style_voice(&mut self, style: SoundStyle, pass: bool) -> Arc<Vec<f32>> {
    self.load_feedback_style(style);
    let (hit, tap) = self.style_cache[style.index()].as_ref().expect("load_feedback_style fills the slot");
    if pass { tap.clone() } else { hit.clone() }
  }

  /// Decodes `paths` and caches the result, keeping files that are already
  /// loaded. Bad paths are recorded so the settings page can explain them.
  pub fn load_sound_files<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
    for path in paths {
      // `entry` would have to allocate the key even when the decoded buffer is
      // already cached, which is the common case on the per-frame call path.
      if self.custom.contains_key(path) {
        continue;
      }
      let sound = match decode_sound_file(path) {
      Ok(samples) => CustomSound::Ready(samples),
      Err(error) => CustomSound::Failed(error),
      };
      self.custom.insert(path.to_owned(), sound);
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

  fn custom_file(&self, path: &str) -> Option<Arc<Vec<f32>>> {
    match self.custom.get(path)? {
    CustomSound::Ready(samples) => Some(samples.clone()),
    CustomSound::Failed(_) => None,
    }
  }

  fn play_voice(&self, samples: Arc<Vec<f32>>, volume: f32) {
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
  pub fn no_output() -> Self { Self { sink: None, player: None, error: None, stretch: None, prepared: None, style_cache: [const { None }; SoundStyle::ALL.len()], custom: HashMap::new(), output_latency: 0.0, source_scale: 1.0, latency_source: 0.0 } }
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
        for chunk in stereo.as_chunks::<4096>().0 {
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
  Ready(Arc<Vec<f32>>),
  Failed(String),
}

/// Decodes an audio file into the 48 kHz stereo buffer every voice shares, mixed down to mono, resampled to 48 kHz and truncated to [`MAX_CUSTOM_SECONDS`] so one long file cannot monopolize memory. The conversion happens here so playback never converts on the audio thread.
fn decode_sound_file(path: &str) -> Result<Arc<Vec<f32>>, String> {
  let file = std::fs::File::open(path).map_err(|error| format!("无法打开音效文件：{error}"))?;
  let decoder = Decoder::new(std::io::BufReader::new(file)).map_err(|error| format!("无法解码音效文件：{error}"))?;
  let channels = decoder.channels().get() as usize;
  let rate = decoder.sample_rate().get();
  let max_frames = MAX_CUSTOM_SECONDS as usize * SOUND_RATE as usize;
  let mut samples = Vec::with_capacity(48_000 * 2);
  // Rodio's resampler can return an empty stream for Vorbis files, so the source is mixed down first (where rate conversion leaves it untouched) and converted to 48 kHz afterwards. The iterator is capped before decoding, so a long file never materializes a full decoded buffer just to be truncated below.
  let mut sum = 0.0;
  let mut in_frame = 0;
  for sample in decoder.take(max_frames * channels) {
    sum += sample;
    in_frame += 1;
    if in_frame == channels {
      let mono = sum / channels as f32;
      samples.extend([mono, mono]);
      sum = 0.0;
      in_frame = 0;
    }
  }
  Ok(Arc::new(resample(&samples, rate, SOUND_RATE as u32)?))
}

/// Linearly interpolates stereo `samples` from `from` Hz to `to` Hz. Feedback
/// sounds are short transients, which linear interpolation reproduces well
/// enough; a same-rate conversion is a plain copy.
fn resample(samples: &[f32], from: u32, to: u32) -> Result<Vec<f32>, String> {
  if from == to || samples.is_empty() {
    return Ok(samples.to_vec());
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
  Ok(output)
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
  (SoundStyle::Crisp, true) => {
    let mut noise = Noise::new(0x51ed_2701);
    let mut previous = 0.0;
    render(0.05, 0.6, move |t| {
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
    render(0.10, 0.6, move |t| {
      let white = noise.next();
      let attack = white - previous * 0.6;
      previous = white;
      sine(740.0, t) * (-t * 80.0).exp() * 0.7 + sine(1_480.0, t) * (-t * 130.0).exp() * 0.22 + attack * (-t * 420.0).exp() * 0.3
    })
  }
  (SoundStyle::Wood, true) => {
    let mut noise = Noise::new(0x3c6e_f35f);
    let mut previous = 0.0;
    render(0.045, 0.3, move |t| {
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
    samples.iter_mut().for_each(|sample| *sample *= gain);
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
  const FRAME_LEN: usize = (48_000.0 * FRAME_SECONDS) as usize * 2;
  if stereo.len() < FRAME_LEN {
    return 1.0;
  }
  // The peak rides along with the per-frame RMS pass, so the whole track is
  // scanned once (in parallel) instead of once for levels and once for peak.
  let (frames, rest) = stereo.as_chunks::<FRAME_LEN>();
  let stats: Vec<(f32, f32)> = frames
    .par_iter()
    .map(|frame| {
      let mut power = 0.0;
      let mut peak = 0.0f32;
      for sample in *frame {
        power = sample.mul_add(sample, power);
        peak = peak.max(sample.abs());
      }
      ((power / frame.len() as f32).sqrt(), peak)
    })
    .collect();
  let peak = rest.iter().fold(stats.iter().map(|&(_, peak)| peak).fold(0.0f32, f32::max), |peak, sample| peak.max(sample.abs()));
  let mut levels: Vec<f32> = stats.into_iter().filter_map(|(rms, _)| (rms > 1e-4).then_some(rms)).collect();
  if levels.is_empty() {
    return 1.0;
  }
  let middle = levels.len() / 2;
  let median = *levels.select_nth_unstable_by(middle, f32::total_cmp).1;
  let gain = (TARGET_RMS / median).clamp(MIN_GAIN, MAX_GAIN);
  if peak > 1e-4 { gain.min(0.98 / peak) } else { 1.0 }
}

#[cfg(test)]
mod tests;
