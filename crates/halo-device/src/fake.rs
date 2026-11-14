//! 假后端：回放录制帧，供无真机开发与 CI 回归（计划 M1 验收）。

use std::collections::VecDeque;

use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::constants::REPORT_SIZE;
use halo_core::protocol::response::parse_response_frame;
use halo_core::protocol::codec::ParsedFrame;

use crate::transport::TransportError;

/// 一条录制的交互：主机帧与设备应答。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameExchange {
    pub expected_command: u8,
    pub reply: Vec<u8>,
}

/// 回放后端。
#[derive(Debug, Default)]
pub struct FakeBackend {
    exchanges: VecDeque<FrameExchange>,
    /// 没有录制应答时按命令码自动合成的可选开关。
    pub synthesize: bool,
    pub written: Vec<[u8; REPORT_SIZE]>,
}

impl FakeBackend {
    pub fn new(exchanges: Vec<FrameExchange>) -> Self {
        Self {
            exchanges: exchanges.into(),
            synthesize: false,
            written: Vec::new(),
        }
    }

    /// 写入一帧并取回应答。
    pub fn exchange(&mut self, report: &[u8]) -> Result<ParsedFrame, TransportError> {
        if report.len() != REPORT_SIZE {
            return Err(TransportError::Io(format!(
                "帧长度必须是 {REPORT_SIZE} 字节"
            )));
        }
        let mut frame = [0u8; REPORT_SIZE];
        frame.copy_from_slice(report);
        self.written.push(frame);
        let command = report[3];
        let next = self.exchanges.front().cloned();
        match next {
            Some(exchange) if exchange.expected_command == command => {
                self.exchanges.pop_front();
                parse_response_frame(&exchange.reply)
                    .map_err(|err| TransportError::Io(err.to_string()))
            }
            _ => Err(TransportError::Timeout),
        }
    }

    pub fn pending(&self) -> usize {
        self.exchanges.len()
    }

    /// 取出某个命令码对应的**原始应答字节**，命令码不匹配时不消费并返回 `None`。
    ///
    /// 给「写一帧、读一帧」的 IO 线程模型用：`exchange` 一步做完编解码，
    /// 而 IO 线程把写和读拆成了两步。
    pub fn take_reply_for(&mut self, command: u8) -> Option<Vec<u8>> {
        match self.exchanges.front() {
            Some(exchange) if exchange.expected_command == command => {
                let reply = exchange.reply.clone();
                self.exchanges.pop_front();
                Some(reply)
            }
            _ => None,
        }
    }
}

/// 从 HID 抓包文本里加载十六进制帧。
pub fn parse_hex_frame(text: &str) -> HaloResult<Vec<u8>> {
    let cleaned: String = text
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    if cleaned.len() % 2 != 0 {
        return Err(HaloError::protocol("十六进制帧长度为奇数"));
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    let bytes = cleaned.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = (bytes[i] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (bytes[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}
