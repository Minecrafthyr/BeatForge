//! Keyboard layout helpers and the four key-to-lane association modes.

use KeyCode::*;
use bevy::prelude::KeyCode;
use serde::{Deserialize, Serialize};

/// How a physical key press is matched to a chart lane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyMode {
  /// Only the key bound to the lane works.
  #[default]
  Strict,
  /// Any key works, but simultaneously held keys must keep the same
  /// left-to-right order as the lanes they hit.
  Fit,
  /// Any key can trigger any lane; one press still hits one note.
  Loose,
  /// Any key can trigger every lane; one press hits all notes and one held
  /// key sustains every hold / covers every pass note.
  Free,
}

impl KeyMode {
  pub const OPTIONS: [(Self, &'static str); 4] = [(Self::Strict, "严格"), (Self::Fit, "契合"), (Self::Loose, "宽松"), (Self::Free, "自由")];

  pub fn description(self) -> &'static str {
    match self {
    Self::Strict => "严格使用每列绑定的键位。",
    Self::Fit => "不要求具体键位，但同时按住的键的左右顺序必须与音符列的左右顺序一致。",
    Self::Loose => "键盘上任意按键都能触发任意列的音符，与位置无关；仍然需要一个键对应一个音符。",
    Self::Free => "键盘上任意按键都能触发任意列的音符；一次按键可触发全部音符，一个键按住也能维持全部长按并覆盖全部经过。",
    }
  }
}

/// Keys offered by the per-lane binding picker and accepted by the settings file.
///
/// The array is intentionally explicit: [`KeyCode`] has no stable `FromStr`, so
/// names are persisted as these labels and parsed back through the same table.
pub const KEY_CHOICES: &[(&str, KeyCode)] = &[
  ("A", KeyA),
  ("B", KeyB),
  ("C", KeyC),
  ("D", KeyD),
  ("E", KeyE),
  ("F", KeyF),
  ("G", KeyG),
  ("H", KeyH),
  ("I", KeyI),
  ("J", KeyJ),
  ("K", KeyK),
  ("L", KeyL),
  ("M", KeyM),
  ("N", KeyN),
  ("O", KeyO),
  ("P", KeyP),
  ("Q", KeyQ),
  ("R", KeyR),
  ("S", KeyS),
  ("T", KeyT),
  ("U", KeyU),
  ("V", KeyV),
  ("W", KeyW),
  ("X", KeyX),
  ("Y", KeyY),
  ("Z", KeyZ),
  ("0", Digit0),
  ("1", Digit1),
  ("2", Digit2),
  ("3", Digit3),
  ("4", Digit4),
  ("5", Digit5),
  ("6", Digit6),
  ("7", Digit7),
  ("8", Digit8),
  ("9", Digit9),
  ("空格", Space),
  ("←", ArrowLeft),
  ("→", ArrowRight),
  ("↑", ArrowUp),
  ("↓", ArrowDown),
  ("Tab", Tab),
  ("Enter", Enter),
  (";", Semicolon),
  (",", Comma),
  (".", Period),
  ("/", Slash),
  ("-", Minus),
  ("=", Equal),
  ("[", BracketLeft),
  ("]", BracketRight),
  ("\\", Backslash),
  ("'", Quote),
  ("`", Backquote),
  ("Shift", ShiftLeft),
  ("Ctrl", ControlLeft),
  ("Alt", AltLeft),
  ("RShift", ShiftRight),
  ("RCtrl", ControlRight),
  ("RAlt", AltRight),
];

pub fn key_name(key: KeyCode) -> Option<&'static str> { KEY_CHOICES.iter().find_map(|&(name, candidate)| (candidate == key).then_some(name)) }

pub fn key_from_name(name: &str) -> Option<KeyCode> { KEY_CHOICES.iter().find_map(|&(label, key)| (label == name).then_some(key)) }

pub fn key_label(key: KeyCode) -> &'static str { key_name(key).unwrap_or("?") }

/// A left-to-right virtual keyboard column. Only the relative order matters.
pub fn key_column(key: KeyCode) -> i32 {
  match key {
  Backquote => 0,
  Digit1 => 1,
  Digit2 => 2,
  Digit3 => 3,
  Digit4 => 4,
  Digit5 => 5,
  Digit6 => 6,
  Digit7 => 7,
  Digit8 => 8,
  Digit9 => 9,
  Digit0 => 10,
  Minus => 11,
  Equal => 12,
  KeyQ => 1,
  KeyW => 2,
  KeyE => 3,
  KeyR => 4,
  KeyT => 5,
  KeyY => 6,
  KeyU => 7,
  KeyI => 8,
  KeyO => 9,
  KeyP => 10,
  BracketLeft => 11,
  BracketRight => 12,
  Backslash => 13,
  KeyA => 1,
  KeyS => 2,
  KeyD => 3,
  KeyF => 4,
  KeyG => 5,
  KeyH => 6,
  KeyJ => 7,
  KeyK => 8,
  KeyL => 9,
  Semicolon => 10,
  Quote => 11,
  KeyZ => 1,
  KeyX => 2,
  KeyC => 3,
  KeyV => 4,
  KeyB => 5,
  KeyN => 6,
  KeyM => 7,
  Comma => 8,
  Period => 9,
  Slash => 10,
  Space => 5,
  ArrowLeft => 2,
  ArrowDown => 4,
  ArrowRight => 6,
  ArrowUp => 4,
  Numpad0 => 13,
  Numpad1 => 13,
  Numpad2 => 14,
  Numpad3 => 15,
  Numpad4 => 13,
  Numpad5 => 14,
  Numpad6 => 15,
  Numpad7 => 13,
  Numpad8 => 14,
  Numpad9 => 15,
  ShiftLeft => 0,
  ControlLeft => 0,
  AltLeft => 0,
  ShiftRight => 14,
  ControlRight => 14,
  AltRight => 14,
  _ => 0,
  }
}

/// Default 8-lane layout, with the same centered hand placement as before.
pub fn default_lane_keys(count: usize) -> &'static [KeyCode] {
  match count {
  1 => &[KeyF],
  2 => &[KeyF, KeyJ],
  3 => &[KeyD, KeyF, KeyJ],
  4 => &[KeyD, KeyF, KeyJ, KeyK],
  5 => &[KeyS, KeyD, KeyF, KeyJ, KeyK],
  6 => &[KeyS, KeyD, KeyF, KeyJ, KeyK, KeyL],
  7 => &[KeyS, KeyD, KeyF, KeyG, KeyJ, KeyK, KeyL],
  8 => &[KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL],
  _ => unreachable!(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn names_round_trip_through_the_choice_table() {
    for &(name, key) in KEY_CHOICES {
      assert_eq!(key_from_name(name), Some(key));
      assert_eq!(key_label(key), name);
    }
  }

  #[test]
  fn columns_keep_the_keyboard_order() {
    assert!(key_column(KeyA) < key_column(KeyD));
    assert!(key_column(KeyD) < key_column(KeyF));
    assert!(key_column(KeyF) < key_column(KeyJ));
    assert!(key_column(KeyJ) < key_column(KeyL));
  }
}
