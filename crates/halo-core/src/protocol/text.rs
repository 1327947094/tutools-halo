//! 文本三通道：原生自定义文字（source-0）、音乐歌词 lane（source-0E）、布局/颜色选择。
//! 全部对照 src_py/device__protocol.py 与 reports/spec_device_assets.md §2。

use crate::error::{HaloError, HaloResult};
use crate::protocol::codec::build_frame;
use crate::protocol::constants::*;

/// 按 UTF-8 字符边界截断，并剔除 NUL。
pub fn truncate_utf8(text: &str, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for ch in text.replace('\u{0}', "").chars() {
        let mut buf = [0u8; 4];
        let chunk = ch.encode_utf8(&mut buf);
        if out.len() + chunk.len() > max_bytes {
            break;
        }
        out.extend_from_slice(chunk.as_bytes());
    }
    out
}

/// 原生自定义文字通道的字符上限：滚动 32，静态 16（计划 §2.5）。
pub fn custom_text_character_limit(layout: TextLayout) -> usize {
    if layout.is_scroll() {
        A106_SCROLL_TEXT_MAX_CHARACTERS
    } else {
        A106_STATIC_TEXT_MAX_CHARACTERS
    }
}

/// E8 音乐歌词文本报告：payload = source_id(0x0E), byte_len, text。
pub fn build_lyric_text_report(text: &str) -> HaloResult<[u8; REPORT_SIZE]> {
    let bytes = truncate_utf8(text, LYRIC_TEXT_PACKET_BYTES);
    let mut payload = Vec::with_capacity(2 + bytes.len());
    payload.push(LYRIC_TEXT_SOURCE);
    payload.push(bytes.len() as u8);
    payload.extend_from_slice(&bytes);
    build_frame(DeviceProtocol::Ec, Command::TextSet, &payload)
}

/// 一条完整歌词拆成多条 source-0E 包，每包 55 字节，包内不带序号。
///
/// 总长按 UTF-8 字符边界截断到 255 字节（计划 §2.4）。
pub fn build_lyric_text_reports(
    text: &str,
    _center_a106: bool,
) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    let bytes = truncate_utf8(text, LYRIC_TEXT_MAX_UTF8_BYTES);
    let total_len = bytes.len() as u8;
    if bytes.is_empty() {
        return Ok(vec![build_lyric_text_report("")?]);
    }
    let mut reports = Vec::new();
    for chunk in bytes.chunks(LYRIC_TEXT_PACKET_BYTES) {
        let mut payload = Vec::with_capacity(2 + chunk.len());
        payload.push(LYRIC_TEXT_SOURCE);
        payload.push(total_len);
        payload.extend_from_slice(chunk);
        reports.push(build_frame(DeviceProtocol::Ec, Command::TextSet, &payload)?);
    }
    Ok(reports)
}

/// 自定义文字快照查询（CM_E7，source-0）。
pub fn build_custom_text_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(
        DeviceProtocol::Ec,
        Command::TextQuery,
        &[A106_CUSTOM_TEXT_SOURCE],
    )
}

/// 一条 CM_E7 回包：source, max_chars, package_max, total_len, data...
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomTextChunk {
    pub max_characters: u8,
    pub package_max_length: u8,
    pub total_length: u8,
    pub data: Vec<u8>,
}

pub fn parse_custom_text_chunk(payload: &[u8]) -> HaloResult<CustomTextChunk> {
    if payload.len() < 4 {
        return Err(HaloError::protocol("custom-text response is incomplete"));
    }
    if payload[0] != A106_CUSTOM_TEXT_SOURCE {
        return Err(HaloError::protocol(format!(
            "unexpected custom-text source: {}",
            payload[0]
        )));
    }
    let max_characters = payload[1];
    let package_max_length = payload[2];
    let total_length = payload[3];
    let data = &payload[4..];
    if max_characters == 0 {
        return Err(HaloError::protocol(
            "custom-text response has an invalid character limit",
        ));
    }
    if package_max_length == 0 || package_max_length as usize > REPORT_SIZE - 9 {
        return Err(HaloError::protocol(
            "custom-text response has an invalid package limit",
        ));
    }
    if data.len() > package_max_length as usize {
        return Err(HaloError::protocol(
            "custom-text response chunk exceeds its package limit",
        ));
    }
    if data.len() > total_length as usize {
        return Err(HaloError::protocol(
            "custom-text response exceeds its declared total length",
        ));
    }
    Ok(CustomTextChunk {
        max_characters,
        package_max_length,
        total_length,
        data: data.to_vec(),
    })
}

