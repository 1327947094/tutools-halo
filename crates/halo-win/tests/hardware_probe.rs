//! 真机自检：枚举 + 连接 + 音量查询。默认 `#[ignore]`，需要插着设备时手动跑：
//!
//! ```text
//! cargo test -p halo-win --offline -- --ignored --nocapture hardware_probe
//! ```
//!
//! 它不属于 CI 门禁（无设备的机器上会被跳过），但它是 M2「真机验收」的证据来源。

#![cfg(windows)]

use halo_core::audio::parse_volume;
use halo_core::protocol::commands::build_volume_query_report;
use halo_core::protocol::response::parse_response_frame;
use halo_win::enumerate::{diagnostics_line, enumerate_all_devices, enumerate_halo_devices};

#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn hardware_probe_enumerates_and_queries_volume() {
    let all = enumerate_all_devices();
    println!("=== 全部 HID collection：{} 台 ===", all.len());
    for info in &all {
        println!("{}\n---", diagnostics_line(info));
    }

    let candidates = enumerate_halo_devices();
    println!("=== 可控制候选：{} 台 ===", candidates.len());
    for info in &candidates {
        println!(
            "{} | selection_id={} | out_len={}",
            info.display_label(),
            info.selection_id,
            info.output_report_length
        );
    }
    assert!(
        !candidates.is_empty(),
        "没有发现可控制音响：请确认 PixelBar Pro 已插好"
    );

    let mut backend = halo_win::hid::create_backend();
    backend.open(&candidates[0]).expect("打开设备失败");

    let query = build_volume_query_report().expect("构造音量查询帧失败");
    backend.write_report(&query).expect("写入音量查询帧失败");
    let reply = backend.read_report(1200).expect("读取音量应答超时");
    println!("音量应答原始字节：{:02X?}", reply);

    let frame = parse_response_frame(&reply).expect("解析音量应答失败");
    let level = parse_volume(&frame.payload).expect("音量载荷无效");
    println!("当前音量：{level}");

    let firmware = halo_core::protocol::commands::build_firmware_query_report().unwrap();
    backend.write_report(&firmware).expect("写入固件查询帧失败");
    if let Ok(raw) = backend.read_report(1200) {
        if let Ok(frame) = parse_response_frame(&raw) {
            match halo_core::audio::parse_firmware_version(&frame.payload) {
                Ok(version) => println!("固件版本：{version}"),
                Err(err) => println!("固件解析失败：{err}"),
            }
        }
    }

    backend.close();
}
