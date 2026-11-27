//! egui menus, detailed settings, pause overlay and results.

mod preview;

use std::fmt::Write as _;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
pub use preview::preview_ui;

use crate::app::{AppData, Appearance, FilePicker, FpsCounter, FpsLimit, PreviewPanel, RESULT_LOOP_DELAY, RecentPanel, Screen, ScreenInfo, SettingsPanel, TextContrast};
use crate::audio::AudioEngine;
use crate::chart::Chart;
use crate::config::{BandGain, BandGate, RestartThreshold};
use crate::difficulty;
use crate::game::{Gameplay, begin_resume};
use crate::input::KeyMode;
use crate::song::PlayRecord;
use crate::tuning::{Field, Origin};

const ACCENT: egui::Color32 = egui::Color32::from_rgb(113, 214, 255);
const GOLD: egui::Color32 = egui::Color32::from_rgb(255, 209, 128);
const MUTED: egui::Color32 = egui::Color32::from_rgb(137, 145, 171);
const TEXT: egui::Color32 = egui::Color32::from_rgb(232, 234, 245);
const DANGER: egui::Color32 = egui::Color32::from_rgb(255, 110, 122);

pub fn setup_egui_style(mut contexts: EguiContexts, mut done: Local<bool>) {
  if *done {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  let mut fonts = egui::FontDefinitions::default();
  fonts.font_data.insert("noto-cjk".into(), egui::FontData::from_static(include_bytes!("../assets/fonts/NotoSansCJKsc-Regular.otf")).into());
  fonts.font_data.insert("noto-symbols".into(), egui::FontData::from_static(include_bytes!("../assets/fonts/NotoSansSymbols2-Regular.ttf")).into());
  let proportional = fonts.families.entry(egui::FontFamily::Proportional).or_default();
  proportional.insert(0, "noto-symbols".into());
  proportional.insert(0, "noto-cjk".into());
  let monospace = fonts.families.entry(egui::FontFamily::Monospace).or_default();
  monospace.push("noto-cjk".into());
  monospace.push("noto-symbols".into());
  ctx.set_fonts(fonts);

  ctx.set_theme(egui::ThemePreference::Dark);
  let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
  style.visuals.dark_mode = true;
  style.visuals.panel_fill = egui::Color32::TRANSPARENT;
  // The custom windows draw their own frames; a visible window fill here keeps
  // tooltips and other popups readable.
  style.visuals.window_fill = egui::Color32::from_rgba_unmultiplied(8, 12, 20, 244);
  style.visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 50));
  style.visuals.extreme_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
  style.visuals.faint_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 12);
  style.visuals.code_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
  style.visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 14);
  style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 76);
  style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 96);
  style.visuals.widgets.active.bg_fill = egui::Color32::from_rgba_unmultiplied(235, 245, 255, 112);
  style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 58));
  style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 44));
  style.visuals.window_shadow = egui::epaint::Shadow::NONE;
  style.visuals.popup_shadow = egui::epaint::Shadow::NONE;
  style.visuals.override_text_color = Some(TEXT);
  style.visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(113, 214, 255, 150);
  style.visuals.hyperlink_color = ACCENT;
  style.spacing.item_spacing = egui::vec2(8.0, 7.0);
  style.spacing.button_padding = egui::vec2(12.0, 7.0);
  style.spacing.slider_width = 220.0;
  style.spacing.tooltip_width = 300.0;
  ctx.set_style_of(egui::Theme::Dark, style.clone());
  ctx.set_style_of(egui::Theme::Light, style);
  *done = true;
}

fn tint_color(tint: [f32; 3], alpha: f32) -> egui::Color32 { egui::Color32::from_rgba_unmultiplied((tint[0].clamp(0.0, 1.0) * 255.0) as u8, (tint[1].clamp(0.0, 1.0) * 255.0) as u8, (tint[2].clamp(0.0, 1.0) * 255.0) as u8, (alpha.clamp(0.0, 1.0) * 255.0) as u8) }

/// Composites black under `color`, so the selected text-contrast mode also
/// darkens the menu and settings panels behind their labels.
fn overlay_black(color: egui::Color32, alpha: f32) -> egui::Color32 {
  let alpha = alpha.clamp(0.0, 1.0);
  if alpha <= f32::EPSILON {
    return color;
  }
  let base = color.a() as f32 / 255.0;
  let out = alpha + base * (1.0 - alpha);
  if out <= f32::EPSILON {
    return egui::Color32::TRANSPARENT;
  }
  let scale = base * (1.0 - alpha) / out;
  egui::Color32::from_rgba_unmultiplied((color.r() as f32 * scale) as u8, (color.g() as f32 * scale) as u8, (color.b() as f32 * scale) as u8, (out * 255.0) as u8)
}

fn contrast_floor(appearance: &Appearance) -> f32 {
  match appearance.text_contrast {
  TextContrast::None => 0.0,
  TextContrast::Shadow => appearance.text_background_alpha * 0.5,
  TextContrast::Background => appearance.text_background_alpha,
  }
}

fn panel_frame(appearance: &Appearance) -> egui::Frame {
  let fill = overlay_black(tint_color(appearance.tint, appearance.panel_alpha), contrast_floor(appearance));
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(22)).corner_radius(18).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.28)))
}

fn card(appearance: &Appearance) -> egui::Frame {
  let fill = overlay_black(tint_color(appearance.tint, appearance.panel_alpha * 0.55), contrast_floor(appearance) * 0.8);
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(12)).corner_radius(10).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.16)))
}

/// Opaque frame for modals that cover another egui screen. The normal panel
/// frame is intentionally translucent, which would let the menu text show
/// through the past-charts list.
fn modal_frame(appearance: &Appearance) -> egui::Frame {
  let tint = appearance.tint;
  let fill = egui::Color32::from_rgb((8.0 + tint[0].clamp(0.0, 1.0) * 14.0) as u8, (12.0 + tint[1].clamp(0.0, 1.0) * 18.0) as u8, (20.0 + tint[2].clamp(0.0, 1.0) * 22.0) as u8);
  egui::Frame::new().fill(fill).inner_margin(egui::Margin::same(22)).corner_radius(18).stroke(egui::Stroke::new(1.0, tint_color(appearance.tint, 0.28)))
}

fn apply_contrast_style(ctx: &egui::Context, appearance: &Appearance) {
  let color = match appearance.text_contrast {
  TextContrast::None => TEXT,
  TextContrast::Shadow | TextContrast::Background => egui::Color32::from_rgb(246, 248, 255),
  };
  ctx.style_mut_of(egui::Theme::Dark, |style| style.visuals.override_text_color = Some(color));
}

