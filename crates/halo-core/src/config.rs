//! 应用配置：数据目录解析、默认值、归一化、原子读写与损坏文件备份。
//!
//! 本轮按用户决定「允许新版重写格式」：不再实现 v1→v5 五级迁移链，
//! 只保留版本号写入与未知键丢弃，读不懂的旧文件走默认值并备份。

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{HaloError, HaloResult};
use crate::protocol::constants::model;

/// 当前 schema 版本。
pub const SETTINGS_VERSION: i64 = 5;
pub const DEFAULT_FONT_FAMILY: &str = "Microsoft YaHei UI";
pub const DEFAULT_FONT_SCALE_PERCENT: i64 = 110;
pub const FONT_WEIGHT_PRESETS: [i64; 3] = [50, 100, 300];

/// 数据目录环境变量（仍是旧名 HALO_LYRICS）。
pub const DATA_DIR_ENV: &str = "HALO_LYRICS_DATA_DIR";

/// 设置文件大小上限：正常设置只有几 KB，超过这个数按损坏处理
/// （备份为 settings.broken.json 并回退默认值），免得异常文件吃满内存。
pub const MAX_SETTINGS_BYTES: usize = 1024 * 1024;

/// 解析数据目录：环境变量 → LOCALAPPDATA/APPDATA → 家目录兜底。
pub fn app_data_dir(env: &dyn EnvAccess) -> PathBuf {
    if let Some(value) = env.var(DATA_DIR_ENV) {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    let base = env.var("LOCALAPPDATA").or_else(|| env.var("APPDATA"));
    match base {
        Some(base) => PathBuf::from(base).join("Tutools-Halo"),
        None => PathBuf::from(env.home()).join(".tutools-halo"),
    }
}

/// 环境变量与家目录的最小抽象，便于单测。
pub trait EnvAccess {
    fn var(&self, key: &str) -> Option<String>;
    fn home(&self) -> String;
}

/// 进程环境。
pub struct ProcessEnv;

impl EnvAccess for ProcessEnv {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn home(&self) -> String {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string())
    }
}

/// 默认歌词目录候选（不检查存在性）。
pub fn default_lrc_directories(env: &dyn EnvAccess) -> Vec<String> {
    let home = env.home();
    let mut out: Vec<String> = Vec::new();
    let mut push = |path: PathBuf| {
        let text = path.to_string_lossy().to_string();
        if !text.trim().is_empty() && !out.contains(&text) {
            out.push(text);
        }
    };
    push(PathBuf::from(&home).join("Music"));
    push(PathBuf::from(&home).join("Downloads"));
    if let Some(appdata) = env.var("APPDATA") {
        push(
            PathBuf::from(&appdata)
                .join("lx-music-desktop")
                .join("LxDatas"),
        );
        push(
            PathBuf::from(&appdata)
                .join("Tencent")
                .join("QQMusic")
                .join("Lyric"),
        );
    }
    if let Some(local) = env.var("LOCALAPPDATA") {
        push(
            PathBuf::from(&local)
                .join("Netease")
                .join("CloudMusic")
                .join("Cache")
                .join("Lyric"),
        );
    }
    out
}

fn parse_number(value: Option<&serde_json::Value>) -> Option<f64> {
    match value {
        Some(serde_json::Value::Number(n)) => n.as_f64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn as_bool(value: Option<&serde_json::Value>) -> Option<bool> {
    value.and_then(|v| v.as_bool())
}

fn as_str(value: Option<&serde_json::Value>) -> Option<String> {
    value.and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn as_i64(value: Option<&serde_json::Value>) -> Option<i64> {
    match value {
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 字体缩放：就近取整后夹到 [80,125]。
pub fn normalize_font_scale(value: f64) -> i64 {
    let percent = (value + 0.5).floor() as i64;
    percent.clamp(80, 125)
}

/// 字体字重：就近吸附到 (50,100,300)，等距取较小档。
pub fn normalize_font_weight(value: f64) -> i64 {
    let mut best = FONT_WEIGHT_PRESETS[0];
    for preset in FONT_WEIGHT_PRESETS {
        let current = (preset - value as i64).abs();
        let incumbent = (best - value as i64).abs();
        if current < incumbent || (current == incumbent && preset < best) {
            best = preset;
        }
    }
    best
}

/// 设备设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSettings {
    pub vid: i64,
    pub pid: i64,
    pub selection_id: String,
    pub auto_connect: bool,
    pub reconnect_seconds: f64,
    pub text_color: String,
    pub text_layout: String,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            vid: crate::protocol::constants::EDIFIER_VID as i64,
            pid: model::PIXELBAR_PRO as i64,
            selection_id: String::new(),
            auto_connect: true,
            reconnect_seconds: 2.0,
            text_color: "white".to_string(),
            text_layout: "center".to_string(),
        }
    }
}

/// 歌词设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricsSettings {
    pub source: String,
    pub offset_ms: i64,
    pub show_progress: bool,
    pub lrc_directories: Vec<String>,
    #[serde(default)]
    pub veyrasub_url: String,
    pub lxmusic_port: u16,
    /// 概览页「同步控制」勾选框（原版 set_sync_enabled 的持久化位）。
    pub sync_enabled: bool,
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            source: "windows".to_string(),
            offset_ms: 0,
            show_progress: false,
            lrc_directories: default_lrc_directories(&ProcessEnv),
            veyrasub_url: String::new(),
            lxmusic_port: 23330,
            sync_enabled: true,
        }
    }
}

