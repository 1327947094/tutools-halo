//! 概览页：3 秒内回答「设备在不在、在放什么、灯是什么状态」。
//!
//! 布局（设计方向 §4）：中左 7/12 播放器卡 + 中右 5/12 设备卡，下通栏两行歌词预览。
//! 卡片内容由 widgets::panel 强制纵向布局，这是 B3 的修复点。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "概览", "设备 · 播放器 · 歌词");

    let available = ui.available_width();
    let gap = theme::PAGE_SPACING;
    let left = (available - gap) * 7.0 / 12.0;
    let right = (available - gap) - left;

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| player_panel(ui, controller),
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            egui::vec2(right, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| device_panel(ui, controller),
        );
    });

    ui.add_space(theme::PAGE_SPACING);
    lyrics_panel(ui, controller);
}

fn player_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    let view = controller.player().clone();
    let elapsed_ms = controller.player_view_at().elapsed().as_millis() as i64;
    let position = if view.playing && view.duration_ms > 0 {
        (view.position_ms + elapsed_ms).min(view.duration_ms)
    } else {
        view.position_ms
    };
    let has_track = view.has_track();

    widgets::panel(ui, |ui| {
        let chip = if view.playing {
            ("播放中", Chip::Online)
        } else if has_track {
            ("已暂停", Chip::Accent)
        } else {
            ("未连接播放器", Chip::Offline)
        };
        widgets::card_header(ui, "正在播放", Some(chip));
        ui.add_space(theme::space::L);

        if has_track {
            ui.horizontal_top(|ui| {
                cover(ui, 132.0);
                ui.add_space(theme::space::L);
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(view.display_title())
                                .font(theme::display(22.0))
                                .color(colors::TEXT),
                        )
                        .truncate(),
                    );
                    ui.add_space(theme::space::XS);
                    let artist = if view.artist.is_empty() {
                        "未知艺术家".to_string()
                    } else {
                        view.artist.clone()
                    };
                    ui.label(egui::RichText::new(artist).size(14.0).color(colors::SOFT));
                    if !view.album.is_empty() {
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(view.album.clone())
                                    .size(12.0)
                                    .color(colors::MUTED),
                            )
                            .truncate(),
                        );
                    }
                    ui.add_space(theme::space::S);
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {}",
                            status_label(view.status),
                            if controller.device().connected {
                                "歌词同步中"
                            } else {
                                "设备未连接"
                            }
                        ))
                        .size(12.0)
                        .color(colors::MUTED),
                    );
                });
            });
        } else {
            widgets::empty_state(
                ui,
                "未检测到播放器",
                "到「歌词」页切换来源，或先播放一首歌",
            );
        }

        ui.add_space(theme::space::L);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format_time(position))
                    .font(theme::number(12.0))
                    .color(colors::MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format_time(view.duration_ms))
                        .font(theme::number(12.0))
                        .color(colors::MUTED),
                );
            });
        });
        if let Some(target) = widgets::media_progress(ui, position, view.duration_ms) {
            controller.player_seek(target);
        }
        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(has_track, |ui| {
                if widgets::button(ui, "上一首") {
                    controller.player_previous();
                }
                if widgets::primary_button(ui, if view.playing { "暂停" } else { "播放" }) {
                    controller.player_play_pause();
                }
                if widgets::button(ui, "下一首") {
                    controller.player_next();
                }
            });
        });
        if let Some(error) = view.error.as_deref() {
            ui.add_space(theme::space::M);
            widgets::inline_error(ui, error);
        }
    });
}

/// 封面位：真实封面管线（F07）接入前先画品牌占位块。
fn cover(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS + 2.0),
        colors::RAISED,
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS + 2.0),
        theme::hairline(),
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "♪",
        theme::display(34.0),
        colors::MUTED,
    );
}

