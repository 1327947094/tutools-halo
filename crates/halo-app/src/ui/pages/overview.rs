//! 概览页：播放器卡 + 设备卡 + 歌词预览 + 进度条。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "概览", "播放器 • 设备 • 歌词");

    let available = ui.available_width();
    let gap = 16.0;
    let device_width = (available - gap) * 5.0 / 12.0;
    let player_width = (available - gap) * 7.0 / 12.0;

    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(player_width, 0.0), |ui| {
            player_card(ui, controller);
            ui.add_space(16.0);
            lyrics_preview_card(ui, controller);
        });
        ui.add_space(gap);
        ui.allocate_ui(egui::vec2(device_width, 0.0), |ui| {
            device_card(ui, controller);
        });
    });
}

/// 播放器卡：标题/歌手/进度/封面位 + 三个真按钮。
///
/// 快照来自播放器线程（100 ms 一次），进度条在两次采样之间用「快照落地时刻」外推，
/// 否则播放中会看到进度每 100 ms 跳一下。
fn player_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    let view = controller.player().clone();
    let elapsed_ms = controller.player_view_at().elapsed().as_millis() as i64;
    let position = if view.playing && view.duration_ms > 0 {
        (view.position_ms + elapsed_ms).min(view.duration_ms)
    } else {
        view.position_ms
    };

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "正在播放", Some((&view.player_label, view.playing)));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            // 封面位：本轮只画品牌字标（封面管线在后续里程碑）。
            let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 120.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, egui::Rounding::same(14.0), colors::PANEL_ALT);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "♪",
                egui::FontId::proportional(42.0),
                colors::PURPLE,
            );
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(view.display_title())
                        .size(20.0)
                        .color(colors::TEXT)
                        .strong(),
                );
                let artist = if view.artist.is_empty() {
                    "—".to_string()
                } else {
                    view.artist.clone()
                };
                ui.label(egui::RichText::new(artist).size(13.0).color(colors::SOFT));
                if !view.album.is_empty() {
                    ui.label(
                        egui::RichText::new(view.album.clone())
                            .size(11.0)
                            .color(colors::MUTED),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {}",
                        status_label(view.status),
                        controller.status()
                    ))
                    .size(12.0)
                    .color(colors::MUTED),
                );
            });
        });

        ui.add_space(14.0);
        // 进度条可点击/拖拽跳转（走适配器的 seek，不是伪造位置）。
        if let Some(target) = progress_bar(ui, position, view.duration_ms) {
            controller.player_seek(target);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(view.has_track(), |ui| {
                if widgets::button(ui, "上一首") {
                    controller.player_previous();
                }
                if widgets::button(ui, if view.playing { "暂停" } else { "播放" }) {
                    controller.player_play_pause();
                }
                if widgets::button(ui, "下一首") {
                    controller.player_next();
                }
            });
        });
        if let Some(error) = &view.error {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(error.clone())
                    .size(11.0)
                    .color(colors::WARNING),
            );
        }
    });
}

fn status_label(status: halo_players::PlaybackStatus) -> &'static str {
    if status.is_playing() {
        "播放中"
    } else {
        match status {
            halo_players::PlaybackStatus::Paused => "已暂停",
            halo_players::PlaybackStatus::Stopped => "已停止",
            halo_players::PlaybackStatus::Unavailable => "未检测到播放器",
            halo_players::PlaybackStatus::Playing => "播放中",
        }
    }
}

/// 进度条：6 px 轨道 + 青色填充 + 左右时间文本。
///
/// 返回点击/拖拽落点对应的目标毫秒数（调用方决定要不要 seek）。
fn progress_bar(ui: &mut egui::Ui, position_ms: i64, duration_ms: i64) -> Option<u64> {
    let ratio = if duration_ms > 0 {
        (position_ms as f32 / duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let width = ui.available_width().max(60.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 8.0), egui::Sense::click_and_drag());
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 6.0));
    ui.painter().rect_filled(
        track,
        egui::Rounding::same(3.0),
        egui::Color32::from_rgb(0x20, 0x36, 0x53),
    );
    if ratio > 0.0 {
        let filled = egui::Rect::from_min_size(
            track.min,
            egui::vec2(track.width() * ratio, track.height()),
        );
        ui.painter()
            .rect_filled(filled, egui::Rounding::same(3.0), colors::CYAN);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format_time(position_ms))
                .size(11.0)
                .color(colors::MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format_time(duration_ms))
                    .size(11.0)
                    .color(colors::MUTED),
            );
        });
    });

    if duration_ms > 0 && (response.clicked() || response.dragged()) {
        if let Some(pointer) = response.interact_pointer_pos() {
            let ratio = ((pointer.x - track.min.x) / track.width()).clamp(0.0, 1.0);
            return Some((ratio as f64 * duration_ms as f64) as u64);
        }
    }
    None
}

