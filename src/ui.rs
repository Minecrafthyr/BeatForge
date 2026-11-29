//! egui menus, options, chart info, pause overlay and results.

mod chart_info;
mod ext;
mod hud;
mod menu;
mod preview;
mod result;
mod settings;
mod style;
mod tips;
mod widgets;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
pub use chart_info::chart_info_ui;
pub use hud::{game_ui, pause_ui};
pub use menu::menu_ui;
pub use preview::preview_ui;
pub use result::{recent_ui, result_ui};
pub use settings::settings_ui;
use style::setup_egui_style;

use crate::app::{ChartInfoPanel, PreviewPanel, RecentPanel, Screen, SettingsPanel};

pub fn register(app: &mut App) {
  app.init_resource::<SettingsPanel>();
  app.init_resource::<ChartInfoPanel>();
  app.init_resource::<PreviewPanel>();
  app.init_resource::<RecentPanel>();
  app.add_systems(EguiPrimaryContextPass, setup_egui_style);
  app.add_systems(EguiPrimaryContextPass, menu_ui.run_if(in_state(Screen::Menu)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, settings_ui.run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, chart_info_ui.run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, game_ui.run_if(in_state(Screen::Game)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, pause_ui.run_if(in_state(Screen::Game)).run_if(crate::app::window_visible));
  app.add_systems(EguiPrimaryContextPass, result_ui.run_if(in_state(Screen::Result)).run_if(crate::app::window_visible));
  // Drawn last so the preview panel covers the pause/menu frame it replaces.
  app.add_systems(EguiPrimaryContextPass, preview_ui.run_if(crate::app::window_visible));
  // The past-charts overlay sits above the menu, options and chart info.
  // Running it last also lets those panels leave Escape to the overlay.
  app.add_systems(EguiPrimaryContextPass, recent_ui.after(menu_ui).after(settings_ui).after(chart_info_ui).run_if(crate::app::window_visible));
}
