//! 歌词页：真实 LRC 时间轴 + 当前行高亮 + 来源/布局/颜色/延迟/同步。

use std::path::PathBuf;

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;
use halo_core::protocol::constants::{TextColor, TextLayout};
use halo_players::registry::PLAYER_OPTIONS;

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "歌词", "LRC 时间轴 • 来源 • 显示效果");

    let view = controller.player().clone();
    let width = ui.available_width();
    let gap = 16.0;
    let left = (width - gap) * 0.55;

    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(left, 0.0), |ui| {
            timeline_card(ui, &view);
        });
        ui.add_space(gap);
        ui.allocate_ui(egui::vec2(ui.available_width(), 0.0), |ui| {
            display_card(ui, controller, &view);
        });
    });
}

/// 时间轴：当前行高亮 + 自动滚动（只在行变化时滚，避免和用户的手动滚动打架）。
fn timeline_card(ui: &mut egui::Ui, view: &crate::player_worker::PlayerView) {
    widgets::glass_card(ui, false, |ui| {
        let subtitle = format!("{} 行", view.document.lines.len());
        widgets::card_title(
            ui,
            "时间轴",
            Some((&subtitle, !view.document.lines.is_empty())),
        );
        ui.add_space(8.0);

        if view.document.lines.is_empty() {
            ui.label(
                egui::RichText::new(
                    "当前来源还没有歌词。\n\n内置演示自带一份；洛雪会通过 /lyric-all 取歌词；\n也可以把 .lrc 文件放进设置里的歌词目录。",
                )
                .size(13.0)
                .color(colors::MUTED),
            );
            return;
        }

        let auto_scroll_id = egui::Id::new("halo-lyrics-autoscroll");
        let last_index = ui
            .memory(|memory| memory.data.get_temp::<i64>(auto_scroll_id));

        egui::ScrollArea::vertical()
            .max_height(420.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, line) in view.document.lines.iter().enumerate() {
                    let index = index as i64;
                    let active = view.line_index == index;
                    let row = ui
                        .horizontal(|ui| {
                            let seconds = line.start_ms.max(0) / 1000;
                            ui.label(
                                egui::RichText::new(format!(
                                    "{:02}:{:02}",
                                    seconds / 60,
                                    seconds % 60
                                ))
                                .size(11.0)
                                .color(if active { colors::CYAN } else { colors::MUTED }),
                            );
                            let text = egui::RichText::new(line.text.clone()).size(if active {
                                15.0
                            } else {
                                13.0
                            });
                            ui.label(if active {
                                text.color(colors::CYAN).strong()
                            } else {
                                text.color(colors::SOFT)
                            });
                        })
                        .response;
                    if active && last_index != Some(index) {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                }
            });

        if last_index != Some(view.line_index) {
            ui.memory_mut(|memory| memory.data.insert_temp(auto_scroll_id, view.line_index));
        }
    });
}

fn display_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    view: &crate::player_worker::PlayerView,
) {
    // 先把要用的设置抄出来，避免在闭包里和 &mut controller 抢借用。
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
    let playing = view.playing;
    let has_track = view.has_track();

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "显示设置", None);
        ui.add_space(8.0);

        widgets::soft(ui, "来源");
        egui::ComboBox::from_id_salt("lyrics-source")
            .selected_text(egui::RichText::new(source_label).size(13.0).color(colors::SOFT))
            .width(ui.available_width().min(240.0))
            .show_ui(ui, |ui| {
                for option in PLAYER_OPTIONS {
                    let picked = option.key == source_key;
                    if ui.selectable_label(picked, option.label).clicked() {
                        controller.select_player(option.key);
                    }
                }
            });

        ui.add_space(10.0);
        widgets::soft(ui, "文字效果");
        ui.horizontal_wrapped(|ui| {
            for layout in TextLayout::ALL {
                let label = if layout == current_layout {
                    format!("· {}", layout_label(layout))
                } else {
                    layout_label(layout).to_string()
                };
                if widgets::button(ui, &label) {
                    controller.set_text_layout(layout);
                }
            }
        });

        ui.add_space(10.0);
        widgets::soft(ui, "文字颜色");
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
                let (red, green, blue) = color.rgb();
                let picked = color == current_color;
                let label = if picked {
                    format!("· {}", color_label(color))
                } else {
                    color_label(color).to_string()
                };
                let _ = (red, green, blue);
                if widgets::button(ui, &label) {
                    controller.set_text_color(color);
                }
            }
        });

        ui.add_space(12.0);
        widgets::soft(ui, "歌词延迟（±10 s）");
        let mut offset = offset_ms;
        if widgets::slider(ui, &mut offset, -10_000..=10_000, 300.0) {
            controller.set_lyric_offset(offset);
        }
        ui.label(
            egui::RichText::new(format!("{offset} ms"))
                .size(11.0)
                .color(colors::MUTED),
        );

        ui.add_space(10.0);
        let mut sync = sync_enabled;
        if widgets::checkbox(ui, &mut sync, "同步控制启用") {
            controller.set_sync_enabled(sync);
        }

        ui.add_space(12.0);
        widgets::soft(ui, "播放控制");
        ui.horizontal(|ui| {
            ui.add_enabled_ui(has_track, |ui| {
                if widgets::button(ui, "上一首") {
                    controller.player_previous();
                }
                if widgets::button(ui, if playing { "暂停" } else { "播放" }) {
                    controller.player_play_pause();
                }
                if widgets::button(ui, "下一首") {
                    controller.player_next();
                }
            });
        });

        ui.add_space(12.0);
        widgets::soft(ui, "歌词目录");
        if directories.is_empty() {
            ui.label(
                egui::RichText::new("尚未设置（设置页可添加）")
                    .size(11.0)
                    .color(colors::MUTED),
            );
        } else {
            for directory in directories.iter().take(4) {
                ui.label(
                    egui::RichText::new(PathBuf::from(directory).display().to_string())
                        .size(11.0)
                        .color(colors::MUTED),
                );
            }
        }
    });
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
        TextLayout::ScrollLeftToRight => "右→左滚动",
        TextLayout::ScrollRightToLeft => "左→右滚动",
        TextLayout::VerticalSwitch => "上下切换",
    }
}

fn color_label(color: TextColor) -> &'static str {
    match color {
        TextColor::White => "白色",
        TextColor::Red => "红色",
        TextColor::Green => "绿色",
        TextColor::Blue => "蓝色",
        TextColor::Yellow => "黄色",
        TextColor::Cyan => "青色",
        TextColor::Magenta => "品红",
    }
}