fn heading(ui: &mut egui::Ui, text: impl Into<String>) {
  ui.label(egui::RichText::new(text).size(13.0).strong().color(egui::Color32::from_rgb(174, 184, 212)));
  ui.add_space(2.0);
}

fn hint(ui: &mut egui::Ui, text: impl Into<String>) { ui.label(egui::RichText::new(text).size(11.5).color(MUTED)); }

/// One-line label that elides anything past `max_width`, keeping very long
/// titles and paths from widening fixed-size panels. The full text is shown on
/// hover.
fn clipped_label(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>, rich: egui::RichText, max_width: f32) -> egui::Response {
  let width = max_width.min(ui.available_width()).max(1.0);
  let layout = egui::Layout::left_to_right(egui::Align::Center);
  let response = ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), layout, |ui| ui.add(egui::Label::new(rich).truncate())).inner;
  response.on_hover_text(text)
}

fn open_recent_panel(panel: &mut RecentPanel, data: &AppData) {
  panel.open = true;
  panel.error = None;
  panel.selected = (!data.recent.is_empty()).then_some(0);
  panel.path_input = data.recent.first().map_or_else(String::new, |entry| entry.path.clone());
}

fn section_separator(ui: &mut egui::Ui) {
  ui.add_space(4.0);
  let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
  ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(200, 220, 250, 120)));
  ui.add_space(3.0);
}

/// Starts a settings section. A separator is drawn before every heading except
/// the very first one.
fn section(ui: &mut egui::Ui, text: &str, first: &mut bool) {
  if *first {
    *first = false;
  } else {
    section_separator(ui);
  }
  heading(ui, text);
}

struct Tip {
  title: &'static str,
  detail: &'static str,
  default: &'static str,
}

