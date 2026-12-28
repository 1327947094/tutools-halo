//! 酷狗音乐适配器（spec §7 / §11）。
//!
//! 来源：reports/spec_players.md §7（KRC 格式、歌词目录、缓存命名与版本后缀）、
//! §11（0.35 s 媒体刷新 / 6 s UIA 刷新）；原版 players/kugou.py。
//!
//! 播放信息走 GSMTC（原版的多条 UIA 控制通道只用系统媒体会话兜底），
//! 歌词走本地 KRC 文件：先解密 KRC，再按「歌手 - 歌名 + 版本后缀」匹配缓存文件。
//! 酷狗未运行或没有可用媒体会话时返回 Unavailable，不启动任何进程。

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot};
use crate::support;
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};
use crate::tracker::StatusTracker;
use std::collections::HashMap;
use std::path::PathBuf;

/// 进程名（原版 players/exclusive.py::_PROCESS_KEYS）。
pub const PROCESS_NAME: &str = "kugou.exe";
/// 主窗口类名。
pub const WINDOW_CLASS: &str = "kugou_ui";
/// 媒体信息轮询间隔（spec §11：酷狗 0.35 s）。
pub const POLL_INTERVAL_SECONDS: f64 = 0.35;
/// 判定暂停的静止时长。
pub const QUIET_SECONDS: f64 = 0.9;

/// KRC 魔数（原版 decode_krc_bytes）。
pub const KRC_MAGIC: &[u8; 4] = b"krc1";
/// KRC 的 16 字节异或密钥。
pub const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

/// KRC 解码错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KrcError {
    NotKrc,
    InflateFailed,
    NotUtf8,
}

impl KrcError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotKrc => "不是 KRC 歌词文件",
            Self::InflateFailed => "KRC 歌词解压失败",
            Self::NotUtf8 => "KRC 歌词不是合法 UTF-8",
        }
    }
}

/// 解密并解压 KRC 正文（无魔数校验；调用方负责 strip）。
pub fn decode_krc_payload(encrypted: &[u8]) -> Result<Vec<u8>, KrcError> {
    let decoded: Vec<u8> = encrypted
        .iter()
        .enumerate()
        .map(|(index, byte)| byte ^ KRC_KEY[index % KRC_KEY.len()])
        .collect();
    let text = support::inflate_zlib(&decoded).map_err(|_| KrcError::InflateFailed)?;
    Ok(text)
}

/// 解析 KRC 的 [start,dur] 行，删除 <a,b,c> 逐字标签，输出标准 LRC。
pub fn krc_to_lrc(content: &str) -> Option<String> {
    let mut lines = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let header = &rest[..close];
        let Some((start, _duration)) = header.split_once(',') else {
            continue;
        };
        if start.is_empty() || !start.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(start) = start.parse::<i64>() else {
            continue;
        };
        let body = strip_word_tags(&rest[close + 1..]);
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        lines.push(format!("{}{}", support::timestamp(start), body));
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn strip_word_tags(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            if let Some(length) = kugou_tag_length(&bytes[index..]) {
                index += length;
                continue;
            }
        }
        let width = if bytes[index] < 0x80 {
            1
        } else if bytes[index] < 0xE0 {
            2
        } else if bytes[index] < 0xF0 {
            3
        } else {
            4
        };
        let end = (index + width).min(bytes.len());
        output.push_str(&text[index..end]);
        index = end;
    }
    output
}

/// <起始,时长,0> 形式的三段标签。
fn kugou_tag_length(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let mut index = 1usize;
    let mut groups = 0;
    while groups < 3 {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
        groups += 1;
        if groups == 3 {
            return (index < bytes.len() && bytes[index] == b'>').then_some(index + 1);
        }
        if index >= bytes.len() || bytes[index] != b',' {
            return None;
        }
        index += 1;
    }
    None
}

/// 解析标准 LRC（支持 [mm:ss.xx]、[mm:ss.xxx]、[h:mm:ss] 与一行多标签）。
pub fn parse_lrc(content: &str) -> Vec<(i64, String)> {
    let mut lines = Vec::new();
    for raw in content.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(close) = stripped.find(']') else {
                break;
            };
            let header = &stripped[..close];
            if let Some(ms) = lrc_timestamp(header) {
                stamps.push(ms);
            }
            rest = &stripped[close + 1..];
        }
        let body = rest.trim();
        if stamps.is_empty() || body.is_empty() {
            continue;
        }
        for stamp in stamps {
            lines.push((stamp, body.to_string()));
        }
    }
    lines.sort_by_key(|(ms, _)| *ms);
    lines
}

