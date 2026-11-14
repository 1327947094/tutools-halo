//! 图标：应用路径发现与 PE 图标提取占位。

use std::path::{Path, PathBuf};

/// 从可执行文件路径推断应用目录。
pub fn application_dir(exe: &Path) -> Option<PathBuf> {
    exe.parent().map(|p| p.to_path_buf())
}

/// 提取应用图标；本轮返回 None，真机阶段用 ExtractIconExW。
pub fn extract_app_icon(_exe: &Path) -> Option<(u32, u32)> {
    None
}
