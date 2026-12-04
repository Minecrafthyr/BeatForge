use std::ops::RangeInclusive;

use bevy_egui::egui;

use super::preview::{ColorKind, KINDS, SoundPathBuffers, SoundPreview, TIP_HIT_TEST, color_bytes, color_floats, kind_field, normalize_range, sound_choice_label};
use super::settings::DetailedResult;
use super::style::*;
use super::tips::*;
use crate::app::{AppData, Appearance, BackgroundFit, FilePicker, FpsCounter, FpsLimit, HitEffect, LaneStyle, PreviewPanel, TextContrast, VideoResolution};
use crate::audio::AudioEngine;
use crate::chart::{Chart, NoteKind};
use crate::config::{BandGain, BandGate, NoteSoundMap, RestartThreshold, SoundChoice, SoundStyle};
use crate::input::KeyMode;
use crate::song::PlayRecord;
use crate::tuning::{Field, Origin};

pub(super) trait UiExt {
  /// Draws display-only egui text with the selected HUD contrast treatment.
  fn contrast_text(&mut self, text: &str, size: f32, color: egui::Color32, appearance: &Appearance);
  fn section_heading(&mut self, text: impl Into<String>);
  fn hint(&mut self, text: impl Into<String>) -> egui::Response;
  /// One-line label that elides anything past `max_width`, keeping very long titles and paths from widening fixed-size panels. The full text is shown on hover.
  fn clipped_label(&mut self, text: impl Into<egui::WidgetText>, rich: egui::RichText, max_width: f32) -> egui::Response;
  fn section_separator(&mut self);
  /// Starts a settings section. A separator is drawn before every heading except the very first one.
  fn section(&mut self, text: &str, first: &mut bool);
  fn label_tip(&mut self, text: &str, tip: &Tip) -> egui::Response;
  /// Small chip showing where an option is inherited from. Clicking it lists the four layers and applies the selected layer's value.
  fn source_chip(&mut self, data: &mut AppData, field: Field) -> bool;
  fn detailed_ui(&mut self, data: &mut AppData, fps: Option<&FpsCounter>, config_error: Option<&str>, from_pause: bool, first: &mut bool) -> DetailedResult;
  fn history_row(&mut self, record: &PlayRecord);
  fn result_row(&mut self, label: &str, value: String, color: egui::Color32);
  fn stat(&mut self, label: &str, value: &str);
  fn waveform(&mut self, data: &AppData);
  fn density(&mut self, chart: &Chart);
  /// Draws the chart-generation options and returns whether a chart-affecting value changed this frame.
  fn analysis_tab(&mut self, data: &mut AppData) -> bool;
  fn interface_tab(&mut self, data: &mut AppData);
  fn background_tab(&mut self, data: &mut AppData, picker: &FilePicker, message: Option<&str>, screen_edge: u32);
  fn lanes_tab(&mut self, data: &mut AppData, panel: &mut PreviewPanel);
  fn display_tab(&mut self, data: &mut AppData);
  fn feedback_tab(&mut self, data: &mut AppData, tests: &mut Vec<usize>, sounds: &mut SoundPreview, paths: &mut SoundPathBuffers, audio: &mut AudioEngine);
  /// Per-note-kind feedback sounds: each kind plays the global style, a built-in style, or a custom audio file. Only the kinds that differ from the global style are stored, so the whole map shares one settings layer.
  fn note_sound_editor(&mut self, data: &mut AppData, paths: &mut SoundPathBuffers, audio: &mut AudioEngine);
  /// The path field and audition button of one kind assigned to a custom file.
  fn sound_path_row(&mut self, data: &mut AppData, paths: &mut SoundPathBuffers, kind: NoteKind, path: &str, audio: &mut AudioEngine);
  fn lane_color_editor(&mut self, data: &mut AppData, kind: ColorKind);
  fn note_kind_color_editor(&mut self, data: &mut AppData, kind: NoteKind, label: &str);
  fn play_options_ui(&mut self, data: &mut AppData);
}

