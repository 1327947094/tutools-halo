//! TempoHub 本地缓存读取（对照 `src_py/scene_previews.py`）。
//!
//! TempoHub 下载过的图片与场景资源在缓存目录里是两份东西：
//!
//! ```text
//! <cache>/resources/resource_cache_record_file   每行一条 JSON：key / hash_key / length / bin_path
//! <cache>/resources/<hash_key>                   文件内容 = Python pickle(protocol 4) 包着原始字节
//! ```
//!
//! 记录表里的 `key` 就是官方 URL（索引里的 `preview_url` / `resource_url`），
//! `bin_path` 指向那个无扩展名文件。这一层只做「找缓存根 → 读记录 → 解包 → 落盘」，
//! 不联网、不改 TempoHub 的任何文件。

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{HaloError, HaloResult};
use crate::scene_index::SceneIndex;

/// 记录表文件名（TempoHub 自己写的，只读）。
pub const RECORD_FILE_NAME: &str = "resource_cache_record_file";
/// 缓存根下存放记录表与二进制的目录名。
pub const RESOURCES_DIR_NAME: &str = "resources";
/// 记录表大小上限（原版 `MAX_CACHE_RECORD_BYTES`）。
pub const MAX_RECORD_BYTES: u64 = 5 * 1024 * 1024;
/// 单张图片大小上限（原版 `MAX_IMAGE_BYTES`）。
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// 缓存文件（pickle 包裹后）的大小上限：图片上限 + pickle 头的宽裕量。
/// 读源文件前先按这个上限挡，免得一个异常大的缓存文件把内存吃满。
pub const MAX_CACHED_BYTES: usize = MAX_IMAGE_BYTES + 1024;
/// 解码后预览图的扩展名（索引里的 `file_name` 已带扩展名）。
pub const PREVIEW_SUFFIX: &str = ".png";

/// 记录表里的一条：URL → 本地二进制文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheRecord {
    /// 官方 URL（索引里的 `preview_url` 或 `resource_url`）。
    pub key: String,
    /// 本地二进制文件（记录表里的 `bin_path`，不存在时回退到 `resources/<hash_key>`）。
    pub bin_path: PathBuf,
}

/// 一次导入的结果，用来给界面写一行状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// 新写出的文件数。
    pub written: usize,
    /// 本地已有且内容一致、跳过的文件数。
    pub reused: usize,
    /// 记录表里没有对应 URL 的条数。
    pub missing: usize,
    /// 有记录但文件读不出/解包失败/摘要不符的条数。
    pub broken: usize,
}

impl ImportReport {
    /// 处理过的条目总数。
    pub fn total(&self) -> usize {
        self.written + self.reused + self.missing + self.broken
    }

    /// 有内容的条数（写出 + 复用）。
    pub fn available(&self) -> usize {
        self.written + self.reused
    }
}

#[derive(Debug, Deserialize)]
struct RawRecord {
    key: String,
    #[serde(default)]
    hash_key: String,
    #[serde(default)]
    bin_path: String,
}

/// 从用户选的目录里找出真正带记录表的缓存根。
///
/// 候选顺序对齐原版 `_tempo_cache_roots`：目录本身、`<dir>/cache`、
/// `<dir>/EDIFIER TempoHub/cache`；选的是 `resources` 目录时再加它的父目录。
pub fn find_cache_root(selected: &Path) -> Option<PathBuf> {
    if selected.as_os_str().is_empty() || !selected.is_dir() {
        return None;
    }

    let mut candidates = vec![
        selected.to_path_buf(),
        selected.join("cache"),
        selected.join("EDIFIER TempoHub").join("cache"),
    ];
    if selected
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(RESOURCES_DIR_NAME))
    {
        if let Some(parent) = selected.parent() {
            candidates.push(parent.to_path_buf());
        }
    }

    candidates
        .into_iter()
        .find(|candidate| {
            candidate
                .join(RESOURCES_DIR_NAME)
                .join(RECORD_FILE_NAME)
                .is_file()
        })
        .or_else(|| {
            // 用户很可能直接选 TempoHub 的安装目录，而缓存在「文档」里（原版
            // `_tempo_documents_roots` 也是这条兜底）。
            if !looks_like_tempohub_root(selected) {
                return None;
            }
            documents_tempohub_roots().into_iter().find_map(|root| {
                [root.clone(), root.join("cache")]
                    .into_iter()
                    .find(|candidate| {
                        candidate
                            .join(RESOURCES_DIR_NAME)
                            .join(RECORD_FILE_NAME)
                            .is_file()
                    })
            })
        })
}

