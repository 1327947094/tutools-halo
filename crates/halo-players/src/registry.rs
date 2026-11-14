//! 播放器注册表：可选项、中文文案与按 key 创建适配器。
//!
//! `PLAYER_OPTIONS` 的取值与顺序对齐原版 `controller.py:24-31`，只保留本轮实现的三个；
//! 原版的 `qqmusic / cloudmusic / kugou / soda / kuwo` 待后续里程碑按同一张表追加即可。
//!
//! 一处**有意的偏离**：原版没有把 GSMTC 放进可选列表（它只作为其它适配器的回退源）。
//! 本项目的 `windows` 是可选项 —— 理由是本轮先交付「任何 Windows 播放器都能滚歌词」
//! 这条底线，而 GSMTC 是唯一不需要逆向的通用通道。

use crate::base::PlayerAdapter;

/// 一个可选播放器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerOption {
    pub key: &'static str,
    pub label: &'static str,
}

/// 下拉顺序即原版顺序（去掉本轮不做的五个）。
pub const PLAYER_OPTIONS: [PlayerOption; 3] = [
    PlayerOption {
        key: "demo",
        label: "内置演示",
    },
    PlayerOption {
        key: "lxmusic",
        label: "LX Music（洛雪音乐）",
    },
    PlayerOption {
        key: "windows",
        label: "Windows 媒体会话",
    },
];

/// 默认播放器，与原版 `settings.lyrics.source` 的默认值一致。
pub const DEFAULT_PLAYER_KEY: &str = "demo";

/// 记住的 key 不在表里时回落默认值（设置文件被手改过也不会崩）。
pub fn resolve_key(key: &str) -> &'static str {
    PLAYER_OPTIONS
        .iter()
        .find(|option| option.key == key)
        .map(|option| option.key)
        .unwrap_or(DEFAULT_PLAYER_KEY)
}

/// 按 key 创建适配器。无法解析的 key 落到默认播放器。
///
/// `lxmusic_port` 来自 `settings.lyrics.lxmusic_port`（原版同名字段，默认 23330）。
pub fn create_player(key: &str, lxmusic_port: u16) -> Box<dyn PlayerAdapter> {
    match resolve_key(key) {
        "lxmusic" => Box::new(crate::lxmusic::LxMusicPlayer::new(lxmusic_port)),
        "windows" => crate::platform_player(),
        _ => Box::new(crate::demo::DemoPlayer::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_keys_are_unique_and_stable() {
        let mut keys: Vec<&str> = PLAYER_OPTIONS.iter().map(|option| option.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), PLAYER_OPTIONS.len());
        assert_eq!(PLAYER_OPTIONS[0].key, DEFAULT_PLAYER_KEY);
    }

    #[test]
    fn unknown_key_falls_back_to_default() {
        assert_eq!(resolve_key("qqmusic"), DEFAULT_PLAYER_KEY);
        assert_eq!(resolve_key(""), DEFAULT_PLAYER_KEY);
    }

    #[test]
    fn known_key_is_preserved() {
        assert_eq!(resolve_key("lxmusic"), "lxmusic");
        assert_eq!(resolve_key("windows"), "windows");
    }

    #[test]
    fn create_player_uses_requested_adapter_id() {
        assert_eq!(create_player("demo", 23330).id(), "demo");
        assert_eq!(create_player("lxmusic", 23330).id(), "lxmusic");
    }
}
