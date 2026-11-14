//! 协议 golden vector（计划 §6.3：手写帧 + 往返性质）。

use halo_core::protocol::codec::{build_frame, parse_frame};
use halo_core::protocol::commands::{
    build_lighting_report, build_lighting_switch_report, build_pixel_color_report,
    build_preset_report, build_screen_query_report, build_sound_mode_report, build_volume_report,
    parse_lighting_state,
};
use halo_core::protocol::constants::*;
use halo_core::protocol::response::parse_response_frame;
use halo_core::protocol::text::{
    build_custom_text_query_report, build_lyric_text_report, custom_text_bytes,
    parse_custom_text_chunk,
};
use halo_core::protocol::wallpaper::build_wallpaper_reports;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn volume_report_matches_golden_vector() {
    let frame = build_volume_report(8).unwrap();
    assert_eq!(
        hex(&frame),
        "2eaaec67000108060000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
}

#[test]
fn volume_query_matches_golden_vector() {
    let frame = build_volume_report(8).unwrap();
    assert_eq!(frame.len(), REPORT_SIZE);
    let query = build_frame(DeviceProtocol::Ec, Command::VolumeQuery, &[]).unwrap();
    assert_eq!(
        hex(&query),
        "2eaaec660000fc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
    assert_eq!(query[0], 0x2E);
    assert_eq!(query[1], 0xAA);
}

#[test]
fn sound_mode_and_screen_query_golden() {
    let movie = build_sound_mode_report(SoundMode::Movie).unwrap();
    assert_eq!(
        hex(&movie),
        "2eaaecc40001025d0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
    let query = build_screen_query_report().unwrap();
    assert_eq!(hex(&query)[..12], *"2eaaecee0000");
}

#[test]
fn lighting_pro_ten_steps_and_switch_golden() {
    // 亮度档位 5 -> values[4] = 50 = 0x32... 这里用档位 10（100）验证上界。
    let report = build_lighting_report(1, 255, 0, 0, 10, 5, LIGHTING_ARRAY_PRO).unwrap();
    assert_eq!(
        hex(&report),
        "2eaaec6b00072001ff00006405910000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
    let switch = build_lighting_switch_report(true, LIGHTING_ARRAY_PRO).unwrap();
    assert_eq!(
        hex(&switch),
        "2eaaec6b00072007000001ffff2e0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
}

#[test]
fn preset_and_pixel_color_golden() {
    let preset = build_preset_report(UiPreset::Reading, 5).unwrap();
    assert_eq!(
        hex(&preset),
        "2eaaecef000901f0b4c800010305ff03000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
    let pixel = build_pixel_color_report(10, 20, 30).unwrap();
    let pixel_hex = hex(&pixel);
    // 前缀：2E AA EC EF / 0004 / 03 0A 14 1E / C8（校验和）
    assert_eq!(&pixel_hex[..22], "2eaaecef0004030a141ec8");
    assert_eq!(pixel_hex.len(), 128);
    assert!(pixel_hex[22..].chars().all(|c| c == '0'));
}

#[test]
fn lyric_and_custom_text_golden() {
    let lyric = build_lyric_text_report("hello").unwrap();
    assert_eq!(
        hex(&lyric),
        "2eaaece800070e0568656c6c6fac0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
    let query = build_custom_text_query_report().unwrap();
    assert_eq!(
        hex(&query),
        "2eaaece70001007e0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
    );
}

#[test]
fn wallpaper_packets_are_ed_frames() {
    let reports = build_wallpaper_reports(&[0, 1, 2]).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0][2], 237);
    assert_eq!(reports[0][3], 0x03);
    assert_eq!(&reports[0][6..11], &[0, 1, 0, 1, 2]);
}

#[test]
fn wallpaper_chunks_at_52_bytes() {
    let mut payload = vec![3u8];
    payload.extend(std::iter::repeat_n(0xAB, 52 * 2 + 5));
    let reports = build_wallpaper_reports(&payload).unwrap();
    assert_eq!(reports.len(), 3);
    assert_eq!(reports[0][6], 3);
    assert_eq!(reports[0][7], 3);
    assert_eq!(reports[2][8], 2);
}

#[test]
fn response_frames_parse() {
    let raw = from_hex("2fbbec660002080017");
    let frame = parse_response_frame(&raw).unwrap();
    assert_eq!(frame.command, 0x66);
    assert_eq!(frame.payload, vec![0x08, 0x00]);
    assert_eq!(frame.protocol, 236);

    let lighting = from_hex("2fbbec6a000e200101ff000064050200ff003c03e9");
    let parsed = parse_response_frame(&lighting).unwrap();
    let state = parse_lighting_state(&parsed.payload).unwrap();
    assert_eq!(state.array_index, 32);
    assert_eq!(state.current_effect, 1);
    assert_eq!(state.effects.len(), 2);
    assert_eq!(state.effects[0].brightness, 100);
}

#[test]
fn checksum_fallback_to_zero_start() {
    // 构造一条校验和按 [0..] 累加的响应帧：0x2F 与 0xBB 也计入。
    let mut frame = vec![0x2F, 0xBB, 0xEC, 0x66, 0x00, 0x01, 0x08];
    let alt: u32 = frame.iter().map(|b| *b as u32).sum();
    frame.push((alt & 0xFF) as u8);
    let parsed = parse_response_frame(&frame).unwrap();
    assert_eq!(parsed.payload, vec![0x08]);
}

#[test]
fn roundtrip_build_and_parse() {
    for len in 0..=53usize {
        let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let frame = build_frame(DeviceProtocol::Ec, Command::TextSet, &payload).unwrap();
        let parsed = parse_frame(&frame).unwrap();
        assert_eq!(parsed.payload, payload);
        assert_eq!(parsed.command, Command::TextSet.value());
    }
}

#[test]
fn payload_too_large_is_rejected() {
    let payload = vec![0u8; REPORT_SIZE - 6];
    assert!(build_frame(DeviceProtocol::Ec, Command::TextSet, &payload).is_err());
}

#[test]
fn custom_text_truncates_by_columns() {
    let bytes = custom_text_bytes("abcdefghijklmnopqrstuvwxyz", 16).unwrap();
    // 16 个全角列 = 32 个 ASCII 列，取 32 字符上限里能放下的部分。
    assert!(bytes.len() <= 32);
    let wide = custom_text_bytes("花再 Halo 像素条灯光效果测试文本", 16).unwrap();
    assert!(wide.len() <= 48);
}

#[test]
fn custom_text_chunk_parses_and_rejects_bad_source() {
    let payload = [0u8, 16, 50, 5, b'h', b'e', b'l', b'l', b'o'];
    let chunk = parse_custom_text_chunk(&payload).unwrap();
    assert_eq!(chunk.total_length, 5);
    assert_eq!(chunk.data, b"hello");
    let mut bad = payload;
    bad[0] = 1;
    assert!(parse_custom_text_chunk(&bad).is_err());
}
