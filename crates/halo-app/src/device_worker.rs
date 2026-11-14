//! 设备工作线程：GUI 与 DeviceManager 之间唯一的通道。
//!
//! 为什么必须单开一条线程（计划 §3.2 / 风险 R4）：HID 读超时 1.2 s，场景下发最长 90 s。
//! 原版没有读线程，UI 线程会被 USB 阻塞。这里把 DeviceManager 整个搬到工作线程，
//! GUI 只做两件事：投递命令、取回快照 —— GUI 线程永远不会碰 DeviceManager，
//! 也就永远不会被一次设备超时卡住一帧。
//!
//! 歌词下发也在这条线程里（步骤 S4）：`LyricSlot` 是「单槽 latest-wins」，
//! GUI/播放器线程只覆盖槽，本线程每 250 ms 取一次该发的行。谁也不排队，
//! 于是慢写只会追平到当前行，不会把过期歌词一行行补发（spec §4.5）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{select, tick, unbounded, Receiver, Sender};
use halo_core::error::HaloError;
use halo_core::protocol::commands::LightingState;
use halo_core::protocol::constants::{SoundMode, TextColor, TextLayout, UiPreset};
use halo_device::io_thread::{IoHandle, READ_TIMEOUT_MS};
use halo_device::lyric_slot::LyricSlot;
use halo_device::manager::DeviceManager;
use parking_lot::Mutex;

/// 歌词槽的轮询周期。原版发送循环的等待超时就是 0.25 s（spec §4.5），此处等价。
pub const LYRIC_TICK_MS: u64 = 250;

/// 下拉框里的一条设备候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub selection_id: String,
    pub label: String,
    pub product_id: u16,
}

/// GUI 每帧读一次的设备快照。所有字段都是纯数据，可以随意 clone。
#[derive(Debug, Clone, Default)]
pub struct DeviceSnapshot {
    pub connected: bool,
    pub scanning: bool,
    pub devices: Vec<DeviceEntry>,
    pub selected: Option<String>,
    pub product_id: Option<u16>,
    /// 卡片右上角的六个字：已连接 / 未连接。
    pub status_text: String,
    /// 卡片右下角的第二行：连接成功时是「已连接 {label}」，否则是等待连接。
    pub detail_text: String,
    pub firmware: Option<String>,
    pub volume: Option<u8>,
    pub sound_mode: Option<SoundMode>,
    pub lighting: Option<LightingState>,
    /// 最后一次成功下发到设备的歌词行（UI 用它显示「屏幕上现在是什么」）。
    pub lyric_text: Option<String>,
    pub last_error: Option<String>,
    /// 每次状态变化自增，UI 用它判断是否需要重画缓存文本宽度（原版 unpolish/polish 的等价物）。
    pub revision: u64,
}

impl DeviceSnapshot {
    fn disconnected() -> Self {
        Self {
            status_text: "未连接".to_string(),
            detail_text: "等待连接".to_string(),
            ..Default::default()
        }
    }
}

/// GUI 发往工作线程的命令。
#[derive(Debug, Clone)]
pub enum DeviceCommand {
    Scan,
    Connect(String),
    Disconnect,
    RefreshState,
    SetVolume(u8),
    SetSoundMode(SoundMode),
    SetLighting {
        effect: u8,
        red: u8,
        green: u8,
        blue: u8,
        brightness_index: u8,
        speed: u8,
    },
    SetLightingEnabled(bool),
    ResetLighting(u8),
    SetPixelColor(u8, u8, u8),
    SendCustomText {
        text: String,
        layout: TextLayout,
        color: TextColor,
    },
    /// 恢复设备自己的文字显示（原版 `leave_lyric_mode`）。
    LeaveLyricMode,
    SelectPreset(UiPreset, u8),
    Shutdown,
}

/// 工作线程回给 GUI 的事件。
#[derive(Debug, Clone)]
enum DeviceEvent {
    Snapshot(Box<DeviceSnapshot>),
    Toast(String),
}

