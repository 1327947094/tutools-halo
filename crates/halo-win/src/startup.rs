//! 开机自启：Run 键读写（写前先删旧值 HaloLyrics）。

use windows::core::HSTRING;
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_VALUE: &str = "Tutools-Halo";
const LEGACY_VALUE: &str = "HaloLyrics";

fn open_run_key() -> Option<HKEY> {
    let path = HSTRING::from(RUN_KEY);
    let mut key = HKEY::default();
    unsafe {
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if status.is_err() {
            return None;
        }
    }
    Some(key)
}

/// 写入自启项（先删旧值，避免产生两条）。
pub fn set_enabled(enabled: bool, exe_path: &str) -> bool {
    let Some(key) = open_run_key() else {
        return false;
    };
    let app = HSTRING::from(APP_VALUE);
    let legacy = HSTRING::from(LEGACY_VALUE);
    unsafe {
        let _ = RegDeleteValueW(key, &legacy);
        if enabled {
            let command = format!("\"{exe_path}\" --autostart");
            let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let status = RegSetValueExW(key, &app, 0, REG_SZ, Some(bytes));
            status.is_ok()
        } else {
            let _ = RegDeleteValueW(key, &app);
            true
        }
    }
}
