//! 酷我音乐适配器（spec §10 / §11）。
//!
//! 来源：`reports/spec_players.md` §10（命名共享内存布局、双读校验、控制指令表）、
//! §11（0.2 s 轮询节奏），原版 `players/kuwo.py`（`parse_kuwo_shared_memory`、
//! `_read_shared_memory`、`_NATIVE_COMMANDS`）与 `players/desktop.py`（窗口消息）。
//!
//! 读取走酷我 PlayerCore 自己发布的**命名共享内存**（`kwplayobject.section`），
//! 不是扫描进程内存；控制走它注册过的窗口消息。两条通道都不写设备、不激活窗口，
//! 也绝不发全局按键。

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};

/// 共享内存名（原版 `_MAPPING_NAME`）。
pub const MAPPING_NAME: &str = "kwplayobject.section";

/// 轮询间隔（spec §11：酷我 0.2 s）。
pub const POLL_INTERVAL_SECONDS: f64 = 0.2;

/// 酷我主窗口类名（原版 `players/exclusive.py::PLAYER_WINDOW_CLASSES`）。
pub const WINDOW_CLASS: &str = "kwmusicmaindlg";

/// 进程名（原版 `_PROCESS_KEYS`）。
pub const PROCESS_NAME: &str = "kwmusic.exe";

/// 原生指令表：`(hotkey_id, virtual_key)`，原版 `_NATIVE_COMMANDS` 逐字移植。
pub const COMMAND_PAUSE: (usize, u32) = (50171, 179);
pub const COMMAND_CONTINUE: (usize, u32) = (50171, 179);
pub const COMMAND_NEXT: (usize, u32) = (50173, 176);
pub const COMMAND_PREVIOUS: (usize, u32) = (50174, 177);

/// `WM_COPYDATA` 的 dwData；原版暂停专用通道。
pub const COPY_DATA_PAUSE: usize = 1150;

/// 暂停指令的 UTF-16 payload（原版字符串逐字一致）。
pub const COPY_DATA_PAUSE_PAYLOAD: &str = "kuwo://openapi/playcontrol?cmd=pause";

/// 共享内存播放记录。字段顺序即内存布局，见 spec §10。
pub mod section {
    use std::fmt;

    use crate::base::PlaybackStatus;

    /// 读取长度（原版 `_MAPPING_READ_SIZE`）。
    pub const SIZE: usize = 1896;

    /// 三个文字字段的起始偏移与长度。
    const ARTIST_OFFSET: usize = 76;
    const TITLE_OFFSET: usize = 588;
    const ALBUM_OFFSET: usize = 1100;
    const TEXT_LENGTH: usize = 512;

    #[derive(Debug, Clone, PartialEq)]
    pub struct KuwoSection {
        pub rate: f32,
        pub volume: u32,
        pub artist: String,
        pub title: String,
        pub album: String,
        pub duration_ms: i64,
        pub native_status: u32,
        pub position_ms: i64,
        pub song_id: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum SectionError {
        /// 数据不足 1896 字节。
        TooShort,
        /// 两次读取之间内容变化：正在切歌。
        Switching,
        /// 文字字段没有 NUL 结束符。
        TextNotTerminated,
        /// rate 不是有限值或超出 0.1..=8。
        InvalidRate,
        /// 音量 > 100。
        InvalidVolume,
        /// 时长 / 位置超出上限，或位置比时长多出 5 s 以上。
        InvalidPosition,
        /// 状态码不在 0..=5。
        InvalidStatus,
        /// 标题为空：还没有播放任何歌曲。
        NoTrack,
    }

    impl SectionError {
        /// 面向用户的中文文案；与原版一致的两条固定提示单独给出。
        pub fn message(&self) -> &'static str {
            match self {
                Self::TooShort => "酷我共享信息不完整",
                Self::Switching => "酷我正在切换歌曲",
                Self::TextNotTerminated => "酷我共享信息的文字字段未结束",
                Self::InvalidRate
                | Self::InvalidVolume
                | Self::InvalidPosition
                | Self::InvalidStatus => "当前酷我版本的共享信息格式不兼容",
                Self::NoTrack => "请先在酷我音乐中播放一首歌曲",
            }
        }
    }

