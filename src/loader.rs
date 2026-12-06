//! Media probing and ffmpeg decoding.
//!
//! Video is never decoded here: the renderer pulls frames from ffmpeg directly.
//! Audio is decoded to interleaved f32 at a fixed analysis rate so the STFT and
//! the gameplay clock share the same time base.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::analysis::{Analysis, analyze_with_progress};
use crate::timing::{StageTimer, StageTimings};
use crate::video::{VideoFrame, VideoSize, preload_first_frame};

pub const DECODE_RATE: u32 = 48_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaInfo {
  pub path: PathBuf,
  pub title: String,
  pub duration: f32,
  pub audio_channels: u8,
  pub sample_rate: u32,
  pub has_video: bool,
  pub width: u32,
  pub height: u32,
  pub fps: f32,
}

#[derive(Clone, Debug)]
pub struct LoadedMedia {
  pub info: MediaInfo,
  pub analysis: Analysis,
  /// Interleaved stereo samples shared with the playback source.
  pub stereo: Arc<Vec<f32>>,
  /// Median-loudness normalization gain computed from [`LoadedMedia::stereo`].
  pub balance_gain: f32,
  /// Content hash used as the per-song configuration index.
  pub hash: u64,
  /// First video frame, decoded while loading so the gameplay scene can show a
  /// complete picture on its first rendered frame.
  pub first_frame: Option<VideoFrame>,
  /// Point timings for the loading stages, shown as a breakdown in the UI.
  pub timings: StageTimings,
}

impl LoadedMedia {
  pub fn duration(&self) -> f32 { self.info.duration.max(self.analysis.duration) }
}

/// Probes streams with ffprobe. Returns the first real audio stream's layout.
pub fn probe(path: &Path) -> Result<MediaInfo, String> {
  let output = Command::new("ffprobe").args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"]).arg(path).output().map_err(|error| format!("无法运行 ffprobe：{error}"))?;
  if !output.status.success() {
    return Err(format!("ffprobe 读取失败：{}", String::from_utf8_lossy(&output.stderr).trim()));
  }
  let json: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| format!("ffprobe JSON 解析失败：{error}"))?;
  let streams = json["streams"].as_array().ok_or("ffprobe 输出缺少 streams")?;
  let audio = streams.iter().find(|s| s["codec_type"] == "audio").ok_or("该文件没有音频轨道")?;
  let video = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0 && s["width"].as_u64().unwrap_or(0) > 0);

  let duration = json["format"]["duration"].as_str().and_then(|s| s.parse::<f32>().ok()).or_else(|| audio["duration"].as_str().and_then(|s| s.parse::<f32>().ok())).unwrap_or(0.0);
  let title = json["format"]["tags"]["title"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned).unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "未命名".into()));
  let (width, height) = video.map(video_display_size).unwrap_or((0, 0));

  Ok(MediaInfo {
    path: path.to_path_buf(),
    title,
    duration,
    audio_channels: audio["channels"].as_u64().unwrap_or(1).clamp(1, 8) as u8,
    sample_rate: audio["sample_rate"].as_str().and_then(|s| s.parse().ok()).unwrap_or(DECODE_RATE),
    has_video: video.is_some(),
    width,
    height,
    fps: video.and_then(|v| v["avg_frame_rate"].as_str()).map(parse_rate).filter(|f| *f > 0.1).unwrap_or(30.0),
  })
}

/// Dimensions a video presents at, honouring rotation metadata and non-square
/// pixels. A phone clip stored as 1920x1080 with a 90° display matrix is
/// reported as 1080x1920 so every consumer can preserve its aspect ratio.
pub fn video_display_size(stream: &serde_json::Value) -> (u32, u32) {
  let width = stream["width"].as_u64().unwrap_or(0) as u32;
  let height = stream["height"].as_u64().unwrap_or(0) as u32;
  if width == 0 || height == 0 {
    return (0, 0);
  }
  let sar = stream["sample_aspect_ratio"].as_str().map(parse_sample_aspect_ratio).unwrap_or(1.0);
  let mut width = (width as f32 * sar).round().max(1.0) as u32;
  let mut height = height.max(1);
  if rotated_quarter_turn(stream) {
    std::mem::swap(&mut width, &mut height);
  }
  (width, height)
}

/// What the first video stream reports: the displayed dimensions and whether
/// the source holds a single frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProbe {
  pub width: u32,
  pub height: u32,
  /// The source is a still image rather than an animation or video.
  pub still: bool,
}

