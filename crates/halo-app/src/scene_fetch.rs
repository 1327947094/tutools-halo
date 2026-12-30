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
pub const MAX_SCENE_BYTES: usize = crate::controller::SCENE_MAX_PAYLOAD_BYTES;

/// 缓存里的落地路径（不保证存在）。
pub fn cached_path(cache: &Path, entry: &SceneEntry) -> PathBuf {
    cache
        .join("resources")
        .join(format!("{}.bin", entry.file_name))
}

/// 缓存文件是否可直接复用：非空、不超上限、且 sha256 与索引一致。
///
/// digest 为空时一律不可复用：没有摘要就无法证明这份缓存完整、且对应
/// 当前索引条目（可能是旧版本残留或半截文件），宁可重新下载。
fn cached_is_valid(target: &Path, digest: &str) -> bool {
    if digest.is_empty() {
        return false;
    }
    let Ok(meta) = fs::metadata(target) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SCENE_BYTES as u64 {
        return false;
    }
    match fs::read(target) {
        Ok(bytes) => tempohub::sha256_hex(&bytes).eq_ignore_ascii_case(digest),
        Err(_) => false,
    }
}

fn verify_resource(entry: &SceneEntry, bytes: &[u8]) -> Result<(), String> {
    crate::controller::validate_scene_payload(entry.scene, bytes)?;
    let digest = entry.resource_sha256.as_deref().unwrap_or_default().trim();
    if !digest.is_empty() && !tempohub::sha256_hex(bytes).eq_ignore_ascii_case(digest) {
        return Err(format!(
            "场景资源校验失败，请重新导入 · {}",
            entry.file_name
        ));
    }
    Ok(())
}

pub fn read_resource(path: &Path, entry: &SceneEntry) -> Result<Vec<u8>, String> {
    let bytes = crate::controller::read_scene_payload(path, entry.scene)?;
    verify_resource(entry, &bytes)?;
    Ok(bytes)
}

/// 拿到一份可直接下发的场景文件：本地有就复用，没有就下载 + 校验 + 落盘。
pub fn ensure_resource(cache: &Path, entry: &SceneEntry) -> Result<(PathBuf, Vec<u8>), String> {
    ensure_resource_with(cache, entry, |url| {
        artwork::fetch_bytes_capped(url, MAX_SCENE_BYTES)
    })
}

fn ensure_resource_with<F>(
    cache: &Path,
    entry: &SceneEntry,
    fetch: F,
) -> Result<(PathBuf, Vec<u8>), String>
where
    F: FnOnce(&str) -> Result<Vec<u8>, String>,
{
    let target = cached_path(cache, entry);
    let digest = entry.resource_sha256.as_deref().unwrap_or_default().trim();
    if target.is_file() && cached_is_valid(&target, digest) {
        let bytes = read_resource(&target, entry)?;
        return Ok((target, bytes));
    }

    let url = entry
        .resource_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| {
            if target.is_file() {
                // 缓存校验不过、又没有下载地址可替换它：明确报错，
                // 而不是把一份不可信的文件下发到设备。
                "本地场景缓存校验失败，且索引里没有 resource_url 可重新下载".to_string()
            } else {
                "这个场景没有可下载的资源（索引里没有 resource_url）".to_string()
            }
        })?;
    // 先删除坏缓存：Windows 上 rename 不能覆盖已有文件，坏缓存会永久卡住。
    if target.is_file() {
        fs::remove_file(&target).map_err(|error| format!("删除损坏的场景缓存失败：{error}"))?;
    }
    let bytes = fetch(url)?;
    if bytes.is_empty() {
        return Err("下载到的场景资源是空的（0 字节）".to_string());
    }
    verify_resource(entry, &bytes)?;

    let parent = target
        .parent()
        .ok_or_else(|| "缓存路径不合法".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("建缓存目录失败：{error}"))?;
    // 先写 .part 再改名：中途失败不会留下半截文件被当成“已有”。
    let partial = target.with_extension("bin.part");
    fs::write(&partial, &bytes).map_err(|error| format!("写缓存失败：{error}"))?;
    fs::rename(&partial, &target).map_err(|error| format!("落盘失败：{error}"))?;
    Ok((target, bytes))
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

    fn temp_cache(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("halo-scene-fetch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("resources")).unwrap();
        dir
    }

    #[test]
    fn valid_cached_file_is_reused_without_network() {
        let dir = temp_cache("valid");
        let target = dir.join("resources").join("abc.jpg.bin");
        fs::write(&target, b"scene").unwrap();
        let sha = tempohub::sha256_hex(b"scene");
        let (path, bytes) = ensure_resource(&dir, &entry("abc.jpg", None, Some(&sha))).unwrap();
        assert_eq!(path, target);
        assert_eq!(bytes, b"scene");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_cached_file_is_redownloaded() {
        let dir = temp_cache("corrupt");
        let target = dir.join("resources").join("abc.jpg.bin");
        fs::write(&target, b"corrupt-half-file").unwrap();
        let good: &[u8] = b"scene-bytes";
        let sha = tempohub::sha256_hex(good);
        let fetched = std::cell::Cell::new(false);

        let (path, bytes) = ensure_resource_with(
            &dir,
            &entry("abc.jpg", Some("https://example.test/abc.bin"), Some(&sha)),
            |_url| {
                fetched.set(true);
                Ok(good.to_vec())
            },
        )
        .unwrap();
        assert!(fetched.get(), "缓存损坏时应重新下载，而不是复用");
        assert_eq!(path, target);
        assert_eq!(bytes, good);
        assert_eq!(fs::read(&target).unwrap(), good);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_file_without_digest_is_not_reused() {
        let dir = temp_cache("no-digest");
        let target = dir.join("resources").join("abc.jpg.bin");
        fs::write(&target, b"stale").unwrap();

        // 没有摘要无法证明缓存可信：有下载地址就重新下载覆盖。
        let (path, bytes) = ensure_resource_with(
            &dir,
            &entry("abc.jpg", Some("https://example.test/abc.bin"), None),
            |_url| Ok(b"fresh".to_vec()),
        )
        .unwrap();
        assert_eq!(path, target);
        assert_eq!(bytes, b"fresh");
        assert_eq!(fs::read(&path).unwrap(), b"fresh");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_cached_file_without_url_reports_why() {
        let dir = temp_cache("corrupt-no-url");
        let target = dir.join("resources").join("abc.jpg.bin");
        fs::write(&target, b"corrupt").unwrap();
        let sha = tempohub::sha256_hex(b"scene");

        let error = ensure_resource(&dir, &entry("abc.jpg", None, Some(&sha))).unwrap_err();
        assert!(error.contains("缓存校验失败"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_without_url_reports_why() {
        let dir =
            std::env::temp_dir().join(format!("halo-scene-fetch-none-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let error = ensure_resource(&dir, &entry("abc.jpg", None, None)).unwrap_err();
        assert!(error.contains("没有可下载的资源"), "{error}");
    }
}
