//! 控制器：设置、日志环、当前页，以及通往设备/播放器两条工作线程的唯一句柄。
//!
//! GUI 线程**永远不直接持有** `DeviceManager` 或播放器适配器：所有命令都投递给
//! 各自的单工作线程，这里只保存它们回传的最新快照（计划 §3.2 / 风险 R4）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use halo_core::config::{AppSettings, SettingsStore};
use halo_core::protocol::constants::{SoundMode, TextColor, TextLayout, UiPreset};
use halo_services::logging::{LogRing, RollingFile};

use crate::device_worker::{DeviceClient, DeviceCommand, DeviceSnapshot};
use crate::player_worker::{PlayerClient, PlayerConfig, PlayerView};
use crate::Page;

/// 页面里的编辑态缓冲。
///
/// 放在 controller 而不是 egui 的临时状态里：一是跨帧稳定，二是这些值将来要写进
/// settings.json（灯效/亮度/文字布局都属于用户偏好），集中一处更好迁移。
pub struct UiDraft {
    pub custom_text: String,
    pub text_layout: TextLayout,
    pub text_color: TextColor,
    pub lighting_effect: u8,
    pub brightness_index: u8,
    pub lighting_speed: u8,
    pub lighting_red: u8,
    pub lighting_green: u8,
    pub lighting_blue: u8,
    pub lighting_enabled: bool,
}

impl Default for UiDraft {
    fn default() -> Self {
        Self {
            custom_text: String::new(),
            text_layout: TextLayout::ScrollLeftToRight,
            text_color: TextColor::White,
            lighting_effect: 1,
            brightness_index: 5,
            lighting_speed: 5,
            lighting_red: 0x26,
            lighting_green: 0xE7,
            lighting_blue: 0xE1,
            lighting_enabled: true,
        }
    }
}

/// GUI 侧控制器。
pub struct HaloController {
    settings: AppSettings,
    store: SettingsStore,
    ring: Arc<LogRing>,
    page: Page,
    status: String,
    device: DeviceClient,
    player: PlayerClient,
    draft: UiDraft,
    /// 落盘日志：和 main 启动时写同一个 `logs/halo.log`（append 同时进 UI 环）。
    log_file: RollingFile,
    /// F08：手选 LRC 的路径。只服务界面显示 —— 原版也不持久化它，重启后回到
    /// 目录自动匹配（见 docs/steps/F08-manual-lrc.md §3）。
    manual_lrc_path: Option<PathBuf>,
    /// F08：上一次手选失败的整句文案，歌词页用 `widgets::inline_error` 显示。
    manual_lrc_error: Option<String>,
    /// 已经处理过的那次连接（selection_id）。连接成功后的收尾（写日志 + 回写设置）
    /// 只在它变化时做一次，而不是每帧都写盘；断开时清空，重连同一台还能再记一条。
    last_connection: Option<String>,
    /// 上一次已经落盘的设备错误，避免同一条错误每帧重复写日志。
    last_error_seen: Option<String>,
    /// 退出收尾只做一次：托盘退出与 eframe on_exit 可能先后各触发一遍。
    shutdown_done: bool,
}

impl HaloController {
    pub fn new(
        settings: AppSettings,
        store: SettingsStore,
        ring: Arc<LogRing>,
        page: Option<Page>,
    ) -> Self {
        let device = DeviceClient::spawn();
        device.set_sync_enabled(settings.lyrics.sync_enabled);
        // 重连间隔先传进工作线程再 autoconnect：命令通道保序，
        // 第一次 Connect 失败排重试时用的就是设置里的间隔。
        device.set_reconnect_interval(settings.device.reconnect_seconds);
        let player = PlayerClient::spawn(
            player_config(&settings),
            device.lyric_slot(),
            device.sender(),
        );
        let log_file = RollingFile::new(log_file_path(&store), ring.clone());
        let mut controller = Self {
            settings,
            store,
            ring,
            page: page.unwrap_or(Page::Overview),
            status: "等待连接".to_string(),
            device,
            player,
            draft: UiDraft::default(),
            log_file,
            manual_lrc_path: None,
            manual_lrc_error: None,
            last_connection: None,
            last_error_seen: None,
            shutdown_done: false,
        };
        controller.autoconnect();
        controller
    }

