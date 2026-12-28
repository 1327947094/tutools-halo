//! 网易云音乐适配器（spec §6 / §11）。
//!
//! 来源：`reports/spec_players.md` §6（cloudmusic.dll 特征码、PE 节表换算、
//! f64 播放位置、std::string 曲目 id、本地 playingList 元数据、0.75 s 静止判定）、
//! §11（0.3 s 轮询节奏），原版 `players/netease.py` 的
//! `NeteaseProcessProbe` / `_load_local_track` / `_status`。
//!
//! 读取顺序：**只读**进程内存拿「歌曲 id + 秒级位置」→ 本地 playingList 补元数据；
//! 任一环节失败就降级到 GSMTC，绝不猜测、绝不启动播放器。
//! 控制一律走 GSMTC：本项目不发全局按键，也不向网易云窗口注入输入。
//!
//! 降级**按 AUMID 过滤**（`GsmtcPlayer::for_aumids(AUMID_CANDIDATES)`）：
//! 通用「当前会话」实测会拿到浏览器里的 B 站视频，那会把别人的播放当成网易云。
//! 过滤后拿不到会话就说明网易云没在放，比显示错曲目诚实。

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};
use crate::tracker::StatusTracker;

/// 进程名（原版 `_PROCESS_KEYS`）。
pub const PROCESS_NAME: &str = "cloudmusic.exe";

/// 网易云的进程判定：以 `cloudmusic` 开头，但排除 `cloudmusic_reporter.exe`。
///
/// 3.x 客户端会同时起多个同前缀进程（任务管理器里能看到三四个「网易云音乐」），
/// 名字精确等于 `cloudmusic.exe` 太脆；reporter 子进程不带 `cloudmusic.dll`，
/// 让它进来只会把模块查找引偏。
pub fn is_cloudmusic_process(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("cloudmusic") && !lower.contains("reporter")
}
/// 网易云在 GSMTC 里可能的 AUMID（大小写不敏感）。
///
/// 第一个是实测的进程名（桌面版可执行文件），GSMTC 通常直接报可执行文件名；
/// 第二个是网易云常见的应用标识写法（与它注册的协议/包名一致）。
/// 本执行环境里没有 cloudmusic 的 SMTC 会话，无法实测确认到底是哪一个，
/// 所以这里按「候选列表」处理：命中任一即可，而不是赌单一值。
pub const AUMID_CANDIDATES: [&str; 2] = ["cloudmusic.exe", "com.netease.cloudmusic"];
/// 状态所在的模块。
pub const MODULE_NAME: &str = "cloudmusic.dll";
/// 网易云主窗口的窗口类（原版 `_NETEASE_WINDOW_CLASS`）。
///
/// 受限令牌下进程枚举只看得到本会话的一小部分进程（实测 31 / 384），
/// 但顶层窗口枚举不受影响，所以窗口是拿到 pid 的第二条路。
pub const WINDOW_CLASS: &str = "OrpheusBrowserHost";

/// 一轮 poll 的进程扫描结果：候选 pid 与枚举到的进程总数。
///
/// 一轮只做**一次**全量进程枚举（`process_names` 要逐个打开进程问文件名，
/// 是这条路径上最贵的一步），候选筛选、进程是否在跑、提示文案里的
/// 「枚举到多少进程」都复用这一份结果，不再各扫一遍。
struct ProcessScan {
    /// 网易云候选进程：进程名匹配 ∪ 主窗口所属进程。
    pids: Vec<u32>,
    /// 本轮枚举到的进程总数（诊断提示用；非 Windows 为 0）。
    visible: usize,
}

#[cfg(windows)]
fn scan_processes() -> ProcessScan {
    let names = crate::win32::process_names();
    let visible = names.len();
    let mut pids: Vec<u32> = names
        .into_iter()
        .filter(|(_, name)| is_cloudmusic_process(name))
        .map(|(pid, _)| pid)
        .collect();
    for window in crate::win32::windows_of_class(WINDOW_CLASS) {
        if window.pid != 0 && !pids.contains(&window.pid) {
            pids.push(window.pid);
        }
    }
    ProcessScan { pids, visible }
}

#[cfg(not(windows))]
fn scan_processes() -> ProcessScan {
    ProcessScan {
        pids: Vec::new(),
        visible: 0,
    }
}

/// 网易云的候选进程（真机测试用；poll 路径走 `scan_processes` 复用枚举）。
#[cfg(all(windows, test))]
fn cloudmusic_pids() -> Vec<u32> {
    scan_processes().pids
}
/// 轮询间隔（spec §11：网易云 0.3 s）。
pub const POLL_INTERVAL_SECONDS: f64 = 0.3;
/// 位置静止多久判定为暂停（原版 `_status` 的 0.75 s）。
pub const QUIET_SECONDS: f64 = 0.75;
/// 位置的有效范围（秒）：7 天。
pub const MAX_POSITION_SECONDS: f64 = 604_800.0;

/// 播放器的状态签名（原版 `_SCHEDULE_SIGNATURE`）。
pub const SCHEDULE_SIGNATURE: &str = "66 0F 2E 0D ?? ?? ?? ?? 7A ?? 75 ?? 66 0F 2E 15";
/// 播放器信息的签名（原版 `_PLAYER_SIGNATURE`）。
pub const PLAYER_SIGNATURE: &str = "48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8D 0D ?? ?? ?? ?? E8 \
    ?? ?? ?? ?? 90 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8D 05 ?? ?? ?? ?? 48 8D A5 ?? ?? ?? \
    ?? 5F 5D C3 CC CC CC CC CC 48 89 4C 24 ?? 55 57 48 81 EC ?? ?? ?? ?? 48 8D 6C 24 ?? 48 8D 7C 24";

