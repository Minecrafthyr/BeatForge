//! BeatForge player: menu, chart preview and the rhythm game itself.
#![allow(clippy::too_many_arguments)]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use beatforge::app::{self, AppData, FilePicker, FpsLimit, Screen, StartOptions};
use beatforge::audio::AudioEngine;
use beatforge::video::VideoState;
use beatforge::{background, game, textures, ui};
use bevy::asset::AssetPlugin;
use bevy::camera::ScalingMode;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::window::{PresentMode, PrimaryWindow, WindowResolution};
use bevy_egui::EguiPlugin;
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

fn main() {
  // Heap profiling is a development tool: its instrumentation is measurable
  // while loading a track, so only start the profiler when explicitly asked.
  let _profiler = std::env::var_os("BEATFORGE_DHAT").map(|_| dhat::Profiler::new_heap());

  let options = match parse_args() {
  Ok(options) => options,
  Err(message) => {
    eprintln!("BeatForge: {message}\n\n{}", USAGE);
    std::process::exit(2);
  }
  };

  let asset_root = std::env::current_dir().map(|directory| directory.join("assets")).ok().filter(|directory| directory.is_dir()).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"));

  let mut app = App::new();
  app
    .insert_resource(ClearColor(Color::NONE))
    .insert_resource(FrameBench::default())
    .add_plugins(
      DefaultPlugins
        .set(AssetPlugin { file_path: asset_root.to_string_lossy().into_owned(), ..default() })
        .set(WindowPlugin { primary_window: Some(Window { title: "BeatForge".into(), resolution: WindowResolution::new(1600, 900), resizable: true, transparent: true, ..default() }), ..default() }),
    )
    .add_plugins(EguiPlugin::default())
    .insert_resource(options.clone())
    .insert_resource(AppData::new(&options))
    .insert_resource(FilePicker::default())
    .init_resource::<app::ConfigSync>()
    .init_resource::<app::FpsCounter>()
    .init_resource::<app::SettingsPanel>()
    .init_resource::<app::ChartInfoPanel>()
    .init_resource::<app::PreviewPanel>()
    .init_resource::<app::BackgroundState>()
    .init_resource::<app::ScreenInfo>()
    .init_state::<Screen>()
    .insert_non_send(AudioEngine::new())
    .insert_non_send(VideoState::default())
    .insert_non_send(background::CustomBackground::default())
    .add_systems(Startup, (textures::setup_assets, setup_camera, background::spawn_background).chain())
    .add_systems(Update, textures::release_background_cpu_data)
    // Runs in `First` so every later schedule already sees this frame's focus
    // and occlusion state, including the one that decides whether to present.
    .add_systems(First, app::update_background_state)
    .add_systems(PreUpdate, (app::update_fps, app::update_screen_info))
    .add_systems(Update, (app::poll_load, app::poll_picker, app::handle_drops, app::persist_settings.run_if(app::settings_need_sync), app::sync_background_update_mode, apply_window_settings))
    .add_systems(Update, game::load_note_sounds)
    // Ordered after the gameplay input/clock systems so the wallpaper frame
    // clock sees this frame's pause state and freezes behind the pause screen
    // instead of animating on. The song video follows the same `Gameplay` state
    // in `game::update_video`.
    .add_systems(Update, (background::update_custom_background.run_if(app::window_visible), background::update_background.run_if(app::window_visible)).chain().after(game::handle_keys))
    .add_systems(Last, limit_fps)
    .add_systems(Update, menu_capture.run_if(in_state(Screen::Menu)))
    .add_systems(Update, preview_capture)
    .add_systems(OnEnter(Screen::Game), game::setup_game)
    .add_systems(
      Update,
      (
        game::pause_in_background,
        game::sync_appearance.run_if(app::window_visible),
        game::sync_lane_entities.run_if(app::window_visible),
        game::sync_backdrop.run_if(app::window_visible),
        game::enforce_pause,
        game::update_resume,
        game::advance_clock,
        game::dev_pause_controls,
        game::handle_keys.run_if(app::window_visible),
        game::judge_autoplay,
        game::resolve_notes,
        game::expire_broken.run_if(app::window_visible),
        game::play_hit_sounds,
        game::spawn_effects,
        game::update_notes.run_if(app::window_visible),
        game::update_hold_visuals.run_if(app::window_visible),
        game::update_effects.run_if(app::window_visible),
        game::update_popup.run_if(app::window_visible),
        game::update_video.run_if(app::window_visible),
        game::pump_video.run_if(app::window_background),
      )
        .chain()
        .run_if(in_state(Screen::Game))
        .run_if(resource_exists::<game::Gameplay>),
    )
    .add_systems(Update, (game::restart_failed_run, game::finish_song, game::capture_screenshot, benchmark_fps).chain().run_if(in_state(Screen::Game)).run_if(resource_exists::<game::Gameplay>).after(game::update_video))
    .add_systems(Update, game::advance_result_loop.run_if(in_state(Screen::Result)))
    .add_systems(OnExit(Screen::Game), game::cleanup_game);
  ui::register(&mut app);
  app.run();
}

