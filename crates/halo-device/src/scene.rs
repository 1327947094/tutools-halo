//! 场景下发：只实现 A160 的 CM_ED03 壁纸协议（计划 §1.5）。

use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::constants::{model, REPORT_SIZE};
use halo_core::protocol::wallpaper::build_wallpaper_reports;

/// 场景资源必须与当前设备同型号。
pub fn ensure_resource_model(resource_product_id: u16, device_product_id: u16) -> HaloResult<()> {
    if resource_product_id != device_product_id {
        return Err(HaloError::SceneModelMismatch);
    }
    Ok(())
}

/// 构造一次场景下发所需的全部帧。
pub fn build_scene_reports(
    device_product_id: u16,
    resource_product_id: u16,
    payload: &[u8],
) -> HaloResult<Vec<[u8; REPORT_SIZE]>> {
    halo_core::protocol::wallpaper::ensure_scene_model(device_product_id)?;
    ensure_resource_model(resource_product_id, device_product_id)?;
    build_wallpaper_reports(payload)
}

/// 型号守卫的文案检查点：A106 必须被拒绝。
pub fn is_supported(product_id: u16) -> bool {
    product_id == model::PIXELBAR_PRO
}

/// 一份已保存的场景（原版 `SavedScene`，见 spec_device_assets §3.4）。
///
/// `data` 为 `None` 表示「只选了场景、没有本地资源字节」—— 原版 `data_base64: null` 的情形。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScene {
    pub category: u8,
    pub scene: u8,
    pub data: Option<Vec<u8>>,
}

impl SavedScene {
    /// 场景资源上限 8 MiB（原版 `MAX_SCENE_DATA_BYTES`）。
    pub const MAX_DATA_BYTES: usize = 8 * 1024 * 1024;

    /// 构造并校验：场景号不能是 FF（保留），数据长度落在 1..=8 MiB 或为 None。
    pub fn new(category: u8, scene: u8, data: Option<Vec<u8>>) -> HaloResult<Self> {
        if scene == 255 {
            return Err(HaloError::protocol(
                "scene ID must be between 0 and 254; FF is reserved",
            ));
        }
        if let Some(bytes) = &data {
            if bytes.is_empty() || bytes.len() > Self::MAX_DATA_BYTES {
                return Err(HaloError::Other("场景资源参数无效".to_string()));
            }
        }
        Ok(Self {
            category,
            scene,
            data,
        })
    }
}

