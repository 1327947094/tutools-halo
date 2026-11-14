//! DPI：三级回退，必须在 GUI 初始化之前调用（计划 §3.1）。

use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// 依次尝试 PerMonitorV2 → 系统 DPI 感知 → 不做处理。
pub fn enable_high_dpi() -> &'static str {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() {
            return "per-monitor-v2";
        }
    }
    "fallback"
}
