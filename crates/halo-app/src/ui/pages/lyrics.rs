//! 歌词页：真实 LRC 时间轴 + 当前行高亮 + 来源 / 布局 / 颜色 / 延迟 / 同步。
//!
//! 时间轴自动滚动只在**行号变化**时触发，避免和用户手动滚动打架（旧实现的行为保留）。

use std::path::PathBuf;

use eframe::egui;

use halo_core::protocol::constants::{TextColor, TextLayout};
use halo_players::registry::PLAYER_OPTIONS;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "歌词", "LRC 时间轴 · 来源 · 显示效果");

    let view = controller.player().clone();
    widgets::columns(ui, &[7.0, 5.0], theme::PAGE_SPACING, |columns| {
        timeline_card(&mut columns[0], controller, &view);
        display_card(&mut columns[1], controller);
    });
}

fn timeline_card(
    ui: &mut egui::Ui,
    controller: &HaloController,
    view: &crate::player_worker::PlayerView,
) {
    let line_count = view.document.lines.len();
    widgets::panel(ui, |ui| {
        let subtitle = format!("{line_count} 行");
        let chip = if line_count == 0 {
            ("等待歌词", Chip::Offline)
        } else {
            (subtitle.as_str(), Chip::Accent)
        };
        widgets::card_header(ui, "时间轴", Some(chip));
        ui.add_space(theme::space::M);

        if line_count == 0 {
            let key = controller.settings().lyrics.source.clone();
            let remaining = ui.available_height();
            ui.add_space((remaining * 0.16).max(0.0));
            ui.vertical_centered(|ui| {
                crate::player_icons::player_mark(ui, &key, 64.0);
                ui.add_space(theme::space::M);
                ui.label(
                    egui::RichText::new("还没在播放")
                    .size(14.0)
                    .color(colors::SOFT),
                );
                ui.add_space(theme::space::XS);
                ui.label(
                    egui::RichText::new("打开播放器播放一首歌，或把 .lrc 放进歌词目录")
                        .size(12.0)
                        .color(colors::MUTED),
                );
            });
            return;
        }

        let auto_scroll_id = egui::Id::new("halo-lyrics-autoscroll");
        let last_index = ui.memory(|memory| memory.data.get_temp::<i64>(auto_scroll_id));

        egui::ScrollArea::vertical()
            .max_height(470.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, line) in view.document.lines.iter().enumerate() {
                    let index = index as i64;
                    let active = view.line_index == index;
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 26.0),
                        egui::Sense::hover(),
                    );
                    let painter = ui.painter();
                    if active {
                        painter.rect_filled(
                            rect,
                            egui::Rounding::same(8.0),
                            colors::RAISED,
                        );
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(rect.left(), rect.top() + 5.0),
                                egui::vec2(2.0, rect.height() - 10.0),
                            ),
                            egui::Rounding::same(1.0),
                            colors::ACCENT,
                        );
                    }
                    painter.text(
                        egui::pos2(rect.left() + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        format_time(line.start_ms),
                        theme::number(11.0),
                        if active { colors::ACCENT } else { colors::MUTED },
                    );
                    let clipped = painter.with_clip_rect(egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 64.0, rect.top()),
                        rect.max,
                    ));
                    clipped.text(
                        egui::pos2(rect.left() + 64.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &line.text,
                        theme::body(if active { 14.5 } else { 13.0 }),
                        if active {
                            colors::TEXT
                        } else if index < view.line_index {
                            colors::MUTED
                        } else {
                            colors::SOFT
                        },
                    );
                    if active && last_index != Some(index) {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                }
            });

        if last_index != Some(view.line_index) {
            ui.memory_mut(|memory| {
                memory.data.insert_temp(auto_scroll_id, view.line_index);
            });
        }
    });
}

