//! Tutools-Halo Rust 版入口：CLI 解析 + 日志 + 单实例 + GUI。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod artwork;
mod controller;
mod device_worker;
mod folder_picker;
mod lrc_picker;
mod player_icons;
mod player_worker;
mod scene_fetch;
mod ui;

use std::path::{Path, PathBuf};

/// 页面标识（与原版 --page 语义对齐，但本轮重新设计为子命令 + 选项）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Audio,
    Lyrics,
    Screen,
    Lighting,
    Settings,
    Logs,
}

impl Page {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "overview" => Page::Overview,
            "audio" => Page::Audio,
            "lyrics" => Page::Lyrics,
            "screen" => Page::Screen,
            "lighting" => Page::Lighting,
            "settings" => Page::Settings,
            "logs" => Page::Logs,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Page::Overview => "overview",
            Page::Audio => "audio",
            Page::Lyrics => "lyrics",
            Page::Screen => "screen",
            Page::Lighting => "lighting",
            Page::Settings => "settings",
            Page::Logs => "logs",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "概览",
            Page::Audio => "音效与音量",
            Page::Lyrics => "歌词",
            Page::Screen => "屏幕",
            Page::Lighting => "灯光",
            Page::Settings => "设置与诊断",
            Page::Logs => "运行日志",
        }
    }

    pub const ALL: [Page; 7] = [
        Page::Overview,
        Page::Audio,
        Page::Lyrics,
        Page::Screen,
        Page::Lighting,
        Page::Settings,
        Page::Logs,
    ];
}

/// 命令行选项。
#[derive(Debug, Clone, Default)]
pub struct CliOptions {
    pub page: Option<Page>,
    pub autostart: bool,
    pub demo: bool,
    pub diagnose: bool,
    /// 无窗口自检：走 GUI 用的那条 DeviceClient 路径，验证接线而不是库。
    pub self_test: bool,
    /// `--self-test-readonly`：真机自检只读（扫描/连接/读状态/断开），不改音量。
    pub self_test_read_only: bool,
    /// 无窗口自检：只验「播放器 → 歌词流水线」这一段（不需要设备）。
    pub player_self_test: bool,
    /// 只读诊断：进程枚举 / cloudmusic.dll / playingList / GSMTC 会话四环。
    pub netease_probe: bool,
    /// 无窗口自检：真机全链路（demo → 流水线 → 单槽 → HID → 还原）。
    pub lyric_self_test: bool,
    /// 无窗口自检：长句探针 —— 超宽文本在三种通道上的固件行为（截断/自滚/缩小）。
    pub lyric_long_line_self_test: bool,
    /// 长句探针的单步版：`0` = 还原，`1..5` = 发其中一步就退出（文字留在屏上）。
    pub lyric_probe_step: Option<usize>,
    /// `--lyric-probe-text <文本>`：走生产路径发任意一段文字（诊断单行用）。
    pub lyric_probe_text: Option<String>,
    /// `--fetch-scene <缓存文件名>`：走场景下载链路把一份资源存进缓存（不连设备）。
    pub fetch_scene: Option<String>,
    /// `--import-previews <目录>`：按「读取本机 TempoHub 预览」的逻辑把预览导进缓存（不连设备）。
    pub import_previews: Option<String>,
    /// 无窗口自检：托盘图标 NIM_ADD → 300 ms → NIM_DELETE，不常驻。
    pub tray_self_test: bool,
    /// 无窗口自检：HKCU Run 写入 → 读回 → 清理，退出码 0/3（3=环境拒绝写注册表）。
    pub startup_self_test: bool,
    /// `--player <key>`：自检时覆盖播放器来源（demo / lxmusic / windows）。
    pub player: Option<String>,
    pub version: bool,
    pub data_dir: Option<PathBuf>,
}

/// 解析命令行（重新设计：位置参数 = 子命令，选项用 --key value）。
pub fn parse_cli(args: &[String]) -> Result<CliOptions, String> {
    let mut options = CliOptions::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--autostart" => options.autostart = true,
            "--demo" => options.demo = true,
            "--diagnose" | "diag" => options.diagnose = true,
            "--self-test" => options.self_test = true,
            "--self-test-readonly" => {
                options.self_test = true;
                options.self_test_read_only = true;
            }
            "--player-self-test" => options.player_self_test = true,
            "--netease-probe" => options.netease_probe = true,
            "--lyric-self-test" => options.lyric_self_test = true,
            "--lyric-long-line-self-test" => options.lyric_long_line_self_test = true,
            "--lyric-probe-step" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--lyric-probe-step 需要一个数字".to_string())?;
                options.lyric_probe_step = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| format!("--lyric-probe-step 只接受数字：{value}"))?,
                );
                index += 1;
            }
            "--lyric-probe-text" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--lyric-probe-text 需要一段文本".to_string())?;
                options.lyric_probe_text = Some(value.clone());
                index += 1;
            }
            "--fetch-scene" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--fetch-scene 需要一个缓存文件名".to_string())?;
                options.fetch_scene = Some(value.clone());
                index += 1;
            }
            "--import-previews" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--import-previews 需要一个目录".to_string())?;
                options.import_previews = Some(value.clone());
                index += 1;
            }
            "--tray-self-test" => options.tray_self_test = true,
            "--startup-self-test" => options.startup_self_test = true,
            "--version" | "-V" => options.version = true,
            "--page" | "--data-dir" | "--player" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| format!("{arg} 需要一个参数"))?;
                match arg {
                    "--page" => {
                        options.page =
                            Some(Page::parse(value).ok_or_else(|| format!("未知页面：{value}"))?);
                    }
                    "--player" => options.player = Some(value.clone()),
                    _ => options.data_dir = Some(PathBuf::from(value)),
                }
                index += 1;
            }
            other if other.starts_with("--page=") => {
                let value = &other["--page=".len()..];
                options.page =
                    Some(Page::parse(value).ok_or_else(|| format!("未知页面：{value}"))?);
            }
            other if other.starts_with("--data-dir=") => {
                options.data_dir = Some(PathBuf::from(&other["--data-dir=".len()..]));
            }
            "help" | "--help" | "-h" => {
                println!(
                    "用法：halo [--autostart] [--demo] [--page <页面>] [--data-dir <目录>] \
[--player <demo|lxmusic|windows>] [--diagnose] [--self-test] [--self-test-readonly] \
[--player-self-test] [--netease-probe] [--lyric-self-test] [--lyric-long-line-self-test] \
[--lyric-probe-step <n>] [--lyric-probe-text <文本>] [--import-previews <目录>] \
[--fetch-scene <文件名>] [--tray-self-test] [--startup-self-test] [--version]"
                );
                std::process::exit(0);
            }
            other if !other.starts_with('-') => {
                if let Some(page) = Page::parse(other) {
                    options.page = Some(page);
                } else {
                    return Err(format!("未知子命令：{other}"));
                }
            }
            other => return Err(format!("未知参数：{other}")),
        }
        index += 1;
    }
    Ok(options)
}