/// 选中的目录像不像 TempoHub 的安装根目录。
fn looks_like_tempohub_root(selected: &Path) -> bool {
    let named = selected
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("EDIFIER TempoHub"));
    named || selected.join("EDIFIER TempoHub.exe").is_file()
}

/// 文档目录下 TempoHub 的数据根（含 OneDrive 重定向后的 Documents）。
fn documents_tempohub_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for key in [
        "USERPROFILE",
        "OneDrive",
        "OneDriveConsumer",
        "OneDriveCommercial",
    ] {
        let Ok(base) = std::env::var(key) else {
            continue;
        };
        if base.trim().is_empty() {
            continue;
        }
        let base = PathBuf::from(base);
        for tail in [
            Path::new("Documents").join("EDIFIER TempoHub"),
            Path::new("OneDrive")
                .join("Documents")
                .join("EDIFIER TempoHub"),
        ] {
            let candidate = base.join(tail);
            if !roots.contains(&candidate) {
                roots.push(candidate);
            }
        }
    }
    roots
}

/// 读记录表（JSON Lines；坏行跳过，不让一行坏数据毁掉整次导入）。
pub fn read_records(cache_root: &Path) -> HaloResult<Vec<CacheRecord>> {
    let path = cache_root.join(RESOURCES_DIR_NAME).join(RECORD_FILE_NAME);
    let meta = fs::metadata(&path).map_err(|err| {
        HaloError::Other(format!(
            "读不到 TempoHub 记录表（{}）：{err}",
            path.display()
        ))
    })?;
    if meta.len() > MAX_RECORD_BYTES {
        return Err(HaloError::Other(format!(
            "TempoHub 记录表异常大（{} 字节），已跳过：{}",
            meta.len(),
            path.display()
        )));
    }

    let text = fs::read(&path).map_err(|err| {
        HaloError::Other(format!(
            "读不到 TempoHub 记录表（{}）：{err}",
            path.display()
        ))
    })?;
    let text = String::from_utf8_lossy(&text);

    let resources = cache_root.join(RESOURCES_DIR_NAME);
    // 记录表是外部文件，里面的路径不可信：源文件必须真的落在 resources
    // 目录内（canonicalize 后比前缀，符号链接/junction 指向外面也挡得住）。
    let resources_canon = fs::canonicalize(&resources).ok();
    let mut records = Vec::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawRecord>(line) else {
            continue;
        };
        if raw.key.is_empty() {
            continue;
        }
        // bin_path 优先（TempoHub 自己写的绝对路径），但必须落在 resources 内；
        // 不合格（指向外面、已失效、缓存搬过家）时回退到 resources/<hash_key>。
        let from_bin_path = if raw.bin_path.is_empty() {
            None
        } else {
            let candidate = PathBuf::from(raw.bin_path.replace('\\', "/"));
            contained_file(&candidate, resources_canon.as_deref())
        };
        let bin_path = match from_bin_path {
            Some(path) => path,
            None => {
                if !is_plain_file_name(&raw.hash_key) {
                    continue;
                }
                let candidate = resources.join(&raw.hash_key);
                if candidate.is_file() {
                    // 存在就必须通过 containment（挡符号链接外指）；
                    // 不存在则保留原路径，导出时按 broken 计（与原行为一致）。
                    match contained_file(&candidate, resources_canon.as_deref()) {
                        Some(path) => path,
                        None => continue,
                    }
                } else {
                    candidate
                }
            }
        };
        records.push(CacheRecord {
            key: raw.key,
            bin_path,
        });
    }

    Ok(records)
}

/// `candidate` 是普通文件且 canonicalize 后落在 `resources_canon` 之内时，
/// 返回它的 canonical 路径；否则 `None`。
fn contained_file(candidate: &Path, resources_canon: Option<&Path>) -> Option<PathBuf> {
    let resources_canon = resources_canon?;
    let canon = fs::canonicalize(candidate).ok()?;
    if canon != resources_canon && canon.starts_with(resources_canon) && canon.is_file() {
        Some(canon)
    } else {
        None
    }
}

