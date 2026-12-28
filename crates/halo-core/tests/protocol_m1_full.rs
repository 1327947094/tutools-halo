//! M1 冻结：15 个命令码全覆盖 golden vector、4 种响应形态、往返性质与边界。
//!
//! 与 protocol_golden.rs 分工：那边保留第一批（6 个命令码）用例，
//! 这边补齐计划 §4「M1 验收」要求的全命令码覆盖，两者共同构成冻结基线。

use halo_core::protocol::codec::{build_frame, frame_checksum, parse_frame, MAX_PAYLOAD};
use halo_core::protocol::commands::{
    build_firmware_query_report, build_lighting_effect_report, build_lighting_query_report,
    build_lighting_reset_report, build_lighting_switch_report, build_preset_report,
    build_screen_query_report, build_sound_mode_query_report, build_sound_mode_report,
    build_volume_query_report, build_volume_report, LightingEffectState,
};
use halo_core::protocol::constants::*;
use halo_core::protocol::epaper::{
    build_pixel_image_data_report, build_pixel_image_end_report, build_pixel_image_start_report,
};
use halo_core::protocol::response::parse_response_frame;
use halo_core::protocol::text::{build_custom_text_query_report, build_lyric_text_report};
use halo_core::protocol::wallpaper::{build_hz_screen_query_report, build_wallpaper_reports};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// 断言一帧与固定十六进制完全相等：改任意一字节都会让本测试失败。
fn assert_golden(frame: &[u8], expected: &str) {
    assert_eq!(hex(frame), expected);
}

// ---------------------------------------------------------------------------
// 一、15 个命令码的固定帧
// ---------------------------------------------------------------------------

