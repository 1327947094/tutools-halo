//! 帧编解码（计划 §1.3）。

use crate::error::{HaloError, HaloResult};
use crate::protocol::constants::{Command, DeviceProtocol, REPORT_SIZE};

/// 帧头之后的最大 payload（64 - 7）。
pub const MAX_PAYLOAD: usize = REPORT_SIZE - 7;

/// EDIFIER EC 校验和：累加除起始 0x2E 之外的每个字节。
pub fn frame_checksum(data_before_checksum: &[u8]) -> HaloResult<u8> {
    if data_before_checksum.is_empty() {
        return Err(HaloError::protocol("cannot checksum an empty frame"));
    }
    let sum: u32 = data_before_checksum.iter().skip(1).map(|b| *b as u32).sum();
    Ok((sum & 0xFF) as u8)
}

/// 构造一帧，补齐到 64 字节。
pub fn build_frame(
    protocol: DeviceProtocol,
    command: Command,
    payload: &[u8],
) -> HaloResult<[u8; REPORT_SIZE]> {
    if payload.len() > MAX_PAYLOAD {
        return Err(HaloError::protocol(format!(
            "payload too large: {} bytes",
            payload.len()
        )));
    }
    let mut packet = [0u8; REPORT_SIZE];
    packet[0] = 0x2E;
    packet[1] = 0xAA;
    packet[2] = protocol.value();
    packet[3] = command.value();
    packet[4] = ((payload.len() >> 8) & 0xFF) as u8;
    packet[5] = (payload.len() & 0xFF) as u8;
    packet[6..6 + payload.len()].copy_from_slice(payload);
    let end = 6 + payload.len();
    let checksum = frame_checksum(&packet[..end])?;
    packet[end] = checksum;
    Ok(packet)
}

/// 已解析的主机到设备帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFrame {
    pub command: u8,
    pub payload: Vec<u8>,
    pub checksum: u8,
    pub protocol: u8,
}

/// 解析一帧主机到设备格式的报告。
pub fn parse_frame(report: &[u8]) -> HaloResult<ParsedFrame> {
    if report.len() < 7 {
        return Err(HaloError::protocol("report is shorter than a frame header"));
    }
    if report[0] != 0x2E || report[1] != 0xAA || DeviceProtocol::from_byte(report[2]).is_none() {
        return Err(HaloError::protocol("unexpected frame header"));
    }
    let length = ((report[4] as usize) << 8) | report[5] as usize;
    let checksum_offset = 6 + length;
    if checksum_offset >= report.len() {
        return Err(HaloError::protocol(
            "declared payload length exceeds report",
        ));
    }
    let expected = frame_checksum(&report[..checksum_offset])?;
    let actual = report[checksum_offset];
    if expected != actual {
        return Err(HaloError::protocol(format!(
            "checksum mismatch: expected {:02x}, got {:02x}",
            expected, actual
        )));
    }
    Ok(ParsedFrame {
        command: report[3],
        payload: report[6..checksum_offset].to_vec(),
        checksum: actual,
        protocol: report[2],
    })
}
