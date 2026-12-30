//! 播放器适配器：demo / lxmusic / gsmtc（windows）/ kugou / kuwo / netease / soda / qqmusic。
//!
//! 契约 #1：pause() 的默认实现返回 false，禁止用 toggle 冒充 pause。
//! 退出时只关闭适配器，保持外部播放器的播放状态。

// 非 Windows 构建只编译适配器的占位分支，Windows 专属字段/方法在那边看似未用；
// 这是预期的平台裁剪，不是死代码。
#![cfg_attr(not(windows), allow(dead_code))]

pub mod base;
pub mod demo;
pub mod gsmtc;
pub mod kugou;
pub mod kuwo;
pub mod lxmusic;
pub mod netease;
pub mod qqmusic;
pub mod qrc_cache;
pub mod registry;
pub mod soda;
pub mod support;
pub mod throttle;
pub mod tracker;
pub mod uia_dump;
pub mod uia_qq;
pub mod veyrasub;

/// Windows 专属的只读探测封装；非 Windows 构建不编译。
#[cfg(windows)]
pub mod win32;

pub use base::{ConflictPolicy, PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
pub use registry::{create_player, PlayerOption, DEFAULT_PLAYER_KEY, PLAYER_OPTIONS};

/// 平台播放器：Windows 上是 GSMTC 适配器，其它平台返回不可用占位。
///
/// 之所以在这里分派而不是让调用方 `cfg`：GUI 与控制器不应该知道平台差异，
/// 非 Windows 构建（CI 上跑 `halo-core` 用例）也就能链接通过。
pub fn platform_player() -> Box<dyn PlayerAdapter> {
    #[cfg(windows)]
    {
        Box::new(crate::gsmtc::GsmtcPlayer::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(UnsupportedPlatformPlayer)
    }
}

/// 非 Windows 平台的占位适配器：一直不可用，绝不 panic。
#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct UnsupportedPlatformPlayer;

#[cfg(not(windows))]
impl PlayerAdapter for UnsupportedPlatformPlayer {
    fn id(&self) -> &'static str {
        "windows"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        PlayerSnapshot::unavailable("windows", "当前平台不支持 Windows 媒体会话")
    }

    fn play_pause(&mut self) -> bool {
        false
    }

    fn previous(&mut self) -> bool {
        false
    }

    fn next(&mut self) -> bool {
        false
    }

    fn seek(&mut self, _position_ms: u64) -> bool {
        false
    }

    fn close(&mut self) {}
}