/// PE 文件解析：把签名命中的文件偏移换算成模块内 RVA。
pub mod pe {
    /// `'48 8D 0D ?? ??'` → 字节序列，`??` 表示通配。
    pub fn parse_signature(text: &str) -> Vec<Option<u8>> {
        text.split_whitespace()
            .map(|token| u8::from_str_radix(token, 16).ok())
            .collect()
    }

    /// 在镜像里找第一处命中，返回文件偏移。
    pub fn find_signature(image: &[u8], signature: &[Option<u8>]) -> Option<usize> {
        if signature.is_empty() || image.len() < signature.len() {
            return None;
        }
        let first = signature[0]?;
        let limit = image.len() - signature.len();
        for offset in 0..=limit {
            if image[offset] != first {
                continue;
            }
            let matched = signature
                .iter()
                .enumerate()
                .all(|(index, expected)| expected.is_none_or(|byte| image[offset + index] == byte));
            if matched {
                return Some(offset);
            }
        }
        None
    }

    /// 文件偏移 → RVA（原版 `_raw_offset_to_rva`）。
    ///
    /// 先按节表 `raw_pointer..raw_pointer+raw_size` 映射到 `virtual_address`；
    /// 若偏移本来就落在虚拟地址区间（未初始化数据），原样返回。
    pub fn raw_to_rva(image: &[u8], raw_offset: usize) -> Option<usize> {
        if image.len() < 64 || &image[..2] != b"MZ" {
            return None;
        }
        let pe_offset = u32::from_le_bytes([image[60], image[61], image[62], image[63]]) as usize;
        // 偏移全部来自文件内容，损坏的 PE 可能给出接近 usize 上限的值：
        // 用 checked_add 拒绝，而不是在加法处溢出 panic。
        let header_end = pe_offset.checked_add(24)?;
        if image.len() < header_end || &image[pe_offset..pe_offset + 4] != b"PE\0\0" {
            return None;
        }
        let section_count =
            u16::from_le_bytes([image[pe_offset + 6], image[pe_offset + 7]]) as usize;
        let optional_size =
            u16::from_le_bytes([image[pe_offset + 20], image[pe_offset + 21]]) as usize;
        let table = header_end.checked_add(optional_size)?;
        for index in 0..section_count {
            let offset = table.checked_add(index.checked_mul(40)?)?;
            if image.len() < offset.checked_add(24)? {
                return None;
            }
            let read = |start: usize| {
                u32::from_le_bytes([
                    image[start],
                    image[start + 1],
                    image[start + 2],
                    image[start + 3],
                ]) as usize
            };
            let virtual_size = read(offset + 8);
            let virtual_address = read(offset + 12);
            let raw_size = read(offset + 16);
            let raw_pointer = read(offset + 20);
            if raw_pointer <= raw_offset && raw_offset < raw_pointer.saturating_add(raw_size) {
                return virtual_address.checked_add(raw_offset - raw_pointer);
            }
            if virtual_address <= raw_offset
                && raw_offset < virtual_address.saturating_add(virtual_size)
            {
                return Some(raw_offset);
            }
        }
        None
    }

    /// 命中签名后按 RIP 相对寻址算出目标 RVA（原版 `_rip_target_rva`）。
    pub fn rip_target_rva(
        image: &[u8],
        signature_text: &str,
        displacement_offset: usize,
    ) -> Option<usize> {
        let signature = parse_signature(signature_text);
        let matched = find_signature(image, &signature)?;
        let displacement_at = matched.checked_add(displacement_offset)?;
        let displacement_end = displacement_at.checked_add(4)?;
        if image.len() < displacement_end {
            return None;
        }
        let displacement = i32::from_le_bytes([
            image[displacement_at],
            image[displacement_at + 1],
            image[displacement_at + 2],
            image[displacement_at + 3],
        ]) as i64;
        let instruction_end = raw_to_rva(image, displacement_end)? as i64;
        let target = instruction_end + displacement;
        (target >= 0).then_some(target as usize)
    }
}

/// 网易云播放信息里的 `std::string`（MSVC 布局：16 字节 SSO/指针 + `size` @16）。
pub mod string_object {
    /// 原版允许的最大长度。
    pub const MAX_LENGTH: usize = 128;
    /// SSO 容量：长度不超过它的字符串直接存在对象内部。
    pub const SSO_CAPACITY: usize = 15;

    /// 从对象里读长度（`u64` 小端 @16）。0 与超过 128 都判无效。
    pub fn read_length(object: &[u8]) -> Option<usize> {
        if object.len() < 24 {
            return None;
        }
        let length = u64::from_le_bytes([
            object[16], object[17], object[18], object[19], object[20], object[21], object[22],
            object[23],
        ]) as usize;
        (1..=MAX_LENGTH).contains(&length).then_some(length)
    }

    /// SSO 内联数据：对象前 `length` 字节。
    pub fn inline_data(object: &[u8], length: usize) -> Option<String> {
        if length > SSO_CAPACITY || object.len() < length {
            return None;
        }
        String::from_utf8(object[..length].to_vec()).ok()
    }

    /// 复合串 `<songId>_<其它>` 里的歌曲 id；必须全为十进制数字。
    pub fn song_id(composite: &str) -> Option<&str> {
        let id = composite.split('_').next().unwrap_or("");
        (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
    }
}

/// 本地播放列表元数据（原版 `_load_local_track`）。
pub mod playing_list {
    use super::*;

    /// `%LOCALAPPDATA%\\Netease\\CloudMusic\\WebData\\file\\playingList`。
    pub fn path() -> Option<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(
            PathBuf::from(local)
                .join("Netease")
                .join("CloudMusic")
                .join("WebData")
                .join("file")
                .join("playingList"),
        )
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct LocalTrack {
        pub song_id: String,
        pub track: TrackInfo,
        pub duration_ms: i64,
    }

    fn as_string(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }

