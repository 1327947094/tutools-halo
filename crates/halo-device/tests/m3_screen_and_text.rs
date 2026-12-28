//! M3：屏幕状态捕获/恢复、文本通道编排、场景型号守卫（计划 §4 M3、§6.2 第 5/6 条）。
//!
//! 全部走 `FakeBackend` 驱动的 `IoHandle`，不依赖真机 —— 真机验收单独在
//! `hardware_acceptance.rs` 的 `#[ignore]` 用例里跑。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use halo_core::error::HaloError;
use halo_core::protocol::codec::build_frame;
use halo_core::protocol::constants::{Command, DeviceProtocol, TextColor, TextLayout, REPORT_SIZE};
use halo_device::io_thread::IoHandle;
use halo_device::manager::DeviceManager;

const PRO: u16 = 41312;
const A106: u16 = 41222;

// ---------------------------------------------------------------------------
// 测试用 IO：记录所有发出的帧，按需给出应答
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Recorder {
    written: Arc<parking_lot::Mutex<Vec<[u8; REPORT_SIZE]>>>,
    /// 下一次 query 要回什么 payload；`None` 表示不应答（触发超时 / 失败路径）。
    reply: Arc<parking_lot::Mutex<Option<Vec<u8>>>>,
}

impl Recorder {
    fn new() -> Self {
        Self::default()
    }

    fn written(&self) -> Vec<[u8; REPORT_SIZE]> {
        self.written.lock().clone()
    }

    fn command_codes(&self) -> Vec<u8> {
        self.written.lock().iter().map(|frame| frame[3]).collect()
    }

    /// 造一个已连接 `ProductID` 的 manager。
    fn manager(product_id: u16) -> (DeviceManager, Recorder) {
        let recorder = Recorder::new();
        let io = recorder.make_io();
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        // 先切上下文再登记连接：与真实连接序列一致（第 5 步 activate，第 9~12 步 finish）。
        manager.activate_device("test:selection");
        manager
            .finish_connect(
                "test:selection".into(),
                "花再 Halo 2026 款 · 37350A".into(),
                product_id,
                io,
            )
            .expect("代次有效，连接必须登记成功");
        (manager, recorder)
    }

    fn make_io(&self) -> IoHandle {
        let written = Arc::clone(&self.written);
        let reply = Arc::clone(&self.reply);
        // 应答必须带上**刚发出的那条命令码**：`request_matching` 按命令码过滤，
        // 回错码会被判为「不是我要的应答」从而一直等到超时。
        let last_command = Arc::new(parking_lot::Mutex::new(0u8));
        let command_slot = Arc::clone(&last_command);
        IoHandle::spawn(
            move |report: &[u8]| {
                let mut frame = [0u8; REPORT_SIZE];
                frame.copy_from_slice(&report[..REPORT_SIZE]);
                *command_slot.lock() = frame[3];
                written.lock().push(frame);
                Ok(REPORT_SIZE)
            },
            move |_timeout: u32| match reply.lock().clone() {
                Some(payload) => {
                    let command = *last_command.lock();
                    // 应答帧：2F BB EC + 命令码 + 长度 + payload + 校验和。
                    let mut raw = vec![0x2F, 0xBB, 0xEC, command, 0x00, payload.len() as u8];
                    raw.extend_from_slice(&payload);
                    let sum: u8 = raw[1..]
                        .iter()
                        .fold(0u8, |acc, byte| acc.wrapping_add(*byte));
                    raw.push(sum);
                    Ok(raw)
                }
                None => Err(halo_device::transport::TransportError::Timeout.into()),
            },
            Default::default(),
        )
    }
}

// ---------------------------------------------------------------------------
// 场景型号守卫（§6.2 第 5 条）
// ---------------------------------------------------------------------------

#[test]
fn a106_scene_is_rejected_without_sending_any_frame() {
    let (mut manager, recorder) = Recorder::manager(A106);
    // 型号守卫必须在前：A106 直接拒绝，且**不发任何帧**。
    let err = manager
        .apply_scene_resource(A106, &[5, 1, 2, 3])
        .unwrap_err();
    assert_eq!(err, HaloError::UnsupportedModel);
    assert!(recorder.written().is_empty(), "被拒绝的场景不得发出任何帧");
}

#[test]
fn scene_resource_from_another_model_is_rejected() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    // 设备是 Pro，但资源属于 A106。
    let err = manager
        .apply_scene_resource(A106, &[5, 1, 2, 3])
        .unwrap_err();
    assert_eq!(err, HaloError::SceneModelMismatch);
    assert!(recorder.written().is_empty(), "型号不符不得发帧");
}

