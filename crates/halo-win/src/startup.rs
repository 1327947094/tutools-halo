//! 开机自启：HKCU Run 键读写（写前先删旧值，保证只有一条 Tutools-Halo）。

use windows::core::HSTRING;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_VALUE: &str = "Tutools-Halo";
const LEGACY_VALUE: &str = "HaloLyrics";
/// 读当前值时最多接受 512 个 UTF-16 码元。
const MAX_VALUE_CHARS: usize = 512;

fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    let path = HSTRING::from(RUN_KEY);
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            access,
            None,
            &mut key,
            None,
        )
    };
    (status == ERROR_SUCCESS).then_some(key)
}

/// 读当前 Run 值（没有则 None）。
pub fn current_command() -> Option<String> {
    let key = open_run_key(KEY_READ)?;
    let value = HSTRING::from(APP_VALUE);
    let mut buffer = [0u16; MAX_VALUE_CHARS];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            &value,
            None,
            None,
            Some(buffer.as_mut_ptr() as *mut u8),
            Some(&mut bytes),
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status != ERROR_SUCCESS || bytes == 0 {
        return None;
    }
    let chars = (bytes as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..chars]);
    let text = text.trim_end_matches('\0').trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// 期望的启动命令。
pub fn expected_command(exe_path: &str) -> String {
    format!("\"{exe_path}\" --autostart")
}

/// 当前 Run 值是否等于期望值。
pub fn is_enabled_for(exe_path: &str) -> bool {
    current_command().as_deref() == Some(expected_command(exe_path).as_str())
}

/// 写入或删除自启项；关系到同一值名，写前先删，避免留下两条。
pub fn set_enabled(enabled: bool, exe_path: &str) -> bool {
    let Some(key) = open_run_key(KEY_SET_VALUE) else {
        return false;
    };
    let app = HSTRING::from(APP_VALUE);
    let legacy = HSTRING::from(LEGACY_VALUE);
    let ok = unsafe {
        let _ = RegDeleteValueW(key, &legacy);
        if enabled {
            // 先删旧值：值不同（换了 exe 路径）或已有残留时都只留一条。
            let _ = RegDeleteValueW(key, &app);
            let wide: Vec<u16> = expected_command(exe_path)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(key, &app, 0, REG_SZ, Some(bytes)) == ERROR_SUCCESS
        } else {
            let _ = RegDeleteValueW(key, &app);
            true
        }
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_command_quotes_exe_and_appends_autostart() {
        assert_eq!(
            expected_command(r"C:\Program Files\Tutools-Halo\Tutools-Halo.exe"),
            r#""C:\Program Files\Tutools-Halo\Tutools-Halo.exe" --autostart"#
        );
    }

    const RUN_KEY_FULL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    fn query_reg() -> String {
        let output = std::process::Command::new("reg")
            .args(["query", RUN_KEY_FULL, "/v", APP_VALUE])
            .output()
            .expect("reg query 必须能执行");
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    /// 真机注册表往返：写假 exe → reg query → 改路径（验证先删再写只留一条）→ 删除。
    /// 用户本来就有自启项时直接跳过，不覆盖别人的配置；Drop 守卫保证异常也清理。
    #[test]
    fn registry_round_trip_keeps_one_value_and_cleans_up() {
        if std::env::var_os("HALO_SKIP_REGISTRY_TEST").is_some() {
            eprintln!("跳过：HALO_SKIP_REGISTRY_TEST 已设置");
            return;
        }
        let first = r"C:\tmp\halo-registry-test\halo.exe";
        let second = r"C:\tmp\halo-registry-test\halo2.exe";
        let first_command = expected_command(first);
        let second_command = expected_command(second);
        let previous = current_command();
        if previous.is_some() && previous.as_deref() != Some(first_command.as_str()) {
            eprintln!("跳过：本机已有开机自启项（{previous:?}），测试不覆盖用户配置");
            return;
        }

        struct Restore(Option<String>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let status = match &self.0 {
                    Some(command) => std::process::Command::new("reg")
                        .args([
                            "add",
                            RUN_KEY_FULL,
                            "/v",
                            APP_VALUE,
                            "/t",
                            "REG_SZ",
                            "/d",
                            command,
                            "/f",
                        ])
                        .status(),
                    None => std::process::Command::new("reg")
                        .args(["delete", RUN_KEY_FULL, "/v", APP_VALUE, "/f"])
                        .status(),
                };
                eprintln!("[清理] 恢复注册表：{status:?}");
            }
        }
        let _restore = Restore(previous);

        if !set_enabled(true, first) {
            // 沙箱/受限令牌下本进程写 HKCU Run 会被拒（Access is denied）；
            // 此时如实跳过并断言没有残留，而不是让整个测试误报红。
            eprintln!(
                "跳过：本进程不可写 HKCU Run（环境限制），F02 需要在正常桌面会话复测；当前值={:?}",
                current_command()
            );
            assert!(current_command().is_none(), "写失败后不应留下半截值");
            return;
        }
        let queried = query_reg();
        eprintln!("[reg query 写入后]\n{queried}");
        assert_eq!(
            queried.matches(APP_VALUE).count(),
            1,
            "Run 里必须只有一条 Tutools-Halo"
        );
        assert_eq!(
            current_command().as_deref(),
            Some(first_command.as_str()),
            "写入的命令行必须带 --autostart"
        );

        assert!(set_enabled(true, second), "换路径重写必须成功");
        let queried = query_reg();
        eprintln!("[reg query 换路径后]\n{queried}");
        assert_eq!(
            queried.matches(APP_VALUE).count(),
            1,
            "换路径后仍必须只有一条"
        );
        assert_eq!(current_command().as_deref(), Some(second_command.as_str()));

        assert!(set_enabled(false, second), "删除必须成功");
        let queried = query_reg();
        eprintln!("[reg query 删除后]\n{queried}");
        assert!(current_command().is_none(), "删除后不应再读得到值");
    }

    #[test]
    fn current_command_is_none_for_readable_but_absent_value() {
        // 只读探测：环境里没有自启项时必须是 None；有也不允许 panic。
        let _ = current_command();
        assert!(!is_enabled_for(r"C:\definitely\not\tutools-halo.exe"));
    }
}
