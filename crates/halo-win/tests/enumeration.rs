//! 扫描过滤链、候选排序与 MockHid 枚举（计划 §1.5、§6.2 第 9 条）。

use halo_win::hid::{rank_candidates, DeviceInfo, HidBackend, MockHidBackend};

const VID: u16 = 11673; // 0x2D99
const PRO: u16 = 41312; // 0xA160
const A106: u16 = 41222;
const AI: u16 = 41287;
const USAGE_PAGE: u16 = 65300; // 0xFF14

#[allow(clippy::too_many_arguments)]
fn device(
    pid: u16,
    usage_page: u16,
    usage: u16,
    output_report_length: u16,
    interface_number: i32,
    product: Option<&str>,
    serial: Option<&str>,
    id: &str,
) -> DeviceInfo {
    DeviceInfo {
        path: format!("hid#vid_2d99&pid_{pid:04x}#{id}"),
        vendor_id: VID,
        product_id: pid,
        serial_number: serial.map(str::to_string),
        product_string: product.map(str::to_string),
        usage_page,
        usage,
        interface_number,
        input_report_length: 64,
        output_report_length,
        feature_report_length: 64,
        selection_id: id.to_string(),
    }
}

fn pro_device() -> DeviceInfo {
    device(
        PRO,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar Pro"),
        Some("SN37350A"),
        "pro",
    )
}

#[test]
fn control_filter_requires_usage_and_report_length() {
    assert!(pro_device().is_control_device());

    let wrong_usage_page = device(PRO, 0x000C, 1, 64, 4, Some("Halo PixelBar"), None, "a");
    assert!(!wrong_usage_page.is_control_device());
    assert!(!wrong_usage_page.is_listed_device());

    let wrong_usage = device(PRO, USAGE_PAGE, 2, 64, 4, Some("Halo PixelBar"), None, "b");
    assert!(!wrong_usage.is_control_device());

    // 第一处白名单放行、第二处因 output_report_length 拒绝
    let bad_report_len = device(PRO, USAGE_PAGE, 1, 32, 4, Some("Halo PixelBar"), None, "c");
    assert!(bad_report_len.is_listed_device());
    assert!(!bad_report_len.is_control_device());

    for allowed in [0u16, 64, 65] {
        let ok = device(
            PRO,
            USAGE_PAGE,
            1,
            allowed,
            4,
            Some("Halo PixelBar"),
            None,
            "d",
        );
        assert!(
            ok.is_control_device(),
            "output_report_length={allowed} 应放行"
        );
    }
}

#[test]
fn whitelist_keeps_41222_but_rejects_41287() {
    let a106 = device(
        A106,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar"),
        Some("SN000001"),
        "a106",
    );
    assert!(
        a106.is_control_device(),
        "A106 仍在白名单内，会被列出并允许连接"
    );

    let ai = device(
        AI,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar AI"),
        None,
        "ai",
    );
    assert!(!ai.is_control_device(), "PixelBar AI 原版就不放行");
    assert!(!ai.is_listed_device());
}

#[test]
fn legacy_fake_filter_only_accepts_zero_usage() {
    let legacy = device(PRO, 0, 0, 0, 0, None, None, "fake");
    assert!(legacy.is_legacy_fake_device());
    assert!(!legacy.is_control_device());

    assert!(!pro_device().is_legacy_fake_device());
}

#[test]
fn candidate_score_orders_pro_first() {
    let wrong_usage_page = device(PRO, 0x000C, 1, 64, 4, Some("Halo PixelBar"), None, "u");
    let no_keyword = device(
        PRO,
        USAGE_PAGE,
        1,
        64,
        9,
        Some("USB Input Device"),
        None,
        "n",
    );
    let best = pro_device();
    let ranked = rank_candidates(&[wrong_usage_page, no_keyword, best]);
    assert_eq!(ranked[0].selection_id, "pro", "正确条目必须排第一");
    assert_eq!(ranked.len(), 3);
}

#[test]
fn ranking_deduplicates_by_selection_id_keeping_first() {
    let first = pro_device();
    let mut duplicate = pro_device();
    duplicate.path = "hid#duplicate".to_string();
    let ranked = rank_candidates(&[first, duplicate]);
    assert_eq!(ranked.len(), 1, "同一 selection_id 只保留一条");
    assert_eq!(ranked[0].path, "hid#vid_2d99&pid_a160#pro");
}

#[test]
fn mock_backend_enumerates_zero_one_and_many() {
    let empty = MockHidBackend::from_devices(vec![]);
    assert_eq!(empty.enumerate().unwrap().len(), 0);

    let single = MockHidBackend::from_devices(vec![pro_device()]);
    let devices = single.enumerate().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].display_label(), "花再 Halo 2026 款 · 37350A");

    // 多台：A106 与 Pro 都进候选。
    // 注意：原版 _candidate_score 的五元组里没有 PID 偏好，
    // 两台同规格设备分数完全相同，sort 的稳定性会保留输入顺序。
    let a106 = device(
        A106,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar"),
        Some("SN000001"),
        "a106",
    );
    let many = MockHidBackend::from_devices(vec![a106, pro_device()]);
    let devices = many.enumerate().unwrap();
    assert_eq!(devices.len(), 2);
    let labels: Vec<String> = devices.iter().map(|d| d.display_label()).collect();
    assert!(labels.contains(&"花再 Halo 2026 款 · 37350A".to_string()));
    assert!(labels.contains(&"花再 Halo 2025 款 · 000001".to_string()));
}

