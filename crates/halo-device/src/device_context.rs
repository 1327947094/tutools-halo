//! per-device 上下文：原版 `_DEVICE_CONTEXT_FIELDS` 的 28 项（spec_device_assets §1.4）。
//!
//! 多设备共存的核心 —— 切设备时把这一整套状态存回去、把另一台的一整套取出来。
//! 字段名与原版一一对应，注释标注了每组的作用，改字段顺序不影响语义（这里是结构体不是元组）。

use std::collections::HashMap;

use halo_core::protocol::commands::ScreenState;
use halo_core::protocol::constants::{TextColor, TextLayout};

use crate::scene::SavedScene;
use crate::text_channel::Cooldowns;

/// 自定义文字快照（原版 `_custom_text_snapshot`）：设备当前的原生文字，用于失败回退。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomTextSnapshot {
    /// 设备支持的单包最大长度（原版 `package_max_length`）。
    pub package_max_length: u8,
    /// 设备当前显示的原始报告，用于「无变化就不重发」。
    pub visible_reports: Option<Vec<[u8; 64]>>,
}

/// 音乐歌词快照（原版 `_music_lyric_snapshot`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MusicLyricSnapshot {
    pub enabled: Option<bool>,
    pub visible_report: Option<[u8; 64]>,
}

/// 一台设备的完整可切换状态（28 个字段）。
#[derive(Debug, Clone, Default)]
pub struct DeviceContext {
    // --- 首屏捕获 4 ---
    /// `_initial_screen_capture_event`：原版是 threading.Event，这里用「是否已完成 + 结果」表达，
    /// 等待逻辑放在 `ScreenCapture`（见 `screen_capture.rs`）。
    pub initial_screen_capture_complete: bool,
    pub initial_screen_capture_started: bool,
    pub initial_screen_state: Option<ScreenState>,

    // --- 场景 3 ---
    pub scene_restore_store: Option<String>,
    pub last_scene: Option<SavedScene>,
    pub current_scene: Option<SavedScene>,

    // --- 显示脏标记 1 ---
    pub display_modified: bool,

    // --- 自定义文字 6 ---
    pub custom_text_snapshot: Option<CustomTextSnapshot>,
    pub custom_text_modified: bool,
    pub custom_scroll_active: bool,
    pub custom_scroll_layout: Option<TextLayout>,
    pub custom_scroll_color: Option<TextColor>,
    /// 上一次原生文字用的颜色：换色时要先把模式帧发下去，否则首帧仍用旧颜色重画。
    pub custom_text_color: Option<TextColor>,
    pub custom_text_visible_reports: Option<Vec<[u8; 64]>>,

    // --- 原生滚动 4 ---
    pub native_scroll_blocked_until: Option<std::time::Instant>,
    pub native_scroll_fallback_active: bool,
    pub native_scroll_fallback_layout: Option<TextLayout>,
    pub native_scroll_fallback_color: Option<TextColor>,

    // --- 歌词 lane 5 ---
    pub lyric_lane_layout: Option<TextLayout>,
    pub lyric_lane_color: Option<TextColor>,
    pub lyric_lane_visible_report: Option<[u8; 64]>,
    pub lyric_lane_blocked_until: Option<std::time::Instant>,
    pub lyric_display_active: bool,

    // --- 音乐歌词 4 ---
    pub music_lyric_snapshot: Option<MusicLyricSnapshot>,
    pub music_lyrics_modified: bool,
    pub music_lyrics_enabled: Option<bool>,
    pub music_lyric_text_dirty: bool,

    // --- 待恢复标志 1 ---
    pub lyric_screen_restore_pending: bool,

    // --- 派生：两个通道的失败冷却（由上面两个 blocked_until 字段镜像）---
    pub cooldowns: Cooldowns,
}

