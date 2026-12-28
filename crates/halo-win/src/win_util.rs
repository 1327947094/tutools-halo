//! Win32 小工具：宽字符串、句柄、错误码翻译。
//!
//! 纯函数（`to_wide` / `from_wide` / `interface_number_from_path`）跨平台保留，
//! 供非 Windows 构建与单测使用；涉及 `windows` crate 类型的项只在 Windows 上导出。

#[cfg(windows)]
use windows::core::PCWSTR;

/// 把 Rust 字符串转成 NUL 结尾的 UTF-16，供 `CreateFileW` 等 `PCWSTR` 参数使用。
///
/// 返回值必须活得比 `PCWSTR` 久 —— 调用方用 `let wide = to_wide(s);` 绑到局部变量。
pub fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 从 `PCWSTR` 指向的缓冲区读出 UTF-16 字符串（读到第一个 NUL 为止）。
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// `CreateFileW` 失败时返回的无效句柄。
#[cfg(windows)]
pub const INVALID_HANDLE_VALUE: windows::Win32::Foundation::HANDLE =
    windows::Win32::Foundation::HANDLE(-1isize as *mut core::ffi::c_void);

/// 判断句柄是否为 `INVALID_HANDLE_VALUE`（== -1）。
#[cfg(windows)]
pub fn is_invalid_handle(handle: windows::Win32::Foundation::HANDLE) -> bool {
    handle.0 == INVALID_HANDLE_VALUE.0 || handle.0.is_null()
}

/// 把 `WIN32_ERROR` 渲染成 `错误码 N`，日志里够用且不引入额外依赖。
#[cfg(windows)]
pub fn describe_error(code: windows::Win32::Foundation::WIN32_ERROR) -> String {
    format!("错误码 {}", code.0)
}

/// 计算设备接口路径里的 `&mi_XX` 接口号；缺失时返回 `-1`（对齐原版 `_inspect_path`）。
pub fn interface_number_from_path(path: &str) -> i32 {
    let lowered = path.to_ascii_lowercase();
    let Some(start) = lowered.find("&mi_") else {
        return -1;
    };
    let tail = &lowered[start + 4..];
    let hex: String = tail.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 2 {
        return -1;
    }
    i32::from_str_radix(&hex, 16).unwrap_or(-1)
}

/// 用 `PCWSTR` 包住宽字符串。
#[cfg(windows)]
pub fn pcwstr(wide: &[u16]) -> PCWSTR {
    PCWSTR::from_raw(wide.as_ptr())
}

/// 当前进程的句柄数（`GetProcessHandleCount`）。
///
/// 用来做「拔插 N 次不泄漏句柄」的验收：每轮 open/close 后采样，终值不能显著高于初值。
/// 非 Windows 没有对应概念，返回 `None`，签名保持跨平台一致。
pub fn process_handle_count() -> Option<u32> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let mut count: u32 = 0;
        let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
        ok.ok().map(|_| count)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_number_reads_two_hex_digits() {
        let path = r"\\?\hid#vid_2d99&pid_a160&mi_04#7&2a1b3c4d&0&0000#{4d1e55b2}";
        assert_eq!(interface_number_from_path(path), 4);
    }

    #[test]
    fn interface_number_is_hex_not_decimal() {
        let path = r"hid#vid_2d99&pid_a160&mi_0a#x";
        assert_eq!(interface_number_from_path(path), 10);
    }

    #[test]
    fn interface_number_missing_returns_minus_one() {
        assert_eq!(interface_number_from_path("hid#vid_2d99&pid_a160"), -1);
        assert_eq!(interface_number_from_path("hid#vid_2d99&mi_zz"), -1);
    }

    #[test]
    fn wide_roundtrip_stops_at_nul() {
        let wide = to_wide("花再 Halo");
        assert_eq!(wide.last(), Some(&0));
        assert_eq!(from_wide(&wide), "花再 Halo");
    }
}
