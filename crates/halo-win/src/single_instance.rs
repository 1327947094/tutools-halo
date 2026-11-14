//! 单实例：CreateMutexW + FindWindowW 唤醒（契约 #12，无 IPC）。

use halo_core::{MAIN_WINDOW_TITLE, SINGLE_INSTANCE_MUTEX};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};

/// 单实例守卫；第二个实例应当唤醒第一个窗口后退出。
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// 尝试获取互斥量；若已存在则唤醒已有窗口并返回 None。
    pub fn acquire() -> Option<Self> {
        let name = HSTRING::from(SINGLE_INSTANCE_MUTEX);
        unsafe {
            let handle = match CreateMutexW(None, true, &name) {
                Ok(handle) => handle,
                Err(_) => return None,
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }

    /// 唤醒已有窗口（无 IPC，--page 丢弃，契约 #12）。
    pub fn wake_existing() {
        let title = HSTRING::from(MAIN_WINDOW_TITLE);
        unsafe {
            if let Ok(hwnd) = FindWindowW(None, &title) {
                if !hwnd.is_invalid() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}
