//! 传输层：连接抽象 + 请求应答（计划 §3.2 的单 IO 线程模型留待设备阶段实现）。

use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::codec::build_frame;
use halo_core::protocol::constants::{Command, DeviceProtocol, REPORT_SIZE};

/// 一次请求的超时策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadline {
    /// 普通命令 2 s，场景传输 90 s。
    pub total_ms: u64,
    /// 单包 5 s。
    pub per_packet_ms: u64,
}

impl Default for Deadline {
    fn default() -> Self {
        Self {
            total_ms: 2000,
            per_packet_ms: 5000,
        }
    }
}

impl Deadline {
    pub(crate) fn packet_ms(self) -> u32 {
        self.per_packet_ms.clamp(1, u64::from(u32::MAX - 1)) as u32
    }

    pub const SCENE: Deadline = Deadline {
        total_ms: 90_000,
        per_packet_ms: 5_000,
    };
}

/// 传输错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("连接过程已取消")]
    Cancelled,
    #[error("连接过程已被新的设备状态取消")]
    Superseded,
    #[error("设备未连接")]
    NotConnected,
    #[error("等待设备应答超时")]
    Timeout,
    #[error("{0}")]
    Io(String),
}

impl From<HaloError> for TransportError {
    fn from(err: HaloError) -> Self {
        TransportError::Io(err.to_string())
    }
}

impl From<TransportError> for HaloError {
    fn from(err: TransportError) -> Self {
        HaloError::Transport(err.to_string())
    }
}

/// 构造一条待发送帧。
pub fn frame_for(
    protocol: DeviceProtocol,
    command: Command,
    payload: &[u8],
) -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(protocol, command, payload)
}
