//! QQ 音乐本地 QRC 歌词缓存（原版 `players/qqmusic.py::QqLyricCache`）。
//!
//! QQ 音乐把在线歌词缓存在本地 `.qrc` 文件里，命名形如
//! `{歌手} - {歌名} - {时长秒} - {专辑}_qm.qrc`。这里做三件事：
//!
//! 1. 发现缓存目录：APPDATA / LOCALAPPDATA 下的固定候选，加上 QQ 音乐自己写在
//!    `WebkitCachePath.ini` / `CachePath.ini` 里的路径（以及由它派生的子目录）；
//! 2. 递归扫描 `.qrc`：扫描间隔 5 s（时钟可注入），绝不拖慢 0.9 s 的播放器轮询；
//! 3. 按「规范化后的歌名 + 歌手」匹配，命中后解码成 LRC 并按路径缓存结果。
//!
//! 目录不存在、文件被占用、解码失败都只是「没命中」，不返回错误、绝不 panic。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

use crate::qqmusic::{qrc, qrc_to_lrc};
use crate::support::{decode_text, normalize_identity};
use crate::throttle::{monotonic_clock, ClockFn};

/// 两次目录扫描之间的最短间隔（秒）。播放器轮询 0.9 s，扫描必须节流。
pub const SCAN_INTERVAL_SECONDS: f64 = 5.0;

/// 文件名里的时长与快照时长允许的误差（毫秒）；超出视为不同版本，不参与匹配。
pub const DURATION_TOLERANCE_MS: i64 = 2_000;

/// 扫描深度上限：已知布局都是平铺的；限制深度避免误扫进巨大的音乐库目录。
const MAX_SCAN_DEPTH: u32 = 2;

/// QRC 文件名后缀：`_qm` 是正文歌词，其余是同源的变体（优先级更低）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrcKind {
    /// `_qm.qrc`：正文歌词（优先）。
    Primary,
    /// `_qmts.qrc`。
    Timestamped,
    /// `_qmRoma.qrc`。
    Romanized,
}

impl QrcKind {
    fn bonus(self) -> i32 {
        match self {
            Self::Primary => 30,
            Self::Timestamped => 10,
            Self::Romanized => 0,
        }
    }
}

/// 一个可用的 QRC 缓存文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrcEntry {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// 文件名里的时长（秒）；文件名不带时长段时为 `None`。
    pub duration_seconds: Option<i64>,
    pub kind: QrcKind,
    title_norm: String,
    artist_norm: String,
}

impl QrcEntry {
    /// 给一个候选打分；`None` 表示不是目标曲目。
    fn score(&self, title_norm: &str, artist_norm: &str, duration_ms: i64) -> Option<i32> {
        if self.title_norm != title_norm {
            return None;
        }
        let mut score = 60;
        if !artist_norm.is_empty() {
            if self.artist_norm.is_empty() {
                score -= 5;
            } else if self.artist_norm == artist_norm {
                score += 20;
            } else {
                // 同名不同歌手：别人的翻唱，不能拿来当这首的歌词。
                return None;
            }
        }
        if let (Some(seconds), true) = (self.duration_seconds, duration_ms > 0) {
            let diff = (seconds * 1_000 - duration_ms).abs();
            if diff > DURATION_TOLERANCE_MS {
                return None;
            }
            score += 15;
        }
        Some(score + self.kind.bonus())
    }
}

/// `.qrc` 目录扫描器 + 解码结果缓存。
pub struct QrcCache {
    clock: ClockFn,
    directories: Vec<PathBuf>,
    state: Mutex<CacheState>,
}

#[derive(Default)]
struct CacheState {
    entries: Vec<QrcEntry>,
    scanned_at: Option<f64>,
    /// 按路径缓存解码结果；`None` 表示读过但解不出歌词（含 IO 失败）。
    lyrics: HashMap<PathBuf, Option<String>>,
}

impl QrcCache {
    /// 用真实时钟 + 默认目录（APPDATA / ini / USERPROFILE）构造。
    pub fn new(clock: ClockFn) -> Self {
        Self::with_directories(clock, default_directories())
    }

