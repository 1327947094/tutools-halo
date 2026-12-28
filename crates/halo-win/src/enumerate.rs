//! SetupAPI 枚举：全部 HID 设备 + EDIFIER 过滤链 + 诊断行。
//!
//! 对应计划 §1.5「扫描过滤链（三处白名单）」：枚举本身**不过滤**，
//! 先为每台设备生成诊断行，再做过滤 —— 所以诊断列表一定比下拉框条目多。

use crate::hid::DeviceInfo;

/// 枚举系统上全部 HID collection（含非 EDIFIER），已按候选分数排序并去重。
#[cfg(windows)]
pub fn enumerate_all_devices() -> Vec<DeviceInfo> {
    crate::hid_native::enumerate_all_hid_devices()
}

/// 非 Windows 平台没有 HID，返回空列表（保证 Linux CI 能编译）。
#[cfg(not(windows))]
pub fn enumerate_all_devices() -> Vec<DeviceInfo> {
    Vec::new()
}

/// 可连接候选（第二处白名单：`is_control_device`）。
#[cfg(windows)]
pub fn enumerate_halo_devices() -> Vec<DeviceInfo> {
    let devices: Vec<DeviceInfo> = enumerate_all_devices()
        .into_iter()
        .filter(DeviceInfo::is_control_device)
        .collect();
    halo_win_rank(devices)
}

#[cfg(not(windows))]
pub fn enumerate_halo_devices() -> Vec<DeviceInfo> {
    Vec::new()
}

#[cfg(windows)]
fn halo_win_rank(devices: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
    crate::hid::rank_candidates(&devices)
}

/// 诊断行格式（原版：款名 / VID=PID / Usage / Interface / product_string|path）。
pub fn diagnostics_line(info: &DeviceInfo) -> String {
    let name = halo_core::protocol::constants::model::display_name(info.product_id)
        .unwrap_or("EDIFIER HID");
    let product = info
        .product_string
        .clone()
        .unwrap_or_else(|| info.path.clone());
    format!(
        "{name}\nVID={:04X} PID={:04X}\nUsage={:04X}/{:04X} Interface={}\n{product}",
        info.vendor_id, info.product_id, info.usage_page, info.usage, info.interface_number
    )
}

/// 扫描完成后给用户的一行 toast 文案（原版 `扫描完成：{n} 台可控制音响`）。
pub fn scan_summary(devices: &[DeviceInfo]) -> String {
    format!("扫描完成：{} 台可控制音响", devices.len())
}

/// 无设备时的完整提示（原版文案，换行不能用 `\n` 之外的字符）。
pub const NO_DEVICE_HINT: &str = "没有发现 Halo HID 接口。\n请检查 USB 数据线、电源和设备管理器。";