/// GUI 侧句柄：投递命令、取回最新快照。
pub struct DeviceClient {
    tx: Sender<DeviceCommand>,
    rx: Receiver<DeviceEvent>,
    snapshot: DeviceSnapshot,
    join: Option<JoinHandle<()>>,
    lyric_slot: Arc<LyricSlot>,
    sync_enabled: Arc<AtomicBool>,
}

impl DeviceClient {
    /// 起一条设备工作线程。无设备机器上也能正常构造，只是连不上。
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<DeviceCommand>();
        let (evt_tx, evt_rx) = unbounded::<DeviceEvent>();
        let lyric_slot = Arc::new(LyricSlot::new());
        let sync_enabled = Arc::new(AtomicBool::new(true));

        let worker_slot = Arc::clone(&lyric_slot);
        let worker_sync = Arc::clone(&sync_enabled);
        let join = thread::Builder::new()
            .name("halo-device-worker".into())
            .spawn(move || worker_loop(cmd_rx, evt_tx, worker_slot, worker_sync))
            .ok();
        Self {
            tx: cmd_tx,
            rx: evt_rx,
            snapshot: DeviceSnapshot::disconnected(),
            join,
            lyric_slot,
            sync_enabled,
        }
    }

    /// 投递命令。线程已退出时静默丢弃（关窗路径不该因为设备线程崩了再崩一次）。
    pub fn send(&self, command: DeviceCommand) {
        let _ = self.tx.send(command);
    }

    /// 供播放器线程使用的命令发送端（它需要请求「离开歌词模式」）。
    pub fn sender(&self) -> Sender<DeviceCommand> {
        self.tx.clone()
    }

    /// 歌词槽：播放器线程直接覆盖它，不进命令队列（latest-wins 不能被队列化）。
    pub fn lyric_slot(&self) -> Arc<LyricSlot> {
        Arc::clone(&self.lyric_slot)
    }

    /// 「同步控制」勾选框的运行时开关（原版 `set_sync_enabled`）。
    pub fn set_sync_enabled(&self, enabled: bool) {
        self.sync_enabled.store(enabled, Ordering::Relaxed);
    }

    /// 取回所有待处理事件，返回快照是否变化。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                DeviceEvent::Snapshot(snapshot) => {
                    self.snapshot = *snapshot;
                    changed = true;
                }
                DeviceEvent::Toast(message) => {
                    self.snapshot.last_error = Some(message);
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn snapshot(&self) -> &DeviceSnapshot {
        &self.snapshot
    }
}

