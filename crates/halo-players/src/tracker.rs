//! 播放状态推断（原版 `players/desktop.py::PositionStatusTracker`，spec §2.7）。
//!
//! 有些适配器拿不到权威的播放状态（网易云只暴露位置与曲目、酷狗只有窗口标题），
//! 只能从「位置有没有动」推断。规则与原版逐字一致：
//!
//! * 显式状态优先（QQ 的按钮名、GSMTC 的 PlaybackStatus）；
//! * 位置动过或换歌 → `Playing`；
//! * 静止超过 `quiet_seconds` → `Paused`；
//! * 其它情况沿用上一次的状态。

use crate::base::PlaybackStatus;

/// 判定「位置动过」的阈值（原版 `>= 35 ms`）：小于它的抖动是播放器的量化误差。
pub const MOVE_THRESHOLD_MS: i64 = 35;

#[derive(Debug, Clone)]
pub struct StatusTracker {
    quiet_seconds: f64,
    last: PlaybackStatus,
    last_position_ms: i64,
    last_track_key: String,
    moved_at: f64,
}

impl Default for StatusTracker {
    fn default() -> Self {
        Self::new(0.9)
    }
}

impl StatusTracker {
    pub fn new(quiet_seconds: f64) -> Self {
        Self {
            quiet_seconds: if quiet_seconds.is_finite() && quiet_seconds > 0.0 {
                quiet_seconds
            } else {
                0.9
            },
            last: PlaybackStatus::Unavailable,
            last_position_ms: 0,
            last_track_key: String::new(),
            moved_at: 0.0,
        }
    }

    /// 换播放器/恢复默认时清空，避免上一台播放器的状态串台。
    pub fn reset(&mut self) {
        self.last = PlaybackStatus::Unavailable;
        self.last_position_ms = 0;
        self.last_track_key.clear();
        self.moved_at = 0.0;
    }

    pub fn last(&self) -> PlaybackStatus {
        self.last
    }

    /// `explicit`：播放器自己给出的状态；`now` 是调用方的单调时钟（秒）。
    pub fn update(
        &mut self,
        explicit: Option<PlaybackStatus>,
        track_key: &str,
        position_ms: i64,
        now: f64,
    ) -> PlaybackStatus {
        let moved = track_key != self.last_track_key
            || (position_ms - self.last_position_ms).abs() >= MOVE_THRESHOLD_MS;
        if moved {
            self.moved_at = now;
        }
        self.last_track_key.clear();
        self.last_track_key.push_str(track_key);
        self.last_position_ms = position_ms;

        let status = match explicit {
            Some(status) => status,
            None if moved => PlaybackStatus::Playing,
            None if now - self.moved_at >= self.quiet_seconds => PlaybackStatus::Paused,
            None => self.last,
        };
        self.last = status;
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_status_always_wins() {
        let mut tracker = StatusTracker::new(0.9);
        assert_eq!(
            tracker.update(Some(PlaybackStatus::Paused), "a\u{1f}b", 1_000, 10.0),
            PlaybackStatus::Paused
        );
        assert_eq!(
            tracker.update(Some(PlaybackStatus::Playing), "a\u{1f}b", 1_000, 10.1),
            PlaybackStatus::Playing
        );
    }

    #[test]
    fn movement_implies_playing_until_quiet_period_elapses() {
        let mut tracker = StatusTracker::new(0.9);
        assert_eq!(
            tracker.update(None, "a", 1_000, 1.0),
            PlaybackStatus::Playing
        );
        assert_eq!(
            tracker.update(None, "a", 1_100, 1.5),
            PlaybackStatus::Playing
        );
        // 位置不再变化，但还没到静止阈值 → 沿用 Playing。
        assert_eq!(
            tracker.update(None, "a", 1_100, 2.0),
            PlaybackStatus::Playing
        );
        // 上次移动在 1.5 s，2.5 s 时已静止 1.0 s → Paused。
        assert_eq!(
            tracker.update(None, "a", 1_100, 2.5),
            PlaybackStatus::Paused
        );
    }

    #[test]
    fn tiny_position_jitter_is_not_movement() {
        let mut tracker = StatusTracker::new(0.5);
        let _ = tracker.update(None, "a", 10_000, 1.0);
        // +34 ms：低于 35 ms 阈值，不算移动；静止超过 0.5 s → Paused。
        assert_eq!(
            tracker.update(None, "a", 10_034, 1.6),
            PlaybackStatus::Paused
        );
        // +35 ms：算移动 → Playing。
        assert_eq!(
            tracker.update(None, "a", 10_069, 1.7),
            PlaybackStatus::Playing
        );
    }

    #[test]
    fn track_change_counts_as_movement() {
        let mut tracker = StatusTracker::new(0.9);
        let _ = tracker.update(None, "a", 180_000, 5.0);
        assert_eq!(
            tracker.update(None, "b", 180_000, 5.2),
            PlaybackStatus::Playing
        );
    }

    #[test]
    fn missing_observation_falls_back_to_previous_state() {
        let mut tracker = StatusTracker::new(0.9);
        // 没有任何历史上、位置也没动 → 沿用初始的 Unavailable。
        assert_eq!(
            tracker.update(None, "", 0, 0.2),
            PlaybackStatus::Unavailable
        );
        tracker.reset();
        assert_eq!(tracker.last(), PlaybackStatus::Unavailable);
    }
}
