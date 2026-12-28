//! 场景预览索引（对照 src_py/scene_previews.py:46 的 `load_scene_preview_index`
//! 与 reports/spec_device_assets.md §4.1）。
//!
//! 索引是「官方场景 ID 与顺序」的唯一来源；图片本体不在包内，`file_name` /
//! `sha256` / `preview_url` 只用于在本地 TempoHub 缓存里做摘要匹配。
//!
//! 解析策略是「严格但向前兼容」：未知字段忽略（serde 默认，官方加字段不会整份失效），
//! 必填字段缺失、`sha256` 不是 64 位小写 hex、URL 不是 https、`file_name`
//! 不是纯文件名、`resource_url` 与 `resource_sha256` 不成对、`file_name`
//! 或 `(category, scene)` 重复，都会整份拒绝。这里的「整份拒绝」对应原版
//! 读取 TempoHub 目录快照时的 `_read_cached_model_catalog` 行为。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::Deserialize;

use crate::error::{HaloError, HaloResult};

/// 当前支持的索引 schema 版本（资产文件里的 `"version"`）。
pub const SUPPORTED_INDEX_VERSION: u32 = 1;

/// A106 的 `product_id`（对应 `assets/scene-preview-index.json`）。
pub const PRODUCT_ID_A106: u32 = 41222;
/// A160 的 `product_id`（对应 `assets/scene-preview-index-a160.json`）。
pub const PRODUCT_ID_A160: u32 = 41312;

/// 索引文件里的一条场景记录，一个 `(category, scene)` 槽位对应一条。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SceneEntry {
    /// 场景分类（官方顺序，A160 资产里是 0..=8）。
    pub category: u8,
    /// 分类内的场景序号（官方顺序从 0 开始）。
    pub scene: u8,
    /// 预览图文件名（纯文件名，不含路径）。
    pub file_name: String,
    /// 预览图内容的 SHA-256，64 位小写十六进制。
    pub sha256: String,
    /// 预览图下载地址，必须是 https。
    pub preview_url: String,
    /// 场景二进制下载地址；官方索引里可为 null（该场景没有可下载资源）。
    #[serde(default)]
    pub resource_url: Option<String>,
    /// 场景二进制内容的 SHA-256；与 `resource_url` 同 null 或同有值。
    #[serde(default)]
    pub resource_sha256: Option<String>,
    /// 官方资源 ID（原版 `ScenePreviewSignature.resource_id`）。
    pub resource_id: u32,
}

impl SceneEntry {
    /// 单条校验（不检查跨条目的唯一性）。
    pub fn validate(&self) -> HaloResult<()> {
        if !is_plain_file_name(&self.file_name) {
            return Err(index_error(format!(
                "场景 {}/{} 的 file_name 不是纯文件名：{}",
                self.category, self.scene, self.file_name
            )));
        }
        if !is_sha256_hex(&self.sha256) {
            return Err(index_error(format!(
                "场景 {}/{} 的 sha256 不是 64 位小写十六进制：{}",
                self.category, self.scene, self.sha256
            )));
        }
        if !is_https_url(&self.preview_url) {
            return Err(index_error(format!(
                "场景 {}/{} 的 preview_url 不是 https 地址：{}",
                self.category, self.scene, self.preview_url
            )));
        }
        match (&self.resource_url, &self.resource_sha256) {
            (None, None) => {}
            (Some(url), Some(sha256)) => {
                if !is_https_url(url) {
                    return Err(index_error(format!(
                        "场景 {}/{} 的 resource_url 不是 https 地址：{url}",
                        self.category, self.scene
                    )));
                }
                if !is_sha256_hex(sha256) {
                    return Err(index_error(format!(
                        "场景 {}/{} 的 resource_sha256 不是 64 位小写十六进制：{sha256}",
                        self.category, self.scene
                    )));
                }
            }
            _ => {
                return Err(index_error(format!(
                    "场景 {}/{} 的 resource_url 与 resource_sha256 必须同时为 null 或同时有值",
                    self.category, self.scene
                )));
            }
        }
        Ok(())
    }
}