/// 把用户文字按「全角列 + 3 字节上限」截断（原版 _custom_text_bytes）。
pub fn custom_text_bytes(text: &str, max_characters: usize) -> HaloResult<Vec<u8>> {
    if !(1..=255).contains(&max_characters) {
        return Err(HaloError::protocol(
            "custom-text character limit must be between 1 and 255",
        ));
    }
    let clean: String = text
        .chars()
        .filter(|c| !matches!(c, '\n' | '\t' | '\u{0}'))
        .collect();
    let clean = clean.trim();
    let column_limit = max_characters * 2;
    let byte_limit = std::cmp::min(255, max_characters * 3);
    let mut encoded = Vec::new();
    let mut used_columns = 0usize;
    for ch in clean.chars() {
        let character_columns = if ch.is_ascii() { 1 } else { 2 };
        let mut buf = [0u8; 4];
        let value = ch.encode_utf8(&mut buf).as_bytes();
        if used_columns + character_columns > column_limit
            || encoded.len() + value.len() > byte_limit
        {
            break;
        }
        used_columns += character_columns;
        encoded.extend_from_slice(value);
    }
    Ok(encoded)
}

/// 用已快照的原始字节构造 source-0 的 E8 包（回退到设备原有文字时用）。
///
/// 空值刻意发出 [00, 00]，设备会 ACK 并在下次 E7 查询时报零长度缓冲。
pub fn build_custom_text_reports_from_bytes(
    text_bytes: &[u8],
    package_max_length: u8,
) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    if text_bytes.is_empty() {
        return Ok(vec![build_frame(
            DeviceProtocol::Ec,
            Command::TextSet,
            &[A106_CUSTOM_TEXT_SOURCE, 0],
        )?]);
    }
    let package = if package_max_length == 0 {
        A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH
    } else {
        package_max_length
    };
    let chunk_size = package as usize;
    let mut reports = Vec::new();
    for chunk in text_bytes.chunks(chunk_size.max(1)) {
        let mut payload = Vec::with_capacity(2 + chunk.len());
        payload.push(A106_CUSTOM_TEXT_SOURCE);
        payload.push(chunk.len() as u8);
        payload.extend_from_slice(chunk);
        reports.push(build_frame(DeviceProtocol::Ec, Command::TextSet, &payload)?);
    }
    Ok(reports)
}

/// 用户级入口：按布局与字符上限构造 source-0 E8 包。
pub fn build_custom_text_reports(
    text: &str,
    max_characters: usize,
    package_max_length: u8,
) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    let bytes = custom_text_bytes(text, max_characters)?;
    build_custom_text_reports_from_bytes(&bytes, package_max_length)
}

fn lyric_rgb(color: TextColor) -> (u8, u8, u8) {
    color.rgb()
}

fn lyric_mode_group(mode_group: u8) -> HaloResult<u8> {
    if mode_group > 2 {
        return Err(HaloError::protocol(format!(
            "unknown screen mode group: {mode_group}"
        )));
    }
    Ok(mode_group)
}

/// 原生滚动模式：CM_EF 组 01 R G B group 02 01 direction FF。
pub fn build_custom_scroll_report(
    layout: TextLayout,
    color: TextColor,
    mode_group: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    let direction = match layout {
        TextLayout::ScrollRightToLeft => 1u8,
        TextLayout::ScrollLeftToRight => 0u8,
        _ => {
            return Err(HaloError::protocol(
                "native custom-text mode requires a scroll layout",
            ))
        }
    };
    let (red, green, blue) = lyric_rgb(color);
    let group = lyric_mode_group(mode_group)?;
    let payload = [1, red, green, blue, group, 2, 1, direction, 255];
    build_frame(DeviceProtocol::Ec, Command::ScreenSet, &payload)
}

