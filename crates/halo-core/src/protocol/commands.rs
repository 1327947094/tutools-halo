//! 全部命令构造器与状态解析（计划 §1.3，逐条对照 src_py/device__protocol.py）。

use crate::error::{HaloError, HaloResult};
use crate::protocol::codec::{build_frame, ParsedFrame};
use crate::protocol::constants::*;

fn protocol_ec() -> DeviceProtocol {
    DeviceProtocol::Ec
}

/// 音量设置：payload 只有一个电平字节。
pub fn build_volume_report(level: u8) -> HaloResult<[u8; REPORT_SIZE]> {
    if level > VOLUME_MAX {
        return Err(HaloError::protocol("volume level must be between 0 and 16"));
    }
    build_frame(protocol_ec(), Command::Volume, &[level])
}

pub fn build_volume_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::VolumeQuery, &[])
}

pub fn build_sound_mode_report(mode: SoundMode) -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::SoundModeSet, &[mode.value()])
}

pub fn build_sound_mode_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::SoundModeQuery, &[])
}

pub fn build_firmware_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::FirmwareQuery, &[])
}

/// 一条灯光效果组（CM_6A 回包里的 6 字节单元）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightingEffectState {
    pub effect: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub brightness: u8,
    pub speed: u8,
}

/// 灯光整体状态：array 与当前效果 + 各效果组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightingState {
    pub array_index: u8,
    pub current_effect: u8,
    pub effects: Vec<LightingEffectState>,
}

impl LightingState {
    /// 当前效果对应的组；找不到时返回 None（原版 state.effect() 语义）。
    pub fn current(&self) -> Option<&LightingEffectState> {
        self.effects
            .iter()
            .find(|e| e.effect == self.current_effect)
    }
}

pub fn build_lighting_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::LightingQuery, &[])
}

/// 解析 [array,current] + N * [index,R,G,B,brightness,speed]。
pub fn parse_lighting_state(payload: &[u8]) -> HaloResult<LightingState> {
    if payload.len() < 2 {
        return Err(HaloError::protocol(
            "lighting response is missing array/current fields",
        ));
    }
    if (payload.len() - 2) % 6 != 0 {
        return Err(HaloError::protocol(
            "lighting response contains a partial effect group",
        ));
    }
    let array_index = payload[0];
    let current_effect = payload[1];
    if lighting_brightness_values(array_index).is_none() {
        return Err(HaloError::protocol(format!(
            "unknown lighting array {array_index}"
        )));
    }
    let mut effects = Vec::new();
    let mut offset = 2;
    while offset < payload.len() {
        let group = &payload[offset..offset + 6];
        if effects
            .iter()
            .any(|e: &LightingEffectState| e.effect == group[0])
        {
            return Err(HaloError::protocol(format!(
                "lighting response repeats effect {}",
                group[0]
            )));
        }
        effects.push(LightingEffectState {
            effect: group[0],
            red: group[1],
            green: group[2],
            blue: group[3],
            brightness: group[4],
            speed: group[5],
        });
        offset += 6;
    }
    Ok(LightingState {
        array_index,
        current_effect,
        effects,
    })
}

/// 写一条完整的 EA_13 效果组（原版 build_lighting_effect_report）。
pub fn build_lighting_effect_report(
    effect: &LightingEffectState,
    array_index: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    if lighting_brightness_values(array_index).is_none() {
        return Err(HaloError::protocol(format!(
            "unknown lighting array {array_index}"
        )));
    }
    if !(1..=6).contains(&effect.effect) {
        return Err(HaloError::protocol(
            "Halo PixelBar lighting effect must be between 1 and 6",
        ));
    }
    let payload = [
        array_index,
        effect.effect,
        effect.red,
        effect.green,
        effect.blue,
        effect.brightness,
        effect.speed,
    ];
    build_frame(protocol_ec(), Command::Lighting, &payload)
}

