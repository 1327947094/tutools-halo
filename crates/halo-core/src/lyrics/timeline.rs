//! 播放时钟与歌词同步（对照 src_py/lyrics__timeline.py，计划 §2）。

use std::sync::Arc;
use std::time::Instant;

use crate::lyrics::lrc::{LrcDocument, LyricLine};

/// 向后抖动容差：750 ms。
pub const BACKWARD_JITTER_TOLERANCE_MS: i64 = 750;
/// 单次更新的最大向后修正量：20 ms。
pub const MAX_BACKWARD_CORRECTION_PER_UPDATE_MS: i64 = 20;

/// 播放中位置突然超前超过这个量，视为用户拖动进度条，直接采信上报值。
///
/// 播放器轮询间隔 100 ms，正常读取滞后远小于 1 s；不设这个门，向前拖动
/// 会被「继续外推」吞掉，要等外推追上跳转点才恢复（可能几分钟）。
pub const FORWARD_SEEK_THRESHOLD_MS: i64 = 1_000;

/// 可注入的时钟源，便于单测。
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// 单调时钟。
#[derive(Debug, Default)]
pub struct MonotonicClock {
    origin: parking_lot::Mutex<Option<Instant>>,
}

impl Clock for MonotonicClock {
    fn now_ms(&self) -> i64 {
        let mut guard = self.origin.lock();
        let origin = guard.get_or_insert_with(Instant::now);
        origin.elapsed().as_millis() as i64
    }
}

/// 播放时钟：外推 + 抖动抑制。
pub struct PlaybackClock {
    clock: Arc<dyn Clock>,
    inner: parking_lot::Mutex<ClockState>,
}

#[derive(Debug, Clone)]
struct ClockState {
    position_ms: i64,
    duration_ms: i64,
    playing: bool,
    rate: f64,
    reported_position_ms: Option<i64>,
    captured_at_ms: i64,
}

impl PlaybackClock {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        let captured_at_ms = clock.now_ms();
        Self {
            clock,
            inner: parking_lot::Mutex::new(ClockState {
                position_ms: 0,
                duration_ms: 0,
                playing: false,
                rate: 1.0,
                reported_position_ms: None,
                captured_at_ms,
            }),
        }
    }

    pub fn update(&self, position_ms: i64, duration_ms: i64, playing: bool, rate: f64) {
        let now = self.clock.now_ms();
        let reported = position_ms.max(0);
        let mut state = self.inner.lock();
        let elapsed = if state.playing {
            ((now - state.captured_at_ms) as f64 * state.rate) as i64
        } else {
            0
        };
        let projected = state.position_ms + elapsed;
        let next = if playing && state.playing {
            if Some(reported) == state.reported_position_ms {
                // 位置没变：读取卡顿，继续外推。
                projected
            } else if reported < projected {
                let behind = projected - reported;
                if behind <= BACKWARD_JITTER_TOLERANCE_MS {
                    // 小幅回退：每步最多校 20 ms，避免时间轴抖动。
                    std::cmp::max(
                        state.position_ms,
                        projected - MAX_BACKWARD_CORRECTION_PER_UPDATE_MS,
                    )
                } else {
                    // 向后拖动：外推值已不可信，直接采信上报值。
                    reported
                }
            } else if reported - projected >= FORWARD_SEEK_THRESHOLD_MS {
                // 向前拖动：同上，直接采信。
                reported
            } else {
                // 小幅超前视为读取时序抖动，继续用外推值。
                projected
            }
        } else {
            reported
        };
        state.position_ms = next.max(0);
        state.duration_ms = duration_ms.max(0);
        state.playing = playing;
        state.rate = rate.max(0.1);
        state.reported_position_ms = Some(reported);
        state.captured_at_ms = now;
    }

    /// 当前 (position, duration, playing)。
    pub fn current(&self) -> (i64, i64, bool) {
        let state = self.inner.lock();
        let mut position = state.position_ms;
        if state.playing {
            let elapsed = ((self.clock.now_ms() - state.captured_at_ms) as f64 * state.rate) as i64;
            position += elapsed;
        }
        if state.duration_ms > 0 {
            position = std::cmp::min(position, state.duration_ms);
        }
        (position, state.duration_ms, state.playing)
    }

    pub fn reset(&self) {
        let mut state = self.inner.lock();
        state.position_ms = 0;
        state.duration_ms = 0;
        state.playing = false;
        state.rate = 1.0;
        state.reported_position_ms = None;
        state.captured_at_ms = self.clock.now_ms();
    }
}

/// 一次同步结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineState {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub playing: bool,
    pub line_index: i64,
    pub line: Option<LyricLine>,
}

/// 歌词同步器。
pub struct LyricSynchronizer {
    document: LrcDocument,
    offset_ms: i64,
    clock: PlaybackClock,
}

impl LyricSynchronizer {
    pub fn new(document: LrcDocument, offset_ms: i64, clock: Arc<dyn Clock>) -> Self {
        Self {
            document,
            offset_ms: clamp_offset(offset_ms),
            clock: PlaybackClock::new(clock),
        }
    }

    pub fn set_document(&mut self, document: LrcDocument) {
        self.document = document;
    }

    pub fn set_offset(&mut self, offset_ms: i64) {
        self.offset_ms = clamp_offset(offset_ms);
    }

    pub fn update_playback(&self, position_ms: i64, duration_ms: i64, playing: bool, rate: f64) {
        self.clock.update(position_ms, duration_ms, playing, rate);
    }

    pub fn reset_playback(&self) {
        self.clock.reset();
    }

    pub fn state(&self) -> TimelineState {
        let (position_ms, duration_ms, playing) = self.clock.current();
        let index = self.document.line_index_at(position_ms, self.offset_ms);
        let line = self.document.line_at(index).cloned();
        TimelineState {
            position_ms,
            duration_ms,
            playing,
            line_index: index,
            line,
        }
    }

    pub fn document(&self) -> &LrcDocument {
        &self.document
    }
}

fn clamp_offset(value: i64) -> i64 {
    value.clamp(-10000, 10000)
}
