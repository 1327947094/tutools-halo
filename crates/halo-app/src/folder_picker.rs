//! 选目录对话框（Win32 `SHBrowseForFolderW`）。
//!
//! 原版用 Qt 的 `QFileDialog.getExistingDirectory`；这里不引入新 crate，直接用
//! shell32 的老式「浏览文件夹」对话框。取消与失败都返回 `None`，没有副作用。
//!
//! 必须在 UI 线程调用：对话框是阻塞式模态的，返回前 egui 不再出帧。

use std::path::{Path, PathBuf};

/// 弹「浏览文件夹」；`initial` 非空且存在时打开即定位到它。
#[cfg(windows)]
pub fn open_folder_dialog(title: &str, initial: Option<&Path>) -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, BIF_EDITBOX, BIF_NEWDIALOGSTYLE,
        BIF_RETURNONLYFSDIRS, BROWSEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_USER};

    /// `BFFM_SETSELECTIONW`：`WM_USER + 103`，windows crate 没导出这个常量。
    const BFFM_SETSELECTIONW: u32 = WM_USER + 103;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 对话框初始化后把初始目录选中。
    unsafe extern "system" fn browse_callback(
        hwnd: HWND,
        message: u32,
        _lparam: windows::Win32::Foundation::LPARAM,
        data: windows::Win32::Foundation::LPARAM,
    ) -> i32 {
        if message == windows::Win32::UI::Shell::BFFM_INITIALIZED {
            let _ = SendMessageW(
                hwnd,
                BFFM_SETSELECTIONW,
                windows::Win32::Foundation::WPARAM(1),
                data,
            );
        }
        0
    }

    const MAX_PATH_UNITS: usize = 260;

    let title = wide(title);
    let initial_wide = initial
        .filter(|path| path.is_dir())
        .map(|path| wide(&path.display().to_string()));
    let mut display = [0u16; MAX_PATH_UNITS];

    let mut browse = BROWSEINFOW {
        hwndOwner: HWND::default(),
        pszDisplayName: windows::core::PWSTR(display.as_mut_ptr()),
        lpszTitle: PCWSTR(title.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        ..Default::default()
    };
    if let Some(initial) = initial_wide.as_ref() {
        browse.lpfn = Some(browse_callback);
        browse.lParam = windows::Win32::Foundation::LPARAM(initial.as_ptr() as isize);
    }

    let pidl = unsafe { SHBrowseForFolderW(&browse) };
    if pidl.is_null() {
        return None;
    }

    let mut buffer = [0u16; MAX_PATH_UNITS];
    let ok = unsafe { SHGetPathFromIDListW(pidl, &mut buffer) }.as_bool();
    unsafe { CoTaskMemFree(Some(pidl.cast())) };
    if !ok {
        return None;
    }

    let length = buffer.iter().position(|unit| *unit == 0)?;
    if length == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// 非 Windows 目标没有共同目录对话框：直接当作「没选」。
#[cfg(not(windows))]
pub fn open_folder_dialog(_title: &str, _initial: Option<&Path>) -> Option<PathBuf> {
    None
}
