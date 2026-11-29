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
    let hit = audio.style_voice(style, false);
    let pass = audio.style_voice(style, true);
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
fn every_style_keeps_its_pair_in_its_own_slot() {
  let mut audio = AudioEngine::no_output();
  assert!(audio.style_cache.iter().all(Option::is_none), "constructing the engine must not render any voice");
  audio.load_feedback_style(SoundStyle::Bell);
  assert!(audio.style_cache[SoundStyle::Bell.index()].is_some(), "loading a style fills its slot");
  assert!(audio.style_cache.iter().enumerate().all(|(index, slot)| index == SoundStyle::Bell.index() || slot.is_none()), "loading one style must not touch the others");
  let bell = audio.style_voice(SoundStyle::Bell, false);
  audio.load_feedback_style(SoundStyle::Bell);
  assert!(Arc::ptr_eq(&bell, &audio.style_voice(SoundStyle::Bell, false)), "reloading the same style reuses the pair");

  let wood = audio.style_voice(SoundStyle::Wood, false);
  assert!(Arc::ptr_eq(&bell, &audio.style_voice(SoundStyle::Bell, false)), "loading another style keeps the first one cached");
  assert!(!Arc::ptr_eq(&bell, &wood), "different styles render different hits");
  assert_eq!(&*wood, &*audio.style_voice(SoundStyle::Wood, false), "the second style's samples match its own render");
}

#[test]
fn mixed_per_kind_styles_never_render_again() {
  let mut audio = AudioEngine::no_output();
  let kinds = [NoteKind::Pass, NoteKind::Hit, NoteKind::Hold];
  let styles = [SoundStyle::Bell, SoundStyle::Wood, SoundStyle::Crisp];
  let first: Vec<_> = kinds.iter().zip(styles).map(|(kind, style)| audio.choice_samples(*kind, &SoundChoice::Style(style), SoundStyle::Classic).unwrap()).collect();
  assert!(audio.style_cache.iter().enumerate().all(|(index, slot)| slot.is_some() == (index != SoundStyle::Classic.index())), "the three assigned styles are cached, the unused fallback is not");
  let second: Vec<_> = kinds.iter().zip(styles).map(|(kind, style)| audio.choice_samples(*kind, &SoundChoice::Style(style), SoundStyle::Classic).unwrap()).collect();
  assert!(first.iter().zip(&second).all(|(a, b)| Arc::ptr_eq(a, b)), "alternating per-kind styles must reuse the cached voices");
  assert_eq!(&*first[0], &*audio.style_voice(SoundStyle::Bell, true), "pass plays the pass voice of its own style");
  assert_eq!(&*first[1], &*audio.style_voice(SoundStyle::Wood, false), "hit plays the hit voice of its own style");
  assert_eq!(&*first[2], &*audio.style_voice(SoundStyle::Crisp, false), "hold plays its own style's hit voice");
}

#[test]
fn assigned_styles_are_played_instead_of_the_global_fallback() {
  let mut audio = AudioEngine::no_output();
  let hit = audio.choice_samples(NoteKind::Hit, &SoundChoice::Style(SoundStyle::Bell), SoundStyle::Crisp).unwrap();
  assert_eq!(&*hit, &*audio.style_voice(SoundStyle::Bell, false), "a per-kind style wins over the fallback");
  assert!(audio.style_cache[SoundStyle::Crisp.index()].is_none(), "the unused fallback is not rendered");
  let pass = audio.choice_samples(NoteKind::Pass, &SoundChoice::Style(SoundStyle::Bell), SoundStyle::Crisp).unwrap();
  assert_eq!(&*pass, &*audio.style_voice(SoundStyle::Bell, true), "the pass tap follows the assigned style too");

  let broken = audio.choice_samples(NoteKind::Hit, &SoundChoice::File { path: "missing.wav".into() }, SoundStyle::Crisp).unwrap();
  assert_eq!(&*broken, &*audio.style_voice(SoundStyle::Crisp, false), "an undecodable file falls back to the global style");
}

#[test]
fn pass_tap_is_brief_enough_for_dense_charts() {
  let mut audio = AudioEngine::no_output();
  for style in SoundStyle::ALL {
    let seconds = audio.style_voice(style, true).len() as f32 / 2.0 / SOUND_RATE;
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
