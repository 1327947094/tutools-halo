//! 分发开关：只读本地 assets/distribution.json，不含任何联网更新/上报（计划 §8.1）。
//!
//! 规格：reports/spec_infra.md §2。与 Python 原版的偏离（见 docs/steps/F19-packaging.md）：
//! 本项目红线禁止联网更新与安装上报，所以 self_update / install_reporting 缺省即 false；
//! Store 渠道只做一致性校验并返回「不支持」语义，不实现 MSIX。

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// 配置文件名，相对 assets 目录。
pub const CONFIG_FILE_NAME: &str = "distribution.json";

/// 分发渠道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    /// 官网安装包。
    #[default]
    Website,
    /// Microsoft Store 安装包。
    MicrosoftStore,
}

impl Channel {
    /// JSON 里的字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Website => "website",
            Self::MicrosoftStore => "microsoft-store",
        }
    }
}

/// 开机启动方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartupMethod {
    /// HKCU Run 键（halo-win 的 startup 模块）。
    #[default]
    Registry,
    /// MSIX StartupTask；本重写未实现，只做配置校验。
    MsixStartupTask,
}

impl StartupMethod {
    /// JSON 里的字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registry => "registry",
            Self::MsixStartupTask => "msix-startup-task",
        }
    }
}

/// 配置校验失败的具体原因（Display 为中文，可直接进日志）。
#[derive(Debug)]
pub enum DistributionError {
    /// 文件存在但读不出来（权限、非 UTF-8……）。
    Read {
        /// 出问题的配置文件。
        path: PathBuf,
        /// 底层 IO 错误。
        source: std::io::Error,
    },
    /// 不是合法 JSON。
    InvalidJson {
        /// 出问题的配置文件。
        path: PathBuf,
        /// 底层解析错误。
        source: serde_json::Error,
    },
    /// 顶层不是 JSON 对象。
    NotObject,
    /// channel 不是已知字面量。
    UnknownChannel(String),
    /// startup_method 不是已知字面量。
    UnknownStartupMethod(String),
    /// 开关不是布尔值（0 / 1 / "true" 一律非法）。
    NotBool {
        /// 字段名。
        field: &'static str,
        /// 实际 JSON 值。
        value: String,
    },
    /// Store 渠道启用了只属于官网安装的开关。
    StoreSwitchConflict {
        /// 冲突字段。
        field: &'static str,
    },
    /// Store 渠道的开机启动方式不是 msix-startup-task。
    StoreStartupConflict,
}

impl fmt::Display for DistributionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(f, "无法读取发布渠道配置：{}（{source}）", path.display())
            }
            Self::InvalidJson { path, source } => {
                write!(
                    f,
                    "发布渠道配置不是合法 JSON：{}（{source}）",
                    path.display()
                )
            }
            Self::NotObject => write!(f, "发布渠道配置必须是 JSON 对象"),
            Self::UnknownChannel(value) => write!(
                f,
                "不支持的分发渠道：{value}（只能是 website 或 microsoft-store）"
            ),
            Self::UnknownStartupMethod(value) => write!(
                f,
                "不支持的开机启动方式：{value}（只能是 registry 或 msix-startup-task）"
            ),
            Self::NotBool { field, value } => {
                write!(f, "发布渠道配置 {field} 必须是布尔值（实际为 {value}）")
            }
            Self::StoreSwitchConflict { field } => {
                write!(f, "Microsoft Store 渠道不能启用 {field}")
            }
            Self::StoreStartupConflict => {
                write!(
                    f,
                    "Microsoft Store 渠道的开机启动方式必须是 msix-startup-task"
                )
            }
        }
    }
}

impl std::error::Error for DistributionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::InvalidJson { source, .. } => Some(source),
            Self::NotObject
            | Self::UnknownChannel(_)
            | Self::UnknownStartupMethod(_)
            | Self::NotBool { .. }
            | Self::StoreSwitchConflict { .. }
            | Self::StoreStartupConflict => None,
        }
    }
}

/// 本地分发特性；运行期只读。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DistributionFeatures {
    /// 分发渠道。
    pub channel: Channel,
    /// 是否提供自更新。本项目恒为 false（红线），字段只为配置兼容保留。
    pub self_update: bool,
    /// 是否上报安装统计。本项目恒为 false（红线），字段只为配置兼容保留。
    pub install_reporting: bool,
    /// 设置页是否显示应用内卸载入口。
    pub in_app_uninstall: bool,
    /// 开机启动方式。
    pub startup_method: StartupMethod,
}

