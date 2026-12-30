//! 主窗口外壳：无边框圆角窗口 + 56 px 标题栏 + 196 px 侧栏 + 页面栈。
//!
//! 布局与尺寸来自 docs/ui/DESIGN_DIRECTION.md §3；页面只负责内容区，
//! 外壳（拖动、窗口按钮、导航、设备状态）在这里一次性接好。
//!
//! 基础设施接线也在这里：托盘事件轮询（F03）、关闭到托盘 / 启动最小化（F02/F03）、
//! 自定义字体族（F04）、深色主题（egui 0.29 的 Theme 切换）。

pub mod pages;
pub mod theme;
pub mod widgets;

use eframe::egui;

use crate::controller::HaloController;
use crate::Page;

/// 应用根。
pub struct HaloApp {
    controller: HaloController,
    fonts_loaded: bool,
    /// 启动最小化：首帧补一次隐藏（ViewportBuilder 的 with_visible 会被 eframe 首帧覆盖）。
    hide_on_next_frame: bool,
    /// 托盘「退出」已经请求关闭窗口；此后的 close_requested 不能再被
    /// 「关闭到托盘」吞掉（同一帧 handle_close_request 先于 poll_tray 执行）。
    quit_requested: bool,
    /// 当前窗口是「关闭到托盘」隐藏的。托盘「连接设备」需要先原生唤醒一帧
    /// 才能被处理，处理完再藏回去，保持托盘程序的行为。
    hidden_to_tray: bool,
    #[cfg(windows)]
    tray: Option<halo_win::tray::Tray>,
}