impl Tip {
  const fn new(title: &'static str, detail: &'static str, default: &'static str) -> Self { Self { title, detail, default } }
}

/// Shows an option description when the widget is hovered or focused with Tab.
fn explain(response: &egui::Response, tip: &Tip) {
  if !response.hovered() && !response.has_focus() {
    return;
  }
  egui::Tooltip::for_widget(response).show(|ui| {
    ui.set_max_width(320.0);
    ui.label(egui::RichText::new(tip.title).strong().color(ACCENT));
    ui.label(egui::RichText::new(tip.detail).size(12.0).color(TEXT));
    ui.label(egui::RichText::new(format!("默认：{}", tip.default)).size(11.0).color(MUTED));
  });
}

fn label_tip(ui: &mut egui::Ui, text: &str, tip: &Tip) -> egui::Response {
  let response = ui.label(text);
  explain(&response, tip);
  response
}

fn origin_color(origin: Origin) -> egui::Color32 {
  match origin {
  Origin::Default => MUTED,
  Origin::DefaultChart => ACCENT,
  Origin::Chart => GOLD,
  Origin::Manual => TEXT,
  }
}

/// Small chip showing where an option is inherited from. Clicking it lists the
/// four layers and applies the selected layer's value.
fn source_chip(ui: &mut egui::Ui, data: &mut AppData, field: Field) -> bool {
  let current = data.origin(field);
  let label = egui::RichText::new(current.short()).size(9.5).color(origin_color(current));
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

/// Marks an edited control as a manual override.
fn manual_on_change(data: &mut AppData, field: Field, response: &egui::Response) {
  if response.changed() {
    data.mark_manual(field);
  }
}

const TIP_DIFFICULTY: Tip = Tip::new("难度", "拖动难度会按预设重新生成整套分析参数；仍可逐项手动覆盖。", "5");
const TIP_CHANNELS: Tip = Tip::new("声道合并", "把源声道按轮询合并成 1–8 个分析声道；立体声可保持左右分离。", "2");
const TIP_LANES: Tip = Tip::new("每声道列数", "每个分析声道生成的列数；总列数上限为 8。", "2");
const TIP_GAIN_BANDS: Tip = Tip::new("倍率频段", "该频段的频谱通量按倍率计入谱面强度，可叠加多段。", "25–120 / 120–500 / 500–2k / 2k–12k Hz");
const TIP_GATE_BANDS: Tip = Tip::new("阈值频段", "只有该频段平均能量超过阈值才放行起音，用来压制持续噪声。", "4 个频段，阈值 0.52–0.62");
const TIP_TINT: Tip = Tip::new("界面颜色", "面板、卡片与按键提示使用的整体色调。", "#B8D6FF");
const TIP_PANEL_ALPHA: Tip = Tip::new("面板不透明度", "开始、设置、暂停与结算面板的填充程度；100% 时完全不透明。", "50%");
const TIP_LANE_ALPHA: Tip = Tip::new("音符列不透明度", "游玩时每列背景的填充程度；100% 时完全不透明。", "16%");
const TIP_BACKDROP: Tip = Tip::new("底色叠加", "在背景图或视频之上铺一层对应色调的暗色；100% 时完全不透明。提高它可以压暗视频背景。", "0%");
const TIP_TEXT_CONTRAST: Tip = Tip::new("文字对比度", "无 / 阴影 / 背景；同时作用于开始界面、设置界面与游玩 HUD。阴影与背景会加深面板底板，游玩 HUD 的阴影不占空间。", "阴影");
const TIP_TEXT_BG_ALPHA: Tip = Tip::new("文字底色强度", "“背景”对比度模式下文字底板的浓度，也决定菜单面板的加深程度。", "0.38");
const TIP_BACKGROUND_PATH: Tip = Tip::new("背景", "图片、GIF 或视频的路径。任意分辨率都会按原始比例适配；默认是内置背景图；清空后窗口完全透明。输入框失去焦点后立即生效。", "assets/backgrounds/default.jpg");
const TIP_BACKGROUND_FIT: Tip = Tip::new("画面适配", "铺满会放大并裁剪画面以填满窗口；完整显示会保留整个画面，多余区域使用黑边。", "铺满");
const TIP_VIDEO_RESOLUTION: Tip = Tip::new("最大解码分辨率", "背景图、动图和视频都按此上限等比解码。屏幕大小跟随当前显示器，原始分辨率最清晰但更占内存与解码时间。", "屏幕大小");
const TIP_RATE: Tip = Tip::new("倍速", "音频、谱面时钟与视频共用的播放倍率，0.5×–2.0×；保持音调不变。暂停中无法改变。", "1.00");
const TIP_LENIENCY_MULT: Tip = Tip::new("宽容度倍率", "对完美 / 良好 / 偏移三种判定窗口统一缩放。", "1.00");
const TIP_NOTE_SPEED_MULT: Tip = Tip::new("音符流速倍率", "只改变视觉下落速度，不改变判定时间。", "1.00");
const TIP_NOTE_SIZE: Tip = Tip::new("音符大小倍率", "统一缩放全部音符贴图与长按圆柱。", "1.00");
const TIP_MEDIA: Tip = Tip::new("媒体", "拖入音频或视频文件，或浏览选择；内置演示会合成一段可玩的示例曲目。", "内置演示");
const TIP_RECENT: Tip = Tip::new("过去谱面", "列出最近打开过的曲目及其谱面记录，可切换回之前的曲目。载入时使用记录中的文件路径，路径可以手动修改；文件不存在时会报错且不改变当前曲目，文件内容变化时会新增一条记录。", "空");
const TIP_NOTES: Tip = Tip::new("音符类型", "经过 = 按住或刚按过即可，无需专门按下 · 打击 = 按下 · 长按 = 按住到尾。", "—");
const TIP_HIT_OFFSET: Tip = Tip::new("命中偏移", "只平移判定时刻，不移动音符；正值判定更晚，适合声音比画面慢。结算的平均偏移可用来校准这个值。", "0 ms");
const TIP_VOLUME: Tip = Tip::new("音量", "歌曲整体音量倍率；0 为静音，2.0 为两倍。修改会立即应用到当前歌曲，也决定命中音效音量。", "1.00");
const TIP_AUTO_VOLUME: Tip = Tip::new("音量均衡", "按整轨短时响度的中位数归一整体响度，并按峰值留出余量，避免不同曲目音量差异过大。修改会立即应用到当前歌曲。", "开");
const TIP_EFFECT: Tip = Tip::new("命中特效", "命中时在判定线播放的闪光样式。", "光晕");
const TIP_HIT_SOUND: Tip = Tip::new("命中音效", "命中时播放短促点击音。", "开");
const TIP_SHOW_FPS: Tip = Tip::new("显示 FPS", "在游玩界面右下角显示实时帧率。", "关");
const TIP_DISABLE_VIDEO: Tip = Tip::new("禁用视频", "视频只作为背景；关闭后仍会从视频音轨生成谱面。下次开始游玩时生效。", "关");
const TIP_AUTOPLAY: Tip = Tip::new("自动演示", "全部音符自动判定为完美，用来预览谱面；演示的成绩不记入游玩历史，也不参与最佳成绩。", "关");
const TIP_LOOP_SONG: Tip = Tip::new("单曲循环", "一曲结束后自动重开同一首曲目。结算界面会停留几秒，可在结算界面或设置中随时关闭；窗口在后台时也会继续计时并自动重开。", "关");
const TIP_RESTART_THRESHOLD: Tip = Tip::new("失误重开", "出现低于所选等级的判定时立即从曲目开头重开，本次游玩不记入历史。完美 = 出现良好及以下就重开；良好 = 出现偏移或错过就重开；偏移 = 出现错过就重开。", "关闭");
const TIP_BACKGROUND_PAUSE: Tip = Tip::new("后台暂停", "窗口失去焦点、被遮挡或最小化时自动暂停歌曲。关闭后切到后台仍会继续游戏；无论此选项如何，后台都不会渲染画面。", "关");
const TIP_FADE_INFO: Tip = Tip::new("开始后淡出信息", "歌曲开始 4 秒后淡出曲目与按键提示；关闭后它们会一直保持不透明。", "开");
const TIP_KEY_LABELS: Tip = Tip::new("显示按键提示", "在判定线下方显示每列绑定的按键。", "开");
const TIP_TOP_INFO: Tip = Tip::new("显示右上角信息", "在右上角显示曲名、难度与按键。", "开");
const TIP_HIT_NAMES: Tip = Tip::new("显示命中名称", "命中时在判定线右侧显示“完美 / 良好 / 偏移 / 错过”。", "开");
const TIP_NOTE_TYPE_COLOR: Tip = Tip::new("音符类型颜色", "为经过、打击或长按设置颜色：可跟随各列的音符颜色、统一为一种纯色，或按列逐列覆盖。", "跟随列颜色");
const TIP_LANE_STYLE: Tip = Tip::new("背景样式", "音符列背景使用实心柱形或细线形。", "柱形");
const TIP_LANE_BG_COLOR: Tip = Tip::new("背景颜色", "音符列底色的来源；每列可单独设置，也可勾选“纯色”让所有列共用一种颜色。", "自动渐变");
const TIP_LANE_NOTE_COLOR: Tip = Tip::new("音符颜色", "该列音符的基础颜色；类型颜色设为“跟随列颜色”时使用。每列可单独设置，也可设为纯色。", "自动渐变");
const TIP_LANE_KEY_COLOR: Tip = Tip::new("按键提示颜色", "判定线下方的键位提示颜色；每列可单独设置，也可设为纯色。", "自动渐变");
const TIP_LANE_SOLID: Tip = Tip::new("纯色", "勾选后该类别不再使用逐列渐变或逐列颜色，所有列共用右侧选中的一种颜色。", "关");
const TIP_LANE_KEY: Tip = Tip::new("关联键位", "点击后按下一个键，即可把它绑定到该列；Esc 取消。", "F / J | D / F / J / K …");
const TIP_FPS_LIMIT: Tip = Tip::new("帧率上限", "垂直同步、不限制或 30–240 FPS 上限。", "垂直同步");
const TIP_RESET: Tip = Tip::new("重置所有选项", "恢复分析、外观、判定、音符列与键位关联的全部默认值；会再确认一次。谱面设置与游玩历史不会删除。", "—");
const TIP_CHART_NAME: Tip = Tip::new("谱面名称", "保存谱面设置时使用的名称；覆盖当前设置时沿用已选名称。", "歌曲名");
const TIP_CHART_LIST: Tip = Tip::new("谱面设置", "保存当前的分析（难度、声道、频段）与音符列（样式、列颜色、音符类型颜色、键位）配置；默认谱面不会写入列表，列表为空即表示只使用默认谱面。谱面设置未包含的选项切换到该来源时会回退到默认谱面。暂停中无法载入会改变谱面的设置。", "默认谱面");
const TIP_HISTORY: Tip = Tip::new("游玩历史", "每次结算都会记录在这里，按时间倒序显示等级、分数、准确率与判定分布；自动演示不计入。", "空");
const TIP_CONTINUE: Tip = Tip::new("继续", "继续后会先倒计时 3 秒，期间时钟与音频保持暂停。", "—");
const TIP_START: Tip = Tip::new("开始游玩", "载入当前谱面并开始游戏；游戏中按 Esc 暂停。", "—");

/// Gameplay-wide options shared by the main menu, detailed settings and the
/// appearance page: single-song loop, automatic restart threshold and the
/// background pause switch.
fn play_options_ui(ui: &mut egui::Ui, data: &mut AppData) {
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::LoopSong);
    let response = ui.checkbox(&mut data.params.loop_song, "单曲循环");
    explain(&response, &TIP_LOOP_SONG);
    manual_on_change(data, Field::LoopSong, &response);
    source_chip(ui, data, Field::BackgroundPause);
    let response = ui.checkbox(&mut data.params.background_pause, "后台暂停");
    explain(&response, &TIP_BACKGROUND_PAUSE);
    manual_on_change(data, Field::BackgroundPause, &response);
  });
  ui.horizontal_wrapped(|ui| {
    source_chip(ui, data, Field::RestartThreshold);
    label_tip(ui, "失误重开", &TIP_RESTART_THRESHOLD);
    for (threshold, label) in RestartThreshold::OPTIONS {
      let response = ui.selectable_value(&mut data.params.restart_threshold, threshold, label);
      let tip = Tip { title: "失误重开", detail: threshold.description(), default: "关闭" };
      explain(&response, &tip);
      manual_on_change(data, Field::RestartThreshold, &response);
    }
  });
  hint(ui, "失误重开会立即从曲目开头重来，本次游玩不会写入历史。");
}