    /// 指定目录构造（单测用；也允许调用方注入额外目录）。
    pub fn with_directories(clock: ClockFn, directories: Vec<PathBuf>) -> Self {
        Self {
            clock,
            directories,
            state: Mutex::new(CacheState::default()),
        }
    }

    pub fn directories(&self) -> &[PathBuf] {
        &self.directories
    }

    /// 立刻重扫一遍（忽略 5 s 节流），返回当前看到的条目。诊断/测试用。
    pub fn rescan(&self) -> Vec<QrcEntry> {
        let mut state = self.state.lock();
        state.scanned_at = Some((self.clock)());
        state.entries = scan_directories(&self.directories);
        state.entries.clone()
    }

    /// 找最匹配的缓存文件（不读文件内容）。
    pub fn find(&self, title: &str, artist: &str, duration_ms: i64) -> Option<QrcEntry> {
        if title.trim().is_empty() {
            return None;
        }
        let title_norm = normalize_identity(title);
        if title_norm.is_empty() {
            return None;
        }
        let artist_norm = normalize_identity(artist);
        let mut state = self.state.lock();
        self.refresh(&mut state);
        let mut best: Option<(i32, &QrcEntry)> = None;
        for entry in &state.entries {
            let Some(score) = entry.score(&title_norm, &artist_norm, duration_ms) else {
                continue;
            };
            let better = match best {
                None => true,
                Some((best_score, best_entry)) => {
                    score > best_score || (score == best_score && entry.path < best_entry.path)
                }
            };
            if better {
                best = Some((score, entry));
            }
        }
        best.map(|(_, entry)| entry.clone())
    }

    /// 解码并转成 LRC；没命中、读失败、解不出来都返回 `None`。
    pub fn load_lrc(&self, title: &str, artist: &str, duration_ms: i64) -> Option<String> {
        let entry = self.find(title, artist, duration_ms)?;
        let mut state = self.state.lock();
        if let Some(cached) = state.lyrics.get(&entry.path) {
            return cached.clone();
        }
        let decoded = decode_entry(&entry);
        state.lyrics.insert(entry.path, decoded.clone());
        decoded
    }

    /// 到点了就重扫；扫描结果为空也照样记时间，避免目录暂时不可读时每个 tick 都扫盘。
    fn refresh(&self, state: &mut CacheState) {
        let now = (self.clock)();
        if let Some(scanned_at) = state.scanned_at {
            if now - scanned_at < SCAN_INTERVAL_SECONDS {
                return;
            }
        }
        state.scanned_at = Some(now);
        state.entries = scan_directories(&self.directories);
    }
}

impl Default for QrcCache {
    fn default() -> Self {
        Self::new(monotonic_clock())
    }
}

/// 读一个 `.qrc` 并转 LRC；任何失败都返回 `None`。
fn decode_entry(entry: &QrcEntry) -> Option<String> {
    let raw = std::fs::read(&entry.path).ok()?;
    let xml = qrc::decrypt(&raw).ok()?;
    qrc_to_lrc(&xml)
}

fn scan_directories(directories: &[PathBuf]) -> Vec<QrcEntry> {
    let mut entries = Vec::new();
    for directory in directories {
        scan_directory(directory, 0, &mut entries);
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries.dedup_by(|left, right| left.path == right.path);
    entries
}

fn scan_directory(directory: &Path, depth: u32, entries: &mut Vec<QrcEntry>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(directory) else {
        return;
    };
    for item in read_dir.flatten() {
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            scan_directory(&item.path(), depth + 1, entries);
        } else if file_type.is_file() {
            if let Some(entry) = entry_from_path(&item.path()) {
                entries.push(entry);
            }
        }
    }
}

/// 文件名 → 条目；不是 QRC 歌词缓存命名就返回 `None`。
fn entry_from_path(path: &Path) -> Option<QrcEntry> {
    let extension = path.extension()?;
    if !extension.eq_ignore_ascii_case("qrc") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.trim();
    let (base, kind) = split_kind_suffix(stem)?;
    let (artist, title, album, duration_seconds) = split_file_stem(base)?;
    if title.is_empty() {
        return None;
    }
    Some(QrcEntry {
        path: path.to_path_buf(),
        title_norm: normalize_identity(&title),
        artist_norm: normalize_identity(&artist),
        title,
        artist,
        album,
        duration_seconds,
        kind,
    })
}

