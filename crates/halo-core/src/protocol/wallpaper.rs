//! CM_ED03 壁纸协议（A160 唯一实现的场景下发通道，计划 §1.5）。

use crate::error::{HaloError, HaloResult};
use crate::protocol::codec::build_frame;
use crate::protocol::constants::*;

/// 把一条 TempoHub 壁纸命令切成 CM_ED03 传输包。
///
/// payload = combo_index, command..., 每包 52 字节分片，
/// 包头 = (combo_index, total_packets, packet_index)。
pub fn build_wallpaper_reports(payload: &[u8]) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    if payload.len() < 2 {
        return Err(HaloError::protocol(
            "wallpaper payload requires a combo index and command",
        ));
    }
    let combo_index = payload[0];
    let command_data = &payload[1..];
    let total_packets = std::cmp::max(1, command_data.len().div_ceil(WALLPAPER_CHUNK_SIZE));
    if total_packets > 255 {
        return Err(HaloError::protocol(
            "wallpaper command requires too many transport packets",
        ));
    }
    let mut reports = Vec::with_capacity(total_packets);
    for index in 0..total_packets {
        let start = index * WALLPAPER_CHUNK_SIZE;
        let end = std::cmp::min(start + WALLPAPER_CHUNK_SIZE, command_data.len());
        let chunk = &command_data[start..end];
        let mut body = Vec::with_capacity(3 + chunk.len());
        body.push(combo_index);
        body.push(total_packets as u8);
        body.push(index as u8);
        body.extend_from_slice(chunk);
        reports.push(build_frame(
            DeviceProtocol::Ed,
            Command::HzWallpaperSet,
            &body,
        )?);
    }
    Ok(reports)
}

/// HZ 组的屏幕状态查询（CM_ED01），壁纸下发前先用它判断槽位。
///
/// 原版只声明了 `HZ_SCREEN_QUERY = 1` 但没有独立的构造器；这里补一个仅有帧头的
/// 空 payload 版本，与 `build_screen_query_report`（CM_EE）保持同一形状。
pub fn build_hz_screen_query_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(DeviceProtocol::Ed, Command::HzScreenQuery, &[])
}

/// 型号守卫：只有 Pro 允许走场景下发（计划 R6b）。
pub fn ensure_scene_model(product_id: u16) -> HaloResult<()> {
    if product_id == model::PIXELBAR_PRO {
        Ok(())
    } else {
        Err(HaloError::UnsupportedModel)
    }
}
