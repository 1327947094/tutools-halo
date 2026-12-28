//! 歌词文本字节解码（对照 src_py/lyrics__lrc.py:45-53 与 reports/spec_lyrics_ui.md §1.5）。
//!
//! 判定顺序固定为 UTF-8（含 BOM）→ GB18030 → 有损 UTF-8，与原版
//! `('utf-8-sig', 'utf-8', 'gb18030')` 前缀一致。原版后面的 `utf-16` 分支留在
//! [`crate::lyrics::lrc::decode_with_fallback`]：它需要一个「可打印字符占比」判据，
//! 不适合塞进这里。
//!
//! GB18030 走 Win32 `MultiByteToWideChar(CP_54936)`：encoding_rs 不在离线缓存内，
//! 而 GB18030 的四字节区（`[0x81-0xFE][0x30-0x39][0x81-0xFE][0x30-0x39]`）
//! 无法用一张内置小表覆盖。非 Windows 目标没有系统码页，[`decode_gb18030`]
//! 直接返回 `None`，由调用方回退到有损解码，保证 Linux CI 可编译可测。

/// UTF-8 BOM 字节序列。
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Win32 代码页：GB18030（GBK 936 的严格超集，GBK 文件无需单独分支）。
#[cfg(windows)]
const CP_GB18030: u32 = 54936;

/// 实际使用的编码名：UTF-8 无 BOM。
pub const ENCODING_UTF8: &str = "utf-8";
/// 实际使用的编码名：UTF-8 带 BOM（已剥离）。
pub const ENCODING_UTF8_SIG: &str = "utf-8-sig";
/// 实际使用的编码名：GB18030（含 GBK / GB2312 字节）。
pub const ENCODING_GB18030: &str = "gb18030";
/// 实际使用的编码名：两种解码都失败后的有损 UTF-8。
pub const ENCODING_LOSSY: &str = "utf-8(replace)";

/// 把任意歌词文件字节解码为字符串。
///
/// 语义等价于 `decode_utf8_or_gb18030(bytes).1`，只是丢弃编码名。
/// 绝不 panic：非法字节最终由 `String::from_utf8_lossy` 兜底。
pub fn decode_text(bytes: &[u8]) -> String {
    decode_utf8_or_gb18030(bytes).1
}

/// 解码并返回实际采用的编码名与文本（语义对照原版 `read_lrc` 的编码探测）。
///
/// - UTF-8 BOM 只剥离一次，返回的文本不含 `U+FEFF`；
/// - UTF-8 校验失败才尝试 GB18030；
/// - GB18030 也失败（或目标平台不是 Windows）时回退 `from_utf8_lossy`。
///
/// 注意：GBK 字节里有一部分组合本身也是合法 UTF-8（例如「女鞋」的
/// `C5 AE D0 AC` 会被 UTF-8 读成 `ŮЬ`）。原版 Python 的
/// `utf-8` → `gb18030` 顺序同样如此，这里保持一致；确定是 GB18030 的调用方
/// 可以直接用 [`decode_gb18030`]。
pub fn decode_utf8_or_gb18030(bytes: &[u8]) -> (&'static str, String) {
    let has_bom = bytes.starts_with(&UTF8_BOM);
    let body = if has_bom {
        &bytes[UTF8_BOM.len()..]
    } else {
        bytes
    };
    if let Ok(text) = std::str::from_utf8(body) {
        // 兼容「BOM + 双重 BOM」的文件：原版 utf-8-sig 只去一层，这里把首字符的
        // U+FEFF 也去掉，避免歌词第一行带不可见字符。
        let text = text.trim_start_matches('\u{FEFF}');
        let encoding = if has_bom {
            ENCODING_UTF8_SIG
        } else {
            ENCODING_UTF8
        };
        return (encoding, text.to_string());
    }
    if let Some(text) = decode_gb18030(body) {
        return (ENCODING_GB18030, text);
    }
    (ENCODING_LOSSY, String::from_utf8_lossy(body).into_owned())
}

/// 用 GB18030 严格解码；非法字节序列返回 `None`（不插入替换字符）。
///
/// Windows 上等价 Python `bytes.decode("gb18030")`：`MultiByteToWideChar` 带
/// `MB_ERR_INVALID_CHARS`，遇到非法序列返回 0 而不是替换字符。
#[cfg(windows)]
pub fn decode_gb18030(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    win32::decode(CP_GB18030, bytes)
}

/// 非 Windows 目标没有系统码页，无法严格解码 GB18030；返回 `None`
/// 让调用方回退到有损解码（Linux CI 只验证 UTF-8 路径）。
#[cfg(not(windows))]
pub fn decode_gb18030(_bytes: &[u8]) -> Option<String> {
    None
}