/// 去掉 `_qmRoma` / `_qmts` / `_qm` 后缀。
fn split_kind_suffix(stem: &str) -> Option<(&str, QrcKind)> {
    const SUFFIXES: [(&str, QrcKind); 3] = [
        ("_qmRoma", QrcKind::Romanized),
        ("_qmts", QrcKind::Timestamped),
        ("_qm", QrcKind::Primary),
    ];
    for (suffix, kind) in SUFFIXES {
        if let Some(base) = stem.strip_suffix(suffix) {
            let base = base.trim_end();
            if !base.is_empty() {
                return Some((base, kind));
            }
        }
    }
    None
}

/// 拆 `{歌手} - {歌名} - {时长} - {专辑}`。
///
/// 时长段取第一个「下标 >= 2 且是纯数字」的片段：前面是歌名、后面是专辑，
/// 这样歌名或专辑里带 ` - ` 都能保留。没有时长段时按两段式「歌手 - 歌名」
/// 或三段式「歌手 - 歌名 - 专辑」兜底；单段则整串当歌名。
fn split_file_stem(base: &str) -> Option<(String, String, String, Option<i64>)> {
    let tokens: Vec<&str> = base.split(" - ").map(str::trim).collect();
    if tokens.is_empty() || tokens[0].is_empty() {
        return None;
    }
    let seconds = |value: &str| -> Option<i64> {
        if !value.is_empty() && value.len() <= 6 && value.bytes().all(|byte| byte.is_ascii_digit())
        {
            value.parse().ok()
        } else {
            None
        }
    };
    if let Some(index) = (2..tokens.len()).find(|&index| seconds(tokens[index]).is_some()) {
        let title = tokens[1..index].join(" - ");
        if title.is_empty() {
            return None;
        }
        let album = if index + 1 < tokens.len() {
            tokens[index + 1..].join(" - ")
        } else {
            String::new()
        };
        return Some((tokens[0].to_string(), title, album, seconds(tokens[index])));
    }
    match tokens.len() {
        1 => Some((String::new(), tokens[0].to_string(), String::new(), None)),
        2 => Some((
            tokens[0].to_string(),
            tokens[1].to_string(),
            String::new(),
            None,
        )),
        _ => {
            let album = tokens[tokens.len() - 1].to_string();
            let title = tokens[1..tokens.len() - 1].join(" - ");
            if title.is_empty() {
                return None;
            }
            Some((tokens[0].to_string(), title, album, None))
        }
    }
}

/// 默认缓存目录（原版 `QqLyricCache._configured_directories`）。
///
/// 顺序：APPDATA 固定候选 → APPDATA 的 ini 派生 → LOCALAPPDATA 固定候选 → LOCALAPPDATA
/// 的 ini 派生 → USERPROFILE 的两个兜底目录。去重但不排序（稳定顺序便于取证）。
pub fn default_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    for variable in ["APPDATA", "LOCALAPPDATA"] {
        let Some(root) = std::env::var_os(variable).map(PathBuf::from) else {
            continue;
        };
        let tencent = root.join("Tencent").join("QQMusic");
        for relative in [
            "QQMusicLyricNew",
            "Lyric",
            "Cache/QQMusicLyricNew",
            "QQMusic",
        ] {
            push_unique(&mut directories, tencent.join(relative));
        }
        for ini_name in ["WebkitCachePath.ini", "CachePath.ini"] {
            let ini_path = tencent.join(ini_name);
            let Ok(raw) = std::fs::read(&ini_path) else {
                continue;
            };
            let text = decode_text(&raw);
            for directory in derive_directories_from_ini(&text, ini_path.parent()) {
                push_unique(&mut directories, directory);
            }
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        push_unique(
            &mut directories,
            profile
                .join("Documents")
                .join("Tencent Files")
                .join("QQMusic"),
        );
        push_unique(&mut directories, profile.join("Music").join("QQMusic"));
    }
    directories.retain(|path| !path.as_os_str().is_empty());
    directories
}