impl DistributionFeatures {
    /// 官网渠道默认值：不更新、不上报、显示卸载入口、走注册表自启。
    pub const fn website() -> Self {
        Self {
            channel: Channel::Website,
            self_update: false,
            install_reporting: false,
            in_app_uninstall: true,
            startup_method: StartupMethod::Registry,
        }
    }

    /// 是否 Store 渠道。
    pub const fn is_store(&self) -> bool {
        matches!(self.channel, Channel::MicrosoftStore)
    }

    /// 设置页是否显示应用内卸载入口。
    pub const fn show_uninstall(&self) -> bool {
        self.in_app_uninstall
    }

    /// 开机自启是否可用：本重写未实现 MSIX StartupTask，只有注册表方式可用。
    pub const fn autostart_supported(&self) -> bool {
        matches!(self.startup_method, StartupMethod::Registry)
    }
}

impl Default for DistributionFeatures {
    fn default() -> Self {
        Self::website()
    }
}

/// 读取并校验 assets_dir/distribution.json。
///
/// 参数是资源目录（打包后即 exe 同级的 assets/），不是配置文件本身。
/// 文件不存在时按 spec §2.3 静默降级为官网默认值（Ok），其余问题返回具体原因。
pub fn load_checked(assets_dir: &Path) -> Result<DistributionFeatures, DistributionError> {
    let path = assets_dir.join(CONFIG_FILE_NAME);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DistributionFeatures::default());
        }
        Err(source) => return Err(DistributionError::Read { path, source }),
    };
    parse(&path, &raw)
}

/// 同 load_checked，但失败时打一行诊断到 stderr 并返回官网默认值：绝不 panic，绝不把错误抛给 UI。
pub fn load(assets_dir: &Path) -> DistributionFeatures {
    match load_checked(assets_dir) {
        Ok(features) => features,
        Err(error) => {
            eprintln!("[distribution] 发布渠道配置无效，已降级为官网默认值：{error}");
            DistributionFeatures::default()
        }
    }
}

fn parse(path: &Path, raw: &str) -> Result<DistributionFeatures, DistributionError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|source| DistributionError::InvalidJson {
            path: path.to_path_buf(),
            source,
        })?;
    let Value::Object(map) = value else {
        return Err(DistributionError::NotObject);
    };

    let channel = match map.get("channel") {
        None | Some(Value::Null) => Channel::Website,
        Some(Value::String(raw)) => match raw.trim() {
            "website" => Channel::Website,
            "microsoft-store" => Channel::MicrosoftStore,
            other => return Err(DistributionError::UnknownChannel(other.to_string())),
        },
        Some(other) => return Err(DistributionError::UnknownChannel(other.to_string())),
    };

    let startup_method = match map.get("startup_method") {
        None | Some(Value::Null) => StartupMethod::Registry,
        Some(Value::String(raw)) => match raw.trim() {
            "registry" => StartupMethod::Registry,
            "msix-startup-task" => StartupMethod::MsixStartupTask,
            other => return Err(DistributionError::UnknownStartupMethod(other.to_string())),
        },
        Some(other) => return Err(DistributionError::UnknownStartupMethod(other.to_string())),
    };

    let self_update = read_bool(&map, "self_update", false)?;
    let install_reporting = read_bool(&map, "install_reporting", false)?;
    let in_app_uninstall = read_bool(&map, "in_app_uninstall", channel == Channel::Website)?;

    if channel == Channel::MicrosoftStore {
        for (field, enabled) in [
            ("self_update", self_update),
            ("install_reporting", install_reporting),
            ("in_app_uninstall", in_app_uninstall),
        ] {
            if enabled {
                return Err(DistributionError::StoreSwitchConflict { field });
            }
        }
        if startup_method != StartupMethod::MsixStartupTask {
            return Err(DistributionError::StoreStartupConflict);
        }
    }

    Ok(DistributionFeatures {
        channel,
        self_update,
        install_reporting,
        in_app_uninstall,
        startup_method,
    })
}

