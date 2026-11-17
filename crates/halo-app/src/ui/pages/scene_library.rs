//! F13 — 场景资源的本地导入目录（只读本地文件，不联网）。
//!
//! 目录约定（也是 UI 里那段说明的来源）：
//!
//!     <dir>/scene-preview-index-a160.json   索引；也可以放唯一的 *index*.json
//!     <dir>/<file_name>                     资源文件，文件名取自索引里的 file_name
//!     <dir>/previews/<file_name>.png        可选的本地预览图
//!
//! 这一层只做三件事：找到索引、校验型号、数清「哪些 file_name 已经在本地」。
//! 不写设备、不改索引、不下载 —— 索引里的 preview_url / resource_url 是联网地址，
//! 本项目红线禁止联网抓取（F12 的下发也不在这里）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use halo_core::scene_index::{SceneIndex, PRODUCT_ID_A160};

/// A160 的索引文件名（与 `halo_core::scene_index::asset_file_name(41312)` 一致）。
pub const INDEX_FILE_NAME: &str = "scene-preview-index-a160.json";
/// 可选的本地预览图目录名：`<dir>/previews/<file_name>.png`。
pub const PREVIEW_DIR_NAME: &str = "previews";
/// 导入缓存里资源文件的目录名（TempoHub 导入写成 `<cache>/resources/<file_name>.bin`）。
pub const RESOURCE_DIR_NAME: &str = "resources";
/// TempoHub 导入缓存在数据目录下的相对路径（原版 `scene-preview-cache/v1`）。
pub const TEMPOHUB_CACHE_DIR: &str = "scene-preview-cache/v1";
/// 内置的 A160 索引（107 KB）：没有资源目录时也能列出官方分类与场景。
pub const BUNDLED_INDEX_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/scene-preview-index-a160.json"
));

/// 解析内置索引；只在资产被破坏时失败。
pub fn bundled_index() -> Result<SceneIndex, String> {
    SceneIndex::parse(BUNDLED_INDEX_JSON).map_err(|err| format!("内置场景索引不可用：{err}"))
}

/// 缺失文件示例最多列几条。
pub const MISSING_SAMPLE_LIMIT: usize = 3;

/// 一次目录扫描的结果：索引 + 本地文件统计。
#[derive(Debug)]
pub struct SceneLibrary {
    /// 资源目录（TempoHub 模式下为空）。
    #[allow(dead_code)]
    dir: PathBuf,
    /// 只给测试与诊断用（界面上不再显示索引文件名）。
    #[allow(dead_code)]
    index_path: PathBuf,
    index: SceneIndex,
    /// 资源候选目录（按顺序找 `<file_name>`）。
    resource_dirs: Vec<PathBuf>,
    /// 预览候选目录（按顺序找 `<file_name>` 或 `<file_name>.png`）。
    preview_dirs: Vec<PathBuf>,
    /// 缺失的资源文件名，保持索引里的官方顺序。
    missing: Vec<String>,
    missing_set: HashSet<String>,
    /// 已存在的资源文件数（= `scene_count() - missing_count()`）。
    present: usize,
    /// 有本地预览图的 `file_name` 集合。
    preview_files: HashSet<String>,
}

impl SceneLibrary {
    /// 扫描一个目录：读索引 → 校验 A160 型号 → 数资源与预览图。
    ///
    /// 错误文案是直接给用户看的整句中文（目录不存在、没有索引、索引坏了、型号不符）。
    pub fn load(dir: &Path) -> Result<Self, String> {
        if dir.as_os_str().is_empty() {
            return Err("还没有配置资源目录".to_string());
        }
        if !dir.is_dir() {
            return Err(format!("资源目录不存在或不是文件夹：{}", dir.display()));
        }

        let index_path = resolve_index_path(dir)?;
        let index = SceneIndex::load(&index_path)
            .map_err(|err| format!("场景索引无法使用（{}）：{err}", index_path.display()))?;
        if !index.matches_product(PRODUCT_ID_A160) {
            return Err(format!(
                "索引型号不匹配：这份索引的 product_id 是 {}，A160 需要 {PRODUCT_ID_A160}。请选择 A160 的资源目录。",
                index.product_id()
            ));
        }

        Ok(Self::build(
            dir.to_path_buf(),
            index_path,
            index,
            vec![dir.to_path_buf()],
            vec![dir.join(PREVIEW_DIR_NAME)],
        ))
    }

