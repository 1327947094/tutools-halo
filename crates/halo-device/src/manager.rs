//! 连接状态机与设备编排（计划 §1.2、spec_device_assets §1.3）。
//!
//! 本模块只做**串行编排**：状态迁移、代次取消、per-device 上下文切换、命令构造与解析。
//! 真正的 HID 读写在 `IoHandle` 后面的单 IO 线程里，假后端同理 —— 因此这一层可以被
//! `FakeBackend` 完整驱动，不依赖真机。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use halo_core::audio::{parse_firmware_version, parse_sound_mode, parse_volume, AudioState};
use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::clock::{clock_format, features_query, ClockFormat, ClockSample};
use halo_core::protocol::commands::{
    build_firmware_query_report, build_lighting_query_report, build_lighting_report,
    build_lighting_reset_report, build_lighting_switch_report, build_pixel_color_report,
    build_preset_report, build_screen_query_report, build_screen_state_reports,
    build_sound_mode_query_report, build_sound_mode_report, build_volume_query_report,
    build_volume_report, parse_lighting_state, parse_screen_state, LightingState, ScreenState,
};
use halo_core::protocol::constants::{
    model, Command, SoundMode, TextColor, TextLayout, UiPreset,
    A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH,
};
use halo_core::protocol::response::parse_response_frame;
use halo_core::protocol::text::{
    build_custom_scroll_report, build_custom_static_report, build_custom_text_effect_report,
    build_custom_text_reports_from_bytes, build_layout_report, build_lyric_enable_report,
    build_lyric_text_reports, custom_text_bytes, custom_text_character_limit,
};

use crate::device_context::{CustomTextSnapshot, DeviceContexts};
use crate::io_thread::IoHandle;
use crate::screen_capture::{
    decide_restore, verify_screen_before_restore, CaptureRole, RestorePath, SCREEN_CAPTURE_WAIT,
};
use crate::text_channel::{route, TextChannel};
use crate::transport::{Deadline, TransportError};

/// 连接状态（原版 `ConnectionState`，值必须与 settings/日志里的一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Scanning,
    Connecting,
    Connected,
    Error,
}

impl ConnectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionState::Disconnected => "disconnected",
            ConnectionState::Scanning => "scanning",
            ConnectionState::Connecting => "connecting",
            ConnectionState::Connected => "connected",
            ConnectionState::Error => "error",
        }
    }
}

/// 一次状态迁移携带的中文 detail（直接进 toast/状态栏）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateChange {
    pub state: ConnectionState,
    pub detail: String,
}

/// 连接成功后的 detail 文案。
pub fn connected_detail(display_label: &str) -> String {
    format!("已连接 {display_label}")
}

/// 正在连接时的 detail 文案。
pub const CONNECTING_DETAIL: &str = "正在连接 Halo PixelBar";
/// 有 selection_id 但没有候选设备。
pub const WAITING_SELECTION_DETAIL: &str = "等待所选音响重新连接";
/// 没有任何候选设备。
pub const NO_DEVICE_DETAIL: &str = "未发现支持的花环音响（2025 / 2026 款）";

/// 自动重连的最小间隔（原版 `monitor` 里 `max(0.5, interval)`）。
pub const MIN_RECONNECT_SECONDS: f64 = 0.5;

/// 歌词 lane 切模式之后、发文本之前的等待。
///
/// 原版在这里 `query_music_lyric_state()` 确认设备已经切到目标效果；我们只排空
/// 不解析回包，用一个固定的短间隔代替（远小于一帧歌词的显示时间）。
const LYRIC_MODE_SETTLE: std::time::Duration = std::time::Duration::from_millis(60);

/// 原生文字多包之间的间隔：原版每包等设备回执，这里用固定间隔代替。
const TEXT_PACKET_GAP: std::time::Duration = std::time::Duration::from_millis(40);

/// 设备管理器：状态机 + 上下文 + 在途连接。
#[derive(Debug, Default)]
pub struct DeviceManager {
    state: Option<ConnectionState>,
    connected: bool,
    product_id: u16,
    /// 当前选中设备的 `selection_id`（进 settings.json）。
    selection_id: Option<String>,
    /// 当前选中设备的显示名，连接成功时写进 detail。
    display_label: Option<String>,
    /// 连接代次：每次 connect 尝试 +1，用于取消检测（原版 `_lifecycle_generation`）。
    lifecycle_generation: Arc<AtomicU64>,
    /// 本次尝试的代次快照。
    attempt_generation: u64,
    contexts: DeviceContexts,
    io: Option<IoHandle>,
    /// 首屏捕获的并发闸门（原版 `_screen_capture_lock` + Event）。
    screen_capture_gate: crate::screen_capture::CaptureGate,
    /// 连接成功后累计的次数，测试用。
    connects: u64,
}

impl DeviceManager {
    pub fn new() -> Self {
        Self {
            state: None,
            connected: false,
            product_id: model::PIXELBAR_PRO,
            selection_id: None,
            display_label: None,
            lifecycle_generation: Arc::new(AtomicU64::new(0)),
            attempt_generation: 0,
            contexts: DeviceContexts::new(),
            io: None,
            screen_capture_gate: crate::screen_capture::CaptureGate::default(),
            connects: 0,
        }
    }

    pub fn state(&self) -> Option<ConnectionState> {
        self.state
    }

    pub fn set_state(&mut self, state: ConnectionState) -> StateChange {
        self.state = Some(state);
        StateChange {
            state,
            detail: String::new(),
        }
    }