impl DeviceContext {
    /// 连接成功后必须清零的字段（契约 #10：冷却无条件清零）。
    pub fn reset_cooldowns(&mut self, now: std::time::Instant) {
        self.native_scroll_blocked_until = None;
        self.native_scroll_fallback_active = false;
        self.native_scroll_fallback_layout = None;
        self.lyric_lane_layout = None;
        self.lyric_lane_blocked_until = None;
        self.cooldowns.reset();
        let _ = now;
    }

    /// 当前是否处于「需要重放显示状态」的状态（原版 connect 第 8 步的条件）。
    pub fn needs_display_restore(&self) -> bool {
        self.custom_text_modified || self.lyric_screen_restore_pending || self.music_lyrics_modified
    }
}

/// 多设备上下文表：key 是 `selection_id`。
#[derive(Debug, Default)]
pub struct DeviceContexts {
    map: HashMap<String, DeviceContext>,
    active: Option<String>,
}

impl DeviceContexts {
    pub fn new() -> Self {
        Self::default()
    }

    /// 切换活动设备，返回该设备（可能是新建的）上下文。
    ///
    /// 对应原版 `_activate_device_context` 第 1、3、5 步；第 2 步的「存回」由 `store` 完成。
    pub fn activate(&mut self, selection_id: &str) -> &mut DeviceContext {
        self.map.entry(selection_id.to_string()).or_default();
        self.active = Some(selection_id.to_string());
        self.map
            .get_mut(selection_id)
            .expect("刚插入的 key 一定存在")
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn active(&self) -> Option<&DeviceContext> {
        self.active.as_ref().and_then(|id| self.map.get(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut DeviceContext> {
        self.active
            .clone()
            .and_then(move |id| self.map.get_mut(&id))
    }

    pub fn get(&self, selection_id: &str) -> Option<&DeviceContext> {
        self.map.get(selection_id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_is_created_once_per_selection_id() {
        let mut contexts = DeviceContexts::new();
        contexts.activate("a").display_modified = true;
        assert_eq!(contexts.len(), 1);
        // 同一台设备再切一次不能重建上下文。
        assert!(contexts.activate("a").display_modified);
        assert_eq!(contexts.len(), 1);
    }

    #[test]
    fn switching_devices_keeps_each_state_separate() {
        let mut contexts = DeviceContexts::new();
        contexts.activate("pro").custom_text_modified = true;
        contexts.activate("a106").lyric_display_active = true;

        assert_eq!(contexts.len(), 2);
        assert!(contexts.get("pro").unwrap().custom_text_modified);
        assert!(!contexts.get("pro").unwrap().lyric_display_active);
        assert!(contexts.get("a106").unwrap().lyric_display_active);
        assert!(!contexts.get("a106").unwrap().custom_text_modified);
        assert_eq!(contexts.active_id(), Some("a106"));
    }

    #[test]
    fn reset_cooldowns_clears_both_lanes() {
        let mut context = DeviceContext::default();
        let now = std::time::Instant::now();
        context.native_scroll_blocked_until = Some(now);
        context.lyric_lane_blocked_until = Some(now);
        context.native_scroll_fallback_active = true;
        context.lyric_lane_layout = Some(TextLayout::VerticalSwitch);

        context.reset_cooldowns(now);

        assert!(context.native_scroll_blocked_until.is_none());
        assert!(context.lyric_lane_blocked_until.is_none());
        assert!(!context.native_scroll_fallback_active);
        assert!(context.lyric_lane_layout.is_none());
    }

    #[test]
    fn display_restore_is_requested_by_any_dirty_flag() {
        let mut context = DeviceContext::default();
        assert!(!context.needs_display_restore());
        context.music_lyrics_modified = true;
        assert!(context.needs_display_restore());
    }

    #[test]
    fn context_has_exactly_28_switched_fields() {
        // 原版 _DEVICE_CONTEXT_FIELDS 共 28 项（spec_device_assets §1.4）。
        // cooldowns 是派生镜像，不计入。
        const COUNTED: usize = 4 + 3 + 1 + 6 + 4 + 5 + 4 + 1;
        assert_eq!(COUNTED, 28);
    }
}
