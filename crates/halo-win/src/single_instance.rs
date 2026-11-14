//! 单实例：CreateMutexW + FindWindowW 唤醒（契约 #12，无 IPC）。

use halo_core::{MAIN_WINDOW_TITLE, SINGLE_INSTANCE_MUTEX};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

/// 唤醒重试：覆盖「首个实例还在创建窗口」的竞态，总时长控制在 300ms 内。
const WAKE_ATTEMPTS: usize = 10;
const WAKE_INTERVAL_MS: u64 = 30;

/// 单实例守卫；第二个实例应当唤醒第一个窗口后退出。
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// 尝试获取进程级互斥量；若已有实例持有则返回 None（调用方唤醒后退出）。
    pub fn acquire() -> Option<Self> {
        Self::acquire_named(SINGLE_INSTANCE_MUTEX)
    }

    fn acquire_named(name: &str) -> Option<Self> {
        let wide = HSTRING::from(name);
        unsafe {
            let handle = match CreateMutexW(None, true, &wide) {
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

    /// 唤醒已有窗口：ShowWindow(SW_RESTORE) + SetForegroundWindow；
    /// 找到窗口返回 true，300ms 内没找到返回 false。
    pub fn wake_existing() -> bool {
        Self::wake_window(MAIN_WINDOW_TITLE)
    }

    fn wake_window(title: &str) -> bool {
        let wide = HSTRING::from(title);
        for attempt in 0..WAKE_ATTEMPTS {
            unsafe {
                if let Ok(hwnd) = FindWindowW(None, &wide) {
                    if !hwnd.is_invalid() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                        let _ = SetForegroundWindow(hwnd);
                        return true;
                    }
                }
            }
            if attempt + 1 < WAKE_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(WAKE_INTERVAL_MS));
            }
        }
        false
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_mutex_name(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.subsec_nanos())
            .unwrap_or(0);
        format!(
            "Local\\Tutools-Halo-Test-{tag}-{}-{nanos}",
            std::process::id()
        )
    }

    #[test]
    fn second_acquire_reports_already_running() {
        let name = test_mutex_name("acquire");
        let first = SingleInstanceGuard::acquire_named(&name);
        assert!(first.is_some(), "首次获取互斥量应当成功");
        let second = SingleInstanceGuard::acquire_named(&name);
        assert!(second.is_none(), "第二次获取必须判定为已有实例");
        drop(first);
        let third = SingleInstanceGuard::acquire_named(&name);
        assert!(third.is_some(), "释放后应能重新获取互斥量");
    }

    #[test]
    fn wake_window_returns_false_without_a_matching_window() {
        let title = format!("Tutools-Halo Missing Window {}", std::process::id());
        assert!(
            !SingleInstanceGuard::wake_window(&title),
            "不存在的窗口标题必须返回 false"
        );
    }
}