impl Drop for DeviceClient {
    fn drop(&mut self) {
        let _ = self.tx.send(DeviceCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 工作线程主循环：串行执行命令；每 250 ms 顺带看一眼歌词槽。
fn worker_loop(
    rx: Receiver<DeviceCommand>,
    tx: Sender<DeviceEvent>,
    slot: Arc<LyricSlot>,
    sync_enabled: Arc<AtomicBool>,
) {
    let mut pool = DevicePool::new();
    pool.publish(&tx);
    let ticker = tick(Duration::from_millis(LYRIC_TICK_MS));
    loop {
        select! {
            recv(rx) -> message => match message {
                Ok(DeviceCommand::Shutdown) | Err(_) => break,
                Ok(other) => {
                    if let Err(err) = pool.handle(other) {
                        pool.snapshot.last_error = Some(err);
                        let _ = tx.send(DeviceEvent::Toast(
                            pool.snapshot.last_error.clone().unwrap_or_default(),
                        ));
                    }
                    pool.snapshot.revision = pool.snapshot.revision.wrapping_add(1);
                    pool.publish(&tx);
                }
            },
            recv(ticker) -> _ => {
                let enabled = sync_enabled.load(Ordering::Relaxed);
                if pool.send_due_lyric(&slot, enabled) {
                    pool.snapshot.revision = pool.snapshot.revision.wrapping_add(1);
                    pool.publish(&tx);
                }
            }
        }
    }
    pool.disconnect();
}

/// 真正持有 DeviceManager 与 HID 句柄的一侧。
struct DevicePool {
    manager: DeviceManager,
    snapshot: DeviceSnapshot,
    /// 歌词槽里的时间基准（槽用毫秒 i64，与 `Instant` 无关，便于单测注入）。
    started: Instant,
}

impl DevicePool {
    fn new() -> Self {
        Self {
            manager: DeviceManager::new(),
            snapshot: DeviceSnapshot::default(),
            started: Instant::now(),
        }
    }

    fn publish(&self, tx: &Sender<DeviceEvent>) {
        let _ = tx.send(DeviceEvent::Snapshot(Box::new(self.snapshot.clone())));
    }

    fn handle(&mut self, command: DeviceCommand) -> Result<(), String> {
        match command {
            DeviceCommand::Scan => self.scan(),
            DeviceCommand::Connect(selection_id) => self.connect(&selection_id),
            DeviceCommand::Disconnect => {
                self.disconnect();
                Ok(())
            }
            DeviceCommand::RefreshState => self.refresh(),
            DeviceCommand::SetVolume(level) => {
                let audio = self.manager.set_volume_confirmed(level).map_err(show)?;
                self.apply_audio(audio.volume, audio.sound_mode);
                Ok(())
            }
            DeviceCommand::SetSoundMode(mode) => {
                let audio = self.manager.set_sound_mode_confirmed(mode).map_err(show)?;
                self.apply_audio(audio.volume, audio.sound_mode);
                Ok(())
            }
            DeviceCommand::SetLighting {
                effect,
                red,
                green,
                blue,
                brightness_index,
                speed,
            } => {
                let state = self
                    .manager
                    .set_lighting_confirmed(effect, red, green, blue, brightness_index, speed)
                    .map_err(show)?;
                self.snapshot.lighting = Some(state);
                Ok(())
            }
            DeviceCommand::SetLightingEnabled(enabled) => {
                self.manager.set_lighting_enabled(enabled).map_err(show)
            }
            DeviceCommand::ResetLighting(effect) => {
                let state = self.manager.reset_lighting(effect).map_err(show)?;
                self.snapshot.lighting = Some(state);
                Ok(())
            }
            DeviceCommand::SetPixelColor(red, green, blue) => {
                self.manager.set_pixel_color(red, green, blue).map_err(show)
            }
            DeviceCommand::SendCustomText { text, layout, color } => {
                self.manager.send_custom_text(&text, layout, color).map_err(show)
            }
            DeviceCommand::LeaveLyricMode => {
                let result = self.manager.restore_music_lyrics().map_err(show);
                self.snapshot.lyric_text = None;
                result
            }
            DeviceCommand::SelectPreset(preset, scene) => {
                self.manager.select_preset_scene(preset, scene).map_err(show)
            }
            DeviceCommand::Shutdown => Ok(()),
        }
    }

    /// 取一条该发的歌词行写下去。返回 true 表示快照有变化。
    ///
    /// 三个契约点：① 未连接时**不消费**槽（连上后自然补发最新行）；
    /// ② 写成功才 `confirm`，失败走 0.5 s 退避且**不重发同一份残留**；
    /// ③ 失败只记歌词 lane 的冷却，不自动切到原生通道（原版语义）。
    fn send_due_lyric(&mut self, slot: &LyricSlot, sync_enabled: bool) -> bool {
        if !self.manager.is_connected() {
            return false;
        }
        let now_ms = self.started.elapsed().as_millis() as i64;
        let Some(pending) = slot.take_due(now_ms, sync_enabled) else {
            return false;
        };
        match self.manager.send_lyric_text(
            &pending.command.text,
            pending.command.layout,
            pending.command.color,
        ) {
            Ok(()) => {
                slot.confirm(&pending);
                if self.snapshot.lyric_text.as_deref() == Some(pending.command.text.as_str()) {
                    return false;
                }
                self.snapshot.lyric_text = Some(pending.command.text.clone());
                self.snapshot.last_error = None;
                true
            }
            Err(err) => {
                slot.fail(&pending, now_ms);
                let message = format!("歌词下发失败：{err}");
                if self.snapshot.last_error.as_deref() == Some(message.as_str()) {
                    return false;
                }
                self.snapshot.last_error = Some(message);
                true
            }
        }
    }

    fn scan(&mut self) -> Result<(), String> {
        self.snapshot.scanning = true;
        let devices = enumerate_candidates();
        self.snapshot.scanning = false;
        match devices {
            Ok(devices) => {
                self.snapshot.devices = devices
                    .iter()
                    .map(|device| DeviceEntry {
                        selection_id: device.selection_id.clone(),
                        label: device.display_label(),
                        product_id: device.product_id,
                    })
                    .collect();
                if self.snapshot.devices.is_empty() {
                    self.snapshot.detail_text = "没有发现 Halo HID 接口".to_string();
                }
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn connect(&mut self, selection_id: &str) -> Result<(), String> {
        if self.manager.is_connected() {
            self.disconnect();
        }
        // 扫描结果还没进快照时（比如直接用持久化的 selection_id 自动连接），先补一次。
        if self.snapshot.devices.is_empty() {
            self.scan()?;
        }
        let devices = enumerate_candidates()?;
        let Some(device) = devices
            .into_iter()
            .find(|device| device.selection_id == selection_id)
        else {
            self.manager.fail_no_candidates();
            return Err("没有找到所选音响，请重新扫描".to_string());
        };

        self.manager.begin_connect();
        let mut backend = halo_win::hid::create_backend();
        backend
            .open(&device)
            .map_err(|err| format!("打开设备失败：{err}"))?;

        let shared = Arc::new(Mutex::new(backend));
        let writer = Arc::clone(&shared);
        let reader = Arc::clone(&shared);
        let io = IoHandle::spawn(
            move |report: &[u8]| {
                let mut guard = writer.lock();
                guard
                    .write_report(report)
                    .map_err(|err| HaloError::transport(err.to_string()))
            },
            move |_timeout: u32| {
                let mut guard = reader.lock();
                guard
                    .read_report(READ_TIMEOUT_MS)
                    .map_err(|err| HaloError::transport(err.to_string()))
            },
            Arc::new(AtomicBool::new(false)),
        );

        let label = device.display_label();
        self.manager.finish_connect(
            device.selection_id.clone(),
            label.clone(),
            device.product_id,
            io,
        );
        self.snapshot.connected = true;
        self.snapshot.selected = Some(device.selection_id.clone());
        self.snapshot.product_id = Some(device.product_id);
        self.snapshot.status_text = "已连接".to_string();
        self.snapshot.detail_text = format!("已连接 {label}");
        self.snapshot.last_error = None;

        // 首屏捕获 + 状态读取：失败只记错误，不把已建立的连接拆掉。
        let _ = self.manager.capture_initial_screen_state();
        let _ = self.refresh();
        Ok(())
    }

    fn refresh(&mut self) -> Result<(), String> {
        if !self.manager.is_connected() {
            return Err("设备尚未连接".to_string());
        }
        self.snapshot.firmware = self.manager.query_firmware_version().ok();
        if let Ok(audio) = self.manager.query_audio_state() {
            self.apply_audio(audio.volume, audio.sound_mode);
        }
        if let Ok(state) = self.manager.query_lighting_state() {
            self.snapshot.lighting = Some(state);
        }
        Ok(())
    }

    fn apply_audio(&mut self, volume: u8, mode: SoundMode) {
        self.snapshot.volume = Some(volume);
        self.snapshot.sound_mode = Some(mode);
    }

    fn disconnect(&mut self) {
        self.manager.disconnect();
        self.snapshot.connected = false;
        self.snapshot.status_text = "未连接".to_string();
        self.snapshot.detail_text = "等待连接".to_string();
        self.snapshot.firmware = None;
        self.snapshot.volume = None;
        self.snapshot.sound_mode = None;
        self.snapshot.lighting = None;
        self.snapshot.lyric_text = None;
    }
}

fn enumerate_candidates() -> Result<Vec<halo_win::hid::DeviceInfo>, String> {
    Ok(halo_win::enumerate::enumerate_halo_devices())
}

/// 把领域错误翻成卡片上能读的一行中文。
fn show(error: HaloError) -> String {
    error.to_string()
}