/// 用户级灯光设置：effect 1..=6、brightness 为 1 基档位索引、speed 1..=10。
pub fn build_lighting_report(
    effect: u8,
    red: u8,
    green: u8,
    blue: u8,
    brightness_index: u8,
    speed: u8,
    array_index: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    if !(1..=6).contains(&effect) {
        return Err(HaloError::protocol(
            "Halo PixelBar lighting effect must be between 1 and 6",
        ));
    }
    let values = lighting_brightness_values(array_index)
        .ok_or_else(|| HaloError::protocol(format!("unknown lighting array {array_index}")))?;
    if brightness_index < 1 || brightness_index as usize > values.len() {
        return Err(HaloError::protocol(format!(
            "lighting brightness must be between 1 and {}",
            values.len()
        )));
    }
    if !(1..=LIGHTING_SPEED_MAX).contains(&speed) {
        return Err(HaloError::protocol(
            "lighting speed must be between 1 and 10",
        ));
    }
    let state = LightingEffectState {
        effect,
        red,
        green,
        blue,
        brightness: values[brightness_index as usize - 1],
        speed,
    };
    build_lighting_effect_report(&state, array_index)
}

/// 灯光开关：effect 7，开关状态放在 blue 字段，亮度/速度为哨兵值。
pub fn build_lighting_switch_report(
    enabled: bool,
    array_index: u8,
) -> HaloResult<[u8; REPORT_SIZE]> {
    if lighting_brightness_values(array_index).is_none() {
        return Err(HaloError::protocol(format!(
            "unknown lighting array {array_index}"
        )));
    }
    let payload = [array_index, 7, 0, 0, if enabled { 1 } else { 0 }, 255, 255];
    build_frame(protocol_ec(), Command::Lighting, &payload)
}

/// 灯光复位到某个效果的出厂值。
pub fn build_lighting_reset_report(effect: u8, array_index: u8) -> HaloResult<[u8; REPORT_SIZE]> {
    if lighting_brightness_values(array_index).is_none() {
        return Err(HaloError::protocol(format!(
            "unknown lighting array {array_index}"
        )));
    }
    if !(1..=6).contains(&effect) {
        return Err(HaloError::protocol(
            "Halo PixelBar lighting effect must be between 1 and 6",
        ));
    }
    build_frame(
        protocol_ec(),
        Command::LightingReset,
        &[array_index, effect],
    )
}

fn validate_rgb(_red: u8, _green: u8, _blue: u8) -> HaloResult<()> {
    // u8 天然落在 0..=255，保留函数以对齐原版调用点与错误文案。
    Ok(())
}

/// 像素色：CM_EF 组 3。
pub fn build_pixel_color_report(red: u8, green: u8, blue: u8) -> HaloResult<[u8; REPORT_SIZE]> {
    validate_rgb(red, green, blue)?;
    build_frame(protocol_ec(), Command::ScreenSet, &[3, red, green, blue])
}

/// 屏幕状态查询（TempoHub CM_EE）。
pub fn build_screen_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol_ec(), Command::ScreenQuery, &[])
}

/// 已校验的场景选择（类别 0..=8，场景 0..=254，FF 保留）。
fn validate_scene_selection(preset: UiPreset, scene: u8) -> HaloResult<UiPreset> {
    if scene == 255 {
        return Err(HaloError::protocol(
            "scene ID must be between 0 and 254; FF is reserved",
        ));
    }
    Ok(preset)
}

/// 时钟预设的默认屏幕颜色，设备未提供有效颜色时也用于亮屏。
pub const DEFAULT_SCREEN_RGB: [u8; 3] = [240, 180, 200];

/// 官方场景选择器（CM_EF 组 1-category-scene-255）。
pub fn build_preset_report(preset: UiPreset, scene: u8) -> HaloResult<[u8; REPORT_SIZE]> {
    let category = validate_scene_selection(preset, scene)?;
    let [red, green, blue] = DEFAULT_SCREEN_RGB;
    let payload = [1, red, green, blue, 0, 1, category as u8, scene, 255];
    build_frame(protocol_ec(), Command::ScreenSet, &payload)
}

/// 一组可重放的屏幕设置（9 字节，首字节恒为 1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenState {
    pub settings: Vec<[u8; 9]>,
}

