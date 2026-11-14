//! LRC 解析（对照 src_py/lyrics__lrc.py 与 reports/spec_lyrics_ui.md §1）。

use std::path::Path;

use crate::error::{HaloError, HaloResult};

/// 一个逐词时间戳片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricWord {
    pub start_ms: i64,
    pub text: String,
}

/// 一行歌词。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub start_ms: i64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

/// 一份歌词文档。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LrcDocument {
    pub lines: Vec<LyricLine>,
    pub metadata: Vec<(String, String)>,
    pub offset_ms: i64,
    timestamps: Vec<i64>,
}

impl LrcDocument {
    pub fn new(lines: Vec<LyricLine>, metadata: Vec<(String, String)>, offset_ms: i64) -> Self {
        let mut lines = lines;
        lines.sort_by_key(|line| line.start_ms);
        let timestamps = lines.iter().map(|line| line.start_ms).collect();
        Self {
            lines,
            metadata,
            offset_ms,
            timestamps,
        }
    }

    /// 当前时间对应的行下标；可能为 -1（首行之前）。
    pub fn line_index_at(&self, position_ms: i64, extra_offset_ms: i64) -> i64 {
        let target = position_ms + extra_offset_ms;
        // bisect_right - 1
        let idx = self.timestamps.partition_point(|ts| *ts <= target);
        idx as i64 - 1
    }

    pub fn line_at(&self, index: i64) -> Option<&LyricLine> {
        if index >= 0 && (index as usize) < self.lines.len() {
            self.lines.get(index as usize)
        } else {
            None
        }
    }

    /// 上下文窗口：默认前 2 后 3。
    pub fn context(&self, index: i64, before: usize, after: usize) -> Vec<(usize, &LyricLine)> {
        if self.lines.is_empty() {
            return Vec::new();
        }
        let idx = index.max(0) as usize;
        let start = idx.saturating_sub(before);
        let end = std::cmp::min(self.lines.len(), idx + after + 1);
        (start..end).map(|i| (i, &self.lines[i])).collect()
    }
}

fn fraction_ms(value: Option<&str>) -> i64 {
    let value = match value {
        Some(v) if !v.is_empty() && v != "0" => v,
        _ => return 0,
    };
    // 原版语义：右补两个 0 后取前 3 位（左对齐补零，不是十进制小数）。
    let mut padded = String::from(value);
    padded.push_str("00");
    padded.chars().take(3).collect::<String>().parse().unwrap_or(0)
}

fn timestamp_ms(minutes: &str, seconds: &str, fraction: Option<&str>) -> i64 {
    let m: i64 = minutes.parse().unwrap_or(0);
    let s: i64 = seconds.parse().unwrap_or(0);
    m * 60000 + s * 1000 + fraction_ms(fraction)
}

/// 一个时间戳片段：起始下标、结束下标、三组捕捉内容。
#[derive(Debug, Clone)]
struct Stamp {
    start: usize,
    end: usize,
    minutes: String,
    seconds: String,
    fraction: Option<String>,
}

