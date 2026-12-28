//! 日志：文件滚动 2 MB × 3 + UI 环缓冲 2000 行（计划 M0 验收）。

use std::collections::{HashMap, VecDeque};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use log::{LevelFilter, Log, Metadata, Record};
use parking_lot::Mutex;

/// 单个日志文件上限。
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// 保留的备份数量。
pub const MAX_BACKUPS: usize = 3;
/// UI 环缓冲行数。
pub const UI_RING_LINES: usize = 2000;

/// UI 端可消费的日志环。
#[derive(Debug, Default)]
pub struct LogRing {
    lines: Mutex<VecDeque<String>>,
}

impl LogRing {
    pub fn push(&self, line: String) {
        let mut guard = self.lines.lock();
        guard.push_back(line);
        while guard.len() > UI_RING_LINES {
            guard.pop_front();
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines.lock().iter().cloned().collect()
    }

    pub fn clear(&self) {
        self.lines.lock().clear();
    }
}

/// 滚动写盘器：句柄常开、自记当前文件长度，每行只剩一次带缓冲写 + flush。
///
/// 同一路径的多个实例共享同一份内部状态（main 的全局 logger 与 controller
/// 各持一个 `RollingFile` 指向同一个 halo.log）：若各开各的句柄，滚动
/// rename 之后另一个实例会继续写进已被改名的备份文件。共享后多实例
/// 语义与旧的「每行重开」一致，滚动也只发生一次。
#[derive(Debug)]
pub struct RollingFile {
    path: PathBuf,
    ring: Arc<LogRing>,
    inner: Arc<Mutex<RollingInner>>,
}

/// 常开句柄与自记长度；`writer` 为 `None` 表示尚未打开或出错后待重开。
#[derive(Debug, Default)]
struct RollingInner {
    writer: Option<BufWriter<std::fs::File>>,
    len: u64,
}

/// 路径 → 共享状态的注册表（弱引用，实例全释放后自动失效）。
fn shared_inners() -> &'static Mutex<HashMap<PathBuf, Weak<Mutex<RollingInner>>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<RollingInner>>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

impl RollingFile {
    pub fn new(path: PathBuf, ring: Arc<LogRing>) -> Self {
        let inner = {
            let mut registry = shared_inners().lock();
            // 顺手清掉已失效的弱引用，注册表不随路径数无限涨。
            registry.retain(|_, weak| weak.strong_count() > 0);
            match registry.get(&path).and_then(Weak::upgrade) {
                Some(existing) => existing,
                None => {
                    let fresh = Arc::new(Mutex::new(RollingInner::default()));
                    registry.insert(path.clone(), Arc::downgrade(&fresh));
                    fresh
                }
            }
        };
        Self { path, ring, inner }
    }

    /// 追加一行；超过上限时滚动 halo.log → halo.log.1 → ...
    pub fn append(&self, line: &str) -> std::io::Result<()> {
        self.ring.push(line.to_string());
        let mut inner = self.inner.lock();
        if inner.writer.is_none() {
            self.open(&mut inner)?;
        }
        if inner.len + line.len() as u64 + 1 > MAX_FILE_BYTES {
            self.roll(&mut inner)?;
        }
        let result = match inner.writer.as_mut() {
            Some(writer) => writeln!(writer, "{line}").and_then(|()| writer.flush()),
            None => Ok(()),
        };
        match result {
            Ok(()) => {
                inner.len += line.len() as u64 + 1;
                Ok(())
            }
            Err(err) => {
                // 写失败就丢弃句柄：下一行重开并按文件实际长度重新计数。
                inner.writer = None;
                Err(err)
            }
        }
    }

    /// 打开（或重开）日志文件并按实际长度初始化计数。
    fn open(&self, inner: &mut RollingInner) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        inner.len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        inner.writer = Some(BufWriter::new(file));
        Ok(())
    }

    /// 刷出缓冲（每行 append 已 flush，这里供 `Log::flush` 用）。
    pub fn flush(&self) {
        if let Some(writer) = self.inner.lock().writer.as_mut() {
            let _ = writer.flush();
        }
    }

    fn roll(&self, inner: &mut RollingInner) -> std::io::Result<()> {
        // 先关句柄再 rename（Windows 上开着的文件改名不可靠），滚完重开新文件。
        inner.writer = None;
        for index in (1..=MAX_BACKUPS).rev() {
            let from = self.backup_path(index - 1);
            let to = self.backup_path(index);
            if from.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
        if self.path.exists() {
            let _ = std::fs::rename(&self.path, self.backup_path(0));
        }
        // 重开新文件（rename 失败时则续写旧文件，open 会按实际长度计数）。
        self.open(inner)
    }

    fn backup_path(&self, index: usize) -> PathBuf {
        if index == 0 {
            return self.path.with_extension("log.1");
        }
        PathBuf::from(format!("{}.{}", self.path.display(), index))
    }

    /// 现存日志文件列表（含备份），供测试与设置页展示。
    pub fn list_files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension().and_then(|e| e.to_str()) == Some("log")
                            || path.to_string_lossy().contains(".log.")
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    }
}