    /// 启动时按设置自动连接上次那台音响（原版 device.auto_connect 语义）。
    fn autoconnect(&mut self) {
        if !self.settings.device.auto_connect {
            return;
        }
        let remembered = self.settings.device.selection_id.clone();
        if remembered.is_empty() {
            self.device.send(DeviceCommand::Scan);
            return;
        }
        // 记下请求的是哪个 id：万一回退也失败，日志里能一眼看出是它过期了。
        self.log_line(&format!("[info] 自动连接：selection_id={remembered}"));
        self.device.send(DeviceCommand::Connect(remembered));
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut AppSettings {
        &mut self.settings
    }

    pub fn store(&self) -> &SettingsStore {
        &self.store
    }

    /// 数据目录（settings.json 所在目录）：TempoHub 导入缓存放在它下面。
    pub fn data_dir(&self) -> Option<&Path> {
        self.store.path().parent()
    }

    pub fn ring(&self) -> &Arc<LogRing> {
        &self.ring
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// 页面编辑态缓冲（只读）。
    pub fn draft(&self) -> &UiDraft {
        &self.draft
    }

    /// 页面编辑态缓冲（可变）。
    pub fn draft_mut(&mut self) -> &mut UiDraft {
        &mut self.draft
    }

    /// 设备快照（每帧由 `poll_device` 刷新）。
    pub fn device(&self) -> &DeviceSnapshot {
        self.device.snapshot()
    }

    /// 播放器快照（每帧由 `poll_player` 刷新）。
    pub fn player(&self) -> &PlayerView {
        self.player.view()
    }

    /// 播放器快照落地的时刻：进度条在两次采样之间靠它外推。
    pub fn player_view_at(&self) -> std::time::Instant {
        self.player.view_at()
    }

    /// 每帧调用一次：取回设备线程的事件。返回 true 表示快照变了、需要重画。
    pub fn poll_device(&mut self) -> bool {
        let changed = self.device.poll();
        // 连接成功后的收尾挂在每帧路径上：快照每帧都在变，但收尾只在
        // 「连接身份变化」时做一次 —— 不会每帧写设置、写日志。
        self.settle_connection();
        changed
    }

    /// 每帧调用一次：取回播放器线程的快照。
    pub fn poll_player(&mut self) -> bool {
        self.player.poll()
    }

    // -----------------------------------------------------------------
    // 播放器侧语义化入口
    // -----------------------------------------------------------------

    /// 换播放器来源（设置页 / 歌词页下拉框）。
    pub fn select_player(&mut self, key: &str) {
        if self.settings.lyrics.source == key {
            return;
        }
        self.settings.lyrics.source = key.to_string();
        self.player.select(key);
        self.save_settings();
        self.set_status(format!(
            "歌词来源：{}",
            crate::player_worker::player_label(key)
        ));
    }

    pub fn player_play_pause(&mut self) {
        self.player.play_pause();
    }

    pub fn player_next(&mut self) {
        self.player.next();
    }

    pub fn player_previous(&mut self) {
        self.player.previous();
    }

    pub fn player_seek(&mut self, position_ms: u64) {
        self.player.seek(position_ms);
    }

    /// 歌词延迟滑杆（clamp ±10 s 后同时写设置与流水线）。
    pub fn set_lyric_offset(&mut self, offset_ms: i64) {
        let clamped = offset_ms.clamp(-10_000, 10_000);
        self.settings.lyrics.offset_ms = clamped;
        self.player.set_offset(clamped);
    }

    /// 「同步控制」勾选框。
    pub fn set_sync_enabled(&mut self, enabled: bool) {
        self.settings.lyrics.sync_enabled = enabled;
        self.device.set_sync_enabled(enabled);
        self.save_settings();
    }

    /// 文字布局（同时影响原生文字与歌词 lane 的分流）。
    pub fn set_text_layout(&mut self, layout: TextLayout) {
        self.settings.device.text_layout = layout.as_str().to_string();
        self.player.set_layout(layout);
    }

    /// 文字颜色。设备固件不认文字颜色（2026-11-17 真机实测，原版也从未把
    /// 这个入口接到界面上），界面已撤掉控件；通道保留，等固件支持再打开。
    #[allow(dead_code)]
    pub fn set_text_color(&mut self, color: TextColor) {
        self.settings.device.text_color = color_name(color).to_string();
        self.player.set_color(color);
    }

    /// 歌词目录变了：让播放器线程换一份匹配器。
    ///
    /// 本轮设置页仍是静态控件，接线保留给设置页里程碑（已在歌词页复用同一份
    /// `PlayerCommand::SetDirectories` 通道测试过）。
    #[allow(dead_code)]
    pub fn apply_lyric_directories(&mut self) {
        let directories: Vec<PathBuf> = self
            .settings
            .lyrics
            .lrc_directories
            .iter()
            .map(PathBuf::from)
            .collect();
        self.player.set_directories(directories);
    }

    // -----------------------------------------------------------------
    // F08：手选 LRC（优先级最高：manual > 本地目录 > 播放器内嵌）
    // -----------------------------------------------------------------

    /// 当前手选的歌词文件；`None` 表示自动匹配。
    pub fn manual_lrc_path(&self) -> Option<&Path> {
        self.manual_lrc_path.as_deref()
    }

    /// 上一次手选失败的整句文案（歌词页 inline_error 用）；成功后自动清空。
    pub fn manual_lrc_error(&self) -> Option<&str> {
        self.manual_lrc_error.as_deref()
    }

    /// 选一份本地 LRC：读文件 → 解码 → 解析 → 交给播放器线程的流水线。
    ///
    /// 成功后把父目录并入 `settings.lyrics.lrc_directories` 并落盘（原版语义：手选
    /// 过的目录也参与后续自动匹配），再刷新播放器线程的目录配置 —— 只发命令，
    /// 不重建线程，否则刚塞进流水线的 manual 文档会跟着丢。
    ///
    /// 失败只写 `manual_lrc_error` + 状态栏，**不动**上一份手选文档：用户选错一个
    /// 文件不该把正在同步的歌词打掉。
    pub fn load_manual_lrc(&mut self, path: PathBuf) -> Result<(), String> {
        let document = match crate::lrc_picker::load_document(&path) {
            Ok(document) => document,
            Err(message) => {
                self.log_line(&format!(
                    "[warn] 手选歌词失败：{}（{message}）",
                    path.display()
                ));
                self.manual_lrc_error = Some(message.clone());
                self.set_status(message.clone());
                return Err(message);
            }
        };

        self.player
            .set_manual_lrc(Some(path.clone()), Some(document));
        self.manual_lrc_path = Some(path.clone());
        self.manual_lrc_error = None;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        if let Some(parent) = parent {
            if push_manual_directory(&mut self.settings.lyrics.lrc_directories, parent) {
                self.log_line(&format!(
                    "[info] 手选歌词：目录已加入歌词目录 {}",
                    parent.display()
                ));
            }
        }
        self.apply_lyric_directories();
        self.save_settings();
        let name = crate::lrc_picker::manual_status(Some(path.as_path()));
        self.log_line(&format!("[info] 手选歌词：{}", path.display()));
        self.set_status(format!("已选择歌词文件：{name}"));
        Ok(())
    }

    /// 「恢复自动匹配」：清空 manual，下一次 tick 回落到「本地目录 > 播放器内嵌」。
    ///
    /// 不清 `settings.lyrics.lrc_directories`、不写设置文件 —— 原版同样只改内存态。
    pub fn clear_manual_lrc(&mut self) {
        self.player.set_manual_lrc(None, None);
        self.manual_lrc_path = None;
        self.manual_lrc_error = None;
        self.log_line("[info] 手选歌词：已恢复自动匹配");
        self.set_status("已恢复自动匹配（歌词目录 / 播放器内嵌）");
    }

    // -----------------------------------------------------------------
    // F12：CM_ED03 场景下发（只对 41312 开口）
    // -----------------------------------------------------------------

    /// UI 用：现在为什么不能把选中的场景写进设备；`Ok(())` = 可以下发。
    ///
    /// 判断全在纯函数 `scene_apply_blocker` 里，界面只把 Err 画成一行 muted。
    pub fn scene_apply_eligibility(&self, has_file: bool, scene: Option<u8>) -> Result<(), String> {
        let snapshot = self.device.snapshot();
        scene_apply_blocker(snapshot.connected, snapshot.product_id, has_file, scene)
    }

    /// 下发一份场景：守卫（连接 / 型号 / 保留号）→ 读文件 → 长度校验 → 投给设备线程。
    ///
    /// 这里只决定「能不能发、发什么」；真正写 HID 的是设备线程，它再调
    /// `DeviceManager::apply_scene_resource`（型号守卫 + 逐帧 CM_ED03，见
    /// crates/halo-device/tests/m3_screen_and_text.rs）。
    pub fn apply_scene(&mut self, category: u8, scene: u8, path: &Path) -> Result<(), String> {
        let snapshot = self.device.snapshot();
        // has_file 传 true：文件在不在由下面的 fs::read 用整句中文回答，不靠调用方猜。
        scene_apply_blocker(snapshot.connected, snapshot.product_id, true, Some(scene))?;
        let payload = read_scene_payload(path, scene)?;
        let bytes = payload.len();
        self.log_line(&format!(
            "[info] 场景下发：分类 {category} · 场景 {scene} · {bytes} 字节 · {}",
            path.display()
        ));
        self.device.send(DeviceCommand::ApplyScene {
            category,
            scene,
            payload,
        });
        Ok(())
    }

    // -----------------------------------------------------------------
    // 下面这些是页面直接调的语义化入口，省得每页都自己拼 DeviceCommand
    // -----------------------------------------------------------------

    pub fn scan_devices(&mut self) {
        self.device.send(DeviceCommand::Scan);
    }

    pub fn toggle_connection(&mut self) {
        if self.device.snapshot().connected {
            self.device.send(DeviceCommand::Disconnect);
        } else if let Some(selection_id) = self.device.snapshot().selected.clone() {
            self.device.send(DeviceCommand::Connect(selection_id));
        } else if let Some(entry) = self.device.snapshot().devices.first() {
            let selection_id = entry.selection_id.clone();
            self.device.send(DeviceCommand::Connect(selection_id));
        } else {
            self.device.send(DeviceCommand::Scan);
        }
    }

    pub fn connect_device(&mut self, selection_id: &str) {
        // 记住选择，下次启动直接连它（原版 selection_id 持久化接线）。
        self.settings.device.selection_id = selection_id.to_string();
        self.save_settings();
        self.device
            .send(DeviceCommand::Connect(selection_id.to_string()));
    }

    pub fn refresh_device(&mut self) {
        self.device.send(DeviceCommand::RefreshState);
    }

    /// 设置页改重连间隔时调用：写设置并热更新工作线程，不用重启。
    /// 落盘仍由设置页的 commit 路径负责（松手才写盘）。
    pub fn set_reconnect_interval(&mut self, seconds: f64) {
        self.settings.device.reconnect_seconds = seconds;
        self.device.set_reconnect_interval(seconds);
    }

    pub fn set_volume(&mut self, level: u8) {
        self.device.send(DeviceCommand::SetVolume(level));
    }

    pub fn set_sound_mode(&mut self, mode: SoundMode) {
        self.device.send(DeviceCommand::SetSoundMode(mode));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_lighting(
        &mut self,
        effect: u8,
        red: u8,
        green: u8,
        blue: u8,
        brightness_index: u8,
        speed: u8,
    ) {
        self.device.send(DeviceCommand::SetLighting {
            effect,
            red,
            green,
            blue,
            brightness_index,
            speed,
        });
    }

    pub fn set_lighting_enabled(&mut self, enabled: bool) {
        self.device.send(DeviceCommand::SetLightingEnabled(enabled));
    }

    pub fn reset_lighting(&mut self, effect: u8) {
        self.device.send(DeviceCommand::ResetLighting(effect));
    }

    pub fn set_pixel_color(&mut self, red: u8, green: u8, blue: u8) {
        self.device
            .send(DeviceCommand::SetPixelColor(red, green, blue));
    }

    pub fn send_custom_text(&mut self, text: &str, layout: TextLayout, color: TextColor) {
        self.device.send(DeviceCommand::SendCustomText {
            text: text.to_string(),
            layout,
            color,
        });
    }

    /// 让设备回到自己的文字显示（原版 `leave_lyric_mode`）。
    ///
    /// 歌词流水线「持续无歌词 3 s」那条路径已经在走同一条命令；这个入口留给
    /// 未来「关闭歌词同步」的显式按钮。
    #[allow(dead_code)]
    pub fn leave_lyric_mode(&mut self) {
        self.device.send(DeviceCommand::LeaveLyricMode);
    }

    #[allow(dead_code)] // F11/F12 接入场景下发后调用（当前 UI 重写把旧调用点删了）
    pub fn select_preset(&mut self, preset: UiPreset, scene: u8) {
        self.device.send(DeviceCommand::SelectPreset(preset, scene));
    }

    /// 连接成功后的收尾：把设备线程实际选中的 id 回写进设置，并记一条落盘日志。
    ///
    /// B1 的现场：settings 里存的是早期枚举的 `serial:` id，当前枚举已经退化成
    /// `path:` id —— 设备线程用回退链连上之后，这里把新 id 写回去，下次启动就走
    /// 精确匹配，不再触发回退。`last_connection` 保证只在连接身份变化时动作。
    fn settle_connection(&mut self) {
        let (connected, selected, detail, error) = {
            let snapshot = self.device.snapshot();
            (
                snapshot.connected,
                snapshot.selected.clone(),
                snapshot.detail_text.clone(),
                snapshot.last_error.clone(),
            )
        };

        // 设备报的错误也落一份盘：这类「启动就连不上」的现场，用户截不到 toast，
        // 但日志里必须留得下。
        if error != self.last_error_seen {
            self.last_error_seen = error.clone();
            if let Some(message) = error {
                self.log_line(&format!("[warn] 设备：{message}"));
            }
        }

        if !connected {
            self.last_connection = None;
            return;
        }
        let Some(selected) = selected else {
            return;
        };
        if self.last_connection.as_deref() == Some(selected.as_str()) {
            return;
        }
        self.last_connection = Some(selected.clone());

        let previous = self.settings.device.selection_id.clone();
        if previous == selected {
            self.log_line(&format!("[info] {detail}；selection_id={selected}"));
            return;
        }
        self.settings.device.selection_id = selected.clone();
        self.save_settings();
        self.log_line(&format!(
            "[info] {detail}；selection_id 已回写（{previous} -> {selected}）"
        ));
    }

    /// 写一行日志：同一个文件、同一份 UI 环（`RollingFile::append` 两件事一起做）。
    fn log_line(&self, line: &str) {
        let _ = self.log_file.append(line);
    }

    // -----------------------------------------------------------------
    // 窗口 / 托盘 / 开机自启（F01-F03 的最小接口，设置页 F06 直接调）
    // -----------------------------------------------------------------

    /// 退出前收尾：设备只断开，播放器线程停表；重复调用无副作用。
    ///
    /// 契约：退出路径不得用 toggle 切换设备状态。这里发的
    /// `DeviceCommand::Disconnect` 在 device_worker 里只做 io.shutdown()，
    /// 等价于原版「先 pause 再关设备」，且不发任何 HID 写命令。
    pub fn shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        // 退出前先把屏幕还给设备（歌词模式 → 场景/时钟），再断开。
        // 原版 _restore_screen_on_exit 也是这个顺序；Disconnect 只关 HID，
        // 不会替设备切回时钟。
        self.device.send(DeviceCommand::LeaveLyricMode);
        self.device.send(DeviceCommand::Disconnect);
        // 播放器线程只停表，不写 HID；Drop 里还会再兜底发一次 Shutdown。
        self.player
            .send(crate::player_worker::PlayerCommand::Shutdown);
        self.log_line("[info] 退出：已断开设备（只断开，不发切换命令）");
    }

    /// 「关闭到托盘」是否开启。
    pub fn close_to_tray(&self) -> bool {
        self.settings.window.close_to_tray
    }

    /// 启动时是否直接最小化：`--autostart` 与 minimize_on_start 任一为真。
    pub fn start_minimized(&self, autostart: bool) -> bool {
        autostart || self.settings.minimize_on_start
    }

    /// 开机自启开关：先写 HKCU Run，成功后再落盘 start_with_windows。
    ///
    /// 注册表失败时不改设置、不留半截状态，把错误交给调用方显示。
    /// F06 设置页接线后调用（本轮只有 halo-win 单测与界面静态开关）。
    #[allow(dead_code)]
    pub fn set_start_with_windows(&mut self, enabled: bool) -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|err| format!("取当前程序路径失败：{err}"))?
            .to_string_lossy()
            .to_string();
        #[cfg(windows)]
        {
            if !halo_win::startup::set_enabled(enabled, &exe) {
                return Err("写 HKCU Run 失败（注册表拒绝访问？）".to_string());
            }
        }
        #[cfg(not(windows))]
        {
            let _ = &exe;
            return Err("当前平台没有注册表自启".to_string());
        }
        self.settings.start_with_windows = enabled;
        self.save_settings();
        if enabled {
            self.log_line(&format!(
                "[info] 开机自启：已写入 HKCU Run（\"{exe}\" --autostart）"
            ));
        } else {
            self.log_line("[info] 开机自启：已删除 HKCU Run 项");
        }
        Ok(())
    }

