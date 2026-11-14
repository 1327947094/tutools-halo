//! 7 个页面：概览、音效与音量、歌词、屏幕、灯光、设置与诊断、运行日志。

pub mod audio;
pub mod lighting;
pub mod logs;
pub mod lyrics;
pub mod overview;
pub mod scene_library;
pub mod screen;
pub mod settings;

use eframe::egui;

use crate::ui::theme::{self, colors};

/// 页面标题行：展示字 26 + 13 px 副标题。
pub fn page_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(title)
                    .font(theme::display(26.0))
                    .color(colors::TEXT),
            );
            if !subtitle.is_empty() {
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(subtitle)
                        .size(13.0)
                        .color(colors::SOFT),
                );
            }
        });
    });
    ui.add_space(theme::space::XL);
}