    /// 同 [`Self::load`]，但把 `cache` 也当作预览/资源来源（TempoHub 导入目录）。
    pub fn load_with_cache(dir: &Path, cache: &Path) -> Result<Self, String> {
        let mut library = Self::load(dir)?;
        library.add_cache(cache);
        library.recount();
        Ok(library)
    }

    /// TempoHub 模式：索引用内置资产，预览与资源都从导入缓存里找。
    pub fn from_index(index: SceneIndex, cache: &Path) -> Self {
        Self::build(
            PathBuf::new(),
            PathBuf::new(),
            index,
            vec![cache.join(RESOURCE_DIR_NAME)],
            vec![cache.join(PREVIEW_DIR_NAME)],
        )
    }

    fn build(
        dir: PathBuf,
        index_path: PathBuf,
        index: SceneIndex,
        resource_dirs: Vec<PathBuf>,
        preview_dirs: Vec<PathBuf>,
    ) -> Self {
        let mut library = Self {
            dir,
            index_path,
            index,
            resource_dirs,
            preview_dirs,
            missing: Vec::new(),
            missing_set: HashSet::new(),
            present: 0,
            preview_files: HashSet::new(),
        };
        library.recount();
        library
    }

    /// 追加一个缓存目录（资源与预览各一层子目录）。
    fn add_cache(&mut self, cache: &Path) {
        let resource = cache.join(RESOURCE_DIR_NAME);
        let preview = cache.join(PREVIEW_DIR_NAME);
        if !self.resource_dirs.contains(&resource) {
            self.resource_dirs.push(resource);
        }
        if !self.preview_dirs.contains(&preview) {
            self.preview_dirs.push(preview);
        }
    }

    /// 重新数一遍本地文件（导入之后调用）。
    fn recount(&mut self) {
        self.missing.clear();
        self.missing_set.clear();
        self.preview_files.clear();
        self.present = 0;
        for entry in self.index.scenes() {
            if self.existing_resource(&entry.file_name).is_some() {
                self.present += 1;
            } else {
                self.missing.push(entry.file_name.clone());
                self.missing_set.insert(entry.file_name.clone());
            }
            if self.existing_preview(&entry.file_name).is_some() {
                self.preview_files.insert(entry.file_name.clone());
            }
        }
    }

    /// 被扫描的目录（TempoHub 模式下是空路径；界面不再用它拼路径，留给测试与诊断）。
    #[allow(dead_code)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 实际采用的索引文件（TempoHub 模式下为空路径）。
    #[allow(dead_code)]
    pub fn index_path(&self) -> &Path {
        &self.index_path
    }

    /// 已校验的索引。
    pub fn index(&self) -> &SceneIndex {
        &self.index
    }

    /// 索引里的场景总数。
    pub fn scene_count(&self) -> usize {
        self.index.len()
    }

    /// 本地已有资源文件的场景数。
    pub fn present_count(&self) -> usize {
        self.present
    }

    /// 本地缺资源文件的场景数。
    pub fn missing_count(&self) -> usize {
        self.missing.len()
    }

    /// 有本地预览图的场景数。
    pub fn preview_count(&self) -> usize {
        self.preview_files.len()
    }

    /// 缺失文件的示例（官方顺序，最多 `MISSING_SAMPLE_LIMIT` 条）。界面只报数量，保留给测试与诊断。
    #[allow(dead_code)]
    pub fn missing_sample(&self) -> &[String] {
        let limit = self.missing.len().min(MISSING_SAMPLE_LIMIT);
        &self.missing[..limit]
    }

    /// 某个 `file_name` 的资源文件是否已在本地。
    pub fn has_file(&self, file_name: &str) -> bool {
        !self.missing_set.contains(file_name)
    }

    /// 某个 `file_name` 是否有本地预览图。
    pub fn has_preview(&self, file_name: &str) -> bool {
        self.preview_files.contains(file_name)
    }

    /// 资源文件路径：按候选目录顺序返回第一个存在的；都不存在时返回第一个候选（调用方先用 `has_file` 判断）。
    pub fn file_path(&self, file_name: &str) -> PathBuf {
        self.existing_resource(file_name).unwrap_or_else(|| {
            self.resource_dirs
                .first()
                .map(|dir| dir.join(file_name))
                .unwrap_or_else(|| PathBuf::from(file_name))
        })
    }