    /// 保存设置（失败只记录状态，不 panic）。
    pub fn save_settings(&mut self) {
        let settings = self.settings.clone();
        match self.store.save(&settings) {
            Ok(()) => {
                if self.status.is_empty() {
                    self.status = "设置已保存".to_string();
                }
            }
            Err(err) => {
                let message = format!("保存设置失败：{err}");
                self.status = message.clone();
                self.ring.push(message);
            }
        }
    }
}

/// 日志文件位置：`<data_dir>/settings.json` 旁边的 `logs/halo.log`。
///
/// 和 main 启动时那个 `RollingFile` 指向同一个文件是对的：它每次 append 都重新
/// 打开文件、不维持句柄，天然可以多实例。
fn log_file_path(store: &SettingsStore) -> PathBuf {
    let data_dir = store.path().parent().unwrap_or_else(|| Path::new("."));
    data_dir.join("logs").join("halo.log")
}

/// 从设置构造播放器线程的配置。
pub fn player_config(settings: &AppSettings) -> PlayerConfig {
    PlayerConfig {
        key: settings.lyrics.source.clone(),
        lxmusic_port: settings.lyrics.lxmusic_port,
        layout: settings_layout(settings),
        color: settings_color(settings),
        offset_ms: settings.lyrics.offset_ms,
        lrc_directories: settings
            .lyrics
            .lrc_directories
            .iter()
            .map(PathBuf::from)
            .collect(),
    }
}

