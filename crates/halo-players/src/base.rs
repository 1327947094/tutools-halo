//! 播放器适配器契约（计划 §3.4，契约 #1 与 #11）。
//!
//! 与 Python 原版的对应关系见 `reports/spec_players.md` §1/§11：
//! `PlayerSnapshot` 的字段是原版 `players/base.py` 的直接移植，
//! controller 的快照处理（`spec_lyrics_ui.md` §4.6）依赖其中的
//! `status` / `track` / `lyric_line` / `lrc_text` / `lrc_invalidated`。
//!
//! `PlaybackStatus` 定义在 `halo-core::playback`（歌词流水线也要用同一份），
//! 这里只做 re-export，避免两个 crate 各写一个枚举然后慢慢漂移。

pub use halo_core::playback::PlaybackStatus;

use std::sync::Arc;

use halo_core::playback::track_key;

/// 曲目信息。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork_url: String,
    /// 播放器直接给的封面字节（GSMTC 缩略图）。有值时优先于 `artwork_url`，
    /// 解码与缩放交给上层（`halo-app::artwork`）。
    pub artwork: Option<Arc<[u8]>>,
}

impl TrackInfo {
    /// 换歌判定键，对应原版 `track.key`；实现见 `halo_core::playback::track_key`。
    pub fn key(&self) -> String {
        track_key(&self.title, &self.artist, &self.album)
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.artist.is_empty() && self.album.is_empty()
    }

    /// 转成流水线输入用的纯数据三元组。
    pub fn parts(&self) -> (&str, &str, &str) {
        (&self.title, &self.artist, &self.album)
    }
}

/// 一次播放器轮询快照。失败填 `error` 字段，**永不 panic**。
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerSnapshot {
    pub status: PlaybackStatus,
    pub track: TrackInfo,
    /// 当前播放位置（毫秒）。
    pub position_ms: i64,
    pub duration_ms: i64,
    /// 播放速率，正常为 1.0。
    pub rate: f64,
    /// 播放器自己给出的整份 LRC 文本（洛雪 `/lyric-all`、以后酷狗 KRC 解码结果）。
    pub lrc_text: String,
    /// 播放器直接给出的当前歌词行；非空时优先于时间轴（原版 sentinel line_index = -1）。
    pub lyric_line: String,
    /// 播放器明确表示「上一份 LRC 已失效」。
    pub lrc_invalidated: bool,
    /// 适配器 id：`demo` / `lxmusic` / `windows`。
    pub player_id: String,
    pub error: Option<String>,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Unavailable,
            track: TrackInfo::default(),
            position_ms: 0,
            duration_ms: 0,
            rate: 1.0,
            lrc_text: String::new(),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: String::new(),
            error: None,
        }
    }
}

impl PlayerSnapshot {
    pub fn playing(&self) -> bool {
        self.status.is_playing()
    }

    pub fn track_key(&self) -> String {
        self.track.key()
    }

    pub fn title(&self) -> &str {
        &self.track.title
    }

    pub fn artist(&self) -> &str {
        &self.track.artist
    }

    /// 不可用快照的唯一构造点：所有适配器失败路径都走这里，保证文案一致。
    pub fn unavailable(player_id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status: PlaybackStatus::Unavailable,
            player_id: player_id.into(),
            error: Some(message.into()),
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub struct LiveTimeline {
    pub track_id: String,
    pub document: Arc<halo_core::lyrics::lrc::LrcDocument>,
    pub current: Option<usize>,
    pub line_duration_ms: Option<i64>,
}

/// 播放器适配器。
pub trait PlayerAdapter: Send {
    fn id(&self) -> &'static str;

    fn poll(&mut self) -> PlayerSnapshot;

    /// 实时来源提供的整曲时间轴及当前行，不依赖本地播放时钟。
    fn live_timeline(&self) -> Option<&LiveTimeline> {
        None
    }

    fn play_pause(&mut self) -> bool;

    /// 默认实现必须返回 false：绝不能用 toggle 冒充 pause，
    /// 否则关窗瞬间会把已暂停的播放器唤醒（契约 #1）。
    fn pause(&mut self) -> bool {
        false
    }

    fn previous(&mut self) -> bool;

    fn next(&mut self) -> bool;

    fn seek(&mut self, position_ms: u64) -> bool;

    fn close(&mut self);
}

/// 快照 → 流水线输入。放在这里而不是流水线里，是因为 `halo-core` 不能依赖播放器 crate。
impl From<&PlayerSnapshot> for halo_core::lyrics::pipeline::PlaybackInput {
    fn from(snapshot: &PlayerSnapshot) -> Self {
        Self {
            title: snapshot.track.title.clone(),
            artist: snapshot.track.artist.clone(),
            album: snapshot.track.album.clone(),
            position_ms: snapshot.position_ms,
            duration_ms: snapshot.duration_ms,
            rate: snapshot.rate,
            status: snapshot.status,
            lrc_text: snapshot.lrc_text.clone(),
            lyric_line: snapshot.lyric_line.clone(),
            lrc_invalidated: snapshot.lrc_invalidated,
        }
    }
}

/// 冲突播放器关闭策略：保留强杀但默认关闭（计划 D3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConflictPolicy {
    /// 只发 WM_CLOSE（默认）。
    #[default]
    RequestClose,
    /// 强杀（设置页显式勾选后才允许）。
    Terminate,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_key_is_empty_only_when_all_fields_are_empty() {
        assert_eq!(TrackInfo::default().key(), "");
        let only_artist = TrackInfo {
            artist: "某人".into(),
            ..Default::default()
        };
        assert!(!only_artist.key().is_empty());
    }

    #[test]
    fn track_key_does_not_collide_on_field_boundaries() {
        let a = TrackInfo {
            title: "AB".into(),
            artist: "C".into(),
            ..Default::default()
        };
        let b = TrackInfo {
            title: "A".into(),
            artist: "BC".into(),
            ..Default::default()
        };
        assert_ne!(a.key(), b.key());
    }

    #[test]
    fn default_snapshot_is_unavailable_with_rate_one() {
        let snapshot = PlayerSnapshot::default();
        assert_eq!(snapshot.status, PlaybackStatus::Unavailable);
        assert_eq!(snapshot.rate, 1.0);
        assert!(!snapshot.playing());
        assert!(snapshot.error.is_none());
    }

    #[test]
    fn unavailable_sets_status_player_and_error() {
        let snapshot = PlayerSnapshot::unavailable("lxmusic", "未连接");
        assert_eq!(snapshot.status, PlaybackStatus::Unavailable);
        assert_eq!(snapshot.player_id, "lxmusic");
        assert_eq!(snapshot.error.as_deref(), Some("未连接"));
    }

    /// `PlaybackStatus` 必须与 core 里那一份是同一个类型（不是同名不同型）。
    #[test]
    fn playback_status_comes_from_core() {
        let core_status: halo_core::playback::PlaybackStatus = PlaybackStatus::Playing;
        assert_eq!(core_status, PlaybackStatus::Playing);
    }
}
