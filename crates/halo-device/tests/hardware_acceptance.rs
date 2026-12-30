//! 真机验收（计划 §4 M2 剩下两条）：
//!
//! 1. **拔插 20 次不泄漏句柄** —— `handle_leak_after_20_open_close_cycles`
//! 2. **真机写入能改设备状态且可回滚** —— `writes_change_device_state_and_roll_back`
//!
//! 两个都默认 `#[ignore]`，只在接好 PixelBar Pro 的机器上手动跑：
//!
//! ```text
//! cargo test -p halo-device --offline -- --ignored --nocapture hardware
//! ```
//!
//! 写入测试**刻意不使用 SetVolumeConfirm** 之类的猜测式确认，而是「读原值 → 写新值 →
//! 回读断言 → 恢复原值」的闭环；任何一步失败都会在 finally 语义里尽力恢复。
//! 只碰音量与音效模式这两个可逆、可观察的状态，不动灯光（会闪）与场景（会改槽位）。

#![cfg(windows)]

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use halo_core::protocol::constants::SoundMode;
use halo_device::io_thread::{IoHandle, READ_TIMEOUT_MS};
use halo_device::manager::DeviceManager;
use halo_win::hid::{create_backend, HidBackend};
use halo_win::win_util::process_handle_count;

/// 取第一台可控制候选，没有就直接失败（真机验收不该静默通过）。
fn require_device() -> halo_win::hid::DeviceInfo {
    let candidates = halo_win::enumerate::enumerate_halo_devices();
    assert!(
        !candidates.is_empty(),
        "没有发现可控制音响：真机验收测试需要接好 PixelBar Pro"
    );
    candidates.into_iter().next().unwrap()
}

/// 打开设备并包成 IoHandle，返回 (manager, backend 句柄持有者)。
fn connect(
    device: &halo_win::hid::DeviceInfo,
) -> (DeviceManager, Arc<parking_lot::Mutex<Box<dyn HidBackend>>>) {
    let mut backend = create_backend();
    backend.open(device).expect("打开设备失败");
    let shared = Arc::new(parking_lot::Mutex::new(backend));

    let writer = Arc::clone(&shared);
    let reader = Arc::clone(&shared);
    let io = IoHandle::spawn(
        move |report: &[u8]| {
            let mut guard = writer.lock();
            guard
                .write_report(report)
                .map_err(|err| halo_core::HaloError::transport(err.to_string()))
        },
        move |_timeout: u32| {
            let mut guard = reader.lock();
            guard
                .read_report(READ_TIMEOUT_MS)
                .map_err(|err| halo_core::HaloError::transport(err.to_string()))
        },
        Arc::new(AtomicBool::new(false)),
    );

    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .finish_connect(
            device.selection_id.clone(),
            device.display_label(),
            device.product_id,
            io,
        )
        .expect("连接登记失败");
    (manager, shared)
}

#[test]
#[ignore = "需要插着 Halo，仅查询校时能力，不修改时钟"]
fn hardware_clock_capability_readonly() {
    let device = require_device();
    let (manager, _backend) = connect(&device);
    let format = manager.query_clock_format().expect("查询 D8 失败");
    println!("PID={:04X} clock={format:?}", device.product_id);
}