fn device_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    let connected = controller.device().connected;
    let detail = controller.device().detail_text.clone();
    let devices = controller.device().devices.clone();
    let selected = controller.device().selected.clone();
    let firmware = controller.device().firmware.clone();
    let volume = controller.device().volume;
    let mode = controller.device().sound_mode;
    let error = controller.device().last_error.clone();
    let playing = controller.player().playing;

    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "Halo PixelBar", Some(chip));
        ui.add_space(theme::space::L);

        widgets::led_strip(ui, 104.0, connected, playing);
        ui.add_space(theme::space::L);

        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width() * 0.5, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    widgets::section_label(ui, "音量");
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(
                                volume.map(|value| value.to_string()).unwrap_or_else(|| "—".to_string()),
                            )
                            .font(theme::number(30.0))
                            .color(if connected { colors::TEXT } else { colors::MUTED }),
                        );
                        ui.label(
                            egui::RichText::new("/ 16")
                                .font(theme::number(12.0))
                                .color(colors::MUTED),
                        );
                    });
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    widgets::section_label(ui, "音效模式");
                    ui.label(
                        egui::RichText::new(mode.map(|mode| mode.label()).unwrap_or("—"))
                            .size(16.0)
                            .color(if connected { colors::SOFT } else { colors::MUTED }),
                    );
                },
            );
        });

        ui.add_space(theme::space::S);
        widgets::separator(ui);
        widgets::key_value_row(ui, "固件", firmware.as_deref().unwrap_or("—"));
        ui.add_space(2.0);
        widgets::muted(ui, detail.as_str());

        // 设备选择：条目文本 = 型号 + 序列号，selection_id 才是身份。
        ui.add_space(theme::space::M);
        let current = selected
            .as_deref()
            .and_then(|id| devices.iter().find(|entry| entry.selection_id == id))
            .map(|entry| entry.label.clone())
            .unwrap_or_else(|| {
                if devices.is_empty() {
                    "尚未扫描到音响".to_string()
                } else {
                    "选择音响".to_string()
                }
            });
        egui::ComboBox::from_id_salt("device-combo")
            .selected_text(egui::RichText::new(current).size(13.0).color(colors::SOFT))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for entry in &devices {
                    let picked = selected.as_deref() == Some(entry.selection_id.as_str());
                    if ui.selectable_label(picked, entry.label.clone()).clicked() {
                        controller.connect_device(&entry.selection_id);
                    }
                }
                if devices.is_empty() {
                    ui.label(
                        egui::RichText::new("没有发现 Halo HID 接口")
                            .size(12.0)
                            .color(colors::MUTED),
                    );
                }
            });

        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            if connected {
                if widgets::danger_button(ui, "断开设备") {
                    controller.toggle_connection();
                }
            } else if widgets::primary_button(ui, "连接设备") {
                controller.toggle_connection();
            }
            if widgets::button(ui, "扫描") {
                controller.scan_devices();
            }
            if widgets::button(ui, "刷新") {
                controller.refresh_device();
            }
        });

        ui.add_space(theme::space::M);
        widgets::separator(ui);
        ui.horizontal(|ui| {
            let mut enabled = controller.settings().lyrics.sync_enabled;
            if widgets::checkbox(ui, &mut enabled, "歌词同步控制") {
                controller.set_sync_enabled(enabled);
            }
        });

        if let Some(error) = error {
            ui.add_space(theme::space::S);
            widgets::inline_error(ui, &error);
        }
    });
}

fn lyrics_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    let view = controller.player().clone();
    let sent = controller.device().lyric_text.clone();

    widgets::panel(ui, |ui| {
        let chip = if sent.is_some() {
            ("已下发到设备", Chip::Online)
        } else {
            ("尚未下发", Chip::Offline)
        };
        widgets::card_header(ui, "歌词预览", Some(chip));
        ui.add_space(theme::space::M);

        let current = if view.current_text.is_empty() {
            "等待歌词…".to_string()
        } else {
            view.current_text.clone()
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(current)
                    .font(theme::display(20.0))
                    .color(colors::TEXT),
            )
            .truncate(),
        );
        ui.add_space(theme::space::XS);
        let next = if view.next_text.is_empty() {
            "（没有下一行）".to_string()
        } else {
            view.next_text.clone()
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!("下一行  {next}"))
                    .size(13.0)
                    .color(colors::MUTED),
            )
            .truncate(),
        );

        if let Some(text) = sent {
            ui.add_space(theme::space::S);
            ui.label(
                egui::RichText::new(format!("屏幕当前：{text}"))
                    .size(12.0)
                    .color(colors::SUCCESS),
            );
        }
    });
}

fn status_label(status: halo_players::PlaybackStatus) -> &'static str {
    match status {
        halo_players::PlaybackStatus::Playing => "播放中",
        halo_players::PlaybackStatus::Paused => "已暂停",
        halo_players::PlaybackStatus::Stopped => "已停止",
        halo_players::PlaybackStatus::Unavailable => "未检测到播放器",
    }
}

fn format_time(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}
