//! 日志：文件滚动 2 MB × 3 + UI 环缓冲 2000 行（计划 M0 验收）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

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
    lines: Mutex<Vec<String>>,
}

impl LogRing {
    pub fn push(&self, line: String) {
        let mut guard = self.lines.lock();
        guard.push(line);
        if guard.len() > UI_RING_LINES {
            let excess = guard.len() - UI_RING_LINES;
            guard.drain(0..excess);
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines.lock().clone()
    }

    pub fn clear(&self) {
        self.lines.lock().clear();
    }
}

/// 滚动写盘器。
#[derive(Debug)]
pub struct RollingFile {
    path: PathBuf,
    ring: Arc<LogRing>,
}

impl RollingFile {
    pub fn new(path: PathBuf, ring: Arc<LogRing>) -> Self {
        Self { path, ring }
    }

    /// 追加一行；超过上限时滚动 halo.log → halo.log.1 → ...
    pub fn append(&self, line: &str) -> std::io::Result<()> {
        self.ring.push(line.to_string());
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let current_len = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if current_len + line.len() as u64 + 1 > MAX_FILE_BYTES {
            self.roll()?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    fn roll(&self) -> std::io::Result<()> {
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
        Ok(())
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
                    .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("log") || path.to_string_lossy().contains(".log."))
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

    fn flush(&self) {}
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
}