/// 解析一个 ini 文本里的 `Path` / `CachePath` / `LyricPath`，并派生 QQ 音乐实际使用的目录。
///
/// 纯函数（只依赖传入的文本与 ini 所在目录），便于用字符串单测覆盖：
/// 引号、注释、相对路径、重复项都在这里处理。环境变量展开见一例子函数。
pub fn derive_directories_from_ini(text: &str, ini_parent: Option<&Path>) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with('#')
            || line.starts_with('[')
        {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !matches!(
            key.trim().to_ascii_lowercase().as_str(),
            "path" | "cachepath" | "lyricpath"
        ) {
            continue;
        }
        let Some(configured) = parse_ini_path(value, ini_parent) else {
            continue;
        };
        // 原版派生规则：配置目录本身、它的 QQMusicLyricNew / Lyric 子目录，
        // 以及上一级的 QQMusicLyricNew（本机实测歌词落在这一层）。
        push_unique(&mut directories, configured.join("QQMusicLyricNew"));
        push_unique(&mut directories, configured.join("Lyric"));
        push_unique(&mut directories, configured.clone());
        if let Some(parent) = configured.parent() {
            push_unique(&mut directories, parent.join("QQMusicLyricNew"));
        }
    }
    directories
}

fn parse_ini_path(value: &str, ini_parent: Option<&Path>) -> Option<PathBuf> {
    let value = strip_quotes(value.trim());
    let expanded = expand_variables(value);
    let expanded = expanded.trim();
    if expanded.is_empty() {
        return None;
    }
    let path = PathBuf::from(expanded);
    if path.is_absolute() {
        return Some(path);
    }
    match ini_parent {
        Some(parent) => Some(parent.join(path)),
        None => Some(path),
    }
}

fn strip_quotes(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[quote.len_utf8()..value.len() - quote.len_utf8()];
        }
    }
    value
}

/// 展开 `%VAR%` 与 `$VAR` / `${VAR}`；变量不存在时原样保留（与 os.path.expandvars 一致）。
fn expand_variables(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let variable = match bytes[index] {
            b'%' => percent_variable(&value[index..]),
            b'$' => dollar_variable(&value[index..]),
            _ => None,
        };
        if let Some((name, length)) = variable {
            match std::env::var(&name) {
                Ok(replacement) => output.push_str(&replacement),
                Err(_) => output.push_str(&value[index..index + length]),
            }
            index += length;
            continue;
        }
        let Some(ch) = value[index..].chars().next() else {
            break;
        };
        output.push(ch);
        index += ch.len_utf8();
    }
    output
}

fn percent_variable(value: &str) -> Option<(String, usize)> {
    let rest = value.strip_prefix('%')?;
    let close = rest.find('%')?;
    let name = &rest[..close];
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    Some((name.to_string(), close + 2))
}

fn dollar_variable(value: &str) -> Option<(String, usize)> {
    let rest = value.strip_prefix('$')?;
    if let Some(braced) = rest.strip_prefix('{') {
        let close = braced.find('}')?;
        let name = &braced[..close];
        if name.is_empty() {
            return None;
        }
        return Some((name.to_string(), close + 3));
    }
    let length = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    if length == 0 {
        return None;
    }
    Some((rest[..length].to_string(), length + 1))
}

/// 大小写不敏感去重（Windows 路径），保持插入顺序。
fn push_unique(directories: &mut Vec<PathBuf>, path: PathBuf) {
    let key = path_to_key(&path);
    if key.is_empty() {
        return;
    }
    if directories
        .iter()
        .any(|existing| path_to_key(existing) == key)
    {
        return;
    }
    directories.push(path);
}