fn menu_zoom(ctx: &egui::Context, windows: &Query<&Window, With<PrimaryWindow>>) {
  let Some(window) = windows.iter().next() else { return };
  let scale = (window.width() / 1000.0).min(window.height() / 740.0).clamp(0.55, 1.6);
  if (ctx.zoom_factor() - scale).abs() > 0.01 {
    ctx.set_zoom_factor(scale);
  }
}

fn reset_zoom(ctx: &egui::Context) {
  if (ctx.zoom_factor() - 1.0).abs() > 0.001 {
    ctx.set_zoom_factor(1.0);
  }
}

/// Darkens the frozen gameplay behind the pause / pause-settings overlay so it
/// is obvious that the song is not running.
fn pause_backdrop(ctx: &egui::Context) {
  egui::Area::new(egui::Id::new("pause-backdrop")).order(egui::Order::Background).fixed_pos(egui::Pos2::ZERO).interactable(false).show(ctx, |ui| {
    let rect = ctx.content_rect();
    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
  });
}

/// A key captured for a lane binding must not also activate the focused egui
/// widget (Space / Enter on the binding button, for example).
fn consume_key_events(ctx: &egui::Context) { ctx.input_mut(|input| input.events.retain(|event| !matches!(event, egui::Event::Key { .. }))); }

fn close_settings(data: &mut AppData, settings: &mut SettingsPanel) {
  settings.open = false;
  settings.confirm_reset = false;
  if !settings.from_pause && data.dirty {
    data.regenerate();
  }
}

/// Opens the dedicated appearance / preview page. The page is driven by the
/// real gameplay scene, so opening it from the menu starts a preview run.
fn open_preview(preview: &mut PreviewPanel, from_pause: bool) {
  preview.open = true;
  preview.from_pause = from_pause;
  preview.listening = None;
  preview.compact = false;
  preview.auto_test = false;
}

