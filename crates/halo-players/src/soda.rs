//! 汽水音乐适配器（spec §9 / §11）。
//!
//! 来源：reports/spec_players.md §9（LMDB 页校验、metadata_digest、msgpackr 扩展记录、
//! 歌词记录字段、时间轴外推）与 §11（2.5 s 歌词 / 0.75 s 进程）；
//! 原版 players/soda.py、players/soda_cache.py。
//!
//! 播放状态走 GSMTC。歌词缓存只实现到「LMDB 元数据 + msgpackr 解码 + 记录提取」，
//! 还没有把缓存里的歌词按曲目挂到播放快照上（见 F18 文档的遗留项）。
//! 汽水未运行时返回 Unavailable，不启动任何进程。

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot};
use crate::support;
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};

/// 进程名（原版 _PROCESS_KEY）。
///
/// 只留一个写法：`win32::process_ids` 本就大小写不敏感，
/// 再列一个全小写的 `sodamusic.exe` 只会让每轮 poll 白扫第二遍全量进程枚举。
pub const PROCESS_NAMES: [&str; 1] = ["SodaMusic.exe"];
/// 媒体状态轮询间隔（spec §11：汽水 0.75 s）。
pub const POLL_INTERVAL_SECONDS: f64 = 0.75;
/// 歌词缓存目录（相对 %APPDATA%）。
pub const CACHE_RELATIVE_PATH: &str = "SodaMusic/LunaCacheV2/entries.db";

/// LMDB 元数据解析（soda_cache.cache_generation）。
pub mod lmdb {
    use sha2::{Digest, Sha256};
    /// 单页读取上限（原版 head read 131072 与总上限共同生效）。
    pub const MAX_READ_BYTES: usize = 134_217_728;
    pub const MIN_PAGE_SIZE: u32 = 1024;
    pub const MAX_PAGE_SIZE: u32 = 65536;
    const PAGE_MAGIC: u32 = 0xBEEF_C0DE;
    const PAGE_VERSION: u32 = 2;
    const PAGE_FLAGS: u16 = 8;
    const META_PROBE: usize = 192;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CacheError {
        UnsupportedPageSize,
        NoValidMetadata,
        TooShort,
    }

    impl CacheError {
        pub fn message(self) -> &'static str {
            match self {
                Self::UnsupportedPageSize => "unsupported LMDB page size",
                Self::NoValidMetadata => "no valid LMDB metadata",
                Self::TooShort => "LMDB 元数据不完整",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Meta {
        pub page_size: u32,
        pub transaction: u64,
        pub root: u64,
        pub last_page: u64,
        pub entries: u64,
        pub digest: [u8; 32],
    }

    fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            data.get(offset..offset + 2)?.try_into().ok()?,
        ))
    }

    fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            data.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }

    fn read_u64(data: &[u8], offset: usize) -> Option<u64> {
        Some(u64::from_le_bytes(
            data.get(offset..offset + 8)?.try_into().ok()?,
        ))
    }

    fn page_is_valid(data: &[u8], index: u64, page_size: u32) -> bool {
        let base = (index as usize).saturating_mul(page_size as usize);
        read_u64(data, base) == Some(index)
            && read_u16(data, base + 18) == Some(PAGE_FLAGS)
            && read_u32(data, base + 24) == Some(PAGE_MAGIC)
            && read_u32(data, base + 28) == Some(PAGE_VERSION)
            && read_u32(data, base + 48) == Some(page_size)
    }

    /// 解析 entries.db 头部：校验 0/1 两页，选 transaction 最大的元数据页。
    pub fn parse(data: &[u8]) -> Result<Meta, CacheError> {
        if data.len() < META_PROBE {
            return Err(CacheError::TooShort);
        }
        let page_size = read_u32(data, 48).ok_or(CacheError::TooShort)?;
        if !(MIN_PAGE_SIZE..=MAX_PAGE_SIZE).contains(&page_size) || !page_size.is_power_of_two() {
            return Err(CacheError::UnsupportedPageSize);
        }
        let mut chosen: Option<(usize, u64)> = None;
        for index in 0..2u64 {
            if !page_is_valid(data, index, page_size) {
                continue;
            }
            let base = (index as usize) * page_size as usize;
            let transaction = read_u64(data, base + 152).unwrap_or(0);
            if chosen.is_none_or(|(_, best)| transaction > best) {
                chosen = Some((base, transaction));
            }
        }
        let Some((base, transaction)) = chosen else {
            return Err(CacheError::NoValidMetadata);
        };
        let second = page_size as usize;
        if data.len() < second + META_PROBE {
            return Err(CacheError::TooShort);
        }
        let mut hasher = Sha256::new();
        hasher.update(&data[..META_PROBE]);
        hasher.update(&data[second..second + META_PROBE]);
        let digest: [u8; 32] = hasher.finalize().into();
        Ok(Meta {
            page_size,
            transaction,
            root: read_u64(data, base + 136).unwrap_or(0),
            last_page: read_u64(data, base + 144).unwrap_or(0),
            entries: read_u64(data, base + 128).unwrap_or(0),
            digest,
        })
    }
}

