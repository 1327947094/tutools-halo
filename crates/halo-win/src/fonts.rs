//! 字体：私有注册（FR_PRIVATE）+ 族名解析占位。

use std::path::Path;

/// 以进程私有方式注册字体；返回是否成功。
pub fn register_private(path: &Path) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Gdi::AddFontResourceExW;
    use windows::Win32::Graphics::Gdi::FR_PRIVATE;
    let wide = HSTRING::from(path.to_string_lossy().to_string());
    unsafe { AddFontResourceExW(&wide, FR_PRIVATE, None) > 0 }
}
