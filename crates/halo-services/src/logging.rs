//! 日志：文件滚动 2 MB × 3 + UI 环缓冲 2000 行（计划 M0 验收）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
