use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use super::widgets::*;
use crate::app::{AppData, FpsCounter, FpsLimit, PreviewPanel, RecentPanel, SettingsPanel};
use crate::config::{BandGain, BandGate};
use crate::input::KeyMode;
use crate::song::PlayRecord;
use crate::tuning::{Field, Origin};

fn close_settings(data: &mut AppData, settings: &mut SettingsPanel) {
  settings.open = false;
  settings.confirm_reset = false;
  if !settings.from_pause && data.dirty {
    data.regenerate();
  }
}

struct DetailedResult {
  close: bool,
  reset: bool,
}

pub fn settings_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut settings: ResMut<SettingsPanel>, preview: Res<PreviewPanel>, mut recent: ResMut<RecentPanel>, windows: Query<&Window, With<PrimaryWindow>>, fps: Option<Res<FpsCounter>>, config: Option<Res<crate::app::ConfigSync>>) {
  if !settings.open || preview.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  if settings.from_pause {
    reset_zoom(ctx);
  } else {
    menu_zoom(ctx, &windows);
  }
  apply_contrast_style(ctx, &data.appearance);
  if settings.from_pause {
    pause_backdrop(ctx);
  }

  let from_pause = settings.from_pause;
  let show_analysis = !from_pause;
  let mut close = false;
  let mut reset_requested = false;
  let mut first = true;

  egui::Window::new("beatforge-detail").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(760.0, 650.0)).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
    ui.set_min_height(650.0);
    ui.horizontal(|ui| {
      ui.label(egui::RichText::new("详细设置").size(22.0).strong().color(ACCENT));
      ui.label(egui::RichText::new("ⓘ").size(13.0).color(MUTED)).on_hover_text("每个选项旁的小标签显示它的继承来源（默认设置 / 默认谱面 / 谱面设置 / 手动设置）；点击标签即可切换。外观、背景、音符列与命中反馈已移到“外观与预览”。");
      if from_pause {
        ui.label(egui::RichText::new("暂停中 · 分析选项不可用").size(11.0).color(MUTED));
      } else {
        ui.label(egui::RichText::new("Esc 返回").size(11.0).color(MUTED));
      }
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("返回").clicked() {
          close = true;
        }
      });
    });
    ui.add_space(4.0);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(556.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
      let result = detailed_ui(ui, &mut data, fps.as_deref(), config.as_deref().and_then(|sync| sync.error.as_deref()), show_analysis, &mut first, &mut recent);
      close |= result.close;
      reset_requested |= result.reset;
    });
  });

  if reset_requested {
    settings.confirm_reset = true;
  }
  if close {
    close_settings(&mut data, &mut settings);
    return;
  }

  let modal_was_open = settings.confirm_reset;
  if modal_was_open {
    let mut confirm = false;
    let mut cancel = false;
    let modal = egui::Modal::new(egui::Id::new("beatforge-reset")).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
      ui.set_max_width(430.0);
      ui.label(egui::RichText::new("重置所有选项？").size(20.0).strong().color(DANGER));
      ui.add_space(6.0);
      ui.label("这会恢复分析、外观、判定、音符列与键位关联的全部默认值。");
      ui.label("谱面设置与游玩历史会保留；此操作不可撤销。");
      ui.add_space(12.0);
      ui.horizontal(|ui| {
        if ui.button("取消").clicked() {
          cancel = true;
        }
        if ui.add(egui::Button::new(egui::RichText::new("确认重置").strong().color(egui::Color32::from_rgb(30, 8, 12))).fill(DANGER)).clicked() {
          confirm = true;
        }
      });
    });
    if modal.should_close() {
      cancel = true;
    }
    if confirm {
      data.reset_settings();
      settings.confirm_reset = false;
    } else if cancel {
      settings.confirm_reset = false;
    }
  }

  if !modal_was_open && !recent.open && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
    close_settings(&mut data, &mut settings);
  }
}

