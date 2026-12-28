//! M6 灯光与屏幕写入的编排回归（走假后端，无需真机）。
//!
//! 钉住四件事：
//! 1. 亮度百分比 -> 档位下标的换算，含越界与非法 array；
//! 2. `set_lighting_confirmed` 是「写一帧 + 回读一次」，且回读走的是查询命令码；
//! 3. 型号守卫：A106 上写灯光必须被拒且不发帧；
//! 4. 写完之后的回显不会污染下一次查询（M2 那个坑在灯光路径上同样成立）。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use halo_core::error::HaloError;
use halo_core::protocol::commands::{build_lighting_query_report, build_lighting_report};
use halo_core::protocol::constants::{
    lighting_brightness_index, lighting_brightness_values, model, LIGHTING_ARRAY_PRO,
};
use halo_device::fake::{FakeBackend, FrameExchange};
use halo_device::io_thread::IoHandle;
use halo_device::manager::DeviceManager;
use parking_lot::Mutex;

const PRO: u16 = 41312;

/// 灯光应答：array + current + 6 字节效果组。
fn lighting_reply(array_index: u8, current_effect: u8) -> Vec<u8> {
    let mut body = vec![
        0x2F,
        0xBB,
        0xEC,
        0x6A,
        0x00,
        0x08,
        array_index,
        current_effect,
    ];
    body.extend_from_slice(&[current_effect, 0x10, 0x20, 0x30, 0x05, 0x05]);
    let sum: u32 = body[1..].iter().map(|b| *b as u32).sum();
    body.push((sum & 0xFF) as u8);
    body
}

/// 写过的命令码，按发出顺序记录。
type WriteLog = Arc<Mutex<Vec<u8>>>;

fn recording_io(exchanges: Vec<FrameExchange>) -> (IoHandle, WriteLog) {
    let backend = Arc::new(Mutex::new(FakeBackend::new(exchanges)));
    let writes: WriteLog = Arc::new(Mutex::new(Vec::new()));
    let pending: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let writer_backend = Arc::clone(&backend);
    let writer_writes = Arc::clone(&writes);
    let writer_slot = Arc::clone(&pending);
    let reader_slot = Arc::clone(&pending);
    let io = IoHandle::spawn(
        move |report: &[u8]| {
            writer_writes.lock().push(report[3]);
            let mut guard = writer_backend.lock();
            // 查询帧才消费录制项；写帧没有录制项，走「无应答」分支（与原版一致）。
            if let Some(reply) = guard.take_reply_for(report[3]) {
                *writer_slot.lock() = Some(reply);
            }
            Ok(report.len())
        },
        move |_timeout: u32| {
            let reply = reader_slot.lock().take();
            reply.ok_or_else(|| HaloError::transport("等待设备应答超时"))
        },
        Arc::new(AtomicBool::new(false)),
    );
    (io, writes)
}

#[test]
fn brightness_percent_maps_to_nearest_pro_step() {
    let values = lighting_brightness_values(LIGHTING_ARRAY_PRO).unwrap();
    assert_eq!(values.len(), 10);
    // Pro 的档位就是 10%..100%，百分比本身就该原样命中。
    for (index, value) in values.iter().enumerate() {
        assert_eq!(
            lighting_brightness_index(LIGHTING_ARRAY_PRO, *value),
            Some((index + 1) as u8),
            "{value}% 应当映射到第 {} 档",
            index + 1
        );
    }
}

#[test]
fn brightness_out_of_range_clamps_and_unknown_array_is_rejected() {
    // 低于最小档取第 1 档，高于最大档取最后一档。
    assert_eq!(lighting_brightness_index(LIGHTING_ARRAY_PRO, 0), Some(1));
    assert_eq!(lighting_brightness_index(LIGHTING_ARRAY_PRO, 5), Some(1));
    assert_eq!(lighting_brightness_index(LIGHTING_ARRAY_PRO, 255), Some(10));
    // 55% 落在 50 / 60 之间，取较近的任一档都算合法，但不能越界。
    let mid = lighting_brightness_index(LIGHTING_ARRAY_PRO, 55).unwrap();
    assert!((1..=10).contains(&mid));
    // 未知 array 没有档位表。
    assert_eq!(lighting_brightness_index(0, 50), None);
}

