//! 设备工作线程：GUI 与 DeviceManager 之间唯一的通道。
//!
//! 为什么必须单开一条线程（计划 §3.2 / 风险 R4）：HID 读超时 1.2 s，场景下发最长 90 s。
//! 原版没有读线程，UI 线程会被 USB 阻塞。这里把 DeviceManager 整个搬到工作线程，
//! GUI 只做两件事：投递命令、取回快照 —— GUI 线程永远不会碰 DeviceManager，
//! 也就永远不会被一次设备超时卡住一帧。
//!
//! 歌词下发也在这条线程里（步骤 S4）：`LyricSlot` 是「单槽 latest-wins」，
//! GUI/播放器线程只覆盖槽，本线程每 50 ms 取一次该发的行。谁也不排队，
//! 于是慢写只会追平到当前行，不会把过期歌词一行行补发（spec §4.5）。

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{after, never, select, tick, unbounded, Receiver, Sender};
use halo_core::error::HaloError;
use halo_core::lyrics::paging::split_pages;
use halo_core::protocol::clock::ClockSample;
use halo_core::protocol::commands::{LightingState, DEFAULT_SCREEN_RGB};
use halo_core::protocol::constants::{model, SoundMode, TextColor, TextLayout, UiPreset};
use halo_device::io_thread::IoHandle;
use halo_device::lyric_slot::LyricSlot;
use halo_device::manager::DeviceManager;
use halo_device::text_channel::{route, TextChannel};
use halo_win::hid::DeviceInfo;
use parking_lot::Mutex;

/// 歌词槽的轮询周期。原版发送循环的等待超时是 0.25 s（spec §4.5），但 Rust
/// 侧已经把 HID 写放到独立 IO 线程，0.25 s 只会让新行多等一拍；50 ms 足够
/// 保持 20 Hz 的低开销，又不会让用户听感上“慢半拍”。
pub const LYRIC_TICK_MS: u64 = 50;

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
    pub retrying: bool,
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
    pub clock_status: String,
    pub connection_epoch: u64,
    pub screen_result: Option<(u64, String)>,
    pub lighting: Option<LightingState>,
    /// 最后一次成功下发到设备的歌词行（UI 用它显示「屏幕上现在是什么」）。
    pub lyric_text: Option<String>,
    /// F12：最后一次成功下发的场景（分类 / 场景 / 字节数），没下发过就是 None。
    pub last_scene: Option<String>,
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

// ---------------------------------------------------------------------------
// 设备选择回退链（纯函数：只看候选列表，不碰 HID，便于单测）
// ---------------------------------------------------------------------------

/// 身份串（序列号 / 标签）参与匹配的最短长度。
///
/// 太短的串（例如序列号只剩 "A"）会把每台候选都算成命中，反而把「分不清」变成
/// 「都能匹配」—— 所以宁可放弃回退，也不靠短串猜。
const IDENTITY_HINT_MIN_LEN: usize = 4;

/// 从 `selection_id` 里取 `VID:PID` 前缀（`2D99:A160:serial:...` → `2D99:A160`）。
///
/// 前缀是「同一型号」的唯一判据：序列号读不到之后，id 会从 `serial:` 退化成
/// `path:`，但 `VID:PID` 前缀不变 —— 这是回退链能接回同一台音响的根本原因。
pub fn vid_pid_prefix(selection_id: &str) -> Option<&str> {
    let mut parts = selection_id.splitn(3, ':');
    let vendor = parts.next()?;
    let product = parts.next()?;
    if vendor.is_empty() || product.is_empty() {
        return None;
    }
    let end = vendor.len() + 1 + product.len();
    selection_id.get(..end)
}

/// 回退链的解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceSelection {
    /// a. 与持久化 id 完全一致（回写之后永远走这一支）。
    Exact(usize),
    /// b. 同 `VID:PID` 只有一台候选。
    UniquePrefix(usize),
    /// c. 同型号多台，但序列号 / 标签串只为其中一台作证。
    SerialHit(usize),
    /// d. 同型号多台且无法区分 —— 绝不盲连。
    Ambiguous { prefix: String, count: usize },
    /// 没有任何候选能对上。
    NotFound { prefix: Option<String> },
}

impl DeviceSelection {
    /// 命中候选在本次枚举结果里的下标；`None` = 不能连。
    pub fn index(&self) -> Option<usize> {
        match self {
            Self::Exact(index) | Self::UniquePrefix(index) | Self::SerialHit(index) => Some(*index),
            Self::Ambiguous { .. } | Self::NotFound { .. } => None,
        }
    }

    /// 连不上时给用户看的一行中文（概览页卡片第二行与 toast 共用同一句话）。
    pub fn failure_message(&self) -> Option<String> {
        match self {
            Self::Ambiguous { count, .. } => {
                Some(format!("找到 {count} 台同型号音响，请在概览页选择"))
            }
            Self::NotFound { .. } => Some("没有找到所选音响，请重新扫描".to_string()),
            Self::Exact(_) | Self::UniquePrefix(_) | Self::SerialHit(_) => None,
        }
    }
}

/// 回退链：精确 → 同型号唯一 → 序列号/标签唯一 → 多台不盲连。
///
/// 为什么不能盲连（d 分支）：同型号多台时随手挑一台，可能把用户在这一台上做的
/// 音量/灯效写到隔壁那台，而两台的指令回读都「正常」—— 用户没有任何线索发现串台。
/// 所以只要分不清就停下来，把候选留在快照里让人自己选，并把停下来的原因写进状态。
pub fn resolve_selection(selection_id: &str, candidates: &[DeviceInfo]) -> DeviceSelection {
    // a. 精确匹配：回写之后的 id 永远命中这里，回退只发生一次。
    if let Some(index) = candidates
        .iter()
        .position(|candidate| candidate.selection_id == selection_id)
    {
        return DeviceSelection::Exact(index);
    }
    let Some(prefix) = vid_pid_prefix(selection_id) else {
        return DeviceSelection::NotFound { prefix: None };
    };
    let same_model: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| vid_pid_prefix(candidate.selection_id.as_str()) == Some(prefix))
        .map(|(index, _)| index)
        .collect();
    match same_model.len() {
        0 => DeviceSelection::NotFound {
            prefix: Some(prefix.to_string()),
        },
        // b. 型号唯一：序列号从 hidapi 里消失、id 退化成 path 时就走这里（B1 现场）。
        1 => DeviceSelection::UniquePrefix(same_model[0]),
        _ => {
            // c. 同型号多台时才动用序列号/标签，而且必须唯一命中。
            let hints = serial_hints(selection_id);
            let hits: Vec<usize> = same_model
                .iter()
                .copied()
                .filter(|index| {
                    hints
                        .iter()
                        .any(|hint| identity_matches(hint, &candidates[*index]))
                })
                .collect();
            match hits.len() {
                1 => DeviceSelection::SerialHit(hits[0]),
                // d. 0 台或 2 台以上 —— 都算分不清，一律不连。
                _ => DeviceSelection::Ambiguous {
                    prefix: prefix.to_string(),
                    count: same_model.len(),
                },
            }
        }
    }
}

/// 无人值守重试只允许唯一、完全相同的身份，防止切换到另一台同型号音响。
fn retry_selection(selection_id: &str, devices: &[DeviceInfo]) -> DeviceSelection {
    let mut matches = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| d.selection_id == selection_id);
    if let Some((index, _)) = matches.next() {
        if matches.next().is_none() {
            return DeviceSelection::Exact(index);
        }
        return DeviceSelection::Ambiguous {
            prefix: vid_pid_prefix(selection_id).unwrap_or_default().into(),
            count: 2 + matches.count(),
        };
    }
    DeviceSelection::NotFound {
        prefix: vid_pid_prefix(selection_id).map(str::to_owned),
    }
}

