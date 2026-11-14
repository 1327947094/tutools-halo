//! 场景持久化（对照 src_py/device__scene_restore.py 与 reports/spec_device_assets.md §3.4）。
//!
//! 键集合必须精确相等，version = 2 当且仅当存在 selection_id，
//! base64 用 STANDARD（等价 validate=True）。

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use sha2::{Digest, Sha256};

use crate::error::{HaloError, HaloResult};

/// 一份保存下来的场景。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScene {
    pub preset: u8,
    pub scene: u8,
    pub data_base64: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub selection_id: Option<String>,
    pub firmware: String,
    pub resource_sha256: String,
    pub updated_at: String,
}

impl SavedScene {
    pub fn version(&self) -> i64 {
        if self.selection_id.is_some() {
            2
        } else {
            1
        }
    }

    /// 序列化为原版键集合（顺序固定，便于逐字节比对）。
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("preset".into(), Value::from(self.preset));
        map.insert("scene".into(), Value::from(self.scene));
        map.insert("data_base64".into(), Value::from(self.data_base64.clone()));
        map.insert("vendor_id".into(), Value::from(self.vendor_id));
        map.insert("product_id".into(), Value::from(self.product_id));
        if let Some(selection) = &self.selection_id {
            map.insert("selection_id".into(), Value::from(selection.clone()));
        }
        map.insert("firmware".into(), Value::from(self.firmware.clone()));
        map.insert(
            "resource_sha256".into(),
            Value::from(self.resource_sha256.clone()),
        );
        map.insert("updated_at".into(), Value::from(self.updated_at.clone()));
        map.insert("version".into(), Value::from(self.version()));
        Value::Object(map)
    }
}

/// 允许出现的键（键集合必须精确相等）。
pub const SCENE_KEYS_V1: [&str; 9] = [
    "preset",
    "scene",
    "data_base64",
    "vendor_id",
    "product_id",
    "firmware",
    "resource_sha256",
    "updated_at",
    "version",
];

pub const SCENE_KEYS_V2: [&str; 10] = [
    "preset",
    "scene",
    "data_base64",
    "vendor_id",
    "product_id",
    "selection_id",
    "firmware",
    "resource_sha256",
    "updated_at",
    "version",
];

fn key_set_matches(object: &Map<String, Value>, has_selection: bool) -> bool {
    let expected: &[&str] = if has_selection {
        &SCENE_KEYS_V2
    } else {
        &SCENE_KEYS_V1
    };
    object.len() == expected.len() && expected.iter().all(|key| object.contains_key(*key))
}

/// 解析一份场景 JSON；任何畸形都返回 None 而不 panic（计划 §6.2 第 4 条）。
pub fn parse_saved_scene(value: &Value) -> Option<SavedScene> {
    let object = value.as_object()?;
    let has_selection = object.contains_key("selection_id");
    if !key_set_matches(object, has_selection) {
        return None;
    }
    let version = object.get("version")?.as_i64()?;
    if version != if has_selection { 2 } else { 1 } {
        return None;
    }
    let preset = object.get("preset")?.as_u64()? as u8;
    let scene = object.get("scene")?.as_u64()? as u8;
    let data_base64 = object.get("data_base64")?.as_str()?.to_string();
    let vendor_id = object.get("vendor_id")?.as_u64()? as u16;
    let product_id = object.get("product_id")?.as_u64()? as u16;
    let selection_id = if has_selection {
        Some(object.get("selection_id")?.as_str()?.to_string())
    } else {
        None
    };
    let firmware = object.get("firmware")?.as_str()?.to_string();
    let resource_sha256 = object.get("resource_sha256")?.as_str()?.to_string();
    let updated_at = object.get("updated_at")?.as_str()?.to_string();
    // base64 必须是标准字母表（等价 validate=True）。
    if base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        &data_base64,
    )
    .is_err()
    {
        return None;
    }
    Some(SavedScene {
        preset,
        scene,
        data_base64,
        vendor_id,
        product_id,
        selection_id,
        firmware,
        resource_sha256,
        updated_at,
    })
}

/// 每台设备一份的恢复存储。
#[derive(Debug, Clone)]
pub struct SceneRestoreStore {
    root: PathBuf,
    selection_id: Option<String>,
    vendor_id: u16,
    product_id: u16,
}

impl SceneRestoreStore {
    /// 全局（v1）存储。
    pub fn global(dir: &Path) -> Self {
        Self {
            root: dir.join("screen-restore.json"),
            selection_id: None,
            vendor_id: crate::protocol::constants::EDIFIER_VID,
            product_id: crate::protocol::constants::model::PIXELBAR_PRO,
        }
    }

    /// 设备专属（v2）存储：文件名由 selection_id 的稳定散列决定。
    pub fn for_device(dir: &Path, selection_id: &str, vendor_id: u16, product_id: u16) -> Self {
        let digest = Sha256::finalize(Sha256::new_with_prefix(selection_id.as_bytes()));
        let hex = digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        Self {
            root: dir
                .join("screen-restore-devices")
                .join(format!("{}.json", &hex[..24])),
            selection_id: Some(selection_id.to_string()),
            vendor_id,
            product_id,
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn load(&self) -> Option<SavedScene> {
        let raw = std::fs::read_to_string(&self.root).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        let scene = parse_saved_scene(&value)?;
        if scene.vendor_id != self.vendor_id || scene.product_id != self.product_id {
            return None;
        }
        if let Some(expected) = &self.selection_id {
            if scene.selection_id.as_deref() != Some(expected.as_str()) {
                return None;
            }
        }
        Some(scene)
    }

    pub fn save(&self, scene: &SavedScene) -> HaloResult<()> {
        if let Some(parent) = self.root.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| HaloError::Config(format!("创建场景目录失败：{err}")))?;
        }
        let text = serde_json::to_string_pretty(&scene.to_json())
            .map_err(|err| HaloError::Config(format!("序列化场景失败：{err}")))?;
        let tmp = self.root.with_extension("json.tmp");
        std::fs::write(&tmp, text)
            .map_err(|err| HaloError::Config(format!("写入场景失败：{err}")))?;
        std::fs::rename(&tmp, &self.root)
            .map_err(|err| HaloError::Config(format!("替换场景文件失败：{err}")))?;
        Ok(())
    }
}