/// 窗口设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowSettings {
    pub width: i64,
    pub height: i64,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub close_to_tray: bool,
    pub confirm_close: bool,
    pub font_scale_percent: i64,
    pub font_family: String,
    pub custom_font_file: String,
    pub font_weight_percent: i64,
    /// 关闭时强杀冲突播放器：保留但默认关闭（计划 D3）。
    pub terminate_conflict_players: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 820,
            x: None,
            y: None,
            close_to_tray: true,
            confirm_close: true,
            font_scale_percent: DEFAULT_FONT_SCALE_PERCENT,
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            custom_font_file: String::new(),
            font_weight_percent: 100,
            terminate_conflict_players: false,
        }
    }
}

/// 外观设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceSettings {
    pub scene_preview_directory: String,
    pub artwork_mode: String,
    pub custom_artwork_file: String,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            scene_preview_directory: String::new(),
            artwork_mode: "player".to_string(),
            custom_artwork_file: String::new(),
        }
    }
}

/// 顶层设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub device: DeviceSettings,
    pub lyrics: LyricsSettings,
    pub window: WindowSettings,
    pub appearance: AppearanceSettings,
    pub start_with_windows: bool,
    pub minimize_on_start: bool,
    pub version: i64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            device: DeviceSettings::default(),
            lyrics: LyricsSettings::default(),
            window: WindowSettings::default(),
            appearance: AppearanceSettings::default(),
            start_with_windows: false,
            minimize_on_start: false,
            version: SETTINGS_VERSION,
        }
    }
}

