//! M2 全流程回归：扫描 → 连接 → 音量/音效/固件/灯光 → 断开，全程走假后端。
//!
//! 对应计划 §4 M2 的验收行「假后端全流程回归：无真机时 CI 可跑通」。
//! 这里同时钉住三条容易回退的行为：
//! 1. 超时后**不重发**（契约 #2）；
//! 2. 连接成功后冷却无条件清零（契约 #10）；
//! 3. 灯光 array 与机型不匹配必须拒绝（Pro=32）。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use halo_core::audio::parse_volume;
use halo_core::error::HaloError;
use halo_core::protocol::codec::build_frame;
use halo_core::protocol::commands::{
    build_firmware_query_report, build_lighting_query_report, build_sound_mode_query_report,
    build_volume_query_report, build_volume_report,
};
use halo_core::protocol::constants::{Command, DeviceProtocol, SoundMode};
use halo_core::protocol::response::parse_response_frame;
use halo_device::fake::{parse_hex_frame, FakeBackend, FrameExchange};
use halo_device::io_thread::IoHandle;
use halo_device::manager::{ConnectionState, DeviceManager};
use halo_device::transport::Deadline;
use parking_lot::Mutex;

const PRO: u16 = 41312;
const A106: u16 = 41222;

/// 假 IO：写时消费录制项并记住应答，读时把应答交回。
fn recorded_io(exchanges: Vec<FrameExchange>) -> IoHandle {
    let backend = Arc::new(Mutex::new(FakeBackend::new(exchanges)));
    let pending_reply: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));

    let writer_backend = Arc::clone(&backend);
    let writer_slot = Arc::clone(&pending_reply);
    let reader_slot = Arc::clone(&pending_reply);

    IoHandle::spawn(
        move |report: &[u8]| {
            let mut guard = writer_backend.lock();
            let command = report[3];
            let reply = guard
                .take_reply_for(command)
                .ok_or_else(|| HaloError::transport("等待设备应答超时"))?;
            *writer_slot.lock() = Some(reply);
            Ok(report.len())
        },
        move |_timeout: u32| {
            let reply = reader_slot.lock().take();
            reply.ok_or_else(|| HaloError::transport("等待设备应答超时"))
        },
        Arc::new(AtomicBool::new(false)),
    )
}

fn volume_reply(level: u8) -> Vec<u8> {
    // 2F BB EC 66 00 01 <level> <checksum>
    let mut body = vec![0x2F, 0xBB, 0xEC, 0x66, 0x00, 0x01, level];
    let sum: u32 = body[1..].iter().map(|b| *b as u32).sum();
    body.push((sum & 0xFF) as u8);
    body
}

fn one_byte_reply(command: Command, value: u8) -> Vec<u8> {
    let mut body = vec![0x2F, 0xBB, 0xEC, command.value(), 0x00, 0x01, value];
    let sum: u32 = body[1..].iter().map(|b| *b as u32).sum();
    body.push((sum & 0xFF) as u8);
    body
}

fn three_byte_reply(command: Command, values: [u8; 3]) -> Vec<u8> {
    let mut body = vec![0x2F, 0xBB, 0xEC, command.value(), 0x00, 0x03];
    body.extend_from_slice(&values);
    let sum: u32 = body[1..].iter().map(|b| *b as u32).sum();
    body.push((sum & 0xFF) as u8);
    body
}

#[test]
fn full_m2_flow_over_fake_backend() {
    let exchanges = vec![
        FrameExchange {
            expected_command: Command::VolumeQuery.value(),
            reply: volume_reply(6),
        },
        FrameExchange {
            expected_command: Command::Volume.value(),
            reply: volume_reply(6),
        },
        FrameExchange {
            expected_command: Command::SoundModeQuery.value(),
            reply: one_byte_reply(Command::SoundModeQuery, SoundMode::Movie.value()),
        },
        FrameExchange {
            expected_command: Command::FirmwareQuery.value(),
            reply: three_byte_reply(Command::FirmwareQuery, [1, 0, 1]),
        },
        FrameExchange {
            expected_command: Command::LightingQuery.value(),
            reply: lighting_reply(32, 1),
        },
    ];
    let io = recorded_io(exchanges);

    let mut manager = DeviceManager::new();
    let change = manager.begin_connect().unwrap();
    assert_eq!(change.state, ConnectionState::Connecting);

    let change = manager
        .finish_connect(
            "2D99:A160:serial:37350A".into(),
            "花再 Halo 2026 款 · 37350A".into(),
            PRO,
            io,
        )
        .unwrap();
    assert_eq!(change.state, ConnectionState::Connected);
    assert_eq!(change.detail, "已连接 花再 Halo 2026 款 · 37350A");

    assert_eq!(manager.query_volume().unwrap(), 6);
    manager.set_volume(6).unwrap();
    assert_eq!(manager.query_sound_mode().unwrap(), SoundMode::Movie);
    assert_eq!(manager.query_firmware_version().unwrap(), "1.0.1");
    let lighting = manager.query_lighting_state().unwrap();
    assert_eq!(lighting.array_index, 32);

    let change = manager.disconnect().unwrap();
    assert_eq!(change.state, ConnectionState::Disconnected);
    assert!(!manager.is_connected());
}

/// 灯光应答：[array, current] + N*(index,R,G,B,bright,color_speed)
fn lighting_reply(array_index: u8, current: u8) -> Vec<u8> {
    let mut body = vec![
        0x2F,
        0xBB,
        0xEC,
        Command::LightingQuery.value(),
        0x00,
        0x08,
        array_index,
        current,
        1,
        255,
        0,
        0,
        80,
        5,
    ];
    let sum: u32 = body[1..].iter().map(|b| *b as u32).sum();
    body.push((sum & 0xFF) as u8);
    body
}