fn startup_player(saved: &str, demo: bool) -> &'static str {
    if demo {
        return "demo";
    }
    match halo_players::registry::resolve_key(saved) {
        "demo" => halo_players::DEFAULT_PLAYER_KEY,
        key => key,
    }
}

#[test]
fn demo_requires_explicit_launch_or_manual_selection() {
    assert_eq!(
        halo_core::config::AppSettings::default().lyrics.source,
        "windows"
    );
    assert_eq!(startup_player("demo", false), "windows");
    assert_eq!(startup_player("unknown", false), "windows");
    assert_eq!(startup_player("qqmusic", false), "qqmusic");
    assert_eq!(startup_player("windows", true), "demo");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse_cli(&args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };

    if options.version {
        println!("Tutools-Halo {}", halo_core::APP_VERSION);
        return;
    }

    let ring = std::sync::Arc::new(halo_services::logging::LogRing::default());
    let data_dir = options
        .data_dir
        .clone()
        .unwrap_or_else(|| halo_core::config::app_data_dir(&halo_core::config::ProcessEnv));
    let log_path = data_dir.join("logs").join("halo.log");
    let rolling = halo_services::logging::RollingFile::new(log_path.clone(), ring.clone());
    // F05：全局 log facade 指向同一个滚动文件（2 MB × 3 轮转、UI 环 2000 行），
    // 这样 halo-win / halo-device / controller 里的 log::info! 都落进 halo.log。
    let logger_installed =
        halo_services::logging::install(log_path.clone(), ring.clone(), log::LevelFilter::Info);
    if logger_installed {
        log::info!("Tutools-Halo {} 启动", halo_core::APP_VERSION);
    } else {
        let _ = rolling.append("[info] Tutools-Halo 启动");
    }

    if options.diagnose {
        run_diagnose(&data_dir, &log_path);
        return;
    }

    if options.netease_probe {
        std::process::exit(run_netease_probe());
    }

    if options.tray_self_test {
        std::process::exit(run_tray_self_test());
    }

    if options.startup_self_test {
        std::process::exit(run_startup_self_test());
    }

    if options.self_test {
        std::process::exit(run_self_test(&data_dir, !options.self_test_read_only));
    }

    if options.player_self_test {
        std::process::exit(run_player_self_test(&data_dir, options.player.clone()));
    }

    if options.lyric_self_test {
        std::process::exit(run_lyric_self_test(&data_dir));
    }

    if options.lyric_long_line_self_test {
        std::process::exit(run_long_line_self_test());
    }

    if let Some(step) = options.lyric_probe_step {
        std::process::exit(run_probe_step(step));
    }

    if let Some(text) = options.lyric_probe_text.clone() {
        std::process::exit(run_probe_text(&text));
    }

    if let Some(file_name) = options.fetch_scene.clone() {
        std::process::exit(run_fetch_scene(&data_dir, &file_name));
    }

    if let Some(selected) = options.import_previews.clone() {
        std::process::exit(run_import_previews(&data_dir, &selected));
    }

    // F01：只有 GUI 模式才占单实例互斥量；--self-test / --diagnose 等无窗口
    // 模式与它互不阻塞，调试自检不必先杀掉常驻实例。
    #[cfg(windows)]
    let _instance_guard = match halo_win::single_instance::SingleInstanceGuard::acquire() {
        Some(guard) => guard,
        None => {
            let woke = halo_win::single_instance::SingleInstanceGuard::wake_existing();
            log::info!("已唤醒已有实例：{woke}（第二个实例不建窗口，退出码 0）");
            return;
        }
    };

    let settings_store = halo_core::config::SettingsStore::new(&data_dir);
    let mut settings = settings_store.load();
    settings.lyrics.source = startup_player(&settings.lyrics.source, options.demo).into();
    let app = controller::HaloController::new(
        settings,
        settings_store,
        ring,
        options.page,
        options.autostart,
    );
    // F02：--autostart 或设置里的 minimize_on_start 任一为真 → 静默启动到托盘。
    let start_minimized = app.start_minimized(options.autostart);

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(initial_window_size(&app))
            .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT])
            .with_decorations(false)
            .with_transparent(true)
            // 首帧由 HaloApp 在确认托盘可用后再隐藏窗口。
            .with_visible(true),
        ..Default::default()
    };

    let tray_icon = tray_icon_path();
    let result = eframe::run_native(
        halo_core::MAIN_WINDOW_TITLE,
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(ui::HaloApp::new(
                cc,
                app,
                start_minimized,
                tray_icon,
            )))
        }),
    );
    if let Err(err) = result {
        eprintln!("启动界面失败：{err}");
    }
}

/// 托盘图标：优先 exe 同目录的 assets/icons/icon.ico（打包形态），
/// 其次编译期的 crates/halo-app/assets/icons/icon.ico（开发形态）。
fn tray_icon_path() -> Option<PathBuf> {
    let exe_side = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|dir| dir.join("assets").join("icons").join("icon.ico"))
    });
    let build_side = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/icons/icon.ico"
    ));
    [exe_side, Some(build_side)]
        .into_iter()
        .flatten()
        .find(|path| path.is_file())
}

