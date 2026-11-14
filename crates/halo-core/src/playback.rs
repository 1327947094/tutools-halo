//! 播放状态与换歌键：播放器适配器与歌词流水线共用的一份定义。
//!
//! 放在 `halo-core` 而不是 `halo-players` 的原因：歌词流水线是纯逻辑、不能依赖
//! 播放器 crate（`halo-players` 反过来依赖 `halo-core`）。两边各写一份
//! `PlaybackStatus` 迟早会漂移，所以只在 core 定义一次，players 只做 re-export。

/// 播放状态（原版 `players/base.py::PlaybackStatus`，取值逐字对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackStatus {
    /// 拿不到播放器 / 适配器关闭。
    #[default]
    Unavailable,
    Stopped,
    Paused,
    Playing,
}

impl PlaybackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            PlaybackStatus::Unavailable => "unavailable",
            PlaybackStatus::Stopped => "stopped",
            PlaybackStatus::Paused => "paused",
            PlaybackStatus::Playing => "playing",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "unavailable" => PlaybackStatus::Unavailable,
            "stopped" => PlaybackStatus::Stopped,
            "paused" => PlaybackStatus::Paused,
            "playing" => PlaybackStatus::Playing,
            _ => return None,
        })
    }

    pub fn is_playing(self) -> bool {
        matches!(self, PlaybackStatus::Playing)
    }

    /// `Playing | Paused`：媒体会话确实停在一首歌上。
    pub fn is_active(self) -> bool {
        matches!(self, PlaybackStatus::Playing | PlaybackStatus::Paused)
    }
}

/// 换歌判定键，对应原版 `track.key`。
///
/// 三个字段都空时返回空串（原版同样把「无曲目」当空键），否则用 `\u{1f}` 分隔 ——
/// 分隔符是必须的：否则 "AB"+"C" 与 "A"+"BC" 会撞键，换歌检测就会漏掉一次。
pub fn track_key(title: &str, artist: &str, album: &str) -> String {
    if title.is_empty() && artist.is_empty() && album.is_empty() {
        return String::new();
    }
    format!("{title}\u{1f}{artist}\u{1f}{album}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_status_round_trips_through_str() {
        for status in [
            PlaybackStatus::Unavailable,
            PlaybackStatus::Stopped,
            PlaybackStatus::Paused,
            PlaybackStatus::Playing,
        ] {
            assert_eq!(PlaybackStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(
            PlaybackStatus::parse("PLAYING"),
            Some(PlaybackStatus::Playing)
        );
        assert_eq!(PlaybackStatus::parse("bogus"), None);
    }

    #[test]
    fn only_playing_is_playing_and_playing_or_paused_is_active() {
        assert!(PlaybackStatus::Playing.is_playing());
        assert!(!PlaybackStatus::Paused.is_playing());
        assert!(PlaybackStatus::Paused.is_active());
        assert!(!PlaybackStatus::Unavailable.is_active());
    }

    #[test]
    fn track_key_is_empty_only_when_all_fields_are_empty() {
        assert_eq!(track_key("", "", ""), "");
        assert!(!track_key("", "某人", "").is_empty());
    }

    #[test]
    fn track_key_does_not_collide_on_field_boundaries() {
        assert_ne!(track_key("AB", "C", ""), track_key("A", "BC", ""));
    }
}
