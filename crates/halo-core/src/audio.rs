//! 音频状态（音量 / 音效模式 / 固件）解析与确认式写入（计划 §1.2、M2 验收）。
//!
//! 逐条对齐 `device__manager.dis.txt` 2053-2090 与 2037-2062：
//! - `query_volume`：取 payload **最后一个**字节，必须 0..=16，否则报「音响返回了无效音量状态」。
//! - `query_sound_mode`：空 payload 报「音响返回了空音效状态」，未知值报「音响返回了未知音效模式：{n}」。
//! - `query_firmware_version`：payload 必须**恰好 3 字节**，按 `.` 拼成 `主.次.修订`。
//!
//! 这里只做纯解析；真正发帧在 `halo-device`。

use crate::error::{HaloError, HaloResult};
use crate::protocol::constants::{SoundMode, VOLUME_MAX};

/// 一次音频查询的结果（原版 `AudioState`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioState {
    pub volume: u8,
    pub sound_mode: SoundMode,
}

/// 原版 `query_volume` 的校验：payload 非空且末字节 ∈ 0..=16。
///
/// 注意取的是**末字节**不是首字节 —— 设备可能前置回显字段。
pub fn parse_volume(payload: &[u8]) -> HaloResult<u8> {
    match payload.last() {
        Some(level) if *level <= VOLUME_MAX => Ok(*level),
        _ => Err(HaloError::transport("音响返回了无效音量状态")),
    }
}

/// 原版 `query_sound_mode` 的校验。
pub fn parse_sound_mode(payload: &[u8]) -> HaloResult<SoundMode> {
    let first = *payload
        .first()
        .ok_or_else(|| HaloError::transport("音响返回了空音效状态"))?;
    SoundMode::from_byte(first)
        .ok_or_else(|| HaloError::transport(format!("音响返回了未知音效模式：{first}")))
}

/// 原版 `query_firmware_version`：payload 必须恰好 3 字节，输出 `a.b.c`。
pub fn parse_firmware_version(payload: &[u8]) -> HaloResult<String> {
    if payload.len() != 3 {
        return Err(HaloError::transport("音响返回了无效固件版本"));
    }
    Ok(payload
        .iter()
        .map(|component| component.to_string())
        .collect::<Vec<_>>()
        .join("."))
}

/// 音量写入前的范围校验（原版 `set_volume` 直接交给 `build_volume_report` 拒绝）。
pub fn validate_volume(level: u8) -> HaloResult<u8> {
    if level > VOLUME_MAX {
        return Err(HaloError::protocol("volume level must be between 0 and 16"));
    }
    Ok(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_uses_last_byte_not_first() {
        assert_eq!(parse_volume(&[0xAA, 0x08]).unwrap(), 8);
        assert_eq!(parse_volume(&[0x08]).unwrap(), 8);
    }

    #[test]
    fn volume_rejects_out_of_range_and_empty() {
        assert_eq!(
            parse_volume(&[17]).unwrap_err(),
            HaloError::transport("音响返回了无效音量状态")
        );
        assert_eq!(
            parse_volume(&[]).unwrap_err(),
            HaloError::transport("音响返回了无效音量状态")
        );
        // 边界值 0 与 16 必须接受。
        assert_eq!(parse_volume(&[0]).unwrap(), 0);
        assert_eq!(parse_volume(&[16]).unwrap(), 16);
    }

    #[test]
    fn sound_mode_messages_match_original() {
        assert_eq!(parse_sound_mode(&[0]).unwrap(), SoundMode::Music);
        assert_eq!(parse_sound_mode(&[2]).unwrap(), SoundMode::Movie);
        assert_eq!(
            parse_sound_mode(&[]).unwrap_err(),
            HaloError::transport("音响返回了空音效状态")
        );
        assert_eq!(
            parse_sound_mode(&[7]).unwrap_err(),
            HaloError::transport("音响返回了未知音效模式：7")
        );
    }

    #[test]
    fn firmware_requires_exactly_three_components() {
        assert_eq!(parse_firmware_version(&[6, 0, 3]).unwrap(), "6.0.3");
        assert_eq!(
            parse_firmware_version(&[6, 0]).unwrap_err(),
            HaloError::transport("音响返回了无效固件版本")
        );
        assert_eq!(
            parse_firmware_version(&[6, 0, 3, 1]).unwrap_err(),
            HaloError::transport("音响返回了无效固件版本")
        );
    }

    #[test]
    fn validate_volume_accepts_boundaries() {
        assert!(validate_volume(0).is_ok());
        assert!(validate_volume(16).is_ok());
        assert!(validate_volume(17).is_err());
    }
}