#[test]
fn command_0x17_pixel_image_start() {
    assert_golden(
        &build_pixel_image_start_report(1000).unwrap(),
        "2eaaec1700060000000003e89e000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x17_pixel_image_data_and_end() {
    assert_golden(
        &build_pixel_image_data_report(0x0102, &[0xAA, 0xBB]).unwrap(),
        "2eaaec17000600020102aabb1d000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
    assert_golden(
        &build_pixel_image_end_report().unwrap(),
        "2eaaec1700020004b300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x66_volume_query() {
    assert_golden(
        &build_volume_query_report().unwrap(),
        "2eaaec660000fc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x67_volume_set() {
    assert_golden(
        &build_volume_report(8).unwrap(),
        "2eaaec67000108060000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x6a_lighting_query() {
    assert_golden(
        &build_lighting_query_report().unwrap(),
        "2eaaec6a000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x6b_lighting_effect_and_switch() {
    let effect = LightingEffectState {
        effect: 1,
        red: 255,
        green: 0,
        blue: 0,
        brightness: 100,
        speed: 5,
    };
    assert_golden(
        &build_lighting_effect_report(&effect, LIGHTING_ARRAY_PRO).unwrap(),
        "2eaaec6b00072001ff00006405910000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
    assert_golden(
        &build_lighting_switch_report(true, LIGHTING_ARRAY_PRO).unwrap(),
        "2eaaec6b00072007000001ffff2e0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x72_lighting_reset() {
    assert_golden(
        &build_lighting_reset_report(3, LIGHTING_ARRAY_PRO).unwrap(),
        "2eaaec72000220032d00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xc4_sound_mode_set() {
    assert_golden(
        &build_sound_mode_report(SoundMode::Movie).unwrap(),
        "2eaaecc40001025d0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xc6_firmware_query() {
    assert_golden(
        &build_firmware_query_report().unwrap(),
        "2eaaecc600005c000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xd5_sound_mode_query() {
    assert_golden(
        &build_sound_mode_query_report().unwrap(),
        "2eaaecd500006b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xe7_text_query() {
    assert_golden(
        &build_custom_text_query_report().unwrap(),
        "2eaaece70001007e0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xe8_text_set() {
    assert_golden(
        &build_lyric_text_report("hello").unwrap(),
        "2eaaece800070e0568656c6c6fac0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xee_screen_query() {
    assert_golden(
        &build_screen_query_report().unwrap(),
        "2eaaecee000084000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0xef_screen_set() {
    assert_golden(
        &build_preset_report(UiPreset::Reading, 5).unwrap(),
        "2eaaecef000901f0b4c800010305ff03000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn command_0x01_hz_screen_query() {
    assert_golden(
        &build_hz_screen_query_report().unwrap(),
        "2eaaed01000098000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
    let frame = build_hz_screen_query_report().unwrap();
    assert_eq!(frame[2], DeviceProtocol::Ed.value());
    assert_eq!(frame[3], Command::HzScreenQuery.value());
    assert_eq!(frame[4], 0);
    assert_eq!(frame[5], 0);
}

#[test]
fn command_0x03_hz_wallpaper_set() {
    assert_golden(
        &build_wallpaper_reports(&[0, 1, 2]).unwrap()[0],
        "2eaaed0300050001000102a300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    );
}

#[test]
fn all_fifteen_command_codes_are_constructible_and_parseable() {
    let codes = [
        Command::PixelImage,
        Command::VolumeQuery,
        Command::Volume,
        Command::LightingQuery,
        Command::Lighting,
        Command::LightingReset,
        Command::SoundModeSet,
        Command::FirmwareQuery,
        Command::SoundModeQuery,
        Command::TextQuery,
        Command::TextSet,
        Command::ScreenQuery,
        Command::ScreenSet,
        Command::HzScreenQuery,
        Command::HzWallpaperSet,
    ];
    assert_eq!(codes.len(), 15, "命令码数量必须与计划 §1.3 的 15 条一致");
    for code in codes {
        let protocol = if matches!(code, Command::HzScreenQuery | Command::HzWallpaperSet) {
            DeviceProtocol::Ed
        } else {
            DeviceProtocol::Ec
        };
        let frame = build_frame(protocol, code, &[]).unwrap();
        let parsed = parse_frame(&frame).unwrap();
        assert_eq!(
            parsed.command,
            code.value(),
            "命令码 0x{:02X}",
            code.value()
        );
        assert_eq!(parsed.protocol, protocol.value());
        assert!(parsed.payload.is_empty());
        assert_eq!(Command::from_byte(code.value()), Some(code));
    }
}

// ---------------------------------------------------------------------------
// 二、4 种响应形态
// ---------------------------------------------------------------------------

#[test]
fn response_form_2fbb_ec() {
    let frame = parse_response_frame(&from_hex("2fbbec660002080017")).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x08, 0x00]);
    assert_eq!(frame.protocol, 236);
}

#[test]
fn response_form_55_common_byte() {
    let frame = parse_response_frame(&from_hex("55bbec6600010816")).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x08]);
    assert_eq!(frame.protocol, 236);
}

#[test]
fn response_form_2f_aa_protocol_pair() {
    let frame = parse_response_frame(&from_hex("2faabb66000107d3")).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x07]);
}

#[test]
fn response_form_leading_aa_only() {
    let frame = parse_response_frame(&from_hex("aaec6a0002200179")).unwrap();
    assert_eq!(frame.command, 0x6A);
    assert_eq!(frame.payload, vec![0x20, 0x01]);
    assert_eq!(frame.protocol, 236);
}

#[test]
fn response_accepts_leading_zero_report_id() {
    let frame = parse_response_frame(&from_hex("002fbbec660002080017")).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x08, 0x00]);

    let frame = parse_response_frame(&from_hex("00aabb660001092b")).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x09]);
}

#[test]
fn response_rejects_unknown_headers() {
    assert!(parse_response_frame(&from_hex("10bbec66000108ff")).is_err());
    assert!(parse_response_frame(&from_hex("55111166000108ff")).is_err());
    assert!(parse_response_frame(&from_hex("aa1166000108ff")).is_err());
    assert!(parse_response_frame(&[0x2F, 0xBB]).is_err());
}

#[test]
fn response_rejects_truncated_and_overlong_lengths() {
    let mut raw = from_hex("2fbbec66000208");
    raw.push(0xFF);
    assert!(parse_response_frame(&raw).is_err());

    assert!(parse_response_frame(&from_hex("2fbbec6600ff08")).is_err());
}

#[test]
fn response_checksum_both_paths_failing_is_an_error() {
    let mut raw = from_hex("2fbbec66000108");
    raw.push(0x00);
    let err = parse_response_frame(&raw).unwrap_err();
    assert!(format!("{err}").contains("checksum mismatch"));
}

#[test]
fn response_checksum_fallback_only_when_primary_fails() {
    let ok = parse_response_frame(&from_hex("2fbbec6600010816"));
    assert!(ok.is_ok());

    let mut raw = vec![0x2F, 0xBB, 0xEC, 0x66, 0x00, 0x01, 0x08];
    let alt: u32 = raw.iter().map(|b| *b as u32).sum();
    raw.push((alt & 0xFF) as u8);
    let frame = parse_response_frame(&raw).unwrap();
    assert_eq!(frame.payload, vec![0x08]);
}

// ---------------------------------------------------------------------------
// 三、往返性质（穷举替代 proptest：环境无 crates.io）
// ---------------------------------------------------------------------------

#[test]
fn roundtrip_holds_for_every_command_and_length() {
    for code in [
        Command::TextSet,
        Command::ScreenSet,
        Command::Lighting,
        Command::PixelImage,
    ] {
        for len in 0..=MAX_PAYLOAD {
            let payload: Vec<u8> = (0..len).map(|i| ((i * 7 + 13) % 256) as u8).collect();
            let frame = build_frame(DeviceProtocol::Ec, code, &payload).unwrap();
            let parsed = parse_frame(&frame).unwrap();
            assert_eq!(parsed.payload, payload, "len={len}");
            assert_eq!(parsed.command, code.value());
        }
    }
}

#[test]
fn roundtrip_holds_for_every_single_byte_value() {
    // 覆盖 0x2E / 0xAA 这类会与帧头混淆的 payload 取值。
    for value in 0u16..=255 {
        let payload = [value as u8];
        let frame = build_frame(DeviceProtocol::Ec, Command::TextSet, &payload).unwrap();
        let parsed = parse_frame(&frame).unwrap();
        assert_eq!(parsed.payload, payload);
    }
}

#[test]
fn roundtrip_across_both_protocols() {
    for protocol in [DeviceProtocol::Ec, DeviceProtocol::Ed] {
        let frame = build_frame(protocol, Command::HzWallpaperSet, &[1, 2, 3]).unwrap();
        let parsed = parse_frame(&frame).unwrap();
        assert_eq!(parsed.protocol, protocol.value());
        assert_eq!(parsed.payload, vec![1, 2, 3]);
    }
}

// ---------------------------------------------------------------------------
// 四、边界与拒绝
// ---------------------------------------------------------------------------

#[test]
fn checksum_matches_manual_sum() {
    let frame = build_frame(DeviceProtocol::Ec, Command::Volume, &[9]).unwrap();
    let end = 7;
    let manual: u32 = frame[1..end].iter().map(|b| *b as u32).sum();
    assert_eq!(frame[end], (manual & 0xFF) as u8);
    assert_eq!(frame[end], frame_checksum(&frame[..end]).unwrap());
}

#[test]
fn payload_boundaries_are_exact() {
    assert_eq!(MAX_PAYLOAD, 57);
    assert!(build_frame(DeviceProtocol::Ec, Command::TextSet, &[0u8; MAX_PAYLOAD]).is_ok());
    assert!(build_frame(
        DeviceProtocol::Ec,
        Command::TextSet,
        &[0u8; MAX_PAYLOAD + 1]
    )
    .is_err());
}

#[test]
fn frame_is_always_report_size_and_zero_padded() {
    for len in [0usize, 1, 20, MAX_PAYLOAD] {
        let frame = build_frame(DeviceProtocol::Ec, Command::TextSet, &vec![0xAB; len]).unwrap();
        assert_eq!(frame.len(), REPORT_SIZE);
        let tail_start = 7 + len;
        assert!(frame[tail_start..].iter().all(|b| *b == 0), "len={len}");
    }
}

#[test]
fn parse_rejects_bad_header_and_short_reports() {
    assert!(parse_frame(&[0x2E, 0xAA, 0xEC]).is_err());
    assert!(parse_frame(&[0x00, 0xAA, 0xEC, 0x67, 0x00, 0x01, 0x08]).is_err());
    assert!(parse_frame(&[0x2E, 0xAA, 0x11, 0x67, 0x00, 0x01, 0x08]).is_err());
}

#[test]
fn parse_rejects_length_exceeding_report() {
    let mut frame = build_frame(DeviceProtocol::Ec, Command::TextSet, &[1, 2, 3]).unwrap();
    // 把声明长度改大，校验和随即失配，两种失败都必须报错而不是 panic。
    frame[5] = 60;
    assert!(parse_frame(&frame).is_err());
}
