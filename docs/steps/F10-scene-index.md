# F10 — 场景索引解析（scene-preview-index）

- 状态：完成（crate 内单测全绿、clippy 干净）
- 影响范围：`crates/halo-core/src/scene_index.rs`（新增 530 行）、`crates/halo-core/src/lib.rs`（模块 + re-export）
- 对照原版：`src_py/scene_previews.py`（`load_scene_preview_index` /
  `ScenePreviewSignature`）、`reports/spec_device_assets.md` §4.1–4.3
- 不做：CM_ED03 下发（F12）、本地导入校验（F13）——本模块只保证「索引可解析、可查询、可校验」

## 1. 数据格式

`assets/scene-preview-index-a160.json`（实际位置在 `crates/halo-app/assets/`，
107524 字节 / 1898 行，spec §4.1 记录一致）：

    {
      "version": 1,
      "product_id": 41312,
      "official_product_id": 603,
      "firmware_version": "1.0.1",
      "scenes": [
        {"category": 0, "scene": 0,
         "file_name": "8dc413f2...jpg",
         "sha256": "8d399a32...e33",
         "preview_url": "https://edifier-provider-oss.edifier.com/...",
         "resource_url": null, "resource_sha256": null, "resource_id": 0}
      ]
    }

- 索引是「官方场景 ID 与顺序」的唯一来源；图片本体不在包内，`file_name` /
  `sha256` 只用于在本地 TempoHub 缓存里做摘要匹配。
- `resource_url` 可为 null（该场景没有可下载二进制），此时
  `resource_sha256` 必须同为 null。

## 2. API（`crates/halo-core/src/scene_index.rs`）

结构体：

    pub struct SceneEntry {
        pub category: u8, pub scene: u8,
        pub file_name: String, pub sha256: String, pub preview_url: String,
        pub resource_url: Option<String>, pub resource_sha256: Option<String>,
        pub resource_id: u32,
    }
    impl SceneEntry { pub fn validate(&self) -> HaloResult<()> }

    pub struct SceneIndex { /* 私有字段 + 解析时建好的位置/文件名索引 */ }

解析 / 校验：

    impl SceneIndex {
        pub fn parse(json: &str) -> HaloResult<SceneIndex>
        pub fn load(path: &Path) -> HaloResult<SceneIndex>   // 读盘 + text::decode_text
        pub fn version(&self) -> u32
        pub fn product_id(&self) -> u32
        pub fn official_product_id(&self) -> Option<u32>
        pub fn firmware_version(&self) -> &str
        pub fn scenes(&self) -> &[SceneEntry]               // 官方顺序 = 文件顺序
        pub fn len(&self) -> usize
        pub fn is_empty(&self) -> bool
    }

查询：

    pub fn find(&self, category: u8, scene: u8) -> Option<&SceneEntry>
    pub fn by_file_name(&self, file_name: &str) -> Option<&SceneEntry>
    pub fn scenes_in_category(&self, category: u8) -> Vec<&SceneEntry>
    pub fn categories(&self) -> Vec<u8>                     // 升序去重
    pub fn matches_product(&self, product_id: u32) -> bool
    pub fn for_product(&self, product_id: u32) -> Option<&SceneIndex>

模块级：

    pub fn validate_scenes(scenes: &[SceneEntry]) -> HaloResult<()>
    pub fn is_sha256_hex(value: &str) -> bool
    pub fn asset_file_name(product_id: u32) -> Option<&'static str>
    pub const SUPPORTED_INDEX_VERSION: u32 = 1;
    pub const PRODUCT_ID_A106: u32 = 41222;
    pub const PRODUCT_ID_A160: u32 = 41312;

`lib.rs` 追加 `pub mod scene_index;` 与 `pub use scene_index::SceneIndex;`。

## 3. 校验规则（整份拒绝）

1. `version` 必须等于 1（`SUPPORTED_INDEX_VERSION`）。
2. `product_id != 0`，`firmware_version` 非空。
3. `scenes` 非空。
4. 每条 `file_name` 是纯文件名：非空、非 `.`/`..`、不含 `/` / `\\` / NUL。
5. `sha256` 必须是 64 位小写十六进制；`resource_sha256` 同理。
6. `preview_url` 与 `resource_url` 必须是 `https://`（对应 spec 的
   「整份拒绝含不安全 URL 的快照」）。
7. `resource_url` 与 `resource_sha256` 必须同时为 null 或同时有值。
8. `(category, scene)` 唯一。
9. `file_name` 唯一（重复即错误）。
10. 未知字段忽略（serde 默认）——官方加字段不会让旧客户端整份失效；但已知字段类型/取值
    不对仍然报错。

错误统一走 `HaloError::Other("场景索引：…")`：`error.rs` 的文案表逐条对齐
原版，新增变体会强制 `halo-app` 补映射，因此这里不扩枚举（见遗留 2）。