impl UiExt for egui::Ui {
  fn contrast_text(&mut self, text: &str, size: f32, color: egui::Color32, appearance: &Appearance) {
    let ui = self;
    match appearance.text_contrast {
    TextContrast::None => {
      ui.label(egui::RichText::new(text).size(size).color(color));
    }
    TextContrast::Background => {
      let alpha = (appearance.text_background_alpha * 255.0) as u8;
      ui.label(egui::RichText::new(text).size(size).color(color).background_color(egui::Color32::from_black_alpha(alpha)));
    }
    TextContrast::Shadow => {
      let galley = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), color);
      let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
      let offset = egui::vec2(size * 0.05, size * 0.05);
      ui.painter().galley_with_override_text_color(rect.min + offset, galley.clone(), egui::Color32::from_black_alpha(184));
      ui.painter().galley(rect.min, galley, color);
    }
    }
  }

  fn section_heading(&mut self, text: impl Into<String>) {
    let ui = self;
    ui.label(egui::RichText::new(text).size(13.0).strong().color(egui::Color32::from_rgb(174, 184, 212)));
    ui.add_space(2.0);
  }

  fn hint(&mut self, text: impl Into<String>) -> egui::Response {
    let ui = self;
    ui.label(egui::RichText::new(text).size(11.5).color(MUTED))
  }

  fn clipped_label(&mut self, text: impl Into<egui::WidgetText>, rich: egui::RichText, max_width: f32) -> egui::Response {
    let ui = self;
    let width = max_width.min(ui.available_width()).max(1.0);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let response = ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), layout, |ui| ui.add(egui::Label::new(rich).truncate())).inner;
    response.on_hover_text(text)
  }

  fn section_separator(&mut self) {
    let ui = self;
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(200, 220, 250, 120)));
    ui.add_space(3.0);
  }

  fn section(&mut self, text: &str, first: &mut bool) {
    let ui = self;
    if *first {
      *first = false;
    } else {
      ui.section_separator();
    }
    ui.section_heading(text);
  }

  fn label_tip(&mut self, text: &str, tip: &Tip) -> egui::Response {
    let ui = self;
    let response = ui.label(text);
    explain(&response, tip);
    response
  }

  fn source_chip(&mut self, data: &mut AppData, field: Field) -> bool {
    let ui = self;
    let current = data.origins(field);
    let label = egui::RichText::new(current.label()).size(9.5).color(origin_color(current));
    let has_chart = data.layers.chart.is_some();
    let mut switched = false;
    let response = ui.menu_button(label, |ui| {
      ui.set_max_width(280.0);
      ui.label(egui::RichText::new("继承来源").size(12.0).strong().color(ACCENT));
      for origin in Origin::ALL {
        let available = origin != Origin::Chart || has_chart;
        let text = if available { format!("{} · {}", origin.label(), origin.description()) } else { format!("{} · 未载入", origin.label()) };
        if ui.add_enabled(available, egui::Button::new(text).selected(current == origin)).clicked() {
          data.select_origin(field, origin);
          ui.close();
          switched = true;
        }
      }
    });
    response.response.on_hover_text(format!("来源：{}（{}）· 点击切换继承层", current.label(), current.description()));
    switched
  }

  fn detailed_ui(&mut self, data: &mut AppData, fps: Option<&FpsCounter>, config_error: Option<&str>, from_pause: bool, first: &mut bool) -> DetailedResult {
    let ui = self;
    let mut dirty = false;
    let mut close = false;
    let mut reset = false;

    ui.section("音频", first);
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::Volume);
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
      ui.source_chip(data, Field::AutoVolume);
    });

    ui.section("判定", first);
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::HitOffset);
      let response = ui.add(egui::Slider::new(&mut data.params.hit_offset_ms, -200.0..=200.0).text("命中偏移").suffix(" ms").fixed_decimals(0));
      explain(&response, &TIP_HIT_OFFSET);
      if response.changed() {
        data.mark_manual(Field::HitOffset);
        dirty = true;
      }
    });

    ui.section("手动调整", first);
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::Rate);
      let response = ui.add_enabled(!from_pause, egui::Slider::new(&mut data.params.rate, 0.5..=2.0).text("倍速").fixed_decimals(2));
      explain(&response, &TIP_RATE);
      if response.changed() {
        data.mark_manual(Field::Rate);
        dirty = true;
      }
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::LeniencyMult);
      let response = ui.add(egui::Slider::new(&mut data.params.leniency_mult, 0.5..=2.0).text("宽容度倍率").fixed_decimals(2));
      explain(&response, &TIP_LENIENCY_MULT);
      if response.changed() {
        data.mark_manual(Field::LeniencyMult);
        dirty = true;
      }
    });
    ui.add_space(4.0);

    ui.section("键位关联", first);
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::KeyMode);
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
    ui.hint(data.params.key_mode.description());

    ui.section("性能", first);
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::FpsLimit);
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
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::HardwareDecode);
      let response = ui.checkbox(&mut data.params.hardware_decode, "硬件解码");
      explain(&response, &TIP_HARDWARE_DECODE);
      if response.changed() {
        data.mark_manual(Field::HardwareDecode);
        dirty = true;
      }
    });
    if let Some(fps) = fps {
      ui.hint(format!("当前 {:.0} FPS", fps.smoothed));
    }

    ui.hint(format!("配置文件：{}", crate::config::config_path().display()));
    if let Some(error) = config_error {
      ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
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

  fn history_row(&mut self, record: &PlayRecord) {
    let ui = self;
    let color = match record.grade() {
    "SSS" | "SS" | "S" => GOLD,
    "A" => ACCENT,
    "B" => OKAY,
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
        ui.clipped_label(chart, egui::RichText::new(chart).size(10.0).color(MUTED), 100.0);
      }
    });
    let offset = record.average_offset_ms.map_or_else(|| "—".to_owned(), |value| format!("{value:+.0} ms"));
    row.response.on_hover_text(format!("难度 {} · 最大连击 {} / {} · 平均偏移 {offset}", record.difficulty, record.max_combo, record.notes));
  }

  fn result_row(&mut self, label: &str, value: String, color: egui::Color32) {
    let ui = self;
    ui.label(egui::RichText::new(label).size(13.0).color(MUTED));
    ui.label(egui::RichText::new(value).size(14.0).strong().color(color));
    ui.end_row();
  }

  fn stat(&mut self, label: &str, value: &str) {
    let ui = self;
    ui.vertical(|ui| {
      ui.set_width(54.0);
      ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(value).size(18.0).strong().color(TEXT));
        ui.label(egui::RichText::new(label).size(10.0).color(MUTED));
      });
    });
  }

  fn waveform(&mut self, data: &AppData) {
    let ui = self;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 78.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8));
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 36)), egui::StrokeKind::Inside);
    let Some(media) = &data.media else {
      painter.text(rect.center(), egui::Align2::CENTER_CENTER, "等待声音", egui::FontId::proportional(13.0), MUTED);
      return;
    };
    let mid = rect.center().y;
    painter.line_segment([egui::pos2(rect.left() + 8.0, mid), egui::pos2(rect.right() - 8.0, mid)], egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 40)));
    let samples = &media.analysis.waveform;
    if samples.is_empty() {
      return;
    }
    let usable = (width - 16.0).max(1.0);
    for (index, sample) in samples.iter().enumerate() {
      let x = rect.left() + 8.0 + usable * index as f32 / samples.len() as f32;
      let amplitude = sample.abs().min(1.0) * 32.0;
      painter.line_segment([egui::pos2(x, mid - amplitude), egui::pos2(x, mid + amplitude)], egui::Stroke::new(1.0, egui::Color32::from_rgb(83, 197, 235)));
    }
  }

  fn density(&mut self, chart: &Chart) {
    let ui = self;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8));
    const BINS: usize = 64;
    let mut counts = [0u32; BINS];
    for note in &chart.notes {
      let normalized = (note.time / chart.duration.max(0.01)).clamp(0.0, 0.999);
      counts[(normalized * BINS as f32) as usize] += 1;
    }
    let max = counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    let bar_width = (width - 16.0) / BINS as f32;
    for (index, count) in counts.iter().enumerate() {
      let height = 7.0 + (*count as f32 / max) * 46.0;
      let x = rect.left() + 8.0 + index as f32 * bar_width;
      painter.line_segment([egui::pos2(x, rect.bottom() - 8.0), egui::pos2(x, rect.bottom() - 8.0 - height)], egui::Stroke::new(bar_width.max(1.0) * 0.8, egui::Color32::from_rgb(122, 108, 244)));
    }
  }

  fn analysis_tab(&mut self, data: &mut AppData) -> bool {
    let ui = self;
    let mut chart_changed = false;
    ui.section_heading("分析");
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::MergeChannels);
      ui.label_tip("声道合并", &TIP_CHANNELS);
      let max = data.max_source_channels();
      let response = ui.add(egui::DragValue::new(&mut data.params.merge_channels).range(1..=max).speed(0.1));
      explain(&response, &TIP_CHANNELS);
      if response.changed() {
        data.mark_manual(Field::MergeChannels);
        chart_changed = true;
      }
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::LanesPerChannel);
      ui.label_tip("每声道列数", &TIP_LANES);
      let response = ui.add(egui::DragValue::new(&mut data.params.lanes_per_channel).range(1..=4).speed(0.1));
      explain(&response, &TIP_LANES);
      if response.changed() {
        data.mark_manual(Field::LanesPerChannel);
        chart_changed = true;
      }
    });
    ui.hint(format!("实际 {} 列，每声道 {} 列（总上限 8）", data.params.total_lanes(), data.params.effective_lanes_per_channel()));
    ui.add_space(4.0);

    ui.horizontal(|ui| {
      ui.source_chip(data, Field::NoteDistribution);
      let response = ui.add(egui::Slider::new(&mut data.params.note_distribution, 0.0..=1.0).text("音符分布").custom_formatter(format_note_distribution));
      explain(&response, &TIP_NOTE_DISTRIBUTION);
      if response.changed() {
        data.mark_manual(Field::NoteDistribution);
        chart_changed = true;
      }
    });
    ui.hint("左侧偏经过；右侧偏打击与长按。难度会调整这个值。");
    ui.add_space(4.0);

    let mut gain_changed = false;
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::GainBands);
      ui.label_tip("倍率频段", &TIP_GAIN_BANDS);
      let response = ui.button("恢复默认频段");
      explain(&response, &TIP_GAIN_BANDS);
      if response.clicked() {
        data.params.gain_bands.clone_from(&data.layers.default_chart.params.gain_bands);
        data.params.gate_bands.clone_from(&data.layers.default_chart.params.gate_bands);
        data.origins[Field::GainBands] = Origin::DefaultChart;
        data.origins[Field::GateBands] = Origin::DefaultChart;
        data.dirty = true;
        chart_changed = true;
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
      chart_changed = true;
    }
    ui.add_space(6.0);

    let mut gate_changed = false;
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::GateBands);
      ui.label_tip("阈值频段", &TIP_GATE_BANDS);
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
      chart_changed = true;
    }
    ui.hint("分析选项会改变谱面生成；重置进度或离开本页后自动重新生成谱面。");
    chart_changed
  }

  fn interface_tab(&mut self, data: &mut AppData) {
    let ui = self;
    ui.section_heading("界面");
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::Tint);
      let mut rgb = color_bytes(data.appearance.tint);
      let response = ui.color_edit_button_srgb(&mut rgb);
      explain(&response, &TIP_TINT);
      if response.changed() {
        data.appearance.tint = color_floats(rgb);
        data.mark_manual(Field::Tint);
      }
      ui.label_tip("界面颜色", &TIP_TINT);
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::PanelAlpha);
      let response = ui.add(egui::Slider::new(&mut data.appearance.panel_alpha, 0.0..=1.0).text("面板不透明度").fixed_decimals(2));
      explain(&response, &TIP_PANEL_ALPHA);
      manual_on_change(data, Field::PanelAlpha, &response);
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::TextContrast);
      ui.label_tip("文字对比度", &TIP_TEXT_CONTRAST);
      for (kind, label) in TextContrast::OPTIONS {
        let response = ui.selectable_value(&mut data.appearance.text_contrast, kind, label);
        explain(&response, &TIP_TEXT_CONTRAST);
        manual_on_change(data, Field::TextContrast, &response);
      }
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::TextBgAlpha);
      let response = ui.add_enabled(data.appearance.text_contrast == TextContrast::Background, egui::Slider::new(&mut data.appearance.text_background_alpha, 0.1..=0.9).text("文字底色强度").fixed_decimals(2));
      explain(&response, &TIP_TEXT_BG_ALPHA);
      manual_on_change(data, Field::TextBgAlpha, &response);
    });
    ui.hint("面板与文字对比度会立即作用于本页、菜单、选项与游玩 HUD。");
  }

  fn background_tab(&mut self, data: &mut AppData, picker: &FilePicker, message: Option<&str>, screen_edge: u32) {
    let ui = self;
    ui.section_heading("背景");
    ui.horizontal(|ui| {
      if ui.source_chip(data, Field::BackgroundPath) {
        let background = data.appearance.background_path.clone();
        data.background_input = background;
      }
    });
    ui.horizontal(|ui| {
      let response = ui.add_sized([ui.available_width() - 84.0, 22.0], egui::TextEdit::singleline(&mut data.background_input).hint_text("留空则透明"));
      explain(&response, &TIP_BACKGROUND_PATH);
      let entered = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
      if response.lost_focus() || entered {
        data.appearance.background_path = data.background_input.trim().to_owned();
        let background = data.appearance.background_path.clone();
        data.background_input = background;
        data.mark_manual(Field::BackgroundPath);
      }
      let browse = ui.button("浏览…");
      explain(&browse, &TIP_BACKGROUND_PATH);
      if browse.clicked() {
        picker.open_background();
      }
    });
    if let Some(message) = message {
      ui.label(egui::RichText::new(message).size(11.5).color(DANGER));
    }
    ui.hint("支持任意分辨率的图片、GIF 动图与视频；会按原始比例适配并自动循环。输入框失去焦点后立即生效。");
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::BackgroundFit);
      ui.label_tip("画面适配", &TIP_BACKGROUND_FIT);
      for (fit, label) in BackgroundFit::OPTIONS {
        let response = ui.selectable_value(&mut data.appearance.background_fit, fit, label);
        explain(&response, &TIP_BACKGROUND_FIT);
        manual_on_change(data, Field::BackgroundFit, &response);
      }
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::VideoResolution);
      ui.label_tip("最大解码分辨率", &TIP_VIDEO_RESOLUTION);
    });
    ui.horizontal_wrapped(|ui| {
      for (resolution, label) in VideoResolution::OPTIONS {
        let response = ui.selectable_value(&mut data.appearance.video_resolution, resolution, label);
        explain(&response, &TIP_VIDEO_RESOLUTION);
        manual_on_change(data, Field::VideoResolution, &response);
      }
    });
    if data.appearance.video_resolution == VideoResolution::Screen {
      ui.hint(format!("当前屏幕最长边 {screen_edge} px；视频超过此尺寸时等比缩小。"));
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::BackdropAlpha);
      let response = ui.add(egui::Slider::new(&mut data.appearance.backdrop_alpha, 0.0..=1.0).text("底色叠加").fixed_decimals(2));
      explain(&response, &TIP_BACKDROP);
      manual_on_change(data, Field::BackdropAlpha, &response);
    });
    ui.hint("提高底色叠加可以压暗背景图、GIF 或视频；画面会同步显示。");
  }

  fn lanes_tab(&mut self, data: &mut AppData, panel: &mut PreviewPanel) {
    let ui = self;
    let lanes = data.params.total_lanes().clamp(1, 8);
    ui.section_heading("音符列");
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::LaneStyle);
      ui.label_tip("背景样式", &TIP_LANE_STYLE);
      for (style, label) in LaneStyle::OPTIONS {
        let response = ui.selectable_value(&mut data.appearance.lane_style, style, label);
        explain(&response, &TIP_LANE_STYLE);
        manual_on_change(data, Field::LaneStyle, &response);
      }
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::LaneAlpha);
      let response = ui.add(egui::Slider::new(&mut data.appearance.lane_alpha, 0.0..=1.0).text("音符列不透明度").fixed_decimals(2));
      explain(&response, &TIP_LANE_ALPHA);
      manual_on_change(data, Field::LaneAlpha, &response);
    });
    ui.lane_color_editor(data, ColorKind::Background);
    ui.lane_color_editor(data, ColorKind::Key);
    ui.lane_color_editor(data, ColorKind::Note);
    ui.section_separator();
    ui.section_heading("音符");
    ui.hint("每类音符可跟随列颜色、统一纯色，或逐列单独指定；逐列颜色优先于列的基础音符颜色。");
    ui.note_kind_color_editor(data, NoteKind::Pass, "经过");
    ui.note_kind_color_editor(data, NoteKind::Hit, "打击");
    ui.note_kind_color_editor(data, NoteKind::Hold, "长按");
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::NoteSpeedMult);
      let response = ui.add(egui::Slider::new(&mut data.params.note_speed_mult, 0.5..=2.0).text("音符流速倍率").fixed_decimals(2));
      explain(&response, &TIP_NOTE_SPEED_MULT);
      manual_on_change(data, Field::NoteSpeedMult, &response);
    });
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::NoteSizeMult);
      let response = ui.add(egui::Slider::new(&mut data.params.note_size_mult, 0.5..=2.0).text("音符大小倍率").fixed_decimals(2));
      explain(&response, &TIP_NOTE_SIZE);
      manual_on_change(data, Field::NoteSizeMult, &response);
    });
    ui.section_separator();
    ui.horizontal(|ui| {
      ui.source_chip(data, Field::LaneKeys);
      ui.label_tip("关联键位", &TIP_LANE_KEY);
    });
    ui.horizontal_wrapped(|ui| {
      for lane in 0..lanes {
        ui.label(egui::RichText::new(format!("列 {}", lane + 1)).size(12.0).color(MUTED));
        let label = if panel.listening == Some(lane) { "按键…" } else { data.appearance.lane_key_label(lane, lanes) };
        let response = ui.add(egui::Button::new(label).min_size(egui::vec2(74.0, 20.0)));
        explain(&response, &TIP_LANE_KEY);
        if response.clicked() {
          panel.listening = Some(lane);
        }
        if data.appearance.lane_keys.get(lane).is_some_and(|name| !name.is_empty()) && ui.small_button("×").on_hover_text("恢复该列默认键位").clicked() {
          data.appearance.clear_lane_key(lane);
          data.mark_manual(Field::LaneKeys);
        }
      }
    });
    if let Some(lane) = panel.listening {
      ui.hint(format!("正在绑定第 {} 列：按下任意受支持的键，Esc 取消。", lane + 1));
    }
  }

  fn display_tab(&mut self, data: &mut AppData) {
    let ui = self;
    ui.section_heading("游玩显示");
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::FadeGameInfo);
      let response = ui.checkbox(&mut data.appearance.fade_game_info, "开始后淡出信息");
      explain(&response, &TIP_FADE_INFO);
      manual_on_change(data, Field::FadeGameInfo, &response);
      ui.source_chip(data, Field::ShowKeyLabels);
      let response = ui.checkbox(&mut data.appearance.show_key_labels, "显示按键提示");
      explain(&response, &TIP_KEY_LABELS);
      manual_on_change(data, Field::ShowKeyLabels, &response);
      ui.source_chip(data, Field::ShowTopInfo);
      let response = ui.checkbox(&mut data.appearance.show_top_info, "显示右上角信息");
      explain(&response, &TIP_TOP_INFO);
      manual_on_change(data, Field::ShowTopInfo, &response);
      ui.source_chip(data, Field::ShowHitNames);
      let response = ui.checkbox(&mut data.appearance.show_hit_names, "显示命中名称");
      explain(&response, &TIP_HIT_NAMES);
      manual_on_change(data, Field::ShowHitNames, &response);
      ui.source_chip(data, Field::ShowFps);
      let response = ui.checkbox(&mut data.appearance.show_fps, "显示 FPS");
      explain(&response, &TIP_SHOW_FPS);
      manual_on_change(data, Field::ShowFps, &response);
      ui.source_chip(data, Field::BackgroundVideoPreload);
      let response = ui.checkbox(&mut data.params.background_video_preload, "后台视频预加载");
      explain(&response, &TIP_BACKGROUND_VIDEO_PRELOAD);
      manual_on_change(data, Field::BackgroundVideoPreload, &response);
      ui.source_chip(data, Field::DisableVideo);
      let response = ui.checkbox(&mut data.params.disable_video, "禁用视频");
      explain(&response, &TIP_DISABLE_VIDEO);
      manual_on_change(data, Field::DisableVideo, &response);
    });
    ui.section_separator();
    ui.section_heading("玩法");
    ui.play_options_ui(data);
    ui.hint("以上选项也会在开始界面的“玩法”中出现，并随时保存。");
  }

  fn feedback_tab(&mut self, data: &mut AppData, tests: &mut Vec<usize>, sounds: &mut SoundPreview, paths: &mut SoundPathBuffers, audio: &mut AudioEngine) {
    let ui = self;
    ui.section_heading("打击效果");
    ui.horizontal(|ui| {
      if ui.button("测试打击").clicked() {
        tests.push(data.params.total_lanes().clamp(1, 8) / 2);
      }
      let info = ui.label(egui::RichText::new("ⓘ").size(12.0).color(MUTED));
      explain(&info, &TIP_HIT_TEST);
      ui.hint("按下列键也会测试");
    });
    ui.section_separator();
    ui.section_heading("特效与音效");
    ui.source_chip(data, Field::EffectStyle);
    ui.horizontal_wrapped(|ui| {
      ui.label_tip("命中特效", &TIP_EFFECT);
      for (style, label) in HitEffect::OPTIONS {
        let response = ui.selectable_value(&mut data.appearance.effect_style, style, label);
        explain(&response, &TIP_EFFECT);
        manual_on_change(data, Field::EffectStyle, &response);
      }
    });
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::HitSoundVolume);
      let response = ui.add(sound_volume_slider(&mut data.params.hit_sound_volume).text("打击音效总音量"));
      explain(&response, &TIP_HIT_SOUND_VOLUME);
      manual_on_change(data, Field::HitSoundVolume, &response);
      if response.drag_stopped() {
        sounds.style = true;
      }
    });
    ui.hint("0% 为关闭；点击数值可输入百分比。");
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::SoundStyle);
      ui.label_tip("音效风格", &TIP_SOUND_STYLE);
      for (style, label) in SoundStyle::OPTIONS {
        let response = ui.selectable_value(&mut data.params.sound_style, style, label);
        let tip = Tip { title: "音效风格", detail: style.description(), default: "清脆" };
        explain(&response, &tip);
        if response.clicked() {
          sounds.style = true;
        }
        manual_on_change(data, Field::SoundStyle, &response);
      }
    });
    ui.hint("音符音效");
    ui.note_sound_editor(data, paths, audio);
    ui.section_separator();
    let lanes = data.params.total_lanes().clamp(1, 8);
    ui.section_heading("逐列测试");
    ui.horizontal_wrapped(|ui| {
      for lane in 0..lanes {
        let color = data.appearance.effective_note_color(lane, lanes, NoteKind::Hit);
        let [red, green, blue] = color_bytes(color);
        let label = data.appearance.lane_key_label(lane, lanes);
        let brightness = 0.299 * red as f32 + 0.587 * green as f32 + 0.114 * blue as f32;
        let text_color = if brightness > 140.0 { egui::Color32::from_rgb(8, 12, 18) } else { egui::Color32::from_rgb(245, 248, 255) };
        let button = egui::Button::new(egui::RichText::new(label).size(11.0).strong().color(text_color)).fill(egui::Color32::from_rgb(red, green, blue));
        let response = ui.add(button).on_hover_text(format!("测试第 {} 列（{}）", lane + 1, label));
        if response.clicked() {
          tests.push(lane);
        }
      }
    });
  }

  fn note_sound_editor(&mut self, data: &mut AppData, paths: &mut SoundPathBuffers, audio: &mut AudioEngine) {
    let ui = self;
    let base = data.params.sound_style;
    let mut assigned = data.params.note_sounds.clone();
    let mut volumes = data.params.note_volumes;
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::NoteSounds);
      ui.label_tip("按音符类型分配", &TIP_NOTE_SOUNDS);
      if ui.add_enabled(!assigned.is_auto(), egui::Button::new("全部跟随音效风格")).clicked() {
        assigned = NoteSoundMap::default();
      }
    });
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::NoteVolumes);
      ui.label_tip("每类音量", &TIP_NOTE_VOLUMES);
    });
    for kind in KINDS {
      let current = assigned.get(kind).cloned();
      let mut choice = current.clone();
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new(kind.label()).color(TEXT));
        if ui.selectable_label(choice.is_none(), "默认").on_hover_text(format!("使用“{}”", base.label())).clicked() {
          choice = None;
        }
        for style in SoundStyle::ALL {
          if ui.selectable_label(choice == Some(SoundChoice::Style(style)), style.label()).clicked() {
            choice = Some(SoundChoice::Style(style));
          }
        }
        let keep_path = choice.as_ref().and_then(SoundChoice::file).map(str::to_owned);
        let chosen = choice.clone();
        let label = match chosen.as_ref().and_then(SoundChoice::file) {
        Some(path) => sound_choice_label(&SoundChoice::File { path: path.to_owned() }),
        None => "音频文件…".to_owned(),
        };
        let response = ui.selectable_label(matches!(choice, Some(SoundChoice::File { .. })), label).on_hover_text("使用一个音频文件作为该音符类型的打击音，在下方填写路径");
        explain(&response, &TIP_SOUND_PATH);
        if response.clicked() {
          choice = Some(SoundChoice::File { path: keep_path.unwrap_or_default() });
        }
      });
      if choice != current {
        assigned.set(kind, choice.filter(|choice| !choice.is_file() || choice.file().is_some()));
      }
      ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("音量").size(11.5).color(MUTED));
        let mut volume = volumes.get(kind);
        let response = ui.add_sized([150.0, 18.0], sound_volume_slider(&mut volume));
        if response.changed() {
          volumes.set(kind, volume);
        }
        if response.drag_stopped() {
          let volume = volumes.get(kind);
          if volume > 0.0 {
            audio.play_choice(volume, kind, &assigned.choice(kind, base), base);
          }
        }
      });
      if let Some(SoundChoice::File { path }) = assigned.get(kind) {
        ui.sound_path_row(data, paths, kind, path, audio);
      }
    }
    if assigned != data.params.note_sounds {
      data.params.note_sounds = assigned;
      data.mark_manual(Field::NoteSounds);
    }
    if volumes != data.params.note_volumes {
      data.params.note_volumes = volumes;
      data.mark_manual(Field::NoteVolumes);
    }
  }

  fn sound_path_row(&mut self, data: &mut AppData, paths: &mut SoundPathBuffers, kind: NoteKind, path: &str, audio: &mut AudioEngine) {
    let ui = self;
    let draft = paths.get_mut(kind);
    if draft != path {
      draft.clear();
      draft.push_str(path);
    }
    ui.horizontal(|ui| {
      ui.add_space(8.0);
      ui.label(egui::RichText::new("路径").size(11.5).color(MUTED));
      let response = ui.add_sized([ui.available_width() - 56.0, 20.0], egui::TextEdit::singleline(draft).hint_text("音效文件路径"));
      explain(&response, &TIP_SOUND_PATH);
      let entered = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
      if response.lost_focus() || entered {
        let choice = (!draft.trim().is_empty()).then(|| SoundChoice::File { path: draft.trim().to_owned() });
        data.params.note_sounds.set(kind, choice);
        data.mark_manual(Field::NoteSounds);
        response.surrender_focus();
      }
      if ui.button("试听").on_hover_text("播放该音符类型当前的音效").clicked() {
        let choice = data.params.note_sounds.choice(kind, data.params.sound_style);
        let volume = data.params.hit_volume(kind);
        audio.play_choice(volume, kind, &choice, data.params.sound_style);
      }
    });
    ui.horizontal(|ui| {
      ui.add_space(8.0);
      match (audio.sound_file_error(path), path.is_empty()) {
      (Some(error), _) => ui.hint(format!("⚠ {error}")),
      (None, true) => ui.hint("文件为空，将跟随“音效风格”。"),
      (None, false) => ui.hint("支持 WAV / FLAC / OGG / MP3 / M4A；无法解码时改用“音效风格”。"),
      };
    });
  }

  fn lane_color_editor(&mut self, data: &mut AppData, kind: ColorKind) {
    let ui = self;
    let lanes = data.params.total_lanes().clamp(1, 8);
    let field = kind.field();
    let tip = kind.tip();
    let mut changed = false;
    ui.horizontal(|ui| {
      ui.source_chip(data, field);
      ui.label(egui::RichText::new(tip.title).size(12.0).color(TEXT));
      let mut solid = kind.get(&mut data.appearance).solid.is_some();
      let response = ui.checkbox(&mut solid, "纯色");
      explain(&response, &TIP_LANE_SOLID);
      if response.changed() {
        let current = kind.get(&mut data.appearance).color(0, lanes);
        kind.get(&mut data.appearance).solid = solid.then_some(current);
        changed = true;
      }
      if let Some(color) = kind.get(&mut data.appearance).solid {
        let mut rgb = color_bytes(color);
        let response = ui.color_edit_button_srgb(&mut rgb);
        explain(&response, tip);
        if response.changed() {
          kind.get(&mut data.appearance).solid = Some(color_floats(rgb));
          changed = true;
        }
      }
      if ui.small_button("↺").on_hover_text("恢复自动渐变").clicked() {
        kind.get(&mut data.appearance).clear();
        changed = true;
      }
    });
    let solid = kind.get(&mut data.appearance).solid.is_some();
    ui.add_enabled_ui(!solid, |ui| {
      ui.horizontal_wrapped(|ui| {
        for lane in 0..lanes {
          let color = kind.get(&mut data.appearance).color(lane, lanes);
          let mut rgb = color_bytes(color);
          let response = ui.color_edit_button_srgb(&mut rgb);
          explain(&response, tip);
          if response.changed() {
            kind.get(&mut data.appearance).set_override(lane, color_floats(rgb));
            changed = true;
          }
          if kind.get(&mut data.appearance).is_override(lane) && ui.small_button("↺").on_hover_text(format!("恢复第 {} 列自动颜色", lane + 1)).clicked() {
            kind.get(&mut data.appearance).clear_override(lane);
            changed = true;
          }
        }
      });
    });
    if changed {
      data.mark_manual(field);
    }
  }

  fn note_kind_color_editor(&mut self, data: &mut AppData, kind: NoteKind, label: &str) {
    let ui = self;
    let lanes = data.params.total_lanes().clamp(1, 8);
    let field = kind_field(kind);
    // The lane cap is eight, so the fallback palette fits on the stack.
    let mut fallbacks = [[0.0f32; 3]; 8];
    for (lane, fallback) in fallbacks.iter_mut().take(lanes).enumerate() {
      *fallback = data.appearance.note_color(lane, lanes);
    }
    let mut changed = false;
    ui.horizontal(|ui| {
      ui.source_chip(data, field);
      ui.label(egui::RichText::new(label).size(12.0).color(TEXT));
      let mut solid = data.appearance.note_kind_colors(kind).solid.is_some();
      let response = ui.checkbox(&mut solid, "纯色");
      explain(&response, &TIP_LANE_SOLID);
      if response.changed() {
        let base = data.appearance.note_kind_colors(kind).resolve(0, fallbacks[0]);
        data.appearance.note_kind_colors_mut(kind).solid = solid.then_some(base);
        changed = true;
      }
      if let Some(color) = data.appearance.note_kind_colors(kind).solid {
        let mut rgb = color_bytes(color);
        let response = ui.color_edit_button_srgb(&mut rgb);
        explain(&response, &TIP_NOTE_TYPE_COLOR);
        if response.changed() {
          data.appearance.note_kind_colors_mut(kind).solid = Some(color_floats(rgb));
          changed = true;
        }
      }
      if data.appearance.note_kind_colors(kind).is_auto() {
        ui.label(egui::RichText::new("跟随列颜色").size(10.0).color(MUTED));
      } else if ui.small_button("↺ 跟随列").on_hover_text("清除该类音符的纯色与逐列覆盖").clicked() {
        data.appearance.note_kind_colors_mut(kind).clear();
        changed = true;
      }
    });
    let solid = data.appearance.note_kind_colors(kind).solid.is_some();
    ui.add_enabled_ui(!solid, |ui| {
      ui.horizontal_wrapped(|ui| {
        for (lane, fallback) in fallbacks.iter().take(lanes).enumerate() {
          let color = data.appearance.note_kind_colors(kind).resolve(lane, *fallback);
          let mut rgb = color_bytes(color);
          let response = ui.color_edit_button_srgb(&mut rgb);
          explain(&response, &TIP_NOTE_TYPE_COLOR);
          if response.changed() {
            data.appearance.note_kind_colors_mut(kind).set_override(lane, color_floats(rgb));
            changed = true;
          }
          if data.appearance.note_kind_colors(kind).is_override(lane) && ui.small_button("↺").on_hover_text(format!("恢复第 {} 列的列颜色", lane + 1)).clicked() {
            data.appearance.note_kind_colors_mut(kind).clear_override(lane);
            changed = true;
          }
        }
      });
    });
    if changed {
      data.mark_manual(field);
    }
  }

  fn play_options_ui(&mut self, data: &mut AppData) {
    let ui = self;
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::Autoplay);
      let response = ui.checkbox(&mut data.params.autoplay, "自动演示");
      explain(&response, &TIP_AUTOPLAY);
      manual_on_change(data, Field::Autoplay, &response);
      ui.source_chip(data, Field::LoopSong);
      let response = ui.checkbox(&mut data.params.loop_song, "单曲循环");
      explain(&response, &TIP_LOOP_SONG);
      manual_on_change(data, Field::LoopSong, &response);
      ui.source_chip(data, Field::BackgroundPause);
      let response = ui.checkbox(&mut data.params.background_pause, "后台暂停");
      explain(&response, &TIP_BACKGROUND_PAUSE);
      manual_on_change(data, Field::BackgroundPause, &response);
      ui.source_chip(data, Field::BackgroundHitSounds);
      let response = ui.checkbox(&mut data.params.background_hit_sounds, "后台打击音效");
      explain(&response, &TIP_BACKGROUND_HIT_SOUNDS);
      manual_on_change(data, Field::BackgroundHitSounds, &response);
    });
    ui.horizontal_wrapped(|ui| {
      ui.source_chip(data, Field::RestartThreshold);
      ui.label_tip("失误重开", &TIP_RESTART_THRESHOLD);
      for (threshold, label) in RestartThreshold::OPTIONS {
        let response = ui.selectable_value(&mut data.params.restart_threshold, threshold, label);
        let tip = Tip { title: "失误重开", detail: threshold.description(), default: "关闭" };
        explain(&response, &tip);
        manual_on_change(data, Field::RestartThreshold, &response);
      }
    });
  }
}

/// A 0–200% feedback volume slider; `0` is shown as off.
fn sound_volume_slider(volume: &mut f32) -> egui::Slider<'_> { egui::Slider::new(volume, 0.0..=2.0).custom_formatter(format_volume_percent).custom_parser(parse_volume_percent) }

/// Names the note-distribution position while keeping the numeric value visible.
fn format_note_distribution(value: f64, _: RangeInclusive<usize>) -> String {
  let side = if value < 0.34 {
    "偏经过"
  } else if value < 0.67 {
    "均衡"
  } else {
    "偏长按"
  };
  format!("{side} {value:.2}")
}

fn format_volume_percent(value: f64, _: RangeInclusive<usize>) -> String { if value <= 0.0 { "关".to_owned() } else { format!("{:.0}%", value * 100.0) } }

fn parse_volume_percent(text: &str) -> Option<f64> {
  let text = text.trim();
  if text == "关" || text.eq_ignore_ascii_case("off") {
    return Some(0.0);
  }
  text.trim_end_matches('%').parse::<f64>().ok().map(|percent| (percent / 100.0).clamp(0.0, 2.0))
}
