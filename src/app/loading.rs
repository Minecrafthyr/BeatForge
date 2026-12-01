use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use bevy::prelude::*;

use super::{AppData, Screen, StartOptions};
use crate::loader::LoadedMedia;
use crate::tuning::Field;

pub(super) enum LoadMsg {
  Progress(f32, String),
  Finished(Result<Box<LoadedMedia>, String>, Duration),
}

pub(super) struct LoadJob {
  pub(super) rx: Mutex<Receiver<LoadMsg>>,
}

pub(super) fn spawn_job<F>(name: &str, work: F) -> LoadJob
where F: FnOnce(&mut dyn FnMut(LoadMsg)) -> Result<Box<LoadedMedia>, String> + Send + 'static {
  let (tx, rx) = channel();
  let started = Instant::now();
  std::thread::Builder::new()
    .name(name.into())
    .spawn(move || {
      let mut send = |message| {
        _ = tx.send(message);
      };
      let result = work(&mut send);
      _ = tx.send(LoadMsg::Finished(result, started.elapsed()));
    })
    .expect("failed to spawn media loader");
  LoadJob { rx: Mutex::new(rx) }
}

pub enum PickedFile {
  Media(PathBuf),
  Background(PathBuf),
}

#[derive(Resource, Default)]
pub struct FilePicker {
  media: Mutex<Option<Receiver<PathBuf>>>,
  background: Mutex<Option<Receiver<PathBuf>>>,
}

impl FilePicker {
  pub fn open(&self) { open_picker(&self.media, "选择音频或视频", "file-picker"); }

  pub fn open_background(&self) { open_picker(&self.background, "选择背景图片、动图或视频", "background-picker"); }

  fn poll(&self) -> Option<PickedFile> {
    if let Some(path) = poll_slot(&self.background) {
      return Some(PickedFile::Background(path));
    }
    poll_slot(&self.media).map(PickedFile::Media)
  }
}

fn open_picker(slot: &Mutex<Option<Receiver<PathBuf>>>, title: &'static str, name: &'static str) {
  let (tx, rx) = channel();
  if let Ok(mut slot) = slot.lock() {
    *slot = Some(rx);
  }
  std::thread::Builder::new()
    .name(name.into())
    .spawn(move || {
      let output = std::process::Command::new("zenity").args(["--file-selection", &format!("--title={title}"), "--separator=\n"]).output();
      if let Ok(output) = output
        && output.status.success()
      {
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !path.is_empty() {
          _ = tx.send(PathBuf::from(path));
        }
      }
    })
    .ok();
}

fn poll_slot(slot: &Mutex<Option<Receiver<PathBuf>>>) -> Option<PathBuf> {
  let mut slot = slot.lock().ok()?;
  let rx = slot.as_ref()?;
  match rx.try_recv() {
  Ok(path) => {
    *slot = None;
    Some(path)
  }
  Err(TryRecvError::Empty) => None,
  Err(TryRecvError::Disconnected) => {
    *slot = None;
    None
  }
  }
}

pub fn poll_load(mut data: ResMut<AppData>, options: Res<StartOptions>, mut next: ResMut<NextState<Screen>>, mut started: Local<bool>) {
  // Idle frames must not touch `AppData` mutably: the change tick would make
  // every `is_changed` gate below (settings auto-save, appearance sync, sound
  // loading) run again for no reason.
  if data.is_loading() {
    data.poll();
  }
  if options.auto_start && !*started && !data.is_loading() && data.media.is_some() {
    *started = true;
    data.ensure_chart();
    next.set(Screen::Game);
  }
}

pub fn poll_picker(picker: Res<FilePicker>, mut data: ResMut<AppData>) {
  match picker.poll() {
  Some(PickedFile::Media(path)) => data.begin_load(path),
  Some(PickedFile::Background(path)) => {
    let path = path.to_string_lossy().into_owned();
    data.background_input.clone_from(&path);
    data.appearance.background_path = path;
    data.mark_manual(Field::BackgroundPath);
  }
  None => {}
  }
}