/// Probes the first video stream's displayed dimensions and frame count. Still
/// images and animated GIFs work too, so background sources of any resolution
/// can size their decoder buffer before the first frame arrives, and the
/// decoder can pick a single-frame or looping mode. Detection reads ffprobe's
/// demuxer and stream metadata, so it does not trust the file extension.
pub fn probe_video(path: &Path) -> Option<VideoProbe> {
  let output = Command::new("ffprobe")
    .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,sample_aspect_ratio,nb_frames,duration,avg_frame_rate:stream_tags=rotate:stream_side_data=rotation:format=format_name,duration", "-of", "json"])
    .arg(path)
    .output()
    .ok()?;
  if !output.status.success() {
    return None;
  }
  let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
  let stream = json["streams"].as_array()?.first()?;
  let (width, height) = video_display_size(stream);
  (width > 0 && height > 0).then_some(VideoProbe { width, height, still: stream_is_still(stream, &json["format"]) })
}

/// Whether ffprobe metadata describes a single-frame source.
///
/// A reported frame count is authoritative. Without one, the demuxer name
/// separates single-image readers (`image2`, `png_pipe`, …) from animations
/// (`gif`, `apng`) and moving-image containers. A container whose metadata
/// exposes no frame count is treated as an animation: looping an unexpected
/// video is safer than freezing it on its first frame.
fn stream_is_still(stream: &serde_json::Value, format: &serde_json::Value) -> bool {
  if let Some(frames) = stream["nb_frames"].as_u64().or_else(|| stream["nb_frames"].as_str().and_then(|text| text.parse().ok())) {
    return frames <= 1;
  }
  let name = format["format_name"].as_str().unwrap_or_default();
  name.split(',').any(|demuxer| matches!(demuxer, "image2" | "jpeg_pipe" | "png_pipe" | "webp_pipe" | "bmp_pipe" | "tiff_pipe" | "ico"))
}

fn parse_sample_aspect_ratio(text: &str) -> f32 {
  let mut parts = text.split([':', '/']);
  let numerator = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
  let denominator = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
  if numerator > 0.0 && denominator > 0.0 { numerator / denominator } else { 1.0 }
}

fn rotated_quarter_turn(stream: &serde_json::Value) -> bool {
  let side_data = stream["side_data_list"].as_array().and_then(|list| list.iter().find_map(|data| data["rotation"].as_f64()));
  let tag = stream["tags"]["rotate"].as_str().and_then(|text| text.parse::<f64>().ok());
  (side_data.or(tag).unwrap_or(0.0).round() as i64).rem_euclid(180) != 0
}

fn parse_rate(text: &str) -> f32 {
  let mut parts = text.split('/');
  let numerator = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
  let denominator = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.0);
  if denominator > 0.0 { numerator / denominator } else { 0.0 }
}