/// 父选项：先选静态(0)或马灯(1)父模式。
pub fn build_custom_text_effect_report(
    layout: TextLayout,
    color: TextColor,
    mode_group: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    let effect = if layout.is_scroll() { 1u8 } else { 0u8 };
    let (red, green, blue) = lyric_rgb(color);
    let group = lyric_mode_group(mode_group)?;
    let payload = [2, red, green, blue, group, 2, effect, 255, 255];
    build_frame(DeviceProtocol::Ec, Command::ScreenSet, &payload)
}

/// 原生静态模式：CM_EF 组 01 R G B group 02 00 alignment FF。
pub fn build_custom_static_report(
    layout: TextLayout,
    color: TextColor,
    mode_group: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    let alignment = match layout {
        TextLayout::Left => 0u8,
        TextLayout::Center => 1u8,
        TextLayout::Right => 2u8,
        TextLayout::Stretch => 3u8,
        _ => {
            return Err(HaloError::protocol(
                "native custom-text static mode requires a static layout",
            ))
        }
    };
    let (red, green, blue) = lyric_rgb(color);
    let group = lyric_mode_group(mode_group)?;
    let payload = [1, red, green, blue, group, 2, 0, alignment, 255];
    build_frame(DeviceProtocol::Ec, Command::ScreenSet, &payload)
}

/// 布局 -> 歌词动画选项（原版 _LYRIC_ANIMATION_OPTIONS）。
pub fn lyric_animation_option(layout: TextLayout) -> u8 {
    match layout {
        TextLayout::ScrollRightToLeft => 4,
        TextLayout::ScrollLeftToRight => 2,
        TextLayout::Stretch => 0,
        TextLayout::Right => 4,
        TextLayout::Center => 1,
        TextLayout::Left => 2,
        TextLayout::VerticalSwitch => 0,
    }
}

/// 动态歌词开关：CM_EF 组 02 R G B group 00 switch FF FF。
pub fn build_lyric_enable_report(
    color: TextColor,
    mode_group: u8,
    enabled: bool,
) -> HaloResult<[u8; REPORT_SIZE]> {
    let (red, green, blue) = lyric_rgb(color);
    let group = lyric_mode_group(mode_group)?;
    let payload = [
        2,
        red,
        green,
        blue,
        group,
        0,
        if enabled { 1 } else { 0 },
        255,
        255,
    ];
    build_frame(DeviceProtocol::Ec, Command::ScreenSet, &payload)
}

/// 动态歌词动画选择：CM_EF 组 01 R G B group 00 01 00 option。
pub fn build_lyric_animation_report(
    option: u8,
    color: TextColor,
    mode_group: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    if option > 4 {
        return Err(HaloError::protocol(format!(
            "unknown lyric animation option: {option}"
        )));
    }
    let (red, green, blue) = lyric_rgb(color);
    let group = lyric_mode_group(mode_group)?;
    let payload = [1, red, green, blue, group, 0, 1, 0, option];
    build_frame(DeviceProtocol::Ec, Command::ScreenSet, &payload)
}

/// 兼容包装：按布局选动画（原版 build_layout_report）。
pub fn build_layout_report(
    layout: TextLayout,
    color: TextColor,
    mode_group: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    build_lyric_animation_report(lyric_animation_option(layout), color, mode_group)
}

/// 布局解析与校验，对应原版 resolve_lyric_layout：
/// 布局只由用户选择决定，stable_columns 仅做合法性校验后丢弃。
pub fn resolve_lyric_layout(requested: &str, stable_columns: i64) -> HaloResult<TextLayout> {
    if max_zero(stable_columns) < 0 {
        return Err(HaloError::protocol(format!(
            "invalid stable lyric width: {stable_columns}"
        )));
    }
    TextLayout::parse(requested)
        .ok_or_else(|| HaloError::protocol(format!("unknown text layout: {requested}")))
}

fn max_zero(value: i64) -> i64 {
    if value < 0 {
        -1
    } else {
        value
    }
}