#[test]
fn pro_scene_uses_wallpaper_protocol() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    // combo_index = 0，余下是命令数据；不足 52 字节合成 1 包。
    manager.apply_scene_resource(PRO, &[0, 1, 2, 3, 4]).unwrap();
    let commands = recorder.command_codes();
    assert!(!commands.is_empty());
    assert!(
        commands
            .iter()
            .all(|code| *code == Command::HzWallpaperSet.value()),
        "场景下发只能走 CM_ED03 壁纸命令，实际：{commands:?}"
    );
}

// ---------------------------------------------------------------------------
// 文本通道：只有连上才发帧；布局决定通道
// ---------------------------------------------------------------------------

#[test]
fn custom_text_uses_native_source_not_lyric_lane() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    manager
        .send_custom_text("你好", TextLayout::Center, TextColor::Cyan)
        .unwrap();
    let commands = recorder.command_codes();
    assert!(
        commands.contains(&Command::TextSet.value()),
        "必须发 CM_E8 文字设置"
    );
    assert!(
        !commands.contains(&Command::TextQuery.value()),
        "发送流程不应混进查询命令"
    );
}

#[test]
fn lyric_lane_layout_goes_through_lyric_path() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    manager
        .send_lyric_text("第一行歌词", TextLayout::VerticalSwitch, TextColor::White)
        .unwrap();
    assert!(!recorder.written().is_empty());
    // 歌词 lane 的文本包里 source 字节必须是 0x0E。
    let has_lyric_source = recorder.written().iter().any(|frame| {
        frame[3] == Command::TextSet.value()
            && frame[6] == halo_core::protocol::constants::LYRIC_TEXT_SOURCE
    });
    assert!(has_lyric_source, "歌词必须走 source-0E");
}

#[test]
fn native_channel_rejects_lyric_only_layout() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    // VerticalSwitch 属于歌词 lane，走原生接口必须被拒绝且不发帧。
    let err = manager
        .send_custom_text("x", TextLayout::VerticalSwitch, TextColor::White)
        .unwrap_err();
    assert_eq!(err, HaloError::UnsupportedTextLayout);
    assert!(recorder.written().is_empty());
}

#[test]
fn lyric_channel_rejects_native_layout() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    let err = manager
        .send_lyric_text("x", TextLayout::Center, TextColor::White)
        .unwrap_err();
    assert_eq!(err, HaloError::UnsupportedTextLayout);
    assert!(recorder.written().is_empty());
}

#[test]
fn text_commands_fail_fast_without_connection() {
    let mut manager = DeviceManager::new();
    assert!(manager
        .send_custom_text("x", TextLayout::Left, TextColor::White)
        .is_err());
    assert!(manager
        .send_lyric_text("x", TextLayout::VerticalSwitch, TextColor::White)
        .is_err());
    assert!(manager.query_screen_state().is_err());
}

// ---------------------------------------------------------------------------
// 原生文字失败冷却 2 s（只退原生，不自动切歌词 lane）
// ---------------------------------------------------------------------------

#[test]
fn native_failure_arms_two_second_cooldown_without_switching_lane() {
    let (mut manager, recorder) = Recorder::manager(PRO);
    // 先让 write 成功一次，确认通道通路正常。
    manager
        .send_custom_text("ok", TextLayout::Left, TextColor::White)
        .unwrap();

    // 人为记一次失败：直接操作上下文里的冷却（等价写帧失败分支）。
    let now = std::time::Instant::now();
    manager
        .contexts_mut()
        .active_mut()
        .unwrap()
        .cooldowns
        .record_native_failure(now);

    let err = manager
        .send_custom_text("again", TextLayout::Left, TextColor::White)
        .unwrap_err();
    assert_eq!(err, HaloError::NativeStaticCooling);
    // 冷却期间绝不能再发帧，也不能偷偷走歌词 lane。
    let before = recorder.written().len();
    assert!(manager
        .send_custom_text("again", TextLayout::Left, TextColor::White)
        .is_err());
    assert_eq!(recorder.written().len(), before, "冷却期不得发帧");
    assert!(
        !recorder.command_codes()[before..].contains(&Command::TextSet.value()),
        "冷却期不得发任何文字帧"
    );
}

#[test]
fn lyric_lane_failure_arms_five_second_cooldown() {
    let (mut manager, _recorder) = Recorder::manager(PRO);
    let now = std::time::Instant::now();
    manager
        .contexts_mut()
        .active_mut()
        .unwrap()
        .cooldowns
        .record_lyric_lane_failure(now);

    let err = manager
        .send_lyric_text("x", TextLayout::VerticalSwitch, TextColor::White)
        .unwrap_err();
    assert_eq!(err, HaloError::LyricLaneCooling);
}

#[test]
fn cooldown_message_depends_on_layout_kind() {
    let now = std::time::Instant::now();
    let mut cooldowns = halo_device::text_channel::Cooldowns::default();
    cooldowns.record_native_failure(now);
    assert_eq!(
        cooldowns.check_native(TextLayout::Left, now).unwrap_err(),
        HaloError::NativeStaticCooling
    );
    assert_eq!(
        cooldowns
            .check_native(TextLayout::ScrollRightToLeft, now)
            .unwrap_err(),
        HaloError::NativeScrollCooling
    );
}

