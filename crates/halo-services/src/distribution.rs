//! 分发开关：只读本地三个布尔/枚举，不含任何联网（计划 §8.1）。

use std::path::Path;

use serde::Deserialize;

/// 渠道枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Website,
    MicrosoftStore,
}

/// 本地分发特性。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DistributionFeatures {
    #[serde(default)]
    pub channel: Channel,
    #[serde(default = "default_true")]
    pub in_app_uninstall: bool,
    #[serde(default)]
    pub msix_startup: bool,
}

fn default_true() -> bool {
    true
}

/// 从资源目录读 distribution.json；缺失或损坏都降级到默认值而不是 panic。
pub fn load(assets_dir: &Path) -> DistributionFeatures {
    let path = assets_dir.join("distribution.json");
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => DistributionFeatures::default(),
    }
}

impl DistributionFeatures {
    /// 设置页是否显示卸载入口。
    pub fn show_uninstall(&self) -> bool {
        self.in_app_uninstall
    }
}