    impl fmt::Display for SectionError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str(self.message())
        }
    }

    fn u32_at(data: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ])
    }

    fn fixed_text(data: &[u8], offset: usize, length: usize) -> Result<String, SectionError> {
        let raw = &data[offset..offset + length];
        let Some(end) = raw.iter().position(|byte| *byte == 0) else {
            return Err(SectionError::TextNotTerminated);
        };
        Ok(crate::support::decode_text(&raw[..end]).trim().to_string())
    }

    /// 解析一份共享内存镜像。所有校验与 spec §10 的六项一致。
    pub fn parse(data: &[u8]) -> Result<KuwoSection, SectionError> {
        if data.len() < SIZE {
            return Err(SectionError::TooShort);
        }
        let rate = f32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        if !rate.is_finite() || !(0.1..=8.0).contains(&rate) {
            return Err(SectionError::InvalidRate);
        }
        let volume = u32_at(data, 4);
        if volume > 100 {
            return Err(SectionError::InvalidVolume);
        }
        let artist = fixed_text(data, ARTIST_OFFSET, TEXT_LENGTH)?;
        let title = fixed_text(data, TITLE_OFFSET, TEXT_LENGTH)?;
        let album = fixed_text(data, ALBUM_OFFSET, TEXT_LENGTH)?;
        let duration = u32_at(data, 1624) as i64;
        let status = u32_at(data, 1888);
        let position = u32_at(data, 1892) as i64;
        const MAX_SPAN_MS: i64 = 86_400_000;
        if duration > MAX_SPAN_MS
            || position > MAX_SPAN_MS
            || (duration != 0 && position > duration + 5_000)
            || status > 5
        {
            return Err(SectionError::InvalidPosition);
        }
        if title.is_empty() {
            return Err(SectionError::NoTrack);
        }
        let position = if duration != 0 {
            position.min(duration)
        } else {
            position
        };
        Ok(KuwoSection {
            rate,
            volume,
            artist,
            title,
            album,
            duration_ms: duration,
            native_status: status,
            position_ms: position,
            song_id: None,
        })
    }

    /// 双读一致性校验（原版：两次读取的 76..1612 与 1624..1628 必须相同）。
    pub fn parse_stable(first: &[u8], second: &[u8]) -> Result<KuwoSection, SectionError> {
        if first.len() < SIZE || second.len() < SIZE {
            return Err(SectionError::TooShort);
        }
        if first[76..1612] != second[76..1612] || first[1624..1628] != second[1624..1628] {
            return Err(SectionError::Switching);
        }
        parse(second)
    }

    /// 原生状态码 → 契约状态（3 = 播放，4 = 暂停，其余停止）。
    pub fn status_of(native_status: u32) -> PlaybackStatus {
        match native_status {
            3 => PlaybackStatus::Playing,
            4 => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        }
    }
}

/// 酷我适配器。只读共享内存；控制消息按需发给唯一的主窗口。
pub struct KuwoPlayer {
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    last: PlayerSnapshot,
    closed: bool,
}