fn settings_layout(settings: &AppSettings) -> TextLayout {
    TextLayout::parse(&settings.device.text_layout).unwrap_or(TextLayout::Center)
}

fn settings_color(settings: &AppSettings) -> TextColor {
    match settings.device.text_color.to_ascii_lowercase().as_str() {
        "red" => TextColor::Red,
        "green" => TextColor::Green,
        "blue" => TextColor::Blue,
        "yellow" => TextColor::Yellow,
        "cyan" => TextColor::Cyan,
        "magenta" => TextColor::Magenta,
        _ => TextColor::White,
    }
}

#[allow(dead_code)]
fn color_name(color: TextColor) -> &'static str {
    match color {
        TextColor::White => "white",
        TextColor::Red => "red",
        TextColor::Green => "green",
        TextColor::Blue => "blue",
        TextColor::Yellow => "yellow",
        TextColor::Cyan => "cyan",
        TextColor::Magenta => "magenta",
    }
}

/// 把父目录并入歌词目录列表：大小写 / 斜杠不敏感去重，保留原顺序，新目录追加到尾部。
///
/// 返回 true 表示真的插入了（调用方据此决定要不要记一条日志）。设置里没有目录
/// 数量上限，所以这里也不截断。
fn push_manual_directory(directories: &mut Vec<String>, directory: &Path) -> bool {
    fn normalized(value: &str) -> String {
        value
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }

    let candidate = directory.display().to_string();
    let key = normalized(&candidate);
    if directories
        .iter()
        .any(|existing| normalized(existing) == key)
    {
        return false;
    }
    directories.push(candidate);
    true
}