pub fn menu_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, picker: Res<FilePicker>, mut next: ResMut<NextState<Screen>>, mut settings: ResMut<SettingsPanel>, mut preview: ResMut<PreviewPanel>, mut recent: ResMut<RecentPanel>, windows: Query<&Window, With<PrimaryWindow>>, config: Option<Res<crate::app::ConfigSync>>) {
  if settings.open || preview.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  menu_zoom(ctx, &windows);
  apply_contrast_style(ctx, &data.appearance);
  let data = &mut *data;
  let mut regenerate = false;

  egui::Window::new("beatforge-menu").title_bar(false).resizable(false).collapsible(false).movable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(980.0, 724.0)).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
    ui.spacing_mut().item_spacing.y = 5.0;
    ui.horizontal(|ui| {
      ui.vertical(|ui| {
        ui.label(egui::RichText::new("BEATFORGE").size(27.0).strong().color(ACCENT));
        hint(ui, "把声音变成可以玩的谱面");
      });
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(egui::RichText::new("v0.1  ·  Bevy 0.20").size(11.0).color(MUTED));
      });
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);

    ui.columns(2, |columns| {
      let (left_slice, right_slice) = columns.split_at_mut(1);
      let left = &mut left_slice[0];
      let right = &mut right_slice[0];

      heading(left, "难度");
      let mut level = data.params.difficulty;
      let level_label = difficulty::label(level);
      let slider = left.add(egui::Slider::new(&mut level, 1..=10).show_value(false).text(level_label));
      explain(&slider, &TIP_DIFFICULTY);
      if slider.changed() {
        data.set_difficulty(level);
        data.regenerate();
      }
      left.horizontal(|ui| {
        ui.label(egui::RichText::new(difficulty::label(level)).size(16.0).strong().color(GOLD));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
          ui.label(egui::RichText::new(format!("{} 列 × {} 声道", data.params.total_lanes(), data.params.merge_channels)).size(11.0).color(MUTED));
        });
      });
      left.add_space(6.0);

      heading(left, "媒体");
      card(&data.appearance).show(left, |ui| {
        if let Some(media) = &data.media {
          clipped_label(ui, &media.info.title, egui::RichText::new(&media.info.title).size(15.0).strong().color(TEXT), ui.available_width());
          let mut meta = String::new();
          format_time_into(media.duration(), &mut meta);
          let _ = write!(meta, "  ·  {}", format_channels(media.info.audio_channels));
          if media.info.has_video {
            let _ = write!(meta, "  ·  视频 {}×{}", media.info.width, media.info.height);
          }
          hint(ui, &meta);
        }
        ui.add_space(4.0);
        if data.is_loading() {
          ui.add(egui::ProgressBar::new(data.progress).desired_width(ui.available_width()).show_percentage());
          hint(ui, &data.status);
        } else {
          ui.horizontal(|ui| {
            let browse = ui.button("浏览文件…");
            explain(&browse, &TIP_MEDIA);
            if browse.clicked() {
              picker.open();
            }
            let demo = ui.button("内置演示");
            explain(&demo, &TIP_MEDIA);
            if demo.clicked() {
              data.begin_demo();
            }
            let recent_button = ui.button("过去谱面…");
            explain(&recent_button, &TIP_RECENT);
            if recent_button.clicked() {
              open_recent_panel(&mut recent, data);
            }
          });
        }
        if let Some(error) = &data.error {
          ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
        }
        if let Some(notice) = &data.recent_notice {
          ui.label(egui::RichText::new(notice).size(11.5).color(GOLD));
        }
      });
      left.add_space(6.0);

      heading(left, "手动调整");
      card(&data.appearance).show(left, |ui| {
        let response = ui.add(egui::Slider::new(&mut data.params.rate, 0.5..=2.0).text("倍速").fixed_decimals(2));
        explain(&response, &TIP_RATE);
        manual_on_change(data, Field::Rate, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.leniency_mult, 0.5..=2.0).text("宽容度倍率").fixed_decimals(2));
        explain(&response, &TIP_LENIENCY_MULT);
        manual_on_change(data, Field::LeniencyMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.note_speed_mult, 0.5..=2.0).text("音符流速倍率").fixed_decimals(2));
        explain(&response, &TIP_NOTE_SPEED_MULT);
        manual_on_change(data, Field::NoteSpeedMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.note_size_mult, 0.5..=2.0).text("音符大小倍率").fixed_decimals(2));
        explain(&response, &TIP_NOTE_SIZE);
        manual_on_change(data, Field::NoteSizeMult, &response);
        let response = ui.add(egui::Slider::new(&mut data.params.hit_offset_ms, -200.0..=200.0).text("命中偏移").suffix(" ms").fixed_decimals(0));
        explain(&response, &TIP_HIT_OFFSET);
        manual_on_change(data, Field::HitOffset, &response);
        let windows = data.params.windows();
        hint(ui, &format!("判定 ±{:.0} / {:.0} / {:.0} ms   流速 {:.0} px/s", windows.perfect * 1000.0, windows.good * 1000.0, windows.normal * 1000.0, data.params.effective_note_speed()));
      });
      left.add_space(4.0);

      let can_preview = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
      left.horizontal(|ui| {
        let width = ((ui.available_width() - 8.0) * 0.5).max(80.0);
        if ui.add_sized([width, 28.0], egui::Button::new(egui::RichText::new("详细设置…").size(12.5))).clicked() {
          settings.open = true;
          settings.from_pause = false;
          settings.confirm_reset = false;
        }
        let preview_button = egui::Button::new(egui::RichText::new("外观与预览…").size(12.5).strong().color(ACCENT));
        let response = ui.add_enabled(can_preview, preview_button).on_hover_text(if can_preview { "用当前曲目自动演示，实际游戏渲染；修改立即生效且不记录成绩。" } else { "载入音乐后即可预览" });
        if response.clicked() {
          open_preview(&mut preview, false);
          data.ensure_chart();
          next.set(Screen::Game);
        }
      });
      left.add_space(4.0);

      right.vertical(|ui| {
        heading(ui, "预览");
        card(&data.appearance).show(ui, |ui| {
          waveform(ui, data);
          ui.add_space(6.0);
          if let Some(media) = &data.media {
            ui.horizontal(|ui| {
              let width = (ui.available_width() - 62.0).max(80.0);
              clipped_label(ui, &media.info.title, egui::RichText::new(&media.info.title).size(14.0).strong(), width);
              ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut time = String::new();
                format_time_into(media.duration(), &mut time);
                ui.label(egui::RichText::new(time).size(11.0).color(MUTED));
              });
            });
          }
          ui.add_space(4.0);
          ui.horizontal(|ui| {
            let response = ui.add(egui::Slider::new(&mut data.params.volume, 0.0..=2.0).text("音量").fixed_decimals(2));
            explain(&response, &TIP_VOLUME);
            manual_on_change(data, Field::Volume, &response);
            let balance = data.media.as_ref().map_or(1.0, |media| media.balance_gain);
            let label = if data.params.auto_volume { format!("音量均衡 ×{balance:.2}") } else { "音量均衡".to_owned() };
            let response = ui.checkbox(&mut data.params.auto_volume, label);
            explain(&response, &TIP_AUTO_VOLUME);
            manual_on_change(data, Field::AutoVolume, &response);
          });
          ui.horizontal_wrapped(|ui| {
            let response = ui.checkbox(&mut data.params.autoplay, "自动演示");
            explain(&response, &TIP_AUTOPLAY);
            manual_on_change(data, Field::Autoplay, &response);
            let response = ui.checkbox(&mut data.params.loop_song, "单曲循环");
            explain(&response, &TIP_LOOP_SONG);
            manual_on_change(data, Field::LoopSong, &response);
            let response = ui.checkbox(&mut data.params.background_pause, "后台暂停");
            explain(&response, &TIP_BACKGROUND_PAUSE);
            manual_on_change(data, Field::BackgroundPause, &response);
          });
          hint(ui, "失误重开在“详细设置 → 玩法”中调整；以上选项会随设置保存。");
        });
        ui.add_space(6.0);
        heading(ui, "谱面");
        card(&data.appearance).show(ui, |ui| {
          if let Some(chart) = &data.chart {
            density(ui, chart);
            ui.add_space(6.0);
            let (pass, hit, hold) = chart.counts();
            ui.add_space(4.0);
            let mut line = String::new();
            let _ = write!(line, "{} 声道 × {} 列 · BPM {:.1}", chart.channels, chart.lanes_per_channel, chart.bpm);
            hint(ui, &line);
            line.clear();
            line.push_str("按键 ");
            data.appearance.write_lane_labels(chart.lane_count.min(8), "  ", &mut line);
            hint(ui, &line);
            let mut value = String::new();
            let stats = ui.horizontal_wrapped(|ui| {
              value.clear();
              let _ = write!(value, "{}", chart.notes.len());
              stat(ui, "音符", &value);
              value.clear();
              let _ = write!(value, "{:.1}", chart.nps());
              stat(ui, "NPS", &value);
              value.clear();
              let _ = write!(value, "{pass}");
              stat(ui, "经过", &value);
              value.clear();
              let _ = write!(value, "{hit}");
              stat(ui, "打击", &value);
              value.clear();
              let _ = write!(value, "{hold}");
              stat(ui, "长按", &value);
            });
            explain(&stats.response, &TIP_NOTES);
          }
        });
        ui.add_space(6.0);
        let can_start = data.media.is_some() && data.chart.as_ref().is_some_and(|chart| !chart.notes.is_empty()) && !data.is_loading();
        let button = egui::Button::new(egui::RichText::new("开始游玩").size(18.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(if can_start { ACCENT } else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18) }).min_size(egui::vec2(ui.available_width(), 46.0));
        let start = ui.add_enabled(can_start, button);
        explain(&start, &TIP_START);
        if start.clicked() {
          settings.open = false;
          data.ensure_chart();
          next.set(Screen::Game);
        }
        if data.dirty {
          hint(ui, "参数已修改，开始时会重新生成谱面。");
        }
      });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(|ui| {
      let width = (ui.available_width() - 150.0).max(120.0);
      clipped_label(ui, &data.status, egui::RichText::new(&data.status).size(11.5).color(MUTED), width);
      if let Some(error) = config.as_deref().and_then(|sync| sync.error.as_deref()) {
        ui.label(egui::RichText::new(error).size(11.0).color(DANGER));
      }
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if data.dirty && ui.small_button("重新生成谱面").clicked() {
          regenerate = true;
        }
      });
    });
  });
  if regenerate {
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

  hint(ui, "外观、背景、音符列、音符与命中反馈已移到“外观与预览”。");
  ui.add_space(4.0);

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
    hint(ui, &format!("实际 {} 列，每声道 {} 列（总上限 8）", data.params.total_lanes(), data.params.effective_lanes_per_channel()));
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
      hint(ui, &format!("仅显示最近 8 次，共 {} 次。", data.song.history.len()));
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
    hint(ui, &format!("当前 {:.0} FPS", fps.smoothed));
  }

  hint(ui, &format!("配置文件：{}", crate::config::config_path().display()));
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