impl Default for KuwoPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl KuwoPlayer {
    pub fn new() -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        Self {
            clock,
            throttle,
            last: PlayerSnapshot::unavailable("kuwo", "酷我音乐尚未连接"),
            closed: false,
        }
    }

    /// 把一份解析成功的记录转成快照。
    pub fn snapshot_from(section: &section::KuwoSection) -> PlayerSnapshot {
        PlayerSnapshot {
            status: section::status_of(section.native_status),
            track: TrackInfo {
                title: section.title.clone(),
                artist: section.artist.clone(),
                album: section.album.clone(),
                artwork_url: String::new(),
                artwork: None,
            },
            position_ms: section.position_ms,
            duration_ms: section.duration_ms,
            rate: f64::from(section.rate),
            lrc_text: String::new(),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: "kuwo".to_string(),
            error: None,
        }
    }

    /// 读一次共享内存（含双读校验）。任何失败都返回可展示的错误快照。
    pub fn read_snapshot() -> PlayerSnapshot {
        #[cfg(windows)]
        {
            if crate::win32::process_ids(PROCESS_NAME).is_empty() {
                return PlayerSnapshot::unavailable(
                    "kuwo",
                    "未找到酷我音乐，请先打开酷我音乐并播放歌曲",
                );
            }
            let Some(first) = crate::win32::named_shared_bytes(MAPPING_NAME, section::SIZE) else {
                return PlayerSnapshot::unavailable("kuwo", "酷我尚未发布播放信息");
            };
            let Some(second) = crate::win32::named_shared_bytes(MAPPING_NAME, section::SIZE) else {
                return PlayerSnapshot::unavailable("kuwo", "酷我播放信息读取失败");
            };
            match section::parse_stable(&first, &second) {
                Ok(parsed) => Self::snapshot_from(&parsed),
                Err(error) => PlayerSnapshot::unavailable("kuwo", error.message()),
            }
        }
        #[cfg(not(windows))]
        {
            PlayerSnapshot::unavailable("kuwo", "酷我音乐适配仅支持 Windows")
        }
    }

    /// 找到唯一的酷我主窗口（类名 + 进程 id 双条件，且必须恰好一个）。
    #[cfg(windows)]
    fn main_window() -> Option<windows::Win32::Foundation::HWND> {
        let pids = crate::win32::process_ids(PROCESS_NAME);
        if pids.is_empty() {
            return None;
        }
        let candidates: Vec<_> = crate::win32::windows_of_class(WINDOW_CLASS)
            .into_iter()
            .filter(|window| window.visible && pids.contains(&window.pid))
            .collect();
        (candidates.len() == 1).then(|| candidates[0].hwnd())
    }

    #[cfg(windows)]
    fn control(&mut self, action: Control) -> bool {
        if self.closed {
            return false;
        }
        if action == Control::Pause && self.last.status != PlaybackStatus::Playing {
            // 已暂停时再发暂停可能把播放器唤醒，直接视为成功（原版同）。
            return true;
        }
        let Some(window) = Self::main_window() else {
            return false;
        };
        match action {
            Control::PlayPause => {
                let (id, key) = COMMAND_PAUSE;
                self.accept_control();
                crate::win32::send_hotkey(window, id, key)
            }
            Control::Pause => {
                let payload = crate::win32::utf16le_bytes(COPY_DATA_PAUSE_PAYLOAD);
                self.accept_control();
                crate::win32::send_copy_data(window, COPY_DATA_PAUSE, &payload)
            }
            Control::Next => {
                let (id, key) = COMMAND_NEXT;
                crate::win32::send_hotkey(window, id, key)
            }
            Control::Previous => {
                let (id, key) = COMMAND_PREVIOUS;
                crate::win32::send_hotkey(window, id, key)
            }
        }
    }

    /// 指令发出后下一轮必须重新采样（原版 `_accept_control`）。
    fn accept_control(&mut self) {
        self.throttle.invalidate();
        self.last.error = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    PlayPause,
    Pause,
    Next,
    Previous,
}