fn detailed_ui(ui: &mut egui::Ui, data: &mut AppData, fps: Option<&FpsCounter>, config_error: Option<&str>, show_analysis: bool, first: &mut bool, recent: &mut RecentPanel) -> DetailedResult {
  let mut dirty = false;
  let mut close = false;
  let mut reset = false;
  let from_pause = !show_analysis;
  let mut load_chart = None;
  let mut delete_chart = None;
  let mut save_chart = false;
  let mut overwrite_chart = false;
  let mut apply_default_chart = false;

  if show_analysis {
    section(ui, "分析", first);
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::MergeChannels);
      label_tip(ui, "声道合并", &TIP_CHANNELS);
      let max = data.max_source_channels();
      let response = ui.add(egui::DragValue::new(&mut data.params.merge_channels).range(1..=max).speed(0.1));
      explain(&response, &TIP_CHANNELS);
      if response.changed() {
        data.mark_manual(Field::MergeChannels);
        dirty = true;
      }
    });
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::LanesPerChannel);
      label_tip(ui, "每声道列数", &TIP_LANES);
      let response = ui.add(egui::DragValue::new(&mut data.params.lanes_per_channel).range(1..=4).speed(0.1));
      explain(&response, &TIP_LANES);
      if response.changed() {
        data.mark_manual(Field::LanesPerChannel);
        dirty = true;
      }
    });
    hint(ui, format!("实际 {} 列，每声道 {} 列（总上限 8）", data.params.total_lanes(), data.params.effective_lanes_per_channel()));
    ui.add_space(4.0);

    let mut gain_changed = false;
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::GainBands);
      label_tip(ui, "倍率频段", &TIP_GAIN_BANDS);
      let response = ui.button("恢复默认频段");
      explain(&response, &TIP_GAIN_BANDS);
      if response.clicked() {
        data.params.gain_bands.clone_from(&data.layers.default_chart.params.gain_bands);
        data.params.gate_bands.clone_from(&data.layers.default_chart.params.gate_bands);
        data.origins.insert(Field::GainBands, Origin::DefaultChart);
        data.origins.insert(Field::GateBands, Origin::DefaultChart);
        dirty = true;
      }
    });
    let mut remove_gain = None;
    for (index, band) in data.params.gain_bands.iter_mut().enumerate() {
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{index}")).size(10.0).color(MUTED));
        let response = ui.add(egui::DragValue::new(&mut band.range.start).range(20.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        ui.label("–");
        let response = ui.add(egui::DragValue::new(&mut band.range.end).range(21.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        ui.label("Hz  ×");
        let response = ui.add(egui::DragValue::new(&mut band.gain).range(0.0..=2.0).speed(0.01).fixed_decimals(2));
        explain(&response, &TIP_GAIN_BANDS);
        gain_changed |= response.changed();
        if ui.small_button("×").clicked() {
          remove_gain = Some(index);
        }
      });
      let before = band.range.clone();
      normalize_range(&mut band.range);
      if before != band.range {
        gain_changed = true;
      }
    }
    if let Some(index) = remove_gain {
      data.params.gain_bands.remove(index);
      gain_changed = true;
    }
    let response = ui.small_button("+ 倍率频段");
    explain(&response, &TIP_GAIN_BANDS);
    if response.clicked() {
      data.params.gain_bands.push(BandGain::new(4000.0, 8000.0, 0.8));
      gain_changed = true;
    }
    if gain_changed {
      data.mark_manual(Field::GainBands);
      dirty = true;
    }
    ui.add_space(6.0);

    let mut gate_changed = false;
    ui.horizontal(|ui| {
      source_chip(ui, data, Field::GateBands);
      label_tip(ui, "阈值频段", &TIP_GATE_BANDS);
    });
    let mut remove_gate = None;
    for (index, band) in data.params.gate_bands.iter_mut().enumerate() {
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{index}")).size(10.0).color(MUTED));
        let response = ui.add(egui::DragValue::new(&mut band.range.start).range(20.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        ui.label("–");
        let response = ui.add(egui::DragValue::new(&mut band.range.end).range(21.0..=22000.0).speed(5.0).fixed_decimals(0));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        ui.label("Hz  ≥");
        let response = ui.add(egui::DragValue::new(&mut band.threshold).range(0.0..=1.0).speed(0.01).fixed_decimals(2));
        explain(&response, &TIP_GATE_BANDS);
        gate_changed |= response.changed();
        if ui.small_button("×").clicked() {
          remove_gate = Some(index);
        }
      });
      let before = band.range.clone();
      normalize_range(&mut band.range);
      if before != band.range {
        gate_changed = true;
      }
    }
    if let Some(index) = remove_gate {
      data.params.gate_bands.remove(index);
      gate_changed = true;
    }
    let response = ui.small_button("+ 阈值频段");
    explain(&response, &TIP_GATE_BANDS);
    if response.clicked() {
      data.params.gate_bands.push(BandGate::new(4000.0, 8000.0, 0.5));
      gate_changed = true;
    }
    if gate_changed {
      data.mark_manual(Field::GateBands);
      dirty = true;
    }
  }

  section(ui, "谱面设置", first);
  let has_song = data.song_hash.is_some();
  ui.add_enabled_ui(has_song, |ui| {
    ui.horizontal(|ui| {
      ui.label("名称");
      let response = ui.add(egui::TextEdit::singleline(&mut data.chart_name_input).desired_width(260.0).hint_text("谱面名称"));
      explain(&response, &TIP_CHART_NAME);
    });
    ui.horizontal_wrapped(|ui| {
      let response = ui.button("保存为新谱面");
      explain(&response, &TIP_CHART_LIST);
      save_chart |= response.clicked();
      let response = ui.add_enabled(data.chart_index.is_some(), egui::Button::new("覆盖当前"));
      explain(&response, &TIP_CHART_LIST);
      overwrite_chart |= response.clicked();
      let response = ui.add_enabled(!from_pause, egui::Button::new("应用默认谱面"));
      explain(&response, &TIP_CHART_LIST);
      apply_default_chart |= response.clicked();
      let response = ui.add_enabled(data.chart_index.is_some(), egui::Button::new("删除当前"));
      explain(&response, &TIP_CHART_LIST);
      delete_chart = data.chart_index.filter(|_| response.clicked());
      let response = ui.add_enabled(!from_pause, egui::Button::new("过去谱面…"));
      explain(&response, &TIP_RECENT);
      if response.clicked() {
        open_recent_panel(recent, data);
      }
    });
  });
  if !has_song {
    let response = ui.label(egui::RichText::new("载入歌曲后即可保存谱面设置。").size(11.5).color(MUTED));
    explain(&response, &TIP_CHART_LIST);
  }
  if let Some(hash) = data.song_hash {
    let info = ui.label(egui::RichText::new(format!("歌曲 #{hash:016x} · {} 条谱面设置 · {} 次游玩", data.song.charts.len(), data.song.history.len())).size(11.5).color(MUTED));
    info.on_hover_text(format!("谱面数据：{}", crate::song::song_path(hash).display()));
  }
  if data.song.charts.is_empty() {
    let response = ui.label(egui::RichText::new("默认谱面（不保存）").size(11.5).color(MUTED));
    explain(&response, &TIP_CHART_LIST);
  }
  let selected_index = data.chart_index;
  let mut summary = String::new();
  for (index, chart) in data.song.charts.iter().enumerate() {
    ui.horizontal(|ui| {
      let selected = selected_index == Some(index);
      let name_width = (ui.available_width() - 320.0).max(120.0);
      let response = ui
        .scope(|ui| {
          ui.set_max_width(name_width);
          ui.add(egui::Button::selectable(selected, egui::RichText::new(&chart.name).size(12.5)).truncate())
        })
        .inner;
      explain(&response, &TIP_CHART_LIST);
      if response.clicked() && !from_pause {
        load_chart = Some(index);
      }
      chart.summary_into(&mut summary);
      hint(ui, &summary);
      let response = ui.add_enabled(!from_pause, egui::Button::new("载入").small());
      explain(&response, &TIP_CHART_LIST);
      if response.clicked() {
        load_chart = Some(index);
      }
      if ui.small_button("删除").clicked() {
        delete_chart = Some(index);
      }
    });
  }
  if let Some(error) = &data.song_error {
    ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
  }
  if let Some(notice) = &data.recent_notice {
    ui.label(egui::RichText::new(notice).size(11.5).color(GOLD));
  }

  section(ui, "游玩历史", first);
  if let Some(best) = data.song.best() {
    ui.label(egui::RichText::new(format!("最佳 {:07} · {:.2}% · 难度 {}", best.score, best.accuracy * 100.0, best.difficulty)).size(11.5).color(GOLD));
  }
  if data.song.history.is_empty() {
    let response = ui.label(egui::RichText::new("还没有游玩记录。").size(11.5).color(MUTED));
    explain(&response, &TIP_HISTORY);
  } else {
    for record in data.song.history.iter().rev().take(8) {
      history_row(ui, record);
    }
    if data.song.history.len() > 8 {
      hint(ui, format!("仅显示最近 8 次，共 {} 次。", data.song.history.len()));
    }
  }

  section(ui, "音频", first);
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::Volume);
    let response = ui.add(egui::Slider::new(&mut data.params.volume, 0.0..=2.0).text("音量").fixed_decimals(2));
    explain(&response, &TIP_VOLUME);
    if response.changed() {
      data.mark_manual(Field::Volume);
      dirty = true;
    }
    let balance = data.media.as_ref().map_or(1.0, |media| media.balance_gain);
    let label = if data.params.auto_volume { format!("音量均衡 ×{balance:.2}") } else { "音量均衡".to_owned() };
    let response = ui.checkbox(&mut data.params.auto_volume, label);
    explain(&response, &TIP_AUTO_VOLUME);
    if response.changed() {
      data.mark_manual(Field::AutoVolume);
      dirty = true;
    }
    source_chip(ui, data, Field::AutoVolume);
  });

  section(ui, "判定", first);
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::HitOffset);
    let response = ui.add(egui::Slider::new(&mut data.params.hit_offset_ms, -200.0..=200.0).text("命中偏移").suffix(" ms").fixed_decimals(0));
    explain(&response, &TIP_HIT_OFFSET);
    if response.changed() {
      data.mark_manual(Field::HitOffset);
      dirty = true;
    }
  });

  section(ui, "玩法", first);
  play_options_ui(ui, data);

  section(ui, "手动调整", first);
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::Rate);
    let response = ui.add_enabled(!from_pause, egui::Slider::new(&mut data.params.rate, 0.5..=2.0).text("倍速").fixed_decimals(2));
    explain(&response, &TIP_RATE);
    if response.changed() {
      data.mark_manual(Field::Rate);
      dirty = true;
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::LeniencyMult);
    let response = ui.add(egui::Slider::new(&mut data.params.leniency_mult, 0.5..=2.0).text("宽容度倍率").fixed_decimals(2));
    explain(&response, &TIP_LENIENCY_MULT);
    if response.changed() {
      data.mark_manual(Field::LeniencyMult);
      dirty = true;
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::NoteSpeedMult);
    let response = ui.add(egui::Slider::new(&mut data.params.note_speed_mult, 0.5..=2.0).text("音符流速倍率").fixed_decimals(2));
    explain(&response, &TIP_NOTE_SPEED_MULT);
    if response.changed() {
      data.mark_manual(Field::NoteSpeedMult);
      dirty = true;
    }
  });
  ui.horizontal(|ui| {
    source_chip(ui, data, Field::NoteSizeMult);
    let response = ui.add(egui::Slider::new(&mut data.params.note_size_mult, 0.5..=2.0).text("音符大小倍率").fixed_decimals(2));
    explain(&response, &TIP_NOTE_SIZE);
    if response.changed() {
      data.mark_manual(Field::NoteSizeMult);
      dirty = true;
    }
  });

  section(ui, "键位关联", first);
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::KeyMode);
    for (mode, label) in KeyMode::OPTIONS {
      let response = ui.selectable_value(&mut data.params.key_mode, mode, label);
      let tip = Tip { title: "键位关联", detail: mode.description(), default: "严格" };
      explain(&response, &tip);
      if response.changed() {
        data.mark_manual(Field::KeyMode);
        dirty = true;
      }
    }
  });
  hint(ui, data.params.key_mode.description());

  section(ui, "性能", first);
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::FpsLimit);
    ui.label("帧率上限");
    for (limit, label) in FpsLimit::OPTIONS {
      let response = ui.selectable_value(&mut data.appearance.fps_limit, limit, label);
      explain(&response, &TIP_FPS_LIMIT);
      if response.changed() {
        data.mark_manual(Field::FpsLimit);
        dirty = true;
      }
    }
  });
  if let Some(fps) = fps {
    hint(ui, format!("当前 {:.0} FPS", fps.smoothed));
  }

  hint(ui, format!("配置文件：{}", crate::config::config_path().display()));
  if let Some(error) = config_error {
    ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
  }

  let chart_name = data.chart_name_input.clone();
  let has_song = data.song_hash.is_some();
  if let Some(index) = load_chart
    && !from_pause
    && data.load_chart_setting(index)
  {
    dirty = true;
  }
  if let Some(index) = delete_chart {
    data.delete_chart_setting(index);
    dirty = true;
  }
  if apply_default_chart {
    data.apply_default_chart();
    dirty = true;
  }
  if has_song && save_chart && data.save_chart_setting(&chart_name, false) {
    dirty = true;
  }
  if has_song && overwrite_chart && data.save_chart_setting(&chart_name, true) {
    dirty = true;
  }

  if dirty {
    data.dirty = true;
  }
  ui.add_space(8.0);
  ui.separator();
  ui.add_space(4.0);
  ui.horizontal(|ui| {
    let response = ui.add(egui::Button::new(egui::RichText::new("重置所有选项").size(13.0).color(DANGER)));
    explain(&response, &TIP_RESET);
    if response.clicked() {
      reset = true;
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
      if ui.add(egui::Button::new(egui::RichText::new("完成并返回").size(15.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT)).clicked() {
        close = true;
      }
    });
  });
  DetailedResult { close, reset }
}