/// `hash_key` 必须是纯文件名：拒绝路径分隔符、`..`、盘符/ADS 冒号等，
/// 免得 `resources.join(hash_key)` 拼出目录外的位置。
fn is_plain_file_name(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || name.ends_with(['.', ' ']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// 解开 TempoHub 的「pickle 包字节」。
///
/// TempoHub 写的是 Python pickle protocol 4，常见两种形态：
///
/// ```text
/// 80 04 42 <u32 小端长度> <原始字节>              BINBYTES
/// 80 04 95 <u64 小端帧长> 42 <u32 小端长度> <原始字节>   FRAME + BINBYTES
/// ```
///
/// 也接受 `BINBYTES8`（`8D`）与 `SHORT_BINBYTES`（`43`）。不是 pickle 的文件原样返回
/// （TempoHub 少数版本直接写裸文件）。
pub fn decode_cached_bytes(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() < 2 || raw[0] != 0x80 || raw[1] != 0x04 {
        return Some(raw);
    }

    let mut cursor = 2usize;
    if raw.get(cursor) == Some(&0x95) {
        // FRAME：8 字节小端帧长度，帧内容紧随其后。
        let end = cursor.checked_add(9)?;
        if raw.len() < end {
            return None;
        }
        let frame_len = u64::from_le_bytes(raw[cursor + 1..end].try_into().ok()?) as usize;
        if frame_len == 0 || frame_len > MAX_IMAGE_BYTES {
            return None;
        }
        cursor = end;
    }

    let opcode = *raw.get(cursor)?;
    let (length, start) = match opcode {
        // BINBYTES：u32 长度。
        0x42 => {
            let end = cursor.checked_add(5)?;
            if raw.len() < end {
                return None;
            }
            let length = u32::from_le_bytes(raw[cursor + 1..end].try_into().ok()?) as usize;
            (length, end)
        }
        // BINBYTES8：u64 长度。
        0x8D => {
            let end = cursor.checked_add(9)?;
            if raw.len() < end {
                return None;
            }
            let length = u64::from_le_bytes(raw[cursor + 1..end].try_into().ok()?) as usize;
            (length, end)
        }
        // SHORT_BINBYTES：u8 长度。
        0x43 => {
            let end = cursor.checked_add(2)?;
            if raw.len() < end {
                return None;
            }
            (raw[cursor + 1] as usize, end)
        }
        _ => return None,
    };

    if length == 0 || length > MAX_IMAGE_BYTES || start.checked_add(length)? > raw.len() {
        return None;
    }
    Some(&raw[start..start + length])
}

/// 把索引里的预览图从 TempoHub 缓存导出到 `out_dir`，文件名沿用索引的 `file_name`。
pub fn import_previews(
    cache_root: &Path,
    index: &SceneIndex,
    out_dir: &Path,
) -> HaloResult<ImportReport> {
    let records: HashMap<String, PathBuf> = read_records(cache_root)?
        .into_iter()
        .map(|record| (record.key, record.bin_path))
        .collect();

    fs::create_dir_all(out_dir).map_err(|err| {
        HaloError::Other(format!(
            "建不了预览缓存目录（{}）：{err}",
            out_dir.display()
        ))
    })?;

    let mut report = ImportReport::default();
    for entry in index.scenes() {
        match records.get(&entry.preview_url) {
            None => report.missing += 1,
            Some(bin_path) => {
                match export_one(bin_path, &entry.sha256, &out_dir.join(&entry.file_name)) {
                    Some(true) => report.written += 1,
                    Some(false) => report.reused += 1,
                    None => report.broken += 1,
                }
            }
        }
    }
    Ok(report)
}

/// 把索引里的场景资源（`resource_url` 指向的 `.bin`）从 TempoHub 缓存导出到 `out_dir`。
///
/// 文件名是 `<file_name>.bin`；索引里 `resource_url` 为 null 的场景直接跳过，不计入缺失。
pub fn import_resources(
    cache_root: &Path,
    index: &SceneIndex,
    out_dir: &Path,
) -> HaloResult<ImportReport> {
    let records: HashMap<String, PathBuf> = read_records(cache_root)?
        .into_iter()
        .map(|record| (record.key, record.bin_path))
        .collect();

    fs::create_dir_all(out_dir).map_err(|err| {
        HaloError::Other(format!(
            "建不了资源缓存目录（{}）：{err}",
            out_dir.display()
        ))
    })?;

    let mut report = ImportReport::default();
    for entry in index.scenes() {
        let (Some(url), Some(expected)) = (&entry.resource_url, &entry.resource_sha256) else {
            continue;
        };
        match records.get(url) {
            None => report.missing += 1,
            Some(bin_path) => {
                let target = out_dir.join(format!("{}.bin", entry.file_name));
                match export_one(bin_path, expected, &target) {
                    Some(true) => report.written += 1,
                    Some(false) => report.reused += 1,
                    None => report.broken += 1,
                }
            }
        }
    }
    Ok(report)
}

/// 导出一个文件：`Some(true)` 新写、`Some(false)` 已存在且一致、`None` 读不出或摘要不符。
fn export_one(source: &Path, expected_sha256: &str, target: &Path) -> Option<bool> {
    // 先看大小再读：异常大的缓存文件不进内存（限量读再兜一层竞态）。
    if fs::metadata(source).is_ok_and(|meta| meta.len() > MAX_CACHED_BYTES as u64) {
        return None;
    }
    let raw = read_file_capped(source, MAX_CACHED_BYTES)?;
    let bytes = decode_cached_bytes(&raw)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let digest = hex_digest(bytes);
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        return None;
    }
    if fs::metadata(target).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
        if let Some(existing) = read_file_capped(target, bytes.len()) {
            if hex_digest(&existing) == digest {
                return Some(false);
            }
        }
    }
    write_atomically(target, bytes)?;
    Some(true)
}

