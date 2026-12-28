//! 演示播放器：无外部依赖，供 UI 与歌词流水线联调。
//!
//! 与原版 `players/demo.py` 的差别：这里自带一份真实 LRC，让「解析 → 时间轴 → 逐行下发」
//! 整条链路在没有播放器、没有设备的机器上也能端到端验证。

use std::time::Instant;

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};

/// 内置 LRC：每 5 s 一行，足够跑完整首歌的四分之一，便于目视「逐行推进」。
pub const DEMO_LRC: &str = "\
[00:00.00]Tutools-Halo 内置演示
[00:05.00]歌词流水线正在运行
[00:10.00]当前行会发到灯带屏幕上
[00:15.00]布局由歌词页选择
[00:20.00]切换到 Windows 媒体会话
[00:25.00]可以接管真实播放器
[00:30.00]洛雪音乐走本地开放 API
[00:35.00]端口默认 23330
[00:40.00]暂停时滚动布局会自动居中
[00:45.00]换歌会重置播放时钟
[00:50.00]同一行不会重复下发
[00:55.00]这就是单槽 latest-wins
";

/// 按真实时钟推进的假播放器。
#[derive(Debug)]
pub struct DemoPlayer {
    start: Instant,
    duration_ms: i64,
    playing: bool,
    position_at_pause_ms: i64,
    title: String,
    artist: String,
    seek_calls: u32,
    play_pause_calls: u32,
    pause_calls: u32,
}

impl Default for DemoPlayer {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            duration_ms: 210_000,
            playing: true,
            position_at_pause_ms: 0,
            title: "示例歌曲".to_string(),
            artist: "示例歌手".to_string(),
            seek_calls: 0,
            play_pause_calls: 0,
            pause_calls: 0,
        }
    }
}

impl DemoPlayer {
    pub fn seek_calls(&self) -> u32 {
        self.seek_calls
    }

    pub fn play_pause_calls(&self) -> u32 {
        self.play_pause_calls
    }

    pub fn pause_calls(&self) -> u32 {
        self.pause_calls
    }

    fn position_ms(&self) -> i64 {
        if !self.playing {
            return self.position_at_pause_ms;
        }
        let elapsed = self.start.elapsed().as_millis() as i64 + self.position_at_pause_ms;
        elapsed.min(self.duration_ms)
    }

    fn toggle(&mut self) {
        if self.playing {
            self.position_at_pause_ms = self.position_ms();
            self.playing = false;
        } else {
            self.start = Instant::now();
            self.playing = true;
        }
    }
}

impl PlayerAdapter for DemoPlayer {
    fn id(&self) -> &'static str {
        "demo"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        PlayerSnapshot {
            status: if self.playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            },
            track: TrackInfo {
                title: self.title.clone(),
                artist: self.artist.clone(),
                album: "内置演示".to_string(),
                artwork_url: String::new(),
                artwork: None,
            },
            position_ms: self.position_ms(),
            duration_ms: self.duration_ms,
            rate: 1.0,
            lrc_text: DEMO_LRC.to_string(),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: "demo".to_string(),
            error: None,
        }
    }

    fn play_pause(&mut self) -> bool {
        self.play_pause_calls += 1;
        self.toggle();
        true
    }

    /// 只有确实在播放时才暂停；已暂停直接返回 false 且不发命令（契约 #1）。
    fn pause(&mut self) -> bool {
        self.pause_calls += 1;
        if !self.playing {
            return false;
        }
        self.toggle();
        true
    }

    fn previous(&mut self) -> bool {
        self.position_at_pause_ms = 0;
        self.start = Instant::now();
        true
    }

    fn next(&mut self) -> bool {
        self.position_at_pause_ms = 0;
        self.start = Instant::now();
        true
    }

    fn seek(&mut self, position_ms: u64) -> bool {
        self.seek_calls += 1;
        self.position_at_pause_ms = position_ms as i64;
        self.start = Instant::now();
        true
    }

    fn close(&mut self) {
        self.playing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_reports_playing_with_builtin_lrc() {
        let mut player = DemoPlayer::default();
        let snapshot = player.poll();
        assert_eq!(snapshot.status, PlaybackStatus::Playing);
        assert!(snapshot.lrc_text.contains("[00:05.00]"));
        assert_eq!(snapshot.player_id, "demo");
        assert_eq!(snapshot.rate, 1.0);
    }

    /// 契约 #1：已暂停的播放器上调用 pause() 必须返回 false 且不改变状态。
    #[test]
    fn pause_on_paused_player_returns_false_and_sends_nothing() {
        let mut player = DemoPlayer::default();
        assert!(player.pause());
        assert_eq!(player.pause_calls(), 1);
        let paused_at = player.poll().position_ms;
        assert!(!player.pause());
        assert_eq!(player.pause_calls(), 2);
        assert_eq!(player.poll().position_ms, paused_at);
        assert_eq!(player.poll().status, PlaybackStatus::Paused);
    }
}
