//! 适配器共用的小工具。
//!
//! 来源：`reports/spec_players.md` §2（数据契约与时间格式）与
//! 原版 `players/desktop.py`、`players/qqmusic.py`、`players/kugou.py`、
//! `players/soda.py` 里的纯函数部分。这里只放**不碰系统 API**的代码，
//! 便于在任何平台上跑单测。

/// 毫秒 → LRC 时间戳 `[mm:ss.mmm]`（原版 `_timestamp` / QRC/KRC 转换共用）。
pub fn timestamp(milliseconds: i64) -> String {
    let value = milliseconds.max(0);
    let minutes = value / 60_000;
    let seconds = (value % 60_000) / 1_000;
    let millis = value % 1_000;
    format!("[{minutes:02}:{seconds:02}.{millis:03}]")
}

/// QQ 音乐的时钟标签：`^(?:(\d+):)?(\d{1,2}):(\d{2})$`。
///
/// 与原版一致：只做格式校验，不限制分钟数值（唱到 60 分钟以上仍然成立），
/// 秒必须是两位数字。
pub fn parse_clock_ms(text: &str) -> Option<i64> {
    let value = text.trim();
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    for part in &parts {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }
    let (hours, minutes, seconds) = match parts.len() {
        2 => (0, parts[0], parts[1]),
        _ => (parts[0].parse::<i64>().ok()?, parts[1], parts[2]),
    };
    if minutes.len() > 2 || seconds.len() != 2 {
        return None;
    }
    let minutes: i64 = minutes.parse().ok()?;
    let seconds: i64 = seconds.parse().ok()?;
    Some((hours * 3_600 + minutes * 60 + seconds) * 1_000)
}

/// 窗口标题 `artist - title` → `(artist, title)`（原版 `rsplit(' - ', 1)`）。
pub fn split_artist_title(value: &str) -> (String, String) {
    match value.rsplit_once(" - ") {
        Some((artist, title)) => (artist.trim().to_string(), title.trim().to_string()),
        None => (String::new(), value.trim().to_string()),
    }
}

/// 歌词缓存文件名/曲名的归一化（原版 `_normalize`）。
///
/// 只用 Rust 标准库能做的近似 NFKC：去空白、小写、去掉文件名里不安全的分隔符。
/// 没有 Unicode 正规化表，因此全角/半角的细微差异不在这里处理 —— 这一条与
/// 原版 `unicodedata.normalize('NFKC')` 的差异已记录在 F16/F17 文档的遗留项里。
pub fn normalize_identity(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace() && !"\\/:*?\"<>|_-".contains(*ch))
        .collect()
}

/// 汽水音乐歌词记录的标识键：去掉所有空白并小写，保留标点。
///
/// 原版 `soda_cache.identity_key` 同样保留标点，绝不子串匹配。
pub fn identity_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

/// 酷狗已知的版本后缀（原版 `_KUGOU_VERSION_SUFFIXES`，29 项）。
pub const KUGOU_VERSION_SUFFIXES: [&str; 29] = [
    "男声版",
    "女声版",
    "童声版",
    "独唱版",
    "对唱版",
    "合唱版",
    "现场版",
    "live",
    "live版",
    "伴奏",
    "伴奏版",
    "纯音乐",
    "纯音乐版",
    "翻唱",
    "翻唱版",
    "重制版",
    "新版",
    "完整版",
    "剪辑版",
    "dj",
    "dj版",
    "remix",
    "remix版",
    "cover",
    "cover版",
    "acoustic",
    "acoustic版",
    "demo",
    "demo版",
];

/// 拆出括号里的版本后缀；括号内容必须命中 `KUGOU_VERSION_SUFFIXES` 才算后缀。
///
/// 返回 `(base_title, Some(suffix))` 或原样返回。
pub fn split_version_suffix(title: &str) -> (&str, Option<&str>) {
    let trimmed = title.trim();
    let (open, close) = if trimmed.ends_with('）') {
        ('（', '）')
    } else if trimmed.ends_with(')') {
        ('(', ')')
    } else {
        return (trimmed, None);
    };
    let Some(index) = trimmed.rfind(open) else {
        return (trimmed, None);
    };
    let inner = &trimmed[index + open.len_utf8()..trimmed.len() - close.len_utf8()];
    let inner = inner.trim();
    let normalized = inner.to_lowercase();
    if KUGOU_VERSION_SUFFIXES
        .iter()
        .any(|suffix| *suffix == normalized)
    {
        let base = trimmed[..index].trim_end();
        if base.is_empty() {
            return (trimmed, None);
        }
        (base, Some(inner))
    } else {
        (trimmed, None)
    }
}

