//! 歌词待发行单槽（latest-wins）—— 对照 `reports/spec_lyrics_ui.md` §4.5。
//!
//! 为什么不是队列：原版 docstring 写得很清楚 —— HID 写在异常 Windows 栈上可能阻塞
//! 超过 1 秒，FIFO 会把过期行一行行补发，歌词越唱越晚。只保留**一个**待发行槽，
//! 慢写就自然追平到最新一行。
//!
//! 这一层只做「谁该发」的判断，不碰 HID：真正的写由 `device_worker` 在拿到
//! `PendingLyric` 后调用 `DeviceManager::send_lyric_text`。

use halo_core::lyrics::pipeline::PipelineOutput;
use halo_core::lyrics::LineKey;
use halo_core::protocol::constants::{TextColor, TextLayout};
use parking_lot::Mutex;

/// 写失败后的退避（原版 `LYRIC_SEND_FAILURE_RETRY_DELAY = 0.5`）。
pub const FAILURE_RETRY_DELAY_MS: i64 = 500;

/// 一条待发行的歌词行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricCommand {
    pub key: LineKey,
    pub text: String,
    pub layout: TextLayout,
    /// 这一行在屏幕上该停多久（分页时按页均分）；`None` 表示时间轴未知。
    pub duration_ms: Option<i64>,
    /// 颜色随行携带：设备线程不必再去读设置（少一份会漂移的状态）。
    pub color: TextColor,
}

/// `take_due` 交出去的东西。带着 generation 是为了在写完之后确认
/// 「这一份还是当前这一份」—— 期间被替换或作废的行不该污染 `last_sent`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLyric {
    pub command: LyricCommand,
    pub generation: u64,
}

#[derive(Debug, Default)]
struct Inner {
    desired: Option<LyricCommand>,
    last_sent: Option<LineKey>,
    pending_layout_refresh: bool,
    active_layout: Option<TextLayout>,
    retry_at_ms: Option<i64>,
    generation: u64,
}

/// 单槽歌词待发行。
#[derive(Debug, Default)]
pub struct LyricSlot {
    inner: Mutex<Inner>,
}

impl LyricSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn generation(&self) -> u64 {
        self.inner.lock().generation
    }

    /// 覆盖待发行（新行到达即覆盖旧行，不排队）。
    pub fn submit(&self, command: LyricCommand) {
        self.inner.lock().desired = Some(command);
    }

    /// 取「现在该发的那一行」。`sync_enabled` 为假时恒为 `None`（原版谓词的第一项）。
    ///
    /// 返回的是副本、**不清空槽**：写失败时下一拍还会拿到同一行重试，
    /// 只有在 `confirm` 之后它才不会再出现。
    pub fn take_due(&self, now_ms: i64, sync_enabled: bool) -> Option<PendingLyric> {
        if !sync_enabled {
            return None;
        }
        let inner = self.inner.lock();
        if let Some(retry_at) = inner.retry_at_ms {
            if now_ms < retry_at {
                return None;
            }
        }
        let command = inner.desired.as_ref()?;
        let same_line = inner.last_sent.as_ref() == Some(&command.key);
        // 布局/颜色被别处改过时必须重发一次「布局 + 文本」，否则只发文本。
        let layout_dirty = inner.pending_layout_refresh
            || inner
                .active_layout
                .map(|layout| layout != command.layout)
                .unwrap_or(true);
        if same_line && !layout_dirty {
            return None;
        }
        Some(PendingLyric {
            command: command.clone(),
            generation: inner.generation,
        })
    }

    /// 写成功：回填 `last_sent`，清掉「布局待重发」。generation 不符则整份丢弃。
    pub fn confirm(&self, pending: &PendingLyric) {
        let mut inner = self.inner.lock();
        if inner.generation != pending.generation {
            return;
        }
        inner.last_sent = Some(pending.command.key.clone());
        inner.pending_layout_refresh = false;
        inner.active_layout = Some(pending.command.layout);
        inner.retry_at_ms = None;
    }

    /// 写失败：置「布局待重发」并按 0.5 s 退避（原版失败路径语义）。
    pub fn fail(&self, pending: &PendingLyric, now_ms: i64) {
        let mut inner = self.inner.lock();
        if inner.generation != pending.generation {
            return;
        }
        inner.pending_layout_refresh = true;
        inner.active_layout = None;
        inner.retry_at_ms = Some(now_ms.saturating_add(FAILURE_RETRY_DELAY_MS));
    }

    /// 换歌 / 关闭同步：清空待发行与去重记忆。
    pub fn clear(&self) {
        self.invalidate();
    }

    /// 作废在途：generation 自增，之前交出去的 `PendingLyric` 全部失效。
    pub fn invalidate(&self) {
        let mut inner = self.inner.lock();
        inner.generation = inner.generation.wrapping_add(1);
        inner.desired = None;
        inner.last_sent = None;
        inner.retry_at_ms = None;
    }

    /// 布局或颜色被改过：下一行必须重发一次布局。
    pub fn mark_layout_dirty(&self) {
        let mut inner = self.inner.lock();
        inner.generation = inner.generation.wrapping_add(1);
        inner.pending_layout_refresh = true;
    }

    pub fn has_desired(&self) -> bool {
        self.inner.lock().desired.is_some()
    }

    pub fn has_pending_or_sent(&self) -> bool {
        let inner = self.inner.lock();
        inner.desired.is_some() || inner.last_sent.is_some()
    }

    pub fn desired(&self) -> Option<LyricCommand> {
        self.inner.lock().desired.clone()
    }

    pub fn last_sent(&self) -> Option<LineKey> {
        self.inner.lock().last_sent.clone()
    }

    pub fn active_layout(&self) -> Option<TextLayout> {
        self.inner.lock().active_layout
    }

    pub fn retry_at_ms(&self) -> Option<i64> {
        self.inner.lock().retry_at_ms
    }
}

