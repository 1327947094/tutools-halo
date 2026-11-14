//! 运行日志页：实时滚动 + 清空。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "运行日志", "实时滚动");

    widgets::glass_card(ui, false, |ui| {
        ui.horizontal(|ui| {
            widgets::card_title(ui, "日志", None);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, "清空") {
                    controller.ring().clear();
                }
            });
        });
        ui.add_space(8.0);
        let lines = controller.ring().snapshot();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .max_height(420.0)
            .show(ui, |ui| {
                if lines.is_empty() {
                    ui.label(egui::RichText::new("暂无日志").size(12.0).color(colors::MUTED));
                }
                for line in lines {
                    ui.label(
                        egui::RichText::new(line)
                            .size(11.0)
                            .family(egui::FontFamily::Monospace)
                            .color(colors::SOFT),
                    );
                }
            });
    });
}