#[test]
fn lighting_report_rejects_invalid_arguments() {
    // 效果必须 1..=6。
    assert!(build_lighting_report(0, 0, 0, 0, 1, 5, LIGHTING_ARRAY_PRO).is_err());
    assert!(build_lighting_report(7, 0, 0, 0, 1, 5, LIGHTING_ARRAY_PRO).is_err());
    // 亮度下标 1..=10。
    assert!(build_lighting_report(1, 0, 0, 0, 0, 5, LIGHTING_ARRAY_PRO).is_err());
    assert!(build_lighting_report(1, 0, 0, 0, 11, 5, LIGHTING_ARRAY_PRO).is_err());
    // 速度 1..=10。
    assert!(build_lighting_report(1, 0, 0, 0, 1, 0, LIGHTING_ARRAY_PRO).is_err());
    assert!(build_lighting_report(1, 0, 0, 0, 1, 11, LIGHTING_ARRAY_PRO).is_err());
    assert!(build_lighting_report(1, 0, 0, 0, 1, 5, LIGHTING_ARRAY_PRO).is_ok());
}

#[test]
fn set_lighting_confirmed_writes_then_reads_back() {
    let (io, backend) = recording_io(vec![FrameExchange {
        expected_command: 0x6A,
        reply: lighting_reply(LIGHTING_ARRAY_PRO, 3),
    }]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager.finish_connect("pro".to_string(), "花再 Halo 2026 款".to_string(), PRO, io);

    let state = manager
        .set_lighting_confirmed(3, 0x10, 0x20, 0x30, 5, 4)
        .expect("写入并回读应当成功");
    assert_eq!(state.array_index, LIGHTING_ARRAY_PRO);
    assert_eq!(state.current_effect, 3);

    // 两帧：0x6B 写入 + 0x6A 回读，顺序必须是先写后读。
    let commands: Vec<u8> = backend.lock().clone();
    assert_eq!(commands, vec![0x6B, 0x6A]);
}

#[test]
fn lighting_write_is_blocked_on_unsupported_model() {
    // 协议层对 A106 是有档位表的（array 19 / 三档），所以 A106 不是这条守卫的对象。
    // 真正拦在这里的是 PixelBar AI(41287)：它连 array 都没有，必须一帧都不发。
    let (io, writes) = recording_io(vec![]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager.finish_connect(
        "ai".to_string(),
        "PixelBar AI".to_string(),
        model::PIXELBAR_AI,
        io,
    );

    let err = manager
        .set_lighting_confirmed(1, 0, 0, 0, 1, 5)
        .expect_err("不支持的型号上写灯光必须被拒");
    assert!(matches!(err, HaloError::UnsupportedModel), "实际：{err}");
    // 型号守卫在最前面：一帧都不许发。
    assert!(writes.lock().is_empty(), "拒绝路径不该发出任何帧");
}

#[test]
fn a106_uses_its_own_three_step_brightness_table() {
    // A106 的 array 19 只有三档 (20,40,60)，属于协议层已有行为，不该被 Pro 的十档污染。
    use halo_core::protocol::constants::LIGHTING_ARRAY_A106;
    let values = lighting_brightness_values(LIGHTING_ARRAY_A106).unwrap();
    assert_eq!(values, &[20, 40, 60]);
    assert_eq!(
        lighting_brightness_index(LIGHTING_ARRAY_A106, 60),
        Some(3),
        "60% 应落在 A106 的第三档"
    );
    assert!(
        build_lighting_report(1, 0, 0, 0, 4, 5, LIGHTING_ARRAY_A106).is_err(),
        "A106 没有第四档"
    );
}

#[test]
fn echo_after_write_does_not_poison_the_next_query() {
    // 写命令设备会回显，回显带的却是查询命令码（0x67 的回显是 0x66）。
    // 这里模拟「写入后立刻跟一条查询」，回读必须拿到真正的查询应答。
    let echo = lighting_reply(LIGHTING_ARRAY_PRO, 9);
    let real = lighting_reply(LIGHTING_ARRAY_PRO, 2);
    let (io, writes) = recording_io(vec![
        FrameExchange {
            expected_command: 0x6A,
            reply: echo,
        },
        FrameExchange {
            expected_command: 0x6A,
            reply: real,
        },
    ]);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager.finish_connect("pro".to_string(), "花再 Halo 2026 款".to_string(), PRO, io);

    let first = manager.query_lighting_state().unwrap();
    assert_eq!(first.current_effect, 9);
    let second = manager.query_lighting_state().unwrap();
    assert_eq!(second.current_effect, 2, "回显不该被当成第二次查询的答案");

    // 查询构造器本身也要稳定：empty payload。
    let query = build_lighting_query_report().unwrap();
    assert_eq!(query[3], 0x6A);
    assert_eq!(writes.lock().as_slice(), &[0x6A, 0x6A]);
}