// ---------------------------------------------------------------------------
// F12：场景前方的守卫（纯函数，UI 与 apply_scene 共用同一套文案）
// ---------------------------------------------------------------------------

/// 场景下发只支持 Halo PixelBar Pro（A160）。41312 与 halo-device 的 `model` 同源。
pub const SCENE_PRODUCT_ID: u16 = halo_core::protocol::constants::model::PIXELBAR_PRO;
/// 协议保留的场景号：有效范围 0..=254，255 一律拒绝。
pub const SCENE_RESERVED_ID: u8 = 255;
/// 单份场景资源上限 8 MiB（与 halo-device `SavedScene::MAX_DATA_BYTES` 一致）。
pub const SCENE_MAX_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;

fn scene_wrong_model_message() -> String {
    format!("当前设备不是 Halo PixelBar Pro（{SCENE_PRODUCT_ID}），不能下发场景")
}

fn scene_reserved_message() -> String {
    format!("场景号 {SCENE_RESERVED_ID} 是协议保留值，不能下发")
}

/// 能不能下发：未连接 → 型号不符 → 未选择 → 保留号 → 缺本地文件。
///
/// 顺序就是用户看到的优先级：没连设备时不该先抱怨文件缺失。
pub fn scene_apply_blocker(
    connected: bool,
    product_id: Option<u16>,
    has_file: bool,
    scene: Option<u8>,
) -> Result<(), String> {
    if !connected {
        return Err("设备未连接".to_string());
    }
    if product_id != Some(SCENE_PRODUCT_ID) {
        return Err(scene_wrong_model_message());
    }
    let Some(scene) = scene else {
        return Err("尚未选择场景".to_string());
    };
    if scene == SCENE_RESERVED_ID {
        return Err(scene_reserved_message());
    }
    if !has_file {
        return Err("选中的场景缺少本地资源文件，不能下发".to_string());
    }
    Ok(())
}