fn read_bool(
    map: &Map<String, Value>,
    field: &'static str,
    default: bool,
) -> Result<bool, DistributionError> {
    match map.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(other) => Err(DistributionError::NotBool {
            field,
            value: other.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// 临时 assets 目录；Drop 时整棵删掉。
    struct TempAssets {
        dir: PathBuf,
    }

    impl TempAssets {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock is after the unix epoch")
                .as_nanos();
            // 不用 %TEMP%：受限环境下写不进去；target/ 里建的是构建产物，测试结束即删。
            let base = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("target")
                .join("distribution-test-tmp");
            let dir = base.join(format!("{}-{nanos}-{tag}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("create temp assets dir");
            Self { dir }
        }

        fn with_json(tag: &str, body: &str) -> Self {
            let assets = Self::new(tag);
            std::fs::write(assets.path(), body).expect("write distribution.json");
            assets
        }

        fn path(&self) -> PathBuf {
            self.dir.join(CONFIG_FILE_NAME)
        }

        fn load(&self) -> Result<DistributionFeatures, DistributionError> {
            load_checked(&self.dir)
        }
    }

    impl Drop for TempAssets {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const WEBSITE_JSON: &str = r#"{
        "channel": "website",
        "self_update": false,
        "install_reporting": false,
        "in_app_uninstall": true,
        "startup_method": "registry"
    }"#;

    const STORE_JSON: &str = r#"{
        "channel": "microsoft-store",
        "self_update": false,
        "install_reporting": false,
        "in_app_uninstall": false,
        "startup_method": "msix-startup-task"
    }"#;

    #[test]
    fn missing_file_degrades_to_website_defaults() {
        let assets = TempAssets::new("missing");
        assert!(!assets.path().exists());

        let checked = assets.load().expect("缺失文件必须静默降级而不是报错");
        assert_eq!(checked, DistributionFeatures::website());
        assert_eq!(checked.channel, Channel::Website);
        assert!(checked.show_uninstall());
        assert_eq!(load(&assets.dir), DistributionFeatures::website());
    }

    #[test]
    fn valid_website_config_loads() {
        let assets = TempAssets::with_json("website", WEBSITE_JSON);
        let features = assets.load().expect("合法官网配置应通过校验");

        assert_eq!(features.channel, Channel::Website);
        assert_eq!(features.channel.as_str(), "website");
        assert!(!features.self_update);
        assert!(!features.install_reporting);
        assert!(features.in_app_uninstall);
        assert!(features.show_uninstall());
        assert_eq!(features.startup_method, StartupMethod::Registry);
        assert!(!features.is_store());
        assert!(features.autostart_supported());
    }

    #[test]
    fn valid_store_config_loads() {
        let assets = TempAssets::with_json("store-ok", STORE_JSON);
        let features = assets.load().expect("合法 Store 配置应通过校验");

        assert_eq!(features.channel, Channel::MicrosoftStore);
        assert_eq!(features.channel.as_str(), "microsoft-store");
        assert!(features.is_store());
        assert!(!features.show_uninstall());
        assert_eq!(features.startup_method, StartupMethod::MsixStartupTask);
        assert_eq!(features.startup_method.as_str(), "msix-startup-task");
        assert!(!features.autostart_supported());
    }

    #[test]
    fn unknown_channel_reports_the_value() {
        let assets = TempAssets::with_json("channel-bad", r#"{"channel": "sideload"}"#);
        let error = assets.load().expect_err("非法渠道必须报错");
        match &error {
            DistributionError::UnknownChannel(value) => assert_eq!(value, "sideload"),
            other => panic!("期望 UnknownChannel，实际 {other:?}"),
        }
        assert!(error.to_string().contains("不支持的分发渠道"), "{}", error);
    }

    #[test]
    fn non_string_channel_is_rejected() {
        let assets = TempAssets::with_json("channel-number", r#"{"channel": 42}"#);
        let error = assets.load().expect_err("渠道不是字符串也必须报错");
        assert!(matches!(error, DistributionError::UnknownChannel(_)));
    }

    #[test]
    fn unknown_startup_method_is_rejected() {
        let assets = TempAssets::with_json(
            "startup-bad",
            r#"{"channel": "website", "startup_method": "task-scheduler"}"#,
        );
        let error = assets.load().expect_err("非法启动方式必须报错");
        match &error {
            DistributionError::UnknownStartupMethod(value) => assert_eq!(value, "task-scheduler"),
            other => panic!("期望 UnknownStartupMethod，实际 {other:?}"),
        }
        assert!(
            error.to_string().contains("不支持的开机启动方式"),
            "{}",
            error
        );
    }

    #[test]
    fn non_bool_switch_is_rejected() {
        let numbers = TempAssets::with_json("bool-number", r#"{"self_update": 1}"#);
        let error = numbers.load().expect_err("数字 1 不是布尔值");
        match error {
            DistributionError::NotBool { field, value } => {
                assert_eq!(field, "self_update");
                assert_eq!(value, "1");
            }
            other => panic!("期望 NotBool，实际 {other:?}"),
        }

        let strings = TempAssets::with_json("bool-string", r#"{"install_reporting": "true"}"#);
        let error = strings.load().expect_err("字符串 \"true\" 不是布尔值");
        assert!(matches!(
            error,
            DistributionError::NotBool {
                field: "install_reporting",
                ..
            }
        ));

        let zero = TempAssets::with_json("bool-zero", r#"{"in_app_uninstall": 0}"#);
        assert!(matches!(
            zero.load(),
            Err(DistributionError::NotBool { .. })
        ));
    }

    #[test]
    fn store_cannot_enable_website_switches() {
        let assets = TempAssets::with_json(
            "store-self-update",
            r#"{"channel": "microsoft-store", "self_update": true, "startup_method": "msix-startup-task"}"#,
        );
        let error = assets.load().expect_err("Store 渠道不能自更新");
        match error {
            DistributionError::StoreSwitchConflict { field } => assert_eq!(field, "self_update"),
            other => panic!("期望 StoreSwitchConflict，实际 {other:?}"),
        }

        let reporting = TempAssets::with_json(
            "store-reporting",
            r#"{"channel": "microsoft-store", "install_reporting": true, "startup_method": "msix-startup-task"}"#,
        );
        assert!(matches!(
            reporting.load(),
            Err(DistributionError::StoreSwitchConflict {
                field: "install_reporting"
            })
        ));

        let uninstall = TempAssets::with_json(
            "store-uninstall",
            r#"{"channel": "microsoft-store", "in_app_uninstall": true, "startup_method": "msix-startup-task"}"#,
        );
        assert!(matches!(
            uninstall.load(),
            Err(DistributionError::StoreSwitchConflict {
                field: "in_app_uninstall"
            })
        ));
    }

    #[test]
    fn store_requires_msix_startup() {
        // startup_method 缺省是 registry，因此这条同时覆盖「默认值 + Store 冲突」。
        let assets = TempAssets::with_json("store-registry", r#"{"channel": "microsoft-store"}"#);
        let error = assets.load().expect_err("Store 渠道不能走注册表自启");
        assert!(matches!(error, DistributionError::StoreStartupConflict));
        assert!(error.to_string().contains("msix-startup-task"), "{}", error);
    }

    #[test]
    fn store_defaults_turn_switches_off() {
        let assets = TempAssets::with_json(
            "store-defaults",
            r#"{"channel": "microsoft-store", "startup_method": "msix-startup-task"}"#,
        );
        let features = assets.load().expect("Store 缺省开关应取 false");
        assert!(!features.self_update);
        assert!(!features.install_reporting);
        assert!(!features.in_app_uninstall);
        assert!(!features.show_uninstall());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let assets = TempAssets::with_json(
            "unknown-fields",
            r#"{"channel": "website", "future_flag": true, "nested": {"a": 1}}"#,
        );
        let features = assets.load().expect("未知字段必须忽略而不是报错");
        assert_eq!(features.channel, Channel::Website);
        assert!(features.show_uninstall());
    }

    #[test]
    fn invalid_json_is_reported_with_the_path() {
        let assets = TempAssets::with_json("bad-json", "{ \"channel\": ");
        let error = assets.load().expect_err("坏 JSON 必须报错");
        assert!(matches!(error, DistributionError::InvalidJson { .. }));
        let text = error.to_string();
        assert!(text.contains("不是合法 JSON"), "{text}");
        assert!(text.contains(CONFIG_FILE_NAME), "{text}");
    }

    #[test]
    fn non_object_json_is_rejected() {
        let assets = TempAssets::with_json("array", "[1, 2]");
        assert!(matches!(assets.load(), Err(DistributionError::NotObject)));
    }

    #[test]
    fn load_never_panics_on_any_error() {
        let assets = TempAssets::with_json("garbage", r#"{"channel": 42, "self_update": []}"#);
        // load 是给 UI 用的：任何错误都只打诊断，然后回落到官网默认值。
        let features = load(&assets.dir);
        assert_eq!(features, DistributionFeatures::website());
        assert!(features.show_uninstall());
    }
}
