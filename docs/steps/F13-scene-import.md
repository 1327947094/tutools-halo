# F13 — 场景资源本地导入目录

- 状态：完成（8 个单测全绿；`cargo test -p halo-app --offline` 48 passed；clippy 对本步改动的文件零告警）
- 影响范围：新建 `crates/halo-app/src/ui/pages/scene_library.rs`（扫描 / 校验 / 统计）、`ui/pages/mod.rs` 加一行 `pub mod scene_library;`、`screen.rs` 的场景卡改用它的扫描结果
- 对照：`docs/steps/F10-scene-index.md`（索引解析）、`crates/halo-core/src/scene_index.rs`
- 不做：CM_ED03 真机下发（F12）；索引 / 资源下载（项目红线：不联网）；资源包 sha256 校验（资源到位后在下发前验）

## 1. 目录约定

    <dir>/
      scene-preview-index-a160.json    必需：A160 场景索引（标准名优先）
      <file_name>                      资源文件：名字照抄索引里的 file_name
      previews/
        <file_name>.png                可选：本地预览图，文件名 = file_name + ".png"

- `<file_name>` 是索引里的纯文件名（32 位小写十六进制 + `.jpg`，共 36 字符），
  直接放在 `<dir>` 下一层，不再建分类子目录：索引里只有 category 编号，没有分类目录信息。
- 本地预览图是可选加速项：有就显示真图，没有就画占位块；缺预览图不影响选中。
- 索引挑选顺序：先认 `scene-preview-index-a160.json`；没有就找目录里唯一的
  `*index*.json`；有多份直接报错，不猜哪份是对的。

## 2. 扫描结果（`SceneLibrary`）

    pub struct SceneLibrary { /* 私有字段 */ }

    impl SceneLibrary {
        pub fn load(dir: &Path) -> Result<Self, String>
        pub fn dir(&self) -> &Path
        pub fn index_path(&self) -> &Path
        pub fn index(&self) -> &SceneIndex
        pub fn scene_count(&self) -> usize
        pub fn present_count(&self) -> usize
        pub fn missing_count(&self) -> usize
        pub fn preview_count(&self) -> usize
        pub fn missing_sample(&self) -> &[String]      // 官方顺序，最多 3 条
        pub fn has_file(&self, file_name: &str) -> bool
        pub fn has_preview(&self, file_name: &str) -> bool
        pub fn preview_path(&self, file_name: &str) -> PathBuf
    }

    pub const INDEX_FILE_NAME: &str = "scene-preview-index-a160.json";
    pub const PREVIEW_DIR_NAME: &str = "previews";
    pub const MISSING_SAMPLE_LIMIT: usize = 3;

`load` 只做五件事：判断目录 → 找索引 → `SceneIndex::load` → `matches_product(41312)`
→ 逐条 `is_file()` 数资源文件与预览图。不读文件内容、不联网、不改索引；
`missing` 保持索引里的官方顺序，示例只取前 3 条。

## 3. 错误文案（整句中文，直接上屏）

| 情况 | 文案 |
| --- | --- |
| 目录为空 | 还没有配置资源目录 |
| 目录不存在 / 不是文件夹 | 资源目录不存在或不是文件夹：<dir> |
| 没有索引 | 资源目录里没有场景索引：需要 scene-preview-index-a160.json，或目录里唯一的 *index*.json |
| 多份索引 | 资源目录里有 N 份 *index*.json，无法确定用哪一份：a、b |
| 索引坏了 | 场景索引无法使用（<path>）：场景索引：…（halo-core 原文） |
| 型号不符 | 索引型号不匹配：这份索引的 product_id 是 X，A160 需要 41312。请选择 A160 的资源目录。 |

## 4. 单测（写在 `scene_library.rs` 内，自建 TempDir，不引入 tempfile）

| 测试 | 覆盖 |
| --- | --- |
| `loads_the_real_a160_asset` | 把 `assets/scene-preview-index-a160.json` 拷进临时目录：189 场景 / 9 分类 / 0 缺文件 / 0 预览 |
| `counts_present_files_and_missing_samples` | 4 条场景造 2 个资源 + 1 张预览：present 2、missing 2、示例按官方顺序 |
| `reports_missing_index_in_an_empty_directory` | 空目录报「没有场景索引」 |
| `reports_broken_index_json` | 半个 JSON 报「场景索引无法使用」 |
| `rejects_an_index_for_another_product` | A106 的 product_id 报「型号不匹配」并带上实际型号 |
| `reports_a_missing_directory` | 不存在的目录报「不存在或不是文件夹」 |
| `picks_the_only_index_json_in_the_directory` | 没有标准名时选中唯一的 *index*.json |
| `rejects_ambiguous_index_files` | 两份 *index*.json 报「无法确定用哪一份」 |

临时目录建在测试二进制旁边的 target 下（`target/debug/deps/halo-scene-library-tests/…`），
不用系统临时目录：受限环境里 %TEMP% 未必可写（本机实测 `create_dir_all` 返回 code 5 拒绝访问）。

## 5. 未验证 / 后续

- 没有真实资源包：`present_count` 只在临时目录里用假文件验证过。
- 目录不会自动轮询：界面上「重新扫描」按钮手动触发；文件监听留给以后。
- 资源包的 sha256 与索引 `sha256` 比对、`resource_sha256` 校验，留给 F12 下发前做。