/// 解析 CM_EE 回包。
///
/// 已确证形态：12 字节官方布局 [action, RGB, group, mode, option0..option5]，
/// 首字节为 0。兼容形态：若干条已归一化的 9 字节写组，首字节为 1。
pub fn parse_screen_state(payload: &[u8]) -> HaloResult<ScreenState> {
    if payload.len() == 12 && payload[0] == 0 {
        let mode_group = payload[4];
        let mode = payload[5];
        let category = payload[6];
        let scene = payload[7];
        let terminator = payload[8];
        if mode_group > 2 {
            return Err(HaloError::protocol(format!(
                "screen response contains unknown combo {mode_group}"
            )));
        }
        if mode == 1 {
            if scene == 255 {
                return Err(HaloError::protocol(
                    "screen response scene terminator is invalid",
                ));
            }
            if terminator != 255 {
                return Err(HaloError::protocol(
                    "screen response scene terminator is invalid",
                ));
            }
        }
        if mode == 2 {
            if mode_group != 0 {
                return Err(HaloError::protocol(
                    "custom-text response uses an unsupported combo",
                ));
            }
            if category > 1 {
                return Err(HaloError::protocol(
                    "custom-text response has an invalid effect",
                ));
            }
            if category == 0 && scene > 3 {
                return Err(HaloError::protocol(
                    "custom-text response has an invalid alignment",
                ));
            }
            if category == 1 && scene > 1 {
                return Err(HaloError::protocol(
                    "custom-text response has an invalid direction",
                ));
            }
        }
        let mut setting = [0u8; 9];
        setting[0] = 1;
        setting[1..9].copy_from_slice(&payload[1..9]);
        return Ok(ScreenState {
            settings: vec![setting],
        });
    }
    if payload.len() >= 9 && payload[0] == 1 && (payload.len() - 1) % 8 == 0 {
        let group_count = (payload.len() - 1) / 8;
        if group_count > 3 {
            return Err(HaloError::protocol(
                "screen response contains an unsupported group count",
            ));
        }
        let mut settings: Vec<[u8; 9]> = Vec::new();
        let mut offset = 1;
        while offset < payload.len() {
            let group = &payload[offset..offset + 8];
            let combo = group[3];
            if combo > 2 {
                return Err(HaloError::protocol(format!(
                    "screen response contains unknown combo {combo}"
                )));
            }
            if settings.iter().any(|s| s[4] == combo) {
                return Err(HaloError::protocol(format!(
                    "screen response repeats combo {combo}"
                )));
            }
            if group[4] == 1 && group[6] == 255 {
                return Err(HaloError::protocol(
                    "screen response scene terminator is invalid",
                ));
            }
            let mut setting = [0u8; 9];
            setting[0] = payload[0];
            setting[1..9].copy_from_slice(group);
            settings.push(setting);
            offset += 8;
        }
        return Ok(ScreenState { settings });
    }
    Err(HaloError::protocol(
        "screen response is not a complete setting group",
    ))
}

/// 把一份已校验的屏幕快照重放成若干 CM_EF 报告。
pub fn build_screen_state_reports(state: &ScreenState) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    if state.settings.is_empty() {
        return Err(HaloError::protocol(
            "screen state has no replayable settings",
        ));
    }
    let mut canonical = vec![1u8];
    for setting in &state.settings {
        if setting[0] != 1 {
            return Err(HaloError::protocol(
                "screen state contains an invalid setting payload",
            ));
        }
        canonical.extend_from_slice(&setting[1..9]);
    }
    let validated = parse_screen_state(&canonical)?;
    if validated != *state {
        return Err(HaloError::protocol(
            "screen state settings are not canonical",
        ));
    }
    let mut reports = Vec::with_capacity(state.settings.len());
    for setting in &state.settings {
        reports.push(build_frame(protocol_ec(), Command::ScreenSet, setting)?);
    }
    Ok(reports)
}

/// 从响应帧里取音量（第一个 payload 字节）。
pub fn volume_from_response(frame: &ParsedFrame) -> HaloResult<u8> {
    frame
        .payload
        .first()
        .copied()
        .ok_or_else(|| HaloError::protocol("volume response is empty"))
}