impl HaloApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        controller: HaloController,
        start_minimized: bool,
        tray_icon: Option<std::path::PathBuf>,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        // egui 0.29 的主题偏好：显式跟随深色，避免系统浅色下自绘配色被反色。
        ctx.set_theme(egui::Theme::Dark);
        theme::install(ctx);
        #[cfg(windows)]
        let (controller, tray) = match halo_win::tray::Tray::try_spawn(tray_icon.as_deref()) {
            Ok(tray) => (controller, Some(tray)),
            Err(err) => {
                log::warn!("托盘不可用 · {err}");
                let mut controller = controller;
                controller.tray_error = Some(err);
                (controller, None)
            }
        };
        #[cfg(windows)]
        if let Some(tray) = &tray {
            let wake_ctx = ctx.clone();
            let shutdown = controller.system_shutdown_handler();
            tray.set_wake(move |event| {
                if event == halo_win::tray::TrayEvent::SystemShutdown {
                    shutdown();
                    return;
                }
                // 隐藏到托盘后 eframe 不再重绘，普通事件会一直躺在 channel 里。
                // 对“显示窗口 / 切换连接 / 退出”直接把窗口叫回可见，保证下一帧
                // 一定能走到 poll_tray；其余事件至少请求一次重绘。
                if matches!(
                    event,
                    halo_win::tray::TrayEvent::ShowWindow
                        | halo_win::tray::TrayEvent::ToggleConnection
                        | halo_win::tray::TrayEvent::Quit
                ) {
                    // 先原生 ShowWindow：隐藏窗口的 viewport 命令队列没人消费，
                    // 只发 Visible(true) 会一直等不到下一帧。
                    halo_win::tray::show_main_window(
                        event == halo_win::tray::TrayEvent::ShowWindow,
                    );
                    wake_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
                wake_ctx.request_repaint();
            });
        }
        #[cfg(not(windows))]
        {
            let _ = tray_icon;
        }
        #[cfg(windows)]
        let tray_available = tray.is_some();
        #[cfg(not(windows))]
        let tray_available = false;
        if !tray_available && start_minimized {
            log::warn!("托盘不可用，保留主窗口");
        }
        Self {
            controller,
            fonts_loaded: false,
            hide_on_next_frame: start_minimized && tray_available,
            quit_requested: false,
            hidden_to_tray: false,
            #[cfg(windows)]
            tray,
        }
    }

    /// 自定义字体只在启动时装载一次（用户换字体需重启，与设置页文案一致）。
    ///
    /// F04：优先级 = settings.window.custom_font_file → font_family 命中的系统族 →
    /// 主题默认（msyh.ttc / simhei.ttf 那条既有链路）。注册结果同时落到
    /// FontFamily::Proportional 与 FontFamily::Name("halo-display")。
    fn ensure_fonts(&mut self, ctx: &egui::Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;

        #[cfg(windows)]
        {
            let (custom_file, family_name) = {
                let window = &self.controller.settings().window;
                (window.custom_font_file.clone(), window.font_family.clone())
            };
            let Some(choice) = halo_win::fonts::resolve(&custom_file, &family_name) else {
                log::info!(
                    "字体：使用主题默认字体（custom_font_file 为空或文件不存在，font_family={family_name} 未命中系统族）"
                );
                return;
            };
            let bytes = match std::fs::read(&choice.path) {
                Ok(bytes) => bytes,
                Err(err) => {
                    log::warn!("字体：读取失败 {}：{err}", choice.path.display());
                    return;
                }
            };
            let registered = halo_win::fonts::register_private(&choice.path);
            // 先走既有链路（把字节放进 Proportional 首位），保持主题的其余字体不动。
            theme::install_custom_font(ctx, "custom-font", &bytes);
            let display = apply_display_family(ctx, &bytes);
            log::info!(
                "字体：来源={} 文件={} 族名={:?} 私有注册={} halo-display={}",
                choice.source.as_str(),
                choice.path.display(),
                choice.family.as_deref().unwrap_or("（未解析）"),
                registered,
                display
            );
        }
        #[cfg(not(windows))]
        {
            let custom = self.controller.settings().window.custom_font_file.clone();
            if !custom.is_empty() {
                if let Ok(bytes) = std::fs::read(&custom) {
                    theme::install_custom_font(ctx, "custom-font", &bytes);
                }
            }
        }
    }

    /// F03：每帧 drain 托盘事件。托盘线程只发事件，不碰 controller。
    #[cfg(windows)]
    fn poll_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let snapshot = self.controller.device();
        let connected = snapshot.connected;
        let label = if connected || snapshot.retrying {
            snapshot.detail_text.as_str()
        } else {
            "未连接"
        };
        tray.update_state(label, connected, snapshot.retrying);
        let events: Vec<halo_win::tray::TrayEvent> =
            std::iter::from_fn(|| tray.try_recv()).collect();
        for event in events {
            match event {
                halo_win::tray::TrayEvent::ShowWindow => {
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                halo_win::tray::TrayEvent::ToggleConnection => {
                    let restore_hidden = self.hidden_to_tray;
                    log::info!("托盘：切换设备连接");
                    self.controller.toggle_connection();
                    if restore_hidden {
                        // 原生 ShowWindow 只是为了跑这一帧；处理完立刻藏回去。
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    }
                }
                halo_win::tray::TrayEvent::SystemShutdown => {}
                halo_win::tray::TrayEvent::Quit => {
                    // 托盘退出：先断开设备（只发 Disconnect，不 toggle），再关窗口。
                    // 必须置位 quit_requested，否则下一帧的 close_requested 会被
                    // close_to_tray 分支 CancelClose + hide，应用只是藏起来。
                    self.quit_requested = true;
                    self.controller.shutdown();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn poll_tray(&mut self, _ctx: &egui::Context) {}

    /// F03：关闭到托盘。close_to_tray 为真时取消关闭并隐藏窗口；
    /// 否则走正常退出（离开前只断开设备）。
    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        #[cfg(windows)]
        let available = self.tray.is_some();
        #[cfg(not(windows))]
        let available = false;
        if should_hide_on_close(
            self.controller.close_to_tray(),
            self.quit_requested,
            available,
        ) {
            self.hidden_to_tray = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            log::info!("关闭到托盘：窗口已隐藏，设备保持连接（托盘「退出」才断开）");
        } else {
            // 托盘退出或未开启「关闭到托盘」：正常退出，离开前只断开设备。
            self.controller.shutdown();
        }
    }
}

impl eframe::App for HaloApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::WINDOW_CLEAR
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.hide_on_next_frame {
            self.hide_on_next_frame = false;
            self.hidden_to_tray = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            log::info!("启动最小化：已隐藏主窗口，托盘图标可唤回");
        }
        self.handle_close_request(ctx);
        let device_changed = self.controller.poll_device();
        self.poll_tray(ctx);
        if self.quit_requested {
            return;
        }
        theme::set_font_scale(self.controller.settings().window.font_scale_percent);
        self.ensure_fonts(ctx);
        theme::paint_background(ctx);

        // 每帧取一次设备线程与播放器线程的快照（两者都不会阻塞 UI，见风险 R4）。
        // 播放器 changed 不参与节拍决策：工作线程每 100 ms 无条件发布，
        // 帧间隔只要 ≥100 ms 它几乎恒为 true，拿它定节拍等于永远 10fps。
        let _player_changed = self.controller.poll_player();
        let player = self.controller.player();
        let artwork_loading = matches!(player.artwork, crate::artwork::ArtworkState::Loading);
        ctx.request_repaint_after(repaint_interval(
            player.status.is_playing(),
            device_changed,
            artwork_loading,
        ));

        egui::TopBottomPanel::top("titlebar")
            .exact_height(theme::TITLEBAR_HEIGHT)
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                widgets::title_bar(ui, ctx, &self.controller);
            });

        egui::SidePanel::left("sidebar")
            .exact_width(theme::SIDEBAR_WIDTH)
            .resizable(false)
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                widgets::sidebar(ui, &mut self.controller);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(
                theme::PAGE_MARGIN,
                theme::PAGE_MARGIN,
            )))
            .show(ctx, |ui| {
                let page = self.controller.page();
                // 概览是固定一屏布局（三张卡按可用高度分配），不能套滚动容器；
                // 其余页面内容可能超出视口，保留纵向滚动。
                if page == Page::Overview {
                    pages::overview::show(ui, &mut self.controller);
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            match page {
                                Page::Audio => pages::audio::show(ui, &mut self.controller),
                                Page::Lyrics => pages::lyrics::show(ui, &mut self.controller),
                                Page::Screen => pages::screen::show(ui, &mut self.controller),
                                Page::Lighting => pages::lighting::show(ui, &mut self.controller),
                                Page::Settings => pages::settings::show(ui, &mut self.controller),
                                Page::Logs => pages::logs::show(ui, &mut self.controller),
                                Page::Overview => {}
                            }
                        });
                }
            });
    }

    /// 任何退出路径都会经过这里：设备只断开（不 toggle、不发 HID 写）。
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.controller.shutdown();
        log::info!("退出：eframe 窗口已关闭");
    }
}

