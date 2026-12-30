//! 配置归一化、损坏文件备份与场景存储（计划 §6.2）。

use std::path::PathBuf;

use halo_core::config::{
    normalize_font_scale, normalize_font_weight, AppSettings, EnvAccess, SettingsStore,
    DEFAULT_FONT_SCALE_PERCENT, MAX_SETTINGS_BYTES, SETTINGS_VERSION,
};
use halo_core::scene_restore::{parse_saved_scene, SavedScene, SceneRestoreStore};
use serde_json::json;

/// 测试用临时目录：放在 Cargo 给的 `target/tmp`，而不是系统 `%TEMP%`。
///
/// 两个理由：① 本宿主的安全沙箱不让 cargo 派生的测试进程在 `%TEMP%` 下建目录
/// （`拒绝访问。 (os error 5)`），而 `target/tmp` 可写；② 测试不再依赖机器环境，
/// 换一台机器行为一致。
fn scratch_dir(tag: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{tag}-{}", std::process::id()))
}

struct FakeEnv {
    vars: Vec<(String, String)>,
}

impl EnvAccess for FakeEnv {
    fn var(&self, key: &str) -> Option<String> {
        self.vars
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    }

    fn home(&self) -> String {
        "C:/Users/tester".to_string()
    }
}

#[test]
fn font_scale_clamps_to_80_125() {
    assert_eq!(normalize_font_scale(60.0), 80);
    assert_eq!(normalize_font_scale(400.0), 125);
    assert_eq!(normalize_font_scale(110.4), 110);
    assert_eq!(normalize_font_scale(110.6), 111);
}

#[test]
fn font_weight_snaps_to_presets() {
    assert_eq!(normalize_font_weight(125.0), 100);
    assert_eq!(normalize_font_weight(200.0), 100);
    assert_eq!(normalize_font_weight(225.0), 300);
    assert_eq!(normalize_font_weight(10.0), 50);
}

#[test]
fn settings_roundtrip_and_unknown_keys_dropped() {
    let value = json!({
        "device": { "pid": 41312, "selection_id": "abc", "unknown": 1 },
        "lyrics": { "offset_ms": 250 },
        "window": { "font_scale_percent": 300, "font_weight_percent": 225 },
        "unknown_top": true
    });
    let settings = AppSettings::from_value(&value);
    assert_eq!(settings.device.pid, 41312);
    assert_eq!(settings.device.selection_id, "abc");
    assert_eq!(settings.lyrics.offset_ms, 250);
    assert_eq!(settings.window.font_scale_percent, 125);
    assert_eq!(settings.window.font_weight_percent, 300);
    assert_eq!(settings.version, SETTINGS_VERSION);
    let text = serde_json::to_string(&settings).unwrap();
    assert!(!text.contains("unknown_top"));
}

#[test]
fn default_font_scale_matches_original() {
    let settings = AppSettings::default();
    assert_eq!(
        settings.window.font_scale_percent,
        DEFAULT_FONT_SCALE_PERCENT
    );
    assert!(!settings.window.terminate_conflict_players);
}

#[test]
fn app_data_dir_prefers_env_then_localappdata() {
    let env = FakeEnv {
        vars: vec![("HALO_LYRICS_DATA_DIR".into(), "D:/data".into())],
    };
    assert_eq!(
        halo_core::config::app_data_dir(&env),
        PathBuf::from("D:/data")
    );

    let env = FakeEnv {
        vars: vec![
            ("LOCALAPPDATA".into(), "C:/Local".into()),
            ("APPDATA".into(), "C:/Roaming".into()),
        ],
    };
    assert_eq!(
        halo_core::config::app_data_dir(&env),
        PathBuf::from("C:/Local").join("Tutools-Halo")
    );
}

