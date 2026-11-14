//! 设备编排：传输、连接状态机、文本通道、场景下发、假后端。

pub mod device_context;
pub mod fake;
pub mod io_thread;
pub mod lyric_slot;
pub mod manager;
pub mod reconnect;
pub mod screen_capture;
pub mod scene;
pub mod text_channel;
pub mod transport;

pub use device_context::{DeviceContext, DeviceContexts};
pub use lyric_slot::{LyricCommand, LyricSlot, PendingLyric};
pub use manager::{ConnectionState, DeviceManager};