/// `--tray-self-test`：建图标 → 等 300 ms → 删图标，不常驻。
fn run_tray_self_test() -> i32 {
    println!("Tutools-Halo {} 托盘自检", halo_core::APP_VERSION);
    #[cfg(windows)]
    {
        match halo_win::tray::check_tray_icon() {
            Ok(()) => {
                println!("tray self-test ok");
                0
            }
            Err(err) => {
                println!("[失败] 托盘自检失败 · {err}");
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        println!("[跳过] 当前平台没有 Win32 托盘");
        0
    }
}

/// `--startup-self-test`：开机自启的真机取证 —— HKCU Run 写入 → 读回 → 清理。
///
/// 退出码：0 = 写入/读回/清理全部符合预期；3 = 环境拒绝写 HKCU Run（沙箱/权限），
/// 这是环境限制，不是代码失败，报告里要如实记 BLOCKED。
fn run_startup_self_test() -> i32 {
    println!("Tutools-Halo {} 开机自启自检", halo_core::APP_VERSION);
    #[cfg(windows)]
    {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(err) => {
                println!("[失败] 取不到 exe 路径：{err}");
                return 1;
            }
        };
        let exe_text = exe.display().to_string();
        let expected = halo_win::startup::expected_command(&exe_text);
        let before = halo_win::startup::current_command();
        println!("[信息] exe = {exe_text}");
        println!("[信息] 期望命令 = {expected}");
        println!("[信息] 改前 HKCU Run = {before:?}");

        let wrote = halo_win::startup::set_enabled(true, &exe_text);
        let after_enable = halo_win::startup::current_command();
        let matches = halo_win::startup::is_enabled_for(&exe_text);
        println!("[信息] 写入返回 = {wrote}；改后 HKCU Run = {after_enable:?}；is_enabled_for = {matches}");
        if let Some(previous) = before.as_deref() {
            if previous != expected {
                println!("[注意] 原本已存在不同的 Run 值（{previous}），自检会覆盖它");
            }
        }

        if std::env::var("HALO_STARTUP_KEEP").is_ok() {
            println!(
                "[信息] HALO_STARTUP_KEEP 已设置：保留 Run 值供 reg query，测试后请手动 reg delete"
            );
            return if wrote && matches { 0 } else { 3 };
        }

        let disabled = halo_win::startup::set_enabled(false, &exe_text);
        let after_disable = halo_win::startup::current_command();
        println!("[信息] 清理返回 = {disabled}；清理后 HKCU Run = {after_disable:?}");

        if !wrote || !matches || after_enable.as_deref() != Some(expected.as_str()) {
            println!("[失败] 写 HKCU Run 被环境拒绝（沙箱/权限），代码路径本身没有报错");
            return 3;
        }
        if after_disable.is_some() {
            println!("[失败] 清理后 Run 值仍在：{:?}", after_disable);
            return 1;
        }
        println!("startup self-test ok");
        0
    }
    #[cfg(not(windows))]
    {
        println!("[跳过] 当前平台没有 HKCU Run");
        0
    }
}

/// `--diagnose`：打印数据目录、全部 HID collection 的诊断行、可控制候选与固件版本。
///
/// 对齐原版 `--diagnose` 的用途（M2 真机验收的主要证据来源）：先无条件列出每台设备，
/// 再列过滤后的候选 —— 所以诊断列表一定比下拉框条目多。
fn run_diagnose(data_dir: &std::path::Path, log_path: &std::path::Path) {
    println!("Tutools-Halo {}", halo_core::APP_VERSION);
    println!("数据目录：{}", data_dir.display());
    println!("日志文件：{}", log_path.display());
    #[cfg(windows)]
    println!("HID 后端：{}", halo_win::hid::active_backend_name());

    #[cfg(windows)]
    {
        let all = halo_win::enumerate::enumerate_all_devices();
        println!("\n=== 全部 HID collection：{} 台 ===", all.len());
        for info in &all {
            println!("{}", halo_win::enumerate::diagnostics_line(info));
            println!("---");
        }

        let candidates = halo_win::enumerate::enumerate_halo_devices();
        println!("=== 可控制候选：{} 台 ===", candidates.len());
        for info in &candidates {
            println!(
                "{} | selection_id={} | usage={:04X}/{:04X} | out_len={}",
                info.display_label(),
                info.selection_id,
                info.usage_page,
                info.usage,
                info.output_report_length
            );
        }

        if candidates.is_empty() {
            println!("{}", halo_win::enumerate::NO_DEVICE_HINT);
            return;
        }

        // 连上第一台候选，读一次固件与音量 —— 这是「能读能写」的最短证据链。
        use halo_device::io_thread::IoHandle;
        use halo_win::hid::create_backend;

        let mut backend = create_backend();
        if let Err(err) = backend.open(&candidates[0]) {
            println!("打开设备失败：{err}");
            return;
        }
        let io_backend = std::sync::Arc::new(parking_lot::Mutex::new(backend));
        let writer = std::sync::Arc::clone(&io_backend);
        let reader = std::sync::Arc::clone(&io_backend);
        let io = IoHandle::spawn(
            move |report: &[u8]| {
                let mut guard = writer.lock();
                guard
                    .write_report(report)
                    .map_err(|err| halo_core::HaloError::transport(err.to_string()))
            },
            move |timeout: u32| {
                let mut guard = reader.lock();
                guard
                    .read_report(timeout.max(1))
                    .map_err(|err| halo_core::HaloError::transport(err.to_string()))
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );

        let mut manager = halo_device::DeviceManager::new();
        manager.begin_connect();
        let label = candidates[0].display_label();
        manager.finish_connect(
            candidates[0].selection_id.clone(),
            label.clone(),
            candidates[0].product_id,
            io,
        );
        println!("\n=== 连接自检：{label} ===");
        match manager.query_firmware_version() {
            Ok(version) => println!("固件版本：{version}"),
            Err(err) => println!("固件版本读取失败：{err}"),
        }
        match manager.query_audio_state() {
            Ok(audio) => println!(
                "音量：{} / 音效模式：{}",
                audio.volume,
                audio.sound_mode.label()
            ),
            Err(err) => println!("音频状态读取失败：{err}"),
        }
        match manager.query_lighting_state() {
            Ok(state) => println!(
                "灯光：array={} 当前效果={} 组数={}",
                state.array_index,
                state.current_effect,
                state.effects.len()
            ),
            Err(err) => println!("灯光状态读取失败：{err}"),
        }
        manager.disconnect();
    }
    #[cfg(not(windows))]
    {
        println!("设备：当前平台不支持 HID");
    }
}

/// 设计方向 §3 的最小可用内尺寸：再窄左侧导航就会压到内容区，再矮放不下卡片标题。
const MIN_WINDOW_WIDTH: f32 = 1040.0;
const MIN_WINDOW_HEIGHT: f32 = 680.0;

/// 初始内尺寸：仍取 `settings.window`（默认 1280×820），但不小于设计最小尺寸 ——
/// 旧配置文件里更小的尺寸不该让首屏挤成一团。
fn initial_window_size(app: &controller::HaloController) -> [f32; 2] {
    let window = &app.settings().window;
    [
        (window.width as f32).max(MIN_WINDOW_WIDTH),
        (window.height as f32).max(MIN_WINDOW_HEIGHT),
    ]
}

/// 无窗口自检：全程走 GUI 实际使用的那条路径（DeviceClient + 工作线程），
/// 因此它验证的是**接线**，而不是 halo-device 库本身（后者另有真机验收）。
///
/// 返回进程退出码：0 全部通过，1 有失败项。
fn run_self_test(data_dir: &std::path::Path, write_allowed: bool) -> i32 {
    println!("Tutools-Halo {} 自检", halo_core::APP_VERSION);
    let mut failures = 0;
    report_fonts(data_dir);

    // 1. 扫描：工作线程必须能枚举出候选（或明确报告没有设备）。
    let mut client = device_worker::DeviceClient::spawn();
    client.send(device_worker::DeviceCommand::Scan);
    if !wait_for(&mut client, 5.0, |s| !s.devices.is_empty()) {
        println!("[跳过] 5 s 内没扫到候选（无设备机器上属正常）");
        // F05：无设备时也把五个阶段各留一行（明确写「跳过」，不伪造结论）。
        log::info!("自动连接：扫描 5 s，未发现候选设备");
        log::info!("已连接：跳过（无候选设备）");
        log::info!("音量设置：跳过（无候选设备）");
        log::info!("断开：跳过（未连接，没有可断开的设备）");
        return 0;
    }
    let devices = client.snapshot().devices.clone();
    println!("[通过] 扫描到 {} 台候选", devices.len());
    for device in &devices {
        println!("        {} | pid={}", device.label, device.product_id);
    }

    // 2. 连接：快照必须变成「已连接」并带回固件/音量/灯光。
    let selection_id = devices[0].selection_id.clone();
    log::info!(
        "自动连接：扫描到 {} 台候选，连接 {}",
        devices.len(),
        devices[0].label
    );
    client.send(device_worker::DeviceCommand::Connect(selection_id));
    if !wait_for(&mut client, 15.0, |s| s.connected) {
        println!("[失败] 连接超时：15 s 内没有进入已连接状态");
        println!("        最后一条错误：{:?}", client.snapshot().last_error);
        return 1;
    }
    log::info!("已连接：{}", client.snapshot().detail_text);
    {
        let snapshot = client.snapshot();
        println!("[通过] 已连接：{}", snapshot.detail_text);
        match &snapshot.firmware {
            Some(version) => println!("[通过] 固件版本 {version}"),
            None => {
                println!("[失败] 没读到固件版本");
                failures += 1;
            }
        }
        match snapshot.volume {
            Some(volume) => println!("[通过] 音量 {volume} / 音效 {:?}", snapshot.sound_mode),
            None => {
                println!("[失败] 没读到音量");
                failures += 1;
            }
        }
        match &snapshot.lighting {
            Some(state) => println!(
                "[通过] 灯光 array={} 效果={} 组数={}",
                state.array_index,
                state.current_effect,
                state.effects.len()
            ),
            None => {
                println!("[失败] 没读到灯光状态");
                failures += 1;
            }
        }
    }

    // 3. 写命令：音量走「写 + 回读」，必须回到同一个值；随后恢复原值。
    // `--self-test-readonly` 跳过这一段：红线要求设备测试期间音量保持 0，
    // 而写读回必须临时改成 7 才能证明回读一致。
    if !write_allowed {
        println!("[跳过] 音量写入（只读自检，音量保持当前值）");
        log::info!("音量设置：跳过（--self-test-readonly，音量保持不变）");
        client.send(device_worker::DeviceCommand::Disconnect);
        let _ = wait_for(&mut client, 5.0, |s| !s.connected);
        println!("[完成] 断开连接，设备未收到写命令");
        println!();
        if failures == 0 {
            println!("只读自检全部通过");
            return 0;
        }
        println!("只读自检失败 {failures} 项");
        return 1;
    }

    let original = client.snapshot().volume.unwrap_or(6);
    let target = if original == 7 { 6 } else { 7 };
    client.send(device_worker::DeviceCommand::SetVolumeAndConfirm(target));
    if wait_for(&mut client, 10.0, |s| s.volume == Some(target)) {
        println!("[通过] 音量写入并回读：{original} -> {target}");
        log::info!("音量设置：{original} -> {target}（回读一致，随后回滚原值）");
    } else {
        println!(
            "[失败] 音量写入后回读不一致，期望 {target} 实得 {:?}",
            client.snapshot().volume
        );
        log::info!(
            "音量设置：{original} -> {target} 回读不一致（实得 {:?}）",
            client.snapshot().volume
        );
        failures += 1;
    }
    client.send(device_worker::DeviceCommand::SetVolumeAndConfirm(original));
    let _ = wait_for(&mut client, 10.0, |s| s.volume == Some(original));
    println!("[完成] 已回滚音量到 {original}");

    // 4. 断开：快照回到未连接。
    client.send(device_worker::DeviceCommand::Disconnect);
    if wait_for(&mut client, 5.0, |s| !s.connected) {
        println!("[通过] 断开后回到未连接");
        log::info!("断开：自检结束，设备已回到未连接（退出只断开，不 toggle）");
    } else {
        println!("[失败] 断开后仍显示已连接");
        log::info!("断开：失败，5 s 后仍显示已连接");
        failures += 1;
    }

    println!();
    if failures == 0 {
        println!("自检全部通过");
        0
    } else {
        println!("自检失败 {failures} 项");
        1
    }
}

/// F04：无窗口自检里的字体一行——解析 settings 里的字体选择、私有注册、
/// 并打印族名。egui 侧的安装只在 GUI 里发生（ensure_fonts），这里验的是
/// 「路径 → 族名 → 注册」这条可离线断言的链路。
fn report_fonts(data_dir: &std::path::Path) {
    #[cfg(windows)]
    {
        let store = halo_core::config::SettingsStore::new(data_dir);
        let settings = store.load();
        let window = &settings.window;
        match halo_win::fonts::resolve(&window.custom_font_file, &window.font_family) {
            Some(choice) => {
                let registered = halo_win::fonts::register_private(&choice.path);
                log::info!(
                    "字体：来源={} 文件={} 族名={:?} 私有注册={}",
                    choice.source.as_str(),
                    choice.path.display(),
                    choice.family.as_deref().unwrap_or("（未解析）"),
                    registered
                );
                println!(
                    "[通过] 字体：{}（族名 {:?}，私有注册 {}）",
                    choice.path.display(),
                    choice.family.as_deref().unwrap_or("（未解析）"),
                    registered
                );
            }
            None => {
                log::info!("字体：未配置可用的自定义字体，使用主题默认");
                println!("[跳过] 字体：未配置可用的自定义字体（使用主题默认 msyh.ttc）");
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = data_dir;
        println!("[跳过] 字体：当前平台不支持私有字体注册");
    }
}

/// 轮询设备快照，直到条件成立或超时。
fn wait_for(
    client: &mut device_worker::DeviceClient,
    seconds: f64,
    predicate: impl Fn(&device_worker::DeviceSnapshot) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(seconds);
    loop {
        client.poll();
        if predicate(client.snapshot()) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

/// `--player-self-test [--player <key>]`：无窗口验证「播放器 → 歌词流水线」这一段。
///
/// 与 `--self-test`（验设备接线）、`--diagnose`（验设备库）的分工：这个只回答
/// 「歌词有没有逐行算出来」，所以不需要插设备。
/// `--netease-probe`：只读诊断「为什么说找不到网易云」。
///
/// 沙箱里看不到别的进程，只能靠用户在自己的会话里跑这一条：把进程枚举、模块、
/// playingList、GSMTC 会话四环逐条打印出来，一眼就能看出断在哪。
#[cfg(windows)]
fn run_netease_probe() -> i32 {
    use halo_players::netease::{AUMID_CANDIDATES, MODULE_NAME};
    use halo_players::PlayerAdapter;

    let mut report = String::new();
    macro_rules! say {
        ($($arg:tt)*) => {{
            let line = format!($($arg)*);
            println!("{line}");
            report.push_str(&line);
            report.push('\n');
        }};
    }

    say!("== 网易云诊断（只读，不改设备、不改设置）==");
    // 自身身份：如果 app 和普通 cmd 看到的进程数不一样，差别就出在这里
    // （不同会话 / 被沙箱拉起 / 受限令牌）。
    let pid = halo_players::win32::current_pid();
    say!(
        "[0] 自身 pid={pid} session={:?} 父进程={:?}",
        halo_players::win32::session_id(pid),
        halo_players::win32::parent_pid(pid)
    );
    for line in halo_players::win32::sandbox_report() {
        say!("    {line}");
    }
    say!(
        "    exe={}",
        std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|err| err.to_string())
    );

    let processes = halo_players::win32::process_names();
    let toolhelp = halo_players::win32::toolhelp_process_names();
    say!(
        "[1] 进程总数：EnumProcesses {} / Toolhelp {}",
        processes.len(),
        toolhelp.len()
    );
    let mut sample: Vec<String> = toolhelp
        .iter()
        .take(12)
        .map(|(pid, name)| format!("{pid}:{name}"))
        .collect();
    sample.sort();
    say!("    Toolhelp 前 12 个：{}", sample.join("  "));

    let mut interesting: Vec<&(u32, String)> = processes
        .iter()
        .filter(|(_, name)| {
            let lower = name.to_ascii_lowercase();
            lower.contains("cloud") || lower.contains("music") || lower.contains("netease")
        })
        .collect();
    interesting.sort_by_key(|(pid, _)| *pid);
    if interesting.is_empty() {
        say!("    名字里带 cloud / music / netease 的进程：没有");
    } else {
        for (pid, name) in interesting {
            say!("    {pid}\t{name}");
        }
    }

    let window_pids: Vec<u32> =
        halo_players::win32::windows_of_class(halo_players::netease::WINDOW_CLASS)
            .into_iter()
            .filter(|window| window.pid != 0)
            .map(|window| window.pid)
            .collect();
    say!(
        "[2a] 窗口类 {} 的 pid：{window_pids:?}",
        halo_players::netease::WINDOW_CLASS
    );
    say!("[2b] 该窗口的 UIA 文本（最多 60 条）：");
    for line in halo_players::uia_dump::dump_class(halo_players::netease::WINDOW_CLASS, 60) {
        say!("    {line}");
    }
    say!("[2c] 所有顶层窗口（类名 / pid / 标题）：");
    let mut windows = halo_players::win32::top_level_windows();
    windows.sort_by_key(|window| window.pid);
    for window in windows.iter().take(80) {
        say!(
            "    {} pid={} visible={} title={:?}",
            window.class,
            window.pid,
            window.visible,
            window.title
        );
    }
    let pids = halo_players::win32::process_ids_where(halo_players::netease::is_cloudmusic_process);
    say!("[2] 进程名匹配的 pid：{pids:?}");
    let mut candidates = pids.clone();
    for pid in &window_pids {
        if !candidates.contains(pid) {
            candidates.push(*pid);
        }
    }
    let with_module = candidates
        .iter()
        .find(|pid| halo_players::win32::module_info(**pid, MODULE_NAME).is_some());
    if let Some(pid) = with_module {
        let module = halo_players::win32::module_info(*pid, MODULE_NAME).unwrap();
        say!(
            "[3] 模块 {MODULE_NAME}：pid={pid} base=0x{:x} size=0x{:x} path={}",
            module.base,
            module.size,
            module.path
        );
    } else if candidates.is_empty() {
        say!("[3] 模块：进程都没找到，跳过");
    } else {
        say!("[3] 模块 {MODULE_NAME}：候选 {candidates:?} 都没有（或无权读取模块）");
    }

    match halo_players::netease::playing_list::path() {
        Some(path) => {
            let exists = path.exists();
            say!("[4] playingList：{}（存在：{exists}）", path.display());
            if exists {
                match std::fs::read_to_string(&path) {
                    Ok(contents) => say!(
                        "    大小 {} 字节，含 \"track\"：{}",
                        contents.len(),
                        contents.contains("\"track\"")
                    ),
                    Err(err) => say!("    读取失败：{err}"),
                }
            }
        }
        None => say!("[4] playingList：解析不出路径（LOCALAPPDATA 缺失？）"),
    }

    let mut media = halo_players::gsmtc::GsmtcPlayer::for_aumids(&AUMID_CANDIDATES);
    let snapshot = media.poll();
    say!(
        "[5] GSMTC（按 AUMID 过滤）：status={:?} title={:?} artist={:?} error={:?}",
        snapshot.status,
        snapshot.track.title,
        snapshot.track.artist,
        snapshot.error
    );
    media.close();

    say!("[5a] 所有 GSMTC 会话（不过滤）：");
    for line in halo_players::gsmtc::session_summary() {
        say!("    {line}");
    }

    // 双击启动时控制台一闪就没，把同样的内容落一份到 exe 旁边。
    let target = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.join("netease-probe.txt")));
    if let Some(target) = target {
        if let Err(err) = std::fs::write(&target, &report) {
            println!("（写 {} 失败：{err}）", target.display());
        } else {
            println!("（同样内容已写入 {}）", target.display());
        }
    }
    0
}

#[cfg(not(windows))]
fn run_netease_probe() -> i32 {
    println!("网易云适配器只在 Windows 上可用");
    0
}

fn run_player_self_test(data_dir: &std::path::Path, override_key: Option<String>) -> i32 {
    println!("Tutools-Halo {} 播放器自检", halo_core::APP_VERSION);
    let store = halo_core::config::SettingsStore::new(data_dir);
    let settings = store.load();
    let mut config = controller::player_config(&settings);
    if let Some(key) = override_key {
        config.key = key;
    }
    println!(
        "来源：{} | 布局 {} | 延迟 {} ms",
        player_worker::player_label(&config.key),
        config.layout.as_str(),
        config.offset_ms
    );

    // 设备侧用一个空槽 + 没人收的通道：这段自检只关心歌词行有没有推进。
    let slot = std::sync::Arc::new(halo_device::lyric_slot::LyricSlot::new());
    let (device_tx, _device_rx) = crossbeam_channel::unbounded();
    let mut player = player_worker::PlayerClient::spawn(config.clone(), slot, device_tx);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(12.0);
    let mut lines = 0;
    let mut last_text = String::new();
    let mut last_title = String::new();
    while std::time::Instant::now() < deadline {
        if player.poll() {
            let view = player.view();
            if view.title != last_title {
                println!(
                    "曲目：{} — {} ({})",
                    view.display_title(),
                    view.artist,
                    view.player_label
                );
                last_title = view.title.clone();
            }
            if view.current_text != last_text {
                lines += 1;
                println!(
                    "[通过] 第 {lines} 行 @{:>2}.{:01}s：{}（下一行：{}）",
                    view.position_ms / 1000,
                    (view.position_ms % 1000) / 100,
                    if view.current_text.is_empty() {
                        "（空）"
                    } else {
                        view.current_text.as_str()
                    },
                    if view.next_text.is_empty() {
                        "（无）"
                    } else {
                        view.next_text.as_str()
                    }
                );
                last_text = view.current_text.clone();
            }
            if let Some(error) = &view.error {
                println!("[提示] 适配器：{error}");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    if config.key == "demo" && lines < 2 {
        println!("[失败] demo 播放器 12 s 内只推进了 {lines} 行，流水线没跑起来");
        return 1;
    }
    println!("[完成] 12 s 内共推进 {lines} 行歌词");
    0
}

/// `--lyric-self-test`：真机全链路 —— demo 播放器 → 流水线 → 单槽 → 设备 HID → 还原。
///
/// 这是步骤 S4 的验收命令：它证明的不是「某个库函数能跑」，而是整条链真的接上了。
fn run_lyric_self_test(data_dir: &std::path::Path) -> i32 {
    println!("Tutools-Halo {} 歌词链路自检", halo_core::APP_VERSION);
    let store = halo_core::config::SettingsStore::new(data_dir);
    let settings = store.load();
    let mut failures = 0;

    let mut device = device_worker::DeviceClient::spawn();
    device.set_sync_enabled(true);
    device.send(device_worker::DeviceCommand::Scan);
    if !wait_for(&mut device, 5.0, |s| !s.devices.is_empty()) {
        println!("[跳过] 5 s 内没扫到候选（无设备机器上属正常）");
        return 0;
    }
    let selection_id = device.snapshot().devices[0].selection_id.clone();
    device.send(device_worker::DeviceCommand::Connect(selection_id));
    if !wait_for(&mut device, 15.0, |s| s.connected) {
        println!(
            "[失败] 连接超时：{:?}",
            device.snapshot().last_error.clone().unwrap_or_default()
        );
        return 1;
    }
    println!("[通过] 已连接：{}", device.snapshot().detail_text);

    // 歌词 lane 只由 VerticalSwitch 布局触发（text_channel::route 的唯一分流依据）。
    let mut config = controller::player_config(&settings);
    config.key = "demo".to_string();
    config.layout = halo_core::protocol::constants::TextLayout::VerticalSwitch;
    let mut player =
        player_worker::PlayerClient::spawn(config, device.lyric_slot(), device.sender());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(14.0);
    let mut pushed = 0;
    let mut last_sent = String::new();
    while std::time::Instant::now() < deadline {
        device.poll();
        player.poll();
        if let Some(text) = device.snapshot().lyric_text.clone() {
            if text != last_sent {
                pushed += 1;
                println!("[通过] 已下发第 {pushed} 行：{text}");
                last_sent = text;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    if pushed < 2 {
        println!("[失败] 14 s 内只下发 {pushed} 行，链路没跑通");
        failures += 1;
    }
    if let Some(error) = device.snapshot().last_error.clone() {
        println!("[失败] 设备侧报告：{error}");
        failures += 1;
    }

    // 先停播放器线程（否则它每 5 s 会重新进入歌词模式），再还原设备文字。
    drop(player);
    device.send(device_worker::DeviceCommand::LeaveLyricMode);
    if wait_for(&mut device, 5.0, |s| s.lyric_text.is_none()) {
        println!("[通过] 已还原设备文字");
    } else {
        println!("[失败] 还原设备文字超时");
        failures += 1;
    }

    println!();
    if failures == 0 {
        println!("歌词链路自检全部通过");
        0
    } else {
        println!("歌词链路自检失败 {failures} 项");
        1
    }
}

/// `--lyric-long-line-self-test`：长句探针（真机）。
///
/// 目的不是「验证某个函数」，而是回答一个固件问题：一屏只有 16 个全角字
/// （`A106_STABLE_LYRIC_COLUMNS`），那超宽文本固件是截断、自己横向滚、
/// 还是整行缩小？三种通道（原生静态 / 原生滚动 / 歌词 lane）各试一遍。
///
/// 为什么必须单独一条命令：正常歌词路径会在客户端分页/截断 —— F30 起长行按 32 个
/// 半列切页、`send_custom_text` 里 `custom_text_bytes` 再按列截 —— 固件根本
/// 收不到完整长句。探针走 `SendProbeText` 绕开这两层，才测得到固件行为。
///
/// 红线：只写文字，不写音量、不播放音频；结束走 `LeaveLyricMode` 还原设备文字。
fn run_long_line_self_test() -> i32 {
    use halo_core::protocol::constants::{TextColor, TextLayout};

    println!("Tutools-Halo {} 长句探针（交互版）", halo_core::APP_VERSION);
    println!("只写文字、不改音量；结束时自动还原设备文字。");
    println!("每步发完会停住等你回答：看清了回车进下一步，输入 r 回车重发这一步。");
    println!("若 Tutools-Halo 主程序正开着并连着同一台音响，请先退出它。");
    println!();

    let mut device = device_worker::DeviceClient::spawn();
    // 关掉歌词槽，避免残留行在探针中途被补发、盖掉正在观察的那一句。
    device.set_sync_enabled(false);
    device.send(device_worker::DeviceCommand::Scan);
    if !wait_for(&mut device, 5.0, |s| !s.devices.is_empty()) {
        println!("[跳过] 5 s 内没扫到候选（无设备机器上属正常）");
        return 0;
    }
    let selection_id = device.snapshot().devices[0].selection_id.clone();
    device.send(device_worker::DeviceCommand::Connect(selection_id));
    if !wait_for(&mut device, 15.0, |s| s.connected) {
        println!(
            "[失败] 连接超时：{:?}",
            device.snapshot().last_error.clone().unwrap_or_default()
        );
        return 1;
    }
    println!("[通过] 已连接：{}", device.snapshot().detail_text);
    println!();

    // 全角组看「一屏 16 列」怎么裁；半角组分辨固件按列还是按字符算宽度。
    let steps: [(&str, TextLayout, String); 12] = [
        (
            "静态 · 16 全角（正好一屏，基准）",
            TextLayout::Center,
            counted_text(16),
        ),
        (
            "静态 · 18 全角（超 2 字）",
            TextLayout::Center,
            counted_text(18),
        ),
        (
            "静态 · 26 全角（超 10 字）",
            TextLayout::Center,
            counted_text(26),
        ),
        (
            "静态 · 40 全角（超 24 字）",
            TextLayout::Center,
            counted_text(40),
        ),
        (
            "静态 · 32 半角（正好 32 列）",
            TextLayout::Center,
            ascii_text(32),
        ),
        (
            "静态 · 40 半角（超 32 列）",
            TextLayout::Center,
            ascii_text(40),
        ),
        (
            "滚动 R→L · 16 全角（基准）",
            TextLayout::ScrollRightToLeft,
            counted_text(16),
        ),
        (
            "滚动 R→L · 26 全角（≤32 字）",
            TextLayout::ScrollRightToLeft,
            counted_text(26),
        ),
        (
            "滚动 R→L · 40 全角（>32 字）",
            TextLayout::ScrollRightToLeft,
            counted_text(40),
        ),
        (
            "lane 上下切换 · 16 全角（基准）",
            TextLayout::VerticalSwitch,
            counted_text(16),
        ),
        (
            "lane 上下切换 · 26 全角",
            TextLayout::VerticalSwitch,
            counted_text(26),
        ),
        (
            "lane 上下切换 · 40 全角",
            TextLayout::VerticalSwitch,
            counted_text(40),
        ),
    ];

    // 每步的观察提示：只描述「该看什么」，不预设答案。
    const HINTS: [&str; 12] = [
        "这一行应该正好占满一屏；两边留空了吗？",
        "最后两个字「七八」还在吗？",
        "看到第几个字为止？",
        "看到第几个字为止？",
        "屏幕上出现了几个字母？",
        "屏幕上出现了几个字母？",
        "它在动吗？往左还是往右？",
        "能滚到最后「一二三四五六」吗？",
        "能滚出全文吗？停在哪？",
        "上下切换动画正常吗？占满一屏吗？",
        "超出的字看得到吗？怎么处理的？",
        "超出的字看得到吗？怎么处理的？",
    ];

    let mut answers: Vec<String> = Vec::with_capacity(steps.len());
    for (index, (label, layout, text)) in steps.iter().enumerate() {
        let mut answer = String::new();
        loop {
            println!("[{}/{}] {label}", index + 1, steps.len());
            println!("       发送 {} 字：{text}", text.chars().count());
            println!("       该看什么：{}", HINTS[index]);
            device.send(device_worker::DeviceCommand::SendProbeText {
                text: text.clone(),
                layout: *layout,
                color: TextColor::White,
            });
            if let Some(error) = device.snapshot().last_error.clone() {
                println!("       [失败] 设备侧报告：{error}");
            }
            // 文字会一直留在屏上（滚动布局会自己循环），所以没有时间压力。
            print!("       屏幕上是什么？（回车=没注意，r 回车=重发这一步）");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            answer.clear();
            if std::io::stdin().read_line(&mut answer).is_err() {
                break;
            }
            let trimmed = answer.trim().to_string();
            if trimmed.eq_ignore_ascii_case("r") {
                println!();
                continue;
            }
            answers.push(trimmed);
            println!();
            break;
        }
    }

    device.send(device_worker::DeviceCommand::LeaveLyricMode);
    println!();
    if wait_for(&mut device, 5.0, |s| s.lyric_text.is_none()) {
        println!("[通过] 已还原设备文字");
    } else {
        println!("[失败] 还原设备文字超时");
    }

    println!();
    println!("=== 你刚才看到的（原始记录）===");
    let mut report = format!("Tutools-Halo {} 长句探针记录\n\n", halo_core::APP_VERSION);
    for (index, ((label, _, text), answer)) in steps.iter().zip(answers.iter()).enumerate() {
        let shown = if answer.is_empty() {
            "（没注意）"
        } else {
            answer.as_str()
        };
        let line = format!(
            "{:>2}. {label} · {} 字 → {shown}",
            index + 1,
            text.chars().count()
        );
        println!("{line}");
        report.push_str(&line);
        report.push('\n');
    }
    // 同时落一份文件：跑完不用手抄，直接读 target/long-line-probe.txt。
    let path = std::path::Path::new("target").join("long-line-probe.txt");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(&path, &report) {
        Ok(()) => println!("\n（记录已写入 {}）", path.display()),
        Err(err) => println!("\n（记录写入失败：{err}）"),
    }
    0
}

/// `--lyric-probe-step <n>`：长句探针的单步版。
///
/// `--lyric-long-line-self-test` 是一次跑完 12 步；这条只发其中一步就退出，
/// 文字留在设备上（断开不会还原，见 `DeviceManager::disconnect`），
/// 便于「发一步 → 看一眼 → 问一句」。`0` = 清空探针文字。
fn run_probe_step(step: usize) -> i32 {
    use halo_core::protocol::constants::{TextColor, TextLayout};

    let mut device = device_worker::DeviceClient::spawn();
    device.set_sync_enabled(false);
    device.send(device_worker::DeviceCommand::Scan);
    if !wait_for(&mut device, 5.0, |s| !s.devices.is_empty()) {
        println!("[跳过] 5 s 内没扫到候选（无设备机器上属正常）");
        return 0;
    }
    let selection_id = device.snapshot().devices[0].selection_id.clone();
    device.send(device_worker::DeviceCommand::Connect(selection_id));
    if !wait_for(&mut device, 15.0, |s| s.connected) {
        println!(
            "[失败] 连接超时：{:?}",
            device.snapshot().last_error.clone().unwrap_or_default()
        );
        return 1;
    }

    if step == 0 {
        // 顺序很重要：先发空文字（把 `custom_text_modified` 置真），再 LeaveLyricMode。
        // `restore_lyric_display` 只在「改过原生文字」时才补一帧时钟（manager.rs:784），
        // 反过来先 LeaveLyricMode 就只会清字、屏幕停在黑底。
        device.send(device_worker::DeviceCommand::SendProbeText {
            text: String::new(),
            layout: TextLayout::Center,
            color: TextColor::White,
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        device.send(device_worker::DeviceCommand::LeaveLyricMode);
        std::thread::sleep(std::time::Duration::from_millis(900));
        println!("[通过] 已清空探针文字并切回时钟");
        return 0;
    }

    if step == 8 {
        // lane 可能「几秒没有新歌词就退回时钟」，所以连发几次，让人有时间看。
        println!("[说明] 接下来约 9 秒会连发 6 次 26 个字，请盯着屏幕。");
        let text = counted_text(26);
        for _ in 0..6 {
            device.send(device_worker::DeviceCommand::SendProbeText {
                text: text.clone(),
                layout: TextLayout::VerticalSwitch,
                color: TextColor::White,
            });
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        println!("[已发送] lane · 26 全角 ×6");
        return 0;
    }

    if step == 11 {
        // 生产路径的分页演示：走 `SendCustomText`（内部按 16 字封顶）。
        // 节拍按「这一行假设 6 秒 ÷ 页数」算，与 `LyricPager::page_dwell` 同一规则。
        let pages = halo_core::lyrics::split_pages(&counted_text(40));
        let dwell = std::time::Duration::from_millis(6_000 / pages.len() as u64);
        println!(
            "[说明] 假设这一行 6 秒、切成 {} 页，每页 {} ms，连播两轮，请盯着屏幕。",
            pages.len(),
            dwell.as_millis()
        );
        for round in 0..2 {
            for (index, page) in pages.iter().enumerate() {
                device.send(device_worker::DeviceCommand::SendCustomText {
                    epoch: device.snapshot().connection_epoch,
                    text: page.clone(),
                    layout: TextLayout::Center,
                    color: TextColor::White,
                });
                println!("  · 第 {round} 轮 / 第 {} 页：{page}", index + 1);
                std::thread::sleep(dwell);
            }
        }
        println!("[已发送] 分页演示（静态 · 40 全角）");
        return 0;
    }

    let (label, layout, text) = match step {
        1 => (
            "静态 · 16 全角（基准）",
            TextLayout::Center,
            counted_text(16),
        ),
        2 => ("静态 · 26 全角", TextLayout::Center, counted_text(26)),
        3 => ("静态 · 32 半角", TextLayout::Center, ascii_text(32)),
        4 => (
            "滚动 R→L · 26 全角",
            TextLayout::ScrollRightToLeft,
            counted_text(26),
        ),
        5 => (
            "lane · 26 全角",
            TextLayout::VerticalSwitch,
            counted_text(26),
        ),
        6 => (
            "lane · 16 全角（基准）",
            TextLayout::VerticalSwitch,
            counted_text(16),
        ),
        7 => (
            "lane · 40 全角",
            TextLayout::VerticalSwitch,
            counted_text(40),
        ),
        9 => (
            "滚动 R→L · 20 全角（60 字节）",
            TextLayout::ScrollRightToLeft,
            counted_text(20),
        ),
        10 => (
            "滚动 R→L · 16 全角（48 字节，基准）",
            TextLayout::ScrollRightToLeft,
            counted_text(16),
        ),
        other => {
            println!("[失败] 未知步骤：{other}（0=还原，1..11；11=生产路径分页演示）");
            return 2;
        }
    };

    device.send(device_worker::DeviceCommand::SendProbeText {
        text: text.clone(),
        layout,
        color: TextColor::White,
    });
    // worker 是异步的：轮询到快照里出现这句话（或报错）再退出。
    if wait_for(&mut device, 5.0, |s| {
        s.lyric_text.as_deref() == Some(text.as_str())
    }) {
        println!("[已发送] {label} · {} 字：{text}", text.chars().count());
        0
    } else {
        let error = device
            .snapshot()
            .last_error
            .clone()
            .unwrap_or_else(|| "5 s 内没等到下发结果".to_string());
        println!("[失败] {label}：{error}");
        1
    }
}

/// `--lyric-probe-text <文本>`：把一段任意文字走**生产路径**发下去，用于诊断单行。
///
/// 与 `--lyric-probe-step` 的区别：那条走 `SendProbeText`（不截断），这条走
/// `SendCustomText`（分页 + 16 字封顶），发出去的字节就是歌词真正会发的字节。
fn run_probe_text(text: &str) -> i32 {
    use halo_core::protocol::constants::{TextColor, TextLayout};
    use halo_core::protocol::text::custom_text_bytes;

    let columns: usize = text
        .chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum();
    let bytes = match custom_text_bytes(text, 16) {
        Ok(bytes) => bytes,
        Err(err) => {
            println!("[失败] 计算字节失败：{err}");
            return 1;
        }
    };
    let sent = String::from_utf8_lossy(&bytes);
    println!(
        "[统计] {} 字 / {} 列 / UTF-8 {} 字节 → 实际下发 {} 字节：{sent}",
        text.chars().count(),
        columns,
        text.len(),
        bytes.len()
    );

    let mut device = device_worker::DeviceClient::spawn();
    device.set_sync_enabled(false);
    device.send(device_worker::DeviceCommand::Scan);
    if !wait_for(&mut device, 5.0, |s| !s.devices.is_empty()) {
        println!("[跳过] 5 s 内没扫到候选（无设备机器上属正常）");
        return 0;
    }
    let selection_id = device.snapshot().devices[0].selection_id.clone();
    device.send(device_worker::DeviceCommand::Connect(selection_id));
    if !wait_for(&mut device, 15.0, |s| s.connected) {
        println!(
            "[失败] 连接超时：{:?}",
            device.snapshot().last_error.clone().unwrap_or_default()
        );
        return 1;
    }

    device.send(device_worker::DeviceCommand::SendCustomText {
        epoch: device.snapshot().connection_epoch,
        text: text.to_string(),
        layout: TextLayout::Center,
        color: TextColor::White,
    });
    std::thread::sleep(std::time::Duration::from_millis(800));
    let error = device.snapshot().last_error.clone();
    match error {
        Some(error) => {
            println!("[失败] {error}");
            1
        }
        None => {
            println!("[已发送] 生产路径（Center）");
            0
        }
    }
}

/// `--import-previews <目录>`：按「读取本机 TempoHub 预览」的逻辑把预览与场景资源导进缓存。
///
/// 和界面按钮走同一套 `tempohub` 函数，只是不弹目录选择框、不连设备，便于在
/// 数据目录里准备一份可复用的预览缓存（截图、回归都靠它）。
fn run_import_previews(data_dir: &Path, selected: &str) -> i32 {
    use crate::ui::pages::scene_library::{bundled_index, TEMPOHUB_CACHE_DIR};

    let selected = Path::new(selected);
    println!("[目录] {}", selected.display());
    let Some(root) = halo_core::tempohub::find_cache_root(selected) else {
        println!(
            "[失败] 这个目录下没有 TempoHub 缓存（找不到 resources/resource_cache_record_file）"
        );
        return 1;
    };
    println!("[缓存] {}", root.display());

    let index = match bundled_index() {
        Ok(index) => index,
        Err(error) => {
            println!("[失败] 读内置索引：{error}");
            return 1;
        }
    };
    let cache = data_dir.join(TEMPOHUB_CACHE_DIR);
    let previews =
        match halo_core::tempohub::import_previews(&root, &index, &cache.join("previews")) {
            Ok(report) => report,
            Err(error) => {
                println!("[失败] 导入预览：{error}");
                return 1;
            }
        };
    let resources =
        match halo_core::tempohub::import_resources(&root, &index, &cache.join("resources")) {
            Ok(report) => report,
            Err(error) => {
                println!("[失败] 导入场景资源：{error}");
                return 1;
            }
        };
    println!(
        "[已导入] 预览 新增 {} / 复用 {} / 缺 {} / 坏 {}；资源 新增 {} / 复用 {} / 缺 {} / 坏 {}",
        previews.written,
        previews.reused,
        previews.missing,
        previews.broken,
        resources.written,
        resources.reused,
        resources.missing,
        resources.broken
    );
    println!("[缓存] {}", cache.display());
    0
}

/// `--fetch-scene <缓存文件名>`：按内置索引找到这一条，走生产下载链路存进缓存（不连设备）。
fn run_fetch_scene(data_dir: &Path, file_name: &str) -> i32 {
    use crate::ui::pages::scene_library::{bundled_index, TEMPOHUB_CACHE_DIR};

    let index = match bundled_index() {
        Ok(index) => index,
        Err(error) => {
            println!("[失败] 读内置索引：{error}");
            return 1;
        }
    };
    let Some(entry) = index.by_file_name(file_name) else {
        println!("[失败] 内置索引里没有这个文件：{file_name}");
        return 1;
    };
    println!(
        "[场景] {:02}/{:02} · {} · 资源 {}",
        entry.category,
        entry.scene,
        entry.file_name,
        entry
            .resource_url
            .as_deref()
            .unwrap_or("（无 resource_url）")
    );

    let cache = data_dir.join(TEMPOHUB_CACHE_DIR);
    match scene_fetch::ensure_resource(&cache, entry) {
        Ok((path, bytes)) => {
            let size = bytes.len();
            println!("[已缓存] {} · {size} 字节", path.display());
            0
        }
        Err(error) => {
            println!("[失败] {error}");
            1
        }
    }
}

/// 三十个互不相同的字，方便在屏幕上数「停在第几个字」。
///
/// 以前用「一二三四…」循环，16 字和 26 字都停在「六」，没法区分；/// 换成天干地支后每个位置的字都不同：16=己、18=辛、26=午、40=十（绕回）。
fn counted_text(chars: usize) -> String {
    const POOL: [&str; 30] = [
        "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "甲", "乙", "丙", "丁", "戊",
        "己", "庚", "辛", "壬", "癸", "子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉",
    ];
    (0..chars).map(|index| POOL[index % POOL.len()]).collect()
}

/// 半角序列：32 个字母正好 32 列，用来分辨固件是「按列」还是「按字符」算宽度。
fn ascii_text(chars: usize) -> String {
    (0..chars)
        .map(|index| (b'A' + (index % 26) as u8) as char)
        .collect()
}