/// 场景资源字节的合法性（与 halo-device `SavedScene::new` 同一条规则）。
pub fn validate_scene_payload(scene: u8, payload: &[u8]) -> Result<(), String> {
    if scene == SCENE_RESERVED_ID {
        return Err(scene_reserved_message());
    }
    if payload.is_empty() {
        return Err("场景资源文件是空的（0 字节），不能下发".to_string());
    }
    if payload.len() > SCENE_MAX_PAYLOAD_BYTES {
        return Err(format!(
            "场景资源 {} 字节，超过 8 MiB 上限，不能下发",
            payload.len()
        ));
    }
    Ok(())
}

/// 读一份场景资源并校验长度；失败文案是直接给用户看的整句中文。
pub fn read_scene_payload(path: &Path, scene: u8) -> Result<Vec<u8>, String> {
    let payload = std::fs::read(path)
        .map_err(|err| format!("读取场景资源失败（{}）：{err}", path.display()))?;
    validate_scene_payload(scene, &payload)?;
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_directory_is_deduplicated_and_order_kept() {
        let mut directories = vec!["D:/Music/Lyrics".to_string()];
        // 同一目录的不同写法（反斜杠 / 尾部分隔符 / 大小写）不再追加。
        assert!(!push_manual_directory(
            &mut directories,
            Path::new(r"D:\Music\Lyrics")
        ));
        assert!(!push_manual_directory(
            &mut directories,
            Path::new("d:/music/lyrics/")
        ));
        assert_eq!(directories, vec!["D:/Music/Lyrics".to_string()]);

        // 新目录追加到尾部（保留原顺序）。
        let added = Path::new("E:/Lrc");
        assert!(push_manual_directory(&mut directories, added));
        assert_eq!(directories.len(), 2);
        assert_eq!(directories[1], added.display().to_string());

        // 重复选同一份文件不会把列表撑长。
        assert!(!push_manual_directory(&mut directories, added));
        assert_eq!(directories.len(), 2);
    }

    #[test]
    fn scene_apply_rejects_a_disconnected_device() {
        let outcome = scene_apply_blocker(false, Some(SCENE_PRODUCT_ID), true, Some(3));
        assert_eq!(outcome.unwrap_err(), "设备未连接");
    }

    #[test]
    fn scene_apply_rejects_a106() {
        // A106（41222）必须停在 controller：设备侧的型号守卫是第二道闸（halo-device
        // 的 m3_screen_and_text 已断言它连帧都不发）。
        let outcome = scene_apply_blocker(true, Some(41222), true, Some(3));
        assert_eq!(
            outcome.unwrap_err(),
            "当前设备不是 Halo PixelBar Pro（41312），不能下发场景"
        );
        // 未连接优先于型号：两件都不对时先说未连接。
        let outcome = scene_apply_blocker(false, Some(41222), true, Some(3));
        assert_eq!(outcome.unwrap_err(), "设备未连接");
    }

    #[test]
    fn scene_apply_rejects_the_reserved_scene_id() {
        let outcome = scene_apply_blocker(true, Some(SCENE_PRODUCT_ID), true, Some(255));
        assert!(outcome.unwrap_err().contains("保留值"));
        // 字节校验里同样拦一次（apply_scene 的两条入口不会绕开它）。
        assert!(validate_scene_payload(255, &[1, 2, 3]).is_err());
    }

    #[test]
    fn scene_apply_rejects_a_missing_file_or_selection() {
        let outcome = scene_apply_blocker(true, Some(SCENE_PRODUCT_ID), false, Some(3));
        assert!(outcome.unwrap_err().contains("缺少本地资源文件"));
        let outcome = scene_apply_blocker(true, Some(SCENE_PRODUCT_ID), true, None);
        assert!(outcome.unwrap_err().contains("尚未选择场景"));
    }

    #[test]
    fn scene_payload_must_be_between_one_byte_and_eight_mib() {
        assert!(validate_scene_payload(3, &[]).unwrap_err().contains("空的"));
        let just_over = vec![0u8; SCENE_MAX_PAYLOAD_BYTES + 1];
        assert!(validate_scene_payload(3, &just_over)
            .unwrap_err()
            .contains("超过 8 MiB"));
        // 边界：1 字节与正好 8 MiB 都放行。
        assert!(validate_scene_payload(3, &[0u8]).is_ok());
        assert!(validate_scene_payload(3, &vec![0u8; SCENE_MAX_PAYLOAD_BYTES]).is_ok());
    }

    #[test]
    fn a_valid_scene_passes_eligibility() {
        assert_eq!(
            scene_apply_blocker(true, Some(SCENE_PRODUCT_ID), true, Some(0)),
            Ok(())
        );
        assert_eq!(
            scene_apply_blocker(true, Some(SCENE_PRODUCT_ID), true, Some(254)),
            Ok(())
        );
    }

    #[test]
    fn reading_a_missing_scene_file_reports_chinese_text() {
        // 只读：路径不存在时连打开都不会成功，不写盘、不碰设备。
        let path = std::env::temp_dir().join("halo-f12-scene-payload-does-not-exist.bin");
        let outcome = read_scene_payload(&path, 3).unwrap_err();
        assert!(outcome.starts_with("读取场景资源失败"), "{outcome}");
    }
}
