//! 假后端回放、文本通道分流与失败冷却、场景型号守卫（计划 M1、§6.2 第 5/6 条）。

use halo_core::protocol::codec::build_frame;
use halo_core::protocol::commands::{build_volume_query_report, build_volume_report};
use halo_core::protocol::constants::{Command, DeviceProtocol, TextLayout};
use halo_device::fake::{parse_hex_frame, FakeBackend, FrameExchange};
use halo_device::scene::{build_scene_reports, ensure_resource_model, is_supported};
use halo_device::text_channel::{route, Cooldowns, TextChannel};

const PRO: u16 = 41312;
const A106: u16 = 41222;

// ---------------------------------------------------------------------------
// 假后端回放
// ---------------------------------------------------------------------------

fn volume_reply() -> Vec<u8> {
    // 音量应答：payload = [08]，校验和 = sum(raw[1..7]) & 0xFF = 0x16。
    parse_hex_frame("2fbbec6600010816").unwrap()
}

#[test]
fn fake_backend_replays_recorded_exchange() {
    let mut backend = FakeBackend::new(vec![FrameExchange {
        expected_command: Command::VolumeQuery.value(),
        reply: volume_reply(),
    }]);
    assert_eq!(backend.pending(), 1);

    let query = build_volume_query_report().unwrap();
    let frame = backend.exchange(&query).unwrap();
    assert_eq!(frame.command, Command::VolumeQuery.value());
    assert_eq!(backend.pending(), 0);
    assert_eq!(backend.written.len(), 1);
    assert_eq!(backend.written[0], query);
}

#[test]
fn fake_backend_requires_matching_command() {
    let mut backend = FakeBackend::new(vec![FrameExchange {
        expected_command: Command::Volume.value(),
        reply: volume_reply(),
    }]);
    // 命令码不匹配：回放必须拒绝，而不是错配应答。
    let query = build_volume_query_report().unwrap();
    assert!(backend.exchange(&query).is_err());
    assert_eq!(backend.pending(), 1, "未消费的录制项必须保留");
}

#[test]
fn fake_backend_rejects_wrong_report_size() {
    let mut backend = FakeBackend::new(vec![]);
    assert!(backend.exchange(&[0x2E, 0xAA]).is_err());
    assert!(backend.written.is_empty());
}

#[test]
fn fake_backend_runs_out_of_recordings() {
    let mut backend = FakeBackend::new(vec![]);
    let query = build_volume_query_report().unwrap();
    assert!(backend.exchange(&query).is_err());
    // 帧仍然被记录：说明「发出去了但没应答」，等价原版 Timeout 语义。
    assert_eq!(backend.written.len(), 1);
}

#[test]
fn hex_frame_parser_accepts_pasted_capture() {
    let raw = parse_hex_frame("2E AA EC 67 00 01 08 06").unwrap();
    assert_eq!(raw, vec![0x2E, 0xAA, 0xEC, 0x67, 0x00, 0x01, 0x08, 0x06]);
    assert!(parse_hex_frame("2EAAE").is_err());
}

// ---------------------------------------------------------------------------
// 文本通道分流（只由 layout 决定）
// ---------------------------------------------------------------------------

#[test]
fn layout_routes_to_channel_without_looking_at_length() {
    assert_eq!(route(TextLayout::Left).unwrap(), TextChannel::Native);
    assert_eq!(route(TextLayout::Center).unwrap(), TextChannel::Native);
    assert_eq!(route(TextLayout::Right).unwrap(), TextChannel::Native);
    assert_eq!(route(TextLayout::Stretch).unwrap(), TextChannel::Native);
    assert_eq!(
        route(TextLayout::ScrollLeftToRight).unwrap(),
        TextChannel::Native
    );
    assert_eq!(
        route(TextLayout::ScrollRightToLeft).unwrap(),
        TextChannel::Native
    );
    assert_eq!(
        route(TextLayout::VerticalSwitch).unwrap(),
        TextChannel::LyricLane
    );
}

#[test]
fn cooldowns_start_clear_and_reset_after_connect() {
    let now = std::time::Instant::now();
    let mut cooldowns = Cooldowns::default();
    assert!(cooldowns
        .check_native(TextLayout::ScrollRightToLeft, now)
        .is_ok());
    assert!(cooldowns.check_lyric_lane(now).is_ok());

    cooldowns.record_native_failure(now);
    cooldowns.record_lyric_lane_failure(now);
    assert!(cooldowns
        .check_native(TextLayout::ScrollRightToLeft, now)
        .is_err());
    assert!(cooldowns.check_lyric_lane(now).is_err());

    // 契约 #10：连接成功后无条件清零。
    cooldowns.reset();
    assert!(cooldowns
        .check_native(TextLayout::ScrollRightToLeft, now)
        .is_ok());
    assert!(cooldowns.check_lyric_lane(now).is_ok());
}