/// msgpackr 解码（支持扩展记录引用与结构共享）。
pub mod msgpack {
    use std::collections::{HashMap, HashSet};

    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        Int(i64),
        Float(f64),
        Str(String),
        Binary(Vec<u8>),
        Array(Vec<Value>),
        Map(Vec<(String, Value)>),
        Extension(i8, Vec<u8>),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DecodeError {
        Truncated,
        Limit,
        InvalidField,
        Trailing,
        InvalidRecord,
    }

    impl DecodeError {
        pub fn message(self) -> &'static str {
            match self {
                Self::Truncated => "truncated MessagePack value",
                Self::Limit => "MessagePack structure limit",
                Self::InvalidField => "invalid or repeated MessagePack field",
                Self::Trailing => "extra data after MessagePack record",
                Self::InvalidRecord => "invalid MessagePack record fields",
            }
        }
    }

    const MAX_DEPTH: usize = 64;
    const MAX_VALUES: i64 = 100_000;
    const MAX_RECORD_FIELDS: usize = 1024;
    const RECORD_EXT: i8 = 114;

    pub struct Decoder<'a> {
        data: &'a [u8],
        position: usize,
        depth: usize,
        remaining: i64,
        records: HashMap<i64, Vec<String>>,
        two_byte: HashSet<u8>,
    }

    impl<'a> Decoder<'a> {
        pub fn new(data: &'a [u8]) -> Self {
            Self {
                data,
                position: 0,
                depth: 0,
                remaining: MAX_VALUES,
                records: HashMap::new(),
                two_byte: HashSet::new(),
            }
        }

        pub fn position(&self) -> usize {
            self.position
        }

        fn take(&mut self, size: usize) -> Result<&'a [u8], DecodeError> {
            let end = self
                .position
                .checked_add(size)
                .ok_or(DecodeError::Truncated)?;
            let slice = self
                .data
                .get(self.position..end)
                .ok_or(DecodeError::Truncated)?;
            self.position = end;
            Ok(slice)
        }

        fn uint(&mut self, size: usize) -> Result<u64, DecodeError> {
            let bytes = self.take(size)?;
            let mut value = 0u64;
            for (index, byte) in bytes.iter().enumerate() {
                value |= u64::from(*byte) << (8 * index);
            }
            Ok(value)
        }

        fn int(&mut self, size: usize) -> Result<i64, DecodeError> {
            let bytes = self.take(size)?;
            let mut value = 0u64;
            for (index, byte) in bytes.iter().enumerate() {
                value |= u64::from(*byte) << (8 * index);
            }
            let shift = 64 - 8 * size;
            Ok(((value << shift) as i64) >> shift)
        }

        fn string(&mut self, length: usize) -> Result<Value, DecodeError> {
            let bytes = self.take(length)?;
            String::from_utf8(bytes.to_vec())
                .map(Value::Str)
                .map_err(|_| DecodeError::InvalidField)
        }

        fn array(&mut self, count: usize) -> Result<Value, DecodeError> {
            if count as i64 > self.remaining {
                return Err(DecodeError::Limit);
            }
            let mut items = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                items.push(self.read()?);
            }
            Ok(Value::Array(items))
        }

        fn map(&mut self, count: usize) -> Result<Value, DecodeError> {
            if (count as i64) * 2 > self.remaining {
                return Err(DecodeError::Limit);
            }
            let mut entries = Vec::with_capacity(count.min(1024));
            let mut seen: HashSet<String> = HashSet::new();
            for _ in 0..count {
                let key = match self.read()? {
                    Value::Str(key) => key,
                    _ => return Err(DecodeError::InvalidField),
                };
                if !seen.insert(key.clone()) {
                    return Err(DecodeError::InvalidField);
                }
                let value = self.read()?;
                entries.push((key, value));
            }
            Ok(Value::Map(entries))
        }

        fn record(&mut self, id: i64) -> Result<Value, DecodeError> {
            let Some(fields) = self.records.get(&id).cloned() else {
                return Err(DecodeError::InvalidRecord);
            };
            let mut entries = Vec::with_capacity(fields.len());
            for field in fields {
                let value = self.read()?;
                entries.push((field, value));
            }
            Ok(Value::Map(entries))
        }

        fn extension(&mut self, length: usize) -> Result<Value, DecodeError> {
            let kind = self.int(1)? as i8;
            if kind == RECORD_EXT && (length == 1 || length == 2) {
                let data = self.take(length)?.to_vec();
                let first = data[0] & 0x3f;
                let mut record_id = i64::from(first);
                if length == 2 {
                    record_id += i64::from(data[1]) << 5;
                    if data[1] == 0 {
                        self.two_byte.insert(first);
                    }
                    if first < 32 {
                        record_id = -record_id;
                    }
                }
                let keys = match self.read()? {
                    Value::Array(items) => items,
                    _ => return Err(DecodeError::InvalidRecord),
                };
                let mut fields = Vec::with_capacity(keys.len());
                for item in keys {
                    let Value::Str(field) = item else {
                        return Err(DecodeError::InvalidRecord);
                    };
                    if fields.len() >= MAX_RECORD_FIELDS || fields.contains(&field) {
                        return Err(DecodeError::InvalidRecord);
                    }
                    fields.push(field);
                }
                self.records.insert(record_id, fields);
                return self.record(record_id);
            }
            let data = self.take(length)?.to_vec();
            if kind == 0 && length == 1 {
                return Ok(Value::Null);
            }
            Ok(Value::Extension(kind, data))
        }

        pub fn read(&mut self) -> Result<Value, DecodeError> {
            if self.depth >= MAX_DEPTH {
                return Err(DecodeError::Limit);
            }
            self.remaining -= 1;
            if self.remaining < 0 {
                return Err(DecodeError::Limit);
            }
            let tag = self.uint(1)? as u8;
            self.depth += 1;
            let result = self.read_tag(tag);
            self.depth -= 1;
            result
        }

        fn read_tag(&mut self, tag: u8) -> Result<Value, DecodeError> {
            match tag {
                0x00..=0x7f => {
                    if tag >= 0x40 {
                        let mut id = i64::from(tag & 0x3f);
                        if self.two_byte.contains(&(tag & 0x3f)) {
                            let high = self.take(1)?[0];
                            id += i64::from(high) << 5;
                            if (tag & 0x3f) < 32 {
                                id = -id;
                            }
                        } else if (tag & 0x3f) < 32 && !self.records.contains_key(&id) {
                            // 单字节定义的负数记录号。
                            if self.records.contains_key(&-id) {
                                id = -id;
                            }
                        }
                        return self.record(id);
                    }
                    Ok(Value::Int(i64::from(tag)))
                }
                0x80..=0x8f => self.map(usize::from(tag & 0x0f)),
                0x90..=0x9f => self.array(usize::from(tag & 0x0f)),
                0xa0..=0xbf => self.string(usize::from(tag & 0x1f)),
                0xc0 => Ok(Value::Null),
                0xc1 => Err(DecodeError::InvalidField),
                0xc2 => Ok(Value::Bool(false)),
                0xc3 => Ok(Value::Bool(true)),
                0xc4 => {
                    let length = self.uint(1)? as usize;
                    Ok(Value::Binary(self.take(length)?.to_vec()))
                }
                0xc5 => {
                    let length = self.uint(2)? as usize;
                    Ok(Value::Binary(self.take(length)?.to_vec()))
                }
                0xc6 => {
                    let length = self.uint(4)? as usize;
                    Ok(Value::Binary(self.take(length)?.to_vec()))
                }
                0xc7 => {
                    let length = self.uint(1)? as usize;
                    self.extension(length)
                }
                0xc8 => {
                    let length = self.uint(2)? as usize;
                    self.extension(length)
                }
                0xc9 => {
                    let length = self.uint(4)? as usize;
                    self.extension(length)
                }
                0xca => {
                    let bits = self.uint(4)? as u32;
                    Ok(Value::Float(f64::from(f32::from_bits(bits))))
                }
                0xcb => {
                    let bits = self.uint(8)?;
                    Ok(Value::Float(f64::from_bits(bits)))
                }
                0xcc => Ok(Value::Int(self.uint(1)? as i64)),
                0xcd => Ok(Value::Int(self.uint(2)? as i64)),
                0xce => Ok(Value::Int(self.uint(4)? as i64)),
                0xcf => Ok(Value::Int(self.uint(8)? as i64)),
                0xd0 => Ok(Value::Int(self.int(1)?)),
                0xd1 => Ok(Value::Int(self.int(2)?)),
                0xd2 => Ok(Value::Int(self.int(4)?)),
                0xd3 => Ok(Value::Int(self.int(8)?)),
                0xd4..=0xd8 => {
                    let length = 1usize << (tag - 0xd4);
                    self.extension(length)
                }
                0xd9 => {
                    let length = self.uint(1)? as usize;
                    self.string(length)
                }
                0xda => {
                    let length = self.uint(2)? as usize;
                    self.string(length)
                }
                0xdb => {
                    let length = self.uint(4)? as usize;
                    self.string(length)
                }
                0xdc => {
                    let count = self.uint(2)? as usize;
                    self.array(count)
                }
                0xdd => {
                    let count = self.uint(4)? as usize;
                    self.array(count)
                }
                0xde => {
                    let count = self.uint(2)? as usize;
                    self.map(count)
                }
                0xdf => {
                    let count = self.uint(4)? as usize;
                    self.map(count)
                }
                0xe0..=0xff => Ok(Value::Int(i64::from(tag) - 256)),
            }
        }
    }

    /// 解码完整的一段 msgpackr 数据，尾部多余字节报错。
    pub fn decode(data: &[u8]) -> Result<Value, DecodeError> {
        let mut decoder = Decoder::new(data);
        let value = decoder.read()?;
        if decoder.position() != data.len() {
            return Err(DecodeError::Trailing);
        }
        Ok(value)
    }
}