#[test]
fn pro_and_a106_score_identically() {
    // 这是一个必须记录在案的既有行为：型号守卫靠 product_id 拦场景下发，
    // 而候选排序本身不区分 Pro / A106。
    let pro = pro_device();
    let a106 = device(
        A106,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar"),
        Some("SN000001"),
        "a106",
    );
    assert_eq!(pro.candidate_score(), a106.candidate_score());
    assert_eq!(pro.candidate_score(), (true, true, true, 2, true));
}

#[test]
fn mock_backend_rejects_open_of_unknown_device() {
    let mut backend = MockHidBackend::from_devices(vec![pro_device()]);
    let stranger = device(PRO, USAGE_PAGE, 1, 64, 4, Some("Halo"), None, "stranger");
    assert!(backend.open(&stranger).is_err());
    assert!(backend.open(&pro_device()).is_ok());
}

#[test]
fn mock_backend_requires_open_before_write() {
    let mut backend = MockHidBackend::from_devices(vec![pro_device()]);
    assert!(backend.write_report(&[0x2E, 0xAA]).is_err());
    backend.open(&pro_device()).unwrap();
    assert_eq!(backend.write_report(&[0x2E, 0xAA]).unwrap(), 2);
    assert_eq!(backend.written.len(), 1);
}

#[test]
fn mock_backend_times_out_without_reply() {
    let mut backend = MockHidBackend::from_devices(vec![pro_device()]);
    backend.open(&pro_device()).unwrap();
    assert!(backend.read_report(1200).is_err());

    backend.replies.push_back(vec![0x2F, 0xBB, 0xEC, 0x66]);
    assert_eq!(backend.read_report(1200).unwrap().len(), 4);
}

#[test]
fn display_label_has_four_branches() {
    assert_eq!(pro_device().display_label(), "花再 Halo 2026 款 · 37350A");

    let no_serial = device(PRO, USAGE_PAGE, 1, 64, 4, Some("Halo PixelBar"), None, "p");
    assert_eq!(no_serial.display_label(), "花再 Halo 2026 款");

    let unknown = device(
        AI,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("PixelBar AI"),
        Some("SN123456"),
        "u",
    );
    assert_eq!(unknown.display_label(), "PixelBar AI · 123456");

    let bare = device(AI, USAGE_PAGE, 1, 64, 4, None, None, "b");
    assert_eq!(bare.display_label(), "EDIFIER HID");
}

#[test]
fn display_label_uses_middle_dot_with_spaces() {
    let label = pro_device().display_label();
    assert!(label.contains(" · "), "分隔符必须是 U+00B7 两侧各一个空格");
    assert!(label.contains('\u{00B7}'));
}

#[test]
fn display_label_takes_last_six_characters() {
    let long = device(
        PRO,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo"),
        Some("ABCDEF123456789"),
        "l",
    );
    assert!(long.display_label().ends_with("· 456789"));
}

// ---------------------------------------------------------------------------
// hidapi 后端（计划 §2.3 的首选后端）
// ---------------------------------------------------------------------------

/// 后端选择必须稳定：同一个进程里反复问，答案不能变。
///
/// 钉住「首次探测一次并缓存」的语义 —— 若每次都重新探测，拔插设备时
/// 后端会在 hidapi / win32-overlapped 之间抖动，而两条路径的句柄不通用，
/// 表现为随机的「设备未连接」。
#[test]
fn backend_choice_is_stable_within_a_process() {
    let first = halo_win::hid::active_backend_name();
    for _ in 0..5 {
        assert_eq!(halo_win::hid::active_backend_name(), first);
    }
    #[cfg(windows)]
    assert!(
        matches!(first, "hidapi" | "win32-overlapped"),
        "意外后端名：{first}"
    );
}

/// 两条后端共用同一条过滤链，换后端不会改变下拉框内容。
#[test]
fn control_filter_is_backend_independent() {
    let good = device(
        PRO,
        USAGE_PAGE,
        1,
        64,
        4,
        Some("Halo PixelBar"),
        Some("37350A"),
        "pro",
    );
    let wrong_usage = device(
        PRO,
        USAGE_PAGE,
        2,
        64,
        4,
        Some("Halo PixelBar"),
        None,
        "bad",
    );
    assert!(good.is_control_device());
    assert!(!wrong_usage.is_control_device());

    let backend = MockHidBackend::from_devices(vec![good.clone(), wrong_usage]);
    let listed = backend.enumerate().expect("枚举应当成功");
    assert_eq!(listed.len(), 1, "只有合格候选进入后端视角");
    assert_eq!(listed[0].selection_id, good.selection_id);
}

/// hidapi 后端在未打开设备时必须明确报错，而不是 panic 或返回空帧。
/// `HidApiBackend` 只在 Windows 上存在，非 Windows 由 MockHidBackend 兜底。
#[cfg(windows)]
#[test]
fn hidapi_backend_reports_not_connected_before_open() {
    use halo_win::hid::HidApiBackend;
    let mut backend = HidApiBackend::new();
    let write_err = backend.write_report(&[0u8; 64]).unwrap_err();
    assert!(
        write_err.to_string().contains("未连接"),
        "实际：{write_err}"
    );
    let read_err = backend.read_report(200).unwrap_err();
    assert!(read_err.to_string().contains("未连接"), "实际：{read_err}");
    backend.close();
}
