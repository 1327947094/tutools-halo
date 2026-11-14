//! 领域错误。文案逐条保留原版中文，改变即 bug（计划 §1.4、§2.3）。

use thiserror::Error;

pub type HaloResult<T> = Result<T, HaloError>;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HaloError {
    #[error("协议错误：{0}")]
    Protocol(String),

    #[error("{0}")]
    Transport(String),

    #[error("配置错误：{0}")]
    Config(String),

    #[error("设备不支持所选文字布局")]
    UnsupportedTextLayout,

    #[error("原生滚动模式正在等待重试")]
    NativeScrollCooling,

    #[error("原生静态文字模式正在等待重试")]
    NativeStaticCooling,

    #[error("音乐歌词显示模式正在等待重试")]
    LyricLaneCooling,

    #[error("此型号不受支持")]
    UnsupportedModel,

    #[error("此场景属于另一款音响，请重新选择当前型号的场景")]
    SceneModelMismatch,

    #[error("设备场景槽位已满，请先在 TempoHub 中删除一个场景")]
    SceneSlotsFull,

    #[error("设备返回的场景传输参数不完整")]
    SceneReplyIncomplete,

    #[error("{0}")]
    Other(String),
}

impl HaloError {
    /// 协议错误快捷构造，对应原版 ProtocolError(...)。
    pub fn protocol(message: impl Into<String>) -> Self {
        HaloError::Protocol(message.into())
    }

    pub fn transport(message: impl Into<String>) -> Self {
        HaloError::Transport(message.into())
    }
}
