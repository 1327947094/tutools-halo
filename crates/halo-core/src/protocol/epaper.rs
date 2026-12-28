//! A106 的 CM_17 像素图协议。
//!
//! 本项目只适配 Pro(A160)，该状态机不实现（计划 §8.1）；保留构造器仅供假后端
//! 与型号守卫测试使用，任何真实路径在调用前都必须先过 ensure_scene_model。

use crate::error::{HaloError, HaloResult};
use crate::protocol::codec::build_frame;
use crate::protocol::constants::*;

/// 像素图传输状态（原版 PixelImageState）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PixelImageState {
    HostStart = 0,
    DeviceReady = 1,
    HostData = 2,
    DeviceNext = 3,
    HostEnd = 4,
    DeviceFinished = 5,
    DeviceCursorError = 6,
    DeviceCheckError = 7,
    DeviceOtherError = 8,
}

impl PixelImageState {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => PixelImageState::HostStart,
            1 => PixelImageState::DeviceReady,
            2 => PixelImageState::HostData,
            3 => PixelImageState::DeviceNext,
            4 => PixelImageState::HostEnd,
            5 => PixelImageState::DeviceFinished,
            6 => PixelImageState::DeviceCursorError,
            7 => PixelImageState::DeviceCheckError,
            8 => PixelImageState::DeviceOtherError,
            _ => return None,
        })
    }
}

/// 像素图传输模式字节（A106 固定为 0）。
pub const PIXEL_IMAGE_MODE: u8 = 0;

/// 一条设备通知。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PixelImageStatus {
    pub mode: u8,
    pub state: PixelImageState,
    pub value: Option<u16>,
}

pub fn build_pixel_image_start_report(size: u32) -> HaloResult<[u8; REPORT_SIZE]> {
    if size == 0 {
        return Err(HaloError::protocol(
            "pixel image size must be between 1 and 4294967295 bytes",
        ));
    }
    let bytes = size.to_be_bytes();
    build_frame(
        DeviceProtocol::Ec,
        Command::PixelImage,
        &[
            PIXEL_IMAGE_MODE,
            PixelImageState::HostStart as u8,
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
        ],
    )
}

pub fn build_pixel_image_data_report(sequence: u16, data: &[u8]) -> HaloResult<[u8; REPORT_SIZE]> {
    if data.is_empty() || data.len() > PIXEL_IMAGE_MAX_CHUNK_SIZE {
        return Err(HaloError::protocol(format!(
            "pixel image chunk must contain 1 to {PIXEL_IMAGE_MAX_CHUNK_SIZE} bytes"
        )));
    }
    let mut payload = vec![
        PIXEL_IMAGE_MODE,
        PixelImageState::HostData as u8,
        ((sequence >> 8) & 0xFF) as u8,
        (sequence & 0xFF) as u8,
    ];
    payload.extend_from_slice(data);
    build_frame(DeviceProtocol::Ec, Command::PixelImage, &payload)
}

pub fn build_pixel_image_end_report() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(
        DeviceProtocol::Ec,
        Command::PixelImage,
        &[PIXEL_IMAGE_MODE, PixelImageState::HostEnd as u8],
    )
}

pub fn parse_pixel_image_status(payload: &[u8]) -> HaloResult<PixelImageStatus> {
    if payload.len() < 2 {
        return Err(HaloError::protocol("pixel image status is incomplete"));
    }
    let state = PixelImageState::from_byte(payload[1]).ok_or_else(|| {
        HaloError::protocol(format!("unknown pixel image state: 0x{:02X}", payload[1]))
    })?;
    let value = if matches!(
        state,
        PixelImageState::DeviceReady
            | PixelImageState::DeviceNext
            | PixelImageState::DeviceCursorError
    ) {
        if payload.len() < 4 {
            return Err(HaloError::protocol(
                "pixel image status value is incomplete",
            ));
        }
        Some(u16::from_be_bytes([payload[2], payload[3]]))
    } else {
        None
    };
    Ok(PixelImageStatus {
        mode: payload[0],
        state,
        value,
    })
}