fn path_to_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    /// 真实样本（3403 字节，黄子弘凡 - 女鞋 (Live)）。文件内容才是歌词，文件名只影响匹配。
    const NVXIE_QRC: &[u8] = include_bytes!("../testdata/qrc/nvxie_qm.qrc");

    /// 每个测试独占一个 scratch 目录，Drop 时删除。
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let index = COUNTER.fetch_add(1, Ordering::SeqCst);
            // 本机沙箱不允许 cargo 子进程写 %TEMP%（AccessDenied），放到 crate 的 target 下。
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("qrc-cache-tests")
                .join(format!("{}-{index}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path)
                .unwrap_or_else(|error| panic!("临时目录 {path:?} 应能创建: {error}"));
            Self { path }
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.path.join(name);
            std::fs::write(&path, bytes).expect("临时文件应能写入");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// 可手动推进的假时钟（毫秒存 u64，避免浮点累积误差）。
    fn fake_clock() -> (ClockFn, Arc<AtomicU64>) {
        let millis = Arc::new(AtomicU64::new(0));
        let handle = Arc::clone(&millis);
        let clock: ClockFn = Arc::new(move || handle.load(Ordering::SeqCst) as f64 / 1000.0);
        (clock, millis)
    }

    fn cache_for(directory: &Path) -> (QrcCache, Arc<AtomicU64>) {
        let (clock, millis) = fake_clock();
        let cache = QrcCache::with_directories(clock, vec![directory.to_path_buf()]);
        (cache, millis)
    }

    #[test]
    fn filename_parses_artist_title_duration_album_and_kind() {
        let entry = entry_from_path(Path::new(
            "黄子弘凡 - 女鞋 (Live) - 242 - 音乐缘计划3 第2期_qm.qrc",
        ))
        .expect("应识别为 QRC 歌词缓存");
        assert_eq!(entry.artist, "黄子弘凡");
        assert_eq!(entry.title, "女鞋 (Live)");
        assert_eq!(entry.album, "音乐缘计划3 第2期");
        assert_eq!(entry.duration_seconds, Some(242));
        assert_eq!(entry.kind, QrcKind::Primary);

        let romanized =
            entry_from_path(Path::new("A - 歌 - 200 - 专辑_qmRoma.qrc")).expect("_qmRoma 应识别");
        assert_eq!(romanized.kind, QrcKind::Romanized);
        assert_eq!(romanized.title, "歌");
        let timestamped =
            entry_from_path(Path::new("A - 歌 - 200 - 专辑_qmts.qrc")).expect("_qmts 应识别");
        assert_eq!(timestamped.kind, QrcKind::Timestamped);

        // 没有后缀 / 不是 .qrc：都不当成歌词缓存。
        assert!(entry_from_path(Path::new("A - 歌 - 200 - 专辑.qrc")).is_none());
        assert!(entry_from_path(Path::new("A - 歌 - 200 - 专辑_qm.txt")).is_none());

        // 两段式按「歌手 - 歌名」解析（缓存里偶尔会有没有时长段的文件）。
        let short = entry_from_path(Path::new("A - 歌_qm.qrc")).expect("两段式应识别");
        assert_eq!(short.artist, "A");
        assert_eq!(short.title, "歌");
        assert_eq!(short.duration_seconds, None);

        // 单段文件名仍可识别（只按整串歌名匹配）。
        let plain = entry_from_path(Path::new("某首歌_qm.qrc")).expect("单段歌名应识别");
        assert_eq!(plain.title, "某首歌");
        assert_eq!(plain.artist, "");
        assert_eq!(plain.duration_seconds, None);
    }

    #[test]
    fn matching_prefers_primary_suffix_and_duration() {
        let temp = TempDir::new();
        temp.write("A - 歌 - 200 - 专辑_qmRoma.qrc", NVXIE_QRC);
        temp.write("A - 歌 - 200 - 专辑_qmts.qrc", NVXIE_QRC);
        let preferred = temp.write("A - 歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        temp.write("B - 歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        temp.write("A - 别的歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        temp.write("A - 歌 - 300 - 专辑_qm.qrc", NVXIE_QRC);
        let (cache, _) = cache_for(&temp.path);

        let hit = cache.find("歌", "A", 200_000).expect("应命中");
        assert_eq!(hit.path, preferred, "_qm 应优先于 _qmts / _qmRoma");
        assert_eq!(hit.kind, QrcKind::Primary);

        let other = cache.find("歌", "B", 200_000).expect("应命中 B 的缓存");
        assert_eq!(other.path, temp.path.join("B - 歌 - 200 - 专辑_qm.qrc"));

        // 时长 300 s 的快照只认 300 s 的文件（200 s 的按「时长不符」排除）。
        let long = cache.find("歌", "A", 300_000).expect("应命中 300 s 的文件");
        assert_eq!(long.path, temp.path.join("A - 歌 - 300 - 专辑_qm.qrc"));

        // 三个文件的时长都和 900 s 差得远 → 宁可不给歌词，也不贴错版本的词。
        assert_eq!(cache.find("歌", "A", 900_000), None);
        assert_eq!(cache.find("歌", "C", 200_000), None, "歌手不匹配不能命中");
        assert_eq!(cache.find("不存在的歌", "A", 200_000), None);
        assert_eq!(cache.find("   ", "A", 0), None, "空歌名直接不命中");
    }

    #[test]
    fn load_lrc_decodes_fixture_and_caches_by_path() {
        let temp = TempDir::new();
        let path = temp.write("A - 歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        let (cache, _) = cache_for(&temp.path);

        let lrc = cache.load_lrc("歌", "A", 200_000).expect("应解出 LRC");
        let lines: Vec<&str> = lrc.lines().collect();
        assert_eq!(lines.len(), 46, "与原版一致：正文 32 行 + 14 行元数据");
        assert_eq!(
            lines.first().copied(),
            Some("[00:00.000]女鞋 (Live) - 黄子弘凡")
        );

        let cached = cache.state.lock().lyrics.get(&path).cloned();
        assert_eq!(cached, Some(Some(lrc.clone())), "解码结果应按路径缓存");

        assert_eq!(
            cache.load_lrc("歌", "A", 200_000).as_deref(),
            Some(lrc.as_str()),
            "第二次应直接命中缓存"
        );

        // 损坏文件：返回 None，不 panic。
        temp.write("A - 坏 - 100 - 专辑_qm.qrc", b"not a qrc file");
        assert_eq!(cache.load_lrc("坏", "A", 100_000), None);

        // 目录不存在：同样只是 None。
        let (missing, _) = cache_for(Path::new("D:/definitely-missing-halo-qrc"));
        assert_eq!(missing.load_lrc("歌", "A", 200_000), None);
    }

    #[test]
    fn scan_is_throttled_to_five_seconds() {
        let temp = TempDir::new();
        let (cache, millis) = cache_for(&temp.path);
        assert_eq!(
            cache.find("迟到", "A", 200_000),
            None,
            "第一次扫描时目录是空的"
        );

        let path = temp.write("A - 迟到 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        millis.fetch_add(4_999, Ordering::SeqCst);
        assert_eq!(cache.find("迟到", "A", 200_000), None, "5 s 内不应重扫");
        millis.fetch_add(1, Ordering::SeqCst);
        assert_eq!(
            cache.find("迟到", "A", 200_000).map(|entry| entry.path),
            Some(path),
            "到点后应重扫并命中"
        );
    }

    #[test]
    fn ini_derivation_strips_quotes_and_resolves_relative_paths() {
        let parent = Path::new("C:/Users/u/AppData/Roaming/Tencent/QQMusic");
        let derived = derive_directories_from_ini(
            "; 注释行\n[WebkitCache]\nCachePath=\"rel/cache\"\nOther=D:/ignored\n",
            Some(parent),
        );
        let configured = parent.join("rel/cache");
        assert_eq!(
            derived,
            vec![
                configured.join("QQMusicLyricNew"),
                configured.join("Lyric"),
                configured.clone(),
                parent.join("rel").join("QQMusicLyricNew"),
            ]
        );
    }

    #[test]
    fn ini_derivation_accepts_lyric_path_and_deduplicates() {
        let parent = Path::new("C:/ini");
        let derived =
            derive_directories_from_ini("Path=rel/cache\nLyricPath=rel/cache\n", Some(parent));
        let configured = parent.join("rel/cache");
        assert_eq!(
            derived,
            vec![
                configured.join("QQMusicLyricNew"),
                configured.join("Lyric"),
                configured.clone(),
                parent.join("rel").join("QQMusicLyricNew"),
            ],
            "两个键指向同一目录时只派生一次"
        );
    }

    /// 真实 ini 是反斜杠路径；Path 解析与分隔符无关，这里用正斜杠避免测试里的转义噪音。
    #[cfg(windows)]
    #[test]
    fn ini_derivation_keeps_absolute_paths_on_windows() {
        let derived = derive_directories_from_ini(
            "[WebkitCache]\nPath=D:/QQMusicCache/WebkitCache\n",
            Some(Path::new("C:/Users/u/AppData/Roaming/Tencent/QQMusic")),
        );
        assert_eq!(
            derived,
            vec![
                PathBuf::from("D:/QQMusicCache/WebkitCache/QQMusicLyricNew"),
                PathBuf::from("D:/QQMusicCache/WebkitCache/Lyric"),
                PathBuf::from("D:/QQMusicCache/WebkitCache"),
                PathBuf::from("D:/QQMusicCache/QQMusicLyricNew"),
            ]
        );
    }

    #[test]
    fn variable_expansion_is_lenient() {
        assert_eq!(expand_variables("100%"), "100%");
        assert_eq!(expand_variables("%__HALO_MISSING__%"), "%__HALO_MISSING__%");
        assert_eq!(expand_variables("plain/path"), "plain/path");
        if let Ok(path) = std::env::var("PATH") {
            assert_eq!(expand_variables("%PATH%"), path);
            assert_eq!(expand_variables("${PATH}"), path);
        }
    }

    #[test]
    fn default_directories_are_absolute_and_deduplicated() {
        let directories = default_directories();
        assert!(
            directories.iter().all(|path| path.is_absolute()),
            "默认目录应是绝对路径: {directories:?}"
        );
        let mut keys: Vec<String> = directories.iter().map(|path| path_to_key(path)).collect();
        let before = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), before, "默认目录不应重复: {directories:?}");
    }

    /// 存在性守卫：本机有 QQ 歌词缓存时，至少扫得出一个 .qrc 且能解出一首 LRC；
    /// 没有缓存目录（CI / 别的机器）时直接跳过。
    #[test]
    fn real_machine_cache_directory_has_decodable_qrc() {
        let directories = default_directories();
        let Some(directory) = directories
            .iter()
            .find(|path| path.ends_with("QQMusicLyricNew") && path.is_dir())
        else {
            println!("跳过：本机没有 QQMusicLyricNew 目录（候选 {directories:?}）");
            return;
        };
        let (cache, _) = cache_for(directory);
        let entries = cache.rescan();
        println!(
            "qrc cache directory: {directory:?}，.qrc 文件数={}",
            entries.len()
        );
        assert!(!entries.is_empty(), "目录里应至少一个 .qrc: {directory:?}");
        let decoded = entries.iter().take(20).find_map(decode_entry);
        match &decoded {
            Some(lrc) => println!(
                "qrc cache decoded: lines={} first={:?}",
                lrc.lines().count(),
                lrc.lines().next()
            ),
            None => println!("前 20 个文件都没解出歌词"),
        }
        assert!(decoded.is_some(), "至少一个 .qrc 应能解出 LRC");
    }

    /// 本机真实样本：默认目录里应能按「女鞋 (Live) / 黄子弘凡 / 242.674 s」命中并解码。
    #[test]
    #[ignore = "需要本机 QQ 音乐歌词缓存（D:\\QQMusicCache\\QQMusicLyricNew）"]
    fn real_machine_qrc_cache_finds_nvxie() {
        let directories = default_directories();
        println!("qrc cache directories: {directories:#?}");
        let cache = QrcCache::new(monotonic_clock());
        match cache.load_lrc("女鞋 (Live)", "黄子弘凡", 242_674) {
            Some(lrc) => {
                let lines: Vec<&str> = lrc.lines().collect();
                println!(
                    "qrc cache hit: lines={} first={:?}",
                    lines.len(),
                    lines.first()
                );
                assert_eq!(lines.len(), 46);
                assert_eq!(
                    lines.first().copied(),
                    Some("[00:00.000]女鞋 (Live) - 黄子弘凡")
                );
            }
            None => panic!("默认目录里没有命中女鞋 (Live)：{directories:#?}"),
        }
    }
}