fn history_row(ui: &mut egui::Ui, record: &PlayRecord) {
  let color = match record.grade() {
  "SSS" | "S" => GOLD,
  "A" => ACCENT,
  "D" | "F" | "E" => DANGER,
  _ => TEXT,
  };
  let row = ui.horizontal(|ui| {
    ui.label(egui::RichText::new(record.when()).size(10.0).color(MUTED));
    ui.label(egui::RichText::new(record.grade()).size(12.0).strong().color(color));
    ui.label(egui::RichText::new(format!("{:07}", record.score)).size(12.0).color(TEXT));
    ui.label(egui::RichText::new(format!("{:.2}%", record.accuracy * 100.0)).size(10.5).color(MUTED));
    ui.label(egui::RichText::new(format!("P{} G{} N{} M{}", record.perfect, record.good, record.normal, record.miss)).size(10.0).color(MUTED));
    if record.full_combo {
      ui.label(egui::RichText::new("FC").size(10.0).strong().color(GOLD));
    }
    ui.label(egui::RichText::new(format!("×{:.2}", record.rate)).size(10.0).color(MUTED));
    if let Some(chart) = &record.chart {
      clipped_label(ui, chart, egui::RichText::new(chart).size(10.0).color(MUTED), 100.0);
    }
  });
  let offset = record.average_offset_ms.map_or_else(|| "—".to_owned(), |value| format!("{value:+.0} ms"));
  row.response.on_hover_text(format!("难度 {} · 最大连击 {} / {} · 平均偏移 {offset}", record.difficulty, record.max_combo, record.notes));
}

fn normalize_range(range: &mut std::ops::Range<f32>) {
  range.start = range.start.clamp(20.0, 21_900.0);
  range.end = range.end.clamp(range.start + 1.0, 22_000.0);
}
