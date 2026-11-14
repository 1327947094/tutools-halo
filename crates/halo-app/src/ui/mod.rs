//! 主窗口外壳：无边框圆角窗口 + 56 px 标题栏 + 196 px 侧栏 + 页面栈。
//!
//! 布局与尺寸来自 docs/ui/DESIGN_DIRECTION.md §3；页面只负责内容区，
//! 外壳（拖动、窗口按钮、导航、设备状态）在这里一次性接好。

pub mod pages;
pub mod theme;
pub mod widgets;

use std::path::PathBuf;

use eframe::egui;

use crate::controller::HaloController;
use crate::Page;

/// 应用根。
pub struct HaloApp {
    controller: HaloController,
    fonts_loaded: bool,
}

impl HaloApp {
    pub fn new(cc: &eframe::CreationContext<'_>, controller: HaloController) -> Self {
        theme::install(&cc.egui_ctx);
        Self {
            controller,
            fonts_loaded: false,
        }
    }

    /// 自定义字体只在启动时装载一次（用户换字体需重启，与设置页文案一致）。
    fn ensure_fonts(&mut self, ctx: &egui::Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;
        let custom = self.controller.settings().window.custom_font_file.clone();
        if !custom.is_empty() {
            let path = PathBuf::from(&custom);
            if let Ok(bytes) = std::fs::read(&path) {
                theme::install_custom_font(ctx, "custom-font", &bytes);
            }
        }
    }
}

impl eframe::App for HaloApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::WINDOW_CLEAR
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ensure_fonts(ctx);
        theme::paint_background(ctx);

        // 每帧取一次设备线程与播放器线程的快照（两者都不会阻塞 UI，见风险 R4）。
        self.controller.poll_device();
        self.controller.poll_player();
        ctx.request_repaint_after(std::time::Duration::from_millis(100));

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
            .frame(
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(theme::PAGE_MARGIN, theme::PAGE_MARGIN)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match self.controller.page() {
                            Page::Overview => pages::overview::show(ui, &mut self.controller),
                            Page::Audio => pages::audio::show(ui, &mut self.controller),
                            Page::Lyrics => pages::lyrics::show(ui, &mut self.controller),
                            Page::Screen => pages::screen::show(ui, &mut self.controller),
                            Page::Lighting => pages::lighting::show(ui, &mut self.controller),
                            Page::Settings => pages::settings::show(ui, &mut self.controller),
                            Page::Logs => pages::logs::show(ui, &mut self.controller),
                        }
                    });
            });
    }
}