fn stat(ui: &mut egui::Ui, label: &str, value: &str) {
  ui.vertical(|ui| {
    ui.set_width(54.0);
    ui.vertical_centered(|ui| {
      ui.label(egui::RichText::new(value).size(18.0).strong().color(TEXT));
      ui.label(egui::RichText::new(label).size(10.0).color(MUTED));
    });
  });
}

fn waveform(ui: &mut egui::Ui, data: &AppData) {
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

fn density(ui: &mut egui::Ui, chart: &Chart) {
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

fn format_time_into(seconds: f32, out: &mut String) {
  let seconds = seconds.max(0.0) as u32;
  out.clear();
  let _ = write!(out, "{}:{:02}", seconds / 60, seconds % 60);
}

fn format_channels(channels: usize) -> &'static str {
  match channels {
  1 => "单声道",
  2 => "立体声",
  6 => "5.1 声道",
  8 => "7.1 声道",
  _ => "多声道",
  }
}

/// Draws display-only egui text with the selected HUD contrast treatment.
fn contrast_text(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32, appearance: &Appearance) {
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

pub fn game_ui(mut contexts: EguiContexts, game: Option<Res<Gameplay>>, data: Option<Res<AppData>>, settings: Res<SettingsPanel>) {
  let (Some(game), Some(data)) = (game, data) else { return };
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  // The pause window keeps the frozen HUD visible; only the pause-opened
  // settings panel covers it entirely.
  if settings.open {
    return;
  }
  apply_contrast_style(ctx, &game.appearance);
  let intro = game.intro_alpha();
  if game.appearance.show_top_info && intro > 0.01 {
    let lane_count = data.chart.as_ref().map(|chart| chart.lane_count).unwrap_or(0);
    let mut sub = String::new();
    let _ = write!(sub, "{} · ", difficulty::label(game.difficulty));
    game.appearance.write_lane_labels(lane_count, " ", &mut sub);
    // Keep the top-right info light like the rest of the HUD instead of
    // tinting it with the panel color, which can vanish over dark video.
    let title_color = egui::Color32::from_rgba_unmultiplied(246, 248, 255, (230.0 * intro) as u8);
    let sub_color = egui::Color32::from_rgba_unmultiplied(224, 232, 248, (185.0 * intro) as u8);
    egui::Area::new(egui::Id::new("game-static")).anchor(egui::Align2::RIGHT_TOP, egui::vec2(-30.0, 26.0)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
      ui.set_width(260.0);
      ui.with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
        contrast_text(ui, &game.title, 12.5, title_color, &game.appearance);
        contrast_text(ui, &sub, 11.0, sub_color, &game.appearance);
      });
    });
  }
  if let Some((text, color, alpha)) = game.popup() {
    let srgba = color.to_srgba();
    let popup_color = egui::Color32::from_rgba_unmultiplied((srgba.red * 255.0) as u8, (srgba.green * 255.0) as u8, (srgba.blue * 255.0) as u8, (srgba.alpha * alpha * 255.0) as u8);
    egui::Area::new(egui::Id::new("game-judgement")).anchor(egui::Align2::RIGHT_CENTER, egui::vec2(-70.0, 40.0)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
      contrast_text(ui, text, 34.0, popup_color, &game.appearance);
    });
  }
}

pub fn pause_ui(mut contexts: EguiContexts, game: Option<ResMut<Gameplay>>, mut audio: NonSendMut<AudioEngine>, mut next: ResMut<NextState<Screen>>, mut settings: ResMut<SettingsPanel>, mut preview: ResMut<PreviewPanel>) {
  let Some(mut game) = game else { return };
  if !game.paused || settings.open || preview.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  reset_zoom(ctx);
  apply_contrast_style(ctx, &game.appearance);
  pause_backdrop(ctx);
  let mut resume = false;
  let mut open_settings = false;
  let mut open_preview_page = false;
  let mut leave = false;
  egui::Window::new("pause").title_bar(false).resizable(false).collapsible(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(420.0, 330.0)).frame(panel_frame(&game.appearance)).show(ctx, |ui| {
    ui.vertical_centered(|ui| {
      ui.label(egui::RichText::new("已暂停").size(26.0).strong().color(ACCENT));
      ui.add_space(6.0);
      ui.label(egui::RichText::new(format!("得分 {}   ·   连击 {}", game.stats.score, game.stats.combo)).size(14.0).color(TEXT));
      ui.label(egui::RichText::new(format!("{:.2}%   ·   {} 个音符", game.stats.accuracy() * 100.0, game.notes.len())).size(12.0).color(MUTED));
      ui.add_space(14.0);
      let width = ui.available_width();
      let continue_button = ui.add_sized([width, 38.0], egui::Button::new(egui::RichText::new("继续").size(15.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT));
      explain(&continue_button, &TIP_CONTINUE);
      if continue_button.clicked() {
        resume = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("设置").size(13.0))).clicked() {
        open_settings = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("外观与预览").size(13.0).strong().color(ACCENT))).clicked() {
        open_preview_page = true;
      }
      ui.add_space(6.0);
      if ui.add_sized([width, 32.0], egui::Button::new(egui::RichText::new("回到菜单").size(13.0))).clicked() {
        leave = true;
      }
    });
  });
  if resume {
    begin_resume(&mut game, &audio);
  }
  if open_settings {
    game.paused = true;
    audio.pause();
    settings.open = true;
    settings.from_pause = true;
    settings.confirm_reset = false;
  }
  if open_preview_page {
    game.paused = true;
    game.preview = true;
    audio.pause();
    open_preview(&mut preview, true);
  }
  if leave {
    audio.stop();
    next.set(Screen::Menu);
  }
}