/// 下一帧的兜底重绘间隔（用户输入、托盘事件等主动唤醒不受此限）。
///
/// 播放中要跟进度条 / 歌词行，保持 100 ms；封面加载中也快一点，
/// 好让图片尽快上屏；设备刚有事件时补一帧快帧。暂停 / 停止 /
/// 不可用 / 未连接时界面基本静止，降到 1 s 兜底即可——外部播放器
/// 状态变化最多晚 1 s 反映，换来静止时约 1/10 的重绘。
fn repaint_interval(
    playing: bool,
    device_changed: bool,
    artwork_loading: bool,
) -> std::time::Duration {
    if playing || device_changed || artwork_loading {
        std::time::Duration::from_millis(100)
    } else {
        std::time::Duration::from_secs(1)
    }
}

/// 关闭请求该不该改成「隐藏到托盘」。
///
/// 托盘「退出」的 Close 与标题栏 X 的 Close 走同一个 close_requested；
/// 只有显式的托盘退出能绕过 close_to_tray。
fn should_hide_on_close(close_to_tray: bool, quit_requested: bool, available: bool) -> bool {
    available && close_to_tray && !quit_requested
}

/// 把自定义字体字节也装进显示族（halo-display），返回是否装上了。
///
/// 主题里的 halo-display 原本指 msyhbd.ttc（标题字重）；这里把用户选的字体插到首位，
/// 只是「优先用用户的族」，后面的中文回退链保持不变。
#[cfg(windows)]
fn apply_display_family(ctx: &egui::Context, bytes: &[u8]) -> bool {
    let name = "custom-display".to_string();
    let mut definitions = ctx.fonts(|fonts| fonts.lock().fonts.definitions().clone());
    definitions
        .font_data
        .insert(name.clone(), egui::FontData::from_owned(bytes.to_vec()));
    let display = egui::FontFamily::Name(theme::DISPLAY_FAMILY.into());
    let families = &mut definitions.families;
    families.entry(display).or_default().insert(0, name.clone());
    families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, name);
    ctx.set_fonts(definitions);
    true
}

#[cfg(test)]
mod tests {
    use super::{repaint_interval, should_hide_on_close};
    use std::time::Duration;

    #[test]
    fn repaint_interval_slows_down_when_idle() {
        assert_eq!(
            repaint_interval(true, false, false),
            Duration::from_millis(100)
        );
        assert_eq!(
            repaint_interval(false, true, false),
            Duration::from_millis(100)
        );
        assert_eq!(
            repaint_interval(false, false, true),
            Duration::from_millis(100)
        );
        assert_eq!(
            repaint_interval(false, false, false),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn tray_quit_is_not_swallowed_by_close_to_tray() {
        assert!(!should_hide_on_close(true, false, false));
        assert!(should_hide_on_close(true, false, true), "点 X 应隐藏到托盘");
        assert!(
            !should_hide_on_close(true, true, true),
            "托盘退出必须真的退出"
        );
        assert!(
            !should_hide_on_close(false, false, true),
            "未开启关闭到托盘时直接退出"
        );
    }
}
