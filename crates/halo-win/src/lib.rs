//! Win32 薄封装层：DPI、HID 后端、枚举、字体、图标、自启、单实例、媒体命令。
//!
//! 非 Windows 平台只保留纯数据定义，便于在 Linux CI 上编译核心逻辑。

pub mod hid;

#[cfg(windows)]
pub mod hid_native;
pub mod win_util;

#[cfg(windows)]
pub mod dpi;
// enumerate 内部已有非 Windows 桩（返回空列表），无条件导出，
// 让依赖方在 Linux 上也能引用同一 API 面。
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
