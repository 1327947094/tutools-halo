//! 场景资源的本地化：先找本地缓存，找不到就按索引里的 `resource_url` 下载。
//!
//! 原版 `scene_previews.download_scene_resource` 就是这样：预览来自 TempoHub 缓存，
//! 场景二进制在第一次下发时才下载，落在 Tutools-Halo 自己的缓存里（8 MiB 上限、
//! 按 `resource_sha256` 校验）。我们沿用同一条路径，缓存目录是
//! `<数据目录>/scene-preview-cache/v1/resources/<file_name>.bin`。

use std::fs;
use std::path::{Path, PathBuf};

use halo_core::scene_index::SceneEntry;
use halo_core::tempohub;

use crate::artwork;

/// 单个场景资源的大小上限（原版 `MAX_SCENE_RESOURCE_BYTES`）。
pub const MAX_SCENE_BYTES: usize = 8 * 1024 * 1024;

/// 缓存里的落地路径（不保证存在）。
pub fn cached_path(cache: &Path, entry: &SceneEntry) -> PathBuf {
    cache
        .join("resources")
        .join(format!("{}.bin", entry.file_name))
}

/// 拿到一份可直接下发的场景文件：本地有就复用，没有就下载 + 校验 + 落盘。
pub fn ensure_resource(cache: &Path, entry: &SceneEntry) -> Result<PathBuf, String> {
    let target = cached_path(cache, entry);
    if target.is_file() {
        return Ok(target);
    }

    let url = entry
        .resource_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| "这个场景没有可下载的资源（索引里没有 resource_url）".to_string())?;
    let digest = entry.resource_sha256.as_deref().unwrap_or_default().trim();

    let bytes = artwork::fetch_bytes_capped(url, MAX_SCENE_BYTES)?;
    if bytes.is_empty() {
        return Err("下载到的场景资源是空的（0 字节）".to_string());
    }
    if !digest.is_empty() && !tempohub::sha256_hex(&bytes).eq_ignore_ascii_case(digest) {
        return Err("下载到的场景资源校验失败（sha256 不符）".to_string());
    }

    let parent = target
        .parent()
        .ok_or_else(|| "缓存路径不合法".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("建缓存目录失败：{error}"))?;
    // 先写 .part 再改名：中途失败不会留下半截文件被当成“已有”。
    let partial = target.with_extension("bin.part");
    fs::write(&partial, &bytes).map_err(|error| format!("写缓存失败：{error}"))?;
    fs::rename(&partial, &target).map_err(|error| format!("落盘失败：{error}"))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(file_name: &str, url: Option<&str>, sha: Option<&str>) -> SceneEntry {
        SceneEntry {
            category: 0,
            scene: 1,
            file_name: file_name.to_string(),
            sha256: "0".repeat(64),
            preview_url: "https://example.test/p.png".to_string(),
            resource_url: url.map(str::to_string),
            resource_sha256: sha.map(str::to_string),
            resource_id: 7,
        }
    }

    #[test]
    fn cached_path_lives_under_the_cache_root() {
        let cache = Path::new("C:/tmp/cache");
        let path = cached_path(cache, &entry("abc.jpg", None, None));
        assert!(path.ends_with("resources/abc.jpg.bin"));
    }

    #[test]
    fn existing_file_is_reused_without_network() {
        let dir = std::env::temp_dir().join(format!("halo-scene-fetch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("resources")).unwrap();
        let target = dir.join("resources").join("abc.jpg.bin");
        fs::write(&target, b"scene").unwrap();

        let path = ensure_resource(&dir, &entry("abc.jpg", None, None)).unwrap();
        assert_eq!(path, target);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_without_url_reports_why() {
        let dir = std::env::temp_dir().join(format!("halo-scene-fetch-none-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let error = ensure_resource(&dir, &entry("abc.jpg", None, None)).unwrap_err();
        assert!(error.contains("没有可下载的资源"), "{error}");
    }
}