fn display_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    // 先抄出设置，避免闭包里与 &mut controller 抢借用。
    let source_key = controller.settings().lyrics.source.clone();
    let source_label = PLAYER_OPTIONS
        .iter()
        .find(|option| option.key == source_key)
        .map(|option| option.label)
        .unwrap_or("内置演示");
    let current_layout =
        TextLayout::parse(&controller.settings().device.text_layout).unwrap_or(TextLayout::Center);
    let current_color = settings_color(controller);
    let directories: Vec<String> = controller.settings().lyrics.lrc_directories.clone();
    let sync_enabled = controller.settings().lyrics.sync_enabled;
    let offset_ms = controller.settings().lyrics.offset_ms;
    let view = controller.player().clone();
    let playing = view.playing;
    let has_track = view.has_track();
    let line_index = view.line_index;
    let line_total = view.document.lines.len();

    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "显示设置", None);
        ui.add_space(theme::space::M);

        widgets::section_label(ui, "来源");
        egui::ComboBox::from_id_salt("lyrics-source")
            .selected_text(egui::RichText::new(source_label).size(13.0).color(colors::SOFT))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for option in PLAYER_OPTIONS {
                    let picked = option.key == source_key;
                    if ui.selectable_label(picked, option.label).clicked() {
                        controller.select_player(option.key);
                    }
                }
            });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字效果");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for layout in TextLayout::ALL {
                if widgets::choice_button(ui, layout_label(layout), layout == current_layout) {
                    controller.set_text_layout(layout);
                }
            }
        });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字颜色");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for color in [
                TextColor::White,
                TextColor::Red,
                TextColor::Green,
                TextColor::Blue,
                TextColor::Yellow,
                TextColor::Cyan,
                TextColor::Magenta,
            ] {
                if color_swatch(ui, color, color == current_color) {
                    controller.set_text_color(color);
                }
            }
        });

        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            widgets::section_label(ui, "歌词延迟");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{offset_ms:+} ms"))
                        .font(theme::number(11.0))
                        .color(colors::MUTED),
                );
            });
        });
        let mut offset = offset_ms;
        if widgets::slider(ui, &mut offset, -10_000..=10_000, ui.available_width()) {
            controller.set_lyric_offset(offset);
        }
        ui.horizontal(|ui| {
            if widgets::small_button(ui, "−500") {
                controller.set_lyric_offset((offset_ms - 500).clamp(-10_000, 10_000));
            }
            if widgets::small_button(ui, "0") {
                controller.set_lyric_offset(0);
            }
            if widgets::small_button(ui, "+500") {
                controller.set_lyric_offset((offset_ms + 500).clamp(-10_000, 10_000));
            }
        });

        ui.add_space(theme::space::S);
        let mut sync = sync_enabled;
        if widgets::checkbox(ui, &mut sync, "同步控制启用（暂停/播放交给应用）") {
            controller.set_sync_enabled(sync);
        }

        ui.add_space(theme::space::M);
        widgets::separator(ui);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(has_track, |ui| {
                if widgets::button(ui, "上一首") {
                    controller.player_previous();
                }
                if widgets::primary_button(ui, if playing { "暂停" } else { "播放" }) {
                    controller.player_play_pause();
                }
                if widgets::button(ui, "下一首") {
                    controller.player_next();
                }
            });
        });

        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            widgets::section_label(ui, "歌词目录");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{line_index}/{line_total}"))
                        .font(theme::number(11.0))
                        .color(colors::MUTED),
                );
            });
        });
        if directories.is_empty() {
            widgets::muted(ui, "尚未设置（设置页可添加）");
        } else {
            for directory in directories.iter().take(4) {
                widgets::muted(ui, &PathBuf::from(directory).display().to_string());
            }
        }

        // F08 手选 LRC：手动文档优先级最高，选中后屏蔽目录匹配与播放器内嵌。
        ui.add_space(theme::space::M);
        widgets::section_label(ui, "手动歌词");
        ui.add_space(theme::space::XS);
        ui.horizontal(|ui| {
            if widgets::primary_button(ui, "选择本地 LRC") {
                // 模态对话框阻塞本帧；取消 / 失败都只是 None，没有任何副作用。
                if let Some(path) = crate::lrc_picker::open_lrc_dialog() {
                    let _ = controller.load_manual_lrc(path);
                }
            }
            ui.add_enabled_ui(controller.manual_lrc_path().is_some(), |ui| {
                if widgets::button(ui, "恢复自动匹配") {
                    controller.clear_manual_lrc();
                }
            });
        });
        ui.add_space(theme::space::XS);
        let manual_label = crate::lrc_picker::manual_status(controller.manual_lrc_path());
        let manual_response = ui.label(
            egui::RichText::new(manual_label)
                .font(theme::body(12.0))
                .color(colors::SOFT),
        );
        if let Some(path) = controller.manual_lrc_path() {
            manual_response.on_hover_text(path.display().to_string());
        }
        if let Some(message) = controller.manual_lrc_error() {
            ui.add_space(theme::space::S);
            widgets::inline_error(ui, message);
        }

        if let Some(error) = view.error {
            ui.add_space(theme::space::S);
            widgets::inline_error(ui, &error);
        }
    });
}

fn color_swatch(ui: &mut egui::Ui, color: TextColor, selected: bool) -> bool {
    let font = theme::body(12.5);
    let label = color_label(color);
    let width = 28.0 + widgets::measure(ui, label, &font);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    if response.clicked() {
        response.request_focus();
    }
    let (red, green, blue) = color.rgb();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            colors::with_alpha(colors::ACCENT, 18)
        } else {
            colors::TRANSPARENT
        },
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            egui::Stroke::new(1.0_f32, colors::ACCENT)
        } else {
            theme::hairline()
        },
    );
    painter.circle_filled(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        4.5,
        egui::Color32::from_rgb(red, green, blue),
    );
    painter.text(
        egui::pos2(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        if selected { colors::ACCENT } else { colors::SOFT },
    );
    response.clicked()
}

fn settings_color(controller: &HaloController) -> TextColor {
    match controller
        .settings()
        .device
        .text_color
        .to_ascii_lowercase()
        .as_str()
    {
        "red" => TextColor::Red,
        "green" => TextColor::Green,
        "blue" => TextColor::Blue,
        "yellow" => TextColor::Yellow,
        "cyan" => TextColor::Cyan,
        "magenta" => TextColor::Magenta,
        _ => TextColor::White,
    }
}

fn layout_label(layout: TextLayout) -> &'static str {
    match layout {
        TextLayout::Left => "左对齐",
        TextLayout::Center => "居中",
        TextLayout::Right => "右对齐",
        TextLayout::Stretch => "两端对齐",
        TextLayout::ScrollLeftToRight => "滚动 L→R",
        TextLayout::ScrollRightToLeft => "滚动 R→L",
        TextLayout::VerticalSwitch => "上下切换",
    }
}

fn color_label(color: TextColor) -> &'static str {
    match color {
        TextColor::White => "白",
        TextColor::Red => "红",
        TextColor::Green => "绿",
        TextColor::Blue => "蓝",
        TextColor::Yellow => "黄",
        TextColor::Cyan => "青",
        TextColor::Magenta => "品红",
    }
}

fn format_time(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}