    /// 逐个候选找存在的资源文件：`<dir>/<file_name>` 与 `<dir>/<file_name>.bin`（导入缓存）。
    fn existing_resource(&self, file_name: &str) -> Option<PathBuf> {
        for dir in &self.resource_dirs {
            let exact = dir.join(file_name);
            if exact.is_file() {
                return Some(exact);
            }
            let bin = dir.join(format!("{file_name}.bin"));
            if bin.is_file() {
                return Some(bin);
            }
        }
        None
    }

    /// 预览图路径（不检查存在性；存在性看 `Self::has_preview`）。
    pub fn preview_path(&self, file_name: &str) -> PathBuf {
        self.existing_preview(file_name).unwrap_or_else(|| {
            self.preview_dirs
                .first()
                .map(|dir| dir.join(file_name))
                .unwrap_or_else(|| PathBuf::from(file_name))
        })
    }

    /// 逐个候选找存在的预览图：`<dir>/<file_name>`（TempoHub 导入）与 `<dir>/<file_name>.png`（本地目录约定）。
    fn existing_preview(&self, file_name: &str) -> Option<PathBuf> {
        for dir in &self.preview_dirs {
            let exact = dir.join(file_name);
            if exact.is_file() {
                return Some(exact);
            }
            let png = dir.join(format!("{file_name}.png"));
            if png.is_file() {
                return Some(png);
            }
        }
        None
    }
}