/// 验收 1：连续 20 轮 open/close，句柄数不得增长。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn handle_leak_after_20_open_close_cycles() {
    let device = require_device();
    println!("设备：{}", device.display_label());

    // 先温一次，避免首次加载 DLL 等一次性分配被算成泄漏。
    {
        let mut backend = create_backend();
        backend.open(&device).expect("预热打开失败");
        backend.close();
    }

    let baseline = process_handle_count().expect("GetProcessHandleCount 失败");
    println!("基线句柄数：{baseline}");

    for round in 1..=20 {
        let mut backend = create_backend();
        backend
            .open(&device)
            .unwrap_or_else(|err| panic!("第 {round} 轮打开失败：{err}"));
        // 打开后必须真的读写一次，否则句柄可能根本没被真正占用。
        let query = halo_core::protocol::commands::build_volume_query_report().unwrap();
        backend.write_report(&query).expect("写失败");
        let _reply = backend.read_report(READ_TIMEOUT_MS).expect("读失败");
        backend.close();
    }

    let after = process_handle_count().expect("GetProcessHandleCount 失败");
    println!("20 轮后句柄数：{after}（基线 {baseline}）");

    // 允许少量抖动（线程池 / 日志缓冲），但绝不允许每轮涨一个。
    assert!(
        after <= baseline + 2,
        "句柄泄漏：20 轮 open/close 从 {baseline} 涨到 {after}"
    );
}

/// 验收 2：真机写入能改变设备状态，且能回滚到原值。
#[test]
#[ignore = "会真实修改设备音量/音效，需要插着 PixelBar Pro 才能跑"]
fn writes_change_device_state_and_roll_back() {
    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    println!("设备：{}", device.display_label());

    let before = manager.query_audio_state().expect("读取初始音频状态失败");
    println!(
        "初始：音量={} 音效={}",
        before.volume,
        before.sound_mode.label()
    );

    // ---- 音量：切到与当前不同的一档，回读确认后再回滚 ----
    // 先写完 + 先回滚，最后才断言：断言一旦 panic，设备不会停在改过的状态上。
    let target_volume = if before.volume == 8 { 9 } else { 8 };
    let written_volume = manager
        .set_volume(target_volume)
        .and_then(|()| manager.query_volume());
    let restored_volume = manager
        .set_volume(before.volume)
        .and_then(|()| manager.query_volume());

    // ---- 音效模式：同样先写、先回滚、最后一起断言 ----
    let target_mode = match before.sound_mode {
        SoundMode::Music => SoundMode::Game,
        _ => SoundMode::Music,
    };
    let written_mode = manager
        .set_sound_mode(target_mode)
        .and_then(|()| manager.query_sound_mode());
    let restored_mode = manager
        .set_sound_mode(before.sound_mode)
        .and_then(|()| manager.query_sound_mode());

    manager.disconnect();

    // 设备已回到原状态，此时断言才安全。
    match written_volume {
        Ok(actual) => {
            println!("写音量 {target_volume} → 回读 {actual}");
            assert_eq!(actual, target_volume, "音量写入未生效");
        }
        Err(err) => panic!("音量写入或回读失败：{err}"),
    }
    match written_mode {
        Ok(actual) => {
            println!("写音效 {target_mode:?} → 回读 {actual:?}");
            assert_eq!(actual, target_mode, "音效写入未生效");
        }
        Err(err) => panic!("音效写入或回读失败：{err}"),
    }
    match restored_volume {
        Ok(actual) => {
            println!("恢复后音量：{actual}（原值 {}）", before.volume);
            assert_eq!(actual, before.volume, "音量未恢复到原值");
        }
        Err(err) => panic!("恢复音量失败：{err}"),
    }
    match restored_mode {
        Ok(actual) => {
            println!("恢复后音效：{actual:?}（原值 {:?}）", before.sound_mode);
            assert_eq!(actual, before.sound_mode, "音效模式未恢复到原值");
        }
        Err(err) => panic!("恢复音效失败：{err}"),
    }
}

/// 验收 2 的补充：确认真机读回的灯光 array 与 Pro 期望值一致（只读，不改状态）。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn lighting_array_matches_pro_expectation() {
    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    let state = manager.query_lighting_state().expect("读取灯光状态失败");
    println!(
        "灯光：array={} 当前效果={} 组数={}",
        state.array_index,
        state.current_effect,
        state.effects.len()
    );
    assert_eq!(state.array_index, 32, "Pro 的灯光 array 必须是 32");
    assert!(!state.effects.is_empty(), "灯光状态应至少返回一个效果组");
    manager.disconnect();
}

