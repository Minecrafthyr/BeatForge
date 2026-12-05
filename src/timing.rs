//! Named stage timings for loading work.
//!
//! Loaders run several stages concurrently (file hash, media probe, decode and
//! first video frame), so a single total says little about where a slow load
//! spent its time. [`StageTimer`] records one entry per stage and keeps the
//! order in which the stages were measured; the UI can show the breakdown on
//! demand without logging on every load.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// One measured stage of a load.
pub type Stage = (&'static str, Duration);

/// Ordered durations of the stages that took part in one load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageTimings {
  stages: Vec<Stage>,
}

impl StageTimings {
  pub fn push(&mut self, name: &'static str, elapsed: Duration) { self.stages.push((name, elapsed)); }

  pub fn is_empty(&self) -> bool { self.stages.is_empty() }

  pub fn stages(&self) -> &[Stage] { &self.stages }

  /// Total of all recorded stages. Concurrent stages are counted twice, so
  /// this is only a summary of where work happened, not the load's wall time.
  pub fn stage_total(&self) -> Duration { self.stages.iter().map(|(_, duration)| *duration).sum() }

  /// One-line `stage duration · stage duration` summary for tooltips.
  pub fn summary(&self) -> String {
    let mut out = String::new();
    for (index, (name, elapsed)) in self.stages.iter().enumerate() {
      if index > 0 {
        out.push_str(" · ");
      }
      _ = write!(out, "{name} ");
      write_duration(&mut out, *elapsed);
    }
    out
  }
}

/// `123.4 ms` or `1.23 s`, whichever reads better at that scale.
fn write_duration(out: &mut impl std::fmt::Write, elapsed: Duration) {
  let seconds = elapsed.as_secs_f32();
  if seconds >= 1.0 {
    _ = write!(out, "{seconds:.2} s");
  } else {
    _ = write!(out, "{:.1} ms", seconds * 1000.0);
  }
}

/// A stopwatch that records each stage as it finishes.
#[derive(Clone, Debug, Default)]
pub struct StageTimer {
  stages: Vec<Stage>,
}

impl StageTimer {
  pub fn start() -> Self { Self::default() }

  /// Records a stage measured elsewhere, e.g. inside a worker thread.
  pub fn add(&mut self, name: &'static str, started: Instant) { self.stages.push((name, started.elapsed())); }

  /// Records a stage whose duration is already known.
  pub fn push(&mut self, name: &'static str, elapsed: Duration) { self.stages.push((name, elapsed)); }

  /// Times `work` and records it under `name`.
  pub fn time<T>(&mut self, name: &'static str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let value = work();
    self.stages.push((name, started.elapsed()));
    value
  }

  pub fn finish(self) -> StageTimings { StageTimings { stages: self.stages } }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn records_named_stages_in_order() {
    let mut timer = StageTimer::start();
    timer.push("a", Duration::from_millis(12));
    let value = timer.time("b", || 7);
    assert_eq!(value, 7);
    let timings = timer.finish();
    assert_eq!(timings.stages()[0].0, "a");
    assert_eq!(timings.stages()[1].0, "b");
    assert!(timings.stages()[1].1 >= Duration::ZERO);
    assert_eq!(timings.stage_total(), Duration::from_millis(12) + timings.stages()[1].1);
  }

  #[test]
  fn summary_formats_sub_second_and_second_stages() {
    let mut timings = StageTimings::default();
    timings.push("probe", Duration::from_millis(12));
    timings.push("decode", Duration::from_millis(1234));
    assert_eq!(timings.summary(), "probe 12.0 ms · decode 1.23 s");
    assert!(StageTimings::default().summary().is_empty());
  }
}