/// 一份已校验的场景索引；构造时建好 `(category, scene)` 与 `file_name` 索引。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneIndex {
    version: u32,
    product_id: u32,
    official_product_id: Option<u32>,
    firmware_version: String,
    scenes: Vec<SceneEntry>,
    by_position: HashMap<(u8, u8), usize>,
    by_file_name: HashMap<String, usize>,
}

/// 反序列化用的中间结构：先按 serde 读，再交给 `SceneIndex::from_raw` 校验。
#[derive(Debug, Deserialize)]
struct RawSceneIndex {
    version: u32,
    product_id: u32,
    #[serde(default)]
    official_product_id: Option<u32>,
    firmware_version: String,
    scenes: Vec<SceneEntry>,
}

impl SceneIndex {
    /// 解析并校验一份索引 JSON。
    pub fn parse(json: &str) -> HaloResult<Self> {
        let raw: RawSceneIndex = serde_json::from_str(json)
            .map_err(|err| index_error(format!("场景索引解析失败：{err}")))?;
        Self::from_raw(raw)
    }

    /// 从磁盘读取索引文件（BOM / 编码交给 `crate::text::decode_text`）。
    pub fn load(path: &Path) -> HaloResult<Self> {
        let bytes = std::fs::read(path)
            .map_err(|err| index_error(format!("读取场景索引失败：{}：{err}", path.display())))?;
        let text = crate::text::decode_text(&bytes);
        Self::parse(&text)
    }

    fn from_raw(raw: RawSceneIndex) -> HaloResult<Self> {
        if raw.version != SUPPORTED_INDEX_VERSION {
            return Err(index_error(format!(
                "场景索引版本不受支持：{}（只支持 {}）",
                raw.version, SUPPORTED_INDEX_VERSION
            )));
        }
        if raw.product_id == 0 {
            return Err(index_error("场景索引的 product_id 不能为 0".to_string()));
        }
        if raw.firmware_version.trim().is_empty() {
            return Err(index_error(
                "场景索引的 firmware_version 不能为空".to_string(),
            ));
        }
        validate_scenes(&raw.scenes)?;

        let mut by_position = HashMap::with_capacity(raw.scenes.len());
        let mut by_file_name = HashMap::with_capacity(raw.scenes.len());
        for (index, entry) in raw.scenes.iter().enumerate() {
            by_position.insert((entry.category, entry.scene), index);
            by_file_name.insert(entry.file_name.clone(), index);
        }

        Ok(Self {
            version: raw.version,
            product_id: raw.product_id,
            official_product_id: raw.official_product_id,
            firmware_version: raw.firmware_version,
            scenes: raw.scenes,
            by_position,
            by_file_name,
        })
    }

    /// 索引 schema 版本。
    pub fn version(&self) -> u32 {
        self.version
    }

    /// 索引适用的设备 `product_id`。
    pub fn product_id(&self) -> u32 {
        self.product_id
    }

    /// 官方 `product_id`（A106=502，A160=603），索引未写时为 `None`。
    pub fn official_product_id(&self) -> Option<u32> {
        self.official_product_id
    }

    /// 索引对应的固件版本。
    pub fn firmware_version(&self) -> &str {
        &self.firmware_version
    }

    /// 全部场景，保持索引里的官方顺序。
    pub fn scenes(&self) -> &[SceneEntry] {
        &self.scenes
    }

    /// 场景条数。
    pub fn len(&self) -> usize {
        self.scenes.len()
    }

    /// 是否没有任何场景（校验会拒绝，保留此方法供调用方判空）。
    pub fn is_empty(&self) -> bool {
        self.scenes.is_empty()
    }

    /// 按 `(category, scene)` 取一条。
    pub fn find(&self, category: u8, scene: u8) -> Option<&SceneEntry> {
        self.by_position
            .get(&(category, scene))
            .and_then(|index| self.scenes.get(*index))
    }