    /// 在 playingList 里按歌曲 id 找曲目；找不到/格式不对都返回 `None`。
    pub fn parse(contents: &str, song_id: &str) -> Option<LocalTrack> {
        let root: Value = serde_json::from_str(contents).ok()?;
        let entries = root.get("list")?.as_array()?;
        for entry in entries {
            let Some(track) = entry.get("track").filter(|value| value.is_object()) else {
                continue;
            };
            let id = track
                .get("id")
                .and_then(as_string)
                .or_else(|| entry.get("id").and_then(as_string));
            if id.as_deref() != Some(song_id) {
                continue;
            }
            let title = track
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let artist = track
                .get("artists")
                .and_then(Value::as_array)
                .map(|artists| {
                    artists
                        .iter()
                        .filter_map(|artist| artist.get("name").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_default();
            let album = track.get("album").filter(|value| value.is_object());
            let album_name = album
                .and_then(|album| album.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let artwork = album
                .and_then(|album| {
                    album
                        .get("picUrl")
                        .and_then(Value::as_str)
                        .or_else(|| album.get("cover").and_then(Value::as_str))
                })
                .unwrap_or("")
                .to_string();
            let duration = track.get("duration").and_then(Value::as_i64).unwrap_or(0);
            return Some(LocalTrack {
                song_id: song_id.to_string(),
                track: TrackInfo {
                    title,
                    artist,
                    album: album_name,
                    artwork_url: artwork,
                    artwork: None,
                },
                duration_ms: duration.max(0),
            });
        }
        None
    }
}

/// 原生状态在模块里的两个 RVA。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeOffsets {
    pub schedule_rva: usize,
    pub player_rva: usize,
}

impl NativeOffsets {
    /// 从 cloudmusic.dll 镜像算 RVA（原版 `_state_rvas`）。
    pub fn from_image(image: &[u8]) -> Option<Self> {
        Some(Self {
            schedule_rva: pe::rip_target_rva(image, SCHEDULE_SIGNATURE, 4)?,
            player_rva: pe::rip_target_rva(image, PLAYER_SIGNATURE, 3)?,
        })
    }
}

#[derive(Debug, Clone)]
struct NativeState {
    pid: u32,
    module_base: usize,
    offsets: NativeOffsets,
    dll_path: String,
}

/// 网易云歌词：公开 API 按歌曲 id 取 LRC 文本。
///
/// 原版 `players/netease.py:_load_lyrics` 就是请求
/// `https://music.163.com/api/song/lyric?id=…&lv=-1&kv=-1&tv=-1` 取 `lrc.lyric`。
/// 请求放在后台线程（原版 `NeteaseLyricRefresh`），poll 只读缓存 —— 一次 HTTP
/// 不能把 0.3 s 的采样节拍拖住。
pub mod lyric_api {
    use std::sync::Mutex;
    use std::time::Duration;

    use serde_json::Value;

    /// 接口地址（原版 `_load_lyrics`）。
    pub const ENDPOINT: &str = "https://music.163.com/api/song/lyric";
    /// 搜索接口：内存读不到歌曲 id 时，用「标题 + 歌手」反查。
    pub const SEARCH_ENDPOINT: &str = "https://music.163.com/api/search/get/web";
    /// 单次请求超时。原版 `lyric_timeout` 是 2 s 量级，这里取 3 s 留一点余量。
    pub const TIMEOUT: Duration = Duration::from_secs(3);
    /// 空歌词的重试间隔（换歌那一拍接口常常还没就绪）。
    pub const RETRY_SECONDS: f64 = 1.5;
    /// 最多试几次：8 次 ≈ 12 秒，够一首歌前奏过去。
    pub const MAX_ATTEMPTS: u32 = 8;

    /// 从接口回包里取 `lrc.lyric`；空歌词（纯音乐）当没有。
    pub fn parse_response(body: &str) -> Option<String> {
        let value: Value = serde_json::from_str(body).ok()?;
        let lyric = value.get("lrc")?.get("lyric")?.as_str()?;
        if lyric.trim().is_empty() {
            None
        } else {
            Some(lyric.to_string())
        }
    }

    /// 歌曲 id 必须是纯数字串（与 `string_object::song_id` 同一条规则）。
    ///
    /// id 会直接拼进请求 URL，非数字内容（内存读到的脏数据、搜索回包里的
    /// 异常字段）可能带 `&`/`#` 改写查询参数，一律在发请求前拒绝。
    pub fn is_valid_song_id(song_id: &str) -> bool {
        !song_id.is_empty() && song_id.bytes().all(|byte| byte.is_ascii_digit())
    }

    /// 同步请求一次歌词；网络/解析失败都返回 `None`，由缓存决定要不要重试。
    ///
    /// `key` 有两种写法：
    /// - 纯数字：歌曲 id，直接查歌词接口；
    /// - `s:标题 歌手`：内存读不到 id 时（进程不可见/没有 dll）先搜歌再查。
    pub fn fetch(key: &str) -> Option<String> {
        let song_id = match key.strip_prefix("s:") {
            Some(query) => search_song_id(query)?,
            None => key.to_string(),
        };
        if !is_valid_song_id(&song_id) {
            return None;
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .build()
            .into();
        let url = format!("{ENDPOINT}?id={song_id}&lv=-1&kv=-1&tv=-1");
        let mut response = agent
            .get(&url)
            .header("Accept", "application/json")
            .header("Referer", "https://music.163.com/")
            .header("User-Agent", "Mozilla/5.0 Tutools-Halo/1.0")
            .call()
            .ok()?;
        let body = response.body_mut().read_to_string().ok()?;
        parse_response(&body)
    }

    /// 搜索接口回包里的第一条歌曲 id。
    pub fn parse_search_id(body: &str) -> Option<String> {
        let value: Value = serde_json::from_str(body).ok()?;
        let first = value.get("result")?.get("songs")?.as_array()?.first()?;
        let id = first.get("id")?;
        match id.as_str() {
            // 字符串形态也必须是纯数字，否则拼进歌词 URL 前会被 fetch 拒绝，
            // 在这里先挡掉省一次无谓往返。
            Some(text) if is_valid_song_id(text) => Some(text.to_string()),
            Some(_) => None,
            None => id.as_u64().map(|value| value.to_string()),
        }
    }

    /// 按「标题 歌手」搜歌，返回第一条的 id。
    ///
    /// 关键词经 `encode_query` 百分号编码后才拼进 URL（标题里的 `&`/`#`/空格
    /// 不会改写查询参数）。
    pub fn search_song_id(query: &str) -> Option<String> {
        if query.trim().is_empty() {
            return None;
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .build()
            .into();
        let url = format!("{SEARCH_ENDPOINT}?s={}&type=1&limit=5", encode_query(query));
        let mut response = agent
            .get(&url)
            .header("Accept", "application/json")
            .header("Referer", "https://music.163.com/")
            .header("User-Agent", "Mozilla/5.0 Tutools-Halo/1.0")
            .call()
            .ok()?;
        let body = response.body_mut().read_to_string().ok()?;
        parse_search_id(&body)
    }

    /// 查询串转义（只保留 RFC 3986 的 unreserved 字符）。
    pub(crate) fn encode_query(value: &str) -> String {
        let mut out = String::with_capacity(value.len() * 3);
        for byte in value.as_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    out.push(*byte as char);
                }
                b' ' => out.push_str("%20"),
                other => out.push_str(&format!("%{other:02X}")),
            }
        }
        out
    }

    /// 每首歌一份的歌词缓存（换歌清空、空结果按间隔重试、在途请求去重）。
    #[derive(Debug, Default)]
    pub struct Cache {
        song_id: String,
        text: String,
        attempts: u32,
        next_try_at: f64,
        in_flight: bool,
    }

    impl Cache {
        /// 换歌就清空（`get` 与 `should_fetch` 都走这里，调用顺序不影响结果）。
        fn sync(&mut self, song_id: &str) {
            if self.song_id != song_id {
                self.song_id = song_id.to_string();
                self.text.clear();
                self.attempts = 0;
                self.next_try_at = 0.0;
                self.in_flight = false;
            }
        }

        /// 返回当前这首歌可用的歌词（没有就空串）。
        pub fn get(&mut self, song_id: &str) -> String {
            self.sync(song_id);
            self.text.clone()
        }

        /// 现在该不该发起一次后台请求；该发时顺手记账（占位、次数、下次时间）。
        pub fn should_fetch(&mut self, song_id: &str, now: f64) -> bool {
            self.sync(song_id);
            if self.in_flight
                || !self.text.is_empty()
                || self.attempts >= MAX_ATTEMPTS
                || now < self.next_try_at
            {
                return false;
            }
            self.in_flight = true;
            self.attempts += 1;
            self.next_try_at = now + RETRY_SECONDS;
            true
        }

        /// 后台请求回来了。换过歌的旧结果直接丢掉。
        pub fn finish(&mut self, song_id: &str, text: Option<String>) {
            if self.song_id != song_id {
                return;
            }
            self.in_flight = false;
            if let Some(text) = text {
                if !text.trim().is_empty() {
                    self.text = text;
                    self.attempts = MAX_ATTEMPTS;
                }
            }
        }
    }

    /// 共享句柄：poll 线程读、后台线程写。
    pub type Shared = std::sync::Arc<Mutex<Cache>>;
}

/// cloudmusic.dll 读取/签名匹配失败后的负缓存时长（秒）。
///
/// 签名对不上通常是客户端版本变了，0.3 s 一轮重读整份 dll 纯属浪费；
/// 但也不能缓存太久——用户更新/重启网易云后要能较快恢复，取 10 s
/// （期间还有 throttle 的不可用退避叠加，实际探测更稀）。
pub const DLL_FAILURE_RETRY_SECONDS: f64 = 10.0;

/// 适配器。
pub struct NeteasePlayer {
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    tracker: StatusTracker,
    last: PlayerSnapshot,
    closed: bool,
    native: Option<NativeState>,
    /// dll 路径 → 可重试时刻（负缓存，见 `DLL_FAILURE_RETRY_SECONDS`）。
    /// 只在 Windows 的 `read_native` 里读写，非 Windows 下允许 dead_code。
    #[cfg_attr(not(windows), allow(dead_code))]
    dll_failures: std::collections::HashMap<String, f64>,
    metadata: Option<(String, TrackInfo, i64)>,
    media: Option<Box<dyn PlayerAdapter>>,
    lyrics: lyric_api::Shared,
}

impl Default for NeteasePlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl NeteasePlayer {
    pub fn new() -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        Self {
            clock,
            throttle,
            tracker: StatusTracker::new(QUIET_SECONDS),
            last: PlayerSnapshot::unavailable("netease", "网易云音乐尚未连接"),
            closed: false,
            native: None,
            dll_failures: std::collections::HashMap::new(),
            metadata: None,
            media: None,
            lyrics: lyric_api::Shared::default(),
        }
    }

    /// GSMTC 里属于网易云自己的会话（按 AUMID 白名单，见 `AUMID_CANDIDATES`）。
    ///
    /// 这个实例由本适配器独占：探测与降级共用它，但每个 `GsmtcPlayer` 有自己的
    /// 一条 actor 线程，不与别的适配器抢线程，因此不会自锁。
    fn media(&mut self) -> &mut dyn PlayerAdapter {
        self.media
            .get_or_insert_with(|| {
                Box::new(crate::gsmtc::GsmtcPlayer::for_aumids(&AUMID_CANDIDATES))
            })
            .as_mut()
    }

    /// GSMTC 里是否存在网易云的会话（AUMID 命中且能读到内容）。
    #[cfg(windows)]
    fn media_session_available(&mut self) -> bool {
        let snapshot = self.media().poll();
        snapshot.status != PlaybackStatus::Unavailable || !snapshot.track.is_empty()
    }

    #[cfg(not(windows))]
    fn media_session_available(&mut self) -> bool {
        false
    }

    /// 「进程在跑」的两种证据：本轮扫描看到候选进程，或 GSMTC 有它的会话。
    ///
    /// 受限令牌下 Toolhelp 只枚举得到本容器内的进程（实测 42 / 420），所以进程
    /// 不可见**不能**直接判「没打开播放器」——GSMTC 走的是用户媒体会话，看得到。
    /// `pids` 来自本轮 poll 唯一的一次扫描，这里不再重复枚举。
    #[cfg(windows)]
    fn process_running(&mut self, pids: &[u32]) -> bool {
        if !pids.is_empty() {
            return true;
        }
        self.media_session_available()
    }

    #[cfg(not(windows))]
    fn process_running(&mut self, _pids: &[u32]) -> bool {
        false
    }

    /// 解析原生状态；返回 `(song_id, position_ms)`。
    ///
    /// `pids` 来自本轮 poll 唯一的一次扫描，这里不再重复枚举。
    #[cfg(windows)]
    fn read_native(&mut self, pids: &[u32]) -> Option<(String, i64)> {
        // 缓存里的 pid 还在就继续用；否则从候选里挑**真正加载了 cloudmusic.dll**
        // 且签名能对上的那个（3.x 同时有几个同前缀进程，第一个不一定带 dll，
        // 带 dll 的也可能版本对不上——单个候选失败只跳过它，继续试下一个）。
        let cached = self
            .native
            .as_ref()
            .map(|state| state.pid)
            .filter(|pid| pids.contains(pid));
        let pid = match cached {
            Some(pid) => pid,
            None => {
                let now = (self.clock)();
                // 顺手清掉过期的负缓存，避免路径条目只增不减。
                self.dll_failures.retain(|_, retry_at| *retry_at > now);
                let mut chosen = None;
                for pid in pids {
                    let Some(module) = crate::win32::module_info(*pid, MODULE_NAME) else {
                        continue;
                    };
                    // 这份 dll 刚失败过（读不到/签名对不上）：负缓存期内不重读，
                    // 但别的候选（可能是另一份安装）照常试。
                    if self.dll_failures.contains_key(&module.path) {
                        continue;
                    }
                    let offsets = std::fs::read(&module.path)
                        .ok()
                        .and_then(|image| NativeOffsets::from_image(&image));
                    let Some(offsets) = offsets else {
                        self.dll_failures
                            .insert(module.path.clone(), now + DLL_FAILURE_RETRY_SECONDS);
                        continue;
                    };
                    log::debug!(
                        "netease pid={pid} offsets schedule=0x{:x} player=0x{:x}",
                        offsets.schedule_rva,
                        offsets.player_rva
                    );
                    self.native = Some(NativeState {
                        pid: *pid,
                        module_base: module.base,
                        offsets,
                        dll_path: module.path,
                    });
                    chosen = Some(*pid);
                    break;
                }
                chosen?
            }
        };
        let state = self.native.as_ref()?;
        let process = crate::win32::Process::open(pid)?;
        // 地址全部来自目标进程内存/文件内容，用 checked_add 拒绝溢出，
        // 而不是在加法处 panic 或绕回一个看似合法的低地址。
        let schedule_address = state.module_base.checked_add(state.offsets.schedule_rva)?;
        let position = process.read_f64(schedule_address)?;
        if !position.is_finite() || !(0.0..=MAX_POSITION_SECONDS).contains(&position) {
            return None;
        }
        let player_address = state
            .module_base
            .checked_add(state.offsets.player_rva)?
            .checked_add(80)?;
        let play_info = process.read_u64(player_address)?;
        if play_info == 0 {
            return None;
        }
        let string_object = usize::try_from(play_info).ok()?.checked_add(16)?;
        let length = string_object::read_length(&{
            let mut buffer = [0u8; 24];
            if !process.read(string_object, &mut buffer) {
                return None;
            }
            buffer
        })?;
        let data_address = if length <= string_object::SSO_CAPACITY {
            string_object
        } else {
            let pointer = usize::try_from(process.read_u64(string_object)?).ok()?;
            if pointer == 0 {
                return None;
            }
            pointer
        };
        let mut raw = vec![0u8; length];
        if !process.read(data_address, &mut raw) {
            return None;
        }
        let composite = String::from_utf8(raw).ok()?;
        let song_id = string_object::song_id(&composite)?.to_string();
        Some((song_id, (position * 1000.0) as i64))
    }

    #[cfg(not(windows))]
    fn read_native(&mut self, _pids: &[u32]) -> Option<(String, i64)> {
        None
    }

    /// 按歌曲 id 取本地元数据，结果按 id 缓存。
    fn local_metadata(&mut self, song_id: &str) -> Option<(TrackInfo, i64)> {
        if let Some((cached_id, track, duration)) = &self.metadata {
            if cached_id == song_id {
                return Some((track.clone(), *duration));
            }
        }
        let path = playing_list::path()?;
        let contents = std::fs::read_to_string(path).ok()?;
        let local = playing_list::parse(&contents, song_id)?;
        self.metadata = Some((
            local.song_id.clone(),
            local.track.clone(),
            local.duration_ms,
        ));
        Some((local.track, local.duration_ms))
    }

    /// 当前这首歌的歌词：读缓存，没命中就起一个后台线程补拉。
    ///
    /// 与原版一致：换歌先清空，接口没就绪就按 `RETRY_SECONDS` 重试，
    /// 在途请求不重复发（一首歌最多 `MAX_ATTEMPTS` 次）。
    fn lyrics_for(&mut self, song_id: &str) -> String {
        let now = (self.clock)();
        let mut cache = self.lyrics.lock().unwrap_or_else(|err| err.into_inner());
        let text = cache.get(song_id);
        if text.is_empty() && cache.should_fetch(song_id, now) {
            let slot = std::sync::Arc::clone(&self.lyrics);
            let id = song_id.to_string();
            let spawned = std::thread::Builder::new()
                .name("NeteaseLyricRefresh".to_string())
                .spawn(move || {
                    let text = lyric_api::fetch(&id);
                    let mut cache = slot.lock().unwrap_or_else(|err| err.into_inner());
                    cache.finish(&id, text);
                });
            if spawned.is_err() {
                cache.finish(song_id, None);
            }
        }
        text
    }

    fn degraded(&mut self, message: &str) -> PlayerSnapshot {
        let mut snapshot = self.media().poll();
        snapshot.player_id = "netease".to_string();
        if snapshot.status == PlaybackStatus::Unavailable {
            snapshot.error = Some(message.to_string());
        }
        // 内存读不到歌曲 id 时用「标题 歌手」反查歌词：受限令牌下拿不到网易云
        // 的进程，但 Windows 媒体会话仍然报曲目，够搜到同一首歌。
        if snapshot.lrc_text.is_empty() && !snapshot.track.title.is_empty() {
            let key = format!("s:{} {}", snapshot.track.title, snapshot.track.artist);
            snapshot.lrc_text = self.lyrics_for(&key);
        }
        snapshot
    }

    fn poll_native(&mut self, pids: &[u32]) -> Option<PlayerSnapshot> {
        let (song_id, position_ms) = self.read_native(pids)?;
        let now = (self.clock)();
        let status = self.tracker.update(None, &song_id, position_ms, now);
        let (track, duration_ms) = match self.local_metadata(&song_id) {
            Some((track, duration)) => (track, duration),
            None => {
                let media = self.media().poll();
                if media.track.is_empty() {
                    (TrackInfo::default(), 0)
                } else {
                    (media.track, media.duration_ms)
                }
            }
        };
        Some(PlayerSnapshot {
            status,
            track,
            position_ms,
            duration_ms,
            rate: 1.0,
            lrc_text: self.lyrics_for(&song_id),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: "netease".to_string(),
            error: None,
        })
    }
}

impl PlayerAdapter for NeteasePlayer {
    fn id(&self) -> &'static str {
        "netease"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return self.last.clone();
        }
        if !self.throttle.due() {
            return self.last.clone();
        }
        // 本轮唯一的一次全量进程枚举：候选 pid、进程是否在跑、提示文案里的
        // 进程总数全部复用这一份（此前网易云缺席时一轮要枚举三次）。
        // 非 Windows 时 scan 为空、visible=0，也不触碰 cfg(windows) 的 win32。
        let scan = scan_processes();
        let snapshot = match self.poll_native(&scan.pids) {
            Some(snapshot) => snapshot,
            None => {
                // 两种「读不到」要分开说：
                // - 进程不可见且 GSMTC 里也没有它的会话：受限环境或没启动；
                // - 会话在（或进程在）、但内存布局读不动：降级到它的会话。
                if !self.process_running(&scan.pids) {
                    // 把「枚举到多少进程」写进提示：如果这个数字明显偏小，说明
                    // 进程列表被会话/权限挡住了，而不是网易云没开。
                    let visible = scan.visible;
                    PlayerSnapshot::unavailable(
                        "netease",
                        format!(
                            "未找到网易云音乐进程或媒体会话（当前只枚举到 {visible} 个进程），请先打开网易云音乐"
                        ),
                    )
                } else {
                    self.degraded("网易云内存状态不可用，已降级到 Windows 媒体会话")
                }
            }
        };
        // 网易云没开 / 降级后仍无会话时退避，别每 0.3 s 全量枚举一次进程；
        // 降级到 GSMTC 且能读到播放状态时不退避（位置还要按原节奏更新）。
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
        self.last = PlayerSnapshot::unavailable("netease", "网易云音乐适配器已关闭");
    }
}