/// 找索引：先认标准名，再认目录里唯一的 `*index*.json`。
fn resolve_index_path(dir: &Path) -> Result<PathBuf, String> {
    let preferred = dir.join(INDEX_FILE_NAME);
    if preferred.is_file() {
        return Ok(preferred);
    }

    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|err| format!("读取资源目录失败（{}）：{err}", dir.display()))?
        .filter_map(|item| item.ok())
        .map(|item| item.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            let is_json = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
            let mentions_index = path
                .file_name()
                .map(|name| {
                    name.to_string_lossy()
                        .to_ascii_lowercase()
                        .contains("index")
                })
                .unwrap_or(false);
            is_json && mentions_index
        })
        .collect();
    candidates.sort();

    match candidates.len() {
        0 => Err(format!(
            "资源目录里没有场景索引：需要 {INDEX_FILE_NAME}，或目录里唯一的 *index*.json"
        )),
        1 => Ok(candidates.remove(0)),
        count => Err(format!(
            "资源目录里有 {count} 份 *index*.json，无法确定用哪一份：{}",
            candidates
                .iter()
                .filter_map(|path| path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned()))
                .collect::<Vec<_>>()
                .join("、")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use halo_core::scene_index::PRODUCT_ID_A106;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    /// 用完即删的临时目录（不引入 tempfile：本 crate 目前没有 dev-dependencies）。
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            // 不碰系统临时目录：受限环境里它也未必可写，直接放测试二进制旁边的 target 下。
            let base = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_else(std::env::temp_dir)
                .join("halo-scene-library-tests");
            let path = base.join(format!("{tag}-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).expect("创建临时目录");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("创建临时子目录");
            }
            std::fs::write(&path, bytes).expect("写临时文件");
        }

        fn write_index(&self, json: &str) {
            self.write(INDEX_FILE_NAME, json.as_bytes());
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// 造一份能通过 halo-core 校验的最小索引：每两个槽位归一个分类。
    fn tiny_index_json(product_id: u32, files: &[&str]) -> String {
        let sha = "a".repeat(64);
        let scenes: Vec<String> = files
            .iter()
            .enumerate()
            .map(|(position, file)| {
                format!(
                    r#"{{"category":{},"scene":{},"file_name":"{file}","sha256":"{sha}","preview_url":"https://example.com/{file}","resource_url":null,"resource_sha256":null,"resource_id":{position}}}"#,
                    position / 2,
                    position % 2,
                )
            })
            .collect();
        format!(
            r#"{{"version":1,"product_id":{product_id},"official_product_id":603,"firmware_version":"1.0.1","scenes":[{}]}}"#,
            scenes.join(",")
        )
    }

    #[test]
    fn loads_the_real_a160_asset() {
        let dir = TempDir::new("real");
        let asset = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(INDEX_FILE_NAME);
        let bytes = std::fs::read(&asset)
            .unwrap_or_else(|err| panic!("读取真实资产 {} 失败：{err}", asset.display()));
        dir.write(INDEX_FILE_NAME, &bytes);

        let library = SceneLibrary::load(dir.path()).expect("真实索引应当能加载");
        assert_eq!(library.scene_count(), 189, "A160 索引快照应为 189 条场景");
        assert_eq!(library.index().categories().len(), 9);
        assert_eq!(library.present_count(), 0, "临时目录里没有资源文件");
        assert_eq!(library.missing_count(), 189);
        assert_eq!(library.preview_count(), 0);
        assert_eq!(library.missing_sample().len(), MISSING_SAMPLE_LIMIT);
        assert!(library.index_path().ends_with(INDEX_FILE_NAME));
        assert_eq!(library.dir(), dir.path());
    }

    #[test]
    fn reports_missing_index_in_an_empty_directory() {
        let dir = TempDir::new("empty");
        let error = SceneLibrary::load(dir.path()).expect_err("空目录必须报错");
        assert!(error.contains("没有场景索引"), "错误文案不对：{error}");
    }

    #[test]
    fn reports_broken_index_json() {
        let dir = TempDir::new("broken");
        dir.write_index(r#"{"version": 1, "scenes": "#);
        let error = SceneLibrary::load(dir.path()).expect_err("坏 JSON 必须报错");
        assert!(
            error.contains("场景索引"),
            "错误文案应带「场景索引」：{error}"
        );
    }

    #[test]
    fn rejects_an_index_for_another_product() {
        let dir = TempDir::new("product");
        dir.write_index(&tiny_index_json(PRODUCT_ID_A106, &["a.jpg", "b.jpg"]));
        let error = SceneLibrary::load(dir.path()).expect_err("型号不符必须报错");
        assert!(error.contains("A160"), "错误文案应提到 A160：{error}");
        assert!(
            error.contains(&PRODUCT_ID_A160.to_string()),
            "错误文案应带上 A160 的 product_id：{error}"
        );
    }

    #[test]
    fn reports_a_missing_directory() {
        let dir = TempDir::new("absent");
        let missing = dir.path().join("nope");
        let error = SceneLibrary::load(&missing).expect_err("不存在的目录必须报错");
        assert!(error.contains("不存在"), "错误文案不对：{error}");
    }

    #[test]
    fn counts_present_files_and_missing_samples() {
        let dir = TempDir::new("counts");
        dir.write_index(&tiny_index_json(
            PRODUCT_ID_A160,
            &["one.jpg", "two.jpg", "three.jpg", "four.jpg"],
        ));
        dir.write("one.jpg", b"1");
        dir.write("two.jpg", b"2");
        dir.write("previews/one.jpg.png", b"png");

        let library = SceneLibrary::load(dir.path()).expect("索引与两个资源文件应当能加载");
        assert_eq!(library.scene_count(), 4);
        assert_eq!(library.present_count(), 2);
        assert_eq!(library.missing_count(), 2);
        assert_eq!(library.preview_count(), 1);
        let sample: Vec<&str> = library
            .missing_sample()
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(
            sample,
            ["three.jpg", "four.jpg"],
            "示例应按官方顺序取缺失文件"
        );
        assert!(library.has_file("one.jpg"));
        assert!(!library.has_file("three.jpg"));
        assert!(library.has_preview("one.jpg"));
        assert!(!library.has_preview("two.jpg"));
        assert!(library
            .preview_path("one.jpg")
            .ends_with("previews/one.jpg.png"));
    }

    #[test]
    fn picks_the_only_index_json_in_the_directory() {
        let dir = TempDir::new("discover");
        dir.write(
            "my-index.json",
            tiny_index_json(PRODUCT_ID_A160, &["a.jpg"]).as_bytes(),
        );
        dir.write("readme.txt", b"not an index");
        let library = SceneLibrary::load(dir.path()).expect("唯一的 *index*.json 应当被采用");
        assert_eq!(library.scene_count(), 1);
        assert!(library.index_path().ends_with("my-index.json"));
    }

    #[test]
    fn rejects_ambiguous_index_files() {
        let dir = TempDir::new("ambiguous");
        let json = tiny_index_json(PRODUCT_ID_A160, &["a.jpg"]);
        dir.write("first-index.json", json.as_bytes());
        dir.write("second-index.json", json.as_bytes());
        let error = SceneLibrary::load(dir.path()).expect_err("两份索引必须报错");
        assert!(error.contains("无法确定"), "错误文案不对：{error}");
    }
}