    /// 按预览图文件名取一条。
    pub fn by_file_name(&self, file_name: &str) -> Option<&SceneEntry> {
        self.by_file_name
            .get(file_name)
            .and_then(|index| self.scenes.get(*index))
    }

    /// 某个分类下的场景，保持官方顺序。
    pub fn scenes_in_category(&self, category: u8) -> Vec<&SceneEntry> {
        self.scenes
            .iter()
            .filter(|entry| entry.category == category)
            .collect()
    }

    /// 索引里出现过的分类，升序去重。
    pub fn categories(&self) -> Vec<u8> {
        let set: BTreeSet<u8> = self.scenes.iter().map(|entry| entry.category).collect();
        set.into_iter().collect()
    }

    /// 这份索引是否适用于给定型号。
    pub fn matches_product(&self, product_id: u32) -> bool {
        self.product_id == product_id
    }

    /// 按 `product_id` 过滤：型号不匹配时返回 `None`，避免把 A160 的场景
    /// 下发到 A106（原版 `_exact_index` 的语义）。
    pub fn for_product(&self, product_id: u32) -> Option<&SceneIndex> {
        if self.matches_product(product_id) {
            Some(self)
        } else {
            None
        }
    }
}

/// 校验一组场景：逐条校验 + `file_name` / `(category, scene)` 唯一性。
///
/// 后续 F12/F13 若从本地目录拼出候选 catalog，也复用这一层校验。
pub fn validate_scenes(scenes: &[SceneEntry]) -> HaloResult<()> {
    if scenes.is_empty() {
        return Err(index_error("场景索引里没有任何场景".to_string()));
    }
    let mut positions: HashSet<(u8, u8)> = HashSet::with_capacity(scenes.len());
    let mut file_names: HashSet<&str> = HashSet::with_capacity(scenes.len());
    for entry in scenes {
        entry.validate()?;
        if !positions.insert((entry.category, entry.scene)) {
            return Err(index_error(format!(
                "场景索引有重复的槽位：category={} scene={}",
                entry.category, entry.scene
            )));
        }
        if !file_names.insert(entry.file_name.as_str()) {
            return Err(index_error(format!(
                "场景索引有重复的 file_name：{}",
                entry.file_name
            )));
        }
    }
    Ok(())
}

/// 判断字符串是否是 64 位小写十六进制 SHA-256。
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 型号对应的资产文件名（对照原版加载点：A160 才用 `scene-preview-index-a160.json`）。
pub fn asset_file_name(product_id: u32) -> Option<&'static str> {
    match product_id {
        PRODUCT_ID_A106 => Some("scene-preview-index.json"),
        PRODUCT_ID_A160 => Some("scene-preview-index-a160.json"),
        _ => None,
    }
}

fn is_plain_file_name(value: &str) -> bool {
    !value.is_empty() && value != "." && value != ".." && !value.contains(['/', '\\', '\0'])
}

fn is_https_url(value: &str) -> bool {
    value.len() > "https://".len() && value.starts_with("https://")
}