impl AppSettings {
    /// 从 JSON 映射构造：未知键丢弃，类型错误回退默认值。
    pub fn from_value(data: &serde_json::Value) -> Self {
        let mut settings = AppSettings::default();
        let Some(object) = data.as_object() else {
            return settings;
        };
        if let Some(device) = object.get("device").and_then(|v| v.as_object()) {
            let d = &mut settings.device;
            // USB VID/PID 是 16 位数，越界值夹回合法区间。
            d.vid = as_i64(device.get("vid")).unwrap_or(d.vid).clamp(0, 0xFFFF);
            d.pid = as_i64(device.get("pid")).unwrap_or(d.pid).clamp(0, 0xFFFF);
            if let Some(selection) = as_str(device.get("selection_id")) {
                if selection.len() <= 16384 {
                    d.selection_id = selection;
                }
            }
            d.auto_connect = as_bool(device.get("auto_connect")).unwrap_or(d.auto_connect);
            if let Some(seconds) = parse_number(device.get("reconnect_seconds")) {
                // 字符串形态能解析出 NaN/inf；非有限值保留默认值，
                // 有限值夹到 [0.5, 60]（下限是重连线程的最小间隔，上限对齐设置页）。
                if seconds.is_finite() {
                    d.reconnect_seconds = seconds.clamp(0.5, 60.0);
                }
            }
            d.text_color = as_str(device.get("text_color")).unwrap_or_else(|| d.text_color.clone());
            d.text_layout =
                as_str(device.get("text_layout")).unwrap_or_else(|| d.text_layout.clone());
        }
        if let Some(lyrics) = object.get("lyrics").and_then(|v| v.as_object()) {
            let l = &mut settings.lyrics;
            l.source = as_str(lyrics.get("source")).unwrap_or_else(|| l.source.clone());
            l.veyrasub_url = as_str(lyrics.get("veyrasub_url")).unwrap_or_default();
            // 与 controller.set_lyric_offset 的 ±10 s 夹取对齐。
            l.offset_ms = as_i64(lyrics.get("offset_ms"))
                .unwrap_or(l.offset_ms)
                .clamp(-10_000, 10_000);
            l.show_progress = as_bool(lyrics.get("show_progress")).unwrap_or(l.show_progress);
            if let Some(list) = lyrics.get("lrc_directories").and_then(|v| v.as_array()) {
                l.lrc_directories = list
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .take(128)
                    .collect();
            }
            if let Some(port) = as_i64(lyrics.get("lxmusic_port")) {
                l.lxmusic_port = port.clamp(1, u16::MAX as i64) as u16;
            }
            if let Some(enabled) = lyrics.get("sync_enabled").and_then(|v| v.as_bool()) {
                l.sync_enabled = enabled;
            }
        }
        if let Some(window) = object.get("window").and_then(|v| v.as_object()) {
            let w = &mut settings.window;
            w.width = as_i64(window.get("width"))
                .unwrap_or(w.width)
                .clamp(320, 16_384);
            w.height = as_i64(window.get("height"))
                .unwrap_or(w.height)
                .clamp(240, 16_384);
            w.x = as_i64(window.get("x")).map(|value| value.clamp(-32_768, 32_768));
            w.y = as_i64(window.get("y")).map(|value| value.clamp(-32_768, 32_768));
            w.close_to_tray = as_bool(window.get("close_to_tray")).unwrap_or(w.close_to_tray);
            w.confirm_close = as_bool(window.get("confirm_close")).unwrap_or(w.confirm_close);
            if let Some(scale) = parse_number(window.get("font_scale_percent")) {
                w.font_scale_percent = normalize_font_scale(scale);
            }
            w.font_family =
                as_str(window.get("font_family")).unwrap_or_else(|| w.font_family.clone());
            w.custom_font_file = as_str(window.get("custom_font_file"))
                .unwrap_or_else(|| w.custom_font_file.clone());
            if let Some(weight) = parse_number(window.get("font_weight_percent")) {
                w.font_weight_percent = normalize_font_weight(weight);
            }
            w.terminate_conflict_players =
                as_bool(window.get("terminate_conflict_players")).unwrap_or(false);
        }
        if let Some(appearance) = object.get("appearance").and_then(|v| v.as_object()) {
            let a = &mut settings.appearance;
            a.scene_preview_directory = as_str(appearance.get("scene_preview_directory"))
                .unwrap_or_else(|| a.scene_preview_directory.clone());
            a.artwork_mode =
                as_str(appearance.get("artwork_mode")).unwrap_or_else(|| a.artwork_mode.clone());
            a.custom_artwork_file = as_str(appearance.get("custom_artwork_file"))
                .unwrap_or_else(|| a.custom_artwork_file.clone());
        }
        settings.start_with_windows =
            as_bool(object.get("start_with_windows")).unwrap_or(settings.start_with_windows);
        settings.minimize_on_start =
            as_bool(object.get("minimize_on_start")).unwrap_or(settings.minimize_on_start);
        settings.version = SETTINGS_VERSION;
        settings
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

/// 设置存储：读 / 写 / 损坏改名 / 原子替换。
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("settings.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读取设置；文件缺失、损坏或半截都回退默认值。
    ///
    /// 损坏文件会被改名为 settings.broken.json 后保留现场（计划 M0 验收）。
    pub fn load(&self) -> AppSettings {
        // 限量读：超过 MAX_SETTINGS_BYTES 按损坏处理（备份 + 默认值），
        // 不把异常大的文件整份读进内存。
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return AppSettings::default()
            }
            Err(err) => {
                log::warn!(target: "halo::config", "读取设置失败：{err}");
                return AppSettings::default();
            }
        };
        let mut bytes = Vec::new();
        if let Err(err) = file
            .take(MAX_SETTINGS_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
        {
            log::warn!(target: "halo::config", "读取设置失败：{err}");
            return AppSettings::default();
        }
        if bytes.len() > MAX_SETTINGS_BYTES {
            log::warn!(
                target: "halo::config",
                "设置文件异常大（超过 {} 字节），回退默认值",
                MAX_SETTINGS_BYTES
            );
            self.backup_broken();
            return AppSettings::default();
        }
        // 必须是 JSON 对象；非法 UTF-8、语法错误、数组等一律备份并回退默认值。
        match serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes) {
            Ok(object) => AppSettings::from_value(&serde_json::Value::Object(object)),
            Err(err) => {
                log::warn!(target: "halo::config", "设置文件损坏，回退默认值：{err}");
                self.backup_broken();
                AppSettings::default()
            }
        }
    }

    fn backup_broken(&self) {
        let mut broken = self.path.with_file_name("settings.broken.json");
        let mut index = 1;
        while broken.try_exists().unwrap_or(false) {
            broken = self
                .path
                .with_file_name(format!("settings.broken.{index}.json"));
            index += 1;
        }
        if let Err(err) = std::fs::rename(&self.path, &broken) {
            log::warn!(target: "halo::config", "备份损坏设置失败：{err}");
        }
    }

    /// 原子写入：先写临时文件再替换。
    pub fn save(&self, settings: &AppSettings) -> HaloResult<()> {
        let mut settings = settings.clone();
        settings.version = SETTINGS_VERSION;
        let text = serde_json::to_string_pretty(&settings)
            .map_err(|err| HaloError::Config(format!("序列化设置失败：{err}")))?;
        write_atomic(&self.path, text.as_bytes())
            .map_err(|err| HaloError::Config(format!("写入设置文件失败：{err}")))
    }
}

/// 同目录独占创建，避免并发保存或上次异常退出留下的临时文件互相覆盖。
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (tmp, mut file) = loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("json.{}.{id}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let written = file.write_all(bytes);
    drop(file);
    let result = written.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