    pub fn set_state_with_detail(
        &mut self,
        state: ConnectionState,
        detail: impl Into<String>,
    ) -> StateChange {
        self.state = Some(state);
        StateChange {
            state,
            detail: detail.into(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
    }

    pub fn product_id(&self) -> u16 {
        self.product_id
    }

    pub fn set_product_id(&mut self, product_id: u16) {
        self.product_id = product_id;
    }

    pub fn selection_id(&self) -> Option<&str> {
        self.selection_id.as_deref()
    }

    pub fn display_label(&self) -> Option<&str> {
        self.display_label.as_deref()
    }

    pub fn contexts(&self) -> &DeviceContexts {
        &self.contexts
    }

    pub fn contexts_mut(&mut self) -> &mut DeviceContexts {
        &mut self.contexts
    }

    pub fn connect_count(&self) -> u64 {
        self.connects
    }

    /// 场景下发前的型号守卫：非 Pro 一律拒绝且不发任何帧（计划 R6b）。
    pub fn ensure_scene_supported(&self) -> HaloResult<()> {
        halo_core::protocol::wallpaper::ensure_scene_model(self.product_id)
    }

    // -----------------------------------------------------------------
    // 连接序列（spec_device_assets §1.3 的 12 步，去掉宿主相关的前置）
    // -----------------------------------------------------------------

    /// 开始一次连接尝试：递增代次并进入 `Connecting`。
    ///
    /// 已连接或正在连接时返回 `false`（原版两个早退分支）。
    pub fn begin_connect(&mut self) -> Option<StateChange> {
        if self.connected {
            return None;
        }
        if self.state == Some(ConnectionState::Connecting) {
            return None;
        }
        self.attempt_generation = self.lifecycle_generation.fetch_add(1, Ordering::SeqCst) + 1;
        Some(self.set_state_with_detail(ConnectionState::Connecting, CONNECTING_DETAIL))
    }

    /// 没有可用候选时的回落：按有无 `selection_id` 给不同文案。
    pub fn fail_no_candidates(&mut self) -> StateChange {
        let detail = if self.selection_id.is_some() {
            WAITING_SELECTION_DETAIL
        } else {
            NO_DEVICE_DETAIL
        };
        self.set_state_with_detail(ConnectionState::Disconnected, detail)
    }

    /// 打开失败。
    pub fn fail_open(&mut self, error: &str) -> StateChange {
        self.set_state_with_detail(ConnectionState::Error, format!("连接失败：{error}"))
    }

    /// 代次是否仍然有效（原版 connect 第 7、11 步的取消检测）。
    pub fn generation_is_current(&self) -> bool {
        self.attempt_generation == self.lifecycle_generation.load(Ordering::SeqCst)
    }

    /// 连接过程的第 5 步：切换 per-device 上下文。
    pub fn activate_device(
        &mut self,
        selection_id: &str,
    ) -> &mut crate::device_context::DeviceContext {
        self.contexts.activate(selection_id)
    }

    /// 第 9~12 步：握手成功后登记连接。
    ///
    /// 返回 `None` 表示代次已失效（原版抛 `连接过程已被新的设备状态取消`）。
    pub fn finish_connect(
        &mut self,
        selection_id: String,
        display_label: String,
        product_id: u16,
        io: IoHandle,
    ) -> Option<StateChange> {
        if !self.generation_is_current() {
            return None;
        }
        self.selection_id = Some(selection_id);
        self.display_label = Some(display_label.clone());
        self.product_id = product_id;
        self.io = Some(io);
        self.connected = true;
        self.connects += 1;
        // 第 10 步：冷却无条件清零（契约 #10）。
        let now = std::time::Instant::now();
        self.contexts
            .activate(&self.selection_id.clone().unwrap_or_default());
        if let Some(context) = self.contexts.active_mut() {
            context.reset_cooldowns(now);
        }
        Some(
            self.set_state_with_detail(
                ConnectionState::Connected,
                connected_detail(&display_label),
            ),
        )
    }

    /// 断开：清连接并回到 `Disconnected`（原版 disconnect 不设 detail）。
    pub fn disconnect(&mut self) -> Option<StateChange> {
        if !self.connected && self.io.is_none() {
            return None;
        }
        if let Some(mut io) = self.io.take() {
            io.shutdown();
        }
        self.connected = false;
        Some(self.set_state(ConnectionState::Disconnected))
    }

    /// 只有一台设备时才有意义的「选中」动作。
    pub fn select_device(&mut self, selection_id: String, display_label: String, product_id: u16) {
        self.selection_id = Some(selection_id);
        self.display_label = Some(display_label);
        self.product_id = product_id;
    }

    // -----------------------------------------------------------------
    // 命令编排
    // -----------------------------------------------------------------

    /// 只发不等应答（等价原版 `_write`）。
    fn write_frame(&self, report: &[u8], deadline: Deadline) -> Result<(), TransportError> {
        let Some(io) = self.io.as_ref() else {
            return Err(TransportError::NotConnected);
        };
        // 写命令设备也会回显，而且实测回显**带着查询命令码**（0x67 的回显是 0x66），
        // 命令过滤认不出来，会污染下一条查询。所以写完立刻把回显读掉。
        io.write_only(report, deadline)?;
        io.drain_for(120);
        Ok(())
    }

    /// 连续写多帧，最后只排空一次回显。
    ///
    /// 文字一次更新会带 2–4 帧（文字包 + 效果 + 对齐，或歌词包 + 开关 + 布局）。
    /// 逐帧 `write_frame` 每帧固定等 120 ms 回显，一次更新就要 0.4–0.6 s；
    /// 原版 Python 的 `_write` 是连续写、不 sleep，这里按批写再统一排空。
    ///
    /// 实测 30 ms 排空窗口足够（连续 5 次更新后恢复查询仍读到正确状态）；
    /// 写帧本身每帧约 1 ms，所以一次文字更新从 ~0.9 s 降到 ~0.05 s。
    fn write_frames(&self, reports: &[&[u8]]) -> Result<(), TransportError> {
        let Some(io) = self.io.as_ref() else {
            return Err(TransportError::NotConnected);
        };
        let outcome = (|| -> Result<(), TransportError> {
            for report in reports {
                io.write_only(report, Deadline::default())?;
            }
            Ok(())
        })();
        // 即使中途失败也把已写帧的回显读掉，避免污染下一次 query。
        io.drain_for(30);
        outcome
    }

    /// 发一帧并等**命令码匹配**的应答（等价原版 `_query`）。
    ///
    /// 必须按命令码过滤：写命令（0x67 / 0xC4）的回显会先于下一条查询的应答到达，
    /// 盲读第一帧会把它当成查询结果，实测会报「declared response payload length exceeds report」。
    fn query(&self, report: HaloResult<[u8; 64]>, expected: Command) -> HaloResult<Vec<u8>> {
        let report = report?;
        let Some(io) = self.io.as_ref() else {
            return Err(TransportError::NotConnected.into());
        };
        let raw = io.request_matching(&report, expected.value(), Deadline::default())?;
        let frame = parse_response_frame(&raw)?;
        Ok(frame.payload)
    }

    pub fn query_clock_format(&self) -> HaloResult<Option<ClockFormat>> {
        let features = self.query(features_query(), Command::FeaturesQuery)?;
        Ok(clock_format(&features))
    }

    /// 仅在固件明确返回 2 时重新采样一次。超时、拒绝及未知应答均不补发。
    pub fn sync_clock(&self, now: impl Fn() -> ClockSample) -> HaloResult<Option<ClockFormat>> {
        let Some(format) = self.query_clock_format()? else {
            return Ok(None);
        };
        let mut retried = false;
        loop {
            let ack = self.query(now().report(format), Command::ClockSet)?;
            match ack.first() {
                Some(1) => return Ok(Some(format)),
                Some(2) if !retried => retried = true,
                Some(0) => return Err(HaloError::transport("音响拒绝校时")),
                _ => return Err(HaloError::protocol("音响未确认校时")),
            }
        }
    }

    /// 读音量（0..=16）。
    pub fn query_volume(&self) -> HaloResult<u8> {
        let payload = self.query(build_volume_query_report(), Command::VolumeQuery)?;
        parse_volume(&payload)
    }

    /// 写音量。
    ///
    /// 只写不读：设备的回显留到下一次 query 由命令码过滤掉（与原版 `_write` 一致）。
    pub fn set_volume(&self, level: u8) -> HaloResult<()> {
        let report = build_volume_report(level)?;
        self.write_frame(&report, Deadline::default())?;
        Ok(())
    }

    /// 读音效模式。
    pub fn query_sound_mode(&self) -> HaloResult<SoundMode> {
        let payload = self.query(build_sound_mode_query_report(), Command::SoundModeQuery)?;
        parse_sound_mode(&payload)
    }

    /// 写音效模式（同样只写不读）。
    pub fn set_sound_mode(&self, mode: SoundMode) -> HaloResult<()> {
        let report = build_sound_mode_report(mode)?;
        self.write_frame(&report, Deadline::default())?;
        Ok(())
    }

    /// 一次读回音量 + 音效模式（原版 `query_audio_state`）。
    pub fn query_audio_state(&self) -> HaloResult<AudioState> {
        let volume = self.query_volume()?;
        let sound_mode = self.query_sound_mode()?;
        Ok(AudioState { volume, sound_mode })
    }

    /// 写音量并回读确认（原版 `set_volume_confirmed`）。
    pub fn set_volume_confirmed(&self, level: u8) -> HaloResult<AudioState> {
        self.set_volume(level)?;
        self.query_audio_state()
    }

    /// 写音效模式并回读确认（原版 `set_sound_mode_confirmed`）。
    pub fn set_sound_mode_confirmed(&self, mode: SoundMode) -> HaloResult<AudioState> {
        self.set_sound_mode(mode)?;
        self.query_audio_state()
    }

    /// 读固件版本（原版 `query_firmware_version`）。
    pub fn query_firmware_version(&self) -> HaloResult<String> {
        let payload = self.query(build_firmware_query_report(), Command::FirmwareQuery)?;
        parse_firmware_version(&payload)
    }

    /// 读灯光状态，并断言 array 与当前机型匹配（Pro 必须 32）。
    ///
    /// 原版断言失败抛 `lighting array does not match the selected speaker model`。
    pub fn query_lighting_state(&self) -> HaloResult<LightingState> {
        let payload = self.query(build_lighting_query_report(), Command::LightingQuery)?;
        let state = parse_lighting_state(&payload)?;
        let expected = expected_lighting_array(self.product_id)?;
        if state.array_index != expected {
            return Err(HaloError::protocol(
                "lighting array does not match the selected speaker model",
            ));
        }
        Ok(state)
    }

    // -----------------------------------------------------------------
    // 灯光与屏幕写入（M6 灯光/屏幕页）：全部走 write_frame，写完 drain 掉回显
    // -----------------------------------------------------------------

    /// 写一组灯光参数，并回读确认。
    ///
    /// 参数顺序对齐 `build_lighting_report`：亮度是**档位下标（1 起）**，
    /// 不是百分比 —— UI 传进来的百分比要先经 `lighting_brightness_index` 换算。
    #[allow(clippy::too_many_arguments)]
    pub fn set_lighting_confirmed(
        &self,
        effect: u8,
        red: u8,
        green: u8,
        blue: u8,
        brightness_index: u8,
        speed: u8,
    ) -> HaloResult<LightingState> {
        let array_index = expected_lighting_array(self.product_id)?;
        self.send_report(build_lighting_report(
            effect,
            red,
            green,
            blue,
            brightness_index,
            speed,
            array_index,
        ))?;
        self.query_lighting_state()
    }

    /// 灯光开关（原版 set_lighting_enabled）。
    pub fn set_lighting_enabled(&self, enabled: bool) -> HaloResult<()> {
        let array_index = expected_lighting_array(self.product_id)?;
        self.send_report(build_lighting_switch_report(enabled, array_index))
    }

    /// 复位某个灯效（原版 reset_lighting）。
    pub fn reset_lighting(&self, effect: u8) -> HaloResult<LightingState> {
        let array_index = expected_lighting_array(self.product_id)?;
        self.send_report(build_lighting_reset_report(effect, array_index))?;
        self.query_lighting_state()
    }

    /// 屏幕纯色（原版 set_pixel_color）。
    pub fn set_pixel_color(&self, red: u8, green: u8, blue: u8) -> HaloResult<()> {
        self.send_report(build_pixel_color_report(red, green, blue))
    }

    /// 官方场景选择（CM_EF 组 1-category-scene-255）。
    pub fn select_preset_scene(&self, preset: UiPreset, scene: u8) -> HaloResult<()> {
        self.send_report(build_preset_report(preset, scene))
    }

    /// 发一条已构造好的帧（灯光写入、屏幕设置等共用）。
    pub fn send_report(&self, report: HaloResult<[u8; 64]>) -> HaloResult<()> {
        let report = report?;
        self.write_frame(&report, Deadline::default())?;
        Ok(())
    }

    // -----------------------------------------------------------------
    // 屏幕状态：查询 / 捕获 / 恢复（spec_device_assets §3.1~§3.2）
    // -----------------------------------------------------------------

    /// 查询设备当前的完整屏幕状态（CM_EE）。
    pub fn query_screen_state(&self) -> HaloResult<ScreenState> {
        let payload = self.query(build_screen_query_report(), Command::ScreenQuery)?;
        parse_screen_state(&payload)
    }

    /// 是否已经完成过首屏捕获（原版 `_initial_screen_capture_complete`）。
    pub fn screen_capture_complete(&self) -> bool {
        self.contexts
            .active()
            .map(|context| context.initial_screen_capture_complete)
            .unwrap_or(false)
    }

    /// 首屏捕获：只在第一次真正查询设备，之后返回缓存。
    ///
    /// 与并发的第二次调用者共享「查一次、其余等 1.5 s」的语义，由
    /// [`crate::screen_capture::CaptureGate`] 保证。查询失败**不缓存失败**，
    /// 但会把 complete 置真并唤醒等待者（原版在异常分支同样 `event.set()`）。
    pub fn capture_initial_screen_state(&mut self) -> Option<ScreenState> {
        let role = {
            let gate = &self.screen_capture_gate;
            gate.begin()
        };
        match role {
            // 已完成：直接给缓存值（可能为 None，即上次就查失败了）。
            None => {
                return self
                    .contexts
                    .active()
                    .and_then(|c| c.initial_screen_state.clone())
            }
            Some(CaptureRole::Wait) => {
                let completed = self.screen_capture_gate.wait(SCREEN_CAPTURE_WAIT);
                let _ = completed;
                return self
                    .contexts
                    .active()
                    .and_then(|c| c.initial_screen_state.clone());
            }
            Some(CaptureRole::Capture) => {}
        }

        if let Some(context) = self.contexts.active_mut() {
            context.initial_screen_capture_started = true;
        }
        let queried = self.query_screen_state();
        let result = match queried {
            Ok(state) => {
                if let Some(context) = self.contexts.active_mut() {
                    context.initial_screen_state = Some(state.clone());
                    context.initial_screen_capture_complete = true;
                }
                Some(state)
            }
            Err(_) => {
                // 查询失败也要收尾，否则并发的等待者会白等满 1.5 s。
                if let Some(context) = self.contexts.active_mut() {
                    context.initial_screen_capture_complete = true;
                }
                None
            }
        };
        self.screen_capture_gate.finish();
        result
    }

    /// 逐条重放一组屏幕设置（`restore_screen_state`）。
    ///
    /// 重放前必须回验：原版把每条 9 字节写组拼回 canonical 后再 `parse_screen_state`，
    /// 校验不过就整条拒绝，避免把坏数据写到设备上。
    pub fn restore_screen_state(&self, state: &ScreenState) -> HaloResult<()> {
        let verified = verify_screen_before_restore(&state.settings)?;
        for report in build_screen_state_reports(&verified)? {
            self.write_frame(&report, Deadline::default())?;
        }
        Ok(())
    }

    /// `restore_initial_screen_state`：有首屏状态就重放；没有则退化为
    /// 「先恢复音乐歌词、再恢复自定义文字」，并返回 `false`（原版语义）。
    pub fn restore_initial_screen_state(&mut self) -> bool {
        let state = self
            .contexts
            .active()
            .and_then(|context| context.initial_screen_state.clone());
        match decide_restore(state.is_some()) {
            RestorePath::ByState => {
                let state = state.expect("decide_restore 已确认存在");
                self.restore_screen_state(&state).is_ok()
            }
            RestorePath::DegradeToText => {
                let _ = self.restore_music_lyrics();
                let _ = self.restore_custom_text();
                false
            }
            RestorePath::ByLastScene => false,
        }
    }

    // -----------------------------------------------------------------
    // 文本通道：原生自定义文字 / 歌词 lane（计划 §4 M3）
    //
    // 分流**只由 layout 决定**，与文本长度无关（protocol.resolve_lyric_layout 的
    // docstring 记录了早期按长度自动降级导致的抖动 bug，现已改为显式布局）。
    // -----------------------------------------------------------------

    /// 发送原生自定义文字（静态 16 字 / 滚动 32 字），带 2 s 失败冷却。
    ///
    /// 冷却未结束时返回 `NativeScrollCooling` / `NativeStaticCooling` 且**不发任何帧**。
    pub fn send_custom_text(
        &mut self,
        text: &str,
        layout: TextLayout,
        color: TextColor,
    ) -> HaloResult<()> {
        if route(layout)? != TextChannel::Native {
            return Err(HaloError::UnsupportedTextLayout);
        }
        let now = std::time::Instant::now();
        if let Some(context) = self.contexts.active() {
            context.cooldowns.check_native(layout, now)?;
        }
        // 原版 `_try_native_text_locked` 第一件事是 `_suspend_music_lyrics_locked`：
        // 设备还停在歌词 lane 上时，直接发原生文字不会把屏幕切回文字屏，看起来
        // 就是「切回静态/滚动没反应」。这里先关 lane。
        if self
            .contexts
            .active()
            .map(|context| context.music_lyrics_enabled == Some(true))
            .unwrap_or(false)
        {
            self.restore_music_lyrics()?;
        }

        // 原版按布局给上限：静态 16 字（32 半列，一屏），滚动 32 字（64 半列，
        // 固件自己滚）。更长的一行由上层分页（`halo_core::lyrics::paging`）。
        let max_characters = custom_text_character_limit(layout);
        let bytes = custom_text_bytes(text, max_characters)?;
        let reports =
            build_custom_text_reports_from_bytes(&bytes, A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH)?;
        let effect = build_custom_text_effect_report(layout, color, 0)?;
        // 原版 `_try_native_text_locked` 在效果帧之后按布局再补一帧：静态发对齐、
        // 滚动发方向/速度。只发静态那一帧时，滚动布局在真机上根本不滚 ——
        // 探针里补上滚动帧之后 16 个全角字才正常滚动。
        let mode = if layout.is_scroll() {
            build_custom_scroll_report(layout, color, 0)?
        } else {
            build_custom_static_report(layout, color, 0)?
        };

        // 换色时把模式帧（颜色在这里面）放到文字包前面：设备是按「先到先画」的，
        // 文字包先到会用旧颜色画一遍，同内容再发不会重画（用户反馈换色没反应）。
        let color_changed = self
            .contexts
            .active()
            .map(|context| context.custom_text_modified && context.custom_text_color != Some(color))
            .unwrap_or(false);

        let outcome = (|| -> HaloResult<()> {
            if color_changed {
                // 只换颜色时文字内容没变，设备按「文本没变」跳过重绘，效果帧里的
                // rgb 白发了。先发空文本包把文字层清掉，后面的文字包才算一次真正的
                // 重绘；颜色帧仍然放在文字包之后（原版顺序：文本 → 效果 → 对齐/方向）。
                let blank = build_custom_text_reports_from_bytes(
                    &[],
                    A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH,
                )?;
                self.write_frames(&[blank[0].as_slice()])?;
                std::thread::sleep(TEXT_PACKET_GAP);
            }
            // 文字包之间留一拍：原版 `_write_custom_text_reports_locked` 每包都等
            // 设备回执，连着灌两包（60 字节 = 2 包）时真机整屏黑掉。
            for (index, report) in reports.iter().enumerate() {
                self.write_frames(&[report.as_slice()])?;
                if index + 1 < reports.len() {
                    std::thread::sleep(TEXT_PACKET_GAP);
                }
            }
            // 再发效果帧与静态/滚动帧（颜色在这两帧里）；最后统一排空回显。
            self.write_frames(&[effect.as_slice(), mode.as_slice()])?;
            Ok(())
        })();

        match outcome {
            Ok(()) => {
                if let Some(context) = self.contexts.active_mut() {
                    context.custom_text_modified = true;
                    context.custom_text_visible_reports = Some(reports);
                    context.custom_scroll_active = layout.is_scroll();
                    context.custom_scroll_layout = Some(layout);
                    context.custom_scroll_color = Some(color);
                    context.custom_text_color = Some(color);
                    // 失败回退用的「设备原生文字」快照在成功后再覆盖。
                    context.custom_text_snapshot = Some(CustomTextSnapshot {
                        package_max_length: A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH,
                        visible_reports: None,
                    });
                }
                Ok(())
            }
            Err(err) => {
                // 只记失败不进快照；冷却由 Cooldowns 统一记。
                if let Some(context) = self.contexts.active_mut() {
                    context.cooldowns.record_native_failure(now);
                }
                Err(err)
            }
        }
    }

    /// 自检专用：按原始字节发原生文字，**不做** 16/32 列的客户端截断。
    ///
    /// 正常歌词路径必须走 [`Self::send_custom_text`]（原版 `_custom_text_bytes`
    /// 按列截断）。这条只给 `--lyric-long-line-self-test` 用：要观察固件自己
    /// 怎么处理超宽文本，就不能在客户端先截掉，否则测到的永远是截断后的结果。
    ///
    /// 记账与 `send_custom_text` 一致（`custom_text_modified` + 快照），
    /// 这样 `LeaveLyricMode` 会照常把设备文字还原回去。
    pub fn send_raw_custom_text(
        &mut self,
        bytes: &[u8],
        layout: TextLayout,
        color: TextColor,
    ) -> HaloResult<()> {
        if route(layout)? != TextChannel::Native {
            return Err(HaloError::UnsupportedTextLayout);
        }
        let reports =
            build_custom_text_reports_from_bytes(bytes, A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH)?;
        let effect = build_custom_text_effect_report(layout, color, 0)?;
        // 原版 `_try_native_text_locked` 在 effect 之后按布局补一帧：静态是
        // alignment，滚动是方向（`reports/device__manager.dis.txt:33031/33038`）。
        // 生产路径 `send_custom_text` 只补了静态那一帧，滚动方向一直没发过 ——
        // 探针按原版补齐，免得把「缺方向帧导致不滚」误判成固件不支持。
        let mode = if layout.is_scroll() {
            build_custom_scroll_report(layout, color, 0)?
        } else {
            build_custom_static_report(layout, color, 0)?
        };

        let mut frames: Vec<&[u8]> = reports.iter().map(|report| report.as_slice()).collect();
        frames.push(effect.as_slice());
        frames.push(mode.as_slice());
        self.write_frames(&frames)?;

        if let Some(context) = self.contexts.active_mut() {
            context.custom_text_modified = true;
            context.custom_text_visible_reports = Some(reports);
            context.custom_scroll_active = layout.is_scroll();
            context.custom_scroll_layout = Some(layout);
            context.custom_scroll_color = Some(color);
            context.custom_text_snapshot = Some(CustomTextSnapshot {
                package_max_length: A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH,
                visible_reports: None,
            });
        }
        Ok(())
    }

    /// 关闭原生自定义文字，把设备拉回它自己的文字。
    pub fn restore_custom_text(&mut self) -> HaloResult<()> {
        let reports = {
            let context = self.contexts.active();
            context
                .and_then(|context| context.custom_text_snapshot.as_ref())
                .and_then(|snapshot| snapshot.visible_reports.clone())
        };
        // 没有快照时发一条空文字，等价于「清空自定义文字」。
        let reports = match reports {
            Some(reports) => reports,
            None => {
                build_custom_text_reports_from_bytes(&[], A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH)?
            }
        };
        let frames: Vec<&[u8]> = reports.iter().map(|report| report.as_slice()).collect();
        self.write_frames(&frames)?;
        if let Some(context) = self.contexts.active_mut() {
            context.custom_text_modified = false;
            context.custom_scroll_active = false;
        }
        Ok(())
    }

    /// 发送歌词 lane 文本（source-0E），带 5 s 失败冷却。
    ///
    /// 顺序照原版 `_send_lyric_lane_with_layout_locked`：**先切模式**
    /// （`build_lyric_enable_report` → `build_layout_report`），等设备切过去，
    /// 再发文本包。反过来的顺序（文本先到、模式后到）真机实测单发一次什么都
    /// 不显示，连发几次才显出来 —— 模式切换把先到的文本吃掉了。
    pub fn send_lyric_text(
        &mut self,
        text: &str,
        layout: TextLayout,
        color: TextColor,
    ) -> HaloResult<()> {
        if route(layout)? != TextChannel::LyricLane {
            return Err(HaloError::UnsupportedTextLayout);
        }
        let now = std::time::Instant::now();
        let mode_changed = match self.contexts.active() {
            Some(context) => {
                context.cooldowns.check_lyric_lane(now)?;
                context.lyric_lane_layout != Some(layout)
                    || context.lyric_lane_color != Some(color)
                    || context.music_lyrics_enabled != Some(true)
            }
            None => true,
        };
        let color_changed = self
            .contexts
            .active()
            .map(|context| context.lyric_lane_color != Some(color))
            .unwrap_or(false);

        let outcome = (|| -> HaloResult<()> {
            // 原版 `_send_lyric_lane_with_layout_locked` 在切 lane 之前先
            // `_restore_custom_text_locked()`：原生文字层还占着屏幕时，lane 切过去
            // 也看不见（表现为「从滚动切到上下切换就卡住」）。
            if self
                .contexts
                .active()
                .map(|context| context.custom_text_modified)
                .unwrap_or(false)
            {
                self.restore_custom_text()?;
            }
            if mode_changed {
                let enable = build_lyric_enable_report(color, 0, true)?;
                let layout_report = build_layout_report(layout, color, 0)?;
                self.write_frames(&[enable.as_slice(), layout_report.as_slice()])?;
                // 原版在这里 query 一次歌词状态确认切过去了；我们只排空不解析回包，
                // 用一个远小于一帧显示时间的间隔代替。
                std::thread::sleep(LYRIC_MODE_SETTLE);
            }
            let reports = build_lyric_text_reports(text, false)?;
            let frames: Vec<&[u8]> = reports.iter().map(|report| report.as_slice()).collect();
            self.write_frames(&frames)?;
            if color_changed {
                // 只换颜色时文本没变，设备不会重绘；补发一次动画选择帧（颜色在
                // 这一帧里），让 lane 用新颜色重画一遍。
                let layout_report = build_layout_report(layout, color, 0)?;
                std::thread::sleep(LYRIC_MODE_SETTLE);
                self.write_frames(&[layout_report.as_slice()])?;
            }
            Ok(())
        })();

        match outcome {
            Ok(()) => {
                if let Some(context) = self.contexts.active_mut() {
                    context.lyric_display_active = true;
                    // 原版 _send_lyric_lane_with_layout_locked 在这里置
                    // _lyric_screen_restore_pending；离开歌词模式时靠它决定
                    // 是否要把屏幕切回场景/时钟。
                    context.lyric_screen_restore_pending = true;
                    context.lyric_lane_layout = Some(layout);
                    context.lyric_lane_color = Some(color);
                    context.music_lyrics_enabled = Some(true);
                }
                Ok(())
            }
            Err(err) => {
                if let Some(context) = self.contexts.active_mut() {
                    context.cooldowns.record_lyric_lane_failure(now);
                    context.lyric_display_active = false;
                }
                Err(err)
            }
        }
    }

    /// 关闭歌词显示并清掉 lane 状态。
    pub fn restore_music_lyrics(&mut self) -> HaloResult<()> {
        self.write_frame(
            &build_lyric_enable_report(TextColor::White, 0, false)?,
            Deadline::default(),
        )?;
        if let Some(context) = self.contexts.active_mut() {
            context.lyric_display_active = false;
            context.music_lyrics_modified = false;
            // 关掉之后同一布局再回来必须重新发 enable，否则只发文本、lane 不亮。
            context.music_lyrics_enabled = Some(false);
            // 不清 lyric_screen_restore_pending：调用方还要据此切回场景/时钟。
        }
        Ok(())
    }

    /// 离开歌词模式：关歌词 lane → 恢复 source-0 文字 → 屏幕切回场景/时钟。
    ///
    /// 原版 `DeviceManager.leave_lyric_mode` 不是只发一条“关闭音乐歌词”：
    /// 它先 `_restore_music_lyrics_locked`、再 `_restore_custom_text_locked`，
    /// 最后在 `_lyric_screen_restore_pending` 为真时按“最后场景 → 首屏 → 时钟”
    /// 恢复屏幕。只关 source-0E 会让设备停在最后一帧歌词上（用户实测的暂停问题）。
    pub fn restore_lyric_display(&mut self) -> HaloResult<()> {
        let (pending, native_text_modified, last_scene) = self
            .contexts
            .active()
            .map(|context| {
                (
                    context.lyric_screen_restore_pending,
                    context.custom_text_modified,
                    context.last_scene.clone(),
                )
            })
            .unwrap_or((false, false, None));
        self.restore_music_lyrics()?;
        if native_text_modified {
            // 没改过原生文字时不要发空文本：那会把设备自己显示的文字也擦掉。
            self.restore_custom_text()?;
        }
        // 歌词走原生文字通道（center/left/...）时设备会切到「文字屏」，
        // 只清空文字不会回到时钟。原版只在 lyric_screen_restore_pending 时
        // 切屏；这里把「本轮确实改过原生文字」也算进去，否则用户暂停后
        // 看到的是一块空文字屏（实测 CM_EE 仍是 mode=2）。
        let restore_screen = pending || native_text_modified;
        if restore_screen {
            let (category, scene) = last_scene
                .as_ref()
                .map(|scene| (scene.category, scene.scene))
                .unwrap_or((UiPreset::Clock as u8, 0));
            let preset = UiPreset::from_byte(category).unwrap_or(UiPreset::Clock);
            self.select_preset_scene(preset, scene)?;
        }
        if let Some(context) = self.contexts.active_mut() {
            context.lyric_screen_restore_pending = false;
            context.lyric_display_active = false;
            // 同上：离开歌词模式后 lane 已关，再回来要重发 enable。
            context.music_lyrics_enabled = Some(false);
            if restore_screen {
                context.display_modified = true;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // 场景下发：CM_ED03 壁纸（A160 唯一实现）+ 型号守卫
    // -----------------------------------------------------------------

    /// 下发一份场景资源。
    ///
    /// 型号守卫在前：非 41312 一律 `UnsupportedModel` 且**不发任何帧**（计划 R6b）——
    /// 把 A160 的壁纸包发到 A106 会写坏对方设备状态。
    pub fn apply_scene_resource(
        &mut self,
        resource_product_id: u16,
        payload: &[u8],
    ) -> HaloResult<()> {
        self.ensure_scene_supported()?;
        let reports =
            crate::scene::build_scene_reports(self.product_id, resource_product_id, payload)?;
        // 场景传输单包超时 5 s、总超时 90 s：每帧的等待上限取两者剩余的较小值，
        // 不能每帧都给满 90 s（write_only 现在真的按传入 deadline 等待/过期）。
        let started = std::time::Instant::now();
        for report in &reports {
            let remaining_ms = Deadline::SCENE
                .total_ms
                .saturating_sub(started.elapsed().as_millis() as u64);
            if remaining_ms == 0 {
                return Err(HaloError::Transport("场景传输总超时".to_string()));
            }
            let deadline = Deadline {
                total_ms: remaining_ms.min(Deadline::SCENE.per_packet_ms),
                per_packet_ms: Deadline::SCENE.per_packet_ms,
            };
            self.write_frame(report, deadline)?;
        }
        if let Some(context) = self.contexts.active_mut() {
            context.current_scene = Some(crate::scene::SavedScene {
                category: payload.first().copied().unwrap_or(0),
                scene: payload.get(1).copied().unwrap_or(0),
                data: Some(payload.to_vec()),
            });
        }
        Ok(())
    }
}

/// 当前机型应有的灯光 array（Pro = 32；A106 = 19，本项目不实现但断言常量保留）。
pub fn expected_lighting_array(product_id: u16) -> HaloResult<u8> {
    match product_id {
        model::PIXELBAR_PRO => Ok(halo_core::protocol::constants::LIGHTING_ARRAY_PRO),
        model::PIXELBAR => Ok(halo_core::protocol::constants::LIGHTING_ARRAY_A106),
        _ => Err(HaloError::UnsupportedModel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_state_uses_original_detail() {
        let mut manager = DeviceManager::new();
        let change = manager.begin_connect().unwrap();
        assert_eq!(change.state, ConnectionState::Connecting);
        assert_eq!(change.detail, "正在连接 Halo PixelBar");
    }

    #[test]
    fn begin_connect_is_not_reentrant() {
        let mut manager = DeviceManager::new();
        assert!(manager.begin_connect().is_some());
        // 第二次调用必须早退（原版 return False 防重入）。
        assert!(manager.begin_connect().is_none());
        assert_eq!(manager.state(), Some(ConnectionState::Connecting));
    }

    #[test]
    fn no_candidate_detail_depends_on_selection() {
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        assert_eq!(manager.fail_no_candidates().detail, NO_DEVICE_DETAIL);

        let mut manager = DeviceManager::new();
        manager.selection_id = Some("2D99:A160:serial:37350A".into());
        manager.begin_connect();
        assert_eq!(
            manager.fail_no_candidates().detail,
            WAITING_SELECTION_DETAIL
        );
    }

    #[test]
    fn open_failure_uses_original_prefix() {
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        let change = manager.fail_open("Access Denied");
        assert_eq!(change.state, ConnectionState::Error);
        assert_eq!(change.detail, "连接失败：Access Denied");
    }

    #[test]
    fn stale_generation_cancels_finish() {
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        // 另一次连接尝试让旧代次失效。
        manager.lifecycle_generation.fetch_add(1, Ordering::SeqCst);
        let io = IoHandle::spawn(
            |_r: &[u8]| Ok(64),
            |_t: u32| Ok(Vec::new()),
            Default::default(),
        );
        let outcome = manager.finish_connect("id".into(), "label".into(), model::PIXELBAR_PRO, io);
        assert!(outcome.is_none(), "代次失效必须拒绝登记连接");
        assert!(!manager.is_connected());
    }

    #[test]
    fn successful_connect_clears_cooldowns() {
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        manager.activate_device("id").native_scroll_blocked_until = Some(std::time::Instant::now());
        let io = IoHandle::spawn(
            |_r: &[u8]| Ok(64),
            |_t: u32| Ok(Vec::new()),
            Default::default(),
        );
        let change = manager
            .finish_connect(
                "id".into(),
                "花再 Halo 2026 款 · 37350A".into(),
                model::PIXELBAR_PRO,
                io,
            )
            .unwrap();
        assert_eq!(change.state, ConnectionState::Connected);
        assert_eq!(change.detail, "已连接 花再 Halo 2026 款 · 37350A");
        assert!(
            manager
                .contexts()
                .get("id")
                .unwrap()
                .native_scroll_blocked_until
                .is_none(),
            "连接成功后冷却必须无条件清零"
        );
    }

    #[test]
    fn commands_without_connection_report_not_connected() {
        let manager = DeviceManager::new();
        assert_eq!(
            manager.query_volume().unwrap_err(),
            HaloError::Transport("设备未连接".into())
        );
    }

    #[test]
    fn lighting_array_expectation_follows_model() {
        assert_eq!(expected_lighting_array(model::PIXELBAR_PRO).unwrap(), 32);
        assert_eq!(expected_lighting_array(model::PIXELBAR).unwrap(), 19);
        assert_eq!(
            expected_lighting_array(model::PIXELBAR_AI).unwrap_err(),
            HaloError::UnsupportedModel
        );
    }

    #[test]
    fn restore_lyric_display_returns_clock_after_native_text() {
        let (tx, rx) = std::sync::mpsc::channel();
        let io = IoHandle::spawn(
            move |report: &[u8]| {
                let _ = tx.send(report.to_vec());
                Ok(64)
            },
            |_timeout: u32| Ok(Vec::new()),
            Default::default(),
        );
        let mut manager = DeviceManager::new();
        manager.begin_connect();
        manager
            .finish_connect("id".into(), "label".into(), model::PIXELBAR_PRO, io)
            .unwrap();
        manager
            .send_custom_text("词", TextLayout::Center, TextColor::White)
            .unwrap();
        manager.restore_lyric_display().unwrap();

        let frames: Vec<Vec<u8>> = rx.try_iter().collect();
        let clock = build_preset_report(UiPreset::Clock, 0).unwrap();
        assert!(
            frames
                .iter()
                .any(|frame| frame.as_slice() == clock.as_slice()),
            "原生文字歌词离开后必须显式切回时钟，不能只清空文字"
        );
        let context = manager.contexts().get("id").unwrap();
        assert!(!context.custom_text_modified);
        assert!(!context.lyric_screen_restore_pending);
        assert!(context.display_modified);
    }

    #[test]
    fn scene_guard_rejects_a106() {
        let mut manager = DeviceManager::new();
        assert!(manager.ensure_scene_supported().is_ok());
        manager.set_product_id(model::PIXELBAR);
        assert!(manager.ensure_scene_supported().is_err());
    }
}