impl NeteasePlayer {
    /// 记录里最后一次原生读取到的模块路径（诊断/真机测试用）。
    pub fn module_path(&self) -> Option<&str> {
        self.native.as_ref().map(|state| state.dll_path.as_str())
    }

    /// 供真机测试等待一次完整采样。
    pub fn settle(&self) {
        std::thread::sleep(Duration::from_millis(120));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个最小 PE：一个节，raw 0x200..0x400 映射到 VA 0x1000。
    fn image_with_payload(payload: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; 0x400];
        image[0..2].copy_from_slice(b"MZ");
        image[60..64].copy_from_slice(&(0x40u32).to_le_bytes());
        image[0x40..0x44].copy_from_slice(b"PE\0\0");
        image[0x40 + 6..0x40 + 8].copy_from_slice(&1u16.to_le_bytes());
        image[0x40 + 20..0x40 + 22].copy_from_slice(&0xE0u16.to_le_bytes());
        let table = 0x40 + 24 + 0xE0;
        image[table + 8..table + 12].copy_from_slice(&0x200u32.to_le_bytes());
        image[table + 12..table + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        image[table + 16..table + 20].copy_from_slice(&0x200u32.to_le_bytes());
        image[table + 20..table + 24].copy_from_slice(&0x200u32.to_le_bytes());
        image[0x200..0x200 + payload.len()].copy_from_slice(payload);
        image
    }

    #[test]
    fn cloudmusic_process_matching_accepts_variants_but_not_the_reporter() {
        assert!(is_cloudmusic_process("cloudmusic.exe"));
        assert!(is_cloudmusic_process("CloudMusic.exe"));
        assert!(is_cloudmusic_process("cloudmusic3.exe"));
        // 3.x 的 reporter 子进程不带 cloudmusic.dll，不能拿来读内存。
        assert!(!is_cloudmusic_process("cloudmusic_reporter.exe"));
        assert!(!is_cloudmusic_process("QQMusic.exe"));
        assert!(!is_cloudmusic_process(""));
    }

    #[test]
    fn lyric_response_takes_the_lrc_field() {
        let body =
            r#"{"lrc":{"version":1,"lyric":"[00:00.000]歌名\n[00:12.300]第一句"},"code":200}"#;
        assert_eq!(
            lyric_api::parse_response(body).as_deref(),
            Some("[00:00.000]歌名\n[00:12.300]第一句")
        );
    }

    #[test]
    fn search_response_takes_the_first_song_id() {
        let body =
            r#"{"result":{"songs":[{"id":1901371647,"name":"海阔天空"},{"id":2}]},"code":200}"#;
        assert_eq!(
            lyric_api::parse_search_id(body).as_deref(),
            Some("1901371647")
        );
        // 有的回包把 id 写成字符串。
        let body = r#"{"result":{"songs":[{"id":"347230"}]}}"#;
        assert_eq!(lyric_api::parse_search_id(body).as_deref(), Some("347230"));
        // 没搜到 / 坏 JSON。
        assert_eq!(
            lyric_api::parse_search_id(r#"{"result":{"songs":[]}}"#),
            None
        );
        assert_eq!(lyric_api::parse_search_id("not json"), None);
        // 字符串 id 非纯数字：不能拼进歌词 URL，直接拒绝。
        let body = r#"{"result":{"songs":[{"id":"347230&lv=0"}]}}"#;
        assert_eq!(lyric_api::parse_search_id(body), None);
    }

    #[test]
    fn lyric_fetch_rejects_non_numeric_song_id_without_a_request() {
        assert!(lyric_api::is_valid_song_id("1901371647"));
        assert!(!lyric_api::is_valid_song_id(""));
        assert!(!lyric_api::is_valid_song_id("123&lv=0"));
        assert!(!lyric_api::is_valid_song_id("12a3"));
        assert!(!lyric_api::is_valid_song_id(" 123"));
        // 非数字 id 在发请求前就被拒绝（这里若真发了网络请求，测试环境会挂/失败）。
        assert_eq!(lyric_api::fetch("123&lv=0"), None);
        assert_eq!(lyric_api::fetch(""), None);
        assert_eq!(lyric_api::search_song_id("   "), None);
    }

    #[test]
    fn search_query_is_percent_encoded() {
        assert_eq!(
            lyric_api::encode_query("海阔天空 Beyond"),
            "%E6%B5%B7%E9%98%94%E5%A4%A9%E7%A9%BA%20Beyond"
        );
    }

    #[test]
    fn empty_or_broken_lyric_response_is_none() {
        // 纯音乐：接口回的是空歌词。
        assert_eq!(lyric_api::parse_response(r#"{"lrc":{"lyric":""}}"#), None);
        // 纯音乐有时回 nolyric / uncollected。
        assert_eq!(
            lyric_api::parse_response(r#"{"nolyric":true,"code":200}"#),
            None
        );
        assert_eq!(lyric_api::parse_response("<html>502</html>"), None);
    }

    #[test]
    fn lyric_cache_resets_on_track_change() {
        let mut cache = lyric_api::Cache::default();
        assert_eq!(cache.get("1"), "");
        assert!(cache.should_fetch("1", 0.0));
        cache.finish("1", Some("[00:00.000]A".to_string()));
        assert_eq!(cache.get("1"), "[00:00.000]A");
        // 换歌：旧歌词立刻消失，不能把上一首的歌词挂到新歌上。
        assert_eq!(cache.get("2"), "");
        // 旧请求晚到也不能写进新歌。
        cache.finish("1", Some("[00:00.000]B".to_string()));
        assert_eq!(cache.get("2"), "");
    }

    #[test]
    fn lyric_cache_retries_empty_results_until_the_limit() {
        let mut cache = lyric_api::Cache::default();
        assert!(cache.should_fetch("7", 0.0));
        // 在途期间不重复发。
        assert!(!cache.should_fetch("7", 0.0));
        cache.finish("7", None);
        // 到点之前不发。
        assert!(!cache.should_fetch("7", 1.0));
        // 到点后再发。
        assert!(cache.should_fetch("7", lyric_api::RETRY_SECONDS));
        cache.finish("7", Some("[00:00.000]有词".to_string()));
        assert_eq!(cache.get("7"), "[00:00.000]有词");
        // 已经有词就不再请求。
        assert!(!cache.should_fetch("7", 1e9));
    }

    #[test]
    fn lyric_cache_gives_up_after_max_attempts() {
        let mut cache = lyric_api::Cache::default();
        for attempt in 0..lyric_api::MAX_ATTEMPTS {
            let now = attempt as f64 * lyric_api::RETRY_SECONDS;
            assert!(cache.should_fetch("9", now), "第 {attempt} 次应该发");
            cache.finish("9", None);
        }
        assert!(!cache.should_fetch("9", 1e9), "超过上限后不再请求");
    }

    #[test]
    fn raw_offset_maps_through_the_section_table() {
        let image = image_with_payload(&[]);
        assert_eq!(pe::raw_to_rva(&image, 0x210), Some(0x1010));
        assert_eq!(pe::raw_to_rva(&image, 0x300), Some(0x1100));
        assert_eq!(pe::raw_to_rva(&image, 0x100), None);
        assert_eq!(pe::raw_to_rva(b"not a pe", 0), None);
        // 损坏 PE 给出天文数字的 PE 头偏移：拒绝而不是加法溢出 panic。
        let mut broken = vec![0u8; 64];
        broken[0..2].copy_from_slice(b"MZ");
        broken[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(pe::raw_to_rva(&broken, 0), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn process_scan_is_empty_off_windows() {
        // 非 Windows 不触碰 win32：候选为空、可见进程数 0，poll 走不可用文案。
        let scan = scan_processes();
        assert!(scan.pids.is_empty());
        assert_eq!(scan.visible, 0);
    }

    #[test]
    fn signature_scan_respects_wildcards_and_rip_displacement() {
        // 48 8D 0D <rel32> 之后跟一条可以随便填的字节。
        let mut payload = vec![0u8; 16];
        payload[0] = 0x48;
        payload[1] = 0x8D;
        payload[2] = 0x0D;
        // 文件偏移 0x203 处的 rel32；指令结束文件偏移 0x207 → RVA 0x1007。
        // 目标 RVA 0x2000 → displacement = 0x2000 - 0x1007 = 0xFF9。
        payload[3..7].copy_from_slice(&0xFF9i32.to_le_bytes());
        payload[7] = 0xE8;
        let image = image_with_payload(&payload);

        let signature = pe::parse_signature("48 8D 0D ?? ?? ?? ?? E8");
        assert_eq!(pe::find_signature(&image, &signature), Some(0x200));
        assert_eq!(
            pe::rip_target_rva(&image, "48 8D 0D ?? ?? ?? ?? E8", 3),
            Some(0x2000)
        );
        assert_eq!(
            pe::rip_target_rva(&image, "48 8D 0D ?? ?? ?? ?? E8", 0),
            None
        );
        assert_eq!(
            pe::find_signature(&image, &pe::parse_signature("AA BB")),
            None
        );
    }

    #[test]
    fn string_object_reads_length_and_inline_text() {
        let mut object = [0u8; 24];
        object[..6].copy_from_slice(b"123456");
        object[16..24].copy_from_slice(&6u64.to_le_bytes());
        assert_eq!(string_object::read_length(&object), Some(6));
        assert_eq!(
            string_object::inline_data(&object, 6).as_deref(),
            Some("123456")
        );

        object[16..24].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(string_object::read_length(&object), None);
        object[16..24].copy_from_slice(&129u64.to_le_bytes());
        assert_eq!(string_object::read_length(&object), None);
        object[16..24].copy_from_slice(&16u64.to_le_bytes());
        assert_eq!(string_object::inline_data(&object, 16), None);
    }

    #[test]
    fn song_id_requires_decimal_prefix() {
        assert_eq!(string_object::song_id("12345_夜曲"), Some("12345"));
        assert_eq!(string_object::song_id("abc_12345"), None);
        assert_eq!(string_object::song_id(""), None);
        assert_eq!(string_object::song_id("_123"), None);
    }

    #[test]
    fn playing_list_matches_by_song_id_and_joins_artists() {
        let json = r#"{"list":[
            {"track":{"id":1,"name":"别的歌","artists":[{"name":"别人"}]}},
            {"track":{"id":123456,"name":"某首歌","artists":[{"name":"某人"},{"name":"另一位"}],
             "album":{"name":"某张专辑","picUrl":"http://x/y.jpg"},"duration":240000}}
        ]}"#;
        let local = playing_list::parse(json, "123456").expect("应命中");
        assert_eq!(local.track.title, "某首歌");
        assert_eq!(local.track.artist, "某人/另一位");
        assert_eq!(local.track.album, "某张专辑");
        assert_eq!(local.track.artwork_url, "http://x/y.jpg");
        assert_eq!(local.duration_ms, 240000);
        assert!(playing_list::parse(json, "999").is_none());
        assert!(playing_list::parse("不是 JSON", "123456").is_none());
    }

    #[test]
    fn playing_list_falls_back_to_cover_and_entry_id() {
        let json = r#"{"list":[{"id":"777","track":{"name":"歌","album":{"cover":"c.jpg"}}}]}"#;
        let local = playing_list::parse(json, "777").expect("entry.id 也应匹配");
        assert_eq!(local.track.artwork_url, "c.jpg");
        assert_eq!(local.duration_ms, 0);
    }

    /// 真机取证（只读）：先打印三项诊断，再轮询 3 次。
    ///
    /// 不调任何控制方法，不会让播放器开始播放。
    #[test]
    #[ignore = "需要本机运行网易云音乐 3.x，并已加载 cloudmusic.dll"]
    fn real_machine_reads_current_track() {
        #[cfg(windows)]
        {
            let pids = cloudmusic_pids();
            println!(
                "netease diagnostics: process_ids({PROCESS_NAME})={pids:?}（{} 个，含窗口类兜底）",
                pids.len()
            );
            for pid in &pids {
                println!(
                    "netease diagnostics: OpenProcess({pid}) 成功={}",
                    crate::win32::Process::open(*pid).is_some()
                );
            }
            for aumid in AUMID_CANDIDATES {
                let mut probe = crate::gsmtc::GsmtcPlayer::for_aumid(aumid);
                let probe_snapshot = probe.poll();
                let found = probe_snapshot.status != PlaybackStatus::Unavailable
                    || !probe_snapshot.track.is_empty();
                println!(
                    "netease diagnostics: AUMID={aumid:?} 会话存在={found} status={:?} title={:?}",
                    probe_snapshot.status, probe_snapshot.track.title
                );
                probe.close();
            }
        }

        let mut player = NeteasePlayer::new();
        for round in 0..3 {
            let snapshot = player.poll();
            println!(
                "netease round {round}: status={:?} title={:?} artist={:?} album={:?} \
                 position={}ms duration={}ms error={:?} module={:?}",
                snapshot.status,
                snapshot.track.title,
                snapshot.track.artist,
                snapshot.track.album,
                snapshot.position_ms,
                snapshot.duration_ms,
                snapshot.error,
                player.module_path()
            );
            player.settle();
        }
        player.close();
    }
}
