//! 主窗口：无边框 + 圆角 + 半透明 + 侧栏 + 页面栈（计划 §2.2、§M0）。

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

    fn ensure_fonts(&mut self, ctx: &egui::Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;
        let custom = self.controller.settings().window.custom_font_file.clone();
        if !custom.is_empty() {
            let path = PathBuf::from(&custom);
            if let Ok(bytes) = std::fs::read(&path) {
                theme::install_custom_font(ctx, &bytes);
            }
        }
    }
}

impl eframe::App for HaloApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::WINDOW_CLEAR
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.ensure_fonts(ctx);
        theme::paint_background(ctx);

        // 每帧取一次设备线程的事件。设备线程忙（比如场景下发）时这里只是空转，
        // 绝不会阻塞 —— 这是「UI 不被 USB 卡住」的全部代价与收益（风险 R4）。
        self.controller.poll_device();
        self.controller.poll_player();
        // 歌词与进度每 100 ms 最多变一次（播放器线程采样周期），按同样节奏请求重画即可：
        // 既保证「逐行推进」看得见，又不会为了一个静止窗口空转 60 fps。
        ctx.request_repaint_after(std::time::Duration::from_millis(100));

        egui::TopBottomPanel::top("titlebar")
            .exact_height(theme::TITLEBAR_HEIGHT)
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let _ = frame;
                widgets::title_bar(ui, ctx, self.controller.status());
            });

        egui::SidePanel::left("sidebar")
            .exact_width(theme::SIDEBAR_WIDTH)
            .resizable(false)
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                widgets::sidebar(ui, &mut self.controller);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().inner_margin(egui::Margin::same(18.0)))
            .show(ctx, |ui| {
                let page = self.controller.page();
                match page {
                    Page::Overview => pages::overview::show(ui, &mut self.controller),
                    Page::Audio => pages::audio::show(ui, &mut self.controller),
                    Page::Lyrics => pages::lyrics::show(ui, &mut self.controller),
                    Page::Screen => pages::screen::show(ui, &mut self.controller),
                    Page::Lighting => pages::lighting::show(ui, &mut self.controller),
                    Page::Settings => pages::settings::show(ui, &mut self.controller),
                    Page::Logs => pages::logs::show(ui, &mut self.controller),
                }
            });
    }
}