## 4. 单测（13 个，`scene_index.rs` 的 `mod tests`）

| 测试 | 覆盖 |
|---|---|
| `parses_tiny_index_and_queries` | 内联小 JSON：字段读取 + 两种查询 + 分类过滤 |
| `filters_by_product_id` | 按 product_id 过滤（A160 命中 / A106 拒绝） |
| `rejects_missing_required_field` | 缺 `sha256` 字段 |
| `rejects_bad_sha256` | 坏 sha（`abc`） |
| `rejects_duplicate_file_name` | 重复 `file_name` |
| `rejects_duplicate_position` | 重复 `(category, scene)` |
| `rejects_unpaired_resource_fields` | `resource_url` 有值但 `resource_sha256` 为 null |
| `rejects_insecure_urls` | `http://` 预览地址 |
| `ignores_unknown_fields` | 顶层与条目级未知字段兼容 |
| `rejects_empty_scenes` | 空 `scenes` 数组 |
| `rejects_unsupported_version` | `version: 2` |
| `maps_product_id_to_asset_file_name` | 41312 → a160 资产、41222 → 旧资产、其余 None |
| `parses_real_a160_asset` | 运行时读取真实资产（见下） |

真实资产测试用
`concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/halo-app/assets/scene-preview-index-a160.json")`
运行时读盘（不 `include_str!`，1.9MB JSON 不进二进制），断言：

- `product_id == 41312`、`official_product_id == Some(603)`、`version == 1`、
  `firmware_version == "1.0.1"`；
- **场景总数 189**（9 个分类：0..=8，条数 11/19/35/16/18/13/57/16/4），
  `len() == 189` 且 `len() == scenes().len()`；
- 每条 `sha256` 是 64 位小写 hex、`file_name` 非空、`preview_url` 是 https；
- 每条 `find(category, scene)` 与 `by_file_name(file_name)` 都能原样取回；
- `categories()` 非空、每个分类下的场景数非空且与文件顺序一致；
- `for_product(41312)` 命中、`for_product(41222)` 为 None。

数据侧额外事实（用同一份资产核对，未写进断言以免过脆）：16 条 `resource_url == null`
且 `resource_sha256` 同为 null；无重复 `file_name`；无非法 sha。

## 5. 证据

	$ cargo test -p halo-core --offline
	Running unittests src\lib.rs ... test result: ok. 49 passed; 0 failed
	（新增 13 个 scene_index 测试全绿，其中 parses_real_a160_asset 读到 189 条 / product_id 41312）
	Running tests\config_and_scene.rs ... ok. 10 passed
	Running tests\lyrics_and_clock.rs ... ok. 8 passed
	Running tests\protocol_golden.rs ... ok. 14 passed
	Running tests\protocol_m1_full.rs ... ok. 34 passed

	$ cargo clippy -p halo-core --all-targets --offline -- -D warnings
	Finished `dev` profile ... （0 warning）

## 6. 发现：官方顺序不是 scene 升序

真实资产里 category 1 的 scene 顺序是 `0,1,2,3,5,4,6,7,…`（5 在 4 之前），其余 8 个分类
恰好是升序。所以：

- `SceneIndex::scenes()` / `scenes_in_category()` **必须保持文件顺序**；
- UI 下拉框或下发队列不要按 `scene` 排序，否则官方 ID 顺序会被打乱
  （spec §4.1：索引是「官方 ID 与顺序」的唯一来源，原版
  `load_model_scene_catalog` 的注释也是 "Use the selected model official IDs and order"）。

## 7. 遗留

1. 未实现资源下载/缓存布局（`decoded_cache_root/scene-resources/<pid:04X>/…`）、
   `_preview_identity` 的 10 元组摘要、category icons 发现 —— 属 F12/F13 范围。
2. 错误统一 `HaloError::Other`，UI 只能按字符串展示。若后续需要区分「版本不支持 /
   数据损坏」以做重试或降级，再单独立项加枚举变体（会牵动 `error.rs` 与
   `halo-app` 文案映射）。
3. `category` 用 `u8`、`scene` 用 `u8`：A160 快照最大 56，足够；
   若未来固件出现 >255 的场景槽位，需要升到 `u16`（改 serde 类型即可，查询签名同步）。
4. `parse` 目前要求 `version == 1`；官方若发 `version: 2` 需要人工确认
   字段语义后再放开，不做静默兼容。
5. 资产实际路径在 `crates/halo-app/assets/`（不是仓库根的 `assets/`）。
   `halo-app` 打包时需要把该文件放进可执行文件同级的 `assets/` 目录
   （原版加载点 `root/"assets"/…`），本模块的 `load` 只负责解析，不猜路径。