// ---------------------------------------------------------------------------
// M3 真机验收：屏幕状态读回 + 原生文字上屏 + 歌词 lane
// ---------------------------------------------------------------------------

/// 验收 4：能读回设备当前的完整屏幕状态（CM_EE），并完成一次性首屏捕获。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn screen_state_can_be_read_and_captured() {
    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    manager.activate_device(&device.selection_id);

    // 直接查询：必须解析出可重放的 9 字节写组。
    let state = manager.query_screen_state().expect("CM_EE 查询失败");
    assert!(
        !state.settings.is_empty(),
        "屏幕状态不应为空：{:?}",
        state.settings
    );
    for setting in &state.settings {
        assert_eq!(setting[0], 1, "每条写组首字节必须是 1：{setting:?}");
    }
    println!("屏幕状态：{} 条写组 {state:?}", state.settings.len());

    // 首屏捕获：一次性语义，第二次必须走缓存。
    let captured = manager.capture_initial_screen_state();
    assert!(captured.is_some(), "首屏捕获必须拿到状态");
    assert!(manager.screen_capture_complete());
    let again = manager.capture_initial_screen_state();
    assert_eq!(captured, again, "第二次捕获必须是缓存值");
}

/// 验收 5：原生文字能上屏，并且布局/颜色命令都发得出去。
///
/// 写的是可读的短文本，跑完把屏幕还原成捕获到的首屏状态（尽力而为）。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn custom_text_reaches_device_and_restores() {
    use halo_core::protocol::constants::{TextColor, TextLayout};

    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    manager.activate_device(&device.selection_id);

    let original = manager.capture_initial_screen_state();
    let outcome = manager.send_custom_text("HALO M3", TextLayout::Center, TextColor::Cyan);
    assert!(outcome.is_ok(), "原生文字下发失败：{:?}", outcome.err());

    // 契约 #10 的对照：刚发完不该立刻处于冷却。
    let now = std::time::Instant::now();
    let context = manager.contexts().active().expect("上下文必须存在");
    assert!(
        context
            .cooldowns
            .check_native(TextLayout::Center, now)
            .is_ok(),
        "成功发送后不应进入 2 s 冷却"
    );
    assert!(context.custom_text_modified, "发送成功后应置脏标记");

    // 恢复：有首屏状态就走重放。
    if let Some(state) = original {
        let restored = manager.restore_screen_state(&state);
        println!("恢复首屏状态：{restored:?}");
    } else {
        let _ = manager.restore_initial_screen_state();
    }
}

/// 验收 6：歌词 lane（source-0E）能下发，且布局走 VerticalSwitch。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn lyric_lane_accepts_vertical_switch_layout() {
    use halo_core::protocol::constants::{TextColor, TextLayout};

    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    manager.activate_device(&device.selection_id);

    let outcome =
        manager.send_lyric_text("第一行歌词", TextLayout::VerticalSwitch, TextColor::White);
    assert!(outcome.is_ok(), "歌词 lane 下发失败：{:?}", outcome.err());

    // 关掉歌词，避免把设备留在歌词模式。
    let closed = manager.restore_music_lyrics();
    println!("关闭歌词：{closed:?}");
}

/// 验收 7：场景型号守卫在真机上也拦得住 —— A106 资源不得发出任何帧。
#[test]
#[ignore = "需要插着 PixelBar Pro 才能跑"]
fn scene_guard_blocks_foreign_model_on_real_device() {
    let device = require_device();
    let (mut manager, _backend) = connect(&device);
    manager.activate_device(&device.selection_id);

    let err = manager
        .apply_scene_resource(41222, &[0, 1, 2, 3])
        .expect_err("A106 资源必须被型号守卫拒绝");
    assert_eq!(err, halo_core::error::HaloError::SceneModelMismatch);
}
