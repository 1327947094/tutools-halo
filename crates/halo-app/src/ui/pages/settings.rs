//! 设置与诊断页：自启、最小化、关闭行为、封面模式、字体、卸载入口（无「检查更新」）。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "设置与诊断", "启动 • 关闭 • 字体 • 封面");

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "启动与关闭", None);
        ui.add_space(8.0);
        let mut start_with_windows = controller.settings().start_with_windows;
        if widgets::checkbox(ui, &mut start_with_windows, "开机自动启动") {
            controller.settings_mut().start_with_windows = start_with_windows;
            controller.save_settings();
        }
        let mut minimize = controller.settings().minimize_on_start;
        if widgets::checkbox(ui, &mut minimize, "启动时最小化到托盘") {
            controller.settings_mut().minimize_on_start = minimize;
            controller.save_settings();
        }
        let mut close_to_tray = controller.settings().window.close_to_tray;
        if widgets::checkbox(ui, &mut close_to_tray, "关闭按钮最小化到托盘") {
            controller.settings_mut().window.close_to_tray = close_to_tray;
            controller.save_settings();
        }
        let mut terminate = controller.settings().window.terminate_conflict_players;
        if widgets::checkbox(ui, &mut terminate, "强制关闭冲突播放器（可能丢失未保存数据）") {
            controller.settings_mut().window.terminate_conflict_players = terminate;
            controller.save_settings();
        }
    });

    ui.add_space(16.0);

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "外观", None);
        ui.add_space(8.0);
        widgets::soft(ui, "封面模式");
        let mut mode = controller.settings().appearance.artwork_mode.clone();
        ui.horizontal(|ui| {
            for (id, label) in [
                ("player", "播放器标识"),
                ("track", "歌曲封面"),
                ("custom", "自选图片"),
            ] {
                if widgets::button(ui, label) {
                    mode = id.to_string();
                    controller.set_status(format!("封面模式：{label}"));
                }
            }
        });
        if controller.settings().appearance.artwork_mode != mode {
            controller.settings_mut().appearance.artwork_mode = mode;
            controller.save_settings();
        }
        ui.add_space(12.0);
        widgets::soft(ui, "字体缩放");
        let mut scale = controller.settings().window.font_scale_percent;
        if widgets::slider(ui, &mut scale, 80..=125, 320.0) {
            controller.settings_mut().window.font_scale_percent =
                halo_core::config::normalize_font_scale(scale as f64);
            controller.set_status(format!("字体缩放：{scale}%"));
        }
        ui.label(
            egui::RichText::new(format!(
                "当前字体：{}",
                controller.settings().window.font_family
            ))
            .size(12.0)
            .color(colors::MUTED),
        );
    });

    ui.add_space(16.0);

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "诊断", None);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "数据目录") {
                controller.set_status(format!(
                    "数据目录：{}",
                    controller.store().path().display()
                ));
            }
            if widgets::button(ui, "固件版本") {
                controller.set_status("固件版本：等待设备应答");
            }
        });
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(format!("版本 {}", halo_core::APP_VERSION))
                .size(11.0)
                .color(egui::Color32::from_rgb(0x86, 0x99, 0xB6)),
        );
    });
}