/// Decodes the first audio stream to interleaved f32 at 48 kHz. `duration` is
/// only a capacity hint: reserving the decoded size up front avoids repeatedly
/// reallocating and copying a multi-minute buffer while it grows.
pub fn decode_audio(path: &Path, channels: usize, duration: f32) -> Result<Vec<f32>, String> {
  let channels = channels.max(1);
  let channel_arg = channels.to_string();
  let sample_rate_arg = DECODE_RATE.to_string();

  let mut child = Command::new("ffmpeg")
    .args(["-v", "error", "-nostdin", "-i"])
    .arg(path)
    .args(["-map", "0:a:0", "-vn", "-f", "f32le", "-acodec", "pcm_f32le", "-ac", &channel_arg, "-ar", &sample_rate_arg, "pipe:1"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|error| format!("无法运行 ffmpeg：{error}"))?;
  let mut stdout = child.stdout.take().ok_or("无法读取 ffmpeg 输出")?;
  let stderr = child.stderr.take();
  // Drain stderr concurrently so a chatty failure cannot fill the pipe and
  // deadlock the decoder while stdout is still being read.
  let stderr_reader = std::thread::spawn(move || {
    let mut text = vec![];
    if let Some(mut stderr) = stderr {
      _ = stderr.read_to_end(&mut text);
    }
    text
  });

  let mut samples = Vec::with_capacity((duration.clamp(0.0, 7200.0) * DECODE_RATE as f32 * channels as f32) as usize);
  let mut pending = Vec::with_capacity(4 * 4096 + 3);
  let mut buffer = [0u8; 4 * 4096];
  loop {
    let read = match stdout.read(&mut buffer) {
    Ok(0) => break,
    Ok(read) => read,
    Err(error) => {
      _ = child.kill();
      _ = child.wait();
      return Err(format!("读取 ffmpeg 输出失败：{error}"));
    }
    };
    pending.extend_from_slice(&buffer[..read]);
    let complete = pending.len() & !3;
    samples.extend(pending[..complete].as_chunks::<4>().0.iter().copied().map(f32::from_le_bytes));
    pending.drain(..complete);
  }

  let status = child.wait().map_err(|error| format!("等待 ffmpeg 失败：{error}"))?;
  let stderr = stderr_reader.join().unwrap_or_default();
  if !status.success() {
    let stderr = String::from_utf8_lossy(&stderr);
    return Err(format!("音频解码失败：{}", stderr.trim().chars().take(400).collect::<String>()));
  }
  if samples.is_empty() {
    return Err("解码结果为空".into());
  }
  samples.truncate(samples.len() - samples.len() % channels);
  Ok(samples)
}

/// Downmixes arbitrary channel layouts to stereo for playback.
///
/// Consumes the decoded buffer and writes the stereo result back into it in
/// place, so multi-channel sources do not need a second full-size allocation.
pub fn to_stereo(mut samples: Vec<f32>, channels: usize) -> Arc<Vec<f32>> {
  let channels = channels.max(1);
  match channels {
  1 => {
    let frames = samples.len();
    samples.resize(frames * 2, 0.0);
    for frame in (0..frames).rev() {
      let sample = samples[frame];
      samples[frame * 2] = sample;
      samples[frame * 2 + 1] = sample;
    }
  }
  2 => {}
  _ => {
    let frames = samples.len() / channels;
    for frame in 0..frames {
      let base = frame * channels;
      let mut left = samples[base];
      let mut right = samples[base + 1];
      for channel in 2..channels {
        let sample = samples[base + channel];
        match channel {
        2 => {
          left += sample * 0.5;
          right += sample * 0.5;
        }
        3 => {}
        c if c % 2 == 0 => left += sample * 0.6,
        _ => right += sample * 0.6,
        }
      }
      samples[frame * 2] = (left * 0.55).clamp(-1.0, 1.0);
      samples[frame * 2 + 1] = (right * 0.55).clamp(-1.0, 1.0);
    }
    samples.truncate(frames * 2);
  }
  }
  // Decoded buffers are often only a few frames short of the capacity reserved
  // from the container duration. Shrinking that difference would copy the whole
  // track for no meaningful memory win; only a genuinely oversized buffer
  // (e.g. a downmixed surround track) is worth a reallocation.
  if samples.capacity() > samples.len() + samples.len() / 4 + 4096 {
    samples.shrink_to_fit();
  }
  Arc::new(samples)
}

/// Probe, decode, analyze and prepare playback samples in one blocking call.
///
/// The independent stages run concurrently: the content hash and the first
/// video frame are prepared while ffprobe and ffmpeg read the container, so a
/// load is bounded by the slowest stage instead of their sum. Spectral analysis
/// keeps its own worker pool. Scoped threads borrow `path` and the scope joins
/// them on every path, including a probe or decode error, so no worker outlives
/// the load.
pub fn load(path: &Path, progress: &mut dyn FnMut(f32, &str), hardware_decode: bool) -> Result<Box<LoadedMedia>, String> {
  let mut timer = StageTimer::start();
  progress(0.01, "计算文件哈希…");
  let (hash, hash_time, info, probe_time, samples, decode_time, first_frame, frame_time) = std::thread::scope(|scope| -> Result<_, String> {
    let hash = scope.spawn(|| {
      let started = Instant::now();
      let result = crate::song::hash_file(path);
      (result, started.elapsed())
    });
    progress(0.02, "读取媒体信息…");
    let probe_started = Instant::now();
    let info = probe(path)?;
    let probe_time = probe_started.elapsed();
    progress(0.06, if info.has_video { "解码音频与视频首帧…" } else { "解码音频…" });
    let frame = (info.has_video && info.width > 0 && info.height > 0).then(|| {
      let size = VideoSize::new(info.width, info.height);
      scope.spawn(move || {
        let started = Instant::now();
        let frame = preload_first_frame(path, size, hardware_decode);
        (frame, started.elapsed())
      })
    });
    let samples = scope.spawn(move || -> Result<_, String> {
      let started = Instant::now();
      let frame = decode_audio(path, usize::from(info.audio_channels), info.duration)?;
      Ok((frame, started.elapsed()))
    });
    let (first_frame, frame_time) = frame.and_then(|handle| handle.join().ok()).unwrap_or((None, Duration::ZERO));
    let Ok((Ok(hash), hash_time)) = hash.join() else {
      return Err("文件哈希失败".to_string());
    };
    let Ok(Ok((samples, decode_time))) = samples.join() else {
      return Err("音频解码失败".to_string());
    };
    Ok((hash, hash_time, info, probe_time, samples, decode_time, first_frame, frame_time))
  })?;
  timer.push("探测", probe_time);
  timer.push("音频解码", decode_time);
  timer.push("文件哈希", hash_time);
  if info.has_video {
    timer.push("视频首帧", frame_time);
  }
  progress(0.2, "分析频谱…");
  let mut analysis_progress = |p: f32| progress(0.2 + p * 0.7, "分析频谱…");
  let analysis = timer.time("频谱分析", || analyze_with_progress(&samples, usize::from(info.audio_channels), DECODE_RATE, &mut analysis_progress));
  progress(0.95, "混合声道&响度均衡…");
  let (stereo, balance_gain) = timer.time("混合声道&响度均衡", || {
    let stereo = to_stereo(samples, usize::from(info.audio_channels));
    let balance_gain = crate::audio::balance_gain(&stereo);
    (stereo, balance_gain)
  });
  progress(1.0, "就绪");
  let timings = timer.finish();
  Ok(Box::new(LoadedMedia { info, analysis, stereo, balance_gain, hash, first_frame, timings }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn display_size_accounts_for_rotation_and_non_square_pixels() {
    let landscape = serde_json::json!({ "width": 1920, "height": 1080, "sample_aspect_ratio": "1:1" });
    assert_eq!(video_display_size(&landscape), (1920, 1080));
    let portrait = serde_json::json!({ "width": 1920, "height": 1080, "sample_aspect_ratio": "1:1", "side_data_list": [{ "rotation": 90 }] });
    assert_eq!(video_display_size(&portrait), (1080, 1920));
    let anamorphic = serde_json::json!({ "width": 720, "height": 480, "sample_aspect_ratio": "32:27" });
    assert_eq!(video_display_size(&anamorphic), (853, 480));
    let missing = serde_json::json!({ "width": 0, "height": 480 });
    assert_eq!(video_display_size(&missing), (0, 0));
  }

  #[test]
  fn still_sources_are_detected_from_ffprobe_metadata() {
    let still = |format_name: &str, stream: serde_json::Value| stream_is_still(&stream, &serde_json::json!({ "format_name": format_name }));
    // Single-image demuxers expose no frame count.
    assert!(still("jpeg_pipe", serde_json::json!({})));
    assert!(still("image2", serde_json::json!({ "duration": "0.040000" })));
    assert!(still("png_pipe", serde_json::json!({})));
    // A frame count overrides the demuxer name.
    assert!(still("mov,mp4,m4a,3gp,3g2,mj2", serde_json::json!({ "nb_frames": "1" })));
    assert!(!still("mov,mp4,m4a,3gp,3g2,mj2", serde_json::json!({ "nb_frames": "300" })));
    // Animations and containers without a frame count keep looping.
    assert!(!still("gif", serde_json::json!({ "nb_frames": "3" })));
    assert!(!still("apng", serde_json::json!({})));
    assert!(!still("matroska,webm", serde_json::json!({ "duration": "0.300000" })));
  }

  #[test]
  fn parses_ntsc_rates() {
    assert!((parse_rate("30000/1001") - 29.97).abs() < 0.01);
    assert!((parse_rate("25/1") - 25.0).abs() < 1e-6);
    assert_eq!(parse_rate("0/0"), 0.0);
  }

  #[test]
  fn mono_becomes_dual_channel() {
    let stereo = to_stereo(vec![0.25, -0.5], 1);
    assert_eq!(*stereo, [0.25, 0.25, -0.5, -0.5]);
  }

  #[test]
  fn surround_downmix_uses_the_same_weights() {
    let stereo = to_stereo(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6], 6);
    assert!((stereo[0] - 0.3025).abs() < 1e-6, "left {}", stereo[0]);
    assert!((stereo[1] - 0.3905).abs() < 1e-6, "right {}", stereo[1]);
  }

  #[test]
  fn surround_downmix_is_finite() {
    let input: Vec<f32> = (0..6 * 100).map(|i| (i % 17) as f32 / 17.0 - 0.5).collect();
    let stereo = to_stereo(input, 6);
    assert_eq!(stereo.len(), 200);
    assert!(stereo.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
  }
}
