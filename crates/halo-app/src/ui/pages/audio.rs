//! 音效与音量页：音效模式（音乐/游戏/电影）+ 音量 0..16。
//!
//! 数值全部来自设备快照，不再是写死的 8；改动后由设备工作线程
//! 写命令 + 回读确认，回读结果再回到这里（计划 M2 验收）。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;
use halo_core::protocol::constants::{SoundMode, VOLUME_MAX};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "音效与音量", "音效模式 • 音量");

    let connected = controller.device().connected;
    let current_mode = controller.device().sound_mode;
    let current_volume = controller.device().volume.unwrap_or(0);
    let firmware = controller.device().firmware.clone();

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "音效模式", Some((state_label(connected), connected)));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(connected, |ui| {
                for mode in [SoundMode::Music, SoundMode::Game, SoundMode::Movie] {
                    let label = if current_mode == Some(mode) {
                        format!("● {}", mode.label())
                    } else {
                        mode.label().to_string()
                    };
                    if widgets::button(ui, &label) {
                        controller.set_sound_mode(mode);
                    }
                }
            });
        });
        if let Some(mode) = current_mode {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!("当前：{}", mode.label()))
                    .size(12.0)
                    .color(colors::MUTED),
            );
        }
    });

    ui.add_space(16.0);

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "音量", None);
        ui.add_space(8.0);
        let mut volume = current_volume as i64;
        let width = ui.available_width().min(420.0);
        let changed = ui
            .add_enabled_ui(connected, |ui| {
                widgets::slider(ui, &mut volume, 0..=VOLUME_MAX as i64, width)
            })
            .inner;
        if changed {
            controller.set_volume(volume.clamp(0, VOLUME_MAX as i64) as u8);
        }
        ui.label(
            egui::RichText::new(format!("{volume} / {VOLUME_MAX}"))
                .size(12.0)
                .color(colors::MUTED),
        );
        if let Some(version) = firmware {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("固件版本 {version}"))
                    .size(11.0)
                    .color(colors::MUTED),
            );
        }
    });
}

fn state_label(connected: bool) -> &'static str {
    if connected {
        "已连接"
    } else {
        "未连接"
    }
}