// ---------------------------------------------------------------------------
// 屏幕捕获与恢复（spec_device_assets §3.1~§3.2）
// ---------------------------------------------------------------------------

#[test]
fn screen_capture_is_cached_and_not_requeried() {
    // CM_EE 12 字节官方布局：[action=0, r,g,b, group, mode, category, scene, terminator, ...]
    let reply = vec![0u8, 10, 20, 30, 0, 0, 0, 0, 255, 0, 0, 0];
    let (mut manager, recorder) = Recorder::manager(PRO);
    *recorder.reply.lock() = Some(reply);

    let direct = manager.query_screen_state();
    assert!(direct.is_ok(), "直接查询失败：{:?}", direct.err());
    let first = manager.capture_initial_screen_state();
    assert!(first.is_some(), "首屏捕获必须拿到状态");
    assert!(manager.screen_capture_complete());
    let queries_after_first = recorder
        .command_codes()
        .iter()
        .filter(|code| **code == Command::ScreenQuery.value())
        .count();

    // 第二次必须是缓存命中，不再打设备。
    let second = manager.capture_initial_screen_state();
    assert_eq!(second, first);
    let queries_after_second = recorder
        .command_codes()
        .iter()
        .filter(|code| **code == Command::ScreenQuery.value())
        .count();
    assert_eq!(
        queries_after_first, queries_after_second,
        "首屏捕获只允许查询设备一次"
    );
}

#[test]
fn screen_capture_failure_still_completes() {
    let (mut manager, _recorder) = Recorder::manager(PRO);
    // reply 保持 None，查询必然超时失败。
    let captured = manager.capture_initial_screen_state();
    assert!(captured.is_none());
    // 失败也必须收尾，否则并发等待者会白等满 1.5 s。
    assert!(
        manager.screen_capture_complete(),
        "查询失败同样要把 complete 置真（原版异常分支也 event.set()）"
    );
}

#[test]
fn restore_degrades_to_text_when_no_captured_state() {
    let (mut manager, _recorder) = Recorder::manager(PRO);
    // 没有首屏状态时不 panic，退化为恢复文字并返回 false。
    assert!(!manager.restore_initial_screen_state());
}

#[test]
fn restore_screen_state_rejects_malformed_settings() {
    let (manager, recorder) = Recorder::manager(PRO);
    let mut bad = [0u8; 9];
    bad[0] = 2; // 首字节必须为 1
    let state = halo_core::protocol::commands::ScreenState {
        settings: vec![bad],
    };
    assert!(manager.restore_screen_state(&state).is_err());
    assert!(recorder.written().is_empty(), "坏数据不得写到设备");

    let empty = halo_core::protocol::commands::ScreenState { settings: vec![] };
    assert!(manager.restore_screen_state(&empty).is_err());
}

// ---------------------------------------------------------------------------
// 上下文隔离：文本状态不跨设备串台
// ---------------------------------------------------------------------------

#[test]
fn per_device_text_state_does_not_leak_across_selections() {
    let (mut manager, _recorder) = Recorder::manager(PRO);
    manager
        .send_custom_text("pro", TextLayout::Left, TextColor::White)
        .unwrap();
    assert!(
        manager
            .contexts()
            .get("test:selection")
            .unwrap()
            .custom_text_modified
    );

    // 切到另一台设备，状态必须独立。
    manager.activate_device("other:selection");
    assert!(
        !manager
            .contexts()
            .get("other:selection")
            .unwrap()
            .custom_text_modified,
        "新设备的文字脏标记必须从零开始"
    );
    assert!(
        manager
            .contexts()
            .get("test:selection")
            .unwrap()
            .custom_text_modified
    );
}

#[test]
fn reconnect_clears_cooldowns_unconditionally() {
    let counter = AtomicU64::new(0);
    let mut manager = DeviceManager::new();
    manager.begin_connect();
    manager
        .contexts_mut()
        .activate("id")
        .cooldowns
        .record_native_failure(std::time::Instant::now());

    let io = IoHandle::spawn(
        move |_r: &[u8]| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(REPORT_SIZE)
        },
        |_t: u32| {
            Ok(build_frame(DeviceProtocol::Ec, Command::VolumeQuery, &[])
                .unwrap()
                .to_vec())
        },
        Default::default(),
    );
    manager
        .finish_connect("id".into(), "label".into(), PRO, io)
        .unwrap();

    // 契约 #10：连接成功后冷却无条件清零。
    let now = std::time::Instant::now();
    assert!(
        manager
            .contexts()
            .get("id")
            .unwrap()
            .cooldowns
            .check_native(TextLayout::Left, now)
            .is_ok(),
        "重连后 2 s 冷却必须清零"
    );
}
