use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::style::*;
use super::tips::*;
use crate::app::{AppData, FpsCounter, FpsLimit, PreviewPanel, SettingsPanel};
use crate::input::KeyMode;
use crate::tuning::Field;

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

pub fn settings_ui(
  mut contexts: EguiContexts, mut data: ResMut<AppData>, mut settings: ResMut<SettingsPanel>, preview: Res<PreviewPanel>, windows: Query<&Window, With<PrimaryWindow>>, fps: Option<Res<FpsCounter>>, config: Option<Res<crate::app::ConfigSync>>,
) {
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
  let mut close = false;
  let mut reset_requested = false;
  let mut first = true;

  egui::Window::new("beatforge-detail").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(760.0, 650.0)).frame(panel_frame(&data.appearance)).show(
    ctx,
    |ui| {
      ui.set_min_height(650.0);
      ui.horizontal(|ui| {
        ui.label(egui::RichText::new("选项").size(22.0).strong().color(ACCENT));
        ui.label(egui::RichText::new("ⓘ").size(13.0).color(MUTED))
          .on_hover_text("每个选项旁的小标签显示它的继承来源（默认设置 / 默认谱面 / 谱面设置 / 手动设置）；点击标签即可切换。分析、外观、音符列与命中反馈已移到“外观与预览”，谱面设置与游玩历史已移到“谱面信息”。");
        if from_pause {
          ui.label(egui::RichText::new("暂停中 · 倍速不可用").size(11.0).color(MUTED));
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
        let result = detailed_ui(ui, &mut data, fps.as_deref(), config.as_deref().and_then(|sync| sync.error.as_deref()), from_pause, &mut first);
        close |= result.close;
        reset_requested |= result.reset;
      });
    },
  );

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
      ui.label("这会恢复分析、外观、玩法、判定、音符列与键位关联的全部默认值。");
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

  if !modal_was_open && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
    close_settings(&mut data, &mut settings);
  }
}

fn detailed_ui(ui: &mut egui::Ui, data: &mut AppData, fps: Option<&FpsCounter>, config_error: Option<&str>, from_pause: bool, first: &mut bool) -> DetailedResult {
  let mut dirty = false;
  let mut close = false;
  let mut reset = false;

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
  ui.add_space(4.0);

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
