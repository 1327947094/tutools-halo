//! 7 个页面：概览、音效与音量、歌词、屏幕、灯光、设置与诊断、运行日志。

pub mod audio;
pub mod lighting;
pub mod logs;
pub mod lyrics;
pub mod overview;
pub mod screen;
pub mod settings;

use eframe::egui;

use crate::ui::theme::colors;

/// 页面标题行（25px/700）。
pub fn page_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(
        egui::RichText::new(title)
            .size(25.0)
            .color(colors::TEXT)
            .strong(),
    );
    if !subtitle.is_empty() {
        ui.label(egui::RichText::new(subtitle).size(12.0).color(colors::MUTED));
    }
    ui.add_space(10.0);
}