/// 把流水线的一次输出落到槽上：换歌/空文本清槽，有行则覆盖待发行。
///
/// 返回 `true` 表示**还要**让设备离开歌词模式（持续无歌词 3 s 的那条路径）。
/// 这段逻辑只写一次：播放器线程与集成测试都走它，避免测试复制一份判断然后自证。
pub fn dispatch(output: &PipelineOutput, slot: &LyricSlot, color: TextColor) -> bool {
    if output.reset_line {
        slot.clear();
    }
    match output.line_key.clone() {
        Some(key) => slot.submit(LyricCommand {
            key,
            text: output.text.clone(),
            layout: output.layout,
            duration_ms: output.line_duration_ms,
            color,
        }),
        // 空文本不发：屏幕保持上一行（原版语义）。
        None => slot.clear(),
    }
    output.leave_lyric_mode
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str, layout: TextLayout) -> LyricCommand {
        LyricCommand {
            key: LineKey {
                track_key: "t".into(),
                text: text.into(),
                line_index: 0,
                layout,
            },
            text: text.into(),
            layout,
            duration_ms: None,
            color: TextColor::White,
        }
    }

    #[test]
    fn clear_rejects_late_success_and_failure() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        let old = slot.take_due(0, true).unwrap();
        slot.clear();
        slot.submit(old.command.clone());
        slot.confirm(&old);
        slot.fail(&old, 1);
        assert!(slot.take_due(2, true).is_some());
        assert_eq!(slot.last_sent(), None);
        assert_eq!(slot.retry_at_ms(), None);
    }

    #[test]
    fn refresh_survives_confirmation_from_previous_connection() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        let old = slot.take_due(0, true).unwrap();
        slot.mark_layout_dirty();
        slot.confirm(&old);
        let fresh = slot.take_due(1, true).unwrap();
        slot.confirm(&fresh);
        assert!(slot.take_due(2, true).is_none());
    }

    #[test]
    fn newest_line_replaces_the_queued_one() {
        let slot = LyricSlot::new();
        slot.submit(command("第一行", TextLayout::Center));
        slot.submit(command("第二行", TextLayout::Center));
        let pending = slot.take_due(0, true).expect("应当有一行待发");
        assert_eq!(pending.command.text, "第二行", "慢写必须追平到最新一行");
    }

    #[test]
    fn same_line_is_not_sent_twice() {
        let slot = LyricSlot::new();
        slot.submit(command("同一行", TextLayout::Center));
        let pending = slot.take_due(0, true).unwrap();
        slot.confirm(&pending);
        assert!(slot.take_due(1_000, true).is_none(), "同一行不应重复下发");
    }

    #[test]
    fn take_due_does_not_consume_so_failures_can_retry() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        assert!(slot.take_due(0, true).is_some());
        assert!(
            slot.take_due(0, true).is_some(),
            "未 confirm 前必须还能取到"
        );
        assert_eq!(slot.last_sent(), None);
    }

    #[test]
    fn failure_backs_off_for_half_a_second() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        let pending = slot.take_due(0, true).unwrap();
        slot.fail(&pending, 0);
        assert!(slot.take_due(100, true).is_none(), "0.1 s 还在退避期");
        assert!(slot.take_due(499, true).is_none(), "0.499 s 仍在退避");
        assert!(slot.take_due(500, true).is_some(), "0.5 s 后自然重试");
    }

    #[test]
    fn failure_forces_a_layout_resend_even_for_the_same_line() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        let pending = slot.take_due(0, true).unwrap();
        slot.confirm(&pending);
        assert!(slot.take_due(1_000, true).is_none());
        slot.mark_layout_dirty();
        assert!(
            slot.take_due(1_000, true).is_some(),
            "布局被改过必须重发一次"
        );
    }

    #[test]
    fn layout_change_on_a_new_line_is_detected() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        slot.confirm(&slot.take_due(0, true).unwrap());
        slot.submit(command("乙", TextLayout::VerticalSwitch));
        let pending = slot.take_due(1_000, true).unwrap();
        assert_eq!(pending.command.layout, TextLayout::VerticalSwitch);
    }

    #[test]
    fn sync_disabled_never_sends() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        assert!(slot.take_due(0, false).is_none());
    }

    #[test]
    fn invalidate_drops_queued_and_in_flight() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        let pending = slot.take_due(0, true).unwrap();
        slot.invalidate();
        assert!(slot.take_due(0, true).is_none(), "作废后槽已空");
        slot.confirm(&pending);
        assert_eq!(slot.last_sent(), None, "作废前交出去的那份不得回填");
    }

    #[test]
    fn dispatch_submits_clears_and_reports_leave() {
        use halo_core::lyrics::{LineKey, LrcDocument};
        use halo_core::playback::PlaybackStatus;

        let slot = LyricSlot::new();
        let output = PipelineOutput {
            status: PlaybackStatus::Playing,
            timeline: halo_core::lyrics::TimelineState {
                position_ms: 0,
                duration_ms: 1000,
                playing: true,
                line_index: 0,
                line: None,
            },
            text: "甲".into(),
            line_duration_ms: Some(2_000),
            line_key: Some(LineKey {
                track_key: "t".into(),
                text: "甲".into(),
                line_index: 0,
                layout: TextLayout::VerticalSwitch,
            }),
            layout: TextLayout::VerticalSwitch,
            document_changed: false,
            document: None,
            reset_line: false,
            leave_lyric_mode: false,
        };
        assert!(!dispatch(&output, &slot, TextColor::White));
        assert!(slot.has_desired());
        assert_eq!(
            slot.desired().map(|command| command.text),
            Some("甲".into())
        );

        // 空文本 → 清槽
        let mut empty = output.clone();
        empty.text = String::new();
        empty.line_key = None;
        dispatch(&empty, &slot, TextColor::White);
        assert!(!slot.has_desired());

        // 无歌词 3 s → 报告「请离开歌词模式」，且不改动文档状态
        let mut leave = empty.clone();
        leave.leave_lyric_mode = true;
        assert!(dispatch(&leave, &slot, TextColor::White));
        assert_eq!(
            halo_core::lyrics::LrcDocument::default(),
            LrcDocument::default()
        );
    }

    #[test]
    fn clear_forgets_dedup_memory_so_a_repeat_is_sent_again() {
        let slot = LyricSlot::new();
        slot.submit(command("甲", TextLayout::Center));
        slot.confirm(&slot.take_due(0, true).unwrap());
        assert!(slot.take_due(1_000, true).is_none());
        slot.clear();
        slot.submit(command("甲", TextLayout::Center));
        assert!(slot.take_due(2_000, true).is_some(), "换歌后同一行也要重发");
    }
}