/// 从 msgpackr 解码结果里取歌词记录（原版 soda_cache.lyric_record）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SodaLyric {
    pub track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub content: String,
}

fn map_get<'a>(value: &'a msgpack::Value, key: &str) -> Option<&'a msgpack::Value> {
    let msgpack::Value::Map(entries) = value else {
        return None;
    };
    entries
        .iter()
        .find(|(field, _)| field == key)
        .map(|(_, value)| value)
}

fn as_str(value: &msgpack::Value) -> Option<&str> {
    match value {
        msgpack::Value::Str(text) => Some(text),
        _ => None,
    }
}

fn artist_names(value: &msgpack::Value) -> Vec<String> {
    let msgpack::Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            msgpack::Value::Str(name) => Some(name.clone()),
            msgpack::Value::Map(_) => map_get(item, "name").and_then(as_str).map(str::to_string),
            _ => None,
        })
        .collect()
}

/// 提取一条歌词缓存记录；字段不一致时返回 None（绝不子串匹配）。
pub fn lyric_record(value: &msgpack::Value) -> Option<SodaLyric> {
    let info = map_get(value, "info")?;
    let detail = map_get(info, "mediaDetail")?;
    let playable = map_get(detail, "playable")?;
    let response = map_get(detail, "response")?;
    if !matches!(playable, msgpack::Value::Map(_)) {
        return None;
    }
    let lyric = map_get(response, "lyric")?;
    let track = map_get(response, "track")?;
    let track_id = map_get(track, "id").and_then(as_str)?;
    if track_id.is_empty() {
        return None;
    }
    if map_get(info, "trackId").and_then(as_str) != Some(track_id) {
        return None;
    }
    if map_get(playable, "id").and_then(as_str) != Some(track_id) {
        return None;
    }
    if let Some(nested) = map_get(playable, "track") {
        if let Some(nested_id) = map_get(nested, "id").and_then(as_str) {
            if nested_id != track_id {
                return None;
            }
        }
    }
    let title = map_get(track, "name").and_then(as_str)?.to_string();
    let artists = map_get(track, "artists")
        .map(artist_names)
        .unwrap_or_default();
    let content = map_get(lyric, "content").and_then(as_str)?.to_string();
    Some(SodaLyric {
        track_id: track_id.to_string(),
        title,
        artists,
        content,
    })
}

