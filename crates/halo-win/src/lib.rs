//! Win32 薄封装层：DPI、HID 后端、枚举、字体、图标、自启、单实例、媒体命令。
//!
//! 非 Windows 平台只保留纯数据定义，便于在 Linux CI 上编译核心逻辑。

pub mod hid;

#[cfg(windows)]
pub mod hid_native;
pub mod win_util;

#[cfg(windows)]
pub mod dpi;
#[cfg(windows)]
pub mod enumerate;
#[cfg(windows)]
pub mod fonts;
#[cfg(windows)]
pub mod icons;
#[cfg(windows)]
pub mod player_icons;
#[cfg(windows)]
pub mod single_instance;
#[cfg(windows)]
pub mod startup;
#[cfg(windows)]
pub mod tray;