fn menu_capture(time: Res<Time>, options: Res<StartOptions>, mut commands: Commands, mut state: Local<(f32, bool)>, mut exit: MessageWriter<AppExit>) {
  state.0 += time.delta_secs();
  if !state.1
    && state.0 > 4.0
    && let Some(path) = &options.capture_menu
  {
    state.1 = true;
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
  }
  if state.1 && state.0 > 5.0 {
    exit.write(AppExit::Success);
  }
}

fn preview_capture(
  time: Res<Time>, options: Res<StartOptions>, mut data: ResMut<app::AppData>, mut preview: ResMut<app::PreviewPanel>, mut next: ResMut<NextState<Screen>>, mut state: Local<(f32, bool, bool, bool)>, mut commands: Commands,
  mut exit: MessageWriter<AppExit>,
) {
  let Some(path) = &options.capture_preview else { return };
  state.0 += time.delta_secs();
  if !state.1 && state.0 > 3.0 && !data.is_loading() && data.media.is_some() {
    data.ensure_chart();
    if data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) {
      state.1 = true;
      preview.open = true;
      preview.from_pause = false;
      preview.compact = false;
      next.set(Screen::Game);
    }
  }
  if state.1 && !state.2 && state.0 > 6.9 {
    state.2 = true;
    preview.auto_test = true;
  }
  if state.1 && !state.3 && state.0 > 7.0 {
    state.3 = true;
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
  }
  if state.3 && state.0 > 8.0 {
    exit.write(AppExit::Success);
  }
}

fn setup_camera(mut commands: Commands) { commands.spawn((Camera2d, Msaa::Off, Projection::from(OrthographicProjection { scaling_mode: ScalingMode::AutoMin { min_width: 1280.0, min_height: 800.0 }, ..OrthographicProjection::default_2d() }))); }

fn apply_window_settings(data: Res<AppData>, mut windows: Query<&mut Window, With<PrimaryWindow>>, mut current: Local<Option<FpsLimit>>) {
  let limit = data.appearance.fps_limit;
  if *current == Some(limit) {
    return;
  }
  let Ok(mut window) = windows.single_mut() else { return };
  window.present_mode = match limit {
  FpsLimit::Vsync => PresentMode::AutoVsync,
  _ => PresentMode::AutoNoVsync,
  };
  *current = Some(limit);
}

/// Sleeps out the remainder of a capped frame budget. Vsync and "unlimited"
/// are handled by the surface present mode instead.
fn limit_fps(data: Res<AppData>, mut last: Local<Option<Instant>>) {
  let Some(cap) = data.appearance.fps_limit.cap() else {
    *last = Some(Instant::now());
    return;
  };
  let now = Instant::now();
  if let Some(previous) = *last {
    let budget = Duration::from_secs_f64(1.0 / cap as f64);
    let elapsed = now.saturating_duration_since(previous);
    if elapsed < budget {
      std::thread::sleep(budget - elapsed);
    }
  }
  *last = Some(Instant::now());
}

const USAGE: &str = "\
BeatForge — 把音频（或视频中的声音）变成音游谱面

用法:
  beatforge                      打开菜单并载入内置演示
  beatforge <文件>               载入音频/视频并开始
  beatforge --demo               使用内置演示曲目
  beatforge --play <文件>        载入并直接开始

选项:
  --autoplay                     自动演示模式
  --auto-start                   载入完成后立即开始
  --difficulty <1-10>            指定初始难度
  --rate <倍率>                  指定初始播放倍速（0.5–2.0）
  --capture <秒>                 第 N 秒截取一帧后退出
  --out <路径>                   截图输出路径（默认 beatforge-shot.png）
  --pause-at <秒>                第 N 秒暂停歌曲（开发用，模拟按下 Esc）
  --resume-after <秒>            暂停 N 秒后自动继续（开发用）
  --menu-shot <路径>             菜单截图后退出（开发用）
  --preview-shot <路径>          外观与预览页截图后退出（开发用）
  --benchmark <秒>               运行指定秒数并输出 FPS 后退出
  -h, --help                     显示此帮助
