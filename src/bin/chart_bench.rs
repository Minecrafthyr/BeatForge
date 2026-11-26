//! Chart-generation profile used to keep generation fast on long tracks.

use std::hint::black_box;
use std::time::Instant;

use beatforge::chart::NoteKind::Hold;
use beatforge::{chart, config, demo};

fn main() {
  let media = demo::demo_media(&mut |_, _| {});
  let params = config::Params::default();
  let started = Instant::now();
  let chart = chart::generate(&media.analysis, &params);
  let first = started.elapsed();

  let (pass, hit, hold) = chart.counts();
  println!("media       {:.1}s, {} Hz", chart.duration, media.analysis.sample_rate);
  println!("notes       {} ({pass} pass / {hit} hit / {hold} hold), {:.2} NPS", chart.notes.len(), chart.nps());
  println!("lanes       {:?}", chart.lane_counts());
  println!("bpm         {:.1}", chart.bpm);
  let holds: Vec<_> = chart.notes.iter().filter(|note| note.kind == Hold).map(|note| (note.lane, note.time, note.end())).collect();
  println!("holds       {holds:?}");
  println!("generate    {:.2} ms", first.as_secs_f64() * 1000.0);

  let iterations = 40;
  let started = Instant::now();
  for _ in 0..iterations {
    black_box(chart::generate(black_box(&media.analysis), black_box(&params)));
  }
  let average = started.elapsed().as_secs_f64() * 1000.0 / iterations as f64;
  println!("average     {average:.2} ms over {iterations} runs");
}
