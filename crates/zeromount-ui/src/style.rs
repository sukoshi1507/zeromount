// SPDX-License-Identifier: MIT
//! Palette (dark only) and layout constants, same family as the other ZeroStack apps with a blue accent.

use crate::canvas::Rgb;

pub const BACKGROUND: Rgb = 0x0e1116;
pub const SURFACE: Rgb = 0x161b24;
pub const BAR: Rgb = 0x0a0d12;
pub const BORDER: Rgb = 0x38445a;
pub const TEXT: Rgb = 0xe9eef7;
pub const CREAM: Rgb = 0xdfe6f2;
pub const ACCENT: Rgb = 0x3d9bff;
pub const PRIMARY: Rgb = 0xf3c93a;
pub const WARN: Rgb = 0xff8a4d;
pub const OK: Rgb = 0x7fd48a;
pub const ERROR: Rgb = 0xe88080;
pub const DIM: Rgb = 0x9aa5b8;
pub const SELECTED_ROW: Rgb = 0x16253d;

pub const INSET: i32 = 4;
pub const BAR_H: i32 = 18;
pub const FOOT_H: i32 = 18;
pub const INNER_W: i32 = crate::SCREEN_W - 2 * INSET;
pub const CONTENT_TOP: i32 = INSET + BAR_H; // 22
pub const FOOT_TOP: i32 = crate::SCREEN_H - INSET - FOOT_H; // 148
pub const ROW_H: i32 = 18;