/// 全局 logger：把 log facade 的每一行写进同一个滚动文件，并同步进 UI 环。
///
/// 行格式沿用既有的 `[info] ...`（main 与 controller 手写的日志同格式），
/// 所以 UI 日志页与 grep 验收不需要区分来源；不带时间戳是为了不引日期库。
pub struct HaloLogger {
    file: RollingFile,
    level: LevelFilter,
}

impl HaloLogger {
    pub fn new(path: PathBuf, ring: Arc<LogRing>, level: LevelFilter) -> Self {
        Self {
            file: RollingFile::new(path, ring),
            level,
        }
    }

    /// 按 log 级别写一行；写盘失败不 panic（日志不能反过来弄崩应用）。
    pub fn write(&self, level: log::Level, args: std::fmt::Arguments<'_>) -> std::io::Result<()> {
        let prefix = match level {
            log::Level::Error => "[error]",
            log::Level::Warn => "[warn]",
            log::Level::Info => "[info]",
            log::Level::Debug => "[debug]",
            log::Level::Trace => "[trace]",
        };
        self.file.append(&format!("{prefix} {args}"))
    }
}

impl Log for HaloLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let _ = self.write(record.level(), *record.args());
    }

    fn flush(&self) {
        self.file.flush();
    }
}

static GLOBAL: OnceLock<HaloLogger> = OnceLock::new();

/// 安装全局日志（进程内只能装一次）。返回 false 表示已经装过。
///
/// 必须在创建工作线程与 controller 之前调用，否则早期的 log 行会被丢弃。
pub fn install(path: PathBuf, ring: Arc<LogRing>, level: LevelFilter) -> bool {
    let logger = GLOBAL.get_or_init(|| HaloLogger::new(path, ring, level));
    log::set_max_level(level);
    log::set_logger(logger).is_ok()
}

/// 全局日志是否已安装。
pub fn installed() -> bool {
    GLOBAL.get().is_some()
}

#[cfg(test)]
mod logger_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.subsec_nanos())
            .unwrap_or(0);
        // 测试目录必须落在工作区内的 target/ 下：本机沙箱只允许被测进程写工作区，
        // 写 %TEMP% 会拿到 PermissionDenied（已实测，见 docs/steps/F05-logging.md）。
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-logs")
            .join(format!("{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn facade_writes_the_same_line_to_file_and_ring() {
        let dir = temp_dir("facade");
        let ring = Arc::new(LogRing::default());
        let logger = HaloLogger::new(dir.join("halo.log"), ring.clone(), LevelFilter::Info);
        let record = Record::builder()
            .args(format_args!("测试 42"))
            .level(log::Level::Info)
            .target("halo-test")
            .build();
        logger.log(&record);
        let text = std::fs::read_to_string(dir.join("halo.log")).expect("日志文件必须存在");
        assert_eq!(text.trim(), "[info] 测试 42");
        assert_eq!(ring.snapshot(), vec!["[info] 测试 42".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn facade_filters_below_the_configured_level() {
        let dir = temp_dir("level");
        let ring = Arc::new(LogRing::default());
        let logger = HaloLogger::new(dir.join("halo.log"), ring.clone(), LevelFilter::Info);
        let record = Record::builder()
            .args(format_args!("调试点"))
            .level(log::Level::Debug)
            .target("halo-test")
            .build();
        logger.log(&record);
        assert!(ring.snapshot().is_empty(), "debug 行不该进 Info 级别日志");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ring_keeps_only_the_newest_lines_in_order() {
        let ring = LogRing::default();
        for index in 0..UI_RING_LINES + 5 {
            ring.push(format!("line-{index}"));
        }
        let snapshot = ring.snapshot();
        assert_eq!(snapshot.len(), UI_RING_LINES);
        assert_eq!(snapshot.first().map(String::as_str), Some("line-5"));
        assert_eq!(
            snapshot.last().map(String::as_str),
            Some(format!("line-{}", UI_RING_LINES + 4).as_str())
        );
    }

    #[test]
    fn two_instances_on_one_path_share_the_handle_across_a_roll() {
        let dir = temp_dir("shared");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("halo.log");
        let first = RollingFile::new(path.clone(), Arc::new(LogRing::default()));
        let second = RollingFile::new(path.clone(), Arc::new(LogRing::default()));

        // 一行撑爆上限：写进去之后，下一行（来自另一个实例）必须触发滚动，
        // 且滚动之后两个实例都写新文件，而不是已改名的备份。
        let huge = "x".repeat(MAX_FILE_BYTES as usize);
        first.append(&huge).expect("写大行");
        second.append("after-roll").expect("滚动后写");
        first.append("still-current").expect("旧实例继续写");

        let current = std::fs::read_to_string(&path).expect("读当前日志");
        assert_eq!(current, "after-roll\nstill-current\n");
        let backup = std::fs::read_to_string(dir.join("halo.log.1")).expect("读备份日志");
        assert_eq!(backup.len(), huge.len() + 1);
        drop(first);
        drop(second);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