/// 旧版 `selection_id` 里的序列号是 UTF-8 字节的十六进制；解不出来就返回 `None`。
fn hex_decode(text: &str) -> Option<String> {
    if text.is_empty() || text.len() % 2 != 0 || !text.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let pair = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(pair, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

/// `halo_core::device_identity::percent_encode` 的逆操作（非法 `%` 序列返回 `None`）。
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// 从持久化 id 的 `:serial:<tail>` 取出可比较的序列号串。
///
/// 三种历史写法都要认：现在的 `percent_encode(serial)`、早期的 UTF-8 十六进制
/// （`415035453737350A` → `AP5E775`），以及原样未编码的序列号。
fn serial_hints(selection_id: &str) -> Vec<String> {
    let Some((_, tail)) = selection_id.split_once(":serial:") else {
        return Vec::new();
    };
    let mut hints = vec![tail.to_string()];
    if let Some(decoded) = percent_decode(tail).filter(|decoded| decoded != tail) {
        hints.push(decoded);
    }
    if let Some(decoded) = hex_decode(tail).map(|decoded| decoded.trim().to_string()) {
        if !decoded.is_empty() && !hints.contains(&decoded) {
            hints.push(decoded);
        }
    }
    hints.retain(|hint| hint.trim().len() >= IDENTITY_HINT_MIN_LEN);
    hints
}

/// 序列号 / 标签串能不能为这台候选作证（大小写不敏感，按子串双向包含）。
fn identity_matches(hint: &str, device: &DeviceInfo) -> bool {
    let hint = hint.trim();
    if hint.len() < IDENTITY_HINT_MIN_LEN {
        return false;
    }
    let lowered_hint = hint.to_ascii_lowercase();
    if let Some(serial) = device
        .serial_number
        .as_deref()
        .map(str::trim)
        .filter(|serial| !serial.is_empty())
    {
        let lowered_serial = serial.to_ascii_lowercase();
        if lowered_serial == lowered_hint
            || lowered_serial.contains(&lowered_hint)
            || (lowered_serial.len() >= IDENTITY_HINT_MIN_LEN
                && lowered_hint.contains(&lowered_serial))
        {
            return true;
        }
    }
    device
        .display_label()
        .to_ascii_lowercase()
        .contains(&lowered_hint)
}

/// GUI 发往工作线程的命令。
#[derive(Debug, Clone)]
pub enum DeviceCommand {
    Scan,
    SetReconnectInterval(f64),
    SetSyncEnabled(bool),
    Connect(String),
    ConnectOnBoot(String),
    SystemShutdown(Sender<()>),
    Disconnect,
    RefreshState,
    SyncClock(u64),
    SetVolume(u8, u64),
    /// 自检专用：写音量后回读确认，慢但能证明设备真的接受了写入。
    /// 界面路径绝不走这条（固件异步应用，回读会排队并拿到旧值）。
    SetVolumeAndConfirm(u8),
    SetSoundMode(SoundMode, u64),
    SetLighting {
        epoch: u64,
        effect: u8,
        red: u8,
        green: u8,
        blue: u8,
        brightness_index: u8,
        speed: u8,
    },
    SetLightingEnabled(bool, u64),
    TestSystemDisplay(bool, u64),
    ResetLighting(u8, u64),
    SetPixelColor(u8, u8, u8, u64),
    SendCustomText {
        epoch: u64,
        text: String,
        layout: TextLayout,
        color: TextColor,
    },
    /// 自检专用：把超宽文本原样发出去（不截断），只给长句探针用。
    SendProbeText {
        text: String,
        layout: TextLayout,
        color: TextColor,
    },
    /// 恢复设备自己的文字显示（原版 `leave_lyric_mode`）。
    LeaveLyricMode,
    /// A pause or missing lyrics can end while the command is queued.
    LeaveLyricModeIfIdle,
    #[allow(dead_code)] // F12 接入 CM_ED03 场景下发后构造
    SelectPreset(UiPreset, u8, u64),
    /// F12：把本地场景资源写成一帧帧 CM_ED03 壁纸（设备线程还会再校验一次型号）。
    ApplyScene {
        epoch: u64,
        category: u8,
        scene: u8,
        payload: Vec<u8>,
    },
    Shutdown,
}

/// 错误和设备状态一起发布。界面隐藏期间不积压历史快照。
type LatestSnapshot = Mutex<Option<DeviceSnapshot>>;

/// GUI 侧句柄：投递命令、取回最新快照。
pub struct DeviceClient {
    tx: Sender<DeviceCommand>,
    latest: Arc<LatestSnapshot>,
    snapshot: DeviceSnapshot,
    join: Option<JoinHandle<()>>,
    lyric_slot: Arc<LyricSlot>,
}

impl DeviceClient {
    /// 命令行自检沿用原有行为，连接时不写时钟。
    pub fn spawn() -> Self {
        Self::spawn_inner(false)
    }

    pub fn spawn_desktop() -> Self {
        Self::spawn_inner(true)
    }

    fn spawn_inner(sync_clock: bool) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<DeviceCommand>();
        let latest = Arc::new(LatestSnapshot::default());
        let output = latest.clone();
        let lyric_slot = Arc::new(LyricSlot::new());

        let worker_slot = Arc::clone(&lyric_slot);
        let join = thread::Builder::new()
            .name("halo-device-worker".into())
            .spawn(move || worker_loop(cmd_rx, output, worker_slot, sync_clock))
            .ok();
        Self {
            tx: cmd_tx,
            latest,
            snapshot: DeviceSnapshot::disconnected(),
            join,
            lyric_slot,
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
        self.send(DeviceCommand::SetSyncEnabled(enabled));
    }

    /// 取回最新快照，返回快照是否变化。
    pub fn poll(&mut self) -> bool {
        let Some(snapshot) = self.latest.lock().take() else {
            return false;
        };
        self.snapshot = snapshot;
        true
    }

    pub fn snapshot(&self) -> &DeviceSnapshot {
        &self.snapshot
    }
}

impl Drop for DeviceClient {
    fn drop(&mut self) {
        let _ = self.tx.send(DeviceCommand::Shutdown);
        if let Some(join) = self.join.take() {
            halo_core::shutdown::finish_worker(join, Duration::from_millis(900));
        }
    }
}

/// 工作线程主循环：串行执行命令；每 50 ms 顺带看一眼歌词槽。
fn worker_loop(
    rx: Receiver<DeviceCommand>,
    tx: Arc<LatestSnapshot>,
    slot: Arc<LyricSlot>,
    sync_clock: bool,
) {
    let mut pool = DevicePool::new(slot);
    pool.sync_clock = sync_clock;
    pool.publish(&tx);
    let ticker = tick(Duration::from_millis(LYRIC_TICK_MS));
    let idle = never();
    // 排空 SetVolume 时遇到的非音量命令暂存到这里，保持原有顺序。
    let mut pending: VecDeque<DeviceCommand> = VecDeque::new();
    loop {
        if let Some(command) = pending.pop_front() {
            if !execute_command(&mut pool, &tx, command) {
                break;
            }
            continue;
        }
        let lyrics = if pool.snapshot.connected && pool.sync_enabled && !pool.test_dark {
            &ticker
        } else {
            &idle
        };
        select! {
            recv(rx) -> message => match message {
                Ok(DeviceCommand::Shutdown) | Err(_) => break,
                Ok(DeviceCommand::SetVolume(mut level, epoch)) => {
                    // 拖滑块会连续投递 SetVolume。若逐条执行，每条都要等 120 ms
                    // 回显排空，16 档拖满就会积压约 2 s；设备慢时还会更久。
                    // 这里只保留队列里最后一个音量值，先把中间值丢掉再写。
                    level = coalesce_volume(level, epoch, &rx, &mut pending);
                    if !execute_command(&mut pool, &tx, DeviceCommand::SetVolume(level, epoch)) {
                        break;
                    }
                }
                Ok(other) => {
                    if !execute_command(&mut pool, &tx, other) {
                        break;
                    }
                }
            },
            recv(pool.maintenance) -> _ => {
                // 已排队的断开、退出或切换设备命令优先。
                if let Ok(command) = rx.try_recv() {
                    pending.push_back(command);
                    pool.schedule_check();
                    continue;
                }
                if pool.check_connection() {
                    pool.snapshot.revision = pool.snapshot.revision.wrapping_add(1);
                    pool.publish(&tx);
                }
                pool.schedule_check();
            }
            recv(lyrics) -> _ => {
                if pool.send_due_lyric(pool.sync_enabled) {
                    pool.snapshot.revision = pool.snapshot.revision.wrapping_add(1);
                    pool.publish(&tx);
                }
            }
        }
    }
    pool.disconnect();
}

/// 把排队中的连续 SetVolume 收敛成最后一个值。
///
/// 遇到第一条非音量命令就停下并放进 `pending`，保证它不会被后来的音量命令
/// 越过；它之后排队的音量命令留到下一轮再收敛。
fn coalesce_volume(
    mut level: u8,
    epoch: u64,
    rx: &Receiver<DeviceCommand>,
    pending: &mut VecDeque<DeviceCommand>,
) -> u8 {
    while let Ok(next) = rx.try_recv() {
        match next {
            DeviceCommand::SetVolume(latest, target) if epoch == target => level = latest,
            other => {
                pending.push_back(other);
                break;
            }
        }
    }
    level
}

/// 执行一条命令并发布快照；返回 false 表示收到 Shutdown。
fn execute_command(pool: &mut DevicePool, tx: &LatestSnapshot, command: DeviceCommand) -> bool {
    if let DeviceCommand::SystemShutdown(done) = command {
        if pool.manager.is_connected() {
            let _ = pool.set_system_display(false);
        }
        let _ = done.send(());
        // Stop before queued lyrics or normal exit cleanup can relight the display.
        return false;
    }
    if let DeviceCommand::Shutdown = &command {
        return false;
    }
    let action = match &command {
        DeviceCommand::TestSystemDisplay(true, _) => Some("测试开灯与亮屏"),
        DeviceCommand::TestSystemDisplay(false, _) => Some("测试关灯与熄屏"),
        DeviceCommand::SendCustomText { .. } => Some("自定义文字"),
        DeviceCommand::SetPixelColor(..) => Some("纯色"),
        DeviceCommand::SelectPreset(..) | DeviceCommand::ApplyScene { .. } => Some("场景"),
        _ => None,
    };
    let result = pool.handle(command);
    if let Some(action) = action {
        let id = pool
            .snapshot
            .screen_result
            .as_ref()
            .map_or(1, |(id, _)| id.wrapping_add(1));
        let message = match &result {
            Ok(()) => format!("{action}已发送"),
            Err(err) => format!("{action}发送失败 · {err}"),
        };
        pool.snapshot.screen_result = Some((id, message));
    }
    if let Err(err) = result {
        pool.snapshot.last_error = Some(err);
    }
    pool.snapshot.revision = pool.snapshot.revision.wrapping_add(1);
    pool.publish(tx);
    true
}

/// 长行分页的兜底翻页间隔：时间轴未知（播放器直给一行、没有曲长）时用它。
///
/// 真机实测（2026-11-16）：1.8 s 一页「没看清就跳了」，2.4 s 正好。
pub(crate) const LYRIC_PAGE_DWELL: Duration = Duration::from_millis(2400);

/// 每页最短停留：一行 3 秒却有 3 页时，均分会变成 1 秒一闪，不如让末页被下一行截掉。
const MIN_PAGE_DWELL: Duration = Duration::from_millis(1200);

/// 每页最长停留：末行后面常跟几十秒尾奏，按「到曲终」均分会让最后一页等半分钟；
/// 超过这个值就按这个值翻页，让整行在尾奏里循环显示。
const MAX_PAGE_DWELL: Duration = Duration::from_millis(3500);

/// 一行分 `pages` 页时每页停多久：把这一行的显示时间均分给各页。
///
/// 用户定的规则（m00653）：「改为当前这句歌词的显示时间/页数」—— 翻页跟着歌走，
/// 而不是固定节拍；时间轴未知时才退回 `LYRIC_PAGE_DWELL`。
/// 上下再夹一层：太短的行别闪成 1 秒，太长的尾奏别让末页等半分钟。
fn page_dwell(duration_ms: Option<i64>, pages: usize) -> Duration {
    let pages = pages.max(1) as u64;
    match duration_ms.filter(|ms| *ms > 0) {
        Some(ms) => Duration::from_millis(ms as u64 / pages).clamp(MIN_PAGE_DWELL, MAX_PAGE_DWELL),
        None => LYRIC_PAGE_DWELL,
    }
}

/// 当前这一行的分页轮播状态（F30）。
///
/// 一行超过一屏（32 个半列）时切成多页，`send_due_lyric` 每拍检查一次是否到点翻页。
/// 只保留当前行：新行到达就整份替换，不排队。
#[derive(Debug, Default)]
struct LyricPager {
    pages: Vec<String>,
    index: usize,
    next_at: Option<Instant>,
    /// 本行每页停多久（`page_dwell` 算出来，整行不变）。
    dwell: Duration,
    layout: Option<TextLayout>,
    color: Option<TextColor>,
}

impl LyricPager {
    /// 开始轮播一行；只有一页时不再排下一拍。
    fn start(
        &mut self,
        pages: Vec<String>,
        layout: TextLayout,
        color: TextColor,
        duration_ms: Option<i64>,
    ) {
        self.dwell = page_dwell(duration_ms, pages.len());
        self.index = 0;
        self.next_at = (pages.len() > 1).then(|| Instant::now() + self.dwell);
        self.pages = pages;
        self.layout = Some(layout);
        self.color = Some(color);
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    /// 到点则推进一页；`None` 表示这一拍不翻。
    ///
    /// 走到最后一页就停住（不循环），之后也不再排下一拍。
    fn next_page(&mut self) -> Option<String> {
        if self.pages.len() <= 1 {
            return None;
        }
        if Instant::now() < self.next_at? {
            return None;
        }
        let next = self.index + 1;
        if next >= self.pages.len() {
            self.next_at = None;
            return None;
        }
        self.index = next;
        self.next_at = Some(Instant::now() + self.dwell);
        Some(self.pages[self.index].clone())
    }
}

/// 真正持有 DeviceManager 与 HID 句柄的一侧。
struct DevicePool {
    wake_on_connect: bool,
    test_dark: bool,
    screen_rgb: [u8; 3],
    manager: DeviceManager,
    slot: Arc<LyricSlot>,
    sync_enabled: bool,
    sync_clock: bool,
    // 只有 GUI 配置自动重连，命令行自检保持单次连接。
    retry_interval: Option<Duration>,
    maintenance: Receiver<Instant>,
    active_path: Option<String>,
    snapshot: DeviceSnapshot,
    /// 歌词槽里的时间基准（槽用毫秒 i64，与 `Instant` 无关，便于单测注入）。
    started: Instant,
    /// 长行分页轮播（F30）。
    pager: LyricPager,
}

impl DevicePool {
    fn new(slot: Arc<LyricSlot>) -> Self {
        Self {
            manager: DeviceManager::new(),
            slot,
            sync_enabled: true,
            sync_clock: false,
            wake_on_connect: false,
            test_dark: false,
            screen_rgb: DEFAULT_SCREEN_RGB,
            retry_interval: None,
            maintenance: never(),
            active_path: None,
            snapshot: DeviceSnapshot::disconnected(),
            started: Instant::now(),
            pager: LyricPager::default(),
        }
    }

    fn publish(&self, latest: &LatestSnapshot) {
        let snapshot = self.snapshot.clone();
        let previous = latest.lock().replace(snapshot);
        drop(previous);
    }

    fn handle(&mut self, command: DeviceCommand) -> Result<(), String> {
        let boot = matches!(command, DeviceCommand::ConnectOnBoot(_));
        match command {
            DeviceCommand::Scan => self.scan(),
            DeviceCommand::SetSyncEnabled(enabled) => {
                if enabled == self.sync_enabled {
                    return Ok(());
                }
                self.sync_enabled = enabled;
                if enabled {
                    self.slot.mark_layout_dirty();
                } else if self.manager.is_connected() {
                    return self.leave_lyric_mode();
                }
                Ok(())
            }
            DeviceCommand::SetReconnectInterval(seconds) => {
                self.retry_interval = Some(halo_device::reconnect::effective_interval(
                    seconds.min(60.0),
                ));
                self.schedule_check();
                Ok(())
            }
            DeviceCommand::Connect(selection_id) | DeviceCommand::ConnectOnBoot(selection_id) => {
                self.wake_on_connect = boot;
                self.disconnect();
                self.snapshot.selected = Some(selection_id.clone());
                let result = enumerate_candidates().and_then(|devices| {
                    let resolution = resolve_selection(&selection_id, &devices);
                    self.connect(&devices, resolution)
                });
                self.snapshot.retrying =
                    result.is_err() && self.retry_interval.is_some() && !selection_id.is_empty();
                self.schedule_check();
                result
            }
            DeviceCommand::Disconnect => {
                self.wake_on_connect = false;
                self.disconnect();
                Ok(())
            }
            DeviceCommand::SyncClock(epoch) => {
                self.check_target(epoch)?;
                self.sync_device_clock();
                Ok(())
            }
            DeviceCommand::RefreshState => self.refresh(),
            DeviceCommand::SetVolume(level, epoch) => {
                self.check_target(epoch)?;
                // 只写不立刻回读：固件是异步应用音量的，写完马上 query 经常拿到旧值
                // （旧版日志里就有「请求 1，设备返回 5」）。回读还会串行占用三倍
                // HID 往返，滑块连续拖动时命令排队，用户要等几十秒。
                // 写入成功即采用请求值；下一次 RefreshState/重连再与设备对齐。
                self.manager.set_volume(level).map_err(show)?;
                self.snapshot.volume = Some(level);
                Ok(())
            }
            DeviceCommand::SetVolumeAndConfirm(level) => {
                let audio = self.manager.set_volume_confirmed(level).map_err(show)?;
                self.apply_audio(audio.volume, audio.sound_mode);
                Ok(())
            }
            DeviceCommand::SetSoundMode(mode, epoch) => {
                self.check_target(epoch)?;
                // 同上：写成功就更新界面，避免「点了没反应」；设备实际模式由
                // 后续 RefreshState 校准（固件不会把合法的三种模式改成别的值）。
                self.manager.set_sound_mode(mode).map_err(show)?;
                self.snapshot.sound_mode = Some(mode);
                Ok(())
            }
            DeviceCommand::SetLighting {
                epoch,
                effect,
                red,
                green,
                blue,
                brightness_index,
                speed,
            } => {
                self.check_target(epoch)?;
                let state = self
                    .manager
                    .set_lighting_confirmed(effect, red, green, blue, brightness_index, speed)
                    .map_err(show)?;
                self.snapshot.lighting = Some(state);
                Ok(())
            }
            DeviceCommand::SetLightingEnabled(true, epoch) if self.test_dark => {
                self.handle(DeviceCommand::TestSystemDisplay(true, epoch))
            }
            DeviceCommand::TestSystemDisplay(on, epoch) => {
                self.check_target(epoch)?;
                self.pager.reset();
                self.snapshot.lyric_text = None;
                self.test_dark = !on;
                if on {
                    self.slot.mark_layout_dirty();
                }
                self.set_system_display(on)
            }
            DeviceCommand::SetLightingEnabled(enabled, epoch) => {
                self.check_target(epoch)?;
                self.manager.set_lighting_enabled(enabled).map_err(show)
            }
            DeviceCommand::ResetLighting(effect, epoch) => {
                self.check_target(epoch)?;
                let state = self.manager.reset_lighting(effect).map_err(show)?;
                self.snapshot.lighting = Some(state);
                Ok(())
            }
            DeviceCommand::SetPixelColor(red, green, blue, epoch) => {
                self.check_target(epoch)?;
                self.manager
                    .set_pixel_color(red, green, blue)
                    .map_err(show)?;
                self.remember_screen_rgb([red, green, blue]);
                Ok(())
            }
            DeviceCommand::SendCustomText {
                epoch,
                text,
                layout,
                color,
            } => {
                self.check_target(epoch)?;
                self.manager
                    .send_custom_text(&text, layout, color)
                    .map_err(show)
            }
            DeviceCommand::SendProbeText {
                text,
                layout,
                color,
            } => {
                // 长句探针：原生通道走不截断的 raw 路径，歌词 lane 本来就不截
                // （只有 255 字节上限），两种通道都不经过 `lyric_line_text`。
                let result = match lyric_channel(layout) {
                    TextChannel::LyricLane => self
                        .manager
                        .send_lyric_text(&text, layout, color)
                        .map_err(show),
                    TextChannel::Native => self
                        .manager
                        .send_raw_custom_text(text.as_bytes(), layout, color)
                        .map_err(show),
                };
                if result.is_ok() {
                    self.snapshot.lyric_text = Some(text);
                }
                result
            }
            DeviceCommand::LeaveLyricModeIfIdle
                if self.test_dark || !self.sync_enabled || self.slot.has_desired() =>
            {
                Ok(())
            }
            DeviceCommand::LeaveLyricMode | DeviceCommand::LeaveLyricModeIfIdle => {
                self.leave_lyric_mode()
            }
            DeviceCommand::SelectPreset(preset, scene, epoch) => {
                self.check_scene_target(epoch)?;
                self.manager
                    .select_preset_scene(preset, scene)
                    .map_err(show)
            }
            DeviceCommand::ApplyScene {
                epoch,
                category,
                scene,
                payload,
            } => {
                self.check_scene_target(epoch)?;
                let bytes = payload.len();
                if let Err(err) = self
                    .manager
                    .apply_scene_resource(model::PIXELBAR_PRO, &payload)
                {
                    // 失败文案由 worker_loop 统一落到 last_error / toast，这里只补一行日志。
                    // 不重试：包已经在内存里，重发只会让设备停在半截状态。
                    log::warn!(
                        "场景下发失败：分类 {category} · 场景 {scene} · {bytes} 字节：{err}"
                    );
                    return Err(show(err));
                }
                self.snapshot.last_error = None;
                self.snapshot.last_scene = Some(scene_applied_text(category, scene, bytes));
                log::info!("场景下发成功：分类 {category} · 场景 {scene} · {bytes} 字节");
                Ok(())
            }
            DeviceCommand::Shutdown | DeviceCommand::SystemShutdown(_) => Ok(()),
        }
    }

    fn remember_screen_rgb(&mut self, rgb: [u8; 3]) {
        if rgb != [0; 3] {
            self.screen_rgb = rgb;
        }
    }

    fn set_system_display(&mut self, on: bool) -> Result<(), String> {
        // Attempt every write even when one component is unavailable.
        let mut errors = Vec::new();
        if let Err(err) = self.manager.set_lighting_enabled(on) {
            errors.push(format!("灯光 · {err}"));
        }
        if !on {
            if let Err(err) = self.manager.restore_music_lyrics() {
                errors.push(format!("歌词层 · {err}"));
            }
        }
        if on {
            if let Err(err) = self.manager.select_preset_scene(UiPreset::Clock, 0) {
                errors.push(format!("时钟 · {err}"));
            }
        }
        // 预设和像素色是独立指令。切回时钟后还要覆盖关灯时写入的黑色。
        let [red, green, blue] = if on { self.screen_rgb } else { [0; 3] };
        if let Err(err) = self.manager.set_pixel_color(red, green, blue) {
            errors.push(format!("屏幕 · {err}"));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            let message = errors.join("，");
            log::warn!("Halo display switch ({on}) failed: {message}");
            Err(message)
        }
    }

    fn leave_lyric_mode(&mut self) -> Result<(), String> {
        self.pager.reset();
        self.snapshot.lyric_text = None;
        self.manager.restore_lyric_display().map_err(show)
    }

    /// 取一条该发的歌词行写下去。返回 true 表示快照有变化。
    ///
    /// 三个契约点：① 未连接时**不消费**槽（连上后自然补发最新行）；
    /// ② 写成功才 `confirm`，失败走 0.5 s 退避且**不重发同一份残留**；
    /// ③ 通道由布局决定（上下切换→歌词 lane，其余→原生文字），失败不会在两条通道间来回切。
    ///
    /// F30：一行超过一屏（32 个半列）时切成多页，把这一行的显示时间均分给各页轮播 ——
    /// 真机实测固件对超宽文本不是截断、而是整屏黑掉，客户端必须自己分页。
    fn send_due_lyric(&mut self, sync_enabled: bool) -> bool {
        if self.test_dark || !sync_enabled || !self.manager.is_connected() {
            self.pager.reset();
            return false;
        }
        // 槽被清空（停歌/换歌/无歌词）时停止轮播，否则旧行会被一直翻页。
        if !self.slot.has_desired() {
            self.pager.reset();
            return false;
        }
        let now_ms = self.started.elapsed().as_millis() as i64;
        if let Some(pending) = self.slot.take_due(now_ms, sync_enabled) {
            // 每页宽度按通道给：原生通道（静态/滚动）一屏只有 32 半列 —— 真机实测
            // 超过 16 个全角字（48 字节）整屏黑掉，滚动布局也一样（2026-11-17 复测）；
            // 歌词 lane 的缓冲是 255 字节，整行发过去由固件自己滚，不分页。
            let pages = match lyric_channel(pending.command.layout) {
                TextChannel::LyricLane => vec![pending.command.text.clone()],
                TextChannel::Native => split_pages(&pending.command.text),
            };
            let first = pages[0].clone();
            return match self.write_lyric(&first, pending.command.layout, pending.command.color) {
                Ok(()) => {
                    self.slot.confirm(&pending);
                    self.pager.start(
                        pages,
                        pending.command.layout,
                        pending.command.color,
                        pending.command.duration_ms,
                    );
                    self.set_lyric_text(first)
                }
                Err(err) => {
                    self.slot
                        .fail(&pending, self.started.elapsed().as_millis() as i64);
                    self.pager.reset();
                    self.set_lyric_error(err)
                }
            };
        }

        // 没有新行：到点翻下一页。
        let (Some(layout), Some(color)) = (self.pager.layout, self.pager.color) else {
            return false;
        };
        let Some(page) = self.pager.next_page() else {
            return false;
        };
        match self.write_lyric(&page, layout, color) {
            Ok(()) => self.set_lyric_text(page),
            Err(err) => {
                // 失败就停轮播，别每页都刷一条错误。
                self.pager.next_at = None;
                self.set_lyric_error(err)
            }
        }
    }

    /// 按布局把一页文字写到对应通道。
    fn write_lyric(
        &mut self,
        text: &str,
        layout: TextLayout,
        color: TextColor,
    ) -> Result<(), String> {
        let result = match lyric_channel(layout) {
            TextChannel::LyricLane => self.manager.send_lyric_text(text, layout, color),
            TextChannel::Native => self.manager.send_custom_text(text, layout, color),
        };
        result.map_err(|err| err.to_string())
    }

    fn set_lyric_text(&mut self, text: String) -> bool {
        if self.snapshot.lyric_text.as_deref() == Some(text.as_str()) {
            return false;
        }
        self.snapshot.lyric_text = Some(text);
        self.snapshot.last_error = None;
        true
    }

    fn set_lyric_error(&mut self, err: String) -> bool {
        let message = format!("歌词下发失败：{err}");
        if self.snapshot.last_error.as_deref() == Some(message.as_str()) {
            return false;
        }
        self.snapshot.last_error = Some(message);
        true
    }

    fn schedule_check(&mut self) {
        self.maintenance = match self.retry_interval {
            Some(_) if self.snapshot.connected => after(Duration::from_secs(2)),
            Some(interval) if self.snapshot.retrying => after(interval),
            _ => never(),
        };
    }

    fn check_connection(&mut self) -> bool {
        if let Some(path) = &self.active_path {
            return self.handle_presence(halo_win::hid_native::interface_present(path));
        }
        if !self.snapshot.retrying {
            return false;
        }
        let Some(id) = &self.snapshot.selected else {
            return false;
        };
        let Some(devices) = halo_win::hid_native::reconnect_candidates() else {
            return false;
        };
        let resolution = retry_selection(id, &devices);
        // 状态不变时不重复投递快照、弹窗或日志。
        let previous = std::mem::take(&mut self.snapshot.devices);
        match self.connect(&devices, resolution) {
            Ok(()) => true,
            Err(message) => {
                let changed = previous != self.snapshot.devices
                    || self.snapshot.last_error.as_ref() != Some(&message);
                self.snapshot.last_error = Some(message);
                self.snapshot.detail_text = "等待原设备重新连接".into();
                changed
            }
        }
    }

    fn handle_presence(&mut self, present: Option<bool>) -> bool {
        if present != Some(false) || !self.snapshot.connected {
            return false;
        }
        self.disconnect();
        let snapshot = &mut self.snapshot;
        snapshot
            .devices
            .retain(|d| Some(&d.selection_id) != snapshot.selected.as_ref());
        snapshot.retrying = self.retry_interval.is_some() && snapshot.selected.is_some();
        snapshot.detail_text = "USB 已断开，等待原设备重新连接".into();
        true
    }

    fn scan(&mut self) -> Result<(), String> {
        self.snapshot.scanning = true;
        let devices = enumerate_candidates();
        self.snapshot.scanning = false;
        match devices {
            Ok(devices) => {
                self.snapshot.devices = device_entries(&devices);
                if self.snapshot.devices.is_empty() {
                    self.snapshot.detail_text = "没有发现 Halo HID 接口".to_string();
                }
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn connect(
        &mut self,
        devices: &[DeviceInfo],
        resolution: DeviceSelection,
    ) -> Result<(), String> {
        self.snapshot.devices = device_entries(devices);
        let Some(index) = resolution.index() else {
            let message = if devices.is_empty() {
                "没有发现 Halo HID 接口，请检查 USB 数据线与电源".to_string()
            } else {
                resolution
                    .failure_message()
                    .unwrap_or_else(|| "没有找到所选音响，请重新扫描".to_string())
            };
            self.manager.fail_no_candidates();
            // 卡片第二行写「为什么没连上」，而不是笼统的「等待连接」。
            self.snapshot.detail_text = message.clone();
            return Err(message);
        };
        let device = &devices[index];

        self.manager.begin_connect().ok_or("设备正在连接中")?;
        let mut backend = halo_win::hid::create_backend();
        if let Err(err) = backend.open(device) {
            let message = format!("打开设备失败：{err}");
            self.snapshot.detail_text = self.manager.fail_open(&message).detail;
            return Err(message);
        }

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
            move |timeout: u32| {
                let mut guard = reader.lock();
                // 必须按请求里的单包超时读：drain_for 用 50 ms 切片，硬编码
                // 1200 ms 会让排空一直卡到读超时，文字一次更新多等 0.5 s。
                guard
                    .read_report(timeout.max(1))
                    .map_err(|err| HaloError::transport(err.to_string()))
            },
            Arc::new(AtomicBool::new(false)),
        );

        self.attach(device, io)?;
        // 首屏捕获失败不致命；但状态读取三项全失败说明连接是死的，
        // 必须拆掉并由调用方安排重试，不能留下「已连接」的假象。
        if let Some(state) = self.manager.capture_initial_screen_state() {
            if let Some(group) = state.settings.first() {
                self.remember_screen_rgb([group[1], group[2], group[3]]);
            }
        }
        if let Err(err) = self.refresh() {
            let selected = self.snapshot.selected.clone();
            self.disconnect();
            self.snapshot.selected = selected;
            let message = format!("连接后状态读取失败：{err}");
            self.snapshot.detail_text = message.clone();
            return Err(message);
        }
        if self.sync_clock {
            self.sync_device_clock();
        }
        Ok(())
    }

    fn sync_device_clock(&mut self) {
        match self.manager.sync_clock(system_clock) {
            Ok(Some(format)) => {
                self.snapshot.clock_status = "音响已确认校时".into();
                log::info!("音响已确认校时，格式 {format:?}");
            }
            Ok(None) => self.snapshot.clock_status = "未检测到校时支持".into(),
            Err(error) => {
                self.snapshot.clock_status = "校时未确认，可重试".into();
                log::warn!("音响校时未确认，保留当前连接：{error}");
            }
        }
    }

    fn attach(&mut self, device: &DeviceInfo, io: IoHandle) -> Result<(), String> {
        let label = device.display_label();
        if self
            .manager
            .finish_connect(
                device.selection_id.clone(),
                label.clone(),
                device.product_id,
                io,
            )
            .is_none()
        {
            let message = "连接过程已被新的设备状态取消";
            self.snapshot.detail_text = self.manager.fail_open(message).detail;
            return Err(message.into());
        }
        self.slot.mark_layout_dirty();
        self.screen_rgb = DEFAULT_SCREEN_RGB;
        if std::mem::take(&mut self.wake_on_connect) {
            let _ = self.set_system_display(true);
        }
        self.active_path = Some(device.path.clone());
        self.snapshot.retrying = false;
        self.snapshot.connection_epoch = self.snapshot.connection_epoch.wrapping_add(1);
        self.snapshot.connected = true;
        self.snapshot.selected = Some(device.selection_id.clone());
        self.snapshot.product_id = Some(device.product_id);
        self.snapshot.status_text = "已连接".to_string();
        self.snapshot.detail_text = format!("已连接 {label}");
        self.snapshot.last_error = None;

        Ok(())
    }

    fn check_target(&self, epoch: u64) -> Result<(), String> {
        if !self.snapshot.connected || self.snapshot.connection_epoch != epoch {
            return Err("音响连接已变化，已取消上一次操作".into());
        }
        Ok(())
    }

    fn check_scene_target(&self, epoch: u64) -> Result<(), String> {
        self.check_target(epoch)?;
        if self.sync_enabled {
            return Err("连接或歌词同步状态已变化，请重新确认场景".into());
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<(), String> {
        if !self.manager.is_connected() {
            return Err("设备尚未连接".to_string());
        }
        // 三项独立读：部分成功就更新成功的那几项，全失败才报错 ——
        // 那是连接已死的证据，不能报 Ok 留着旧快照装活着。
        let mut successes = 0;
        let mut last_err = String::new();
        match self.manager.query_firmware_version() {
            Ok(firmware) => {
                self.snapshot.firmware = Some(firmware);
                successes += 1;
            }
            Err(err) => last_err = err.to_string(),
        }
        match self.manager.query_audio_state() {
            Ok(audio) => {
                self.apply_audio(audio.volume, audio.sound_mode);
                successes += 1;
            }
            Err(err) => last_err = err.to_string(),
        }
        match self.manager.query_lighting_state() {
            Ok(state) => {
                self.snapshot.lighting = Some(state);
                successes += 1;
            }
            Err(err) => last_err = err.to_string(),
        }
        if successes == 0 {
            Err(last_err)
        } else {
            Ok(())
        }
    }

    fn apply_audio(&mut self, volume: u8, mode: SoundMode) {
        self.snapshot.volume = Some(volume);
        self.snapshot.sound_mode = Some(mode);
    }

    fn disconnect(&mut self) {
        self.test_dark = false;
        self.manager.disconnect();
        self.maintenance = never();
        self.active_path = None;
        self.snapshot.retrying = false;
        self.snapshot.last_error = None;
        self.snapshot.product_id = None;
        self.pager.reset();
        self.snapshot.connected = false;
        self.snapshot.status_text = "未连接".to_string();
        self.snapshot.detail_text = "等待连接".to_string();
        self.snapshot.firmware = None;
        self.snapshot.volume = None;
        self.snapshot.sound_mode = None;
        self.snapshot.clock_status.clear();
        self.snapshot.lighting = None;
        self.snapshot.lyric_text = None;
        self.snapshot.last_scene = None;
    }
}

/// 在能力查询完成后再取时间，避免把连接和首屏读取耗时带入音响时钟。
fn system_clock() -> ClockSample {
    use std::time::SystemTime;
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    ClockSample {
        unix_seconds: elapsed.as_secs() + u64::from(elapsed.subsec_millis() >= 500),
        year: now.wYear,
        month: now.wMonth as u8,
        day: now.wDay as u8,
        hour: now.wHour as u8,
        minute: now.wMinute as u8,
        second: now.wSecond as u8,
    }
}

fn enumerate_candidates() -> Result<Vec<DeviceInfo>, String> {
    Ok(halo_win::enumerate::enumerate_halo_devices())
}

/// 枚举结果 → 概览页下拉框的条目（扫描与连接共用同一份映射）。
fn device_entries(devices: &[DeviceInfo]) -> Vec<DeviceEntry> {
    devices
        .iter()
        .map(|device| DeviceEntry {
            selection_id: device.selection_id.clone(),
            label: device.display_label(),
            product_id: device.product_id,
        })
        .collect()
}

/// 歌词行该走哪条文本通道：只有「上下切换」用歌词 lane，其余布局走原生自定义文字。
///
/// 与 halo-device 的 route() 同一条规则。之前不分流，静态布局的歌词每行都会被
/// UnsupportedTextLayout 拒绝（既不上屏又刷日志）。
fn lyric_channel(layout: TextLayout) -> TextChannel {
    route(layout).unwrap_or(TextChannel::Native)
}

/// 成功下发后写进快照的那一行：分类 / 场景 / 字节数。
fn scene_applied_text(category: u8, scene: u8, bytes: usize) -> String {
    format!("分类 {category:02} · 场景 {scene:02} · {bytes} 字节")
}

/// 把领域错误翻成卡片上能读的一行中文。
fn show(error: HaloError) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一台候选：路径不同 = 同型号的不同物理口。
    fn device_of_model(product_id: u16, serial: Option<&str>, path: &str) -> DeviceInfo {
        let selection_id =
            halo_core::device_identity::selection_id(0x2D99, product_id, serial, path);
        DeviceInfo {
            path: path.to_string(),
            vendor_id: 0x2D99,
            product_id,
            serial_number: serial.map(str::to_string),
            product_string: Some("EDIFIER Halo".to_string()),
            usage_page: 0xFF14,
            usage: 0x0001,
            interface_number: 4,
            input_report_length: 64,
            output_report_length: 64,
            feature_report_length: 0,
            selection_id,
        }
    }

    fn device(serial: Option<&str>, path: &str) -> DeviceInfo {
        device_of_model(0xA160, serial, path)
    }

    fn attach_fake(pool: &mut DevicePool, device: &DeviceInfo) {
        pool.manager.begin_connect().unwrap();
        let io = IoHandle::spawn(|r| Ok(r.len()), |_| Ok(Vec::new()), Default::default());
        pool.attach(device, io).unwrap();
    }

    #[test]
    fn boot_wakes_once_and_shutdown_ends_with_black_screen() {
        use halo_core::protocol::commands::{
            build_lighting_switch_report, build_pixel_color_report, build_preset_report,
        };
        let mut pool = DevicePool::new(Default::default());
        pool.wake_on_connect = true;
        let (tx, rx) = unbounded();
        let io = IoHandle::spawn(
            move |report| {
                tx.send(report.to_vec()).unwrap();
                Ok(report.len())
            },
            |_| Ok(Vec::new()),
            Default::default(),
        );
        pool.manager.begin_connect().unwrap();
        pool.attach(&device(None, "speaker"), io).unwrap();
        assert!(!pool.wake_on_connect);
        assert_eq!(
            rx.try_recv().unwrap(),
            build_lighting_switch_report(true, 32).unwrap()
        );
        let clock = build_preset_report(UiPreset::Clock, 0).unwrap();
        assert_eq!(rx.try_recv().unwrap(), clock);
        assert_eq!(
            rx.try_recv().unwrap(),
            build_pixel_color_report(240, 180, 200).unwrap()
        );

        let epoch = pool.snapshot.connection_epoch;
        pool.handle(DeviceCommand::SetPixelColor(42, 80, 150, epoch))
            .unwrap();
        let color = build_pixel_color_report(42, 80, 150).unwrap();
        assert_eq!(rx.try_recv().unwrap(), color);
        for wake in [
            DeviceCommand::TestSystemDisplay(true, epoch),
            DeviceCommand::SetLightingEnabled(true, epoch),
        ] {
            pool.handle(DeviceCommand::TestSystemDisplay(false, epoch))
                .unwrap();
            assert_eq!(
                rx.try_iter().last().unwrap(),
                build_pixel_color_report(0, 0, 0).unwrap()
            );
            pool.handle(wake).unwrap();
            assert!(!pool.test_dark);
            assert_eq!(
                rx.try_recv().unwrap(),
                build_lighting_switch_report(true, 32).unwrap()
            );
            assert_eq!(rx.try_recv().unwrap(), clock);
            assert_eq!(rx.try_recv().unwrap(), color);
        }
        let (done, ack) = unbounded();
        assert!(!execute_command(
            &mut pool,
            &LatestSnapshot::default(),
            DeviceCommand::SystemShutdown(done),
        ));
        ack.try_recv().unwrap();
        pool.disconnect();
        let frames: Vec<_> = rx.try_iter().collect();
        assert_eq!(frames[0], build_lighting_switch_report(false, 32).unwrap());
        assert_eq!(
            frames.last().unwrap().as_slice(),
            build_pixel_color_report(0, 0, 0).unwrap()
        );
    }

    #[test]
    fn delayed_pause_cannot_clear_resumed_lyrics() {
        let mut pool = DevicePool::new(Default::default());
        attach_fake(&mut pool, &device(None, "speaker"));
        let layout = TextLayout::Center;
        pool.slot.submit(halo_device::lyric_slot::LyricCommand {
            key: halo_core::lyrics::LineKey {
                track_key: "track".into(),
                text: "resumed".into(),
                line_index: 1,
                layout,
            },
            text: "resumed".into(),
            layout,
            duration_ms: None,
            color: TextColor::White,
        });
        assert!(pool.send_due_lyric(true));
        pool.handle(DeviceCommand::LeaveLyricModeIfIdle).unwrap();
        assert_eq!(pool.snapshot.lyric_text.as_deref(), Some("resumed"));
        assert!(!pool.send_due_lyric(true));

        let epoch = pool.snapshot.connection_epoch;
        assert!(pool
            .handle(DeviceCommand::TestSystemDisplay(false, epoch - 1))
            .is_err());
        assert!(!pool.test_dark);
        pool.handle(DeviceCommand::TestSystemDisplay(false, epoch))
            .unwrap();
        pool.slot.mark_layout_dirty();
        assert!(!pool.send_due_lyric(true));
        assert!(pool.snapshot.lyric_text.is_none());
        pool.handle(DeviceCommand::TestSystemDisplay(true, epoch))
            .unwrap();
        assert!(pool.send_due_lyric(true));
        assert!(pool.sync_enabled);

        pool.handle(DeviceCommand::SetSyncEnabled(false)).unwrap();
        assert!(pool.snapshot.lyric_text.is_none());
        pool.handle(DeviceCommand::SetSyncEnabled(true)).unwrap();
        assert!(pool.send_due_lyric(true));
        pool.handle(DeviceCommand::LeaveLyricMode).unwrap();
        assert!(pool.snapshot.lyric_text.is_none());
    }

    #[test]
    fn automatic_restore_respects_manual_display() {
        let mut pool = DevicePool::new(Default::default());
        pool.handle(DeviceCommand::SetSyncEnabled(false)).unwrap();
        pool.snapshot.lyric_text = Some("manual".into());
        pool.handle(DeviceCommand::LeaveLyricModeIfIdle).unwrap();
        assert_eq!(pool.snapshot.lyric_text.as_deref(), Some("manual"));
    }

    #[test]
    fn scene_cannot_cross_a_reconnect_or_lyrics_restart() {
        let mut pool = DevicePool::new(Default::default());
        pool.snapshot.connected = true;
        pool.snapshot.connection_epoch = 2;
        pool.sync_enabled = false;
        assert!(pool.check_scene_target(2).is_ok());
        assert!(pool.check_scene_target(1).is_err());
        pool.sync_enabled = true;
        assert!(pool.check_scene_target(2).is_err());
        pool.snapshot.connected = false;
        pool.sync_enabled = false;
        assert!(pool.check_scene_target(2).is_err());
    }

    #[test]
    fn screen_failure_is_not_reported_as_success() {
        let mut pool = DevicePool::new(Default::default());
        execute_command(
            &mut pool,
            &LatestSnapshot::default(),
            DeviceCommand::ApplyScene {
                category: 1,
                scene: 2,
                epoch: 0,
                payload: vec![0],
            },
        );
        assert!(pool.snapshot.screen_result.unwrap().1.contains("失败"));
        assert!(pool.snapshot.last_scene.is_none());
    }

    #[test]
    fn latest_snapshot_includes_command_failure_after_ui_stall() {
        let mut pool = DevicePool::new(Default::default());
        let mut client = DeviceClient {
            tx: unbounded().0,
            latest: Default::default(),
            snapshot: DeviceSnapshot::disconnected(),
            join: None,
            lyric_slot: pool.slot.clone(),
        };
        pool.publish(&client.latest);
        execute_command(&mut pool, &client.latest, DeviceCommand::RefreshState);
        assert!(client.poll());
        assert_eq!(client.snapshot().revision, 1);
        assert_eq!(
            client.snapshot().last_error.as_deref(),
            Some("设备尚未连接")
        );
        assert!(!client.poll());
    }

    #[test]
    fn unplug_and_replug_restore_only_the_original_device() {
        let mut pool = DevicePool::new(Default::default());
        pool.handle(DeviceCommand::SetReconnectInterval(3.0))
            .unwrap();
        let original = device(Some("speaker-A"), "first");
        attach_fake(&mut pool, &original);
        pool.snapshot.volume = Some(7);
        assert!(!pool.handle_presence(None));
        assert!(!pool.handle_presence(Some(true)));
        assert!(pool.manager.is_connected());
        assert!(pool.handle_presence(Some(false)));
        assert!(pool.snapshot.retrying);
        assert!(!pool.manager.is_connected());
        assert_eq!(pool.snapshot.volume, None);
        let id = pool.snapshot.selected.clone().unwrap();
        let other = device(Some("speaker-B"), "second");
        assert_eq!(retry_selection(&id, &[other.clone()]).index(), None);
        let moved = device(Some("speaker-A"), "another-port");
        assert_eq!(
            retry_selection(&id, &[other, moved.clone()]).index(),
            Some(1)
        );
        assert_eq!(
            retry_selection(&id, &[original, moved.clone()]).index(),
            None
        );
        attach_fake(&mut pool, &moved);
        assert!(pool.snapshot.connected);
        assert!(!pool.snapshot.retrying);
        assert_eq!(pool.active_path.as_deref(), Some("another-port"));
    }

    #[test]
    fn manual_disconnect_cancels_the_retry_timer() {
        let mut pool = DevicePool::new(Default::default());
        pool.handle(DeviceCommand::SetReconnectInterval(2.0))
            .unwrap();
        attach_fake(&mut pool, &device(None, "port"));
        assert!(pool.handle_presence(Some(false)));
        pool.handle(DeviceCommand::SetReconnectInterval(4.0))
            .unwrap();
        assert_eq!(pool.retry_interval, Some(Duration::from_secs(4)));
        pool.handle(DeviceCommand::Disconnect).unwrap();
        assert!(!pool.snapshot.retrying);
        assert!(!pool.check_connection());
        assert!(pool.maintenance.same_channel(&never()));
        assert!(!pool.handle_presence(Some(false)));
    }

    /// B1 现场：settings 里还是早期枚举写下的 serial id，当前枚举只剩 path。
    const LEGACY_SERIAL_ID: &str = "2D99:A160:serial:415035453737350A";

    #[test]
    fn vid_pid_prefix_needs_two_components() {
        assert_eq!(vid_pid_prefix("2D99:A160:serial:4150"), Some("2D99:A160"));
        assert_eq!(vid_pid_prefix("2D99:A160"), Some("2D99:A160"));
        assert_eq!(vid_pid_prefix("garbage"), None);
        assert_eq!(vid_pid_prefix("2D99::x"), None);
    }

    #[test]
    fn resolve_prefers_exact_match() {
        // 注意：有序列号时 selection_id 不含 path，两台同序列号会得到同一个 id ——
        // 所以这里用两个不同序列号，才谈得上「精确命中第 2 台」。
        let candidates = vec![
            device(Some("37350A"), "hid#port_a"),
            device(Some("37350B"), "hid#port_b"),
        ];
        let stored = candidates[1].selection_id.clone();
        assert_eq!(
            resolve_selection(&stored, &candidates),
            DeviceSelection::Exact(1)
        );
    }

    #[test]
    fn resolve_falls_back_to_unique_prefix() {
        // 序列号读不到时 id 从 serial: 退化成 path:（B1 的直接原因）。
        let candidates = vec![device(None, "hid#vid_2d99&pid_a160&mi_04")];
        assert_eq!(
            resolve_selection(LEGACY_SERIAL_ID, &candidates),
            DeviceSelection::UniquePrefix(0)
        );
    }

    #[test]
    fn resolve_refuses_to_connect_two_same_model_devices() {
        let candidates = vec![device(None, "hid#port_a"), device(None, "hid#port_b")];
        let resolution = resolve_selection(LEGACY_SERIAL_ID, &candidates);
        assert_eq!(
            resolution,
            DeviceSelection::Ambiguous {
                prefix: "2D99:A160".to_string(),
                count: 2
            }
        );
        assert_eq!(resolution.index(), None);
        assert!(resolution
            .failure_message()
            .unwrap()
            .contains("请在概览页选择"));
    }

    #[test]
    fn resolve_picks_the_only_serial_hit() {
        // 同型号两台：只有第一台的序列号能对上旧 id 里的十六进制序列号。
        let candidates = vec![
            device(Some("AP5E775"), "hid#port_a"),
            device(Some("ZZ0001"), "hid#port_b"),
        ];
        assert_eq!(
            resolve_selection(LEGACY_SERIAL_ID, &candidates),
            DeviceSelection::SerialHit(0)
        );
    }

    #[test]
    fn resolve_matches_percent_encoded_serial() {
        // hidapi 的序列号有时带着结尾换行，早期版本会把它一起 percent 编码 ——
        // 于是持久化 id 与本次枚举的 id 不完全相等，只能靠解码后的串对上。
        let stored = "2D99:A160:serial:AP%205E775%0A";
        let candidates = vec![
            device(Some("AP 5E775"), "hid#port_a"),
            device(Some("ZZ0001"), "hid#port_b"),
        ];
        assert_eq!(
            resolve_selection(stored, &candidates),
            DeviceSelection::SerialHit(0)
        );
    }

    #[test]
    fn resolve_refuses_when_two_candidates_share_the_serial() {
        let candidates = vec![
            device(Some("AP5E775"), "hid#port_a"),
            device(Some("AP5E775"), "hid#port_b"),
        ];
        let resolution = resolve_selection(LEGACY_SERIAL_ID, &candidates);
        assert!(matches!(
            resolution,
            DeviceSelection::Ambiguous { count: 2, .. }
        ));
        assert_eq!(resolution.index(), None);
    }

    #[test]
    fn resolve_reports_not_found() {
        assert_eq!(
            resolve_selection(LEGACY_SERIAL_ID, &[]),
            DeviceSelection::NotFound {
                prefix: Some("2D99:A160".to_string())
            }
        );
        // 别的型号插着、用户上次那台不在：同样不能乱连。
        let candidates = vec![device_of_model(0xA161, None, "hid#other")];
        assert_eq!(
            resolve_selection(LEGACY_SERIAL_ID, &candidates),
            DeviceSelection::NotFound {
                prefix: Some("2D99:A160".to_string())
            }
        );
    }

    #[test]
    fn resolved_id_is_stable_after_writeback() {
        let candidates = vec![device(None, "hid#port_a")];
        let resolved = match resolve_selection(LEGACY_SERIAL_ID, &candidates) {
            DeviceSelection::UniquePrefix(index) => candidates[index].selection_id.clone(),
            other => panic!("期望前缀回退，实际 {other:?}"),
        };
        // 回写后的 id 必须精确命中 —— 否则每次启动都会再走一次回退链。
        assert_eq!(
            resolve_selection(&resolved, &candidates),
            DeviceSelection::Exact(0)
        );
    }

    #[test]
    fn serial_hints_accept_hex_and_plain_tails() {
        assert_eq!(
            serial_hints(LEGACY_SERIAL_ID),
            vec!["415035453737350A".to_string(), "AP5E775".to_string()]
        );
        assert!(serial_hints("2D99:A160:path:6162").is_empty());
    }

    #[test]
    fn only_vertical_switch_uses_the_lyric_lane() {
        assert_eq!(
            lyric_channel(TextLayout::VerticalSwitch),
            TextChannel::LyricLane
        );
        for layout in [
            TextLayout::Left,
            TextLayout::Center,
            TextLayout::Right,
            TextLayout::Stretch,
            TextLayout::ScrollLeftToRight,
            TextLayout::ScrollRightToLeft,
        ] {
            assert_eq!(lyric_channel(layout), TextChannel::Native, "{layout:?}");
        }
    }

    #[test]
    fn a_single_page_line_does_not_schedule_a_flip() {
        let mut pager = LyricPager::default();
        pager.start(
            vec!["短句".to_string()],
            TextLayout::Center,
            TextColor::White,
            Some(2_000),
        );
        assert!(pager.next_at.is_none(), "一页不需要翻页定时");
        assert!(pager.next_page().is_none());
    }

    #[test]
    fn a_multi_page_line_schedules_the_first_flip() {
        let mut pager = LyricPager::default();
        pager.start(
            split_pages(&"一二三四五六七八九十".repeat(4)),
            TextLayout::Center,
            TextColor::White,
            Some(4_800),
        );
        assert_eq!(pager.pages.len(), 3, "40 个全角字应切成 16/16/8 三页");
        assert_eq!(pager.dwell, Duration::from_millis(1_600), "4.8 s ÷ 3 页");
        assert!(pager.next_at.is_some());
        assert!(pager.next_page().is_none(), "还没到点，不能立刻翻页");
    }

    #[test]
    fn the_last_page_stays_put_instead_of_looping() {
        let mut pager = LyricPager::default();
        pager.start(
            vec!["第一页".to_string(), "第二页".to_string()],
            TextLayout::Center,
            TextColor::White,
            None,
        );
        // 把下一拍拨到过去，模拟到点。
        pager.next_at = Some(Instant::now() - Duration::from_millis(1));
        assert_eq!(pager.next_page().as_deref(), Some("第二页"));
        assert_eq!(pager.index, 1);

        pager.next_at = Some(Instant::now() - Duration::from_millis(1));
        assert!(pager.next_page().is_none(), "最后一页停住，不再回卷");
        assert!(pager.next_at.is_none(), "停住后不再排下一拍");
        assert_eq!(pager.index, 1);
    }

    #[test]
    fn page_dwell_follows_the_line_duration() {
        assert_eq!(page_dwell(Some(6_000), 3), Duration::from_millis(2_000));
        assert_eq!(page_dwell(Some(3_000), 3), MIN_PAGE_DWELL, "太短的行有下限");
        assert_eq!(
            page_dwell(Some(40_000), 2),
            MAX_PAGE_DWELL,
            "尾奏再长也别等半分钟"
        );
        assert_eq!(page_dwell(None, 2), LYRIC_PAGE_DWELL, "时间轴未知用兜底");
        assert_eq!(page_dwell(Some(0), 2), LYRIC_PAGE_DWELL, "0 当未知");
    }

    #[test]
    fn resetting_the_pager_drops_the_previous_line() {
        let mut pager = LyricPager::default();
        pager.start(
            vec!["a".to_string(), "b".to_string()],
            TextLayout::Center,
            TextColor::White,
            None,
        );
        pager.reset();
        assert!(pager.pages.is_empty());
        assert!(pager.next_at.is_none());
        assert!(pager.layout.is_none());
    }

    #[test]
    fn volume_coalescing_preserves_new_connection_commands() {
        let (tx, rx) = unbounded();
        tx.send(DeviceCommand::SetVolume(2, 1)).unwrap();
        tx.send(DeviceCommand::SetVolume(14, 2)).unwrap();
        let mut pending = VecDeque::new();
        assert_eq!(coalesce_volume(4, 1, &rx, &mut pending), 2);
        assert!(matches!(
            pending.pop_front(),
            Some(DeviceCommand::SetVolume(14, 2))
        ));
    }

    #[test]
    fn stale_writes_stop_before_device_io() {
        let mut pool = DevicePool::new(Default::default());
        pool.snapshot.connected = true;
        pool.snapshot.connection_epoch = 2;
        for command in [
            DeviceCommand::SetVolume(16, 1),
            DeviceCommand::SyncClock(1),
            DeviceCommand::SetLightingEnabled(true, 1),
            DeviceCommand::ResetLighting(1, 1),
            DeviceCommand::SetPixelColor(0, 0, 0, 1),
            DeviceCommand::SendCustomText {
                epoch: 1,
                text: "旧文字".into(),
                layout: TextLayout::Center,
                color: TextColor::White,
            },
        ] {
            assert!(pool.handle(command).unwrap_err().contains("连接已变化"));
        }
        assert_eq!(pool.snapshot.volume, None);
        assert!(pool.snapshot.clock_status.is_empty());
    }

    #[test]
    fn coalesce_volume_keeps_only_the_last_value() {
        let (tx, rx) = unbounded();
        for level in [4, 5, 6, 16] {
            tx.send(DeviceCommand::SetVolume(level, 1)).unwrap();
        }
        let mut pending = VecDeque::new();
        assert_eq!(coalesce_volume(4, 1, &rx, &mut pending), 16);
        assert!(pending.is_empty());
        assert!(rx.try_recv().is_err(), "连续音量都应被收敛掉");
    }

    #[test]
    fn coalesce_volume_stops_at_first_non_volume_command() {
        let (tx, rx) = unbounded();
        tx.send(DeviceCommand::SetVolume(8, 1)).unwrap();
        tx.send(DeviceCommand::SetVolume(2, 1)).unwrap();
        tx.send(DeviceCommand::RefreshState).unwrap();
        tx.send(DeviceCommand::SetVolume(9, 1)).unwrap();

        let mut pending = VecDeque::new();
        assert_eq!(coalesce_volume(8, 1, &rx, &mut pending), 2);
        assert!(matches!(
            pending.pop_front(),
            Some(DeviceCommand::RefreshState)
        ));
        assert!(pending.is_empty());
        assert!(matches!(rx.try_recv(), Ok(DeviceCommand::SetVolume(9, 1))));
    }

    #[test]
    fn scene_applied_text_keeps_category_scene_and_bytes() {
        // 快照里那一行就是「刚刚写进去的是什么」，分类/场景补零到两位、字节数原样。
        assert_eq!(
            scene_applied_text(6, 57, 1024),
            "分类 06 · 场景 57 · 1024 字节"
        );
        assert_eq!(scene_applied_text(0, 0, 1), "分类 00 · 场景 00 · 1 字节");
    }
}
