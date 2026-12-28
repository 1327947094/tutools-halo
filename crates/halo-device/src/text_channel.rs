//! 文本三通道分流与失败冷却（计划 §2.1~§2.3）。

use std::time::{Duration, Instant};

use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::constants::{
    TextLayout, LYRIC_LANE_FAILURE_COOLDOWN_SECS, NATIVE_MARQUEE_RETRY_COOLDOWN_SECS,
};

/// 一次文本写入的目标通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextChannel {
    /// 原生自定义文字（source-0），失败冷却 2 s。
    Native,
    /// 音乐歌词 lane（source-0E），失败冷却 5 s。
    LyricLane,
}

/// 分流：只由 layout 决定，与文本长度无关。
pub fn route(layout: TextLayout) -> HaloResult<TextChannel> {
    if layout == TextLayout::VerticalSwitch {
        Ok(TextChannel::LyricLane)
    } else if layout.is_static() || layout.is_scroll() {
        Ok(TextChannel::Native)
    } else {
        Err(HaloError::UnsupportedTextLayout)
    }
}

/// 两个通道各自的冷却截止时刻。
#[derive(Debug, Default, Clone)]
pub struct Cooldowns {
    native_blocked_until: Option<Instant>,
    lyric_lane_blocked_until: Option<Instant>,
}

impl Cooldowns {
    /// 连接成功后无条件清零（契约 #10、计划 §6.2 第 6 条）。
    pub fn reset(&mut self) {
        self.native_blocked_until = None;
        self.lyric_lane_blocked_until = None;
    }

    pub fn record_native_failure(&mut self, now: Instant) {
        self.native_blocked_until =
            Some(now + Duration::from_secs_f64(NATIVE_MARQUEE_RETRY_COOLDOWN_SECS));
    }

    pub fn record_lyric_lane_failure(&mut self, now: Instant) {
        self.lyric_lane_blocked_until =
            Some(now + Duration::from_secs_f64(LYRIC_LANE_FAILURE_COOLDOWN_SECS));
    }

    /// 冷却未结束时按布局给出原版文案。
    pub fn check_native(&self, layout: TextLayout, now: Instant) -> HaloResult<()> {
        if let Some(until) = self.native_blocked_until {
            if now < until {
                return Err(if layout.is_scroll() {
                    HaloError::NativeScrollCooling
                } else {
                    HaloError::NativeStaticCooling
                });
            }
        }
        Ok(())
    }

    pub fn check_lyric_lane(&self, now: Instant) -> HaloResult<()> {
        if let Some(until) = self.lyric_lane_blocked_until {
            if now < until {
                return Err(HaloError::LyricLaneCooling);
            }
        }
        Ok(())
    }
}
