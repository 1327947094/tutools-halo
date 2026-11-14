//! 音效与音量页：设备音量 0–16 与三种音效模式。
//!
//! 设备安静/活动是设备本体的状态，与系统音量无关；夜间验收期间音量必须保持 0。

use eframe::egui;

use halo_core::protocol::constants::{model, SoundMode};

use crate::artwork;
use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "音效与音量", "音量与音效由音响本体执行，与系统音量无关");

    let connected = controller.device().connected;
    let volume = controller.device().volume;
    let mode = controller.device().sound_mode;

    let gap = theme::PAGE_SPACING;
    let left = (ui.available_width() - gap) * 7.0 / 12.0;
    let right = (ui.available_width() - gap) - left;

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| volume_card(ui, controller, connected, volume),
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            egui::vec2(right, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| mode_card(ui, controller, connected, mode),
        );
    });

    ui.add_space(theme::PAGE_SPACING);
    info_card(ui, controller);
}

fn volume_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    connected: bool,
    volume: Option<u8>,
) {
    let view = controller.player().clone();
    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "音量", Some(chip));
        ui.add_space(theme::space::L);

        if view.has_track() {
            current_track(ui, &view);
            ui.add_space(theme::space::M);
            ui.add_space(theme::space::S);
        }

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(
                    volume
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "—".to_string()),
                )
                .font(theme::number(56.0))
                .color(if connected { colors::TEXT } else { colors::MUTED }),
            );
            ui.label(
                egui::RichText::new("/ 16")
                    .font(theme::number(13.0))
                    .color(colors::MUTED),
            );
        });
        ui.add_space(theme::space::S);

        let mut level = volume.map(|value| value as i64).unwrap_or(0);
        let changed = ui
            .add_enabled_ui(connected, |ui| {
                widgets::slider(ui, &mut level, 0..=16, ui.available_width())
            })
            .inner;
        if changed {
            controller.set_volume(level.clamp(0, 16) as u8);
        }

        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(connected, |ui| {
                for preset in [0i64, 4, 8, 12, 16] {
                    let label = if Some(preset as u8) == volume {
                        format!("· {preset}")
                    } else {
                        preset.to_string()
                    };
                    if widgets::small_button(ui, &label) {
                        controller.set_volume(preset as u8);
                    }
                }
            });
        });

        ui.add_space(theme::space::M);
        if volume == Some(0) && connected {
            ui.label(
                egui::RichText::new("静音（0）—— 夜间与设备测试期间保持此值")
                    .size(12.0)
                    .color(colors::SUCCESS),
            );
        } else {
            widgets::muted(ui, "写入后立即生效；设备测试前请置 0 并保持。");
        }
    });
}

/// 当前曲目条：56 px 封面 + 曲名/艺术家；封面没取到时保留 ♪ 占位。
/// 音效页这里只补一张小图，音量与音效的交互布局保持不变。
fn current_track(ui: &mut egui::Ui, view: &crate::player_worker::PlayerView) {
    ui.horizontal(|ui| {
        artwork::cover(ui, 56.0, &view.artwork_url, &view.artwork);
        ui.add_space(theme::space::M);
        ui.vertical(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(view.display_title())
                        .size(13.0)
                        .color(colors::TEXT),
                )
                .truncate(),
            );
            let artist = if view.artist.is_empty() {
                "未知艺术家".to_string()
            } else {
                view.artist.clone()
            };
            ui.label(egui::RichText::new(artist).size(12.0).color(colors::MUTED));
        });
    });
}

fn mode_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    connected: bool,
    mode: Option<SoundMode>,
) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "音效模式", None);
        ui.add_space(theme::space::M);
        ui.add_enabled_ui(connected, |ui| {
            for option in [SoundMode::Music, SoundMode::Game, SoundMode::Movie] {
                if widgets::selectable_tile(ui, option.label(), mode_hint(option), mode == Some(option))
                {
                    controller.set_sound_mode(option);
                }
                ui.add_space(theme::space::S);
            }
        });
        if !connected {
            ui.add_space(theme::space::S);
            widgets::muted(ui, "连接音响后可切换");
        }
    });
}

fn info_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    let connected = controller.device().connected;
    let device = controller.device().clone();
    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("在线", Chip::Online)
        } else {
            ("离线", Chip::Offline)
        };
        widgets::card_header(ui, "设备信息", Some(chip));
        ui.add_space(theme::space::S);
        let model_name = device
            .product_id
            .and_then(model::display_name)
            .unwrap_or("—");
        widgets::key_value_row(ui, "型号", model_name);
        widgets::key_value_row(
            ui,
            "序列号",
            device.selected.as_deref().unwrap_or("—"),
        );
        widgets::key_value_row(ui, "固件", device.firmware.as_deref().unwrap_or("—"));
        let lighting = device
            .lighting
            .as_ref()
            .map(|state| {
                format!(
                    "array {} · 当前效果 {} · {} 组",
                    state.array_index,
                    state.current_effect,
                    state.effects.len()
                )
            })
            .unwrap_or_else(|| "未读取".to_string());
        widgets::key_value_row(ui, "灯光", &lighting);
    });
}

fn mode_hint(mode: SoundMode) -> &'static str {
    match mode {
        SoundMode::Music => "人声与低频更靠前",
        SoundMode::Game => "定位清晰，脚步声更明显",
        SoundMode::Movie => "对白抬升，环境声铺开",
    }
}
