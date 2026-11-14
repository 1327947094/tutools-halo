//! 本地 LRC 匹配（对照 src_py/lyrics__provider.py 与 reports/spec_lyrics_ui.md §3）。

use std::path::{Path, PathBuf};

use crate::lyrics::lrc::{read_lrc, LrcDocument};

/// NFKC 近似 + casefold + 删除非 \w 且非 CJK 的字符。
///
/// 完整 NFKC 需要 unicode-normalization 依赖，本轮先做全角→半角与大小写折叠。
pub fn normalize_name(value: &str) -> String {
    let width_folded: String = value
        .chars()
        .map(|c| {
            let code = c as u32;
            if (0xFF01..=0xFF5E).contains(&code) {
                char::from_u32(code - 0xFEE0).unwrap_or(c)
            } else if code == 0x3000 {
                ' '
            } else {
                c
            }
        })
        .collect();
    width_folded
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(c) || *c == '_')
        .collect()
}

/// 在给定目录里找最匹配的 LRC 文件（不递归子目录，只认 .lrc）。
pub fn find(title: &str, artist: &str, directories: &[PathBuf]) -> Option<PathBuf> {
    let tk = normalize_name(title);
    if tk.is_empty() {
        return None;
    }
    let ak = normalize_name(artist);
    let mut best: Option<(i32, PathBuf)> = None;
    for dir in directories {
        if !dir.is_dir() {
            continue;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("lrc") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = normalize_name(stem);
            if !name.contains(&tk) {
                continue;
            }
            let mut score = if name == tk { 10 } else { 0 };
            if !ak.is_empty() && name.contains(&ak) {
                score += 5;
            }
            if best.as_ref().map(|(bs, _)| score > *bs).unwrap_or(true) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// 找到并解析。
pub fn load(title: &str, artist: &str, directories: &[PathBuf]) -> Option<(PathBuf, LrcDocument)> {
    let path = find(title, artist, directories)?;
    read_lrc(&path).ok().map(|(_, doc)| (path, doc))
}

/// 目录是否可读。
pub fn is_readable_dir(path: &Path) -> bool {
    path.is_dir() && std::fs::read_dir(path).is_ok()
}