#[test]
fn native_cooldown_is_two_seconds_and_lyric_lane_is_five() {
    let start = std::time::Instant::now();
    let mut cooldowns = Cooldowns::default();
    cooldowns.record_native_failure(start);
    cooldowns.record_lyric_lane_failure(start);

    let just_before = start + std::time::Duration::from_millis(1990);
    assert!(cooldowns
        .check_native(TextLayout::Left, just_before)
        .is_err());
    assert!(cooldowns.check_lyric_lane(just_before).is_err());

    let after_native = start + std::time::Duration::from_millis(2010);
    assert!(cooldowns
        .check_native(TextLayout::Left, after_native)
        .is_ok());
    assert!(
        cooldowns.check_lyric_lane(after_native).is_err(),
        "歌词 lane 冷却 5 s，此时仍应拒绝"
    );

    let after_lane = start + std::time::Duration::from_millis(5010);
    assert!(cooldowns.check_lyric_lane(after_lane).is_ok());
}

#[test]
fn native_cooldown_distinguishes_scroll_and_static_message() {
    use halo_core::error::HaloError;
    let now = std::time::Instant::now();
    let mut cooldowns = Cooldowns::default();
    cooldowns.record_native_failure(now);

    assert_eq!(
        cooldowns
            .check_native(TextLayout::ScrollRightToLeft, now)
            .unwrap_err(),
        HaloError::NativeScrollCooling
    );
    assert_eq!(
        cooldowns.check_native(TextLayout::Left, now).unwrap_err(),
        HaloError::NativeStaticCooling
    );
    // 两个通道互相独立：原生冷却不影响歌词 lane。
    assert!(cooldowns.check_lyric_lane(now).is_ok());
}

// ---------------------------------------------------------------------------
// 场景下发与型号守卫（契约：非 Pro 不发任何帧）
// ---------------------------------------------------------------------------

#[test]
fn scene_reports_are_refused_for_a106() {
    assert!(!is_supported(A106));
    let err = build_scene_reports(A106, A106, &[0, 1, 2]).unwrap_err();
    assert_eq!(err, halo_core::error::HaloError::UnsupportedModel);
    assert_eq!(err.to_string(), "此型号不受支持");
}

#[test]
fn scene_reports_are_refused_for_ai_model() {
    assert!(!is_supported(41287));
    assert!(build_scene_reports(41287, 41287, &[0, 1, 2]).is_err());
}

#[test]
fn scene_resource_model_must_match_device() {
    assert!(ensure_resource_model(PRO, PRO).is_ok());
    let err = ensure_resource_model(A106, PRO).unwrap_err();
    assert_eq!(
        err.to_string(),
        "此场景属于另一款音响，请重新选择当前型号的场景"
    );
}

#[test]
fn scene_reports_for_pro_use_ed_protocol() {
    let reports = build_scene_reports(PRO, PRO, &[0, 1, 2]).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0][2], DeviceProtocol::Ed.value());
    assert_eq!(reports[0][3], Command::HzWallpaperSet.value());
}

#[test]
fn scene_payload_shorter_than_two_bytes_is_rejected() {
    assert!(build_scene_reports(PRO, PRO, &[0]).is_err());
}

#[test]
fn model_guard_rejects_before_building_any_frame() {
    // 先过守卫再分片：A106 的 payload 即使合法，也不能产生任何帧。
    let err = build_scene_reports(A106, A106, &[0, 1, 2, 3, 4]).unwrap_err();
    assert_eq!(err.to_string(), "此型号不受支持");
}

// ---------------------------------------------------------------------------
// 传输层
// ---------------------------------------------------------------------------

#[test]
fn deadline_defaults_match_plan() {
    use halo_device::transport::Deadline;
    let default = Deadline::default();
    assert_eq!(default.total_ms, 2000);
    assert_eq!(default.per_packet_ms, 5000);
    assert_eq!(Deadline::SCENE.total_ms, 90_000);
    assert_eq!(Deadline::SCENE.per_packet_ms, 5000);
}

#[test]
fn frame_for_builds_volume_frame() {
    use halo_device::transport::frame_for;
    let frame = frame_for(DeviceProtocol::Ec, Command::Volume, &[8]).unwrap();
    assert_eq!(frame, build_volume_report(8).unwrap());
}

#[test]
fn transport_error_is_not_retried_semantically() {
    // Timeout 单纯是个错误值：调用方不得据此重发（契约 #2 的等价约束）。
    use halo_device::transport::TransportError;
    let err = TransportError::Timeout;
    assert_eq!(err.to_string(), "等待设备应答超时");
    assert_ne!(err, TransportError::NotConnected);
}

#[test]
fn frame_helpers_agree_across_modules() {
    let via_helper =
        halo_device::transport::frame_for(DeviceProtocol::Ec, Command::VolumeQuery, &[]).unwrap();
    let via_core = build_frame(DeviceProtocol::Ec, Command::VolumeQuery, &[]).unwrap();
    assert_eq!(via_helper, via_core);
}