pub fn result_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut next: ResMut<NextState<Screen>>) {
  let Ok(ctx) = contexts.ctx_mut() else { return };
  // Take the result for the duration of the frame instead of cloning it every
  // frame; it is put back unless a button leaves the screen.
  let Some(result) = data.result.take() else { return };
  reset_zoom(ctx);
  apply_contrast_style(ctx, &data.appearance);
  if data.params.loop_song {
    ctx.request_repaint();
  }
  let grade_color = match result.grade() {
  "SSS" | "S" => GOLD,
  "A" => ACCENT,
  "D" => DANGER,
  _ => TEXT,
  };
  let mut replay = false;
  let mut leave = false;
  egui::Window::new("result").title_bar(false).resizable(false).collapsible(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).fixed_size(egui::vec2(620.0, 630.0)).frame(panel_frame(&data.appearance)).show(ctx, |ui| {
    ui.vertical_centered(|ui| {
      let width = ui.available_width();
      clipped_label(ui, &result.title, egui::RichText::new(&result.title).size(15.0).color(MUTED), width);
      ui.label(egui::RichText::new(result.grade()).size(74.0).strong().color(grade_color));
      ui.label(egui::RichText::new(format!("{:07}", result.score)).size(30.0).strong().color(TEXT));
      ui.label(egui::RichText::new(if result.full_combo { "FULL COMBO" } else { "CLEAR" }).size(13.0).color(if result.full_combo { GOLD } else { MUTED }));
      ui.add_space(8.0);
    });
    ui.separator();
    ui.add_space(6.0);
    egui::Grid::new("result-stats").num_columns(2).spacing([40.0, 6.0]).show(ui, |ui| {
      result_row(ui, "完美", result.perfect.to_string(), GOLD);
      result_row(ui, "良好", result.good.to_string(), egui::Color32::from_rgb(110, 235, 160));
      result_row(ui, "偏移", result.normal.to_string(), egui::Color32::from_rgb(140, 184, 245));
      result_row(ui, "错过", result.miss.to_string(), DANGER);
      result_row(ui, "最大连击", result.max_combo.to_string(), TEXT);
      result_row(ui, "准确率", format!("{:.2}%", result.accuracy * 100.0), TEXT);
      result_row(ui, "音符", result.notes.to_string(), MUTED);
      result_row(ui, "倍速", format!("×{:.2}", result.rate), MUTED);
      result_row(ui, "平均偏移", result.average_offset_ms.map_or_else(|| "—".to_owned(), |value| format!("{value:+.0} ms")), MUTED);
      if result.autoplay {
        // A demo run may exceed the best score, so a signed delta would be
        // misleading; say plainly that the run was not recorded instead.
        result_row(ui, "历史最佳", result.best_score.map_or_else(|| "—".to_owned(), |best| format!("{best:07}")), MUTED);
        result_row(ui, "记录", "自动演示 · 不计入历史".to_owned(), ACCENT);
      } else {
        result_row(ui, "历史最佳", result.best_score.map_or_else(|| "首次游玩".to_owned(), |best| format!("{best:07}")), MUTED);
        let (delta_text, delta_color) = match result.best_score {
        Some(best) => {
          let delta = result.score as i64 - best as i64;
          (
            format!("{delta:+}"),
            if delta > 0 {
              GOLD
            } else if delta < 0 {
              DANGER
            } else {
              MUTED
            },
          )
        }
        None => ("—".to_owned(), MUTED),
        };
        result_row(ui, "与最佳差值", delta_text, delta_color);
      }
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
      let mut looping = data.params.loop_song;
      let response = ui.checkbox(&mut looping, "单曲循环");
      explain(&response, &TIP_LOOP_SONG);
      if response.changed() {
        data.params.loop_song = looping;
        data.mark_manual(Field::LoopSong);
        data.result_loop_remaining = if looping { RESULT_LOOP_DELAY } else { 0.0 };
      }
      if looping {
        hint(ui, &format!("{:.0} 秒后自动重开", data.result_loop_remaining.max(0.0).ceil()));
      }
    });
    ui.add_space(8.0);
    let width = ui.available_width();
    if ui.add_sized([width, 42.0], egui::Button::new(egui::RichText::new("再来一次").size(16.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT)).clicked() {
      replay = true;
    }
    ui.add_space(6.0);
    if ui.add_sized([width, 34.0], egui::Button::new(egui::RichText::new("回到菜单").size(13.0))).clicked() {
      leave = true;
    }
  });
  if replay {
    data.result_loop_remaining = 0.0;
    data.ensure_chart();
    next.set(Screen::Game);
  } else if leave {
    data.result_loop_remaining = 0.0;
    next.set(Screen::Menu);
  } else {
    data.result = Some(result);
  }
}

fn result_row(ui: &mut egui::Ui, label: &str, value: String, color: egui::Color32) {
  ui.label(egui::RichText::new(label).size(13.0).color(MUTED));
  ui.label(egui::RichText::new(value).size(14.0).strong().color(color));
  ui.end_row();
}

/// Overlay listing previously opened files. Entered from either the menu or
/// the detailed settings, so it is drawn after both of them.
pub fn recent_ui(mut contexts: EguiContexts, mut data: ResMut<AppData>, mut panel: ResMut<RecentPanel>) {
  if !panel.open {
    return;
  }
  let Ok(ctx) = contexts.ctx_mut() else { return };
  apply_contrast_style(ctx, &data.appearance);
  let entries = &data.recent;
  let current_hash = data.song_hash;
  let selected = panel.selected.filter(|&index| index < entries.len());
  let mut close = false;
  let mut select = None;
  let mut open_path = None;
  let mut remove = None;

  let modal = egui::Modal::new(egui::Id::new("beatforge-recent")).frame(modal_frame(&data.appearance)).show(ctx, |ui| {
    ui.set_width(720.0);
    ui.horizontal(|ui| {
      ui.label(egui::RichText::new("过去谱面").size(22.0).strong().color(ACCENT));
      ui.label(egui::RichText::new("按最近打开时间排序；选择一条记录即可切换曲目。").size(11.5).color(MUTED));
      ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("关闭").clicked() {
          close = true;
        }
      });
    });
    ui.add_space(4.0);
    ui.separator();

    if entries.is_empty() {
      ui.add_space(10.0);
      hint(ui, "还没有打开过可重新载入的文件。载入音频或视频后会自动记录在这里。");
      ui.add_space(10.0);
    } else {
      let mut when = String::new();
      egui::ScrollArea::vertical().max_height(250.0).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
        for (index, entry) in entries.iter().enumerate() {
          let is_selected = selected == Some(index);
          ui.horizontal(|ui| {
            let title_width = (ui.available_width() - 300.0).max(120.0);
            let title = ui
              .scope(|ui| {
                ui.set_max_width(title_width);
                ui.add(egui::Button::selectable(is_selected, egui::RichText::new(&entry.title).size(12.5)).truncate())
              })
              .inner;
            if title.clicked() {
              select = Some(index);
            }
            if current_hash == Some(entry.hash) {
              ui.label(egui::RichText::new("当前").size(10.0).strong().color(ACCENT));
            }
            ui.label(egui::RichText::new(format!("#{:016x}", entry.hash)).size(10.0).color(MUTED));
            entry.when_into(&mut when);
            ui.label(egui::RichText::new(&when).size(10.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
              if ui.small_button("打开").clicked() {
                select = Some(index);
                open_path = Some(entry.path.clone());
              }
            });
          });
          let missing = !std::path::Path::new(&entry.path).is_file();
          let path_width = ui.available_width().max(80.0);
          clipped_label(ui, &entry.path, egui::RichText::new(&entry.path).size(10.5).color(if missing { DANGER } else { MUTED }), path_width);
          if index + 1 < entries.len() {
            ui.add_space(2.0);
          }
        }
      });
    }

    section_separator(ui);
    if let Some(entry) = selected.and_then(|index| entries.get(index)) {
      let song = crate::song::load_song(entry.hash);
      let missing = !std::path::Path::new(&entry.path).is_file();
      ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("谱面记录").size(12.5).strong().color(ACCENT));
        ui.label(egui::RichText::new(format!("#{:016x}", entry.hash)).size(10.5).color(MUTED));
        ui.label(egui::RichText::new(format!("{} 个谱面设置 · {} 次游玩", song.charts.len(), song.history.len())).size(10.5).color(MUTED));
        if let Some(best) = song.best() {
          ui.label(egui::RichText::new(format!("最佳 {:07} · {:.2}%", best.score, best.accuracy * 100.0)).size(10.5).color(GOLD));
        }
        ui.label(egui::RichText::new(if missing { "文件不存在" } else { "文件存在" }).size(10.5).color(if missing { DANGER } else { MUTED }));
      });
      if !song.charts.is_empty() {
        let mut names = String::from("谱面设置：");
        for (index, chart) in song.charts.iter().take(6).enumerate() {
          if index > 0 {
            names.push_str(" · ");
          }
          names.push_str(&chart.name);
        }
        hint(ui, &names);
      }
    } else {
      hint(ui, "选择一条记录查看它的谱面设置与游玩记录，或直接在下方输入路径。");
    }

    ui.add_space(6.0);
    ui.label(egui::RichText::new("文件路径（可手动修改）").size(11.5).color(MUTED));
    let path_response = ui.add(egui::TextEdit::singleline(&mut panel.path_input).desired_width(f32::INFINITY).hint_text("音频或视频的完整路径"));
    if path_response.changed() {
      panel.error = None;
    }
    ui.horizontal(|ui| {
      let open = egui::Button::new(egui::RichText::new("打开").size(13.0).strong().color(egui::Color32::from_rgb(7, 15, 22))).fill(ACCENT);
      if ui.add(open).clicked() {
        open_path = Some(panel.path_input.clone());
      }
      let remove_button = ui.add_enabled(selected.is_some(), egui::Button::new("移除记录"));
      if remove_button.clicked() {
        remove = selected;
      }
      hint(ui, "打开失败会保留当前曲目与页面。");
    });
    if let Some(error) = &panel.error {
      ui.label(egui::RichText::new(error).size(11.5).color(DANGER));
    }
  });

  if let Some(index) = select
    && let Some(entry) = data.recent.get(index)
  {
    panel.selected = Some(index);
    panel.path_input = entry.path.clone();
    panel.error = None;
  }
  if let Some(index) = remove {
    data.remove_recent(index);
    panel.selected = if data.recent.is_empty() { None } else { Some(index.min(data.recent.len() - 1)) };
    panel.path_input = panel.selected.and_then(|index| data.recent.get(index)).map_or_else(String::new, |entry| entry.path.clone());
    panel.error = None;
  }
  if let Some(path) = open_path {
    panel.path_input.clone_from(&path);
    match data.open_recent(&path) {
    Ok(()) => {
      panel.open = false;
      panel.error = None;
    }
    Err(error) => {
      panel.error = Some(error);
    }
    }
  } else if close || modal.should_close() {
    panel.open = false;
  }
}

pub fn register(app: &mut App) {
  app.init_resource::<SettingsPanel>();
  app.init_resource::<PreviewPanel>();
  app.init_resource::<RecentPanel>();
  app.add_systems(EguiPrimaryContextPass, setup_egui_style);
  app.add_systems(EguiPrimaryContextPass, menu_ui.run_if(in_state(Screen::Menu)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, settings_ui.run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, game_ui.run_if(in_state(Screen::Game)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, pause_ui.run_if(in_state(Screen::Game)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, result_ui.run_if(in_state(Screen::Result)).run_if(crate::app::window_visible));
  // Drawn last so the preview panel covers the pause/menu frame it replaces.
  app.add_systems(EguiPrimaryContextPass, preview_ui.run_if(crate::app::window_visible));
  // The past-charts overlay sits above both the menu and the settings panel.
  // Running it last also lets the settings panel leave Escape to the overlay.
  app.add_systems(EguiPrimaryContextPass, recent_ui.after(menu_ui).after(settings_ui).run_if(crate::app::window_visible));
}