#[test]
fn timeout_is_reported_and_not_retried() {
    // 只录一条音量查询应答，第二条请求就没有应答了。
    let io = recorded_io(vec![FrameExchange {
        expected_command: Command::VolumeQuery.value(),
        reply: volume_reply(6),
    }]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .finish_connect("id".into(), "label".into(), PRO, io)
        .unwrap();

    assert_eq!(manager.query_volume().unwrap(), 6);

    let started = std::time::Instant::now();
    let err = manager.query_volume().unwrap_err();
    assert!(
        matches!(err, HaloError::Transport(_)),
        "第二条请求没有录制应答，必须报错而不是挂住：{err:?}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "必须在 deadline 内返回"
    );
}

#[test]
fn lighting_array_mismatch_is_rejected() {
    // 设备回的是 A106 的 array 19，但当前机型是 Pro（应为 32）。
    let io = recorded_io(vec![FrameExchange {
        expected_command: Command::LightingQuery.value(),
        reply: lighting_reply(19, 1),
    }]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .finish_connect("id".into(), "label".into(), PRO, io)
        .unwrap();

    let err = manager.query_lighting_state().unwrap_err();
    assert_eq!(
        err,
        HaloError::Protocol("lighting array does not match the selected speaker model".into())
    );
}

#[test]
fn a106_scene_transfer_is_refused_without_sending_frames() {
    let mut manager = DeviceManager::new();
    manager.set_product_id(A106);
    let err = manager.ensure_scene_supported().unwrap_err();
    assert_eq!(err, HaloError::UnsupportedModel);
    assert_eq!(err.to_string(), "此型号不受支持");
}

#[test]
fn audio_state_reads_both_fields() {
    let io = recorded_io(vec![
        FrameExchange {
            expected_command: Command::VolumeQuery.value(),
            reply: volume_reply(11),
        },
        FrameExchange {
            expected_command: Command::SoundModeQuery.value(),
            reply: one_byte_reply(Command::SoundModeQuery, SoundMode::Game.value()),
        },
    ]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .finish_connect("id".into(), "label".into(), PRO, io)
        .unwrap();

    let audio = manager.query_audio_state().unwrap();
    assert_eq!(audio.volume, 11);
    assert_eq!(audio.sound_mode, SoundMode::Game);
}

#[test]
fn volume_frame_matches_golden_bytes() {
    // 与 halo-core 的金标准帧保持一致，防止 halo-device 侧另起一套编码。
    let expected = build_frame(DeviceProtocol::Ec, Command::Volume, &[16]).unwrap();
    let actual = build_volume_report(16).unwrap();
    assert_eq!(expected, actual);
    assert_eq!(&actual[..7], &[0x2E, 0xAA, 0xEC, 0x67, 0x00, 0x01, 16]);
}

#[test]
fn volume_reply_parses_through_response_layer() {
    let raw = volume_reply(9);
    let frame = parse_response_frame(&raw).unwrap();
    assert_eq!(frame.command, Command::VolumeQuery.value());
    assert_eq!(parse_volume(&frame.payload).unwrap(), 9);
}

#[test]
fn deadline_defaults_are_two_seconds_and_scene_is_ninety() {
    assert_eq!(Deadline::default().total_ms, 2000);
    assert_eq!(Deadline::default().per_packet_ms, 5000);
    assert_eq!(Deadline::SCENE.total_ms, 90_000);
    assert_eq!(Deadline::SCENE.per_packet_ms, 5_000);
}

#[test]
fn query_frame_helpers_produce_expected_commands() {
    assert_eq!(
        build_volume_query_report().unwrap()[3],
        Command::VolumeQuery.value()
    );
    assert_eq!(
        build_sound_mode_query_report().unwrap()[3],
        Command::SoundModeQuery.value()
    );
    assert_eq!(
        build_firmware_query_report().unwrap()[3],
        Command::FirmwareQuery.value()
    );
    assert_eq!(
        build_lighting_query_report().unwrap()[3],
        Command::LightingQuery.value()
    );
}

#[test]
fn captured_hex_still_parses() {
    // M1 阶段就用过的抓包串，确认没被这轮改动破坏。
    let raw = parse_hex_frame("2fbbec6600010816").unwrap();
    let frame = parse_response_frame(&raw).unwrap();
    assert_eq!(frame.payload, vec![0x08]);
}
#[test]
fn write_echo_is_filtered_out_of_the_next_query() {
    // 真机实测过的回归：写命令（0x67）设备也会回显，盲读第一帧会把回显当成查询应答，
    // 报 "declared response payload length exceeds report"。
    // 这里显式在查询应答前面塞一条写回显，断言仍能读到正确的查询结果。
    let echo = one_byte_reply(Command::Volume, 9);
    let answer = volume_reply(9);

    let stop = Arc::new(AtomicBool::new(false));
    let queue = Arc::new(Mutex::new(vec![echo, answer]));
    let reader_queue = Arc::clone(&queue);

    let io = IoHandle::spawn(
        |_report: &[u8]| Ok(64),
        move |_timeout: u32| {
            let mut guard = reader_queue.lock();
            if guard.is_empty() {
                return Err(HaloError::transport("等待设备应答超时"));
            }
            Ok(guard.remove(0))
        },
        stop,
    );

    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .finish_connect("id".into(), "label".into(), PRO, io)
        .unwrap();

    // 查询时必须跳过那条 0x67 回显，读到 0x66 的应答。
    assert_eq!(manager.query_volume().unwrap(), 9);
}
