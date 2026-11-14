//! 设备身份：`selection_id` / `stable_id`（计划 §1.5、spec_device_assets §3.4、§6.2 第 7 条）。
//!
//! 逐条对齐原版 `HidDeviceInfo.selection_id` / `HidDeviceInfo.stable_id`
//! （`device__transport.dis.txt` 3851-3949，源码行 37-51）。
//!
//! 这两个值是**物理口的稳定标识**：`selection_id` 进 settings.json，`stable_id` 只用于日志。
//! 换一个 USB 口就是另一台设备，所以它们必须包含 path，不能只用序列号。

/// 原版 `urllib.parse.quote(value, safe="")` 的等价实现。
///
/// 只保留 unreserved 字符 `A-Z a-z 0-9 _ . - ~`，其余 UTF-8 字节一律 `%XX`（大写十六进制）。
/// 原版用 `safe=""` —— 连 `/` 都会被转义，这一点必须照做，否则含斜杠的序列号会与路径混淆。
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// 原版 `HidDeviceInfo.stable_id`：有序列号用序列号，否则退回物理路径。
///
/// 只用于日志，不参与持久化（持久化的是 `selection_id`）。
pub fn stable_id(serial_number: Option<&str>, path: &str) -> String {
    match serial_number {
        Some(serial) if !serial.is_empty() => serial.to_string(),
        _ => path.to_string(),
    }
}

/// 原版 `HidDeviceInfo.selection_id`：`{vid:04X}:{pid:04X}:serial:{quote(serial)}`
/// 或 `{vid:04X}:{pid:04X}:path:{hex(utf8(path))}`。
///
/// 有序列号时**不带 path** —— 同一支音响换口后身份不变；无序列号时才靠 path 区分。
pub fn selection_id(
    vendor_id: u16,
    product_id: u16,
    serial_number: Option<&str>,
    path: &str,
) -> String {
    let prefix = format!("{vendor_id:04X}:{product_id:04X}:");
    match serial_number {
        Some(serial) if !serial.is_empty() => {
            format!("{prefix}serial:{}", percent_encode(serial))
        }
        _ => {
            let mut hex = String::with_capacity(path.len() * 2);
            for byte in path.as_bytes() {
                hex.push_str(&format!("{byte:02x}"));
            }
            format!("{prefix}path:{hex}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encode_keeps_only_unreserved() {
        assert_eq!(percent_encode("37350A"), "37350A");
        // 冒号、空格、斜杠都必须转义（原版 safe=""）。
        assert_eq!(percent_encode("a:b c/d"), "a%3Ab%20c%2Fd");
        // 中文按 UTF-8 多字节逐字节转义。
        assert_eq!(percent_encode("花"), "%E8%8A%B1");
    }

    #[test]
    fn selection_id_prefers_serial_and_omits_path() {
        let with_serial = selection_id(11673, 41312, Some("37350A"), "hid#vid_2d99");
        assert_eq!(with_serial, "2D99:A160:serial:37350A");
        assert!(!with_serial.contains("path:"));
    }

    #[test]
    fn selection_id_falls_back_to_hex_path() {
        let without_serial = selection_id(11673, 41312, None, "ab");
        assert_eq!(without_serial, "2D99:A160:path:6162");
        // 空串序列号等价于没有序列号（原版是 `if self.serial_number` 的真值判断）。
        assert_eq!(selection_id(11673, 41312, Some(""), "ab"), without_serial);
    }

    #[test]
    fn selection_id_is_stable_across_usb_ports_when_serial_present() {
        let a = selection_id(11673, 41312, Some("37350A"), "hid#port_a");
        let b = selection_id(11673, 41312, Some("37350A"), "hid#port_b");
        assert_eq!(a, b, "有序列号时换口身份不变");
        let c = selection_id(11673, 41312, None, "hid#port_a");
        let d = selection_id(11673, 41312, None, "hid#port_b");
        assert_ne!(c, d, "无序列号时只能靠物理路径区分");
    }

    #[test]
    fn stable_id_prefers_serial_then_path() {
        assert_eq!(stable_id(Some("37350A"), "hid#x"), "37350A");
        assert_eq!(stable_id(Some(""), "hid#x"), "hid#x");
        assert_eq!(stable_id(None, "hid#x"), "hid#x");
    }
}
