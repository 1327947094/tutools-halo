//! 运行日志页：环缓冲最近 2000 行，支持级别过滤、搜索、跟随、复制与清空。
//!
//! 日志是「看得见的不上报」：只写本机 halo.log（2 MB × 3 滚动），不做任何网络上报。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "运行日志", "最近 2000 行 · 本机 halo.log 2 MB × 3 滚动");

    let query_id = egui::Id::new("halo-log-query");
    let level_id = egui::Id::new("halo-log-level");
    let mut query = ui
        .memory(|memory| memory.data.get_temp::<String>(query_id))
        .unwrap_or_default();
    let mut level = ui
        .memory(|memory| memory.data.get_temp::<usize>(level_id))
        .unwrap_or(0);
    let mut follow = true;

    let ring = controller.ring().clone();
    let lines = ring.snapshot();

    widgets::panel(ui, |ui| {
        ui.horizontal(|ui| {
            let chip = if lines.is_empty() {
                ("空", Chip::Offline)
            } else {
                ("记录中", Chip::Online)
            };
            widgets::card_header(ui, "日志", Some(chip));
        });
        ui.add_space(theme::space::M);

        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut query)
                    .desired_width(220.0)
                    .hint_text("搜索关键词")
                    .font(theme::body(12.5)),
            );
            if response.changed() {
                ui.memory_mut(|memory| memory.data.insert_temp(query_id, query.clone()));
            }
            for (index, label) in ["全部", "警告", "错误"].iter().enumerate() {
                if widgets::choice_button(ui, label, level == index) {
                    level = index;
                    ui.memory_mut(|memory| memory.data.insert_temp(level_id, level));
                }
            }
            ui.checkbox(&mut follow, "跟随");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::small_button(ui, "清空") {
                    ring.clear();
                }
                if widgets::small_button(ui, "复制全部") {
                    let joined = lines.join("\n");
                    ui.ctx().copy_text(joined);
                }
            });
        });
        ui.add_space(theme::space::S);

        let filtered: Vec<&String> = lines
            .iter()
            .filter(|line| match level {
                1 => line.contains("WARN") || line.contains("ERROR"),
                2 => line.contains("ERROR"),
                _ => true,
            })
            .filter(|line| query.is_empty() || line.contains(&query))
            .collect();

        ui.label(
            egui::RichText::new(format!("{} / {} 行", filtered.len(), lines.len()))
                .font(theme::number(11.0))
                .color(colors::MUTED),
        );
        ui.add_space(theme::space::XS);

        let available = ui.available_height().max(320.0);
        egui::ScrollArea::vertical()
            .max_height(available)
            .auto_shrink([false, false])
            .stick_to_bottom(follow)
            .show(ui, |ui| {
                if filtered.is_empty() {
                    widgets::empty_state(ui, "没有匹配的日志", "换关键词或把级别切回「全部」");
                    return;
                }
                for line in &filtered {
                    let color = if line.contains("ERROR") {
                        colors::DANGER
                    } else if line.contains("WARN") {
                        colors::ACCENT
                    } else {
                        colors::SOFT
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(line.as_str())
                                .font(theme::number(11.5))
                                .color(color),
                        )
                        .wrap(),
                    );
                }
            });
    });
}