fn lrc_timestamp(header: &str) -> Option<i64> {
    let parts: Vec<&str> = header.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [minutes, seconds] => (0i64, minutes.parse::<i64>().ok()?, seconds),
        [hours, minutes, seconds] => (
            hours.parse::<i64>().ok()?,
            minutes.parse::<i64>().ok()?,
            seconds,
        ),
        _ => return None,
    };
    let (whole, fraction) = match seconds.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (*seconds, ""),
    };
    if whole.len() != 2 || !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) || fraction.len() > 3 {
        return None;
    }
    let whole = whole.parse::<i64>().ok()?;
    let millis = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 100,
        2 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.parse::<i64>().ok()?,
    };
    Some(hours * 3_600_000 + minutes * 60_000 + whole * 1000 + millis)
}

/// 当前行：最后一个时间戳小于等于 position 的歌词。
pub fn line_at(lines: &[(i64, String)], position_ms: i64) -> Option<String> {
    lines
        .iter()
        .rev()
        .find(|(stamp, _)| *stamp <= position_ms)
        .map(|(_, text)| text.clone())
}

/// 解码一段歌词文件：KRC 优先，其它按普通文本（utf-8-sig → gb18030）。
pub fn decode_lyric_file(bytes: &[u8]) -> Option<String> {
    if let Some(payload) = bytes.strip_prefix(KRC_MAGIC) {
        let decoded = decode_krc_payload(payload).ok()?;
        let text = String::from_utf8(decoded).ok()?;
        return krc_to_lrc(&text);
    }
    let text = support::decode_text(bytes);
    if parse_lrc(&text).is_empty() {
        None
    } else {
        Some(text)
    }
}

/// 解析缓存文件名主体：artist - title-<32hex>-<数字 id>-<8hex>。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheIdentity {
    pub artist: String,
    pub title: String,
    pub song_id: String,
}

