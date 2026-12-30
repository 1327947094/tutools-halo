//! 运行日志页：环缓冲最近 2000 行，支持级别过滤、搜索、跟随、复制与清空。
//!
//! 日志是「看得见的不上报」：只写本机 halo.log（2 MB × 3 滚动），不做任何网络上报。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

/// 日志级别：优先看行首的 `[error]`/`[warn]`（logging facade 的小写格式），
/// 再兼容大写与手写中文（controller 的 `保存设置失败：…` 这类整句）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LogLevel {
    Info,
    Warn,
    Error,
}

fn classify(line: &str) -> LogLevel {
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("[error]")
        || line.contains("ERROR")
        || line.contains("失败")
        || line.contains("错误")
    {
        LogLevel::Error
    } else if lower.starts_with("[warn]") || line.contains("WARN") || line.contains("警告") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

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
    let follow_id = ui.id().with("log-follow");
    let mut follow = ui
        .data(|data| data.get_temp::<bool>(follow_id))
        .unwrap_or(true);
    let result_id = ui.id().with("log-result");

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

        ui.data_mut(|data| data.insert_temp(follow_id, follow));
        let filtered: Vec<&String> = lines
            .iter()
            .filter(|line| match level {
                1 => matches!(classify(line), LogLevel::Warn | LogLevel::Error),
                2 => classify(line) == LogLevel::Error,
                _ => true,
            })
            .filter(|line| query.is_empty() || line.contains(&query))
            .collect();

        ui.horizontal_wrapped(|ui| {
            widgets::muted(ui, &format!("{} / {} 行", filtered.len(), lines.len()));
            if let Some(dir) = controller.data_dir().map(|path| path.join("logs")) {
                let result = if widgets::small_button(ui, "导出筛选结果") {
                    export_log(&dir, &filtered)
                } else if widgets::small_button(ui, "打开日志目录") {
                    super::settings::open_directory(&dir).map(|_| "已打开日志目录".to_string())
                } else {
                    return;
                };
                ui.data_mut(|data| data.insert_temp(result_id, result.unwrap_or_else(|err| err)));
            }
        });
        if let Some(note) = ui.data(|data| data.get_temp::<String>(result_id)) {
            widgets::muted(ui, &note);
        }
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
                    let color = match classify(line) {
                        LogLevel::Error => colors::DANGER,
                        LogLevel::Warn => colors::ACCENT,
                        LogLevel::Info => colors::SOFT,
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(line.as_str())
                                .font(theme::number(12.0))
                                .color(color),
                        )
                        .wrap(),
                    );
                }
            });
    });
}

fn export_log(dir: &std::path::Path, lines: &[&String]) -> Result<String, String> {
    use std::io::Write;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let name = format!("halo-{stamp}.txt");
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut out = std::io::BufWriter::new(std::fs::File::create_new(dir.join(&name))?);
        for line in lines {
            writeln!(out, "{line}")?;
        }
        out.flush()
    };
    write()
        .map(|_| format!("已导出到日志目录 · {name}"))
        .map_err(|err| format!("导出失败 · {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facade_prefixes_map_to_levels() {
        assert_eq!(classify("[error] 连接失败"), LogLevel::Error);
        assert_eq!(classify("[warn] 重连中"), LogLevel::Warn);
        assert_eq!(classify("[info] 已连接"), LogLevel::Info);
    }

    #[test]
    fn chinese_failures_are_errors() {
        assert_eq!(
            classify("保存设置失败：配置错误：拒绝访问。（os error 5）"),
            LogLevel::Error
        );
        assert_eq!(
            classify("歌词下发失败：设备不支持所选文字布局"),
            LogLevel::Error
        );
        assert_eq!(classify("写入时遇到警告，稍后重试"), LogLevel::Warn);
    }

    #[test]
    fn legacy_uppercase_prefixes_still_work() {
        assert_eq!(classify("ERROR 旧格式"), LogLevel::Error);
        assert_eq!(classify("WARN 旧格式"), LogLevel::Warn);
    }

    #[test]
    fn plain_info_is_not_downgraded() {
        assert_eq!(
            classify("[info] 自动连接：selection_id=2D99:A160"),
            LogLevel::Info
        );
        assert_eq!(classify("设备在线，等待指令"), LogLevel::Info);
    }
}
