//! BeatForge: turn audio into a rhythm-game chart, then play it.

#![feature(default_field_values)]
#![allow(clippy::too_many_arguments, clippy::type_complexity)]
pub mod analysis;
pub mod app;
pub mod audio;
pub mod background;
pub mod beat;
pub mod chart;
pub mod config;
pub mod demo;
pub mod difficulty;
pub mod game;
pub mod input;
pub mod loader;
pub mod song;
pub mod textures;
pub mod timing;
pub mod tuning;
pub mod ui;
pub mod video;
