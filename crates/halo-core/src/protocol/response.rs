//! 设备到主机的响应帧解析（计划 §1.3、§6.3）。
//!
//! A106 返回 2F BB EC <command>；其它 EDIFIER 变体用 55 作为公共字节，
//! 老抓包里还可能在协议码前多一个 AA。部分 HID 栈会附带一个 0 号 report id 字节。
//! 这些已知形态都接受，但长度与校验和检查不放松。

use crate::error::{HaloError, HaloResult};
use crate::protocol::codec::ParsedFrame;

fn checksum_of(bytes: &[u8], start: usize, end: usize) -> u8 {
    let sum: u32 = bytes[start..end].iter().map(|b| *b as u32).sum();
    (sum & 0xFF) as u8
}

/// 解析一条设备到主机的响应报告。
pub fn parse_response_frame(report: &[u8]) -> HaloResult<ParsedFrame> {
    let mut raw = report;
    if raw.first() == Some(&0u8) && raw.len() > 1 && matches!(raw[1], 47 | 85 | 170) {
        raw = &raw[1..];
    }
    if raw.len() < 6 {
        return Err(HaloError::protocol(
            "response is shorter than an EC frame header",
        ));
    }
    let (command_offset, length_offset, payload_offset, checksum_start);
    if raw[0] == 47 || raw[0] == 85 {
        if raw.len() < 7 {
            return Err(HaloError::protocol(
                "response is shorter than a common EC frame",
            ));
        }
        let known_header = (matches!(raw[1], 187 | 204) && matches!(raw[2], 236 | 237))
            || (raw[1] == 170 && matches!(raw[2], 187 | 204 | 236 | 237));
        if known_header {
            command_offset = 3;
            length_offset = 4;
            payload_offset = 6;
        } else {
            return Err(HaloError::protocol("unexpected response frame header"));
        }
        checksum_start = 1;
    } else if raw[0] == 170 {
        if !matches!(raw[1], 187 | 204 | 236 | 237) {
            return Err(HaloError::protocol("unexpected response protocol code"));
        }
        command_offset = 2;
        length_offset = 3;
        payload_offset = 5;
        checksum_start = 1;
    } else {
        return Err(HaloError::protocol("unexpected response common byte"));
    }

    let length = ((raw[length_offset] as usize) << 8) | raw[length_offset + 1] as usize;
    let checksum_offset = payload_offset + length;
    if checksum_offset >= raw.len() {
        return Err(HaloError::protocol(
            "declared response payload length exceeds report",
        ));
    }
    let actual = raw[checksum_offset];
    let expected = checksum_of(raw, checksum_start, checksum_offset);
    if expected != actual {
        let alternate = checksum_of(raw, 0, checksum_offset);
        if alternate != actual {
            return Err(HaloError::protocol(format!(
                "response checksum mismatch: expected {:02x}, got {:02x}",
                expected, actual
            )));
        }
    }

    let protocol = if raw[0] == 47 || raw[0] == 85 {
        if matches!(raw[2], 236 | 237) {
            raw[2]
        } else {
            0
        }
    } else if matches!(raw[1], 236 | 237) {
        raw[1]
    } else {
        0
    };

    Ok(ParsedFrame {
        command: raw[command_offset],
        payload: raw[payload_offset..checksum_offset].to_vec(),
        checksum: actual,
        protocol,
    })
}
