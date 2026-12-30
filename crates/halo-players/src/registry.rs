//! 播放器注册表：可选项、中文文案与按 key 创建适配器。
//!
//! `PLAYER_OPTIONS` 的取值与顺序对齐原版 `controller.py:24-31`：demo、qqmusic、cloudmusic、
//! kugou、lxmusic、soda、kuwo；本项目的 `windows`（GSMTC）追加在末尾，见下方说明。
//! 网易云在原版里的 key 是 `cloudmusic`，本项目统一用 `netease`（更贴近玩家账号体系与菜单位置）。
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

/// 下拉顺序即原版 controller.py 的顺序，末尾追加 GSMTC。
pub const PLAYER_OPTIONS: [PlayerOption; 9] = [
    PlayerOption {
        key: "veyrasub",
        label: "VeyraSub 音乐",
    },
    PlayerOption {
        key: "demo",
        label: "内置演示",
    },
    PlayerOption {
        key: "qqmusic",
        label: "QQ 音乐",
    },
    PlayerOption {
        key: "netease",
        label: "网易云音乐",
    },
    PlayerOption {
        key: "kugou",
        label: "酷狗音乐",
    },
    PlayerOption {
        key: "lxmusic",
        label: "LX Music（洛雪音乐）",
    },
    PlayerOption {
        key: "soda",
        label: "汽水音乐",
    },
    PlayerOption {
        key: "kuwo",
        label: "酷我音乐",
    },
    PlayerOption {
        key: "windows",
        label: "Windows 媒体会话",
    },
];

/// 默认播放器，与原版 `settings.lyrics.source` 的默认值一致。
pub const DEFAULT_PLAYER_KEY: &str = "windows";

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
    create_with_url(key, lxmusic_port, "")
}

pub fn create_with_url(key: &str, lxmusic_port: u16, url: &str) -> Box<dyn PlayerAdapter> {
    match resolve_key(key) {
        "veyrasub" => Box::new(crate::veyrasub::Receiver::new(url)),
        "qqmusic" => Box::new(crate::qqmusic::QqMusicPlayer::new()),
        "netease" => Box::new(crate::netease::NeteasePlayer::new()),
        "kugou" => Box::new(crate::kugou::KugouPlayer::new()),
        "lxmusic" => Box::new(crate::lxmusic::LxMusicPlayer::new(lxmusic_port)),
        "soda" => Box::new(crate::soda::SodaPlayer::new()),
        "kuwo" => Box::new(crate::kuwo::KuwoPlayer::new()),
        "demo" => Box::new(crate::demo::DemoPlayer::default()),
        _ => crate::platform_player(),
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
        assert!(keys.contains(&DEFAULT_PLAYER_KEY));
    }

    #[test]
    fn unknown_key_falls_back_to_default() {
        assert_eq!(resolve_key("cloudmusic"), DEFAULT_PLAYER_KEY);
        assert_eq!(resolve_key(""), "windows");
    }

    #[test]
    fn known_key_is_preserved() {
        assert_eq!(resolve_key("lxmusic"), "lxmusic");
        assert_eq!(resolve_key("windows"), "windows");
        assert_eq!(resolve_key("netease"), "netease");
        assert_eq!(resolve_key("qqmusic"), "qqmusic");
        assert_eq!(resolve_key("kuwo"), "kuwo");
        assert_eq!(resolve_key("kugou"), "kugou");
        assert_eq!(resolve_key("soda"), "soda");
    }

    #[test]
    fn create_player_uses_requested_adapter_id() {
        assert_eq!(create_player("demo", 23330).id(), "demo");
        assert_eq!(create_player("lxmusic", 23330).id(), "lxmusic");
        assert_eq!(create_player("netease", 23330).id(), "netease");
        assert_eq!(create_player("qqmusic", 23330).id(), "qqmusic");
        assert_eq!(create_player("kuwo", 23330).id(), "kuwo");
        assert_eq!(create_player("kugou", 23330).id(), "kugou");
        assert_eq!(create_player("soda", 23330).id(), "soda");
    }
}