/// 拆出酷狗的缓存文件名身份。
pub fn cache_identity(stem: &str) -> Option<CacheIdentity> {
    let mut parts = stem.rsplitn(4, '-');
    let suffix = parts.next()?;
    let song_id = parts.next()?;
    let digest = parts.next()?;
    let rest = parts.next()?;
    let is_hex = |value: &str, length: usize| {
        value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    if !is_hex(suffix, 8) || !is_hex(digest, 32) {
        return None;
    }
    if song_id.is_empty() || !song_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (artist, title) = rest.split_once(" - ")?;
    if artist.trim().is_empty() || title.trim().is_empty() {
        return None;
    }
    Some(CacheIdentity {
        artist: artist.trim().to_string(),
        title: title.trim().to_string(),
        song_id: song_id.to_string(),
    })
}

fn base_title(title: &str) -> String {
    support::split_version_suffix(title).0.trim().to_string()
}

fn leading_title(title: &str) -> String {
    let mut depth = 0i32;
    let mut result = String::new();
    for ch in title.chars() {
        match ch {
            '(' | '（' => {
                depth += 1;
                continue;
            }
            ')' | '）' if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            result.push(ch);
        } else if result.trim().is_empty() {
            // 括号前没有内容时保留原样，避免把歌名整段丢掉。
            result.push(ch);
        }
    }
    result.trim().to_string()
}

/// 缓存文件是否属于目标歌曲（原版 structured_cache_identity 的匹配规则）。
pub fn cache_matches(identity: &CacheIdentity, artist: &str, title: &str) -> bool {
    let same_artist =
        support::normalize_identity(&identity.artist) == support::normalize_identity(artist);
    if !same_artist {
        return false;
    }
    let target = support::normalize_identity(title);
    let cached = support::normalize_identity(&identity.title);
    if target == cached {
        return true;
    }
    let target_base = support::normalize_identity(&base_title(title));
    let cached_base = support::normalize_identity(&base_title(&identity.title));
    if !target_base.is_empty() && target_base == cached_base {
        return true;
    }
    !target_base.is_empty() && support::normalize_identity(&leading_title(title)) == cached_base
}

/// 解析 KuGou.ini 里的 LyricPath 配置。
pub fn lyric_path_from_ini(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("LyricPath") && !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// 歌词目录候选（原版 _lyric_directories）。
pub fn lyric_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(appdata) = appdata.as_ref() {
        let root = appdata.join("KuGou8");
        if let Ok(ini) = std::fs::read_to_string(root.join("KuGou.ini")) {
            if let Some(path) = lyric_path_from_ini(&ini) {
                directories.push(PathBuf::from(path));
            }
        }
        directories.push(root.join("Lyric"));
        directories.push(root.join("KRC"));
        directories.push(root.join("Temp").join("KRC"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        directories.push(home.join("Documents").join("KuGou").join("Lyric"));
    }
    directories
}

/// 在候选目录里找最匹配的 KRC 文件。
pub fn find_lyric_file(directories: &[PathBuf], artist: &str, title: &str) -> Option<PathBuf> {
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        let mut best: Option<(u8, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            let is_krc = path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("krc"));
            if !is_krc {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(identity) = cache_identity(stem) else {
                continue;
            };
            if !cache_matches(&identity, artist, title) {
                continue;
            }
            let exact = u8::from(
                support::normalize_identity(&identity.title) == support::normalize_identity(title),
            );
            if best.as_ref().is_none_or(|(score, _)| exact > *score) {
                best = Some((exact, path));
            }
        }
        if best.is_some() {
            return best.map(|(_, path)| path);
        }
    }
    None
}

/// 酷狗音乐适配器。
pub struct KugouPlayer {
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    tracker: StatusTracker,
    last: PlayerSnapshot,
    closed: bool,
    media: Option<Box<dyn PlayerAdapter>>,
    lyrics: HashMap<String, Option<String>>,
    identity: String,
}

impl Default for KugouPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl KugouPlayer {
    pub fn new() -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        Self {
            clock,
            throttle,
            tracker: StatusTracker::new(QUIET_SECONDS),
            last: PlayerSnapshot::unavailable("kugou", "酷狗音乐尚未连接"),
            closed: false,
            media: None,
            lyrics: HashMap::new(),
            identity: String::new(),
        }
    }

    fn media(&mut self) -> &mut dyn PlayerAdapter {
        self.media
            .get_or_insert_with(crate::platform_player)
            .as_mut()
    }

    fn load_lyric(&mut self, artist: &str, title: &str) -> Option<String> {
        let key = format!("{artist}\u{1}{title}");
        if let Some(cached) = self.lyrics.get(&key) {
            return cached.clone();
        }
        let path = find_lyric_file(&lyric_directories(), artist, title);
        let lyric = path
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| decode_lyric_file(&bytes));
        self.lyrics.insert(key, lyric.clone());
        lyric
    }

    #[cfg(windows)]
    fn observe(&mut self, now: f64) -> PlayerSnapshot {
        if crate::win32::process_ids(PROCESS_NAME).is_empty() {
            return PlayerSnapshot::unavailable("kugou", "未找到酷狗音乐，请先打开酷狗音乐");
        }
        let mut snapshot = self.media().poll();
        if snapshot.status == PlaybackStatus::Unavailable {
            return PlayerSnapshot::unavailable("kugou", "酷狗音乐没有可用的媒体会话");
        }
        snapshot.player_id = "kugou".to_string();
        let track_key = snapshot.track.key();
        if track_key != self.identity {
            self.identity = track_key;
            snapshot.lrc_text = String::new();
            snapshot.lrc_invalidated = true;
            if !snapshot.track.artist.is_empty() || !snapshot.track.title.is_empty() {
                if let Some(text) = self.load_lyric(&snapshot.track.artist, &snapshot.track.title) {
                    let parsed = parse_lrc(&text);
                    snapshot.lyric_line =
                        line_at(&parsed, snapshot.position_ms).unwrap_or_default();
                    snapshot.lrc_text = text;
                }
            }
        } else if !snapshot.lrc_text.is_empty() {
            let parsed = parse_lrc(&snapshot.lrc_text);
            snapshot.lyric_line = line_at(&parsed, snapshot.position_ms).unwrap_or_default();
        }
        snapshot.status = self.tracker.update(
            Some(snapshot.status),
            &self.identity.clone(),
            snapshot.position_ms,
            now,
        );
        snapshot
    }

    #[cfg(not(windows))]
    fn observe(&mut self, _now: f64) -> PlayerSnapshot {
        PlayerSnapshot::unavailable("kugou", "酷狗适配仅支持 Windows")
    }
}