/// 时间轴外推：播放中按 rate 把上一次观测的位置往后推。
pub fn extrapolate(position_ms: i64, elapsed_seconds: f64, rate: f64, playing: bool) -> i64 {
    if !playing || !rate.is_finite() || rate <= 0.0 {
        return position_ms.max(0);
    }
    let elapsed_ms = (elapsed_seconds * rate * 1000.0).round();
    (position_ms + elapsed_ms as i64).max(0)
}

/// 汽水的增强歌词行 [start,len] 与逐字标签。
fn strip_word_tags(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            if let Some(length) = tag_length(&bytes[index..]) {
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

fn tag_length(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let mut index = 1usize;
    while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b',') {
        index += 1;
    }
    (index > 1 && index < bytes.len() && bytes[index] == b'>').then_some(index + 1)
}

/// 增强歌词转标准 LRC（原版 _enhanced_to_lrc）。
pub fn enhanced_to_lrc(text: &str) -> Option<String> {
    let mut lines = Vec::new();
    for raw in text.lines() {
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

/// 从两段候选文本里选歌词：至少两行才采用，增强行优先。
pub fn lyric_candidate(enhanced: Option<&str>, standard: Option<&str>) -> Option<String> {
    let enhanced = enhanced
        .and_then(enhanced_to_lrc)
        .filter(|text| text.lines().count() >= 2);
    if enhanced.is_some() {
        return enhanced;
    }
    standard
        .map(ToString::to_string)
        .filter(|text| text.lines().filter(|line| !line.trim().is_empty()).count() >= 2)
}

/// 汽水音乐适配器。
pub struct SodaPlayer {
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    last: PlayerSnapshot,
    closed: bool,
    media: Option<Box<dyn PlayerAdapter>>,
    observed_at: f64,
    observed_position: i64,
    observed_playing: bool,
}

impl Default for SodaPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl SodaPlayer {
    pub fn new() -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        Self {
            clock,
            throttle,
            last: PlayerSnapshot::unavailable("soda", "汽水音乐尚未连接"),
            closed: false,
            media: None,
            observed_at: 0.0,
            observed_position: 0,
            observed_playing: false,
        }
    }

    fn media(&mut self) -> &mut dyn PlayerAdapter {
        self.media
            .get_or_insert_with(crate::platform_player)
            .as_mut()
    }

    #[cfg(windows)]
    fn observe(&mut self, now: f64) -> PlayerSnapshot {
        let running = PROCESS_NAMES
            .iter()
            .any(|name| !crate::win32::process_ids(name).is_empty());
        if !running {
            return PlayerSnapshot::unavailable("soda", "未找到汽水音乐，请先打开汽水音乐");
        }
        let mut snapshot = self.media().poll();
        if snapshot.status == PlaybackStatus::Unavailable {
            return PlayerSnapshot::unavailable("soda", "汽水音乐没有可用的媒体会话");
        }
        snapshot.player_id = "soda".to_string();
        let playing = snapshot.status == PlaybackStatus::Playing;
        if playing && self.observed_playing && snapshot.position_ms == self.observed_position {
            snapshot.position_ms = extrapolate(
                snapshot.position_ms,
                now - self.observed_at,
                if snapshot.rate > 0.0 {
                    snapshot.rate
                } else {
                    1.0
                },
                true,
            );
        }
        self.observed_at = now;
        self.observed_position = snapshot.position_ms;
        self.observed_playing = playing;
        snapshot
    }

    #[cfg(not(windows))]
    fn observe(&mut self, _now: f64) -> PlayerSnapshot {
        PlayerSnapshot::unavailable("soda", "汽水音乐适配仅支持 Windows")
    }
}

impl PlayerAdapter for SodaPlayer {
    fn id(&self) -> &'static str {
        "soda"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return self.last.clone();
        }
        if !self.throttle.due() {
            return self.last.clone();
        }
        let snapshot = self.observe((self.clock)());
        // 汽水没开 / 没会话时退避，别每 0.75 s 全量枚举一次进程。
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
        self.last = PlayerSnapshot::unavailable("soda", "汽水音乐适配器已关闭");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_pages(page_size: usize, transactions: [u64; 2]) -> Vec<u8> {
        let mut data = vec![0u8; page_size * 2 + 256];
        for (index, transaction) in transactions.iter().enumerate() {
            let base = index * page_size;
            data[base..base + 8].copy_from_slice(&(index as u64).to_le_bytes());
            data[base + 18..base + 20].copy_from_slice(&8u16.to_le_bytes());
            data[base + 24..base + 28].copy_from_slice(&0xBEEF_C0DEu32.to_le_bytes());
            data[base + 28..base + 32].copy_from_slice(&2u32.to_le_bytes());
            data[base + 48..base + 52].copy_from_slice(&(page_size as u32).to_le_bytes());
            data[base + 128..base + 136].copy_from_slice(&9u64.to_le_bytes());
            data[base + 136..base + 144].copy_from_slice(&3u64.to_le_bytes());
            data[base + 144..base + 152].copy_from_slice(&5u64.to_le_bytes());
            data[base + 152..base + 160].copy_from_slice(&transaction.to_le_bytes());
        }
        data
    }

    #[test]
    fn lmdb_meta_picks_the_newest_transaction() {
        let data = build_pages(4096, [7, 11]);
        let meta = lmdb::parse(&data).expect("两页都合法");
        assert_eq!(meta.page_size, 4096);
        assert_eq!(meta.transaction, 11);
        assert_eq!(meta.root, 3);
        assert_eq!(meta.last_page, 5);
        assert_eq!(meta.entries, 9);
        assert_eq!(meta.digest.len(), 32);
    }

    #[test]
    fn lmdb_meta_rejects_bad_pages() {
        let mut data = build_pages(4096, [7, 11]);
        data[24] = 0;
        data[4096 + 24] = 0;
        assert_eq!(lmdb::parse(&data), Err(lmdb::CacheError::NoValidMetadata));

        let mut data = build_pages(4096, [7, 11]);
        data[48..52].copy_from_slice(&3000u32.to_le_bytes());
        assert_eq!(
            lmdb::parse(&data),
            Err(lmdb::CacheError::UnsupportedPageSize)
        );
        assert_eq!(lmdb::parse(&[0u8; 8]), Err(lmdb::CacheError::TooShort));
    }

    #[test]
    fn msgpack_decodes_nested_maps_and_arrays() {
        let bytes = b"\x82\xa1a\x01\xa1b\x93\x01\x02\x03";
        let value = msgpack::decode(bytes).expect("应能解码");
        assert_eq!(
            msgpack::decode(b"\x82\xa1a\x01\xa1b\x93\x01\x02\x03"),
            Ok(value.clone())
        );
        assert_eq!(
            value,
            msgpack::Value::Map(vec![
                ("a".to_string(), msgpack::Value::Int(1)),
                (
                    "b".to_string(),
                    msgpack::Value::Array(vec![
                        msgpack::Value::Int(1),
                        msgpack::Value::Int(2),
                        msgpack::Value::Int(3)
                    ])
                )
            ])
        );
    }

    #[test]
    fn msgpack_supports_record_extensions() {
        // fixext2, kind=114, data=[5,0], 字段表 [a,b]，随后是两条字段值。
        let bytes = b"\xd5\x72\x05\x00\x92\xa1a\xa1b\xa1x\x02";
        let value = msgpack::decode(bytes).expect("记录定义与引用应能解码");
        assert_eq!(
            value,
            msgpack::Value::Map(vec![
                ("a".to_string(), msgpack::Value::Str("x".to_string())),
                ("b".to_string(), msgpack::Value::Int(2))
            ])
        );
    }

    #[test]
    fn msgpack_reports_errors() {
        assert_eq!(
            msgpack::decode(b"\x92\x01"),
            Err(msgpack::DecodeError::Truncated)
        );
        assert_eq!(
            msgpack::decode(b"\x82\xa1a\x01\xa1a\x02"),
            Err(msgpack::DecodeError::InvalidField)
        );
        assert_eq!(
            msgpack::decode(b"\x01\x02"),
            Err(msgpack::DecodeError::Trailing)
        );
    }

    #[test]
    fn lyric_record_requires_consistent_ids() {
        let record = msgpack::Value::Map(vec![(
            "info".to_string(),
            msgpack::Value::Map(vec![
                ("trackId".to_string(), msgpack::Value::Str("42".into())),
                (
                    "mediaDetail".to_string(),
                    msgpack::Value::Map(vec![
                        (
                            "playable".to_string(),
                            msgpack::Value::Map(vec![
                                ("id".to_string(), msgpack::Value::Str("42".into())),
                                (
                                    "track".to_string(),
                                    msgpack::Value::Map(vec![(
                                        "id".to_string(),
                                        msgpack::Value::Str("42".into()),
                                    )]),
                                ),
                            ]),
                        ),
                        (
                            "response".to_string(),
                            msgpack::Value::Map(vec![
                                (
                                    "track".to_string(),
                                    msgpack::Value::Map(vec![
                                        ("id".to_string(), msgpack::Value::Str("42".into())),
                                        ("name".to_string(), msgpack::Value::Str("某歌".into())),
                                        (
                                            "artists".to_string(),
                                            msgpack::Value::Array(vec![msgpack::Value::Str(
                                                "某人".into(),
                                            )]),
                                        ),
                                    ]),
                                ),
                                (
                                    "lyric".to_string(),
                                    msgpack::Value::Map(vec![(
                                        "content".to_string(),
                                        msgpack::Value::Str("[0,1]你好".into()),
                                    )]),
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]),
        )]);
        let lyric = lyric_record(&record).expect("字段一致时应命中");
        assert_eq!(lyric.track_id, "42");
        assert_eq!(lyric.title, "某歌");
        assert_eq!(lyric.artists, vec!["某人".to_string()]);

        let mut mismatched = record.clone();
        if let msgpack::Value::Map(entries) = &mut mismatched {
            if let Some((_, msgpack::Value::Map(fields))) = entries.first_mut() {
                fields[0].1 = msgpack::Value::Str("43".into());
            }
        }
        assert_eq!(lyric_record(&mismatched), None);
    }

    #[test]
    fn timeline_extrapolation_only_advances_while_playing() {
        assert_eq!(extrapolate(1000, 2.0, 1.0, true), 3000);
        assert_eq!(extrapolate(1000, 2.0, 1.5, true), 4000);
        assert_eq!(extrapolate(1000, 2.0, 1.0, false), 1000);
        assert_eq!(extrapolate(-50, 0.0, 1.0, true), 0);
        assert_eq!(extrapolate(1000, 2.0, 0.0, true), 1000);
    }

    #[test]
    fn enhanced_lyrics_win_over_plain_text() {
        let enhanced = "[1000,500]<0,200>你<200,300>好\n[3000,500]世界";
        let lrc = lyric_candidate(Some(enhanced), Some("[00:01.000]纯文本\n[00:03.000]第二行"));
        assert_eq!(lrc.as_deref(), Some("[00:01.000]你好\n[00:03.000]世界"));
        assert_eq!(
            lyric_candidate(Some("[0,1]单行"), Some("[00:01.000]甲\n[00:02.000]乙")).as_deref(),
            Some("[00:01.000]甲\n[00:02.000]乙")
        );
        assert_eq!(lyric_candidate(None, Some("只有一行")), None);
    }

    #[test]
    #[ignore = "本机未安装汽水音乐，未验证真机路径"]
    fn real_machine_reads_current_track() {
        let mut player = SodaPlayer::new();
        for round in 0..3 {
            let snapshot = player.poll();
            println!(
                "soda round {round}: status={:?} title={:?} artist={:?} position={}ms error={:?}",
                snapshot.status,
                snapshot.track.title,
                snapshot.track.artist,
                snapshot.position_ms,
                snapshot.error
            );
            std::thread::sleep(std::time::Duration::from_millis(750));
        }
        player.close();
    }
}