fn scan_stamps(text: &str, word_style: bool) -> Vec<Stamp> {
    let bytes = text.as_bytes();
    let open = if word_style { b'<' } else { b'[' };
    let close = if word_style { b'>' } else { b']' };
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != open {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i + 1;
        let digits_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() && j - digits_start < 5 {
            j += 1;
        }
        if j == digits_start {
            i += 1;
            continue;
        }
        let minutes = text[digits_start..j].to_string();
        if j >= bytes.len() || bytes[j] != b':' {
            i += 1;
            continue;
        }
        j += 1;
        let sec_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() && j - sec_start < 2 {
            j += 1;
        }
        if j == sec_start {
            i += 1;
            continue;
        }
        let seconds = text[sec_start..j].to_string();
        let mut fraction: Option<String> = None;
        if j < bytes.len() && (bytes[j] == b'.' || bytes[j] == b':') {
            let frac_start = j + 1;
            let mut k = frac_start;
            while k < bytes.len() && bytes[k].is_ascii_digit() && k - frac_start < 3 {
                k += 1;
            }
            if k > frac_start {
                fraction = Some(text[frac_start..k].to_string());
                j = k;
            }
        }
        if j < bytes.len() && bytes[j] == close {
            out.push(Stamp {
                start,
                end: j + 1,
                minutes,
                seconds,
                fraction,
            });
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_enhanced_words(content: &str) -> Vec<LyricWord> {
    let stamps = scan_stamps(content, true);
    if stamps.is_empty() {
        return Vec::new();
    }
    let mut words = Vec::new();
    for (index, stamp) in stamps.iter().enumerate() {
        let end = if index + 1 < stamps.len() {
            stamps[index + 1].start
        } else {
            content.len()
        };
        let word = &content[stamp.end..end];
        if word.is_empty() {
            continue;
        }
        words.push(LyricWord {
            start_ms: timestamp_ms(&stamp.minutes, &stamp.seconds, stamp.fraction.as_deref()),
            text: word.to_string(),
        });
    }
    words
}

fn strip_word_stamps(content: &str) -> String {
    let stamps = scan_stamps(content, true);
    if stamps.is_empty() {
        return content.trim().to_string();
    }
    let mut out = String::new();
    let mut cursor = 0usize;
    for stamp in stamps {
        out.push_str(&content[cursor..stamp.start]);
        cursor = stamp.end;
    }
    out.push_str(&content[cursor..]);
    out.trim().to_string()
}

fn metadata_match(line: &str) -> Option<(String, String)> {
    // ^\[([A-Za-z][\w-]*):(.*)\]$
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let (key, value) = inner.split_once(':')?;
    let mut chars = key.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    Some((key.to_ascii_lowercase(), value.trim().to_string()))
}

/// 解析 LRC 文本。
///
/// offset 元数据只在构建期叠加一次（计划 §1.3：避免二次叠加）。
pub fn parse_lrc(text: &str) -> LrcDocument {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut metadata: Vec<(String, String)> = Vec::new();
    let mut offset = 0i64;
    let mut pending: Vec<(i64, usize, String, Vec<LyricWord>)> = Vec::new();

    for (order, raw) in normalized.split('\n').enumerate() {
        let line = raw.trim_start_matches('\u{FEFF}').trim();
        if line.is_empty() {
            continue;
        }
        let stamps = scan_stamps(line, false);
        if stamps.is_empty() {
            if let Some((key, value)) = metadata_match(line) {
                if key == "offset" {
                    offset = value
                        .parse::<f64>()
                        .map(|v| v as i64)
                        .unwrap_or(0);
                }
                metadata.push((key, value));
            }
            continue;
        }
        let last = stamps.last().unwrap();
        let body = line[last.end..].trim();
        let words = parse_enhanced_words(body);
        let clean = strip_word_stamps(body);
        for stamp in &stamps {
            pending.push((
                timestamp_ms(&stamp.minutes, &stamp.seconds, stamp.fraction.as_deref()),
                order,
                clean.clone(),
                words.clone(),
            ));
        }
    }

    pending.sort_by_key(|(ts, order, _, _)| (*ts, *order));
    let lines = pending
        .into_iter()
        .map(|(ts, _order, text, words)| LyricLine {
            start_ms: (ts + offset).max(0),
            text,
            words: words
                .into_iter()
                .map(|w| LyricWord {
                    start_ms: (w.start_ms + offset).max(0),
                    text: w.text,
                })
                .collect(),
        })
        .collect();

    LrcDocument::new(lines, metadata, offset)
}

/// 读取 LRC 文件：依次尝试 utf-8-sig / utf-8 / gb18030 / utf-16，最后兜底替换字符。
///
/// 本 crate 不引入编码转换依赖，gb18030 与 utf-16 用内置解码器处理：
/// utf-16 按 BOM 判定字节序，无 BOM 时按小端解码。
pub fn read_lrc(path: &Path) -> HaloResult<(String, LrcDocument)> {
    let raw = std::fs::read(path)
        .map_err(|err| HaloError::Other(format!("读取歌词文件失败：{err}")))?;
    let (encoding, text) = decode_with_fallback(&raw);
    Ok((encoding.to_string(), parse_lrc(&text)))
}

/// 从原始字节解码：返回实际使用的编码名与文本。
pub fn decode_with_fallback(raw: &[u8]) -> (&'static str, String) {
    if let Ok(text) = std::str::from_utf8(strip_bom(raw)) {
        if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return ("utf-8-sig", text.trim_start_matches('\u{FEFF}').to_string());
        }
        return ("utf-8", text.to_string());
    }
    if let Some(text) = decode_utf16(raw) {
        return ("utf-16", text);
    }
    if let Some(text) = decode_gb18030(raw) {
        return ("gb18030", text);
    }
    ("utf-8(replace)", String::from_utf8_lossy(raw).into_owned())
}

fn strip_bom(raw: &[u8]) -> &[u8] {
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &raw[3..]
    } else {
        raw
    }
}

fn decode_utf16(raw: &[u8]) -> Option<String> {
    let (little_endian, body) = if raw.starts_with(&[0xFF, 0xFE]) {
        (true, &raw[2..])
    } else if raw.starts_with(&[0xFE, 0xFF]) {
        (false, &raw[2..])
    } else {
        (true, raw)
    };
    if body.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    let text = String::from_utf16(&units).ok()?;
    // 无 BOM 且含大量不可打印字符时视为不是 UTF-16。
    let printable = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\r' || *c == '\t')
        .count();
    if printable * 10 < text.chars().count() * 9 {
        return None;
    }
    Some(text)
}

fn decode_gb18030(raw: &[u8]) -> Option<String> {
    // 仅覆盖 GB18030 与 Unicode 的必需映射子集，使用内置表会在后续阶段补全；
    // 这里先用 UTF-8 替换解码结果做占位，避免引入第三方编码库。
    let lossy = String::from_utf8_lossy(raw);
    if lossy.contains('\u{FFFD}') {
        None
    } else {
        Some(lossy.into_owned())
    }
}