";

fn parse_args() -> Result<StartOptions, String> {
  let mut options = StartOptions { demo: true, ..default() };
  let mut args = std::env::args().skip(1);
  while let Some(arg) = args.next() {
    match arg.as_str() {
    "-h" | "--help" => {
      println!("{USAGE}");
      std::process::exit(0);
    }
    "--demo" => {
      options.demo = true;
      options.path = None;
    }
    "--play" => {
      options.path = Some(PathBuf::from(args.next().ok_or("--play 需要一个文件路径")?));
      options.demo = false;
      options.auto_start = true;
    }
    "--autoplay" => options.autoplay = true,
    "--auto-start" => options.auto_start = true,
    "--difficulty" => {
      let value = args.next().ok_or("--difficulty 需要一个 1–10 的等级")?;
      options.difficulty = Some(value.parse::<u8>().map_err(|_| format!("无效的难度：{value}"))?);
    }
    "--rate" => {
      let value = args.next().ok_or("--rate 需要一个倍率")?;
      options.rate = Some(value.parse::<f32>().map_err(|_| format!("无效的倍率：{value}"))?);
    }
    "--capture" => {
      let value = args.next().ok_or("--capture 需要一个秒数")?;
      options.capture_at = Some(value.parse::<f32>().map_err(|_| format!("无效的截图时间：{value}"))?);
      options.auto_start = true;
      options.autoplay = true;
    }
    "--out" => {
      options.capture_path = Some(PathBuf::from(args.next().ok_or("--out 需要一个路径")?));
    }
    "--pause-at" => {
      let value = args.next().ok_or("--pause-at 需要一个秒数")?;
      options.pause_at = Some(value.parse::<f32>().map_err(|_| format!("无效的暂停时间：{value}"))?);
    }
    "--resume-after" => {
      let value = args.next().ok_or("--resume-after 需要一个秒数")?;
      options.resume_after = Some(value.parse::<f32>().map_err(|_| format!("无效的继续时间：{value}"))?);
    }
    "--menu-shot" => {
      options.capture_menu = Some(PathBuf::from(args.next().ok_or("--menu-shot 需要一个路径")?));
    }
    "--preview-shot" => {
      options.capture_preview = Some(PathBuf::from(args.next().ok_or("--preview-shot 需要一个路径")?));
    }
    "--benchmark" => {
      let value = args.next().ok_or("--benchmark 需要一个秒数")?;
      options.benchmark = Some(value.parse::<f32>().map_err(|_| format!("无效的基准时长：{value}"))?);
      options.auto_start = true;
      options.autoplay = true;
    }
    other if other.starts_with('-') => return Err(format!("未知选项：{other}")),
    path => {
      options.path = Some(PathBuf::from(path));
      options.demo = false;
      options.auto_start = true;
    }
    }
  }
  Ok(options)
}

#[derive(Resource, Default)]
struct FrameBench {
  started: bool,
  warmup: f32,
  elapsed: f32,
  frames: u32,
  worst: f32,
}

fn benchmark_fps(time: Res<Time>, options: Res<StartOptions>, game: Option<Res<beatforge::game::Gameplay>>, mut bench: ResMut<FrameBench>, mut exit: MessageWriter<AppExit>) {
  let Some(seconds) = options.benchmark else { return };
  let Some(game) = game else { return };
  if !bench.started {
    if game.time < 1.0 {
      return;
    }
    bench.started = true;
    bench.warmup = 0.5;
    return;
  }
  let dt = time.delta_secs();
  if bench.warmup > 0.0 {
    bench.warmup -= dt;
    return;
  }
  bench.elapsed += dt;
  bench.frames += 1;
  bench.worst = bench.worst.max(dt);
  if bench.elapsed < seconds {
    return;
  }
  let average = bench.frames as f32 / bench.elapsed;
  let low = if bench.worst > 0.0 { 1.0 / bench.worst } else { average };
  println!("FPS avg {average:.1} | low {low:.1} | frames {} | {:.2}s", bench.frames, bench.elapsed);
  exit.write(AppExit::Success);
}