impl PlayerAdapter for KuwoPlayer {
    fn id(&self) -> &'static str {
        "kuwo"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return self.last.clone();
        }
        if !self.throttle.due() {
            return self.last.clone();
        }
        let started = (self.clock)();
        let snapshot = Self::read_snapshot();
        log::trace!(
            "kuwo poll in {:.1} ms: {:?}",
            ((self.clock)() - started) * 1000.0,
            snapshot.status
        );
        // 酷我没开 / 没发布播放信息时退避，别每 0.2 s 全量枚举一次进程；
        // 控制命令的 accept_control() 走 invalidate()，不受退避拖延。
        if snapshot.status == PlaybackStatus::Unavailable {
            self.throttle.store_unavailable(snapshot.clone());
        } else {
            self.throttle.store(snapshot.clone());
        }
        self.last = snapshot.clone();
        snapshot
    }

    fn play_pause(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.control(Control::PlayPause)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn pause(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.control(Control::Pause)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn previous(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.control(Control::Previous)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn next(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.control(Control::Next)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn seek(&mut self, _position_ms: u64) -> bool {
        // 酷我共享内存没有写入口；原版同样不提供 seek。
        false
    }

    fn close(&mut self) {
        self.closed = true;
        self.throttle.clear();
        self.last = PlayerSnapshot::unavailable("kuwo", "酷我音乐适配器已关闭");
    }
}

#[cfg(test)]
mod tests {
    use super::section::{self, SectionError};
    use super::*;

    fn put_text(data: &mut [u8], offset: usize, value: &str) {
        let bytes = value.as_bytes();
        data[offset..offset + bytes.len()].copy_from_slice(bytes);
        data[offset + bytes.len()] = 0;
    }

    fn sample() -> Vec<u8> {
        let mut data = vec![0u8; section::SIZE];
        data[0..4].copy_from_slice(&1.0f32.to_le_bytes());
        data[4..8].copy_from_slice(&75u32.to_le_bytes());
        put_text(&mut data, 76, "某人");
        put_text(&mut data, 588, "某首歌");
        put_text(&mut data, 1100, "某张专辑");
        data[1624..1628].copy_from_slice(&240_000u32.to_le_bytes());
        data[1888..1892].copy_from_slice(&3u32.to_le_bytes());
        data[1892..1896].copy_from_slice(&42_000u32.to_le_bytes());
        data
    }

    #[test]
    fn parses_a_complete_record() {
        let parsed = section::parse(&sample()).expect("应解析成功");
        assert_eq!(parsed.title, "某首歌");
        assert_eq!(parsed.artist, "某人");
        assert_eq!(parsed.album, "某张专辑");
        assert_eq!(parsed.duration_ms, 240_000);
        assert_eq!(parsed.position_ms, 42_000);
        assert_eq!(parsed.rate, 1.0);
        assert_eq!(
            section::status_of(parsed.native_status),
            PlaybackStatus::Playing
        );
    }

    #[test]
    fn status_codes_map_to_three_states() {
        assert_eq!(section::status_of(3), PlaybackStatus::Playing);
        assert_eq!(section::status_of(4), PlaybackStatus::Paused);
        assert_eq!(section::status_of(0), PlaybackStatus::Stopped);
        assert_eq!(section::status_of(5), PlaybackStatus::Stopped);
    }

    #[test]
    fn rejects_layouts_from_unknown_versions() {
        let mut data = sample();
        data[0..4].copy_from_slice(&9.5f32.to_le_bytes());
        assert_eq!(section::parse(&data), Err(SectionError::InvalidRate));

        let mut data = sample();
        data[4..8].copy_from_slice(&101u32.to_le_bytes());
        assert_eq!(section::parse(&data), Err(SectionError::InvalidVolume));

        let mut data = sample();
        data[1892..1896].copy_from_slice(&999_999_999u32.to_le_bytes());
        assert_eq!(section::parse(&data), Err(SectionError::InvalidPosition));

        let mut data = sample();
        data[1888..1892].copy_from_slice(&9u32.to_le_bytes());
        assert_eq!(section::parse(&data), Err(SectionError::InvalidPosition));

        let mut data = sample();
        data[588] = 0;
        assert_eq!(section::parse(&data), Err(SectionError::NoTrack));

        // 文字字段末尾没有 NUL：整段都是非零字节。
        let mut data = sample();
        for byte in &mut data[1100..1612] {
            *byte = b'a';
        }
        assert_eq!(section::parse(&data), Err(SectionError::TextNotTerminated));

        assert_eq!(section::parse(&[0u8; 10]), Err(SectionError::TooShort));
    }

    #[test]
    fn position_is_clamped_to_duration() {
        let mut data = sample();
        data[1624..1628].copy_from_slice(&30_000u32.to_le_bytes());
        data[1892..1896].copy_from_slice(&30_500u32.to_le_bytes());
        let parsed = section::parse(&data).expect("容差 5 s 内应接受");
        assert_eq!(parsed.position_ms, 30_000);
    }

    #[test]
    fn double_read_mismatch_means_switching_tracks() {
        let first = sample();
        let mut second = sample();
        put_text(&mut second, 588, "另一首");
        assert_eq!(
            section::parse_stable(&first, &second),
            Err(SectionError::Switching)
        );
        assert!(section::parse_stable(&first, &sample()).is_ok());
    }

    #[test]
    fn snapshot_carries_track_and_clock() {
        let parsed = section::parse(&sample()).unwrap();
        let snapshot = KuwoPlayer::snapshot_from(&parsed);
        assert_eq!(snapshot.player_id, "kuwo");
        assert_eq!(snapshot.track.title, "某首歌");
        assert_eq!(
            snapshot.track.key(),
            format!("{}\u{1f}{}\u{1f}某张专辑", parsed.title, parsed.artist)
        );
        assert_eq!(snapshot.position_ms, 42_000);
        assert_eq!(snapshot.duration_ms, 240_000);
        assert!(snapshot.error.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn gb18030_text_fields_are_decoded() {
        let mut data = sample();
        // “某人” 的 GB18030 编码：C4 B3 C8 CB。
        data[76..80].copy_from_slice(&[0xC4, 0xB3, 0xC8, 0xCB]);
        data[80] = 0;
        let parsed = section::parse(&data).expect("GB18030 应解码成功");
        assert_eq!(parsed.artist, "某人");
    }

    #[test]
    #[ignore = "本机未安装酷我音乐，未验证真机路径"]
    fn real_machine_reads_current_track() {
        let mut player = KuwoPlayer::new();
        for round in 0..3 {
            let snapshot = player.poll();
            println!(
                "kuwo round {round}: status={:?} title={:?} artist={:?} position={}ms duration={}ms error={:?}",
                snapshot.status,
                snapshot.track.title,
                snapshot.track.artist,
                snapshot.position_ms,
                snapshot.duration_ms,
                snapshot.error
            );
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        player.close();
    }
}
