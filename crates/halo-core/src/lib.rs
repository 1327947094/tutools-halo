//! 纯逻辑层：协议编解码、LRC 解析、播放时钟、配置迁移、场景存储。
//!
//! 本 crate 不得依赖任何 Windows API，以便在 Linux CI 上跑单元测试；
//! 唯一例外是 `text::encoding` 的 GB18030 严格解码（只有 `cfg(windows)` 下才编译
//! 那个依赖，非 Windows 目标自动退化为有损解码）。
//! 所有面向用户的中文文案都集中在这里，逐条对齐原版 PySide6 版本。

pub mod audio;
pub mod config;
pub mod device_identity;
pub mod error;
pub mod lyrics;
pub mod playback;
pub mod protocol;
pub mod scene_index;
pub mod scene_restore;
pub mod shutdown;
pub mod tempohub;
pub mod text;

pub use error::{HaloError, HaloResult};
pub use scene_index::SceneIndex;
pub use text::{decode_gb18030, decode_text, decode_utf8_or_gb18030};

/// 版本号，仅用于展示，不参与任何网络比较（计划 §8.1）。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 单实例互斥量名（原版是 Local 前缀的 Tutools-Halo 互斥量，契约 #12）。
pub const SINGLE_INSTANCE_MUTEX: &str = "Local\\Tutools-Halo-D71D6C6A-4E7B-4B3F-9A21-6F0E7E0F1C58";

/// 主窗口标题（单实例唤醒时按标题 FindWindowW，契约 #12）。
pub const MAIN_WINDOW_TITLE: &str = "Tutools-Halo";