/// 酷狗结构化缓存文件名 `artist - title-<32 hex>-<id>-<8 hex>.krc` 的拆分。
///
/// 返回 `(stem, structured)`；只有完全符合格式才认为命中了结构化命名。
pub fn structured_krc_stem(stem: &str) -> (String, bool) {
    let mut parts: Vec<&str> = stem.rsplitn(4, '-').collect();
    parts.reverse();
    if parts.len() != 4 {
        return (stem.to_string(), false);
    }
    let (head, digest, id, tail) = (parts[0], parts[1], parts[2], parts[3]);
    let hex_ok = |value: &str, len: usize| {
        value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    if hex_ok(digest, 32) && id.bytes().all(|byte| byte.is_ascii_digit()) && hex_ok(tail, 8) {
        (head.trim().to_string(), true)
    } else {
        (stem.to_string(), false)
    }
}

/// UTF-8(BOM) → GB18030 兜底解码（原版 `_decode_text`）。
///
/// 酷我共享内存与酷狗旧版歌词都会混用本地编码；GB18030 走系统代码页，
/// 失败时退回 UTF-8 lossy，绝不 panic。
pub fn decode_text(raw: &[u8]) -> String {
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(text) = crate::win32::decode_gb18030(raw) {
            return text;
        }
    }
    String::from_utf8_lossy(raw).into_owned()
}

/// 去掉 UTF-16 BOM 后解码；用于 `\xff\xfe` 开头的字段。
pub fn decode_utf16(raw: &[u8]) -> Option<String> {
    if raw.len() < 2 || raw.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if units.first() == Some(&0xFEFF) {
        return Some(String::from_utf16_lossy(&units[1..]));
    }
    Some(String::from_utf16_lossy(&units))
}

/// zlib 解压（KRC / QRC / 汽水歌词缓存共用），上限 16 MiB，防止压缩炸弹。
pub const MAX_INFLATE_BYTES: u64 = 16 * 1024 * 1024;

/// 解压 zlib 数据；任何损坏都返回 `Err`，不 panic。
pub fn inflate_zlib(raw: &[u8]) -> std::io::Result<Vec<u8>> {
    use std::io::Read;

    let decoder = flate2::read::ZlibDecoder::new(raw);
    let mut limited = decoder.take(MAX_INFLATE_BYTES);
    let mut output = Vec::new();
    limited.read_to_end(&mut output)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_is_zero_padded_and_clamped() {
        assert_eq!(timestamp(0), "[00:00.000]");
        assert_eq!(timestamp(61_234), "[01:01.234]");
        assert_eq!(timestamp(-5), "[00:00.000]");
        assert_eq!(timestamp(3_600_000), "[60:00.000]");
    }

    #[test]
    fn clock_accepts_two_or_three_parts_only() {
        assert_eq!(parse_clock_ms("03:21"), Some(201_000));
        assert_eq!(parse_clock_ms("1:02:03"), Some(3_723_000));
        assert_eq!(parse_clock_ms(" 12:34 "), Some(754_000));
        assert_eq!(parse_clock_ms("3:2"), None);
        assert_eq!(parse_clock_ms("12:345"), None);
        assert_eq!(parse_clock_ms("ab:cd"), None);
        assert_eq!(parse_clock_ms(""), None);
    }

    #[test]
    fn artist_title_splits_on_the_last_separator() {
        assert_eq!(
            split_artist_title("某人 - 歌名 - 副标题"),
            ("某人 - 歌名".to_string(), "副标题".to_string())
        );
        assert_eq!(
            split_artist_title("只有歌名"),
            (String::new(), "只有歌名".to_string())
        );
    }

    #[test]
    fn identity_normalization_drops_separators_and_case() {
        assert_eq!(normalize_identity("A - B_C"), "abc");
        assert_eq!(identity_key(" A B "), "ab");
        assert_eq!(identity_key("a b"), identity_key("ab"));
        assert_ne!(identity_key("ab"), identity_key("a.b"));
    }

    #[test]
    fn version_suffix_only_matches_known_suffixes() {
        assert_eq!(
            split_version_suffix("歌名 (男声版)"),
            ("歌名", Some("男声版"))
        );
        assert_eq!(split_version_suffix("歌名（Live）"), ("歌名", Some("Live")));
        assert_eq!(split_version_suffix("歌名 (翻唱)"), ("歌名", Some("翻唱")));
        assert_eq!(
            split_version_suffix("歌名 (某人的名字)"),
            ("歌名 (某人的名字)", None)
        );
        assert_eq!(split_version_suffix("歌名"), ("歌名", None));
    }

    #[test]
    fn structured_krc_stem_requires_full_pattern() {
        let name = "某人 - 歌名-0123456789abcdef0123456789abcdef-1234567-89abcdef";
        assert_eq!(structured_krc_stem(name), ("某人 - 歌名".to_string(), true));
        assert_eq!(
            structured_krc_stem("普通歌名"),
            ("普通歌名".to_string(), false)
        );
        assert_eq!(
            structured_krc_stem("某人 - 歌名-xyz-1-2"),
            ("某人 - 歌名-xyz-1-2".to_string(), false)
        );
    }

    #[test]
    fn decode_text_prefers_utf8_then_lossy() {
        assert_eq!(decode_text("歌名".as_bytes()), "歌名");
        assert_eq!(decode_text(b"\xEF\xBB\xBFabc"), "abc");
        // 非法 UTF-8 不得 panic；在没有 GB18030 的平台上会得到替换字符。
        assert!(!decode_text(&[0xff, 0xfe, 0x41]).is_empty());
    }

    #[test]
    fn utf16_decoding_strips_bom() {
        let mut raw = vec![0xFF, 0xFE];
        for unit in "歌".encode_utf16() {
            raw.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_utf16(&raw).as_deref(), Some("歌"));
        assert_eq!(decode_utf16(&[0x41]), None);
    }
}
