//! EDIFIER HID 协议层：帧编解码、命令构造、响应解析。
//!
//! 帧格式（计划 §1.3，逐字节核实）：
//! [0x2E, 0xAA, protocol, command, len_hi, len_lo, payload..., checksum] 补齐到 64 字节，
//! checksum = sum(frame[1..]) & 0xFF（跳过起始 0x2E）。

pub mod clock;
pub mod codec;
pub mod commands;
pub mod constants;
pub mod epaper;
pub mod response;
pub mod text;
pub mod wallpaper;

pub use codec::{build_frame, frame_checksum, parse_frame, ParsedFrame};
pub use commands::*;
pub use constants::*;
pub use epaper::*;
pub use response::parse_response_frame;
pub use text::*;
pub use wallpaper::*;