fn format_time(milliseconds: i64) -> String {
    let seconds = (milliseconds.max(0)) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn lyrics_preview_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    let view = controller.player().clone();
    let sent = controller.device().lyric_text.clone();
    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "歌词预览", None);
        ui.add_space(10.0);
        let current = if view.current_text.is_empty() {
            "等待歌词…".to_string()
        } else {
            view.current_text.clone()
        };
        ui.label(
            egui::RichText::new(current)
                .size(22.0)
                .color(colors::TEXT)
                .strong(),
        );
        let next = if view.next_text.is_empty() {
            "（没有下一行）".to_string()
        } else {
            view.next_text.clone()
        };
        ui.label(
            egui::RichText::new(format!("下一行  {next}"))
                .size(13.0)
                .color(colors::MUTED),
        );
        ui.add_space(8.0);
        // 「设备侧确认」：这一行来自设备线程回传，证明写真的落地了，而不只是算出来。
        match sent {
            Some(text) => ui.label(
                egui::RichText::new(format!("已下发到设备：{text}"))
                    .size(11.0)
                    .color(colors::GREEN),
            ),
            None => ui.label(
                egui::RichText::new("尚未下发到设备")
                    .size(11.0)
                    .color(colors::MUTED),
            ),
        };
    });
}

/// 设备卡：控件树与文案严格按计划 §1.5 还原。
fn device_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    let connected = controller.device().connected;
    let status_text = controller.device().status_text.clone();
    let detail_text = controller.device().detail_text.clone();
    let devices = controller.device().devices.clone();
    let selected = controller.device().selected.clone();
    let product_id = controller.device().product_id;
    let firmware = controller.device().firmware.clone();

    widgets::glass_card(ui, true, |ui| {
        widgets::card_title(ui, "Halo PixelBar", Some((&status_text, connected)));
        ui.add_space(6.0);
        widgets::pixel_bar_preview(ui, 170.0, connected);
        ui.add_space(10.0);

        // 下拉框：条目文本 = display_label，data = selection_id（计划 §1.5 第 3 行）。
        let current = selected
            .as_deref()
            .and_then(|id| devices.iter().find(|entry| entry.selection_id == id))
            .map(|entry| entry.label.clone())
            .unwrap_or_else(|| {
                if connected {
                    detail_text.clone()
                } else {
                    "扫描并选择音响".to_string()
                }
            });
        egui::ComboBox::from_id_salt("device-combo")
            .selected_text(egui::RichText::new(current).size(13.0).color(colors::SOFT))
            .width(ui.available_width().min(260.0))
            .show_ui(ui, |ui| {
                for entry in &devices {
                    let picked = selected.as_deref() == Some(entry.selection_id.as_str());
                    if ui.selectable_label(picked, entry.label.clone()).clicked() {
                        controller.connect_device(&entry.selection_id);
                    }
                }
                if devices.is_empty() {
                    ui.label(
                        egui::RichText::new("尚未扫描到音响")
                            .size(12.0)
                            .color(colors::MUTED),
                    );
                }
            });

        ui.add_space(6.0);
        // 第一行：VID / PID 取设备回来的值，没有才回落到设置（计划 §1.5）。
        let vid = halo_core::protocol::constants::EDIFIER_VID;
        let pid = product_id.unwrap_or(halo_core::protocol::constants::model::PIXELBAR_PRO);
        ui.label(
            egui::RichText::new(format!("VID {vid:04X} · PID {pid:04X}"))
                .size(12.0)
                .color(colors::SOFT),
        );
        ui.label(
            egui::RichText::new(detail_text)
                .size(12.0)
                .color(colors::SOFT),
        );
        if let Some(version) = firmware {
            ui.label(
                egui::RichText::new(format!("固件 {version}"))
                    .size(11.0)
                    .color(colors::MUTED),
            );
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let clicked = if connected {
                widgets::danger_button(ui, "断开设备")
            } else {
                widgets::primary_button(ui, "连接设备")
            };
            if clicked {
                controller.toggle_connection();
            }
            if widgets::button(ui, "扫描") {
                controller.scan_devices();
            }
            if widgets::button(ui, "刷新") {
                controller.refresh_device();
            }
        });

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            widgets::section(ui, "同步控制");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut enabled = controller.settings().lyrics.sync_enabled;
                if widgets::checkbox(ui, &mut enabled, "启用") {
                    controller.set_sync_enabled(enabled);
                }
            });
        });

        if let Some(error) = controller.device().last_error.clone() {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(error)
                    .size(11.0)
                    .color(colors::WARNING),
            );
        }
    });
}