#[cfg(windows)]
mod win32 {
    use windows::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS};

    /// 按 `code_page` 严格解码，返回 UTF-16 转成的 String。
    pub fn decode(code_page: u32, bytes: &[u8]) -> Option<String> {
        if bytes.len() > i32::MAX as usize {
            return None;
        }
        // SAFETY: 只读入参 bytes 的指针与长度由切片保证有效；None 出参表示
        // 只查询所需码元数，不写内存。
        let needed = unsafe { MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, bytes, None) };
        if needed <= 0 {
            // MB_ERR_INVALID_CHARS 下返回 0 = 存在非法字节序列；也覆盖了
            // 码页不支持时返回的 0（调用方随后回退）。
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        // SAFETY: wide 的长度正好是上一步查询到的码元数，出参缓冲区有效。
        let written =
            unsafe { MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) };
        if written != needed {
            return None;
        }
        // 合法不算失败：GB18030 四字节区存在未分配码位，Windows 会给出孤立代理项，
        // 这里用 lossy 兜底而不是丢弃整段文本。
        Some(String::from_utf16_lossy(&wide))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hello 中文` 的 UTF-8 字节。
    const UTF8_TEXT: &[u8] = b"hello \xe4\xb8\xad\xe6\x96\x87";
    /// 同上，带 UTF-8 BOM。
    const UTF8_BOM_TEXT: &[u8] = b"\xef\xbb\xbfhello \xe4\xb8\xad\xe6\x96\x87";
    /// 「女鞋」的 GBK 字节（同时也是合法 UTF-8，见 decode_utf8_or_gb18030 的说明）。
    const GBK_NVXIE: [u8; 4] = [0xC5, 0xAE, 0xD0, 0xAC];
    /// 「中文歌词」的 GBK 字节（不是合法 UTF-8，能走到 GB18030 分支）。
    /// 只被 Windows 上的 GB18030 用例使用，非 Windows 下门控掉免得报未用警告。
    #[cfg(windows)]
    const GBK_ZHONGWEN_GECI: [u8; 8] = [0xD6, 0xD0, 0xCE, 0xC4, 0xB8, 0xE8, 0xB4, 0xCA];
    /// U+20000（𠀀）的 GB18030 四字节编码（同上，仅 Windows 用例使用）。
    #[cfg(windows)]
    const GB18030_FOUR_BYTE: [u8; 4] = [0x95, 0x32, 0x82, 0x36];

    #[test]
    fn decodes_utf8_without_bom() {
        assert_eq!(decode_text(UTF8_TEXT), "hello 中文");
        assert_eq!(decode_utf8_or_gb18030(UTF8_TEXT).0, ENCODING_UTF8);
    }

    #[test]
    fn decodes_utf8_with_bom_and_strips_it() {
        let (encoding, text) = decode_utf8_or_gb18030(UTF8_BOM_TEXT);
        assert_eq!(encoding, ENCODING_UTF8_SIG);
        assert_eq!(text, "hello 中文");
        assert!(!text.starts_with('\u{FEFF}'));
        // 双重 BOM 也不该在正文里留下 U+FEFF。
        let doubled = b"\xef\xbb\xbf\xef\xbb\xbfhello";
        assert_eq!(decode_text(doubled), "hello");
    }

    #[test]
    fn decodes_empty_input() {
        assert_eq!(decode_text(b""), "");
        assert_eq!(decode_utf8_or_gb18030(b"").0, ENCODING_UTF8);
    }

    #[cfg(windows)]
    #[test]
    fn decodes_gbk_nvxie_bytes_with_gb18030_codec() {
        // 直接调用严格 GB18030 解码，绕开「UTF-8 优先」的歧义。
        assert_eq!(decode_gb18030(&GBK_NVXIE).as_deref(), Some("女鞋"));
    }

    #[cfg(windows)]
    #[test]
    fn decodes_gbk_text_through_utf8_fallback() {
        let (encoding, text) = decode_utf8_or_gb18030(&GBK_ZHONGWEN_GECI);
        assert_eq!(encoding, ENCODING_GB18030);
        assert_eq!(text, "中文歌词");
    }

    #[cfg(windows)]
    #[test]
    fn decodes_gb18030_four_byte_character() {
        // U+20000 超出 BMP，只有 GB18030 四字节区能表示。
        assert_eq!(
            decode_gb18030(&GB18030_FOUR_BYTE).as_deref(),
            Some("\u{20000}")
        );
    }

    #[cfg(windows)]
    #[test]
    fn rejects_invalid_gb18030_bytes_without_panicking() {
        // 0xFF 不是任何多字节序列的首字节；严格解码必须返回 None。
        assert_eq!(decode_gb18030(&[0xFF, 0xFF, 0xFF]), None);
        // 端到端仍要有字符串返回，且走有损分支。
        let (encoding, text) = decode_utf8_or_gb18030(&[0xFF, 0xFF, 0xFE]);
        assert_eq!(encoding, ENCODING_LOSSY);
        assert!(!text.is_empty());
    }

    #[test]
    fn utf8_first_keeps_ambiguous_gbk_bytes_as_utf8() {
        // 「女鞋」的 GBK 字节 C5 AE D0 AC 也是合法 UTF-8（ŮЬ）。原版 Python
        // 的编码顺序同样是 utf-8 在 gb18030 之前，因此这里保留该行为；
        // 调用方若确定字节是 GB18030，应直接用 decode_gb18030。
        assert_eq!(decode_text(&GBK_NVXIE), "ŮЬ");
    }

    #[test]
    fn decode_text_matches_encoding_tuple() {
        let (_, text) = decode_utf8_or_gb18030(UTF8_TEXT);
        assert_eq!(decode_text(UTF8_TEXT), text);
    }
}