#[test]
fn broken_settings_are_backed_up_and_defaults_returned() {
    let dir = scratch_dir("halo-cfg");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), "{ this is not json").unwrap();
    let store = SettingsStore::new(&dir);
    let settings = store.load();
    assert_eq!(settings.version, SETTINGS_VERSION);
    assert!(dir.join("settings.broken.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oversized_settings_are_backed_up_and_defaults_returned() {
    let dir = scratch_dir("halo-cfg-oversized");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 内容本身是合法 JSON，但体积超过上限，仍按损坏处理。
    let padding = " ".repeat(MAX_SETTINGS_BYTES);
    std::fs::write(dir.join("settings.json"), format!("{{}}{padding}")).unwrap();
    let store = SettingsStore::new(&dir);
    let settings = store.load();
    assert_eq!(settings.version, SETTINGS_VERSION);
    assert!(dir.join("settings.broken.json").exists());
    assert!(!dir.join("settings.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn numeric_settings_are_clamped_to_sane_ranges() {
    let value = json!({
        "device": { "vid": -1, "pid": 999_999, "reconnect_seconds": "NaN" },
        "lyrics": { "offset_ms": 999_999, "lxmusic_port": 0 },
        "window": { "width": -5, "height": 999_999, "x": 999_999, "y": -999_999 }
    });
    let settings = AppSettings::from_value(&value);
    assert_eq!(settings.device.vid, 0);
    assert_eq!(settings.device.pid, 0xFFFF);
    assert_eq!(settings.device.reconnect_seconds, 2.0, "NaN 应保留默认值");
    assert_eq!(settings.lyrics.offset_ms, 10_000);
    assert_eq!(settings.lyrics.lxmusic_port, 1);
    assert_eq!(settings.window.width, 320);
    assert_eq!(settings.window.height, 16_384);
    assert_eq!(settings.window.x, Some(32_768));
    assert_eq!(settings.window.y, Some(-32_768));

    let value = json!({ "device": { "reconnect_seconds": 3600 } });
    assert_eq!(
        AppSettings::from_value(&value).device.reconnect_seconds,
        60.0
    );
}

#[test]
fn malformed_settings_keep_each_original_backup() {
    let dir = scratch_dir("halo-backups");
    std::fs::create_dir_all(&dir).unwrap();
    let store = SettingsStore::new(&dir);
    for raw in [b"[]".as_slice(), &[0xff, 0xfe]] {
        std::fs::write(store.path(), raw).unwrap();
        assert_eq!(store.load().version, SETTINGS_VERSION);
    }
    assert_eq!(
        std::fs::read(dir.join("settings.broken.json")).unwrap(),
        b"[]"
    );
    assert_eq!(
        std::fs::read(dir.join("settings.broken.1.json")).unwrap(),
        [0xff, 0xfe]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_replace_cleans_only_its_own_temporary_file() {
    let dir = scratch_dir("halo-failed-replace");
    let store = SettingsStore::new(&dir);
    std::fs::create_dir_all(store.path()).unwrap();
    let other = dir.join("settings.json.tmp");
    std::fs::write(&other, b"other writer").unwrap();
    assert!(store.save(&AppSettings::default()).is_err());
    assert_eq!(std::fs::read(other).unwrap(), b"other writer");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_saves_publish_one_complete_document() {
    let dir = scratch_dir("halo-parallel-save");
    let store = SettingsStore::new(&dir);
    let barrier = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for id in 1..=4 {
            let (store, barrier) = (&store, &barrier);
            scope.spawn(move || {
                let mut settings = AppSettings::default();
                settings.device.pid = id;
                settings.device.selection_id = id.to_string().repeat(4096);
                barrier.wait();
                store.save(&settings).unwrap();
            });
        }
    });
    let device = store.load().device;
    assert!((1..=4).contains(&device.pid));
    assert_eq!(device.selection_id, device.pid.to_string().repeat(4096));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_save_replaces_file() {
    let dir = scratch_dir("halo-save");
    let _ = std::fs::remove_dir_all(&dir);
    let store = SettingsStore::new(&dir);
    let mut settings = AppSettings::default();
    settings.device.pid = 41312;
    store.save(&settings).unwrap();
    let loaded = store.load();
    assert_eq!(loaded.device.pid, 41312);
    assert!(!store.path().with_extension("json.tmp").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

fn scene_json(selection: Option<&str>, extra_key: bool) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("preset".into(), json!(3));
    map.insert("scene".into(), json!(5));
    map.insert("data_base64".into(), json!("aGVsbG8="));
    map.insert("vendor_id".into(), json!(11673));
    map.insert("product_id".into(), json!(41312));
    if let Some(selection) = selection {
        map.insert("selection_id".into(), json!(selection));
    }
    map.insert("firmware".into(), json!("6.0.3"));
    map.insert("resource_sha256".into(), json!("deadbeef"));
    map.insert("updated_at".into(), json!("2026-01-01T00:00:00Z"));
    map.insert(
        "version".into(),
        json!(if selection.is_some() { 2 } else { 1 }),
    );
    if extra_key {
        map.insert("surprise".into(), json!(true));
    }
    serde_json::Value::Object(map)
}

#[test]
fn scene_key_set_must_match_exactly() {
    assert!(parse_saved_scene(&scene_json(None, false)).is_some());
    assert!(parse_saved_scene(&scene_json(Some("dev"), false)).is_some());
    assert!(parse_saved_scene(&scene_json(None, true)).is_none());
}

#[test]
fn malformed_scenes_return_none_without_panic() {
    let mut missing = scene_json(None, false);
    missing.as_object_mut().unwrap().remove("firmware");
    assert!(parse_saved_scene(&missing).is_none());

    let mut bad_version = scene_json(None, false);
    bad_version["version"] = json!(3);
    assert!(parse_saved_scene(&bad_version).is_none());

    let mut wrong_version_pair = scene_json(Some("dev"), false);
    wrong_version_pair["version"] = json!(1);
    assert!(parse_saved_scene(&wrong_version_pair).is_none());

    let mut bad_base64 = scene_json(None, false);
    bad_base64["data_base64"] = json!("!!!not base64!!!");
    assert!(parse_saved_scene(&bad_base64).is_none());

    assert!(parse_saved_scene(&json!("nope")).is_none());
    assert!(parse_saved_scene(&json!({})).is_none());
}

#[test]
fn store_roundtrip_checks_identity() {
    let dir = scratch_dir("halo-scene");
    let _ = std::fs::remove_dir_all(&dir);
    let store = SceneRestoreStore::for_device(&dir, "dev-1", 11673, 41312);
    let scene = SavedScene {
        preset: 3,
        scene: 5,
        data_base64: "aGVsbG8=".to_string(),
        vendor_id: 11673,
        product_id: 41312,
        selection_id: Some("dev-1".to_string()),
        firmware: "6.0.3".to_string(),
        resource_sha256: "deadbeef".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    };
    assert!(store.load().is_none());
    store.save(&scene).unwrap();
    assert_eq!(store.load().as_ref(), Some(&scene));

    let other = SceneRestoreStore::for_device(&dir, "dev-2", 11673, 41312);
    assert!(other.load().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