impl PlayerAdapter for KugouPlayer {
    fn id(&self) -> &'static str {
        "kugou"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return self.last.clone();
        }
        if !self.throttle.due() {
            return self.last.clone();
        }
        let snapshot = self.observe((self.clock)());
        // 酷狗没开 / 没会话时退避，别每 0.35 s 全量枚举一次进程。
        if snapshot.status == PlaybackStatus::Unavailable {
            self.throttle.store_unavailable(snapshot.clone());
        } else {
            self.throttle.store(snapshot.clone());
        }
        self.last = snapshot.clone();
        snapshot
    }

    fn play_pause(&mut self) -> bool {
        self.media().play_pause()
    }

    fn pause(&mut self) -> bool {
        self.media().pause()
    }

    fn previous(&mut self) -> bool {
        self.media().previous()
    }

    fn next(&mut self) -> bool {
        self.media().next()
    }

    fn seek(&mut self, position_ms: u64) -> bool {
        self.media().seek(position_ms)
    }

    fn close(&mut self) {
        self.closed = true;
        self.throttle.clear();
        if let Some(media) = self.media.as_mut() {
            media.close();
        }
        self.last = PlayerSnapshot::unavailable("kugou", "酷狗音乐适配器已关闭");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn wrap_krc(plain: &str) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(plain.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();
        let encrypted: Vec<u8> = compressed
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ KRC_KEY[index % KRC_KEY.len()])
            .collect();
        let mut output = KRC_MAGIC.to_vec();
        output.extend_from_slice(&encrypted);
        output
    }

    #[test]
    fn krc_roundtrip_produces_standard_lrc() {
        let plain = "[1000,2000]<0,500,0>你<500,500,0>好\n[3000,2000]世界\n[5000,1000]";
        let bytes = wrap_krc(plain);
        let lrc = decode_lyric_file(&bytes).expect("KRC 应能解码");
        assert_eq!(lrc, "[00:01.000]你好\n[00:03.000]世界");
    }

    #[test]
    fn krc_rejects_wrong_magic_and_falls_back_to_plain_text() {
        let text = "[00:00.000]退回\n[00:01.000]你好";
        let mut bytes = text.as_bytes().to_vec();
        bytes[0] = b'x';
        let lrc = decode_lyric_file(&bytes).expect("普通文本应直接采用");
        assert!(lrc.contains("你好"), "普通文本应保留正文: {lrc:?}");
        assert_eq!(decode_krc_payload(&[0u8; 8]), Err(KrcError::InflateFailed));
    }

    #[test]
    fn lrc_parses_fractional_and_multi_timestamps() {
        let lines = parse_lrc(
            "[00:01.50]第一句\n[00:02]第二句\n[01:02:03.004]第三句\n[00:05.00][00:06.000]重复",
        );
        assert_eq!(lines[0], (1500, "第一句".to_string()));
        assert_eq!(lines[1], (2000, "第二句".to_string()));
        assert_eq!(lines[2], (5000, "重复".to_string()));
        assert_eq!(lines[3], (6000, "重复".to_string()));
        assert_eq!(lines[4], (3_723_004, "第三句".to_string()));
        assert_eq!(line_at(&lines, 5500).as_deref(), Some("重复"));
        assert_eq!(line_at(&lines, 10), None);
    }

    #[test]
    fn cache_identity_matches_versioned_titles() {
        let stem = "某人 - 某首歌-0123456789abcdef0123456789abcdef-123456-0a1b2c3d";
        let identity = cache_identity(stem).expect("应能解析缓存文件名");
        assert_eq!(identity.artist, "某人");
        assert_eq!(identity.title, "某首歌");
        assert_eq!(identity.song_id, "123456");
        assert!(cache_matches(&identity, "某人", "某首歌"));
        assert!(!cache_matches(&identity, "某某", "某首歌"));

        let versioned = CacheIdentity {
            artist: "某人".into(),
            title: "某首歌 (现场版)".into(),
            song_id: "1".into(),
        };
        assert!(cache_matches(&versioned, "某人", "某首歌"));
        assert!(cache_matches(&identity, "某人", "某首歌（现场版）"));
        assert!(!cache_matches(&versioned, "某人", "另一首歌"));
        assert_eq!(cache_identity("not-a-krc-name"), None);
    }

    #[test]
    fn ini_lyric_path_is_read() {
        let ini = "[Config]\r\nOther=1\r\nLyricPath=D:\\Lyrics\r\n";
        assert_eq!(lyric_path_from_ini(ini).as_deref(), Some("D:\\Lyrics"));
        assert_eq!(lyric_path_from_ini("[Config]\r\nFoo=1\r\n"), None);
    }

    #[test]
    #[ignore = "本机未安装酷狗音乐，未验证真机路径"]
    fn real_machine_reads_current_track() {
        let mut player = KugouPlayer::new();
        for round in 0..3 {
            let snapshot = player.poll();
            println!(
                "kugou round {round}: status={:?} title={:?} artist={:?} position={}ms lyric={:?} error={:?}",
                snapshot.status,
                snapshot.track.title,
                snapshot.track.artist,
                snapshot.position_ms,
                snapshot.lyric_line,
                snapshot.error
            );
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        player.close();
    }
}