/// 最多读 `cap` 字节；文件比 `cap` 大（或读失败）返回 `None`。
fn read_file_capped(path: &Path, cap: usize) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > cap {
        return None;
    }
    Some(buf)
}

/// 先写同目录 `.part` 临时文件再 rename 替换，写一半崩溃/断电不毁掉旧文件。
fn write_atomically(target: &Path, bytes: &[u8]) -> Option<()> {
    let part = PathBuf::from(format!("{}.{}.part", target.display(), std::process::id()));
    if fs::write(&part, bytes).is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    if fs::rename(&part, target).is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    Some(())
}

fn hex_digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

/// 字节的 SHA-256 小写十六进制（场景资源校验也用这一条）。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 最小临时目录：用完删除。
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "halo-tempohub-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("建临时目录");
            Self { path }
        }

        fn join(&self, relative: &str) -> PathBuf {
            self.path.join(relative)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];

    fn pickled(bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![0x80, 0x04, b'B'];
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
        out
    }

    /// TempoHub 真机上常见的那一种：`PROTO 4 + FRAME + BINBYTES`。
    fn framed_pickled(bytes: &[u8]) -> Vec<u8> {
        let mut inner = vec![b'B'];
        inner.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        inner.extend_from_slice(bytes);
        let mut out = vec![0x80, 0x04, 0x95];
        out.extend_from_slice(&(inner.len() as u64).to_le_bytes());
        out.extend_from_slice(&inner);
        out
    }

    fn digest(bytes: &[u8]) -> String {
        hex_digest(bytes)
    }

    fn index_json(preview_url: &str, resource_url: Option<&str>, bytes: &[u8]) -> String {
        let sha = digest(bytes);
        let resource = match resource_url {
            Some(url) => {
                format!(r#""resource_url":"{url}","resource_sha256":"{sha}","resource_id":7"#)
            }
            None => r#""resource_url":null,"resource_sha256":null,"resource_id":0"#.to_string(),
        };
        format!(
            r#"{{"version":1,"product_id":41312,"official_product_id":603,"firmware_version":"1.0.1","scenes":[{{"category":0,"scene":0,"file_name":"one.jpg","sha256":"{sha}","preview_url":"{preview_url}",{resource}}}]}}"#
        )
    }

    fn write_cache(root: &Path, key: &str, bytes: &[u8]) {
        let resources = root.join(RESOURCES_DIR_NAME);
        fs::create_dir_all(&resources).expect("建 resources");
        let bin = resources.join("hash0001");
        fs::write(&bin, pickled(bytes)).expect("写 bin");
        let record = format!(
            "{{\"key\":\"{key}\",\"hash_key\":\"hash0001\",\"length\":{},\"bin_path\":\"{}\"}}\n",
            bytes.len(),
            bin.display().to_string().replace('\\', "/")
        );
        fs::write(resources.join(RECORD_FILE_NAME), record).expect("写记录表");
    }

    #[test]
    fn finds_the_cache_root_below_the_selected_directory() {
        let temp = TempDir::new("find");
        let root = temp.join("cache");
        write_cache(&root, "https://x/preview.png", PNG);

        assert_eq!(find_cache_root(&temp.path), Some(root.clone()));
        assert_eq!(find_cache_root(&root), Some(root.clone()));
        assert_eq!(find_cache_root(&root.join(RESOURCES_DIR_NAME)), Some(root));
        assert_eq!(find_cache_root(&temp.join("nowhere")), None);
    }

    #[test]
    fn decodes_a_pickled_buffer_and_passes_raw_bytes_through() {
        assert_eq!(decode_cached_bytes(&pickled(PNG)), Some(PNG));
        assert_eq!(decode_cached_bytes(&framed_pickled(PNG)), Some(PNG));
        assert_eq!(decode_cached_bytes(PNG), Some(PNG));
        // 长度字段超出实际内容 → 拒绝。
        let mut broken = pickled(PNG);
        broken[3] = 0xff;
        assert_eq!(decode_cached_bytes(&broken), None);
    }

    #[test]
    fn imports_previews_matched_by_url() {
        let temp = TempDir::new("preview");
        let root = temp.join("cache");
        let url = "https://edifier-provider-oss.edifier.com/pixel_screen_image/one.jpg";
        write_cache(&root, url, PNG);
        let index = SceneIndex::parse(&index_json(url, None, PNG)).expect("索引可用");

        let out = temp.join("decoded");
        let report = import_previews(&root, &index, &out).expect("导入成功");
        assert_eq!(report.written, 1);
        assert_eq!(report.missing, 0);
        assert_eq!(fs::read(out.join("one.jpg")).expect("读导出图"), PNG);

        // 再跑一次走复用分支。
        let again = import_previews(&root, &index, &out).expect("二次导入成功");
        assert_eq!(again.reused, 1);
        assert_eq!(again.written, 0);
    }

    #[test]
    fn skips_previews_that_are_not_in_the_record_table() {
        let temp = TempDir::new("missing");
        let root = temp.join("cache");
        write_cache(&root, "https://x/other.png", PNG);
        let index =
            SceneIndex::parse(&index_json("https://x/preview.png", None, PNG)).expect("索引可用");

        let report = import_previews(&root, &index, &temp.join("decoded")).expect("导入成功");
        assert_eq!(report.missing, 1);
        assert_eq!(report.written, 0);
    }

    #[test]
    fn rejects_a_buffer_whose_digest_does_not_match_the_index() {
        let temp = TempDir::new("digest");
        let root = temp.join("cache");
        let url = "https://x/preview.png";
        write_cache(&root, url, &[0x89, b'P', b'N', b'G', 9, 9]);
        let index = SceneIndex::parse(&index_json(url, None, PNG)).expect("索引可用");

        let report = import_previews(&root, &index, &temp.join("decoded")).expect("导入成功");
        assert_eq!(report.broken, 1);
        assert_eq!(report.written, 0);
    }

    #[test]
    fn imports_scene_resources_only_when_the_index_has_one() {
        let temp = TempDir::new("resource");
        let root = temp.join("cache");
        let preview = "https://x/preview.png";
        let resource = "https://x/scene.bin";
        write_cache(&root, resource, PNG);
        let index = SceneIndex::parse(&index_json(preview, Some(resource), PNG)).expect("索引可用");

        let out = temp.join("decoded");
        let report = import_resources(&root, &index, &out).expect("导入成功");
        assert_eq!(report.written, 1);
        assert!(out.join("one.jpg.bin").is_file());
    }

    #[test]
    fn an_index_without_resources_imports_nothing() {
        let temp = TempDir::new("no-resource");
        let root = temp.join("cache");
        write_cache(&root, "https://x/preview.png", PNG);
        let index =
            SceneIndex::parse(&index_json("https://x/preview.png", None, PNG)).expect("索引可用");

        let report = import_resources(&root, &index, &temp.join("decoded")).expect("导入成功");
        assert_eq!(report.total(), 0);
    }

    #[test]
    fn read_records_skips_broken_lines() {
        let temp = TempDir::new("records");
        let resources = temp.join(RESOURCES_DIR_NAME);
        fs::create_dir_all(&resources).expect("建 resources");
        fs::write(resources.join("hash0001"), pickled(PNG)).expect("写 bin");
        fs::write(
            resources.join(RECORD_FILE_NAME),
            "not json\n{\"key\":\"https://x/a.png\",\"hash_key\":\"hash0001\"}\n{\"key\":\"\"}\n",
        )
        .expect("写记录表");

        let records = read_records(&temp.path).expect("读记录表");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].key, "https://x/a.png");
        assert!(records[0].bin_path.is_file());
    }

    #[test]
    fn read_records_rejects_paths_escaping_the_resources_dir() {
        let temp = TempDir::new("escape");
        let root = temp.join("cache");
        let resources = root.join(RESOURCES_DIR_NAME);
        fs::create_dir_all(&resources).expect("建 resources");
        // resources 外面的一个真实文件，内容甚至是对的——也不许采用。
        let outside = temp.join("outside.bin");
        fs::write(&outside, pickled(PNG)).expect("写外部文件");
        fs::write(resources.join("hash0001"), pickled(PNG)).expect("写 bin");
        let outside_text = outside.display().to_string().replace('\\', "/");
        let records_text = format!(
            "{{\"key\":\"https://x/escape.png\",\"bin_path\":\"{outside_text}\"}}\n\
             {{\"key\":\"https://x/dotdot.png\",\"hash_key\":\"../outside.bin\"}}\n\
             {{\"key\":\"https://x/sub.png\",\"hash_key\":\"sub/dir\"}}\n\
             {{\"key\":\"https://x/fallback.png\",\"hash_key\":\"hash0001\",\"bin_path\":\"{outside_text}\"}}\n"
        );
        fs::write(resources.join(RECORD_FILE_NAME), records_text).expect("写记录表");

        let records = read_records(&root).expect("读记录表");
        // 前三条全部拒绝；第四条 bin_path 越界但 hash_key 合法，回退到 resources 内。
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].key, "https://x/fallback.png");
        assert!(records[0].bin_path.is_file());
        assert!(records[0]
            .bin_path
            .starts_with(fs::canonicalize(&resources).expect("canonicalize resources")));
    }

    #[test]
    fn oversized_cached_file_is_broken_and_leaves_no_part_file() {
        let temp = TempDir::new("oversized");
        let root = temp.join("cache");
        let resources = root.join(RESOURCES_DIR_NAME);
        fs::create_dir_all(&resources).expect("建 resources");
        // 稀疏文件撑到上限之外：metadata 先挡，不该真读进内存。
        let bin = resources.join("hash0001");
        let file = fs::File::create(&bin).expect("建 bin");
        file.set_len(MAX_CACHED_BYTES as u64 + 1).expect("撑大 bin");
        drop(file);
        fs::write(
            resources.join(RECORD_FILE_NAME),
            "{\"key\":\"https://x/preview.png\",\"hash_key\":\"hash0001\"}\n",
        )
        .expect("写记录表");
        let index =
            SceneIndex::parse(&index_json("https://x/preview.png", None, PNG)).expect("索引可用");

        let out = temp.join("decoded");
        let report = import_previews(&root, &index, &out).expect("导入成功");
        assert_eq!(report.broken, 1);
        assert_eq!(report.written, 0);
        assert!(!out.join("one.jpg").exists());
    }

    #[test]
    fn successful_import_leaves_no_part_file_behind() {
        let temp = TempDir::new("atomic");
        let root = temp.join("cache");
        let url = "https://x/preview.png";
        write_cache(&root, url, PNG);
        let index = SceneIndex::parse(&index_json(url, None, PNG)).expect("索引可用");

        let out = temp.join("decoded");
        let report = import_previews(&root, &index, &out).expect("导入成功");
        assert_eq!(report.written, 1);
        let leftovers: Vec<_> = fs::read_dir(&out)
            .expect("读输出目录")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty(), "残留 .part 文件：{leftovers:?}");
    }
}