fn index_error(message: String) -> HaloError {
    // 索引错误沿用现有领域错误：error.rs 的文案表逐条对齐原版，新增变体会强制
    // halo-app 补映射，因此这里统一走 Other，文案前缀固定为「场景索引」。
    HaloError::Other(format!("场景索引：{message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 两份可以直接改字段的最小索引。
    const TINY_INDEX: &str = r#"{
  "version": 1,
  "product_id": 41312,
  "official_product_id": 603,
  "firmware_version": "1.0.1",
  "scenes": [
    {
      "category": 0,
      "scene": 0,
      "file_name": "a.jpg",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "preview_url": "https://example.com/a.jpg",
      "resource_url": null,
      "resource_sha256": null,
      "resource_id": 0
    },
    {
      "category": 3,
      "scene": 2,
      "file_name": "b.jpg",
      "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "preview_url": "https://example.com/b.jpg",
      "resource_url": "https://example.com/b.bin",
      "resource_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
      "resource_id": 7
    }
  ]
}"#;

    fn tiny_index() -> SceneIndex {
        SceneIndex::parse(TINY_INDEX).expect("最小索引应当解析成功")
    }

    #[test]
    fn parses_tiny_index_and_queries() {
        let index = tiny_index();
        assert_eq!(index.version(), SUPPORTED_INDEX_VERSION);
        assert_eq!(index.product_id(), PRODUCT_ID_A160);
        assert_eq!(index.official_product_id(), Some(603));
        assert_eq!(index.firmware_version(), "1.0.1");
        assert_eq!(index.len(), 2);
        assert!(!index.is_empty());

        let first = index.find(0, 0).expect("(0,0) 必须存在");
        assert_eq!(first.file_name, "a.jpg");
        assert!(index.find(0, 1).is_none());

        let second = index.by_file_name("b.jpg").expect("b.jpg 必须存在");
        assert_eq!(second.resource_id, 7);
        assert_eq!(
            second.resource_url.as_deref(),
            Some("https://example.com/b.bin")
        );
        assert!(index.by_file_name("missing.jpg").is_none());

        assert_eq!(index.categories(), vec![0, 3]);
        assert_eq!(index.scenes_in_category(3).len(), 1);
        assert!(index.scenes_in_category(1).is_empty());
    }

    #[test]
    fn filters_by_product_id() {
        let index = tiny_index();
        assert!(index.matches_product(PRODUCT_ID_A160));
        assert!(index.for_product(PRODUCT_ID_A160).is_some());
        assert!(!index.matches_product(PRODUCT_ID_A106));
        assert!(index.for_product(PRODUCT_ID_A106).is_none());
    }

    #[test]
    fn rejects_missing_required_field() {
        let broken = TINY_INDEX.replace("      \"sha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n", "");
        let err = SceneIndex::parse(&broken).expect_err("缺 sha256 必须报错");
        assert!(
            err.to_string().contains("场景索引"),
            "错误文案应带前缀：{err}"
        );
    }

    #[test]
    fn rejects_bad_sha256() {
        let broken = TINY_INDEX.replace(&"a".repeat(64), "abc");
        let err = SceneIndex::parse(&broken).expect_err("坏 sha256 必须报错");
        assert!(
            err.to_string().contains("sha256"),
            "错误文案应指出 sha256：{err}"
        );
    }

    #[test]
    fn rejects_duplicate_file_name() {
        let broken = TINY_INDEX.replace("\"file_name\": \"b.jpg\"", "\"file_name\": \"a.jpg\"");
        let err = SceneIndex::parse(&broken).expect_err("重复 file_name 必须报错");
        assert!(
            err.to_string().contains("file_name"),
            "错误文案应指出 file_name：{err}"
        );
    }

    #[test]
    fn rejects_duplicate_position() {
        let broken = TINY_INDEX.replace(
            "      \"category\": 3,\n      \"scene\": 2,",
            "      \"category\": 0,\n      \"scene\": 0,",
        );
        let err = SceneIndex::parse(&broken).expect_err("重复槽位必须报错");
        assert!(
            err.to_string().contains("槽位"),
            "错误文案应指出槽位：{err}"
        );
    }

    #[test]
    fn rejects_unpaired_resource_fields() {
        // 只留 resource_url，把第二条的 resource_sha256 改成 null。
        let broken = TINY_INDEX.replace(
            "\"resource_sha256\": \"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\",",
            "\"resource_sha256\": null,",
        );
        let err = SceneIndex::parse(&broken).expect_err("resource 字段不成对必须报错");
        assert!(
            err.to_string().contains("同时"),
            "错误文案应说明必须同时有值：{err}"
        );
    }

    #[test]
    fn rejects_insecure_urls() {
        let broken = TINY_INDEX.replace("https://example.com/a.jpg", "http://example.com/a.jpg");
        let err = SceneIndex::parse(&broken).expect_err("非 https 预览地址必须报错");
        assert!(
            err.to_string().contains("preview_url"),
            "错误文案应指出 preview_url：{err}"
        );
    }

    #[test]
    fn ignores_unknown_fields() {
        let with_extra = TINY_INDEX.replace(
            "\"version\": 1,",
            "\"version\": 1,\n  \"future_field\": {\"nested\": [1, 2, 3]},",
        );
        let with_extra = with_extra.replace(
            "\"resource_id\": 0",
            "\"resource_id\": 0,\n      \"future_entry_field\": true",
        );
        let index = SceneIndex::parse(&with_extra).expect("未知字段应当被忽略");
        assert_eq!(index.len(), 2);
    }

    #[test]
    fn rejects_empty_scenes() {
        let empty = r#"{"version":1,"product_id":41312,"firmware_version":"1.0.1","scenes":[]}"#;
        let err = SceneIndex::parse(empty).expect_err("空场景列表必须报错");
        assert!(
            err.to_string().contains("没有任何场景"),
            "错误文案不对：{err}"
        );
    }

    #[test]
    fn rejects_unsupported_version() {
        let broken = TINY_INDEX.replace("\"version\": 1,", "\"version\": 2,");
        let err = SceneIndex::parse(&broken).expect_err("未知版本必须报错");
        assert!(
            err.to_string().contains("版本"),
            "错误文案应指出版本：{err}"
        );
    }

    #[test]
    fn maps_product_id_to_asset_file_name() {
        assert_eq!(
            asset_file_name(PRODUCT_ID_A106),
            Some("scene-preview-index.json")
        );
        assert_eq!(
            asset_file_name(PRODUCT_ID_A160),
            Some("scene-preview-index-a160.json")
        );
        assert_eq!(asset_file_name(1234), None);
    }

    #[test]
    fn parses_real_a160_asset() {
        // 运行时读取真实资产（1.9MB 的 JSON 不放进二进制，避免 include_str! 撑大测试产物）。
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/halo-app/assets/scene-preview-index-a160.json");
        let index = SceneIndex::load(&path)
            .unwrap_or_else(|err| panic!("加载真实资产 {} 失败：{err}", path.display()));

        assert_eq!(index.version(), SUPPORTED_INDEX_VERSION);
        assert_eq!(index.product_id(), PRODUCT_ID_A160);
        assert_eq!(index.official_product_id(), Some(603));
        assert!(!index.firmware_version().is_empty());
        assert!(!index.is_empty(), "真实资产的场景数必须大于 0");
        // A160 固件 1.0.1 的官方快照是 189 条（9 个分类）。换资产时同步更新这个数字，
        // 避免「资产被换掉但测试仍然绿」。
        assert_eq!(index.len(), 189, "A160 索引快照应为 189 条场景");

        for (position, entry) in index.scenes().iter().enumerate() {
            assert!(
                is_sha256_hex(&entry.sha256),
                "sha256 非法：{}",
                entry.sha256
            );
            assert!(!entry.file_name.is_empty(), "file_name 不能为空");
            assert!(is_https_url(&entry.preview_url), "preview_url 必须是 https");
            assert_eq!(
                index.find(entry.category, entry.scene),
                Some(entry),
                "第 {position} 条按槽位应能原样取回"
            );
            assert_eq!(
                index.by_file_name(&entry.file_name),
                Some(entry),
                "第 {position} 条按 file_name 应能原样取回"
            );
        }

        let categories = index.categories();
        assert!(!categories.is_empty(), "真实资产必须至少有一个分类");
        for category in &categories {
            let scenes = index.scenes_in_category(*category);
            assert!(!scenes.is_empty());
            // 官方顺序 = 文件顺序，不是 scene 升序：category 1 的顺序是
            // 0,1,2,3,5,4,...（5 在 4 之前），所以这里只能校验条数与文件顺序一致，
            // 不能排序。UI 下拉框若按 scene 排序会与官方 ID 顺序不一致。
            let expected = index
                .scenes()
                .iter()
                .filter(|entry| entry.category == *category)
                .count();
            assert_eq!(scenes.len(), expected);
        }

        assert!(index.for_product(PRODUCT_ID_A160).is_some());
        assert!(index.for_product(PRODUCT_ID_A106).is_none());
    }
}
